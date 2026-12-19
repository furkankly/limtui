# Real devices

A real Limrun machine in the view, used by hand.

## Sub-features

- `iphone-picture`, `windows-picture` it shows.
- `iphone-inspector` the model's name, the device's log and the apps'
  numbers arrive, read from the machine's own API.
- `iphone-tap` tapping Settings opens it.
- `iphone-scroll` dragging scrolls it to the end.
- `iphone-home-key` the Home key goes back to the home screen.
- `iphone-pinch` dragging with Alt pinches: a page served from this computer
  through `lim ios reverse` says Safari felt two fingers spread over twice
  as far apart.
- `windows-typing` a click and typed text, capitals, signs, Enter and
  Backspace, reach Notepad.
- `windows-shortcuts` Ctrl+A and Delete empty it.
- `iphone-left-running`, `windows-left-running` the machine still runs after
  Ctrl+Q: limview only looked. The journey then deletes it with `lim`.
- `iphone-lim-once`, `windows-lim-once` limview ran `lim` once, `get`, for
  where the machine streams and its token; everything after that it asked
  the machine's API. A shim before `lim` on PATH writes each call to
  `<kind>-lim-calls.txt`.

## How to get to it (user POV)

- Start one with `lim ios create` or `lim windows create`, then run
  `limview open <id>`.

## Driving it with verify

Preconditions: `lim` is signed in. It costs minutes.

- Run `$V run iphone` or `$V run windows`. The device's own element tree says
  what happened. Proof: the `.png` files and `*-tree.json`, `windows-typed.json`.

## Gotchas

- Windows' element tree is empty while no window is open.
- `lim windows run` takes `--id` before its `--`.
- `lim ios reverse` serves at the address it prints, not at localhost.
- A machine seems to take one viewer at a time. Not tested.
