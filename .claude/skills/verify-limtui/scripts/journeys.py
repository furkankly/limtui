"""The journeys. Each takes a Run and records one line per check."""
import contextlib, json, math, os, re, shutil, signal, socket, struct, subprocess, sys, time
from pathlib import Path

from host import Host, there
from terminal import Terminal

# The test screen's: red above, blue below, a white bar going down.
RED, BLUE = (254, 0, 0), (0, 0, 253)
# What the encoder films of it.
PHONE = (1204, 2620)
# Limrun's device frames, and where the screen sits in each.
FRAMES = json.loads((Path(__file__).resolve().parents[4] / "assets/frames/frames.json").read_text())
SHAPES = {"ios": (1308, 2710), "android": (1198, 2531), "macos": (2095, 1477), "windows": (2089, 1352)}


def screen_in(kind, device):
    """Where a device's screen is in its framed picture, as Limrun's console
    lays it out: a function of the picture's size. Upright phones only."""
    dw, dh = device
    def place(width, height):
        if kind in ("macos", "windows"):
            s = FRAMES[kind]["screen"]
            ow, oh = s["width"] * width, s["height"] * height
            w = min(ow, oh * dw / dh)
            h = w * dh / dw
            top = s["top"] * height if s["notch"] else s["top"] * height + (oh - h) / 2
            return round(s["left"] * width + (ow - w) / 2), round(top), round(w), round(h)
        share = FRAMES[kind]["layout"]["portrait"]["height"]
        h = share * height
        w = h * dw / dh
        return round((width - w) / 2), round((height - h) / 2), round(w), round(h)
    return place


# The console in the terminal of 140 by 80 cells of 10 by 20 pixels the
# journeys use: a header of 3 rows, a footer of 1 and a margin of 1 around
# the stage leave the picture 74 rows; the inspector (38) fits beside a phone,
# and a margin of 2 each side leaves it columns 2 to 100.
STAGE = (2, 4, 98, 74)


def framed_shape(kind):
    w, h = SHAPES[kind]
    return w / h


def near(seen, wanted, by=12):
    return all(abs(a - b) <= by for a, b in zip(seen, wanted))


def picture(run):
    """The test screen: is what it films what is drawn?"""
    with run.view("demo") as t:
        t.picture()
        t.screen_in = screen_in("ios", PHONE)

        def colours():
            for _ in range(40):
                upper, lower = t.colour(0.5, 0.3), t.colour(0.5, 0.8)
                if near(upper, RED) and near(lower, BLUE):
                    return
                time.sleep(0.05)
            raise AssertionError(f"red over blue is drawn as {upper} over {lower}")

        def fits():
            (_, w, h), (cw, ch) = t.frame, t.CELL
            x, y, columns, rows = STAGE
            room = rows * ch
            assert room - 2 <= h <= room, f"{h} pixels high in a stage of {room}"
            assert abs(w / h - framed_shape("ios")) < 0.005, f"{w}x{h} is not the framed phone's shape"
            middle, wanted = t.at[0] + w / 2, (x + columns / 2) * cw
            assert abs(middle - wanted) <= cw, f"its middle is at {middle}, the stage's at {wanted}"

        def pace():
            before, at = t.shown, time.time()
            time.sleep(3)
            rate = (t.shown - before) / (time.time() - at)
            assert rate >= 50, f"{rate:.0f} pictures a second, 60 are filmed"
            return f"{rate:.0f} a second"

        def delay():
            late = [int(n) for n in re.findall(r"end-to-end (\d+)ms", run.log("demo"))][-2:]
            assert late and max(late) < 200, f"{late} ms from filmed to drawn"
            return f"{late[-1]} ms"

        def resized():
            # 60 columns: no panels, and 56 of them for the picture.
            t.resize(60, 80)
            t.wait(lambda: 554 <= t.frame[1] <= 560, 3, "picture in the new width")
            assert t.at[1] > 4 * t.CELL[1], "it is not in the middle of the taller stage"
            t.resize(140, 80)
            t.wait(lambda: t.frame[2] in (1478, 1480), 3, "picture in the old size")

        run.check("picture-colours", colours)
        run.check("picture-fits", fits)
        run.check("picture-pace", pace)
        run.check("picture-delay", delay)
        run.check("picture-resize", resized)
        t.save(run.evidence("picture.png"))


