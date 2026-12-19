# A split beside the conversation

`limview … --split right` has the terminal it runs in open a pane beside it,
and shows the machine there. The program in that pane draws for itself, so it
works where Claude Code draws no pictures of its own but the terminal does:
Rex is one. The plugin moves a machine there when Claude Code refuses a frame
for good ("the terminal draws neither …"), and shows every later machine of
that session the same way. Claude Code's own answer decides, never the
terminal's name: where Claude Code draws (Ghostty, kitty), the pane is used.

## Sub-features

- Terminals: Rex (`rex run --split`), tmux (`split-window`), WezTerm
  (`wezterm cli split-pane`), kitty (`kitten @ launch --location`, which needs
  `allow_remote_control yes`; right and down only). Any other terminal is
  refused with their names.
- The terminal is known by the mark it sets afresh in each of its panes:
  `TERM_PROGRAM` (rex, tmux, WezTerm) or `TERM=xterm-kitty`. Ids left over
  from a terminal that started this one (a kitty started from Rex keeps
  `REX_BLOCK`) do not count.
- The split gets the caller's `PATH` and `TMPDIR` in its command line, and
  its `LIM…` settings in a file only this user reads, named by
  `LIMVIEW_SETTINGS` and removed as the split starts: the terminal starts it
  with its own environment, where `lim` may not be found, and a command line
  is visible to every user of the computer.
- The caller waits until the split shows, and prints one line:
  `{"says":"shown","id":…,"terminal":…,"pane":…,"already":false}`. A
  machine already shown in a terminal is not shown twice: `"already":true`,
  and the plugin says it is already open. Each view listens on a socket of
  its own (`<pid>.sock` in a folder only this user writes) and answers there
  what it shows and in which pane; a view that ended answers nothing, and its
  socket file is removed. One whose pane the terminal no longer has (a closed
  pane's program can outlive it) is asked to close, and a new split opened.
  A reason the split cannot show (a terminal that draws no pictures, a
  machine that is gone) is the caller's error, and stays in the split until
  a key is pressed.
- `limview close [<id>]` asks the views of a machine, or all, over their
  sockets to close; each quits as Ctrl+Q has it quit, saving a recording, and
  its terminal closes the pane. Nothing is signalled from outside. The
  machine runs on.
- In tmux the picture passes through to the terminal tmux runs in
  (`allow-passthrough on`), drawn by kitty's placeholder cells, which tmux
  keeps in the pane as text. That terminal must be Ghostty, kitty, Rex or
  WezTerm; limview asks tmux which (`client_termtype`).

## How to get to it (user POV)

In Rex, tmux, WezTerm or kitty: `limview demo --split right`, or
`limview open <id> --split right`. Through the plugin in Rex: `/limview demo`
shows the pane, which Claude Code leaves empty, and a moment later the phone
is in a split beside the conversation; `/limview close` closes it.

## Driving it with verify

`$V run split`, inside Rex. Every pane it makes is in background tabs that
it closes.

| Check | Proves |
|---|---|
| `split-refuses` | another terminal, a wrong side, and `--pipe` with it are refused with what to do |
| `split-rex` | a Rex split opens beside the caller and draws at 25 a second or more |
| `split-once` | asking again for what is shown opens no second split |
| `split-close` | `limview close demo` closes it, and only the split |
| `split-replaces-leftover` | a view still running after its pane was closed is ended, and a new split opens: none was, once, and the plugin said it had |
| `split-tmux` | in a private tmux server in Rex, a tmux split draws through to Rex |

Not in the journey, checked by hand on 2026-12-18: kitty 0.45 started with
`-o allow_remote_control=yes`, started from Rex (so with Rex's leftover
settings): the split opened as a kitty window beside the caller and drew at
60 a second. The plugin's move, live in Claude Code 2.1.345 in Rex:
`/limview demo` moved to a split, `/limview close` closed it, and the next
`/limview demo` went to a split directly. WezTerm is not installed here and
is untested.

## Gotchas

- A Rex split in a tab that is not on screen stays at 80 by 24 until the tab
  is shown: no client has laid it out. It draws, small.
- `kitten @` is refused unless kitty allows remote control; limview says
  which line to add to kitty.conf. kitty is switched to its `splits` layout
  first, as a split is placed only there.
- Inside tmux nothing answers for a frame, so the frame before last is
  removed instead.
