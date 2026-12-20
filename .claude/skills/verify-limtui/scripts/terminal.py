"""A terminal that shows pictures the way kitty does, without a window.

It runs a program in a pty, takes each picture out of shared memory, answers
as Ghostty and Rex do, and sends the mouse and the keys.
"""
import base64, ctypes, fcntl, mmap, os, pty, re, select, signal, struct, termios, threading, time, zlib

LIBC = ctypes.CDLL(None, use_errno=True)
GRAPHICS = re.compile(rb"(?:\x1b\[(\d+);(\d+)H)?\x1b_G([^;\x1b]*)(?:;([^\x1b]*))?\x1b\\", re.S)
# What text needs: pictures and other strings, control sequences, the rest.
PIECES = re.compile(rb"\x1b[_P\]][^\x1b]*\x1b\\|\x1b\[([0-?]*)[ -/]*([@-~])|\x1b[^\[_P\]]|([^\x1b]+)", re.S)


class Terminal:
    CELL = (10, 20)

    def __init__(self, argv, env=None, columns=140, rows=80, pictures=True, cwd=None):
        self.pictures = pictures
        self.frame = None  # (rgba, width, height)
        self.at = None  # the picture's top left, in pixels
        # Where the device's screen is in a picture of a size: (width, height)
        # to (x, y, width, height). Its frame around it is not the device's.
        self.screen_in = None
        self.shown = 0
        # limtui's mark: its pixels as sent (rgba, width, height), how many
        # times it was sent and placed, and the cell it was last placed at.
        self.mark = None
        self.marks_sent = 0
        self.marks_placed = 0
        self.mark_at = None
        self._sending = None  # the keys and data of a picture sent in pieces
        self.output = b""
        self.unread = b""  # text not yet laid in the grid
        self.status = None
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            time.sleep(0.2)  # until the size below is set
            if cwd:
                os.chdir(cwd)
            os.execve(argv[0], argv, {**os.environ, **(env or {})})
        self.resize(columns, rows)
        self.reader = threading.Thread(target=self._read, daemon=True)
        self.reader.start()

    def resize(self, columns, rows):
        self.cells = (columns, rows)
        self.grid = [[" "] * columns for _ in range(rows)]
        self.cursor = (0, 0)
        self.size = (columns * self.CELL[0], rows * self.CELL[1])
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, *self.size))

    def send(self, data):
        try:
            os.write(self.fd, data.encode() if isinstance(data, str) else data)
        except OSError:
            pass

    def _read(self):
        buffer = b""
        while True:
            try:
                data = os.read(self.fd, 65536)
            except OSError:
                return
            if not data:
                return
            self.output = (self.output + data)[-1 << 20:]
            self._text(data)
            buffer += data
            if b"\x1b[?1016$p" in buffer:
                buffer = buffer.replace(b"\x1b[?1016$p", b"")
                self.send("\x1b[?1016;1$y")
            while match := GRAPHICS.search(buffer):
                if self.pictures:
                    self._picture(match)
                buffer = buffer[match.end():]
            if b"\x1b[c" in buffer:
                buffer = buffer.split(b"\x1b[c", 1)[1]
                self.send("\x1b[?62c")

    def _text(self, data):
        """Lays text where the cursor puts it: enough to find a word on the
        screen, not colours or wide letters."""
        self.unread += data
        at, columns, rows = 0, *self.cells
        while (piece := PIECES.match(self.unread, at)) and piece.end() <= len(self.unread):
            params, final, text = piece[1], piece[2], piece[3]
            if text is not None and piece.end() == len(self.unread):
                break  # it may go on in the next read
            at = piece.end()
            if text is not None:
                row, column = self.cursor
                for letter in text.decode(errors="replace"):
                    if letter >= " " and 0 <= row < rows and 0 <= column < columns:
                        self.grid[row][column] = letter
                    column += letter >= " "
                self.cursor = (row, column)
            elif final == b"H":
                numbers = [int(n or 1) for n in params.decode().split(";")] + [1, 1]
                self.cursor = (numbers[0] - 1, numbers[1] - 1)
            elif final == b"X":
                row, column = self.cursor
                for c in range(column, min(columns, column + int(params or 1))):
                    if 0 <= row < rows:
                        self.grid[row][c] = " "
            elif final == b"J" and params == b"2":
                self.grid = [[" "] * columns for _ in range(rows)]
        self.unread = self.unread[at:]

    def text(self):
        return "\n".join("".join(row) for row in self.grid)

    def find(self, word):
        """The cell a word starts at, if it is on the screen."""
        for y, row in enumerate(self.grid):
            x = "".join(row).find(word)
            if x >= 0:
                return x, y
        return None

    def _picture(self, match):
        keys = dict(pair.split("=") for pair in match[3].decode().split(","))
        # A picture sent to be placed later, in pieces: the mark.
        if keys.get("a") == "t" or (self._sending and "a" not in keys):
            if keys.get("a") == "t":
                self._sending = (keys, b"")
            first, data = self._sending
            self._sending = (first, data + (match[4] or b""))
            if keys.get("m") != "1":
                pixels = base64.b64decode(self._sending[1])
                self.mark = (pixels, int(first["s"]), int(first["v"]))
                self.marks_sent += 1
                self._sending = None
            return
        if keys.get("a") == "p":
            self.marks_placed += 1
            if match[1]:
                self.mark_at = (int(match[2]) - 1, int(match[1]) - 1)
            return
        if keys.get("a") == "d" and keys.get("d") == "i":
            self.mark_at = None
            return
        if keys.get("a") not in ("T", "q"):
            return
        width, height = int(keys["s"]), int(keys["v"])
        name = base64.b64decode(match[4])
        memory = LIBC.shm_open(name, os.O_RDONLY, 0)
        if memory < 0:
            return self.send(f"\x1b_Gi={keys['i']};ENOENT\x1b\\")
        view = mmap.mmap(memory, width * height * 4, mmap.MAP_SHARED, mmap.PROT_READ)
        if keys["a"] == "T":
            row, column = int(match[1]) - 1, int(match[2]) - 1
            self.at = (column * self.CELL[0], row * self.CELL[1])
            self.frame = (view[:], width, height)
            self.shown += 1
            LIBC.shm_unlink(name)
        view.close()
        os.close(memory)
        self.send(f"\x1b_Gi={keys['i']};OK\x1b\\")

    # What a person sees

    def wait(self, until, seconds, what):
        end = time.time() + seconds
        while time.time() < end:
            if value := until():
                return value
            if self.ended() and not until():
                raise AssertionError(f"it ended while waiting for {what}: {self.said()}")
            time.sleep(0.03)
        raise AssertionError(f"no {what} after {seconds} s: {self.said()}")

    def picture(self, seconds=30):
        self.wait(lambda: self.frame, seconds, "picture")
        return self.frame

    def colour(self, fx, fy):
        pixels, width, height = self.frame
        at = (int(height * fy) * width + int(width * fx)) * 4
        return tuple(pixels[at:at + 3])

    def said(self):
        text = re.sub(rb"\x1b(\[[0-?]*[ -/]*[@-~]|_[^\x1b]*\x1b\\)", b"", self.output)
        return text.decode(errors="replace").strip()[-300:]

    def save(self, path):
        pixels, width, height = self.frame
        rows = b"".join(b"\0" + pixels[y * width * 4:(y + 1) * width * 4] for y in range(height))
        chunk = lambda kind, data: (struct.pack(">I", len(data)) + kind + data
                                    + struct.pack(">I", zlib.crc32(kind + data)))
        with open(path, "wb") as file:
            file.write(b"\x89PNG\r\n\x1a\n"
                       + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
                       + chunk(b"IDAT", zlib.compress(rows, 1)) + chunk(b"IEND", b""))

    # What a person does. Points are fractions of the device's screen, or of
    # the picture where the screen is not known.

    def point(self, fx, fy):
        _, width, height = self.frame
        x, y, w, h = self.screen_in(width, height) if self.screen_in else (0, 0, width, height)
        return self.at[0] + x + int(w * fx) + 1, self.at[1] + y + int(h * fy) + 1

    def mouse(self, code, fx, fy, up=False):
        x, y = self.point(fx, fy)
        self.send(f"\x1b[<{code};{x};{y}{'m' if up else 'M'}")

    def click(self, fx, fy):
        self.mouse(35, fx, fy)
        time.sleep(0.05)
        self.mouse(0, fx, fy)
        time.sleep(0.08)
        self.mouse(0, fx, fy, up=True)

    def press(self, word):
        """Clicks the middle of a word on the screen, as a person would."""
        at = self.wait(lambda: self.find(word), 5, f"{word} on the screen")
        x = (at[0] + len(word) // 2) * self.CELL[0] + self.CELL[0] // 2 + 1
        y = at[1] * self.CELL[1] + self.CELL[1] // 2 + 1
        for code, end in ((35, "M"), (0, "M"), (0, "m")):
            self.send(f"\x1b[<{code};{x};{y}{end}")
            time.sleep(0.05)

    def hover(self, word):
        """Rests the pointer on the middle of a word, with no button down."""
        at = self.wait(lambda: self.find(word), 5, f"{word} on the screen")
        x = (at[0] + len(word) // 2) * self.CELL[0] + self.CELL[0] // 2 + 1
        y = at[1] * self.CELL[1] + self.CELL[1] // 2 + 1
        self.send(f"\x1b[<35;{x};{y}M")

    def drag(self, start, end, seconds=0.4):
        self.mouse(0, *start)
        steps = max(2, int(seconds / 0.016))
        for step in range(1, steps + 1):
            time.sleep(0.016)
            here = [a + (b - a) * step / steps for a, b in zip(start, end)]
            self.mouse(32, *here)
        self.mouse(0, *end, up=True)

    # Its end

    def ended(self):
        if self.status is None:
            pid, status = os.waitpid(self.pid, os.WNOHANG)
            if pid:
                self.status = os.waitstatus_to_exitcode(status)
        return self.status is not None

    def finish(self, seconds=20):
        end = time.time() + seconds
        while not self.ended():
            assert time.time() < end, f"still running after {seconds} s: {self.said()}"
            time.sleep(0.02)
        self.reader.join(1)
        return self.status

    def quit(self, seconds=20):
        self.send("\x11")
        return self.finish(seconds)

    def signal(self, number):
        os.kill(self.pid, number)

    def close(self):
        """Only for a failed check: asks first, so a machine is deleted."""
        if not self.ended():
            self.signal(signal.SIGTERM)
            try:
                self.finish(20)
            except AssertionError:
                self.signal(signal.SIGKILL)
                os.waitpid(self.pid, 0)
                self.status = -9
