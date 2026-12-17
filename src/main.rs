//! See and use a cloud machine from the terminal, beside an agent.
//!
//! The view owns the machine: it deletes the one it started when it closes,
//! however it closes. Should it be killed outright, the machine's own limits
//! end it.

mod control;
mod demo;
mod input;
mod lim;
mod link;
mod peer;
mod pipe;
mod player;
mod screen;

use std::process::ExitCode;

use lim::Kind;
use screen::Out;
use serde_json::json;

const USAGE: &str = "\
See and use a cloud machine from your terminal.

Usage:
  sidescreen                                         Show the machine lim last started in
                                                     this workspace: the one an agent here uses
  sidescreen windows|macos|iphone|android [--keep]   Start a machine and show it
  sidescreen open <id>                               Show a machine that already runs
  sidescreen ls                                      The machines sidescreen started, as JSON
  sidescreen stop [<id>]                             Delete one machine, or all of those
  sidescreen demo                                    A pretend phone, without Limrun

Options:
  --keep      Leave the machine running when the view is closed
  --pipe      Draw nothing: name each frame on stdout for a host that draws it,
              and read the pointer and keys from stdin (an agent's pane does)

It draws in the terminal it runs in, which must show pictures the way kitty
does: Ghostty, kitty and Rex do.

In the view, Ctrl+Q closes it, and on a phone the Home key goes to the home
screen. Closing the view deletes the machine it started, not one it opened
or found in the workspace.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            if args.iter().any(|a| a == "--pipe") {
                pipe::say("error", json!({ "text": message }));
            }
            eprintln!("sidescreen: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let (flags, words): (Vec<&str>, Vec<&str>) = args
        .iter()
        .map(String::as_str)
        .partition(|a| a.starts_with('-'));
    if flags.iter().any(|f| matches!(*f, "-h" | "--help")) {
        println!("{USAGE}");
        return Ok(());
    }
    let known = ["--keep", "--pipe"];
    if let Some(unknown) = flags.iter().find(|f| !known.contains(f)) {
        return Err(format!("unknown option {unknown}\n\n{USAGE}"));
    }
    let keep = flags.contains(&"--keep");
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
    let kind_of = |id: &str| Kind::of_id(id).ok_or(format!("{id} is not a machine's id"));

    match words.as_slice() {
        ["demo"] => {
            check()?;
            player::demo(out)
        }
        ["ls"] => {
            println!("{}", serde_json::Value::from(lim::started()?));
            Ok(())
        }
        ["stop"] => lim::started()?
            .iter()
            .filter_map(|m| m["id"].as_str())
            .try_for_each(|id| lim::delete(kind_of(id)?, id)),
        ["stop", id] => lim::delete(kind_of(id)?, id),
        [] | ["here"] => {
            check()?;
            let machine = lim::here()?;
            told(
                "machine",
                json!({ "id": machine.id, "kind": machine.kind.name() }),
            );
            player::play(&machine, out)
        }
        ["open", id] => {
            check()?;
            let machine = lim::get(kind_of(id)?, id)?;
            told(
                "machine",
                json!({ "id": machine.id, "kind": machine.kind.name() }),
            );
            player::play(&machine, out)
        }
        [name] => {
            let kind =
                Kind::parse(name).ok_or_else(|| format!("unknown command {name}\n\n{USAGE}"))?;
            // Before the machine, which costs money from its first second.
            check()?;
            told("starting", json!({ "kind": kind.name() }));
            let machine = lim::create(kind)?;
            told("machine", json!({ "id": machine.id, "kind": kind.name() }));
            let played = player::play(&machine, out);
            if keep {
                return played;
            }
            told("deleting", json!({ "id": machine.id }));
            eprintln!("Deleting {}…", kind.name());
            played.and(lim::delete(kind, &machine.id))
        }
        _ => Err(format!("too many arguments\n\n{USAGE}")),
    }
}
