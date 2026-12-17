# The picture

The device's screen, drawn live in the terminal: as large as fits, in the
middle, in its own shape and colours.

## Sub-features

- `picture-colours` the colours are the device's.
- `picture-fits` it fills the height or the width, keeps its shape, is centred.
- `picture-pace` at least 50 of the 60 pictures filmed each second are drawn.
- `picture-delay` under 200 ms from filmed to drawn, the encoder included.
- `picture-resize` it refits when the terminal changes size.
- `rex-shows` a real terminal takes the pictures and refuses none.

## How to get to it (user POV)

- Run `sidescreen demo`, or any command that shows a machine.

## Driving it with verify

Preconditions: none.

- **All but the last.** Run `$V run picture`. Proof: `picture.png`, red over
  blue with a white bar, and `demo.log`.
- **A real terminal.** Inside a Rex pane run `$V run rex`. A background tab
  opens and closes. Proof: `rex.log`.

## Gotchas

- A real device sends a new picture only when its screen changes, so a low
  number there is not slowness. Measure while it scrolls.
- Nothing here judges flicker. A person has to look.
