# Machines

limview only looks. It finds a machine with `lim … get --no-create`, never
starts one and never deletes one: machines are Limrun's, started and deleted
by the agent or the person with `lim` or Limrun's MCP server.

## Sub-features

- `refuses-plain-terminal`, `refuses-no-terminal` nothing is asked of `lim`
  where the picture could not be shown.
- `starts-no-machine` the old `limview iphone`, `ls`, `stop` and `--keep` are
  refused, asking `lim` nothing.
- `unreachable` a machine that cannot be reached ends the view with status 1,
  after one `get` with `--no-create`.
- `leaves-it-on-quit`, `leaves-it-on-closed-pane`, `leaves-it-on-terminate`
  however the view ends, `lim` was only asked `get`: the rest comes from
  the machine's API.
- `saves-its-recording-on-quit`, `saves-its-recording-on-terminate` a
  recording the view started is stopped by its own id, never another's, and
  saved in `~/Downloads/limview` when the view closes, by Ctrl+Q or by
  `limview close`.
- `token-not-in-arguments` other programs cannot read the token.

## How to get to it (user POV)

- Start a machine with `lim ios create` (or android, windows, macos), then run
  `limview` in the same folder, or `limview open <id>`; close the view with
  Ctrl+Q, or close its pane. Delete the machine with `lim ios delete`.

## Driving it with verify

Preconditions: none. `lim` is the stand-in, so nothing is billed. It answers
`get` and `record` (a recording the person asked for) and refuses everything
else.

- Run `$V run machines`. Proof: `stand-in/asked` holds every `lim` command of
  the last check.
