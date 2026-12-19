# The console

Limrun's console around the picture, as its web page lays it out, less its
list of machines (a view shows one): a header with the machine's name or
model, whether it runs, its id where there is room, and buttons (on a phone
Back and Recents on Android, Home, Rotate, Inspect, Sound, Record, Open;
then Screenshot, Inspector, Close), an
inspector (dragged wider by its edge) with the element under the pointer,
the numbers of each second, the events, the phone's log and its apps' CPU
and memory, and a footer that takes a web address or an app's path after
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
  limview runs, opens it at once, and the footer says where it is.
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
- Not seen: Perf with numbers (it lists only apps you installed, and none
  was), an app installed for real.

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
