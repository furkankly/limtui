//! See and use a Limrun machine from the terminal, beside an agent.
//!
//! It only looks: machines are started and deleted through Limrun, by the
//! agent or the person, and closing the view leaves the machine running.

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
See and use a Limrun machine from your terminal.

Usage:
  limview              Show the machine lim last started in this workspace:
                       the one an agent here uses
  limview open <id>    Show a machine by its id
  limview demo         A pretend phone, without Limrun

Machines are started and deleted with Limrun's lim (lim ios create, lim ios
delete, and so on for android, windows and macos), or by an agent through
Limrun's skills.

Options:
  --pipe      Draw nothing: name each frame on stdout for a host that draws it,
              and read the pointer and keys from stdin (an agent's pane does)

It draws in the terminal it runs in, which must show pictures the way kitty
does: Ghostty, kitty and Rex do.

In the view, Ctrl+Q closes it, and on a phone the Home key goes to the home
screen. Closing the view leaves the machine running.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            if args.iter().any(|a| a == "--pipe") {
                pipe::say("error", json!({ "text": message }));
            }
            eprintln!("limview: {message}");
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
    let known = ["--pipe"];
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
    let kind_of = |id: &str| Kind::of_id(id).ok_or(format!("{id} is not a machine's id"));

    match words.as_slice() {
        ["demo"] => {
            check()?;
            player::demo(out)
        }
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
        [name] => Err(format!(
            "unknown command {name}

{USAGE}"
        )),
        _ => Err(format!("too many arguments\n\n{USAGE}")),
    }
}
