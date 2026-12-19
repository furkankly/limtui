---
name: verify-limview
description: "Run limview as a person at a terminal does and prove what they get — the device's picture drawn right and fast, clicks, drags and keys reaching the device, and the machine only looked at: never started or deleted by limview, however the view ends. Mostly free, in a simulated terminal with a test screen; real iPhone and Windows journeys by name. Use to verify a change to limview end to end, or whenever unit tests are not enough."
metadata:
  # For working on limview: not offered by `npx skills add`.
  internal: true
---

# Verify limview

The surface is one program, `limview`, that takes over the terminal it runs
in. Everything goes through one helper, run from the repository root:

```sh
V=.claude/skills/verify-limview/scripts/verify
```

It needs `python3` (3.9 or later) and nothing else. The terminal is
[`scripts/terminal.py`](scripts/terminal.py): a pty that takes each picture
out of shared memory, answers as kitty's protocol asks, keeps the text where
the cursor puts it (enough to find and click a word of the console), and sends
the mouse in pixels. No real terminal is needed for drawing. limview calls a terminal
only for `--split`, to have it open a pane: Rex, tmux, WezTerm or kitty. The
`rex` and `split` journeys check real ones when run inside Rex.

## Launch

```sh
cargo build --release
```

There is no server. Each check starts its own `target/release/limview` in
its own pty, so runs can go side by side, except the paid ones (see Cost).

If the C++ build says `'algorithm' file not found`, this Mac's Command Line
Tools hold an old header folder. Build with:

```sh
CXXFLAGS="-isystem $(xcrun --show-sdk-path)/usr/include/c++/v1" cargo build --release
```

## Doctor

```sh
$V doctor
```

Read-only: the binary is newer than its sources, `lim` is signed in (needed by
paid journeys only), and no iOS or Windows machine is running, which a paid
journey would have left. Exit
status 0 means all is well.

## Drive

```sh
$V run                    # every free journey
$V run picture input      # some
$V run iphone windows     # real machines, only ever by name
```

Each check prints `PASS`, `FAIL`, `STOP` or `SKIP`, its ID from the
[feature map](features/README.md), and what it measured or saw instead. `STOP`
means a precondition failed and the rest of that journey did not run. Exit
status 0 means no `FAIL` and no `STOP`.

A new check is a function in [`scripts/journeys.py`](scripts/journeys.py) that
raises when it is wrong. Drive with `Terminal`'s `click`, `drag`, `send`,
`resize`, `quit` and `signal`; then assert on what the *device* says happened:
the test screen's log, or `lim`'s element tree for a real one. What was sent
proves nothing.

## Cost

`iphone` and `windows` start a real Limrun machine with `lim`, as an agent
does, billed by the minute. Each takes about
15 seconds. Run one only to prove something the free journeys cannot, never two
at once. The journey deletes it with `lim` however it ends; check after:

```sh
lim ios list --json; lim windows list --json      # no machine
```

Anything left: `lim <kind> delete <id>`.

## Evidence

`target/verify/<timestamp>/`, with `latest` pointing at the newest:
`results.tsv`, a `.log` per view (what happened, then a line of numbers a
second), pictures as `.png`, and the element trees of real machines. Git
ignores it, and nothing deletes it. No token is written there.

## Cleanup

Every check ends the program it started, by its process ID, and first by
asking. A machine a paid journey started is deleted with `lim` after. `rex` and `split` close the tabs they
made, by their window IDs, and `split` kills the private tmux server it started (`tmux -L verify-limview-<pid>`). Never close a pane by "the first block ID" in Rex's answer: in a split
that is the pane that was already there.
