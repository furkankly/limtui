"""The journeys. Each takes a Run and records one line per check."""
import contextlib, json, os, re, signal, socket, struct, subprocess, time
from pathlib import Path

from terminal import Terminal

# The pretend phone's: red above, blue below, a white bar going down.
RED, BLUE = (254, 0, 0), (0, 0, 253)


def near(seen, wanted, by=12):
    return all(abs(a - b) <= by for a, b in zip(seen, wanted))


def picture(run):
    """The pretend phone: is what it films what is drawn?"""
    with run.view("demo") as t:
        t.picture()

        def colours():
            for _ in range(40):
                upper, lower = t.colour(0.5, 0.3), t.colour(0.5, 0.8)
                if near(upper, RED) and near(lower, BLUE):
                    return
                time.sleep(0.05)
            raise AssertionError(f"red over blue is drawn as {upper} over {lower}")

        def fits():
            (_, w, h), (tw, th) = t.frame, t.size
            assert h == th, f"{h} pixels high in a terminal of {th}"
            assert abs(w / h - 1206 / 2622) < 0.005, f"{w}x{h} is not the phone's shape"
            middle = t.at[0] + w / 2
            assert abs(middle - tw / 2) <= t.CELL[0], f"its middle is at {middle} of {tw}"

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
            t.resize(60, 80)
            t.wait(lambda: t.frame[1] == 600 or t.frame[1] == 598, 3, "picture in the new width")
            assert t.at[1] > 0, "it is not in the middle of the taller terminal"
            t.resize(140, 80)
            t.wait(lambda: t.frame[2] == 1600, 3, "picture in the old size")

        run.check("picture-colours", colours)
        run.check("picture-fits", fits)
        run.check("picture-pace", pace)
        run.check("picture-delay", delay)
        run.check("picture-resize", resized)
        t.save(run.evidence("picture.png"))


def touches(run):
    """(action, x, y) for every touch the pretend phone got."""
    for line in re.findall(r"device got \[(.*)\]", run.log("demo")):
        m = bytes(map(int, line.split(", ")))
        if m[0] == 2:
            yield m[1], *struct.unpack_from("<ii", m, 10)


def input(run):
    """The pretend phone writes down what reaches it."""
    with run.view("demo") as t:
        t.picture()
        t.wait(lambda: "control Open" in run.log("demo"), 5, "control channel")

        def got(*message):
            line = f"device got {list(message)}"
            t.wait(lambda: line in run.log("demo"), 2, line)

        def click():
            t.click(0.25, 0.75)
            seen = t.wait(lambda: s if len(s := list(touches(run))) >= 2 else None, 2, "touch")
            assert [a for a, _, _ in seen] == [0, 1], f"not one press and one release: {seen}"
            _, x, y = seen[0]
            far = max(abs(x - 1204 * 0.25), abs(y - 2620 * 0.75))
            assert far <= 3, f"it landed {far:.0f} of the phone's pixels away"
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

        def text():
            t.send("hi ş")
            got(1, 0, 0, 0, 5, *"hi ş".encode())

        def keys():
            for sent, code in (("\r", 66), ("\x7f", 67), ("\x1b[H", 3), ("\x1b[A", 19)):
                t.send(sent)
                got(0, 0, code, *[0] * 11)
                got(0, 1, code, *[0] * 11)

        run.check("input-click", click)
        run.check("input-drag", drag)
        run.check("input-hover", hover)
        run.check("input-text", text)
        run.check("input-keys", keys)

        def restored():
            status = t.quit(3)
            assert status == 0, f"exit status {status}"
            tail = t.output[-400:]
            for mode in (b"\x1b[?1003l", b"\x1b[?1006l", b"\x1b[?25h", b"\x1b[?1049l"):
                assert mode in tail, f"{mode} was not sent"

        run.check("quit-restores", restored)


