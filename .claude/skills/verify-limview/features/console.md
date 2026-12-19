# The console

Limrun's console around the picture, as its web page lays it out, less its
list of machines (a view shows one): a header with the machine's name or
model, whether it runs, its id where there is room, and buttons (on a phone
Back and Recents on Android, Home, Rotate, Inspect, Sound, Record, Open;
then Screenshot, Connect, Inspector, Close), an
inspector (dragged wider by its edge) with Limrun's tabs in Limrun's order:
Console (one app's output, the app chosen from the device's list), Events
(what is done on the device, by anyone, and limview's own notes), Network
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
- `console-stream` Stats tells how the stream does, as Limrun's console
  does: the screen's size, frames a second, dropped frames, round trip,
  bitrate, buffer delay, freezes and sound; none of limview's workings.
- `console-inspector` hiding the inspector gives the picture its room, and
  showing it gives it back.
- `console-events` the Events tab lists what happened in plain words; how it
  connects is in the log only.
- `console-screenshot` Screenshot saves the framed picture as a PNG where
  limview runs, opens it at once, and the footer says where it is: a link
  that opens it again.
- `console-taps` a tap on the picture still reaches the device.
- `console-close` Close ends the view.
- `plain-fills` with `--plain` the picture has all of the terminal.

Checked by hand on real machines, 2026-12-19 (each deleted after):

- iPhone: model, Sound, Logs, Open a web address, Inspect (hover and choose),
  Record, a broken app's install error, a lost connection made again,
  Rotate (the picture turned and touches landing on the turned screen), the
  clipboard both ways (`lim ios clipboard`, read when the window is left).
- Android: Inspect, Logs, Back, Home, Recents, Rotate both ways, Open,
  typing. Android closes the control channel at Limrun's clipboard and
  rotate messages: limview types pastes and turns it by its own setting.
- Gradle build machine: its details, a command's log as it ran, and its
  state when deleted.
- Xcode build machine, 2026-12-19, as Limrun's Build logs page: a passing
  build of a small XcodeGen app, then a failing one, each told by one
  notification ("Build succeeded #1 took 4s", "Build failed #2 took 1s
  (exit 65)"); Build activity listed ✗ #2 (exit 65) over ✓ #1, with their
  times; reopening the view told nothing. The errors button went to the first error; a click on the
  path in `[x] …/workspaces/tiny/Tiny/TinyApp.swift:6:28` opened this
  computer's copy in vim, in a tmux split beside, at line 6. Choosing #1
  fetched its log by id; Copy took its 238 lines; Save wrote the file and
  opened less below; `/missing` found 1 of 4, n the next; the wheel stopped
  at line 1 however far it went up. `lim xcode logs` gives a build's
  xcodebuild summary (`** BUILD FAILED **`) on stderr when followed: the
  status comes from `--json` instead.
- Build machines' own stream, 2026-12-19, as Limrun's page reads it, with
  the machine's token: `/exec/active/events?encoding=json` says 404 ("no
  builds exist") while none runs, and while one runs tells `meta` (its id),
  `command`, `stdout`, `stderr` (the `** BUILD FAILED **` summary among
  them) and `exitCode` (0, 65), then closes; `/exec/<id>/events` tells a
  finished build again whole, in half a second, after later builds too.
  The view asks `lim` once as it opens, then follows the stream: idle for
  20 s it ran no `lim logs` at all, only `lim get` for the machine's state
  each 10 s; both builds were told by notification, and #1 chosen after
  reopening came from the machine, not `lim`. Not seen: a Gradle machine's
  stream (Limrun's page reads it the same way).
- Limrun's list of builds, 2026-12-19: the console lists them from the
  account API, `GET https://api.limrun.com/v1/xcode_instances/<id>/build_logs`
  (Gradle: `gradle_instances`), which `lim xcode logs` also asks; the
  machine's own token opens it (as a Bearer header or `?token=`). Each
  build: id, status, exit code, start and end, build time, error, and a
  short-lived link to its whole log in Limrun's storage (no token in it).
  Two builds made before the view opened were listed, ✗ #2 and ✓ #1, with
  no `lim` call and no notification; a 2 s build, too short for the live
  stream (asked each 3 s), came from the list, asked again each 5 s: told
  5 s after it ended. limview keeps no file of builds.
- iPhone sound, 2026-12-19: a song played in Safari came out of the Mac's
  speakers, and Stats said "playing". It needs the offer to say
  `speakerAudio: true`, as Limrun's viewer does: without it no sound comes,
  and Stats says "nothing comes".
- Android sound, 2026-12-19: the same song, played in Chrome, came out of
  the Mac's speakers; Stats said "playing".
- Windows sound, 2026-12-19: Edge played the song, but the machine answers
  with video alone, so no sound can come. limview hides Sound when the
  answer has no audio, and Stats says "none from this machine".
  Limrun's own console shows a Sound button there, but with it on its page
  got no audio track either (checked in the browser, the same day).
- macOS sound, 2026-12-19: Safari played the song; the machine answers with
  audio, but it is silent, in limview ("on, silent") and in Limrun's own
  console alike (its page's audio peaked at 0).
- Inspector tabs, iPhone, 2026-12-19: Console listed the device's apps and
  followed Safari (which logs nothing); Events showed an agent's
  `lim ios open-url` as "Command openUrl http" and a click on the picture
  as "Tap (568, 842) 65ms"; Network showed the three requests Safari made
  through `lim ios tunnel --selector localhost:8080` to a server on this
  computer; Connect copied the `set-instance` command whole, the token
  never on screen nor in the log. The tabs wrapped to a second row.
- Android, the same day: `lim android` has no `list-apps`; the device lists
  its apps itself over its socket (`listApps`), as Limrun's console asks.
- The stream's token opens none of the machine's API (403 for events, app
  logs, performance and the tunnel); the machine's token, which `lim get`
  gives, opens all of them. limview asks `lim` for it once, with the
  stream's, and keeps it in memory only.
- Build machines: Limrun's console lists past builds from the account's
  API (`listBuildLogs`), which only `lim` holds a key to, and `lim … logs`
  gives the active or latest build alone; limview shows that one.
- Terminal additions, Android, 2026-12-19: `am crash com.android.chrome`
  gave one notification, "com.android.chrome crashed" (its sub-processes
  folded into the app), and none for a crash from before the view opened:
  `lim android logcat` gives its whole buffer first (250,000 lines, with no
  pause to tell old from new), so a crash counts only from the device's
  time when the log began (`date`, run on the device). Save on Logs wrote the file
  where limview runs, kept writing to it, and opened `less +F` on it in a
  tmux split below. An iPhone's syslog starts at the moment it is asked
  for, so it needs no such gate.
- Not seen: an iPhone app crashing (lldb in Limrun's sandbox cannot see
  the simulator's apps, so none was made to; the words matched are
  launchd's "exited due to SIG…" and runningboard's "Process exited …
  domain:signal", SIGKILL and SIGTERM left out as a close), a build ending
  with its notification, a recording opened when stopped, a HAR file saved
  from real requests, the notification seen on the screen (sent by
  osascript in tmux; OSC 9 or kitty's OSC 99 where the terminal shows it).
- Not seen: Perf with numbers (it lists only apps you installed, and none
  was), an app's output with lines in it, an app installed for real.

## How to get to it (user POV)

- Run `limview demo`, or any command that shows a machine. `--plain` for
  the picture alone.

## Driving it with verify

Preconditions: none.

- Run `$V run console`. Proof: `console.txt`, the screen's text;
  `console.png`, the picture; the saved `limview-demo-….png`; `console.log`.

## Gotchas

- The simulated terminal keeps text, not colours: the theme is checked by
  eye, in a real terminal.
- limview's own workings (the picture's size, how it is drawn, draw and
  terminal time) are in the log `LIMVIEW_LOG` names, each second.
- Direct endpoints, 2026-12-19: what `lim` read for limview is read from
  the machine's API, with the token in an `Authorization: Bearer` header,
  through one HTTP client for the whole view. The paths are those
  `@limrun/api` 0.102.0 reads; Limrun documents the token, `apiUrl` and the
  account API, not the paths, and has no Rust SDK (TypeScript covers all;
  Python and Go the account API). No `lim` fallback: `lim` calls the same
  API, so it fails when the API does.
  - iPhone: the control socket is `apiUrl` + `/signaling`; `deviceInfo`
    gives "iPhone 16 Pro", `streamSyslog` the log (~2 lines a second while
    idle), `simctl pbpaste`/`pbcopy booted` the clipboard (`stdin` base64,
    output in `simctlStream` pieces, the last with `exitCode`).
  - Android: the control socket is `apiUrl` + `/ws`; `adbShell` runs
    `date` and `getprop` (output base64). The log is `POST /logcat`
    `{"args": ["-T", "1000"]}`, then `/logcat/<run>/events`
    (`{ts, lines}`), and `DELETE /logcat/<run>` after: the newest 1000
    lines, not the 250,000 of the whole buffer. An app's output needs
    `startAppLogCapture` (one at a time: "already active for <app>"), then
    `/session/applogs/events` (`{ts, line}`); it held system lines while
    the app was not running, as `lim android app-log --follow` shows.
  - iPhone and Mac app output: `/app-logs/stream?bundleId=`, a line an
    event. Perf: `/session/performance/events`, its history first, then a
    `replayed` event; no samples while none of your apps runs, as with
    `lim … perf`.
  - The account API (`api.limrun.com/v1/<kind>_instances/<id>`) answers
    the machine's own token: 200 and the record, and after deletion still
    200 with `terminated` and `UserRequested`.
  - Live, an iPhone made 1 `lim` call in a whole session (logs, perf, an
    app's output, events, taps, the clipboard both ways); an Android 1 a
    view (logs, a crash told, apps switched in Console, its capture stopped
    on close); an Xcode machine 1 (a build streamed and told, the state
    polled, Terminated shown once deleted). Switching apps first failed:
    the old reader cleared the record of its capture before its stop was
    done; start and stop now hold the lock throughout.
- Saves and the build view's loop, 2026-12-19: screenshots, recordings,
  saved logs and HAR files go to `~/Downloads/limview` (made when first
  needed), or to `LIMVIEW_SAVES`, which the free journeys set to their own
  folder; `console-screenshot` and `saves-its-recording-*` check the file
  lands there. A build log's source path still opens from the folder
  limview runs in. The build view holds its state in its loop alone:
  threads ask Limrun or the machine and send what they got (`Msg`), as
  the device view's do, so no lock is shared and the relist after a build is a
  time the loop keeps. Xcode, 23:36–23:37: a build before opening listed,
  #2 failing told by the stream with its notice, #1 fetched when chosen and
  saved to `~/Downloads/limview`, and #3, made while open, told too.
