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
mod player;
mod screen;

use std::process::ExitCode;

use lim::Kind;

const USAGE: &str = "\
See and use a cloud machine from your terminal.

Usage:
  sidescreen windows|macos|iphone|android [--keep]   Start a machine and show it
  sidescreen open <id>                               Show a machine that already runs
  sidescreen ls                                      The machines sidescreen started, as JSON
  sidescreen stop [<id>]                             Delete one machine, or all of those
  sidescreen demo                                    A pretend phone, without Limrun

Options:
  --keep      Leave the machine running when the view is closed

It draws in the terminal it runs in, which must show pictures the way kitty
does: Ghostty, kitty and Rex do.

In the view, Ctrl+Q closes it, and on a phone the Home key goes to the home
screen. Closing the view deletes the machine it started, not one it opened.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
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
    if flags.iter().any(|f| matches!(*f, "-h" | "--help")) || words.is_empty() {
        println!("{USAGE}");
        return Ok(());
    }
    let known = ["--keep"];
    if let Some(unknown) = flags.iter().find(|f| !known.contains(f)) {
        return Err(format!("unknown option {unknown}\n\n{USAGE}"));
    }
    let keep = flags.contains(&"--keep");
    let kind_of = |id: &str| Kind::of_id(id).ok_or(format!("{id} is not a machine's id"));

    match words.as_slice() {
        ["demo"] => {
            screen::check()?;
            player::demo()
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
        ["open", id] => {
            screen::check()?;
            player::play(&lim::get(kind_of(id)?, id)?)
        }
        [name] => {
            let kind =
                Kind::parse(name).ok_or_else(|| format!("unknown command {name}\n\n{USAGE}"))?;
            // Before the machine, which costs money from its first second.
            screen::check()?;
            let machine = lim::create(kind)?;
            let played = player::play(&machine);
            if keep {
                return played;
            }
            eprintln!("Deleting {}…", kind.name());
            played.and(lim::delete(kind, &machine.id))
        }
        _ => Err(format!("too many arguments\n\n{USAGE}")),
    }
}
