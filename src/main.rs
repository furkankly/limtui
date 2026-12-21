//! See and use a Limrun machine from the terminal, beside an agent.
//!
//! It only looks: machines are started and deleted through Limrun, by the
//! agent or the person, and closing the view leaves the machine running.

mod api;
mod builder;
mod clipboard;
mod console;
mod control;
mod demo;
mod desktop;
mod frame;
mod input;
mod inspect;
mod journal;
mod lim;
mod link;
mod logo;
mod notice;
mod peer;
mod pipe;
mod placeholder;
mod player;
mod screen;
mod settings;

/// Where a thread tells the one that owns some state what it found: each
/// piece of state has one owner, and nothing is shared.
pub(crate) type Tell<T> = std::sync::Arc<dyn Fn(T) + Send + Sync>;
mod shown;
mod side;
mod split;
mod theme;
mod tui;

use std::process::ExitCode;

use lim::Kind;
use screen::Out;
use serde_json::json;

const USAGE: &str = "\
See and use a Limrun machine from your terminal.

Usage:
  limtui              Show the machine lim last started in this workspace:
                      the one an agent here uses
  limtui open <id>    Show a machine by its id. A build machine's (xcode_…,
                      gradle_…) lists its builds, each with how it ended, and
                      shows the chosen one's log (its keys are below)
  limtui demo         A test screen made on this computer, to check that this
                      terminal can show limtui. Needs no Limrun machine
  limtui close [<id>] Close the views of a machine, or all; it runs on
  limtui help         This text

Machines are started and deleted with Limrun's lim (lim ios create, lim ios
delete, and so on for android, windows and macos), or by an agent through
Limrun's skills. limtui needs lim 0.84 or newer, logged in.

