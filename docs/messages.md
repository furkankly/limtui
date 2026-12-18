# What limview says

Every message a person or the agent reads, for review. "Proposed" is a
suggestion only; nothing in that column is in the code yet. Messages from the
program are printed as `limview: <message>`.

## In Claude Code (the plugin)

| Where | When | Says now | Proposed |
|---|---|---|---|
| `/limview` menu | always | Show a cloud machine or phone live in a pane, and use it with the mouse and keys | Show a Limrun machine live beside the conversation, and use it with the mouse and keys |
| `/limview help` | an unknown word | the help: `/limview`, `open <id>`, `demo` (a test screen made on this computer, to check that limview shows here; needs no Limrun machine), `close`, and that a split is used where Claude Code draws no pictures | (keep) |
| `/limview …` | a split opened | the test screen opened in a split beside this conversation | (keep) |
| `/limview …` | the split was open | the test screen is already open in the split beside this conversation | (keep) |
| `/limview …` | the pane shows something | `<name>` is shown already: /limview close first | `<name>` is already in the pane. /limview close closes it |
| `/limview …` | the pane is closing | `<name>` is still closing; try again in a moment | (keep) |
| `/limview …` | the window is narrow | started, and its pane opens when the terminal is wide enough for it | Started. The pane opens once the window is wider: Claude Code places it from 144 columns |
| toast | the program cannot be run | limview could not run limview: `<error>` | limview is not installed, or not on PATH: `<error>` |
| toast | no split could be made | limview: `<the program's reason>` | (the program's reasons, below) |
| pane, empty | nothing shown | nothing is shown: /limview shows the agent's machine | (keep) |
| pane, empty | the view ended | it ended: `<reason>`; with no reason: the machine went away | It ended: `<reason>`; with none: The view ended without saying why |
| pane | before a picture | finding the machine…, then connecting to `<id>`… | (keep) |
| pane, under the picture | showing | `<id>` · click it to type there, Esc to come back | (keep) |
| pane, under the picture | a frame was refused | no picture: `<Claude Code's own reason>`, which reads like "the Image draws its alt here: the terminal draws neither kitty placeholder images (probe: …) nor iTerm2 inline images" | No picture: Claude Code cannot draw one in this terminal right now. Its own reason goes to the log only |
| pane, in place of the picture | Claude Code draws no pictures | `<id>`: this terminal cannot show its picture | Moving `<id>` to a split… (shown for a moment, before the move) |
| pane, buttons | showing | home, close | (keep) |
| pane title | always | limview · `<id>`, limview · the test screen, limview · this workspace's machine | (keep) |
| program's error, passed on | the child said nothing | it failed without saying why | The view stopped without saying why |
| program's error, passed on | a split failed with no words | limview ended with `<code>` | limview stopped (exit code `<code>`) without saying why |

## In the terminal (the program)

| When | Says now | Proposed |
|---|---|---|
| `limview` with no machine in this workspace | no machine was created in this workspace. Start one here with `lim ios create` (or android, windows, macos), or name one: limview open `<id>` | (keep) |
| a machine lacks its video address | the ios machine has no /status/endpointWebSocketUrl, is it running? | `<id>` has no video to show yet: is it still starting? `lim ios get <id>` says its state |
| `lim` stopped without answering | lim broke off | lim stopped before it answered |
| `lim` answered what limview cannot read | could not read what lim said: `<error>` | lim answered in a way limview does not understand (`<error>`). An update of lim or limview may be needed |
| `lim` is missing | could not run lim: `<error>` | lim is not installed, or not on PATH. Limrun's docs say how to install it |
| `lim` failed | lim ios get failed: `<lim's words>` | (keep) |
| a word that is no id | `<word>` is not a machine's id | `<word>` is not a Limrun machine id: they look like ios_euca_01… |
| the machine ended the connection | the machine closed the connection | (keep) |
| the machine refused | the machine refused: `<reason>` | (keep) |
| the link dropped | the connection to the machine was lost | (keep) |
| no video in time | the video did not connect | No video came within `<n>` seconds: the machine may still be starting |
| the terminal draws no pictures | this terminal cannot show the picture. Ghostty, kitty and Rex can, on this computer and not over SSH | (keep) |
| the terminal gives no pixel size | this terminal does not say its size in pixels | This terminal does not say its size in pixels, which limview needs. Ghostty, kitty and Rex do |
| not in a terminal | run this in a terminal | (keep) |
| tmux holds pictures back | tmux passes no pictures on: run tmux set -g allow-passthrough on | (keep) |
| tmux runs in another terminal | tmux runs in `<terminal>`, which limview cannot draw in from inside tmux. Ghostty, kitty, Rex and WezTerm can | (keep) |
| `--split` elsewhere | this terminal is not one limview can split: Rex, tmux, WezTerm and kitty are. Run limview in a pane of your own instead | (keep) |
| `--split` to a wrong side | --split takes right, left, down or up, not `"<word>"` | (keep) |
| `--split` with `--pipe` | --split and --pipe do not go together: a split draws for itself | (keep) |
| `--split` with other words | --split shows a machine: limview [open `<id>` \| demo] --split right | (keep) |
| kitty left or up | kitty splits only to the right or down | (keep) |
| the terminal's own command is missing | `<rex/tmux/…>` is not on PATH, so no split could be made | (keep) |
| the terminal refused | `<program>` made no split: `<its words>`; for kitty, also: kitty splits through its remote control: add `allow_remote_control yes` to kitty.conf | (keep) |
| the split never showed | the rex split opened, but limview did not start in it | The split opened, but limview did not start in it within 30 seconds |
| limview cannot find itself | where is limview? `<error>` | limview could not find its own program file: `<error>` |
| in a split, after an error | `<reason>`, then: Any key closes this. | (keep) |
| an unknown word or option | unknown command `<word>` / unknown option `<flag>` / too many arguments, each with the usage | (keep) |
| `--help` | the usage | (keep) |

## What the agent reads

When the agent calls Limrun's `stream-device` and the machine shows here,
Limrun's answer is replaced with:

> `<id>` is showing live in the limview pane beside this conversation (or: live
> in a terminal split beside this conversation; or: in the limview pane, which
> opens beside this conversation once the terminal is wide enough), where the
> person can watch it and tap, click or type on it. Tell them it is in the pane
> (or: the split). Give them no link unless they say they see no picture there;
> then this one: `<Limrun's console link>`.