def console(run):
    """Limrun's console around the picture: its panels, and its buttons."""
    # `open` is a stand-in: a screenshot opens nothing on the person's screen.
    env = {"PATH": f"{run.scripts}/stand-in:{os.environ['PATH']}", "LIMTUI_SAVES": str(run.folder)}
    with run.view("demo", name="console", cwd=run.folder, env=env) as t:
        t.picture()
        t.screen_in = screen_in("ios", PHONE)

        def reads():
            words = ["Test screen", "demo", "Running", "Screenshot", "Close", "Stats", "Events", "Playback stats", "Ctrl+Q"]
            t.wait(lambda: all(w in t.text() for w in words), 5, "the console's words")
            t.wait(lambda: re.search(r"Last second\s+Dropped.*\n.*\b(5\d|6\d) fps", t.text()), 3, "the frames a second")

        def stream():
            # The stream as Limrun's console tells it, and none of limtui's own workings.
            t.wait(lambda: re.search(r"Round trip\s*\n.*(<1|\d+) ms", t.text()), 5, "the round trip")
            t.wait(lambda: re.search(r"Bitrate\s+Buffer delay\s*\n\s*│?\s*\d[\d.]* [kM]bps\s+(<1|\d+) ms", t.text()), 5, "the bitrate and the buffer's delay")
            t.wait(lambda: re.search(r"Freezes\s+Sound\s*\n\s*│?\s*0\s+off", t.text()), 5, "no freezes, and sound off")
            for word in ("Drawn with", "Pixels through", "Draw time", "Room"):
                assert word not in t.text(), f"Stats still says {word!r}"

        def mark():
            # limtui's mark, at the header's left before its name, sent once
            # at a cell's height and placed there.
            t.wait(lambda: t.mark_at, 5, "the mark placed")
            assert t.mark_at == (2, 1), f"the mark is at cell {t.mark_at}"
            pixels, w, h = t.mark
            assert (w, h) == (3 * t.CELL[0], t.CELL[1]), f"the mark is {w}x{h}"
            assert t.marks_sent == 1, f"the mark was sent {t.marks_sent} times"
            # The device's green dot, where the icon has it: x 45.5, y 32 of
            # a terminal 58 by 50 from 3, 7.
            unit = 50 / h
            at = (int((32 - 7) / unit) * w + int((45.5 - 3) / unit)) * 4
            r, g, b = pixels[at:at + 3]
            assert g > 120 and r < 80 and b < 120, f"the dot is {(r, g, b)}, not green"
            row = t.text().split("\n")[1]
            assert "limtui  │  Test screen" in row, f"the header reads {row!r}"
            assert row.index("limtui") == 6, f"the name is not after the mark: {row!r}"

        def mark_after_resize():
            # A resize clears the screen: the mark is placed again, and not
            # sent again, its cells being the same size.
            placed = t.marks_placed
            columns, rows = t.cells
            t.resize(columns - 10, rows)
            t.wait(lambda: t.marks_placed > placed, 5, "the mark placed again")
            assert t.mark_at == (2, 1), f"the mark is at cell {t.mark_at}"
            assert t.marks_sent == 1, f"the mark was sent {t.marks_sent} times"

        def inspector():
            before = t.at[0]
            t.press("Inspector")
            t.wait(lambda: t.at[0] > before + 10 * t.CELL[0], 3, "the picture moved into the inspector's room")
            assert "Playback stats" not in t.text(), "the inspector is still there"
            t.press("Inspector")
            t.wait(lambda: t.at[0] == before, 3, "the picture back where it was")
            t.wait(lambda: "Playback stats" in t.text(), 3, "the inspector back")

        def events():
            t.press("Events")
            t.wait(lambda: "Starting the test screen" in t.text() and "Connected" in t.text(), 3, "the events")
            # How it connects is for the log, not for people.
            for word in ("connection Connected", "control Open", "rtpmap"):
                assert word not in t.text(), f"Events still says {word!r}"
            t.press("Stats")

        def hover():
            # A button under the pointer says what it does in the footer, and
            # the hint comes back off it.
            footer = lambda: t.text().split("\n")[-1]
            t.hover("Screenshot")
            t.wait(lambda: "Screenshot · save a picture of the screen" in footer(), 3, "the button's words in the footer")
            t.hover("Playback stats")
            t.wait(lambda: "Ctrl+Q closes" in footer(), 3, "the hint back in the footer")

        def screenshot():
            t.press("Screenshot")
            saved = t.wait(lambda: list(run.folder.glob("limtui-demo-*.png")), 5, "a screenshot saved")
            with open(saved[0], "rb") as file:
                head = file.read(24)
            w, h = struct.unpack(">II", head[16:24])
            assert (w, h) == t.frame[1:], f"it saved {w}x{h}, the picture is {t.frame[1]}x{t.frame[2]}"
            # Where it is, the folder too: it ends with the folder's last part and its name.
            where = f"{saved[0].parent.name}/{saved[0].name}"
            t.wait(lambda: "Screenshot saved: " in t.text() and where in t.text(), 3, "the footer saying where")
            # And opened at once, with nothing more to click.
            opened = run.folder / "opened"
            t.wait(lambda: opened.exists() and str(saved[0]) in opened.read_text(), 3, "the screenshot opened")
            return saved[0].name

        def tap_still_reaches_it():
            before = len(list(touches(run, "console")))
            t.click(0.5, 0.5)
            t.wait(lambda: len(list(touches(run, "console"))) > before, 3, "the tap on the phone")

        def closes():
            t.press("Close")
            status = t.finish(5)
            assert status == 0, f"it ended with {status}"

        run.check("console-reads", reads)
        run.check("console-mark", mark)
        run.check("console-stream", stream)
        t.save(run.evidence("console.png"))
        (run.folder / "console.txt").write_text(t.text())
        run.check("console-inspector", inspector)
        run.check("console-events", events)
        run.check("console-hover", hover)
        run.check("console-screenshot", screenshot)
        run.check("console-taps", tap_still_reaches_it)
        run.check("console-mark-resize", mark_after_resize)
        run.check("console-close", closes)

    with run.view("demo", "--plain", name="plain") as t:
        t.picture()

        def plain():
            (_, w, h), (tw, th) = t.frame, t.size
            assert th - 2 <= h <= th, f"{h} pixels high in a terminal of {th}"
            assert "Screenshot" not in t.text(), "the console is drawn"
            assert t.marks_sent == 0 and t.mark_at is None, "the mark is drawn without a header"

        run.check("plain-fills", plain)


def touches(run, log="demo"):
    """(action, x, y) for every touch the test screen got."""
    for line in re.findall(r"device got \[(.*)\]", run.log(log)):
        m = bytes(map(int, line.split(", ")))
        if m[0] == 2:
            yield m[1], *struct.unpack_from("<ii", m, 10)


def pinches(run, log="demo"):
    """(action, x0, y0, x1, y1, width, height) for every two-finger message."""
    for line in re.findall(r"device got \[(.*)\]", run.log(log)):
        m = bytes(map(int, line.split(", ")))
        if m[0] == 18:
            yield m[1], *struct.unpack_from("<iiiiHH", m, 2)


def pinched(seen, start):
    """Raises unless `seen` is one pinch, down to up, its second finger
    mirrored through the middle, starting at `start` and spreading."""
    assert seen, "no two-finger message reached the phone"
    actions = [a for a, *_ in seen]
    assert actions[0] == 0 and actions[-1] == 1 and set(actions[1:-1]) == {2}, f"not down, moves, up: {actions}"
    for _, x0, y0, x1, y1, w, h in seen:
        assert (x0 + x1, y0 + y1) == (w - 1, h - 1), f"({x1}, {y1}) is not ({x0}, {y0}) mirrored in {w} by {h}"
    _, x0, y0, x1, y1, w, h = seen[0]
    far = max(abs(x0 - w * start[0]), abs(y0 - h * start[1]))
    assert far <= 3, f"the first finger went down {far:.0f} of the phone's pixels away"
    spread = lambda m: math.dist(m[1:3], m[3:5])
    assert spread(seen[-1]) > 1.5 * spread(seen[0]), f"the fingers went from {spread(seen[0]):.0f} to {spread(seen[-1]):.0f} apart"
    return f"{len(seen)} messages, {spread(seen[0]):.0f} to {spread(seen[-1]):.0f} px apart"