Options:
  --split right|left|down|up
              Show it in a new split beside this pane, made by the terminal:
              Rex, tmux or kitty (kitty: right or down), or WezTerm on
              Linux. Says a line of JSON once it shows, and opens no second
              view of a machine already shown
  --pipe      Draw nothing: tell a host what to draw on stdout, the console as
              text and each frame by name, and read the mouse and keys from
              stdin (the Claude Code plugin's pane does)
  --plain     The picture alone, without Limrun's console around it
  -h, --help  This text
  -V, --version
              limtui's version

It draws in a terminal that shows pictures the way kitty does, on this
computer and not over SSH: Ghostty, kitty and Rex do. WezTerm does not on
macOS, where it cannot read the shared memory the pictures come through;
on Linux it is untested. Inside tmux it draws through to the terminal tmux
runs in, once tmux allows it: tmux set -g allow-passthrough on.

The view is Limrun's console: the device in its frame, with its buttons,
numbers and events around it.
  Keys      go to the machine. Alt+drag pinches. Ctrl+Q or Close closes the
            view.
  Paste     on a Mac, an iPhone or an Android, goes on its clipboard and is
            pasted, whole; on Windows it is typed. What is copied on an
            iPhone comes back when you leave the window. A Mac paste over
            about 256 KB is not sent, a longer phone paste is typed in
            pieces, and Windows gets the first 10,000 characters. No paste
            over 1 MB is sent.
  Buttons   Home, Rotate and Inspect (point at the screen to see its
            elements) on a phone, Back and Recents on Android; Sound,
            Record (an mp4, saved and opened when pressed again, and saved
            when the view closes), Open (a web address, or an app to
            install), Screenshot, Connect (not on Windows), Inspector (shows
            or hides it, in a wide view) and Close.
  Inspector Console (one app's output), Events (what you or an agent did on
            the device), Network (what passes through a lim tunnel), Perf
            (each app's CPU and memory), Stats, the device's log, and
            Connect (Limrun's commands for this machine; a click copies).
            Save writes the output or log as it comes and follows it with
            less in a split; Network saves a HAR file.
  Build log / finds, then n and N go to the next and previous match and Esc
            clears it; e goes to the next error, and a click on an error
            opens its file at its line in $EDITOR; c copies, s saves and
            opens it in less, [ and ] move between builds; g and G, Home
            and End, the arrows and PgUp and PgDn scroll.
  Notices   when a build ends, and when an app on the phone crashes.
An app dropped on the terminal installs: .ipa, .app, .zip or .tar.gz on an
iPhone, .apk or .apks on Android, .app, .dmg, .pkg or .zip on a Mac, and
.exe, .msi, .msix, .appx or .zip on Windows. A lost connection is made
again. Closing the view leaves the machine running.

The inspector reads the machine's own API, as Limrun's console does, with
the token lim gives as the view starts; the token is kept in memory only.

Environment:
  LIMTUI_SAVES    where files are saved (default ~/Downloads/limtui)
  LIMTUI_LOG      a file the view writes what happens to, and how it
                   connects
  LIMRUN_BASE_URL  Limrun's account API, https only (default
                   https://api.limrun.com)";

fn main() -> ExitCode {
    // A split's settings, handed over in a file: read before anything else.
    settings::read();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            if args.iter().any(|a| a == "--pipe") {
                pipe::say("error", json!({ "text": message }));
            }
            eprintln!("limtui: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    // `--split` takes a word: `--split right` or `--split=right`.
    let mut split = None;
    let mut rest = vec![];
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let way = match arg {
            "--split" => Some(args.next().unwrap_or("")),
            _ => arg.strip_prefix("--split="),
        };
        match way {
            Some(way) => {
                split = Some(split::Direction::parse(way).ok_or(format!(
                    "--split takes right, left, down or up, not {way:?}"
                ))?)
            }
            None => rest.push(arg),
        }
    }
    let (flags, words): (Vec<&str>, Vec<&str>) = rest.into_iter().partition(|a| a.starts_with('-'));
    if flags.iter().any(|f| matches!(*f, "-h" | "--help")) || words == ["help"] {
        println!("{USAGE}");
        return Ok(());
    }
    if flags.iter().any(|f| matches!(*f, "-V" | "--version")) {
        println!("limtui {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let known = ["--pipe", "--in-split", "--plain"];
    if let Some(unknown) = flags.iter().find(|f| !known.contains(f)) {
        return Err(format!("unknown option {unknown}\n\n{USAGE}"));
    }
    let out = if flags.contains(&"--pipe") {
        Out::Pipe
    } else {
        Out::Terminal
    };
    // Whether this terminal can show a device. A host answers for its own.
    let check = || match out {
        Out::Terminal => screen::check(),
        Out::Pipe => Ok(()),
    };
    let told = |says: &str, more: serde_json::Value| {
        if out == Out::Pipe {
            pipe::say(says, more);
        }
    };

    if let Some(to) = split {
        if out == Out::Pipe {
            return Err("--split and --pipe do not go together: a split draws for itself".into());
        }
        return in_a_split(&words, to, flags.contains(&"--plain"));
    }
    let in_split = flags.contains(&"--in-split");
    let console = !flags.contains(&"--plain");

    match words.as_slice() {
        ["demo"] => shown("demo", out, in_split, || {
            check()?;
            Ok(())
        })
        .and_then(|_entry| player::demo(out, console)),
        [] | ["here"] => {
            check()?;
            let machine = lim::here()?;
            // Noted as shown, as an opened one is: `close` ends it, and
            // `--split` opens no second view of it.
            let id = machine.id.clone();
            let (_entry, machine) = shown(&id, out, in_split, || Ok(machine))?;
            told(
                "machine",
                json!({ "id": machine.id, "kind": machine.kind.name() }),
            );
            player::play(&machine, out, console)
        }
        ["open", id] if let Some(b) = builder::Builder::of_id(id) => {
            if out == Out::Pipe {
                return Err("a build machine has no screen to name to a host".into());
            }
            let (_entry, first) = shown(id, out, in_split, || builder::first(b, id))?;
            builder::run(b, id, first)
        }
        ["open", id] => {
            let (_entry, machine) = shown(id, out, in_split, || {
                check()?;
                lim::get(kind_of(id)?, id)
            })?;
            told(
                "machine",
                json!({ "id": machine.id, "kind": machine.kind.name() }),
            );
            player::play(&machine, out, console)
        }
        ["close"] | ["close", _] => {
            let closed = shown::close(words.get(1).copied());
            println!("{}", json!({ "says": "closed", "ids": closed }));
            Ok(())
        }
        [name] => Err(format!(
            "unknown command {name}

{USAGE}"
        )),
        _ => Err(format!("too many arguments\n\n{USAGE}")),
    }
}

/// Gets a view ready, noted as showing `id` in this terminal while it lasts.
/// In a split, a reason it cannot show is kept on the screen until read: the
/// split would close with it otherwise.
fn shown<T>(
    id: &str,
    out: Out,
    in_split: bool,
    ready: impl FnOnce() -> Result<T, String>,
) -> Result<(Option<shown::Entry>, T), String> {
    // A host's pane is the host's to know of.
    let mut entry = (out == Out::Terminal)
        .then(|| shown::Entry::new(id, split::place(|name: &str| std::env::var(name).ok())));
    match ready() {
        Ok(got) => {
            if let Some(entry) = &mut entry {
                entry.set(shown::State::Showing, None);
            }
            Ok((entry, got))
        }
        Err(why) => {
            if let Some(entry) = &mut entry {
                entry.set(shown::State::Failed, Some(&why));
            }
            if in_split {
                println!("limtui: {why}\r\n\r\nAny key closes this.\r");
                if let Ok(_raw) = screen::Raw::enter() {
                    screen::wait_for_key(std::time::Duration::from_secs(120));
                }
            }
            Err(why)
        }
    }
}

/// Opens a split beside this pane showing the machine, once the machine is
/// known to run, and waits for the view in it to show or say why not.
fn in_a_split(words: &[&str], to: split::Direction, plain: bool) -> Result<(), String> {
    let (id, desktop) = match words {
        ["demo"] => ("demo".to_owned(), false),
        [] | ["here"] => {
            let machine = lim::here()?;
            (machine.id, machine.kind.is_desktop())
        }
        ["open", id] if builder::Builder::of_id(id).is_some() => (id.to_string(), false),
        ["open", id] => {
            let machine = lim::get(kind_of(id)?, id)?;
            (machine.id, machine.kind.is_desktop())
        }
        _ => {
            return Err(format!(
                "--split shows a machine: limtui [open <id> | demo] --split right\n\n{USAGE}"
            ));
        }
    };
    let said = |already: bool, terminal: &str, pane: &str| {
        println!(
            "{}",
            json!({ "says": "shown", "id": id, "already": already, "terminal": terminal, "pane": pane })
        );
    };
    for view in shown::of(&id) {
        if view.state == shown::State::Failed {
            continue;
        }
        match &view.place {
            // Its pane was closed, and the view outlived it: it is shown
            // nowhere, so it goes and a new one is opened.
            Some(place) if place.exists() == Some(false) => shown::end(&view),
            Some(place) => {
                said(true, &place.terminal, &place.pane);
                return Ok(());
            }
            // In a terminal limtui does not split: the person's own view.
            None => {
                said(true, "", "");
                return Ok(());
            }
        }
    }
    let terminal = split::detect(&|name: &str| std::env::var(name).ok())?;
    let me = std::env::current_exe().map_err(|e| format!("where is limtui? {e}"))?;
    // The terminal starts the split's program with its own environment, not
    // this one: what the view needs of this one goes with it. PATH, where
    // `lim` is found, and TMPDIR, where the caller learns that the view
    // shows, on its command line; `lim`'s and the view's settings, which may
    // hold a key, in a file only this user reads, which the view reads and
    // removes at once. Never a key on a command line.
    let mut program = vec!["/usr/bin/env".to_owned()];
    program.extend(
        ["PATH", "TMPDIR"]
            .iter()
            .filter_map(|name| Some(format!("{name}={}", std::env::var(name).ok()?))),
    );
    if let Some(file) = settings::write()? {
        program.push(format!("{}={}", settings::VAR, file.display()));
    }
    program.push(me.to_string_lossy().into_owned());
    program.extend(if id == "demo" {
        vec!["demo".to_owned()]
    } else {
        vec!["open".to_owned(), id.clone()]
    });
    program.push("--in-split".into());
    if plain {
        program.push("--plain".into());
    }
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    // A phone is tall and narrow; a desktop wants room.
    let share = if desktop { 55 } else { 35 };
    // A view that failed before, still showing why, is not the new one.
    let before: Vec<u32> = shown::of(&id).iter().map(|v| v.pid).collect();
    let pane = terminal.open(to, share, &cwd.to_string_lossy(), &program)?;

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::time::Instant::now() < deadline {
        let views: Vec<_> = shown::of(&id)
            .into_iter()
            .filter(|v| !before.contains(&v.pid))
            .collect();
        if views.iter().any(|v| v.state == shown::State::Showing) {
            said(false, terminal.name(), &pane);
            return Ok(());
        }
        if let Some(view) = views.iter().find(|v| v.state == shown::State::Failed) {
            return Err(view
                .error
                .clone()
                .unwrap_or_else(|| "the view in the split failed".into()));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Err(format!(
        "the {} split opened, but limtui did not start in it",
        terminal.name()
    ))
}

/// The kind of machine an id names.
fn kind_of(id: &str) -> Result<Kind, String> {
    Kind::of_id(id).ok_or(format!("{id} is not a machine's id"))
}
