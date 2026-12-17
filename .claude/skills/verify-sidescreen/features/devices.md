# Real devices

A real Limrun machine in the view, used by hand.

## Sub-features

- `iphone-picture`, `windows-picture` it shows.
- `iphone-tap` tapping Settings opens it.
- `iphone-scroll` dragging scrolls it to the end.
- `iphone-home-key` the Home key goes back to the home screen.
- `windows-typing` a click and typed text, capitals, signs, Enter and
  Backspace, reach Notepad.
- `windows-shortcuts` Ctrl+A and Delete empty it.
- `iphone-deleted`, `windows-deleted` the machine is gone after Ctrl+Q.

## How to get to it (user POV)

- Run `sidescreen iphone` or `sidescreen windows`.

## Driving it with verify

Preconditions: `lim` is signed in, and no machine of that kind that sidescreen
started is running. It costs minutes.

- Run `$V run iphone` or `$V run windows`. The device's own element tree says
  what happened. Proof: the `.png` files and `*-tree.json`, `windows-typed.json`.

## Gotchas

- Windows' element tree is empty while no window is open.
- `lim windows run` takes `--id` before its `--`.
- A machine seems to take one viewer at a time. Not tested.
