"""A host as `limtui --pipe` has one: it reads the lines, takes each frame
out of shared memory, and writes what a person did."""
import ctypes, json, mmap, os, subprocess, threading, time

LIBC = ctypes.CDLL(None, use_errno=True)
LIBC.shm_open.argtypes = [ctypes.c_char_p, ctypes.c_int, ctypes.c_int]


def there(name):
    """Whether a shared memory object of this name exists."""
    memory = LIBC.shm_open(name.encode(), os.O_RDONLY, 0)
    if memory >= 0:
        os.close(memory)
    return memory >= 0


class Host:
    def __init__(self, argv, env=None, cwd=None):
        self.answer = "shown"  # What each frame is answered with; None: nothing.
        self.frame = None  # (rgba, width, height), the newest taken
        self.frames, self.lines, self.taken = [], [], 0
        self.child = subprocess.Popen(argv, env={**os.environ, **(env or {})}, stdin=subprocess.PIPE,
                                      stdout=subprocess.PIPE, stderr=subprocess.PIPE, cwd=cwd)
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for raw in self.child.stdout:
            self.lines.append(raw)
            try:
                said = json.loads(raw)
            except ValueError:
                continue
            if said.get("says") != "frame":
                continue
            self.frames.append(said)
            if self.answer == "shown":
                self._take(said)
            if self.answer:
                self.send(self.answer)

    def _take(self, said):
        name, size = said["shm"].encode(), said["width"] * said["height"] * 4
        memory = LIBC.shm_open(name, os.O_RDONLY, 0)
        if memory < 0:
            return
        view = mmap.mmap(memory, size, mmap.MAP_SHARED, mmap.PROT_READ)
        self.frame = (view[:], said["width"], said["height"])
        self.taken += 1
        view.close()
        os.close(memory)
        LIBC.shm_unlink(name)  # As a terminal does once it has read one.

    def send(self, line):
        try:
            self.child.stdin.write(line.encode() + b"\n")
            self.child.stdin.flush()
        except (OSError, ValueError):
            pass

    def said(self, says):
        found = []
        for raw in list(self.lines):
            try:
                line = json.loads(raw)
            except ValueError:
                continue
            if line.get("says") == says:
                found.append(line)
        return found

    def colour(self, fx, fy):
        pixels, width, height = self.frame
        at = (int(height * fy) * width + int(width * fx)) * 4
        return tuple(pixels[at:at + 3])

    def wait(self, until, seconds, what):
        end = time.time() + seconds
        while time.time() < end:
            if value := until():
                return value
            time.sleep(0.03)
        raise AssertionError(f"no {what} after {seconds} s")

    def finish(self, seconds):
        try:
            return self.child.wait(seconds)
        except subprocess.TimeoutExpired:
            raise AssertionError(f"still running after {seconds} s") from None

    def close(self):
        if self.child.poll() is None:
            self.child.kill()
            self.child.wait()