def input(run):
    """The test screen writes down what reaches it."""
    with run.view("demo") as t:
        t.picture()
        t.screen_in = screen_in("ios", PHONE)
        t.wait(lambda: "control Open" in run.log("demo"), 5, "control channel")

        def got(*message):
            line = f"device got {list(message)}"
            t.wait(lambda: line in run.log("demo"), 2, line)

        def click():
            t.click(0.25, 0.75)
            seen = t.wait(lambda: s if len(s := list(touches(run))) >= 2 else None, 2, "touch")
            assert [a for a, _, _ in seen] == [0, 1], f"not one press and one release: {seen}"
            _, x, y = seen[0]
            far = max(abs(x - PHONE[0] * 0.25), abs(y - PHONE[1] * 0.75))
            assert far <= 4, f"it landed {far:.0f} of the phone's pixels away"
            return f"within {far:.0f} px"

        def drag():
            before = len(list(touches(run)))
            # It ends outside the picture, where the finger must still come up.
            t.drag((0.5, 0.6), (1.4, 0.2))
            time.sleep(0.3)
            seen = list(touches(run))[before:]
            assert seen[0][0] == 0 and seen[-1][0] == 1, f"{seen[0]} … {seen[-1]}"
            assert len(seen) > 10, f"only {len(seen)} touches"
            assert seen[-1][1] >= 1195, f"it came up at {seen[-1][1]}, not at the edge"

        def hover():
            before = len(list(touches(run)))
            t.mouse(35, 0.5, 0.5)
            t.mouse(0, -0.2, 0.5)
            t.mouse(0, -0.2, 0.5, up=True)
            time.sleep(0.3)
            seen = list(touches(run))[before:]
            assert not seen, f"a hover or a click beside the phone touched it: {seen}"

        def pinch():
            before = len(list(touches(run)))
            # Alt and the left button; the moves too say Alt, and the release does not.
            t.mouse(8, 0.4, 0.45)
            for step in range(1, 11):
                time.sleep(0.016)
                t.mouse(40, 0.4 - 0.02 * step, 0.45 - 0.02 * step)
            t.mouse(0, 0.2, 0.25, up=True)
            time.sleep(0.3)
            assert len(list(touches(run))) == before, "a single finger touched it too"
            return pinched(list(pinches(run)), (0.4, 0.45))

        def wheel():
            before = len(list(touches(run)))
            # Three turns down, a pause for the finger to lift, then one sideways.
            for _ in range(3):
                t.mouse(65, 0.5, 0.5)
                time.sleep(0.03)
            time.sleep(0.5)
            seen = list(touches(run))[before:]
            assert [a for a, _, _ in seen] == [0, 2, 2, 2, 1], f"not down, three drags, up: {seen}"
            ys = [y for _, _, y in seen]
            assert ys[1] > ys[2] > ys[3], f"the finger did not go up the screen: {ys}"
            assert {x for _, x, _ in seen} == {seen[0][1]}, "it moved across"
            before = len(seen) + before
            t.mouse(67, 0.5, 0.5)
            time.sleep(0.5)
            seen = list(touches(run))[before:]
            assert [a for a, _, _ in seen] == [0, 2, 1], f"not down, a drag, up: {seen}"
            assert seen[1][1] < seen[0][1], f"a turn right did not drag it left: {seen}"
            return f"{ys[0] - ys[3]} px up in three turns"

        def text():
            t.send("hi ş")
            got(1, 0, 0, 0, 5, *"hi ş".encode())

        def keys():
            for sent, code in (("\r", 66), ("\x7f", 67), ("\x1b[H", 3), ("\x1b[A", 19)):
                t.send(sent)
                got(0, 0, code, *[0] * 11)
                got(0, 1, code, *[0] * 11)

        def held():
            # As kitty, Ghostty and xterm tell them: Cmd+S, Ctrl+Shift+Z, Esc
            # in the kitty protocol, Shift+Up and F5 in xterm's form. A phone
            # gets Android's code with what was held in its meta state.
            for sent, code, meta in (
                ("\x1b[115;9u", 47, 0x10000),
                ("\x1b[122;6u", 54, 0x1001),
                ("\x1b[27u", 111, 0),
                ("\x1b[1;2A", 19, 1),
                ("\x1b[15~", 135, 0),
            ):
                t.send(sent)
                tail = [0, 0, 0, 0, *meta.to_bytes(4, "little")]
                got(0, 0, code, 0, 0, 0, *tail)
                got(0, 1, code, 0, 0, 0, *tail)
            return "Cmd+S, Ctrl+Shift+Z, Esc, Shift+Up and F5"

        def paste():
            # An iPhone's paste goes on its clipboard, which pastes it, as
            # Limrun's viewer sends it: kind 9, a sequence of 0, paste 1, a
            # length, the text.
            text = "dünya ✓ 日本語".encode()
            t.send(b"\x1b[200~" + text + b"\x1b[201~")
            got(9, *[0] * 8, 1, *len(text).to_bytes(4, "big"), *text)

        run.check("input-click", click)
        run.check("input-drag", drag)
        run.check("input-hover", hover)
        run.check("input-pinch", pinch)
        run.check("input-wheel", wheel)
        run.check("input-text", text)
        run.check("input-keys", keys)
        run.check("input-held", held)
        run.check("input-paste", paste)

        def restored():
            status = t.quit(3)
            assert status == 0, f"exit status {status}"
            tail = t.output[-400:]
            for mode in (b"\x1b[?1003l", b"\x1b[?1006l", b"\x1b[?25h", b"\x1b[?1049l"):
                assert mode in tail, f"{mode} was not sent"

        run.check("quit-restores", restored)


# What limtui may ask `lim` of a machine unbidden: where it streams, with
# its token. The rest it reads from the machine's API. Never to make, stop or
# change one.
ASKS = {"get"}


def verb(asked):
    """`ios get x` is "get"."""
    return asked.split()[1]


def machines(run):
    """How a machine is found, and that limtui only looks: it never starts or
    deletes one, however it ends. `lim` is a stand-in, so this costs nothing."""

    def asked():
        with contextlib.suppress(FileNotFoundError):
            return (run.stand_in / "asked").read_text().splitlines()
        return []

    def fresh(url):
        (run.stand_in / "asked").unlink(missing_ok=True)
        (run.stand_in / "url").write_text(url)

    def only_got():
        verbs = {verb(a) for a in asked()}
        assert verbs <= ASKS, f"it did more than ask: {asked()}"
        for a in asked():
            # A machine named with --id is never replaced.
            assert "--no-create" in a or "--id" in a.split(), f"lim may make a machine in its place: {a}"

    env = {"STAND_IN": str(run.stand_in), "PATH": f"{run.scripts}/stand-in:{os.environ['PATH']}",
           "LIMTUI_SAVES": str(run.folder)}
    ID = "ios_standin_01"

    # Takes the connection and says nothing, as a machine that hangs.
    silent = socket.create_server(("127.0.0.1", 0))
    hangs = f"ws://127.0.0.1:{silent.getsockname()[1]}/"

    def plain():
        fresh(hangs)
        with run.view("open", ID, env=env, pictures=False) as t:
            status = t.finish(5)
            assert status == 1 and "cannot show the picture" in t.said(), f"{status}: {t.said()}"
        assert not asked(), f"it asked lim for {asked()}"

    def no_terminal():
        fresh(hangs)
        out = subprocess.run([run.binary, "open", ID], env={**os.environ, **env},
                             stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=10)
        assert out.returncode == 1 and "run this in a terminal" in out.stderr, out.stderr
        assert not asked(), f"it asked lim for {asked()}"

    def starts_none():
        fresh(hangs)
        for words in (["iphone"], ["windows"], ["ls"], ["stop", ID], ["open", ID, "--keep"]):
            out = subprocess.run([run.binary, *words], env={**os.environ, **env},
                                 stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=10)
            assert out.returncode == 1 and "Usage:" in out.stderr, f"{words}: {out.stderr}"
        assert not asked(), f"it asked lim for {asked()}"

    def unreachable():
        fresh("ws://127.0.0.1:9/")
        with run.view("open", ID, env=env) as t:
            assert t.finish(10) == 1, "a machine that cannot be reached is no error"
        assert asked() == [f"ios get {ID} --json --no-create --no-daemon"], asked()

    def leaves(end):
        def check():
            fresh(hangs)
            with run.view("open", ID, env=env) as t:
                t.wait(lambda: b"\x1b[?1049h" in t.output, 10, "view")
                time.sleep(0.3)
                end(t)
                t.finish(10)
            only_got()
        return check

    def secret():
        fresh(hangs)
        with run.view("open", ID, env=env) as t:
            t.wait(lambda: b"\x1b[?1049h" in t.output, 10, "view")
            seen = subprocess.run(["ps", "-axo", "command"], capture_output=True, text=True).stdout
            line = [c for c in seen.splitlines() if c.startswith(str(run.binary))]
            assert line and not any("stream" in c or "ws:" in c for c in line), line
            t.quit(10)

    run.check("refuses-plain-terminal", plain)
    run.check("refuses-no-terminal", no_terminal)
    run.check("starts-no-machine", starts_none)
    run.check("unreachable", unreachable)
    run.check("leaves-it-on-quit", leaves(lambda t: t.quit(10)))
    run.check("leaves-it-on-closed-pane", leaves(lambda t: t.signal(signal.SIGHUP)))
    run.check("leaves-it-on-terminate", leaves(lambda t: t.signal(signal.SIGTERM)))
    def records(end):
        def check():
            fresh(hangs)
            # Wide enough for the buttons' names, not their signs alone.
            with run.view("open", ID, env=env, columns=240) as t:
                t.wait(lambda: "Record" in t.text(), 10, "the Record button")
                t.press("Record")
                t.wait(lambda: "Recording" in t.text(), 10, "the recording started")
                end(t)
                t.finish(20)
            started = [a for a in asked() if " record start " in a]
            stopped = [a for a in asked() if " record stop " in a]
            assert len(started) == 1 and len(stopped) == 1, asked()
            # Its own recording, by the id it started it with: never another.
            name = started[0].split()[3]
            assert name.startswith("limtui-") and stopped[0].split()[3] == name, asked()
            saved = Path(stopped[0].split(" -o ")[1].split()[0])
            assert saved.parent == run.folder, f"saved in {saved.parent}, not the saves folder"
            assert saved.read_text() == "mp4", f"not saved: {saved}"
            saved.unlink()
        return check

    run.check("token-not-in-arguments", secret)
    run.check("saves-its-recording-on-quit", records(lambda t: t.quit(20)))
    run.check("saves-its-recording-on-terminate", records(lambda t: t.signal(signal.SIGTERM)))
    silent.close()


