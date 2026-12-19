---
name: limview
description: Shows the user a Limrun instance (iOS simulator, Android emulator, Windows or macOS machine) live in their terminal, in a new pane next to yours, where they can watch you use it and use it themselves with the mouse and keyboard. Use after you create a Limrun instance with lim or Limrun's MCP tools and the user wants to see it, try the app or watch you test it, or whenever the user asks to see the simulator, emulator or remote machine. Also covers installing limview and what to do when it fails.
---

# Show the user a Limrun instance with limview

limview draws a Limrun instance live in the user's terminal. It only shows instances: it never creates, stops or deletes one. limview is an OSS third-party tool, not an official Limrun project.

## Terms

- **Instance**: a Limrun iOS simulator, Android emulator, Windows or macOS machine. limview's own output calls it a **machine**; it's the same thing. Its id starts with its kind: `ios_`, `android_`, `windows_`, `macos_`. Build sandboxes start with `xcode_` or `gradle_`.
- **View**: limview's live picture of one instance, drawn in a terminal pane.
- **Workspace**: what `lim` uses to remember the last instance you created: the current git repository or worktree, or `LIM_WORKSPACE` if set. Run limview from the same directory you ran `lim` in.

## Rules

- Create and delete instances with `lim` or Limrun's MCP tools, as you would without limview. Closing a view leaves the instance running.
- Never pass limview a token or API key. It gets the instance's token from `lim` and keeps it in memory only.
- `lim login` is for the user to run. Never ask for their API key.
- Always open a view with `--split`. Your shell isn't a terminal, so limview can't draw in it; `--split` opens a new pane in the user's terminal instead. This only works when you run on the user's computer, inside Rex, tmux, WezTerm or kitty. Anywhere else, give the user `limview open <id>` to run in a terminal pane of their own.
- Don't open a view the user didn't ask for.
- In Claude Code with the limview plugin installed, don't run limview at all: the plugin opens a pane by itself when you run `lim <kind> create` or call Limrun's MCP tool `stream-device`.

## 1. Check what is installed

```sh
command -v limview   # prints a path if limview is installed
command -v lim       # prints a path if Limrun's CLI is installed
```

If `lim` is missing, run `npm install -g lim`, then ask the user to run `lim login`.

If `limview` is missing, run this. It needs Rust 1.95 or newer, and the first build takes a few minutes:

```sh
cargo install --git https://github.com/furkankly/limview --locked
```

On macOS, if the build fails because it can't find C++ headers, run `export CXXFLAGS="-isystem $(xcrun --show-sdk-path)/usr/include/c++/v1"` and run the install again.

## 2. Check the terminal (optional, free)

```sh
limview demo --split right
```

This shows a test screen generated on the user's computer. It needs no instance and costs nothing. Close it with `limview close demo`.

## 3. Show the instance

Create the instance with `lim` as usual, then run one of these from the same directory:

```sh
limview --split right             # the instance lim last created in this workspace
limview open <id> --split right   # an instance by its id
```

`--split` takes `right`, `left`, `down` or `up`; in kitty only `right` or `down`. On success it prints one line of JSON and exits 0:

```json
{"already":false,"id":"ios_…","pane":"%12","says":"shown","terminal":"tmux"}
```

- `id`: the instance shown.
- `already`: `true` if a view of this instance was already open. No second view was opened.
- `terminal`: the terminal that made the split: `rex`, `tmux`, `wezterm` or `kitty`.
- `pane`: that terminal's id for the new pane.

Opening a build sandbox (`xcode_…`, `gradle_…`) shows its builds and their logs instead of a screen.

## 4. Close the view

```sh
limview close <id>   # close the views of one instance
limview close        # close every view
```

It prints `{"ids":[…],"says":"closed"}`, listing the instances whose views were closed. The instance keeps running: delete it with `lim` when you're done. The user can also close a view with Ctrl+Q.

## When it fails

limview exits non-zero and prints `limview: ` followed by the reason on stderr. Match the reason's start:

| The reason starts with | Do this |
| --- | --- |
| `lim is not installed` | Run `npm install -g lim`, then ask the user to run `lim login`. |
| `no machine was created in this workspace` | No instance was created from this git repository or worktree. Create one here with `lim ios create` (or `android`, `windows`, `macos`), or name one: `limview open <id> --split right`. |
| `this terminal is not one limview can split` | You aren't running inside Rex, tmux, WezTerm or kitty. Ask the user to run `limview open <id>` in a terminal pane of their own. |
| `tmux passes no pictures on` | Ask the user to run `tmux set -g allow-passthrough on`, then try again. |
| `tmux runs in …, which limview cannot draw in from inside tmux` | The terminal around tmux can't show images. limview needs Ghostty, kitty or Rex. |
| `run this in a terminal` | You left out `--split`. Add `--split right`. |

## More

For keys, buttons and the inspector the user sees, read https://raw.githubusercontent.com/furkankly/limview/main/README.md.
