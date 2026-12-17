# A pane that draws for itself

`sidescreen … --pipe` draws nothing. It names each frame on stdout, as shared
memory a host reads, and takes the room, the pointer and the keys on stdin.
The Claude Code mod in `mod/` is such a host: `/sidescreen demo` shows the
pretend phone in a pane.

## Sub-features

- `pipe-waits-for-room` no frame until the host says how much room it has.
- `pipe-frames` a frame fills whole cells in the phone's shape, and shows what was filmed.
- `pipe-pace` 50 or more frames a second reach a host that answers each.
- `pipe-room` a new room brings a frame of the new size at once.
- `pipe-dropped` a frame the host drops is removed from shared memory.
- `pipe-unanswered` a frame nobody answers for is removed, and the next one comes.
- `pipe-click` a click lands within one of the phone's pixels.
- `pipe-drag` a hover touches nothing, a drag ends at the edge, a second release and a right button are left out.
- `pipe-typing` text, also outside ASCII, and named keys arrive.
- `pipe-nonsense` lines it cannot read do not end it and reach nothing.
- `pipe-quit` `quit` ends it with status 0, with nothing but JSON lines on stdout and nothing left in shared memory.
- `pipe-closed` the host going away ends it.
- `pipe-machine` with the `lim` stand-in: it says it starts, which machine, and that it deletes it; it deletes it, and writes no token.
- `pipe-error` a machine that cannot be reached ends it with status 1 and an `error` line.

## How to get to it (user POV)

- In Claude Code with the mod loaded: `/sidescreen demo`, `/sidescreen iphone`, and so on;
  `/sidescreen close` or the pane's close button deletes the machine.
- The model has a tool for the same, `mcp__sidescreen__screen`, whose `open` goes through permission.

## Driving it with verify

Preconditions: none.

- Run `$V run pipe`. Proof: the frames' pixels, read from shared memory, and
  the `device got […]` lines in `pipe.log`.
- The mod: `claude plugin test mod` and `claude plugin validate mod`. These
  stand in for the engine and the child.
- The mod in a real Claude Code: run `claude --plugin-dir mod "/sidescreen demo"`
  in Ghostty, with `target/release` on `PATH` and `SIDESCREEN_LOG` set. Proof: the
  log's `fps` line, with `refused` no higher than 1. By hand, 2026-12-18: 60 a
  second, 80 ms from filmed to drawn.

## Gotchas

- Claude Code draws pictures only in kitty and Ghostty. In Rex the pane shows
  its alt text and every frame is dropped, which is correct.
- In `claude plugin test` a pane is drawn again only when the test reads it.
- A new Claude Code in a folder it has not been told to trust asks first. Start
  it in a folder it trusts; do not answer that question for the person.