def pipe(run):
    """`--pipe`, for a host that draws for itself, as an agent's pane does. This
    plays the host: no terminal is there at all. Here with `--plain`, the
    picture alone: `pipe_console` is the console the plugin's pane paints."""
    log = run.evidence("pipe.log")
    host = Host([str(run.binary), "demo", "--pipe", "--plain"], {"LIMTUI_LOG": str(log)})
    logged = lambda line: line in run.log("pipe")
    try:
        def waits():
            time.sleep(1.5)
            assert not host.frames, f"a frame before any room was given: {host.frames[0]}"

        def frames():
            host.send("room 40 30 10 20")
            host.wait(lambda: host.frame, 10, "frame")
            said = host.frames[-1]
            size = (said["columns"], said["rows"], said["width"], said["height"])
            assert size == (28, 30, 280, 600), f"the phone in 40 by 30 cells is {size}"
            for _ in range(40):
                upper, lower = host.colour(0.5, 0.3), host.colour(0.5, 0.8)
                if near(upper, RED) and near(lower, BLUE):
                    return
                time.sleep(0.05)
            raise AssertionError(f"red over blue is {upper} over {lower}")

        def pace():
            before, at = host.taken, time.time()
            time.sleep(3)
            rate = (host.taken - before) / (time.time() - at)
            assert rate >= 50, f"{rate:.0f} frames a second, 60 are filmed"
            return f"{rate:.0f} a second"

        def room():
            host.send("room 80 20 10 20")
            host.wait(lambda: host.frame[1:] == (180, 400), 3, "frame for the new room")
            host.send("room 40 30 10 20")
            host.wait(lambda: host.frame[1:] == (280, 600), 3, "frame for the old room")

        def dropped():
            # A frame the host could not draw is removed by limtui.
            host.answer = "dropped"
            seen = len(host.frames)
            host.wait(lambda: len(host.frames) >= seen + 3, 3, "frames")
            left = [f["shm"] for f in host.frames[seen:seen + 2] if there(f["shm"])]
            host.answer = "shown"
            assert not left, f"left in shared memory: {left}"

        def unanswered():
            host.answer = None
            seen = len(host.frames)
            host.wait(lambda: len(host.frames) >= seen + 2, 3, "the next frame without an answer")
            left = there(host.frames[seen]["shm"])
            # The frame waiting now is read before it is said to be shown:
            # a host that says so takes on its removal.
            host._take(host.frames[-1])
            host.answer = "shown"
            host.send("shown")
            assert not left, "a frame nobody answered for was left in shared memory"

        def got(*message):
            line = f"device got {list(message)}"
            host.wait(lambda: logged(line), 2, line)

        def click():
            host.wait(lambda: logged("control Open"), 5, "control channel")
            host.send("pointer down 0.25 0.75 left")
            host.send("pointer up 0.25 0.75 left")
            seen = host.wait(lambda: s if len(s := list(touches(run, "pipe"))) >= 2 else None, 2, "touch")
            assert [a for a, _, _ in seen] == [0, 1], f"not one press and one release: {seen}"
            _, x, y = seen[0]
            # The encoder films 1204 by 2620 of the phone.
            far = max(abs(x - 1204 * 0.25), abs(y - 2620 * 0.75))
            assert far <= 1, f"it landed {far:.0f} of the phone's pixels away"

        def drag():
            before = len(list(touches(run, "pipe")))
            for line in ("pointer move 0.5 0.5", "pointer down 0.5 0.6", "pointer move 0.7 0.4",
                         "pointer move 1 0.2", "pointer up 1 0.2", "pointer up 1 0.2", "pointer down 0.5 0.5 right"):
                host.send(line)
            time.sleep(0.4)
            seen = list(touches(run, "pipe"))[before:]
            assert [a for a, _, _ in seen] == [0, 2, 2, 1], f"hover, drag, second release, right button: {seen}"
            assert seen[-1][1] == 1203, f"the edge is the last pixel, not {seen[-1][1]}"

        def pinch():
            before = len(list(touches(run, "pipe")))
            for line in ("pointer down 0.4 0.45 left alt", "pointer move 0.3 0.35 alt",
                         "pointer move 0.2 0.25", "pointer up 0.2 0.25 left"):
                host.send(line)
            time.sleep(0.4)
            assert len(list(touches(run, "pipe"))) == before, "a single finger touched it too"
            seen = list(pinches(run, "pipe"))
            assert [a for a, *_ in seen] == [0, 2, 2, 1], f"not down, two moves, up: {seen}"
            return pinched(seen, (0.4, 0.45))

        def typed():
            host.send('text "hi  \u015f"')
            got(1, 0, 0, 0, 6, *"hi  ş".encode())
            for name, code in (("enter", 66), ("backspace", 67), ("home", 3), ("up", 19)):
                host.send(f"key {name}")
                got(0, 0, code, *[0] * 11)
                got(0, 1, code, *[0] * 11)

        def nonsense():
            before = len(re.findall("device got", run.log("pipe")))
            for line in ("pointer down x y", "key f13", "text hello", "", "\x00\x1b[A", "room 0 0 0 0"):
                host.send(line)
            time.sleep(0.4)
            assert host.child.poll() is None, "a line it cannot read ended it"
            assert len(re.findall("device got", run.log("pipe"))) == before, "it reached the phone"

        def quits():
            host.send("quit")
            status = host.finish(5)
            other = [raw for raw in host.lines if not raw.startswith(b'{"')]
            assert status == 0 and not other, f"status {status}, and on stdout: {other[:2]}"
            time.sleep(0.2)
            left = [f["shm"] for f in host.frames[-70:] if there(f["shm"])]
            assert not left, f"left in shared memory: {left}"

        run.check("pipe-waits-for-room", waits)
        run.check("pipe-frames", frames)
        run.check("pipe-pace", pace)
        run.check("pipe-room", room)
        run.check("pipe-dropped", dropped)
        run.check("pipe-unanswered", unanswered)
        run.check("pipe-click", click)
        run.check("pipe-drag", drag)
        run.check("pipe-pinch", pinch)
        run.check("pipe-typing", typed)
        run.check("pipe-nonsense", nonsense)
        run.check("pipe-quit", quits)
    finally:
        host.close()

    def closed():
        # The host went away: its end of the pipe closes.
        gone = Host([str(run.binary), "demo", "--pipe"])
        gone.send("room 40 30 10 20")
        gone.wait(lambda: gone.frame, 10, "frame")
        gone.child.stdin.close()
        try:
            assert gone.finish(5) == 0
        finally:
            gone.close()

    def machine():
        (run.stand_in / "asked").unlink(missing_ok=True)
        silent = socket.create_server(("127.0.0.1", 0))
        (run.stand_in / "url").write_text(f"ws://127.0.0.1:{silent.getsockname()[1]}/")
        env = {"STAND_IN": str(run.stand_in), "PATH": f"{run.scripts}/stand-in:{os.environ['PATH']}"}
        real = Host([str(run.binary), "open", "ios_standin_01", "--pipe"], env)
        try:
            found = real.wait(lambda: real.said("machine"), 10, "machine line")[0]
            assert (found["id"], found["kind"]) == ("ios_standin_01", "iphone"), found
            real.send("quit")
            assert real.finish(10) == 0
            asked = (run.stand_in / "asked").read_text()
            assert {a.split()[1] for a in asked.splitlines()} == {"get"}, f"it did more than ask: {asked}"
            everything = b"".join(real.lines) + real.child.stderr.read()
            assert b"stream" not in everything and b"control" not in everything, "a token was written out"
        finally:
            real.close()
            silent.close()

    def failed():
        env = {"STAND_IN": str(run.stand_in), "PATH": f"{run.scripts}/stand-in:{os.environ['PATH']}"}
        (run.stand_in / "url").write_text("ws://127.0.0.1:9/")
        broken = Host([str(run.binary), "open", "ios_standin_01", "--pipe"], env)
        try:
            assert broken.finish(10) == 1, "a machine that cannot be reached is no error"
            assert broken.said("error") and broken.said("error")[0]["text"], "it did not say why"
        finally:
            broken.close()

    def here():
        env = {"STAND_IN": str(run.stand_in), "PATH": f"{run.scripts}/stand-in:{os.environ['PATH']}"}
        silent = socket.create_server(("127.0.0.1", 0))
        (run.stand_in / "url").write_text(f"ws://127.0.0.1:{silent.getsockname()[1]}/")
        for old in run.stand_in.glob("here-*"):
            old.unlink()

        def shown():
            (run.stand_in / "asked").unlink(missing_ok=True)
            found = Host([str(run.binary), "--pipe"], env)
            try:
                line = found.wait(lambda: found.said("machine") or found.said("error"), 10, "machine or error")[0]
                found.send("quit")
                status = found.finish(10)
                return line, status, (run.stand_in / "asked").read_text()
            finally:
                found.close()

        try:
            # None remembered: get lists another workspace's, which is not taken.
            line, status, asked = shown()
            assert status == 1 and "no machine was created in this workspace" in line.get("text", ""), line
            for kind in ("ios", "android", "windows", "macos"):
                assert f"{kind} get --json --no-create --no-daemon" in asked, f"{kind} not asked: {asked}"
            # Two remembered: the newer, and it is not deleted on quit.
            (run.stand_in / "here-ios").write_text("2026-12-18T01:00:00Z")
            (run.stand_in / "here-windows").write_text("2026-12-18T02:00:00Z")
            line, status, asked = shown()
            assert (line.get("id"), line.get("kind"), status) == ("windows_standin_01", "windows", 0), (line, status)
            words = [line.split()[1] for line in asked.splitlines()]
            assert set(words) == {"get"}, f"it did more than ask: {asked}"
        finally:
            silent.close()
            for old in run.stand_in.glob("here-*"):
                old.unlink()

    run.check("pipe-here", here)
    run.check("pipe-closed", closed)
    run.check("pipe-machine", machine)
    run.check("pipe-error", failed)
    pipe_console(run)


