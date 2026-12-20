<p align="center">
  <img src="https://raw.githubusercontent.com/furkankly/limtui/main/assets/icon.svg" alt="" width="80">
</p>

<h1 align="center">limtui</h1>

<p align="center">
  <em>See and use a Limrun cloud machine or phone from your terminal, beside your agent.</em>
</p>

<p align="center">
  <a href="https://github.com/furkankly/limtui/blob/main/LICENSE"><img src="https://img.shields.io/badge/license-MIT-1e9e5a?style=flat&labelColor=1b1b1b" alt="MIT license"></a>
  <img src="https://img.shields.io/badge/MSRV-1.95-1e9e5a?style=flat&labelColor=1b1b1b&logo=Rust&logoColor=white" alt="minimum supported Rust version">
  <img src="https://img.shields.io/badge/Claude%20Code-plugin-1e9e5a?style=flat&labelColor=1b1b1b" alt="Claude Code plugin">
</p>

<p align="center">
  <a href="https://limtui.furkankly.dev"><b>limtui.furkankly.dev</b></a> · <a href="https://limtui.furkankly.dev/llms.txt">llms.txt</a> for coding agents
</p>

> [!NOTE]
>
> _limtui_ is an OSS third-party tool and is not an official Limrun project.

> [!IMPORTANT]
>
> limtui needs Limrun's [`lim`](https://www.npmjs.com/package/lim) CLI, installed and logged in.
> It shows machines; it never starts or deletes one. `lim` (or an agent using Limrun's
> skills) does that.

