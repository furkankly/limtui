# The console

Limrun's console around the picture, as its web page lays it out, less its
list of machines (a view shows one): a header with limtui's mark and name
at its left (where they cost no button and no button's name), the machine's name or
model, whether it runs, its id where there is room, and buttons (on a phone
Back and Recents on Android, Home, Rotate, Inspect, Sound, Record, Open;
then Screenshot, Connect, Inspector, Close), an
inspector (dragged wider by its edge) with Limrun's tabs in Limrun's order:
Console (one app's output, the app chosen from the device's list), Events
(what is done on the device, by anyone, and limtui's own notes), Network
(the requests a `lim … tunnel` carries), Perf (each app's CPU and memory;
one app's charts of its last ten minutes, as Limrun's Performance tab),
Stats; then the phone's whole log, the element under the pointer while
inspecting, and Connect (Limrun's `set-instance` and `claude mcp add`
commands, the token hidden on screen and copied whole by a click). Tabs that
do not fit go on a second row. A footer that takes a web address or an app's path after
Open. Keys all go to the machine, and a paste is typed on it; the console
takes the mouse outside the picture. The inspector shows only where the
picture stays nearly as large beside it, until a click shows or hides it. A build
machine (`xcode_…`, `gradle_…`) shows its state and its log instead.
`--plain` draws the picture alone.

## Sub-features

- `console-reads` its words are on the screen, the frames a second among them.
- `console-mark` limtui's mark is sent once, at a cell's height and three
  columns wide, and placed at the header's left before `limtui  │  `.
- `console-stream` Stats tells how the stream does, as Limrun's console
  does: the screen's size, frames a second, dropped frames, round trip,
  bitrate, buffer delay, freezes and sound; none of limtui's workings.
- `console-inspector` hiding the inspector gives the picture its room, and
  showing it gives it back.
- `console-events` the Events tab lists what happened in plain words; how it
  connects is in the log only.
- `console-hover` a header button under the pointer says its name and what it
  does in the footer; off the buttons, the footer's hint is back.
- `console-screenshot` Screenshot saves the framed picture as a PNG in
  `~/Downloads/limtui` (`LIMTUI_SAVES` where set), opens it at once, and
  the footer says where it is: a link that opens it again.
- `console-taps` a tap on the picture still reaches the device.
- `console-mark-resize` a resize, which clears the screen, places the mark
  again without sending it again.
- `console-close` Close ends the view.
- `plain-fills` with `--plain` the picture has all of the terminal, and no
  mark.

Checked by hand on real machines, 2026-12-19 (each deleted after):

- iPhone: its model; Sound (from Safari, out of this computer's speakers);
  Logs; Perf; Open a web address; Inspect (hover and choose); Record; a
  broken app's install error; a lost connection made again; Rotate (the
  picture turned, touches landing on the turned screen); the clipboard both
  ways, read when the window is left. Console listed the device's apps and
  followed Safari; Events showed an agent's `lim ios open-url` and a tap
  ("Tap (568, 842) 65ms"); Network showed the requests Safari made through
  `lim ios tunnel` to a server on this computer; Connect copied the
  `set-instance` command whole, the token never on screen nor in the log.
- Android: Inspect, Logs, Back, Home, Recents, Rotate both ways (its
  `user_rotation` 0, 1, 0), Open, typing, Sound (from Chrome). Console
  switched between apps; its capture stopped on close. `am crash
  com.android.chrome` gave one notification, "com.android.chrome crashed",
  and none for a crash from before the view opened. Save on Logs wrote the
  file, kept writing to it, and opened `less +F` on it in a split below.
- Mac: the picture; Open a web address started Safari on it. Sound: the
  machine answers with audio, but silent, in Limrun's console too.
- Windows: no audio in the machine's answer, so Sound is hidden and Stats
  says "none from this machine" (Limrun's console gets none either).
- Xcode build machine: two builds made before the view opened listed, with
  no notification; a passing then a failing build each told once ("Build
  succeeded #1 took 4s", "Build failed #2 took 1s (exit 65)"); a 2 s build,
  too short for the stream, told from the list. The errors button went to
  the first error; a click on `[x] …/workspaces/tiny/Tiny/TinyApp.swift:6:28`
  opened this computer's copy in vim, in a split, at line 6. Choosing an
  older build fetched its log; Copy took its 238 lines; Save wrote it to
  `~/Downloads/limtui` and opened less below; `/missing` found 1 of 4, n
  the next; deleting the machine showed Terminated (UserRequested).
- Gradle build machine: its details, a command's log as it ran, its state
  when deleted. Not seen: a Gradle build in the build view.
- Not seen: an iPhone app crashing (lldb in Limrun's sandbox cannot see the
  simulator's apps; the words matched are launchd's "exited due to SIG…"
  and runningboard's "Process exited … domain:signal", SIGKILL and SIGTERM
  left out as a close); a recording opened when stopped; a HAR file of real
  requests; Perf with numbers (it lists only apps you installed); an app
  installed for real.

## How to get to it (user POV)

- Run `limtui demo`, or any command that shows a machine. `--plain` for
  the picture alone.

## Driving it with verify

Preconditions: none.

- Run `$V run console`. Proof: `console.txt`, the screen's text;
  `console.png`, the picture; the saved `limtui-demo-….png`; `console.log`.

## Gotchas

- The simulated terminal keeps text, not colours: the theme is checked by
  eye, in a real terminal.
- limtui's own workings (the picture's size, how it is drawn, draw and
  terminal time) are in the log `LIMTUI_LOG` names, each second.
- `lim` is asked once, `get`, as the view opens: it gives the machine's
  API address and its token, which stays in memory only. The stream's own
  token opens none of the API (403). Everything else is read from the
  machine's API with the token in an `Authorization: Bearer` header,
  through one HTTP client; `lim` still installs an app and saves a
  recording (an upload and a download). No `lim` fallback, connecting
  again included: `lim` calls the same API. The paths are those `@limrun/api` 0.102.0 reads: Limrun
  documents the token, `apiUrl` and the account API, not the paths.
  - The account API, `api.limrun.com/v1/<kind>_instances/<id>`: the
    machine's record (still 200 after deletion, `terminated`), and for a
    build machine `/build_logs`: its builds, each with a short-lived link to
    its whole log in Limrun's storage (no token in it).
  - iPhone: the control socket is `apiUrl` + `/signaling`: `deviceInfo`,
    `streamSyslog`, `simctl pbpaste`/`pbcopy booted` (output in
    `simctlStream` pieces, the last with `exitCode`).
  - Android: the control socket is `apiUrl` + `/ws`: `adbShell` (`date`,
    `getprop`, Rotate's settings). The log: `POST /logcat` `{"args": ["-T",
    "1000"]}`, `/logcat/<run>/events`, then `DELETE /logcat/<run>`: the
    newest 1000 lines, not the whole buffer of 250,000. A crash counts only
    from the device's time when the log began. An app's output needs
    `startAppLogCapture`, one app at a time ("already active for <app>"),
    then `/session/applogs/events`. The view knows which watch started
    the capture it has: an older reader ending never stops a newer one's.
  - Mac and Windows: a web address opens with `POST /exec` (`{"command":
    "run", "commandLine": …}`), then `/exec/<id>/events` to its exit code.
  - iPhone and Mac app output: `/app-logs/stream?bundleId=`. Perf:
    `/session/performance/events`, its history first, then `replayed`.
  - Build machines: `/exec/active/events?encoding=json` says 404 while
    none runs, and while one runs tells `meta` (its id), `command`,
    `stdout`, `stderr` and `exitCode`; `/exec/<id>/events` tells a finished
    build again whole. The view asks for the list as it opens, 2 s after a
    build ends, and each 5 s; a build ends once, whatever a later list says
    (`spec/builds.spock`).
- Sound needs the offer to say `speakerAudio: true`, as Limrun's viewer
  does: without it no sound comes.
- A machine's stream token lets an Android take input and nothing else: it
  closes the control channel at Limrun's clipboard message, its log saying
  "Closing stream-only control channel: type 9 is not input". limtui streams
  with the machine's own token, and with the stream token only where the
  record has none; Limrun's console streams with a token of its own. An
  Android takes the rotate message and does not turn: limtui turns it by its
  own setting (2026-12-21).
- An Android's first address can be a private one the relays cannot reach:
  WebRTC says the connection Failed 15 ms into its checks, while the routes
  that work are still on their way, and recovers by itself 15 ms later.
  Before the control channel opens limtui waits a Failed out, as Limrun's
  viewer does, till the 20 s deadline; and a first connection that showed
  nothing is tried three times in all, as Limrun's viewer tries it
  (`spec/reconnect.spock`). Before, about one start in three failed
  (2026-12-21).
- An iPhone's syslog starts when it is asked for; Android's log gives old
  lines first, so its crashes count from the device's time.
- No lock anywhere: each view holds its state in one loop. The device
  view's loop owns the console, what is held down and the streams' lines;
  the picture's thread owns the terminal and writes everything to it, in
  order. Threads ask Limrun or the machine and send what they got. The
  build view works the same way.