def pipe_console(run):
    """`--pipe` with the console, as the plugin's pane has it: the same console
    as in a terminal, laid out in the host's room and told as rows of text,
    with the mouse told back as a terminal reports it. This plays the pane."""
    log = run.evidence("pipe-console.log")
    env = {"PATH": f"{run.scripts}/stand-in:{os.environ['PATH']}", "LIMTUI_SAVES": str(run.folder),
           "LIMTUI_LOG": str(log)}
    # In the run's folder, where the `open` stand-in notes what it would open.
    host = Host([str(run.binary), "demo", "--pipe"], env, cwd=run.folder)
    cell = (10, 20)

    def drawn():
        chrome = host.said("chrome")
        return ["".join(run[0] for run in row) for row in chrome[-1]["rows"]] if chrome else None

    def at(word):
        """The middle of a word's first showing, in pixels of the room."""
        for y, row in enumerate(drawn() or []):
            if (x := row.find(word)) >= 0:
                return (x + len(word) // 2) * cell[0] + 5, y * cell[1] + 10
        raise AssertionError(f"{word} is not drawn")

    def click(x, y):
        host.send(f"mouse 0 {x} {y}")
        host.send(f"mouse 0 {x} {y} up")

    try:
        def lays_out():
            host.send(f"room 120 40 {cell[0]} {cell[1]}")
            rows = host.wait(lambda: (r := drawn()) and len(r) == 40 and r, 10, "console of 40 rows")
            host.wait(lambda: host.frame, 10, "frame")
            for word in ("limtui", "Test screen", "Screenshot", "Close", "Ctrl+Q"):
                assert any(word in row for row in rows), f"{word} is not drawn"
            assert any("Esc gives the keys back" in row for row in rows), "the hint does not say Esc"
            frame = host.frames[-1]
            # The picture lies in the stage, below the header and beside the inspector.
            assert frame["row"] >= 2 and frame["column"] >= 1, f"the picture is at {frame['column']}, {frame['row']}"
            assert frame["column"] + frame["columns"] <= 120 and frame["row"] + frame["rows"] <= 40, frame
            mark = host.said("mark")
            assert mark and len(mark[0]["rgba"]) > 0, "no mark was sent"

        def hovers():
            x, y = at("Screenshot")
            host.send(f"mouse 35 {x} {y}")
            host.wait(lambda: "save a picture of the screen" in drawn()[-1], 2, "the button's words in the footer")

        def screenshot():
            before = set(run.folder.glob("*.png"))
            click(*at("Screenshot"))
            saved = host.wait(lambda: set(run.folder.glob("*.png")) - before, 5, "saved screenshot")
            host.wait(lambda: "Screenshot saved" in drawn()[-1], 2, "the footer saying so")
            assert (run.folder / "opened").exists(), "the screenshot was not opened"
            return ", ".join(p.name for p in saved)

        def touches_the_picture():
            frame = host.frames[-1]
            x = (frame["column"] + frame["columns"] // 2) * cell[0]
            y = (frame["row"] + frame["rows"] // 2) * cell[1]
            click(x, y)
            seen = host.wait(lambda: s if len(s := list(touches(run, "pipe-console"))) >= 2 else None, 3, "touch")
            assert [a for a, _, _ in seen[:2]] == [0, 1], f"not one press and one release: {seen}"

        def closes():
            click(*at("Close"))
            host.wait(lambda: host.said("closed"), 3, "closed line")
            assert host.finish(5) == 0
            other = [raw for raw in host.lines if not raw.startswith(b'{"')]
            assert not other, f"on stdout, besides lines: {other[:2]}"

        run.check("pipe-console-lays-out", lays_out)
        run.check("pipe-console-hover", hovers)
        run.check("pipe-console-screenshot", screenshot)
        run.check("pipe-console-touch", touches_the_picture)
        run.check("pipe-console-close", closes)
    finally:
        host.close()


def rex(run):
    """A real terminal, in a background tab that only this run closes."""
    if "REX_BLOCK" not in os.environ or subprocess.run(["rex", "whoami"], capture_output=True).returncode:
        return run.skip("rex-shows", "not in a Rex pane")
    log = run.evidence("rex.log")
    out = subprocess.run(
        ["rex", "run", "--focus=false", "--json", "--shell=none", "--label", "verify-limtui",
         "--env", f"LIMTUI_LOG={log}", "--", str(run.binary), "demo"],
        capture_output=True, text=True)
    made = json.loads(out.stdout)
    run.evidence("rex.json").write_text(out.stdout)
    # The tab this run made. Its pane's id is not asked for: with a split,
    # the first one Rex names is the pane that was there before.
    tab = made["window_id"]
    try:
        def shows():
            end = time.time() + 12
            while time.time() < end:
                rates = re.findall(r"fps (\d+) .* refused 0 unanswered 0", run.text(log))
                if len(rates) > 4:
                    assert int(rates[-1]) >= 25, f"{rates[-1]} pictures a second"
                    return f"{rates[-1]} a second"
                time.sleep(0.2)
            raise AssertionError(f"Rex showed nothing: {run.text(log)[-200:]}")
        run.check("rex-shows", shows)
    finally:
        subprocess.run(["rex", "window", "close", tab], capture_output=True)


def split(run):
    """`--split`: limtui has the terminal it runs in open a pane beside it and
    shows there, as the plugin does where Claude Code draws no pictures. Each
    terminal is driven in a background Rex tab that only this run closes."""
    binary = str(run.binary)
    # Its own note of which views run, apart from any the person has open.
    tmp = run.evidence("tmp")
    tmp.mkdir(exist_ok=True)
    plain = {"PATH": os.environ["PATH"], "HOME": os.environ["HOME"], "TERM": "xterm-256color", "TMPDIR": str(tmp)}

    def refused(*words, env=plain):
        out = subprocess.run([binary, *words], capture_output=True, text=True, env=env, timeout=30)
        assert out.returncode != 0, f"it ran: {out.stdout[-200:]}"
        return out.stderr.strip()

    def refuses_other_terminals():
        # Ghostty, Terminal.app and the like make no split for another program.
        said = refused("demo", "--split", "right", env={**plain, "TERM_PROGRAM": "ghostty"})
        assert "Rex, tmux and kitty are, and WezTerm on Linux" in said, said
        said = refused("demo", "--split", "sideways")
        assert "right, left, down or up" in said, said
        said = refused("demo", "--split", "right", "--pipe")
        assert "do not go together" in said, said
    run.check("split-refuses", refuses_other_terminals)

    if "REX_BLOCK" not in os.environ or subprocess.run(["rex", "whoami"], capture_output=True).returncode:
        for name in ("split-rex", "split-once", "split-close", "split-replaces-leftover", "split-tmux"):
            run.skip(name, "not in a Rex pane")
        return

    def tab(label, script):
        """A background tab running `script`, and its id."""
        out = subprocess.run(
            ["rex", "run", "--focus=false", "--json", "--shell=none", "--label", label,
             "--", "sh", "-c", script], capture_output=True, text=True)
        return json.loads(out.stdout)["window_id"]

    def panes(window):
        out = subprocess.run(["rex", "block", "ls", "-w", window, "--json"], capture_output=True, text=True)
        return [b["label"] for b in json.loads(out.stdout)["blocks"]]

    def first_pane(window):
        out = subprocess.run(["rex", "block", "ls", "-w", window, "--json"], capture_output=True, text=True)
        return json.loads(out.stdout)["blocks"][0]["block_id"]

    def said(path, wait=20):
        """The JSON line `limtui … --split` printed, once it has."""
        end = time.time() + wait
        while time.time() < end:
            for line in run.text(path).splitlines():
                if line.startswith("{"):
                    return json.loads(line)
            time.sleep(0.2)
        raise AssertionError(f"it said nothing: {run.text(path)[-300:]}")

    def draws(log):
        end = time.time() + 15
        while time.time() < end:
            rates = re.findall(r"fps (\d+) .* refused 0 unanswered 0", run.text(log))
            if len(rates) > 4:
                assert int(rates[-1]) >= 25, f"{rates[-1]} pictures a second"
                return f"{rates[-1]} a second"
            time.sleep(0.2)
        raise AssertionError(f"the split showed nothing: {run.text(log)[-200:]}")

    # Rex: the split is a pane of the caller's tab.
    log, first, again = run.evidence("split-rex.log"), run.evidence("split-1.out"), run.evidence("split-2.out")
    window = tab("verify-limtui-split", (
        f"export TMPDIR={tmp}; LIMTUI_LOG={log} {binary} demo --split right > {first} 2>&1; "
        f"sleep 3; {binary} demo --split right > {again} 2>&1; sleep 60"))
    try:
        def rex_split():
            told = said(first)
            assert told["says"] == "shown" and told["terminal"] == "rex", told
            assert panes(window) == ["verify-limtui-split", "limtui"], panes(window)
            return draws(log)
        run.check("split-rex", rex_split)

        def once():
            told = said(again)
            assert told["already"] is True, told
            assert len(panes(window)) == 2, panes(window)
        run.check("split-once", once)

        def closes():
            closed = json.loads(subprocess.run([binary, "close", "demo"], capture_output=True, text=True,
                                               env={**os.environ, "TMPDIR": str(tmp)}).stdout)
            assert closed["ids"] == ["demo"], closed
            end = time.time() + 10
            while len(panes(window)) > 1 and time.time() < end:
                time.sleep(0.2)
            assert panes(window) == ["verify-limtui-split"], panes(window)
        run.check("split-close", closes)

        def replaces_leftover():
            # A view that outlived its closed pane: registered as showing, in
            # a pane Rex no longer has. Asked again, limtui ends it and opens
            # a split, where it once said "already shown" and opened none.
            # Where views listen, as limtui picks it: under /tmp where the
            # socket's path would be too long.
            folder = tmp / f"limtui-shown-{os.getuid()}"
            if len(str(folder)) + 16 > 100:
                folder = Path("/tmp") / f"limtui-shown-{os.getuid()}"
            folder.mkdir(mode=0o700, exist_ok=True)
            # A view answers on `<pid>.sock` what it shows, and closes when asked.
            listens = ("import json, os, socket, sys\n"
                       "path = os.path.join(sys.argv[1], f'{os.getpid()}.sock')\n"
                       "s = socket.socket(socket.AF_UNIX); s.bind(path); s.listen()\n"
                       "print('listening', flush=True)\n"
                       "while True:\n"
                       "    c, _ = s.accept(); asked = c.makefile().readline().strip()\n"
                       "    if asked == 'about':\n"
                       "        c.sendall((json.dumps({'id': 'demo', 'pid': os.getpid(), 'state': 'showing',\n"
                       "            'terminal': 'rex', 'pane': 'block:00000000-0000-0000-0000-000000000000'}) + '\\n').encode())\n"
                       "    elif asked == 'close':\n"
                       "        c.sendall(b'{}\\n'); os.unlink(path); sys.exit(0)\n"
                       "    c.close()\n")
            leftover = subprocess.Popen([sys.executable, "-I", "-c", listens, str(folder)],
                                        stdout=subprocess.PIPE, text=True)
            try:
                assert leftover.stdout.readline().strip() == "listening"
                third = run.evidence("split-3.out")
                subprocess.run(["rex", "run", "--focus=false", "--shell=none", "--split", "below",
                                "-b", first_pane(window), "--", "sh", "-c",
                                f"TMPDIR={tmp} {binary} demo --split right > {third} 2>&1; sleep 30"], capture_output=True)
                told = said(third)
                assert told["already"] is False, told
                assert leftover.wait(timeout=5) is not None, "the leftover view was left running"
                subprocess.run([binary, "close", "demo"], capture_output=True, env={**os.environ, "TMPDIR": str(tmp)})
            finally:
                leftover.kill()
        run.check("split-replaces-leftover", replaces_leftover)
    finally:
        subprocess.run(["rex", "window", "close", window], capture_output=True)

    # tmux, in Rex: tmux shows no pictures, so they pass through it to Rex.
    if shutil.which("tmux") is None:
        return run.skip("split-tmux", "no tmux")
    server = f"verify-limtui-{os.getpid()}"
    log, out = run.evidence("split-tmux.log"), run.evidence("split-tmux.out")
    window = tab("verify-limtui-tmux", f"tmux -L {server} new-session -s v")
    try:
        def tmux_split():
            tmux = lambda *words: subprocess.run(["tmux", "-L", server, *words], capture_output=True, text=True)
            end = time.time() + 10
            while tmux("has-session", "-t", "v").returncode and time.time() < end:
                time.sleep(0.2)
            tmux("set", "-g", "allow-passthrough", "on")
            tmux("send-keys", "-t", "v", f"TMPDIR={tmp} LIMTUI_LOG={log} {binary} demo --split right > {out} 2>&1", "Enter")
            told = said(out)
            assert told["says"] == "shown" and told["terminal"] == "tmux", told
            listed = tmux("list-panes", "-t", "v", "-F", "#{pane_current_command}").stdout.split()
            assert listed[-1] == "limtui", listed
            return draws(log)
        run.check("split-tmux", tmux_split)
    finally:
        subprocess.run(["tmux", "-L", server, "kill-server"], capture_output=True)
        subprocess.run(["rex", "window", "close", window], capture_output=True)


# Below: real machines, by name only. They cost minutes.


@contextlib.contextmanager
def machine(run, kind, lim_kind):
    """A machine started with lim, as an agent starts one, shown by its id,
    and deleted with lim after: limtui leaves it running when it closes."""
    made = json.loads(run.command(
        "lim", lim_kind, "create", "--json", "--quiet", "--no-open",
        "--inactivity-timeout", "5m", "--hard-timeout", "15m",
        *(["--no-connect"] if lim_kind == "android" else []), timeout=600))
    made = made.get("instance", made)
    id = made["metadata"]["id"]
    lim = lambda *words: run.command("lim", lim_kind, *words, "--id", id)
    lim.id = id
    # Every lim limtui runs is written down: past the start, it asks the
    # machine's own API.
    shim, calls = run.evidence(f"{kind}-lim"), run.evidence(f"{kind}-lim-calls.txt")
    shim.mkdir(exist_ok=True)
    (shim / "lim").write_text(f'#!/bin/sh\necho "$*" >> "{calls}"\nexec "{shutil.which("lim")}" "$@"\n')
    (shim / "lim").chmod(0o755)
    env = {"PATH": f"{shim}:{os.environ['PATH']}"}
    try:
        with run.view("open", id, name=kind, env=env) as t:
            begun = time.time()
            t.picture(120)
            run.check(f"{kind}-picture", lambda: f"{time.time() - begun:.0f} s after it was asked for")
            size = t.wait(lambda: re.findall(r" (\d+)x(\d+) as ", run.log(kind)), 5, "the device's size")[-1]
            t.screen_in = screen_in(lim_kind, tuple(map(int, size)))
            yield t, lim
            t.save(run.evidence(f"{kind}.png"))

            def left_running():
                t.quit(30)
                state = json.loads(run.command("lim", lim_kind, "get", id, "--json", "--no-create", "--no-daemon"))
                state = state.get("instance", state)["status"]["state"]
                assert state == "ready", f"closing the view left it {state}"
            run.check(f"{kind}-left-running", left_running)

            def lim_once():
                said = run.text(calls).splitlines()
                assert said == [f"{lim_kind} get {id} --json --no-create --no-daemon"], \
                    f"limtui ran lim {len(said)} times: {said[:5]}"
            run.check(f"{kind}-lim-once", lim_once)
    finally:
        run.command("lim", lim_kind, "delete", id, "--quiet")


def labels(tree):
    """Every element with a label and a frame, whatever the tree's shape."""
    todo, found = [json.loads(tree)], []
    while todo:
        node = todo.pop()
        if isinstance(node, list):
            todo += node
        elif isinstance(node, dict):
            todo += node.values()
            name = node.get("AXLabel") or node.get("label") or node.get("name")
            frame = node.get("frame") or node.get("bounds")
            if name and isinstance(frame, dict):
                found.append((name, frame))
    return found


# A page that says how many fingers it felt at once, and how far apart the
# last two went against where they started. It takes the touches itself, so
# Safari does not zoom.
PINCH_PAGE = """<!doctype html>
<meta name="viewport" content="width=device-width, initial-scale=1, user-scalable=no">
<style>html, body { margin: 0; height: 100%; touch-action: none } h1 { font: 32px sans-serif; padding: 40px }</style>
<h1 id="said">fingers 0</h1>
<script>
  let most = 0, first = null, scale = 1
  const apart = t => Math.hypot(t[0].clientX - t[1].clientX, t[0].clientY - t[1].clientY)
  const felt = e => {
    e.preventDefault()
    most = Math.max(most, e.touches.length)
    if (e.touches.length === 2) first === null ? (first = apart(e.touches)) : (scale = apart(e.touches) / first)
    said.textContent = `fingers ${most} scale ${scale.toFixed(2)}`
  }
  for (const kind of ["touchstart", "touchmove"]) addEventListener(kind, felt, { passive: false })
</script>
"""


@contextlib.contextmanager
def served(run, lim, page):
    """`page` served from this computer, at the address the simulator reaches it by."""
    import http.server, threading
    folder = run.evidence("served")
    folder.mkdir(exist_ok=True)
    (folder / "index.html").write_text(page)
    class Quiet(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *_):
            pass
    handler = lambda *a: Quiet(*a, directory=str(folder))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with open(run.evidence("reverse.log"), "w") as log:
        tunnel = subprocess.Popen(
            ["lim", "ios", "reverse", f"57090:{server.server_address[1]}", "--id", lim.id, "--no-detach"],
            stdout=log, stderr=subprocess.STDOUT)
    try:
        # The simulator reaches it at the address lim says, not at localhost.
        end, said = time.time() + 30, ""
        while not (at := re.search(r"Remote endpoint: (\S+)", said)) and time.time() < end:
            assert tunnel.poll() is None, f"lim ios reverse ended: {said[-200:]}"
            time.sleep(0.5)
            said = run.text(run.evidence("reverse.log"))
        assert at, f"lim ios reverse said no address: {said[-200:]}"
        yield f"http://{at[1]}/"
    finally:
        tunnel.terminate()
        with contextlib.suppress(subprocess.TimeoutExpired):
            tunnel.wait(10)
        server.shutdown()


def iphone(run):
    with machine(run, "iphone", "ios") as (t, lim):
        def tree():
            text = lim("element-tree", "--json")
            run.evidence("iphone-tree.json").write_text(text)
            return labels(text)

        def see(label, seconds=10):
            end = time.time() + seconds
            while time.time() < end:
                if any(label == name for name, _ in tree()):
                    return
                time.sleep(0.5)
            raise AssertionError(f"no {label} among {[n for n, _ in tree()][:15]}")

        def tap():
            see("Settings", 20)
            here = tree()
            screen = max((f for _, f in here), key=lambda f: f["width"] * f["height"])
            f = next(f for n, f in here if n == "Settings")
            t.click((f["x"] + f["width"] / 2) / screen["width"], (f["y"] + f["height"] / 2) / screen["height"])
            see("General")

        def scroll():
            before, at = t.shown, time.time()
            for _ in range(4):
                t.drag((0.5, 0.75), (0.5, 0.25))
            see("Developer")
            rate = (t.shown - before) / (time.time() - at)
            return f"{rate:.0f} pictures a second"

        def home():
            t.send("\x1b[H")
            see("Calendar")

        def said(prefix, seconds=10):
            end = time.time() + seconds
            while time.time() < end:
                found = [name for name, _ in tree() if name.startswith(prefix)]
                if found:
                    return found[0]
                time.sleep(0.5)
            raise AssertionError(f"no {prefix}… among {[n for n, _ in tree()][:15]}")

        def pinch():
            with served(run, lim, PINCH_PAGE) as url:
                lim("open-url", url)
                said("fingers 0", 30)
                # Alt and the left button, spreading out from the middle.
                t.mouse(8, 0.4, 0.45)
                for step in range(1, 21):
                    time.sleep(0.03)
                    t.mouse(40, 0.4 - 0.01 * step, 0.45 - 0.01 * step)
                t.mouse(0, 0.2, 0.25, up=True)
                felt = said("fingers 2")
                t.save(run.evidence("iphone-pinch.png"))
                scale = float(felt.split()[-1])
                assert scale > 2, f"the page felt two fingers but only {felt}"
                return felt

        def inspector():
            # Read from the machine's API, as Limrun's console reads it.
            t.wait(lambda: re.search(r"iPhone \d+", t.text()), 15, "the model's name, from the device")
            t.press("Logs")
            t.wait(lambda: re.search(r"\d\d:\d\d:\d\d [A-Z] \S", t.text()), 15, "the device's log")
            t.press("Perf")
            t.wait(lambda: "CPU" in t.text(), 10, "the apps' numbers")
            assert "ended" not in t.text(), "a stream ended"
            t.press("Stats")

        run.check("iphone-inspector", inspector)
        run.check("iphone-tap", tap)
        t.save(run.evidence("iphone-settings.png"))
        run.check("iphone-scroll", scroll)
        run.check("iphone-home-key", home)
        run.check("iphone-pinch", pinch)


def windows(run):
    with machine(run, "windows", "windows") as (t, lim):
        def notepad():
            # The id goes before the `--`, after which all is the command.
            run.command("lim", "windows", "run", "--id", lim.id, "--", "Start-Process notepad")
            end = time.time() + 20
            while time.time() < end:
                tree = lim("ax", "tree", "--json")
                run.evidence("windows-tree.json").write_text(tree)
                if "Notepad" in tree:
                    return
                time.sleep(0.5)
            raise AssertionError("Notepad did not open")

        def types():
            t.click(0.5, 0.5)
            time.sleep(0.5)
            t.send("Hello, Lim_View 42!\rsecond lineX\x7f")
            time.sleep(1.5)
            tree = lim("ax", "tree", "--json")
            run.evidence("windows-typed.json").write_text(tree)
            t.save(run.evidence("windows-typed.png"))
            assert "Hello, Lim_View 42!" in tree, "the text is not in the window"
            assert "second line" in tree and "lineX" not in tree, "Enter or Backspace went missing"

        def shortcuts():
            before = lim("ax", "tree", "--json")
            assert "Lim_View" in before, "there is no text to delete"
            t.send("\x01")  # Ctrl+A
            time.sleep(0.3)
            t.send("\x1b[3~")
            time.sleep(1)
            tree = lim("ax", "tree", "--json")
            assert "Lim_View" not in tree, "Ctrl+A and Delete left the text there"

        notepad()  # Without it the checks below would prove nothing.
        run.check("windows-typing", types)
        run.check("windows-shortcuts", shortcuts)


FREE = {"picture": picture, "console": console, "input": input, "machines": machines, "pipe": pipe, "rex": rex, "split": split}
PAID = {"iphone": iphone, "windows": windows}