When an agent tests an app on a [Limrun](https://limrun.com) iPhone, Android phone,
Windows or macOS machine, the machine is somewhere in the cloud and you see only what the
agent tells you. limtui draws that machine live in your terminal, in a pane beside the
agent, and passes it your mouse and keys. Tap through the app yourself, watch the agent
do it, read the device's log and the app's output, and close the view when you are done:
the machine keeps running for the agent.

Built on [ratatui](https://ratatui.rs) and [libwebrtc](https://webrtc.org).

![A terminal split in half: on the left Claude Code, asked only to start an iPhone, starts one on Limrun; on the right limtui shows that iPhone live on its Home screen, with its buttons above it and Limrun's inspector beside it](https://raw.githubusercontent.com/furkankly/limtui/main/assets/readme/limtui.png)

## Supported machines

| Machine | Picture and input | Inspector |
| --- | --- | --- |
| iPhone (iOS simulator) | live video, touch, pinch, keys, paste, clipboard both ways | Console, Events, Network, Perf, Stats, Logs, Connect |
| Android emulator | live video, touch, pinch, keys, paste, Back and Recents | Console, Events, Network, Perf, Stats, Logs, Connect |
| macOS | live video, mouse, keys, paste | Console, Events, Network, Perf, Stats, Connect |
| Windows | live video, mouse, keys, paste | Events, Stats |
| Xcode and Gradle build machines | each build's log, with its errors | |

## Supported terminals

limtui draws with the kitty graphics protocol and shared memory, so the picture is a
real picture at full frame rate, not character art.

| Terminal | Draws in place | `--split` |
| --- | --- | --- |
| [Ghostty](https://ghostty.org) | yes | |
| [kitty](https://sw.kovidgoyal.net/kitty/) | yes | right or down, with `allow_remote_control yes` in kitty.conf |
| Rex | yes | any side |
| [tmux](https://github.com/tmux/tmux), inside one of the above | yes, with `tmux set -g allow-passthrough on` | any side |
| [WezTerm](https://wezterm.org) | not tested | any side |

Keys held with others reach the machine through the kitty keyboard protocol, which
Ghostty, kitty and WezTerm have: Cmd shortcuts too, except those the terminal or macOS
keeps for itself (Cmd+C, Cmd+V, Cmd+Q, Cmd+Tab). Elsewhere Ctrl and Alt with a key,
and Shift, Alt or Ctrl with arrows and F-keys, arrive as xterm sends them; Cmd does not.

`limtui demo` draws a test screen made on your computer, with no machine and no cost,
to check that your terminal can show limtui.

## Installation

### Requirements

- Rust 1.95 or newer, to build it.
- `lim`, Limrun's CLI: `npm install -g lim`, then `lim login`.
- A terminal from the table above.

### Build from source

```sh
cargo install --git https://github.com/furkankly/limtui --locked
```

or from a clone:

```sh
git clone https://github.com/furkankly/limtui
cd limtui
cargo build --release
# the binary is target/release/limtui
```

The first build compiles libwebrtc's bindings and takes a while.

### The agent skill

A skill teaches your coding agent (Claude Code, Codex, Cursor and others) when and how
to show you the instance it uses, and what to do when limtui fails:

```sh
npx skills add furkankly/limtui --skill limtui
```

The same instructions are at [limtui.furkankly.dev/llms.txt](https://limtui.furkankly.dev/llms.txt).

### The Claude Code plugin

The plugin shows the machine in a pane inside Claude Code, beside the conversation,
and follows the agent: when it starts a machine, with `lim` or Limrun's MCP server, or asks
Limrun's MCP server to stream one, the pane shows it. At the prompt of a Claude Code session:

```
/plugin install limtui --marketplace furkankly/limtui
```

Answer `y` to add the marketplace, then pick a scope. From a shell:

```sh
claude plugin install limtui --marketplace furkankly/limtui
```

Two options can be set as it installs: `binary`, the path to `limtui` if it is not on
your `PATH`, and `follow` (on by default), whether the pane follows the agent.

Where Claude Code draws no pictures in your terminal, the plugin opens limtui in a
split beside the conversation instead: in Rex, tmux, WezTerm or kitty.

The pane is the same console as in a terminal, drawn by the same code: `limtui --pipe`
lays it out in the pane and tells the plugin what to paint, and the plugin passes the
mouse and keys back. Every button, the inspector and its tabs work there. What
differs is what Claude Code does not give a pane:

| In a terminal | In the Claude Code pane |
| --- | --- |
| Paste text into the device, or into Open's prompt | Claude Code gives a pane no paste: type it |
| Drop an app file on the terminal to install it | Click Open and type the file's path |
| Esc, and Ctrl+C, Ctrl+D, Ctrl+Z and Cmd shortcuts, go to the device | Claude Code keeps them: Esc gives the keys back to the conversation |
| Esc cancels Open's prompt | Click Open again |
| An app's crash is a notice from the terminal | It is a toast in Claude Code |

## Usage

```sh
limtui                    # the machine lim last started in this workspace: the one an agent here uses
limtui open <id>          # a machine by its id; a build machine's (xcode_…, gradle_…) lists its builds
limtui demo               # a test screen made on this computer, no machine needed
limtui close [<id>]       # close the views of a machine, or all; the machine runs on

limtui --split right      # in a new split beside this pane (right, left, down or up)
limtui open <id> --plain  # the picture alone, without the console around it
limtui --pipe             # draw nothing: tell a host, as the plugin's pane, what to draw
```

In Claude Code, the same commands are `/limtui`, `/limtui open <id>`, `/limtui demo`
and `/limtui close`.

### Environment

| Variable | What it does |
| --- | --- |
| `LIMTUI_SAVES` | where screenshots, recordings and saved logs go (default `~/Downloads/limtui`) |
| `LIMTUI_LOG` | a file limtui writes what happens to, and how it connects |
| `LIMRUN_BASE_URL` | Limrun's account API, https only (default `https://api.limrun.com`) |

## Features

**The device, live**

- The device in its frame, drawn at the terminal's own pixel size and the stream's frame rate.
- Click and drag to touch, Alt+drag to pinch. Keys go to the machine.
- The wheel scrolls, up and down and sideways. On a phone it drags a finger, as Limrun's own viewer does, and lifts it once the wheel stops.
- A paste reaches the machine as Limrun's viewer sends it: on a Mac it goes on the clipboard and Cmd+V pastes it, on an iPhone it goes on the clipboard and is pasted, so any text arrives whole. An Android drops its connection at that message, so there it is typed, as it is on Windows, where Limrun's viewer pastes nothing. What is copied on an iPhone comes back to your computer when you leave the window.
- An app (`.ipa`, `.app`, `.apk`) dropped on the terminal installs.
- A lost connection is made again; the view says when it is reconnecting.

**The buttons**

- Home, Rotate, Inspect (point at the screen to see its elements), Sound, Record (an mp4, saved and opened when pressed again), Screenshot, and Open (a web address, or an app to install). Back and Recents on Android.
- Inspecting, click an element to keep it: Tap taps it, Copy selector copies the call that taps it with Limrun's SDK, and Copy AXUniqueId or resourceId copies its id.
- Rest the pointer on a button and the footer says what it does, also where the view is narrow and only its icon shows.

**The inspector**

- **Console**: one app's output, as it runs.
- **Events**: each tap, drag and key that reached the device, from you or from an agent.
- **Network**: the requests that pass through a `lim` tunnel. Saves as a HAR file.
- **Perf**: each app's CPU and memory.
- **Stats**: frames a second, frames dropped, the stream's size.
- **Logs**: the device's log.
- **Connect**: Limrun's commands for this machine, the token hidden; a click copies one.
- Save writes the output or the log as it comes, and follows it with `less` in a split.

**Builds**

- `limtui open xcode_…` or `gradle_…` lists the machine's builds with how each ended and shows the chosen build's log: `/` finds, `e` goes to the next error, a click on an error opens its file at its line in `$EDITOR`.

**Notices**

- When a build ends, and when an app on the phone crashes.

## Keys

| Key | Does |
| --- | --- |
| any key | goes to the machine, with Shift, Alt (Option), Ctrl or Cmd held, and F1 to F12 |
| Cmd+M or Ctrl+M on a phone | its Menu key, as in Limrun's viewer |
| Ctrl+Q | closes the view; the machine runs on |
| Alt+drag | pinches |
| Cmd+V / paste | pastes on the machine |

In a build's log: `/` finds, `e` the next error, `c` copies, `s` saves and opens it in
`less`, `[` and `]` move between builds.

## Under the hood

- **One loop per view.** Everything a view does (the picture, your input, the inspector, the console's own state) runs on one loop that owns it, and the threads that read the network or the terminal tell it what they heard. Nothing is shared behind a lock.
- **The picture thread owns the terminal.** It alone writes to it: frames through shared memory with the kitty graphics protocol, and the console's cells drawn by ratatui around them.
- **WebRTC to the machine.** The video comes over the machine's own WebRTC stream, as in Limrun's web console, and input goes back on its data channel.
- **The machine's own API.** The inspector reads the machine's API directly, with the token `lim` gives as the view starts. The token is kept in memory only: never written to disk, a log or the screen.
- **limtui never creates or deletes a machine.** Closing the view, however it ends, leaves the machine as it was.

## Contributing

Pull requests are welcome.

- This project follows [Conventional Commits](https://www.conventionalcommits.org/) (e.g. `feat: a paste reaches an Android phone`, `fix: the frame's corners stay inside it`).
- Run `cargo fmt`, `cargo clippy --all-targets` and `cargo test` before opening a PR.
- The plugin in `mod/` has its own tests: `cd mod && claude plugin test .`.
- On macOS, if the build cannot find C++ headers, point it at the SDK's:
  `export CXXFLAGS="-isystem $(xcrun --show-sdk-path)/usr/include/c++/v1"`.

## License

[MIT](https://github.com/furkankly/limtui/blob/main/LICENSE).

The device frames in `assets/frames/` are Limrun's, taken from
[`@limrun/ui`](https://www.npmjs.com/package/@limrun/ui) under its MIT license.

## Acknowledgements

- [Limrun](https://limrun.com) for the machines, `lim`, and the web console limtui follows.
- [ratatui](https://github.com/ratatui/ratatui) for the terminal UI framework.
- [LiveKit's libwebrtc bindings](https://github.com/livekit/rust-sdks) for the stream.
- [kitty](https://sw.kovidgoyal.net/kitty/graphics-protocol/) for the graphics protocol the picture is drawn with.