def machines(run):
    """When is a machine started, and is it always deleted? `lim` is a
    stand-in, so this costs nothing."""

    def asked():
        with contextlib.suppress(FileNotFoundError):
            return (run.stand_in / "asked").read_text().splitlines()
        return []

    def fresh(url):
        (run.stand_in / "asked").unlink(missing_ok=True)
        (run.stand_in / "url").write_text(url)

    did = lambda what: [a for a in asked() if a.startswith(what)]
    env = {"STAND_IN": str(run.stand_in), "PATH": f"{run.scripts}/stand-in:{os.environ['PATH']}"}

    # Takes the connection and says nothing, as a machine that hangs.
    silent = socket.create_server(("127.0.0.1", 0))
    hangs = f"ws://127.0.0.1:{silent.getsockname()[1]}/"

    def plain():
        fresh(hangs)
        with run.view("iphone", env=env, pictures=False) as t:
            status = t.finish(5)
            assert status == 1 and "cannot show the picture" in t.said(), f"{status}: {t.said()}"
        assert not asked(), f"it asked lim for {asked()}"

    def no_terminal():
        fresh(hangs)
        out = subprocess.run([run.binary, "iphone"], env={**os.environ, **env},
                             stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=10)
        assert out.returncode == 1 and "run this in a terminal" in out.stderr, out.stderr
        assert not asked(), f"it asked lim for {asked()}"

    def limits():
        fresh("ws://127.0.0.1:9/")
        with run.view("iphone", env=env) as t:
            assert t.finish(10) == 1, "a machine that cannot be reached is no error"
        line = did("ios create")[0]
        assert "--inactivity-timeout 5m" in line and "--hard-timeout 1h" in line, line
        assert did("ios delete ios_standin_01"), f"not deleted: {asked()}"

    def stopped(number):
        def check():
            fresh(hangs)
            with run.view("iphone", env=env) as t:
                t.wait(lambda: b"\x1b[?1049h" in t.output, 10, "view")
                time.sleep(0.3)
                t.signal(number)
                t.finish(10)
            assert did("ios delete ios_standin_01"), f"not deleted: {asked()}"
        return check

    def quits():
        fresh(hangs)
        with run.view("iphone", env=env) as t:
            t.wait(lambda: b"\x1b[?1049h" in t.output, 10, "view")
            t.quit(10)
        assert did("ios delete ios_standin_01"), f"not deleted: {asked()}"

    def keeps(*words):
        def check():
            fresh(hangs)
            with run.view(*words, env=env) as t:
                t.wait(lambda: b"\x1b[?1049h" in t.output, 10, "view")
                t.quit(10)
            assert not did("ios delete"), f"deleted: {asked()}"
        return check

    def lists():
        fresh(hangs)
        out = subprocess.run([run.binary, "ls"], env={**os.environ, **env},
                             capture_output=True, text=True, timeout=10)
        found = json.loads(out.stdout)
        assert found == [{"id": "ios_standin_01", "kind": "iphone"}], out.stdout

    def secret():
        fresh(hangs)
        with run.view("iphone", env=env) as t:
            t.wait(lambda: b"\x1b[?1049h" in t.output, 10, "view")
            seen = subprocess.run(["ps", "-axo", "command"], capture_output=True, text=True).stdout
            line = [c for c in seen.splitlines() if c.startswith(str(run.binary))]
            assert line and not any("stream" in c or "ws:" in c for c in line), line
            t.quit(10)

    run.check("refuses-plain-terminal", plain)
    run.check("refuses-no-terminal", no_terminal)
    run.check("limits-and-unreachable", limits)
    run.check("deletes-on-quit", quits)
    run.check("deletes-on-closed-pane", stopped(signal.SIGHUP))
    run.check("deletes-on-terminate", stopped(signal.SIGTERM))
    run.check("keeps-with-keep", keeps("iphone", "--keep"))
    run.check("keeps-what-it-opened", keeps("open", "ios_standin_01"))
    run.check("lists-ours", lists)
    run.check("token-not-in-arguments", secret)
    silent.close()


def rex(run):
    """A real terminal, in a background tab that only this run closes."""
    if "REX_BLOCK" not in os.environ or subprocess.run(["rex", "whoami"], capture_output=True).returncode:
        return run.skip("rex-shows", "not in a Rex pane")
    log = run.evidence("rex.log")
    out = subprocess.run(
        ["rex", "run", "--focus=false", "--json", "--shell=none", "--label", "verify-sidescreen",
         "--env", f"SIDESCREEN_LOG={log}", "--", str(run.binary), "demo"],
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


# Below: real machines, by name only. They cost minutes.


@contextlib.contextmanager
def machine(run, kind, lim_kind):
    with run.view(kind, name=kind) as t:
        t.wait(lambda: "Starting" in t.said() or t.frame, 10, "start")
        begun = time.time()
        t.picture(120)
        found = json.loads(run.command(str(run.binary), "ls"))
        ours = [m["id"] for m in found if m["kind"] == kind]
        assert len(ours) == 1, f"which of these is this run's? {ours}"
        lim = lambda *words: run.command("lim", lim_kind, *words, "--id", ours[0])
        lim.id = ours[0]
        try:
            run.check(f"{kind}-picture", lambda: f"{time.time() - begun:.0f} s after it was asked for")
            yield t, lim
            t.save(run.evidence(f"{kind}.png"))
        finally:
            def gone():
                t.quit(30)
                left = run.command(str(run.binary), "ls")
                assert ours[0] not in left, left
            run.check(f"{kind}-deleted", gone)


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

        run.check("iphone-tap", tap)
        t.save(run.evidence("iphone-settings.png"))
        run.check("iphone-scroll", scroll)
        run.check("iphone-home-key", home)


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
            t.send("Hello, Side_Screen 42!\rsecond lineX\x7f")
            time.sleep(1.5)
            tree = lim("ax", "tree", "--json")
            run.evidence("windows-typed.json").write_text(tree)
            t.save(run.evidence("windows-typed.png"))
            assert "Hello, Side_Screen 42!" in tree, "the text is not in the window"
            assert "second line" in tree and "lineX" not in tree, "Enter or Backspace went missing"

        def shortcuts():
            before = lim("ax", "tree", "--json")
            assert "Side_Screen" in before, "there is no text to delete"
            t.send("\x01")  # Ctrl+A
            time.sleep(0.3)
            t.send("\x1b[3~")
            time.sleep(1)
            tree = lim("ax", "tree", "--json")
            assert "Side_Screen" not in tree, "Ctrl+A and Delete left the text there"

        notepad()  # Without it the checks below would prove nothing.
        run.check("windows-typing", types)
        run.check("windows-shortcuts", shortcuts)


FREE = {"picture": picture, "input": input, "machines": machines, "rex": rex}
PAID = {"iphone": iphone, "windows": windows}
