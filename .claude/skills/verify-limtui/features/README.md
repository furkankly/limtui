# limtui verification map

The maintained source for what a person gets from limtui. `$V` is
`.claude/skills/verify-limtui/scripts/verify`, run from the repository
root.

## Baseline preconditions

- `$V doctor` passes.
- Never drive a machine or a pane this run did not start.

## Driving conventions

- Free journeys use the test screen (`limtui demo`) or the stand-in for
  `lim` (`scripts/stand-in/lim`), which writes down what it was asked.
- Points are fractions of the device's screen in its frame, so a check
  holds at any size. The console's buttons are clicked by their words.

## Proof and skip reporting

- Show what the device got or shows, not what was sent.
- Name the check's ID with each piece of evidence.
- A path that was not run is not verified: say which was.

## Feature entry contract

An H1 and one paragraph on what a person sees, then four H2 sections:
`Sub-features`, `How to get to it (user POV)`, `Driving it with verify`, and
`Gotchas`.

## Features

| Feature | Journeys | Last run |
|---|---|---|
| [The picture](picture.md) | `picture`, `rex` | 6 pass, 2026-12-19 |
| [The console](console.md) | `console` | 11 pass, 2026-12-20 |
| [Mouse and keys](input.md) | `input` | 10 pass, 2026-12-21 |
| [Machines](machines.md) | `machines` | 10 pass, 2026-12-20 |
| [A pane that draws for itself](pipe.md) | `pipe` | 21 pass, 2026-12-20 |
| [A split beside the conversation](split.md) | `split` | 6 pass |
| [Real devices](devices.md) | `iphone`, `windows` | 6 and 4 pass, before the checks added since (8 and 5 now) |

## Not covered

- macOS and Android devices.
- A connection that drops and comes back: limtui reconnects, checked by
  hand on an iPhone (2026-12-19), not by a journey.
- The console's phone tools and the build machines' view: checked by hand,
  as [the console](console.md) says.
- The mod's pane driven by hand in Ghostty: picture checked by its numbers,
  not by eye; clicks there not tried.
- Ghostty and kitty by themselves. The demo ran in Ghostty by hand on
  2026-12-18, at 60 pictures a second.
