# The picture

The device's screen, drawn live in the terminal in Limrun's frame for it (the
console's, from @limrun/ui): as large as fits in the console's stage, in its
middle, in its own shape and colours. Only the screen is the device's: a click on the frame does
nothing.

## Sub-features

- `picture-colours` the colours are the device's.
- `picture-fits` the framed device fills the stage's height or width, keeps
  the frame's shape, is centred in it.
- `picture-pace` at least 50 of the 60 pictures filmed each second are drawn.
- `picture-delay` under 200 ms from filmed to drawn, the encoder included.
- `picture-resize` it refits when the terminal changes size.
- `rex-shows` a real terminal takes the pictures and refuses none.

## How to get to it (user POV)

- Run `limview demo`, or any command that shows a machine.

## Driving it with verify

Preconditions: none.

- **All but the last.** Run `$V run picture`. Proof: `picture.png`, red over
  blue with a white bar, and `demo.log`.
- **A real terminal.** Inside a Rex pane run `$V run rex`. A background tab
  opens and closes. Proof: `rex.log`.

## Gotchas

- Pixels go through shared memory, so the terminal must be on the same
  computer: not over SSH. Sending them inside the escape sequences was tried
  and measured (commit a9a91af): 4 to 5 times limview's CPU, 16 to 24 ms more
  a picture, 28 MB/s even compressed.
- A real device sends a new picture only when its screen changes, so a low
  number there is not slowness. Measure while it scrolls.
- Nothing here judges flicker. A person has to look.
