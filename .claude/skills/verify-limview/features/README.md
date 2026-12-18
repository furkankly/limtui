# limview verification map

The maintained source for what a person gets from limview. `$V` is
`.claude/skills/verify-limview/scripts/verify`, run from the repository
root.

## Baseline preconditions

- `$V doctor` passes.
- Never drive a machine or a pane this run did not start.

## Driving conventions

- Free journeys use the pretend phone (`limview demo`) or the stand-in for
  `lim` (`scripts/stand-in/lim`), which writes down what it was asked.
- Points are fractions of the picture, so a check holds at any size.

## Proof and skip reporting

- Show what the device got or shows, not what was sent.
- Name the check's ID with each piece of evidence.
- A path that was not run is not verified: say which was.

## Feature entry contract

An H1 and one paragraph on what a person sees, then four H2 sections:
`Sub-features`, `How to get to it (user POV)`, `Driving it with verify`, and
`Gotchas`.

## Features

| Feature | Journeys | Last run, 2026-12-18 |
|---|---|---|
| [The picture](picture.md) | `picture`, `rex` | 6 pass |
| [Mouse and keys](input.md) | `input` | 6 pass |
| [Machines](machines.md) | `machines` | 8 pass |
| [A pane that draws for itself](pipe.md) | `pipe` | 15 pass |
| [A split beside the conversation](split.md) | `split` | 5 pass |
| [Real devices](devices.md) | `iphone`, `windows` | 5 and 4 pass |

## Not covered

- macOS and Android devices.
- A connection that drops and comes back: limview does not reconnect.
- The mod's pane driven by hand in Ghostty: picture checked by its numbers,
  not by eye; clicks there not tried.
- Ghostty and kitty by themselves. The demo ran in Ghostty by hand on
  2026-12-18, at 60 pictures a second.
