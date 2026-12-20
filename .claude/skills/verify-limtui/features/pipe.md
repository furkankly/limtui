# A pane that draws for itself

`limtui … --pipe` draws nothing. It tells a host what to draw on stdout and
takes the room, the mouse and the keys on stdin. With the console (the
default) it is the terminal's console, drawn by the same code: told as rows
of styled text (`chrome`), the frame placed in it by `column` and `row`, and
the mouse read as a terminal reports it (`mouse <code> <x> <y> [up]`, in
pixels). With `--plain`, the picture alone, filling the room, with the
pointer as parts of it. The Claude Code mod in `mod/` hosts the console:
`/limtui demo` shows the test screen in a pane.

## Sub-features

- `pipe-waits-for-room` no frame until the host says how much room it has.
- `pipe-frames` a frame fills whole cells in the phone's shape, and shows what was filmed.
- `pipe-pace` 50 or more frames a second reach a host that answers each.
- `pipe-room` a new room brings a frame of the new size at once.
- `pipe-dropped` a frame the host drops is removed from shared memory.
- `pipe-unanswered` a frame nobody answers for is removed, and the next one comes.
- `pipe-click` a click lands within one of the phone's pixels.
- `pipe-drag` a hover touches nothing, a drag ends at the edge, a second release and a right button are left out.
- `pipe-pinch` `pointer down … left alt` pinches: two fingers until the left button comes up.
- `pipe-typing` text, also outside ASCII, and named keys arrive.
- `pipe-nonsense` lines it cannot read do not end it and reach nothing.
- `pipe-quit` `quit` ends it with status 0, with nothing but JSON lines on stdout and nothing left in shared memory.
- `pipe-here` with no machine named, it shows the one `lim` remembers for the
  workspace, the newest of any kind, asking only `get --no-create`; a list from
  `get` (nothing remembered) is no machine; it deletes nothing.
- `pipe-closed` the host going away ends it.
- `pipe-machine` with the `lim` stand-in: `open <id>` says which machine, asks `lim` only `get`, and writes no token.
- `pipe-error` a machine that cannot be reached ends it with status 1 and an `error` line.

The checks above run `--plain`. With the console, as the mod's pane has it:

- `pipe-console-lays-out` the console fills a room of 120 by 40, with its
  buttons, a hint that says Esc gives the keys back, the picture in the stage,
  and limtui's mark sent once.
- `pipe-console-hover` the pointer on Screenshot puts what it does in the footer.
- `pipe-console-screenshot` a click on Screenshot saves one, and the footer says so.
- `pipe-console-touch` a click on the picture is one press and one release on the phone.
- `pipe-console-close` a click on Close says `closed` and ends it with status 0.

## How to get to it (user POV)

- In Claude Code with the mod loaded: `/limtui` (the workspace's machine),
  `/limtui open <id>`, `/limtui demo`; `/limtui close`, or the console's Close
  or Ctrl+Q, closes the pane, and the machine runs on. Nothing starts a machine.
  What a pane cannot do (paste, a dropped file, Esc and Claude Code's own keys)
  is listed in the README, under the plugin.
- The agent gets no tool of ours. Following it: when it runs `lim <kind>
  create`, calls one of Limrun's MCP `create-…` tools, or calls Limrun's MCP
  `stream-device`, the pane opens on that machine unasked, and after an MCP
  create the agent is told it is shown, beside Limrun's answer; `lim <kind>
  delete` or MCP `delete-instance` of that machine closes it. Off with the
  plugin's `follow` option. An unasked
  pane is placed only in a terminal of 144 columns or more; narrower, it waits.

## Driving it with verify

Preconditions: none.

- Run `$V run pipe`. Proof: the frames' pixels, read from shared memory, the
  `chrome` rows, the screenshot saved in the run's folder, and the
  `device got […]` lines in `pipe.log` and `pipe-console.log`.
- The mod: `claude plugin test mod` and `claude plugin validate mod`. These
  stand in for the engine and the child.
- The mod in a real Claude Code: run `claude --plugin-dir mod "/limtui demo"`
  in Ghostty, with `target/release` on `PATH` and `LIMTUI_LOG` set. Proof: the
  log's `fps` line, with `refused` no higher than 1. By hand, 2026-12-18: 60 a
  second, 80 ms from filmed to drawn.
- The console in a real pane, by hand (2026-12-20, kitty, Claude Code
  2.1.345): start kitty with `-o allow_remote_control=yes --listen-on
  unix:<sock>` running `claude "/limtui demo"`, and click with `kitten @
  send-text` of mouse reports. Claude Code reads them in pixels (SGR 1016),
  so `\e[<0;<x>;<y>M` takes x and y in the window's pixels, not cells: a
  report in cells is read as the top left and does nothing. Seen: the console
  laid out in the pane, the picture on the stage's colour, a hover's words in
  the footer, the Events tab, a screenshot saved, and Close closing the pane.
  Capture the window from a Rex block (`screencapture -l<id>`, the id from
  `kitten @ ls`'s `platform_window_id`).

## Gotchas

- Claude Code (2.1.345) draws pane pictures in kitty and Ghostty, not in Rex.
  In Rex the pane shows its alt text, "the terminal draws neither kitty
  placeholder images (probe: graphics reply OK, terminal rex 1.0.1) nor iTerm2
  inline images", and every frame is dropped, which is correct for limtui.
  Rex itself does draw kitty placeholder images: on 2026-12-18 a red picture
  drawn with U=1 and U+10EEEE cells showed in a Rex split beside an ordinary
  green one. So the refusal is Claude Code's choice for Rex, by name after its
  probe, not something Rex lacks.
- In `claude plugin test` a pane is drawn again only when the test reads it.
- **A fake `lim` on `PATH` does not reach a live agent.** Claude Code's Bash
  loads the person's shell profile, which puts the real `lim` first. On
  2026-12-18 a test agent so created a real iPhone (deleted a minute later).
  Following was proven on it: `lim ios create` opened `limtui open <id>`,
  and `lim ios delete <id>` ended it. Drive following through
  `claude plugin test mod` instead, or with a real machine on purpose.
- Through Limrun's MCP server, on a real iPhone (2026-12-18, about 3 minutes):
  the test agent's `stream-device` call opened `limtui open <id>`, which
  connected (control open; no frames, as Claude Code draws no pane pictures in Rex). `stream-device`
  answers only `{instanceId, consoleUrl}`: no stream address or token. The
  agent's `delete-instance` then ended the viewer; closing the pane on it was
  added after, and is covered by `claude plugin test mod` alone.
- In a terminal session the plugin answers `stream-device` itself, at
  `tool.run`, once Limrun's server has answered without error: the agent reads
  that the machine is in the pane, with Limrun's link only for a person who
  sees no picture. Limrun's own answer stands for an error, for a machine
  other than the one in the pane, and away from a terminal (where nothing is
  followed: apps drawing MCP Apps show Limrun's view). Covered by
  `claude plugin test mod`; not yet seen in a live session.
- A new Claude Code in a folder it has not been told to trust asks first. Start
  it in a folder it trusts; do not answer that question for the person.
