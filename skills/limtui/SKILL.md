---
name: limtui
description: Shows the user a Limrun instance (iOS simulator, Android emulator, Windows or macOS machine) live in their terminal, in a new pane next to yours, where they can watch you use it and use it themselves with the mouse and keyboard. Use right after you create a Limrun instance with lim or Limrun's MCP tools, so the user sees it, try the app or watch you test it, and whenever the user asks to see the simulator, emulator or remote machine. Also covers installing limtui and what to do when it fails.
---

# Show the user a Limrun instance with limtui

limtui draws a Limrun instance live in the user's terminal. It only shows instances: it never creates, stops or deletes one. limtui is an OSS third-party tool, not an official Limrun project.

## Terms

- **Instance**: a Limrun iOS simulator, Android emulator, Windows or macOS machine. limtui's own output calls it a **machine**; it's the same thing. Its id starts with its kind: `ios_`, `android_`, `windows_`, `macos_`. Build sandboxes start with `xcode_` or `gradle_`.
- **View**: limtui's live picture of one instance, drawn in a terminal pane.
- **Workspace**: what `lim` uses to remember the last instance you created: the current git repository or worktree, or `LIM_WORKSPACE` if set. Run limtui from the same directory you ran `lim` in.

## Rules

- Create and delete instances with `lim` or Limrun's MCP tools, as you would without limtui. Closing a view leaves the instance running.
- Never pass limtui a token or API key. It gets the instance's token from `lim` and keeps it in memory only.
- `lim login` is for the user to run. Never ask for their API key.
- Always open a view with `--split`. Your shell isn't a terminal, so limtui can't draw in it; `--split` opens a new pane in the user's terminal instead. This only works when you run on the user's computer, inside Rex, tmux or kitty (or WezTerm on Linux). Anywhere else, give the user `limtui open <id>` to run in a terminal pane of their own.
- Right after you create an instance, with `lim` or Limrun's MCP tools, open a view of it, unless the user said they don't want one. Open a view of an instance you didn't create only when the user asks.
- In Claude Code with the limtui plugin installed, don't run limtui at all: the plugin opens a pane by itself when you create an instance, with `lim <kind> create` or Limrun's MCP tools, or call Limrun's MCP tool `stream-device`.

## 1. Check what is installed

```sh
command -v limtui    # prints a path if limtui is installed
command -v lim       # prints a path if Limrun's CLI is installed
```

If `lim` is missing, run `npm install -g lim`, then ask the user to run `lim login`. limtui needs `lim` 0.84 or newer (`lim --version`); if it is older, run `npm install -g lim` again.

If `limtui` is missing, install it with Homebrew:

```sh
brew install furkankly/tap/limtui
```

Without Homebrew, run `cargo install limtui --locked`. It needs Rust 1.95 or newer, and the first build takes a few minutes.

limtui is tested on macOS. Linux builds are provided but untested. It does not run on Windows, and it does not work over SSH: the terminal must be on the same computer as limtui.

## 2. Check the terminal (optional, free)

```sh
limtui demo --split right
```

This shows a test screen generated on the user's computer. It needs no instance and costs nothing. Close it with `limtui close demo`.

## 3. Show the instance

Create the instance with `lim` or Limrun's MCP tools as usual, then right away run one of these from the same directory:

```sh
limtui --split right             # the instance lim last created in this workspace
limtui open <id> --split right   # an instance by its id: use this after Limrun's MCP tools created it
```

`--split` takes `right`, `left`, `down` or `up`; in kitty only `right` or `down`. On success it prints one line of JSON and exits 0:

```json
{"already":false,"id":"ios_…","pane":"%12","says":"shown","terminal":"tmux"}
```

- `id`: the instance shown.
- `already`: `true` if a view of this instance was already open. No second view was opened.
- `terminal`: the terminal that made the split: `rex`, `tmux`, `wezterm` or `kitty`.
- `pane`: that terminal's id for the new pane.

With `already:true`, `terminal` and `pane` name the pane the open view is in. If the user opened that view themselves, in a pane limtui did not split, both are `""`.

Opening a build sandbox (`xcode_…`, `gradle_…`) shows its builds and their logs instead of a screen.

## 4. Close the view

```sh
limtui close <id>   # close the views of one instance
limtui close        # close every view
```

It prints `{"ids":[…],"says":"closed"}`, listing the instances whose views were closed. The instance keeps running: delete it with `lim` when you're done. The user can also close a view with Ctrl+Q.

## When it fails

limtui exits non-zero and prints `limtui: ` followed by the reason on stderr. Match the reason's start:

| The reason starts with | Do this |
| --- | --- |
| `lim is not installed` | Run `npm install -g lim`, then ask the user to run `lim login`. |
| `no machine was created in this workspace` | No instance was created from this git repository or worktree. Create one here with `lim ios create` (or `android`, `windows`, `macos`), or name one: `limtui open <id> --split right`. |
| `this terminal is not one limtui can split` | You aren't running inside Rex, tmux or kitty (or WezTerm on Linux). Ask the user to run `limtui open <id>` in a terminal pane of their own. |
| `kitten made no split` | kitty's remote control is off, as it ships. Ask the user to add `allow_remote_control yes` to kitty.conf and restart kitty, then try again. |
| `tmux passes no pictures on` | Ask the user to run `tmux set -g allow-passthrough on`, then try again. |
| `tmux runs in …, which limtui cannot draw in from inside tmux` | The terminal around tmux can't show images. limtui needs Ghostty, kitty or Rex. |
| `this terminal cannot show the picture` | The user's terminal can't show limtui's pictures, or it runs on another computer (over SSH). Ask the user to run limtui on their own computer in Ghostty, kitty or Rex. WezTerm, Alacritty, Apple's Terminal and Warp cannot show it on macOS. |
| `WezTerm cannot show limtui's pictures on macOS` | Ask the user to run limtui in Ghostty, kitty or Rex. |
| `this terminal does not say its size in pixels` | The terminal can't show limtui. Same as the row above. |
| `kitty splits only to the right or down` | Use `--split right` or `--split down`. |
| `… is not on PATH, so no split could be made` | The terminal's own command (`kitten`, `tmux`, `wezterm` or `rex`) isn't on PATH. Ask the user to put it there, or to run `limtui open <id>` in a pane of their own. |
| `the … split opened, but limtui did not start in it` | The pane opened but limtui didn't show within 30 seconds. Close that pane, run `limtui demo --split right` to check the terminal, then try again. |
| `… is not a machine's id` | The id must start with `ios_`, `android_`, `windows_`, `macos_`, `xcode_` or `gradle_`. Check it with `lim`. |
| `lim … get failed: …` | `lim` itself failed; the rest is what it said. If it says the user isn't logged in, ask them to run `lim login`. If the instance is gone, create a new one. |
| `run this in a terminal` | You left out `--split`. Add `--split right`. |

## More

For keys, buttons and the inspector the user sees, read [the README](https://raw.githubusercontent.com/furkankly/limtui/main/README.md).
