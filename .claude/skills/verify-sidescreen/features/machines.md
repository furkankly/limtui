# Machines

A machine costs money from its first second. It is started only when it can be
shown, and deleted however its view ends.

## Sub-features

- `refuses-plain-terminal`, `refuses-no-terminal` nothing is started where the
  picture could not be shown.
- `limits-and-unreachable` it is created with its own time limits, and deleted
  when it cannot be reached.
- `deletes-on-quit`, `deletes-on-closed-pane`, `deletes-on-terminate` also
  while it is still connecting.
- `keeps-with-keep`, `keeps-what-it-opened` the two cases that leave it.
- `lists-ours` `sidescreen ls` names them as JSON.
- `token-not-in-arguments` other programs cannot read the token.

## How to get to it (user POV)

- Run `sidescreen iphone`, `sidescreen iphone --keep`, `sidescreen open <id>`
  or `sidescreen ls`; close the view with Ctrl+Q, or close its pane.

## Driving it with verify

Preconditions: none. `lim` is the stand-in, so nothing is billed.

- Run `$V run machines`. Proof: `stand-in/asked` holds every `lim` command of
  the last check.

## Gotchas

- `kill -9` deletes nothing. The machine's limits then end it: 5 minutes idle,
  an hour at most. Not tested.
- `sidescreen stop` has no check.
