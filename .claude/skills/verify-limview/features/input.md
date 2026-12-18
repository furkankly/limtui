# Mouse and keys

What a person does in the view happens on the device, at the exact pixel.

## Sub-features

- `input-click` a press and a release, within 3 of the phone's pixels.
- `input-drag` a drag that leaves the picture goes on at its edge and ends.
- `input-hover` hovering, and clicking beside the phone, touch nothing.
- `input-pinch` dragging with Alt held puts down two fingers, the second
  mirrored through the middle, and spreads them; no single finger touches.
- `input-text` typed text, also outside ASCII, arrives on a phone.
- `input-keys` Enter, Backspace, arrows, and Home for the home screen.
- `quit-restores` Ctrl+Q ends with status 0 and gives the terminal back.

## How to get to it (user POV)

- Use the mouse and the keyboard in any view. Ctrl+Q closes it. On a phone,
  drag with Alt (Option) held to pinch.

## Driving it with verify

Preconditions: none.

- Run `$V run input`. Proof: the `device got […]` lines in `demo.log`, which
  the test screen writes.

## Gotchas

- The test screen takes two fingers as an iPhone does, in one message.
  Android takes a finger a message, as Limrun's viewer sends them; no journey
  proves that on a device.
- A terminal that keeps Option-click for itself, as some do on macOS, never
  says Alt was held, and so never pinches.
- Windows and macOS take key positions, not text, so only what a US keyboard
  types arrives there. `windows` proves that path, not this journey.
