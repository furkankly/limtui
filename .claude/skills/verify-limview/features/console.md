# The console

Limrun's console around the picture, as its web page lays it out: a sidebar
naming the machine, a header with its name, whether it runs, and buttons
(Home on a phone, Screenshot, Sidebar, Inspector, Close), an inspector with
the numbers of each second and the events, and a footer. Keys all go to the
machine; the console takes the mouse outside the picture. A panel shows only
where the picture stays nearly as large beside it, until a click shows or
hides it. `--plain` draws the picture alone.

## Sub-features

- `console-reads` its words are on the screen, the frames a second among them.
- `console-inspector` hiding the inspector gives the picture its room, and
  showing it gives it back.
- `console-events` the Events tab lists what happened.
- `console-screenshot` Screenshot saves the framed picture as a PNG where
  limview runs, and the footer names it.
- `console-taps` a tap on the picture still reaches the device.
- `console-close` Close ends the view.
- `plain-fills` with `--plain` the picture has all of the terminal.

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
- Inside tmux the terminal never answers for a picture, so the inspector says
  the terminal's time is untold.
