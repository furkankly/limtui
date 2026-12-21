//! A split beside the caller, made by the terminal it runs in, for a view that
//! draws itself. Only when asked, with `--split`: limtui never needs one, and
//! a terminal it does not know gets no split, only a reason.
//!
//! Each terminal is found by what it puts in the environment of the programs
//! in its panes, and split with its own command, next to the pane the caller
//! is in: an agent's shell has the same environment as the agent's pane.

use std::process::{Command, Stdio};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Direction {
    Right,
    Left,
    Down,
    Up,
}

impl Direction {
    pub fn parse(word: &str) -> Option<Self> {
        Some(match word {
            "right" => Self::Right,
            "left" => Self::Left,
            "down" | "below" => Self::Down,
            "up" | "above" => Self::Up,
            _ => return None,
        })
    }

    fn sideways(self) -> bool {
        matches!(self, Self::Right | Self::Left)
    }

    /// Whether the new pane comes before the caller's.
    fn first(self) -> bool {
        matches!(self, Self::Left | Self::Up)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Terminal {
    /// `REX_BLOCK`: the caller's block.
    Rex { block: String },
    /// `TMUX` and `TMUX_PANE`.
    Tmux { pane: String },
    /// `WEZTERM_PANE`.
    Wezterm { pane: String },
    /// `KITTY_WINDOW_ID`, through kitty's remote control.
    Kitty { window: String },
}

/// WezTerm on macOS reads a picture's shared memory as a file, which macOS
/// refuses (wezterm/wezterm#7631), so not one frame would show in its split.
pub const WEZTERM_ON_MACOS: &str = "WezTerm cannot show limtui's pictures on macOS: it cannot read \
     the shared memory they come through. Run limtui in Ghostty, kitty or Rex";

/// The terminal the caller is in, from its environment. A terminal started
/// from another inherits the other's settings, so a pane's id counts only
/// beside the mark its own terminal sets afresh in every pane: TERM_PROGRAM,
/// or TERM for kitty. A multiplexer comes first: its panes are on screen.
pub fn detect(env: &impl Fn(&str) -> Option<String>) -> Result<Terminal, String> {
    let set = |name: &str| env(name).filter(|v| !v.is_empty());
    let program = set("TERM_PROGRAM").unwrap_or_default();
    let term = set("TERM").unwrap_or_default();
    if let Some(pane) = set("TMUX_PANE").filter(|_| program == "tmux" && set("TMUX").is_some()) {
        return Ok(Terminal::Tmux { pane });
    }
    if let Some(window) = set("KITTY_WINDOW_ID").filter(|_| term == "xterm-kitty") {
        return Ok(Terminal::Kitty { window });
    }
    if let Some(pane) = set("WEZTERM_PANE").filter(|_| program == "WezTerm") {
        if cfg!(target_os = "macos") {
            return Err(WEZTERM_ON_MACOS.into());
        }
        return Ok(Terminal::Wezterm { pane });
    }
    if let Some(block) = set("REX_BLOCK").filter(|_| program == "rex") {
        return Ok(Terminal::Rex { block });
    }
    Err(
        "this terminal is not one limtui can split: Rex, tmux and kitty are, and WezTerm \
         on Linux. Run limtui in a pane of your own instead"
            .into(),
    )
}

impl Terminal {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Rex { .. } => "rex",
            Self::Tmux { .. } => "tmux",
            Self::Wezterm { .. } => "wezterm",
            Self::Kitty { .. } => "kitty",
        }
    }

    /// The command that opens the split and runs `program` in it, keeping the
    /// caller's pane in front. `share` is the new pane's part, in percent.
    pub fn command(
        &self,
        to: Direction,
        share: u32,
        cwd: &str,
        program: &[String],
    ) -> Result<Vec<String>, String> {
        let mut argv: Vec<String> = match self {
            Self::Rex { block } => {
                let way = match to {
                    Direction::Right => "right",
                    Direction::Left => "left",
                    Direction::Down => "below",
                    Direction::Up => "above",
                };
                words(&[
                    "rex",
                    "run",
                    "--json",
                    "--shell=none",
                    "--focus=false",
                    "--label",
                    "limtui",
                ])
                .chain(words(&[
                    "-b",
                    block,
                    "--split",
                    way,
                    "--ratio",
                    &share.to_string(),
                ]))
                .chain(words(&["--cwd", cwd]))
                .collect()
            }
            Self::Tmux { pane } => {
                let mut argv = words(&["tmux", "split-window", "-d", "-P", "-F", "#{pane_id}"])
                    .collect::<Vec<_>>();
                argv.push(if to.sideways() { "-h" } else { "-v" }.into());
                if to.first() {
                    argv.push("-b".into());
                }
                // tmux reads `-c` as a format, where `#(…)` runs a command:
                // a folder's `#` is written `##`.
                let cwd = cwd.replace('#', "##");
                argv.extend(words(&["-t", pane, "-l", &format!("{share}%"), "-c", &cwd]));
                argv
            }
            Self::Wezterm { pane } => {
                let way = match to {
                    Direction::Right => "--right",
                    Direction::Left => "--left",
                    Direction::Down => "--bottom",
                    Direction::Up => "--top",
                };
                words(&["wezterm", "cli", "split-pane", "--pane-id", pane, way])
                    .chain(words(&["--percent", &share.to_string(), "--cwd", cwd]))
                    .collect()
            }
            Self::Kitty { window } => {
                // kitty's splits layout places a new window right of or
                // below the one it splits, and nowhere else.
                let location = match to {
                    Direction::Right => "--location=vsplit",
                    Direction::Down => "--location=hsplit",
                    _ => return Err("kitty splits only to the right or down".into()),
                };
                words(&[
                    "kitten",
                    "@",
                    "launch",
                    location,
                    "--keep-focus",
                    "--type=window",
                ])
                .chain(words(&[
                    "--next-to",
                    &format!("id:{window}"),
                    "--bias",
                    &share.to_string(),
                ]))
                .chain(words(&["--cwd", cwd]))
                .collect()
            }
        };
        argv.push("--".into());
        argv.extend(program.iter().cloned());
        Ok(argv)
    }

    /// Opens the split, and says what the terminal calls the new pane.
    pub fn open(
        &self,
        to: Direction,
        share: u32,
        cwd: &str,
        program: &[String],
    ) -> Result<String, String> {
        let mut argv = self.command(to, share, cwd, program)?;
        if let Self::Kitty { window } = self {
            // The person's layout is theirs, never changed: vsplit and hsplit
            // are the splits layout's alone, and another layout places the
            // new window as it places any.
            let ls = run(&words(&["kitten", "@", "ls"]).collect::<Vec<_>>()).ok();
            let layout = ls
                .and_then(|ls| serde_json::from_str(&ls).ok())
                .and_then(|ls| kitty_layout(&ls, window));
            match layout.as_deref() {
                None | Some("splits") => {}
                Some("stack") => {
                    return Err(
                        "kitty's tab is in its stack layout, which shows one window \
                                at a time: switch it to another, as splits, to see limtui beside"
                            .into(),
                    );
                }
                Some(_) => {
                    for word in &mut argv {
                        if word.starts_with("--location=") {
                            *word = "--location=after".into();
                        }
                    }
                }
            }
        }
        let said = match (self, run(&argv)) {
            // An older kitty, as Ubuntu 24.04's 0.32, places a window only by
            // its tab, beside that tab's active window (the caller's own when
            // it asked from there), and always shares the room evenly.
            (Self::Kitty { window }, Err(e)) if e.contains("--next-to") => {
                run(&older_kitty(&argv, window))?
            }
            (_, said) => said?,
        };
        Ok(match self {
            Self::Rex { .. } => serde_json::from_str::<serde_json::Value>(&said)
                .ok()
                .and_then(|v| {
                    v.pointer("/block_ids/0")
                        .and_then(|b| b.as_str())
                        .map(str::to_owned)
                })
                .unwrap_or_default(),
            _ => said.trim().to_owned(),
        })
    }
}

/// A kitty split asked in words an older kitty knows: no `--next-to`, so the
/// window's tab is matched; no `--bias`; and `--keep-focus` by its old name.
fn older_kitty(argv: &[String], window: &str) -> Vec<String> {
    let mut older = Vec::with_capacity(argv.len());
    let mut words = argv.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--next-to" => {
                words.next();
                older.extend(["--match".to_owned(), format!("window_id:{window}")]);
            }
            "--bias" => {
                words.next();
            }
            "--keep-focus" => older.push("--dont-take-focus".to_owned()),
            _ => older.push(word.clone()),
        }
    }
    older
}

/// Where a view is: its terminal, its pane there, and how that terminal is
/// reached from outside it (tmux's socket, kitty's listening address).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub terminal: String,
    pub pane: String,
    pub at: Option<String>,
}

/// The pane this program runs in, where it is one of a terminal limtui
/// splits.
pub fn place(env: impl Fn(&str) -> Option<String>) -> Option<Place> {
    let terminal = detect(&env).ok()?;
    let set = |name: &str| env(name).filter(|v| !v.is_empty());
    let (pane, at) = match &terminal {
        Terminal::Rex { block } => (block.clone(), None),
        Terminal::Tmux { pane } => (
            pane.clone(),
            set("TMUX").and_then(|t| t.split(',').next().map(str::to_owned)),
        ),
        Terminal::Wezterm { pane } => (pane.clone(), None),
        Terminal::Kitty { window } => (window.clone(), set("KITTY_LISTEN_ON")),
    };
    Some(Place {
        terminal: terminal.name().to_owned(),
        pane,
        at,
    })
}

impl Place {
    /// Whether the terminal still shows the pane: a closed pane's program
    /// may outlive it. `None` where the terminal cannot be asked.
    pub fn exists(&self) -> Option<bool> {
        let pane = self.pane.as_str();
        let mut argv: Vec<String> = match self.terminal.as_str() {
            "rex" => words(&["rex", "block", "ls", "-s", pane, "--json"]).collect(),
            "tmux" => words(&["tmux"]).collect(),
            "wezterm" => words(&["wezterm", "cli", "list", "--format", "json"]).collect(),
            "kitty" => words(&["kitten", "@", "--to", self.at.as_deref()?]).collect(),
            _ => return None,
        };
        match self.terminal.as_str() {
            "tmux" => {
                if let Some(socket) = &self.at {
                    argv.extend(words(&["-S", socket]));
                }
                argv.extend(words(&["display-message", "-p", "-t", pane, "#{pane_id}"]));
            }
            "kitty" => argv.extend(["ls".to_owned(), "--match".to_owned(), format!("id:{pane}")]),
            _ => {}
        }
        let out = Command::new(&argv[0])
            .args(&argv[1..])
            .stdin(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            // Gone only where the terminal says the pane is: a refusal, or a
            // terminal that cannot be asked, says nothing of it.
            let said = String::from_utf8_lossy(&out.stderr).to_lowercase();
            let gone = [
                "no such",
                "can't find",
                "cannot find",
                "no matching",
                "not found",
                "no server",
            ]
            .iter()
            .any(|w| said.contains(w));
            return gone.then_some(false);
        }
        let said = String::from_utf8_lossy(&out.stdout);
        let json = || serde_json::from_str::<serde_json::Value>(&said).ok();
        Some(match self.terminal.as_str() {
            // A block Rex lists lives, placed in a window or not: one taken
            // out of its window may be put back. A closed one is not listed.
            "rex" => json().is_some_and(|v| {
                v["blocks"]
                    .as_array()
                    .is_some_and(|blocks| blocks.iter().any(|b| b["block_id"] == pane))
            }),
            "tmux" => said.trim() == pane,
            "wezterm" => json().is_some_and(|v| {
                v.as_array().is_some_and(|panes| {
                    panes.iter().any(|p| {
                        p["pane_id"].as_u64().map(|n| n.to_string()).as_deref() == Some(pane)
                    })
                })
            }),
            _ => true,
        })
    }
}

/// The layout of the kitty tab that holds `window`, from `kitten @ ls`.
fn kitty_layout(ls: &serde_json::Value, window: &str) -> Option<String> {
    let window: u64 = window.parse().ok()?;
    ls.as_array()?
        .iter()
        .flat_map(|os_window| os_window["tabs"].as_array().into_iter().flatten())
        .find(|tab| {
            tab["windows"]
                .as_array()
                .is_some_and(|ws| ws.iter().any(|w| w["id"].as_u64() == Some(window)))
        })
        .and_then(|tab| tab["layout"].as_str())
        .map(str::to_owned)
}

fn words<'a>(list: &'a [&'a str]) -> impl Iterator<Item = String> + 'a {
    list.iter().map(|w| (*w).to_owned())
}

fn run(argv: &[String]) -> Result<String, String> {
    let (program, args) = argv.split_first().ok_or("nothing to run")?;
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                format!("{program} is not on PATH, so no split could be made")
            }
            _ => format!("could not run {program}: {e}"),
        })?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        let hint = if program == "kitten" && !said.contains("Unknown option") {
            ". kitty splits through its remote control: add `allow_remote_control yes` to kitty.conf"
        } else {
            ""
        };
        return Err(format!("{program} made no split: {}{hint}", said.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_kitty_is_asked_by_the_tab() {
        let argv = Terminal::Kitty { window: "2".into() }
            .command(
                Direction::Right,
                40,
                "/w",
                &["/bin/limtui".into(), "demo".into()],
            )
            .unwrap();
        assert_eq!(
            older_kitty(&argv, "2").join(" "),
            "kitten @ launch --location=vsplit --dont-take-focus --type=window --match window_id:2 --cwd /w -- /bin/limtui demo"
        );
    }

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| (*v).to_owned())
        }
    }

    #[test]
    fn the_terminal_is_the_one_whose_own_mark_is_there() {
        let rex = Terminal::Rex {
            block: "block:1".into(),
        };
        let in_rex = [
            ("REX_BLOCK", "block:1"),
            ("TERM_PROGRAM", "rex"),
            ("TERM", "xterm-256color"),
        ];
        assert_eq!(detect(&env(&in_rex)), Ok(rex));
        // tmux started in Rex: its panes keep REX_BLOCK, and are tmux's.
        let tmux_in_rex = [
            ("REX_BLOCK", "block:1"),
            ("TMUX", "/tmp/t,1,0"),
            ("TMUX_PANE", "%3"),
            ("TERM_PROGRAM", "tmux"),
            ("TERM", "tmux-256color"),
        ];
        assert_eq!(
            detect(&env(&tmux_in_rex)),
            Ok(Terminal::Tmux { pane: "%3".into() })
        );
        // kitty started from Rex keeps REX_BLOCK and TERM_PROGRAM, and is kitty.
        let kitty_from_rex = [
            ("REX_BLOCK", "block:1"),
            ("TERM_PROGRAM", "rex"),
            ("KITTY_WINDOW_ID", "2"),
            ("TERM", "xterm-kitty"),
        ];
        assert_eq!(
            detect(&env(&kitty_from_rex)),
            Ok(Terminal::Kitty { window: "2".into() })
        );
        // Rex started from kitty keeps KITTY_WINDOW_ID, and is Rex.
        let rex_from_kitty = [
            ("KITTY_WINDOW_ID", "2"),
            ("REX_BLOCK", "block:9"),
            ("TERM_PROGRAM", "rex"),
        ];
        assert_eq!(
            detect(&env(&rex_from_kitty)),
            Ok(Terminal::Rex {
                block: "block:9".into()
            })
        );
        let wezterm = [("WEZTERM_PANE", "4"), ("TERM_PROGRAM", "WezTerm")];
        assert_eq!(
            detect(&env(&wezterm)),
            if cfg!(target_os = "macos") {
                Err(WEZTERM_ON_MACOS.into())
            } else {
                Ok(Terminal::Wezterm { pane: "4".into() })
            }
        );
        // Ghostty started from Rex: REX_BLOCK is left over, and Ghostty is no Rex.
        assert!(
            detect(&env(&[
                ("REX_BLOCK", "block:1"),
                ("TERM_PROGRAM", "ghostty")
            ]))
            .is_err()
        );
        // A shell that left tmux keeps TMUX.
        assert!(
            detect(&env(&[
                ("TMUX", "/tmp/t,1,0"),
                ("TERM_PROGRAM", "Apple_Terminal")
            ]))
            .is_err()
        );
    }

    #[test]
    fn each_split_keeps_the_callers_pane_in_front_and_runs_the_view() {
        let view = vec!["/bin/limtui".to_owned(), "demo".to_owned()];
        let line = |t: Terminal, to| t.command(to, 40, "/w", &view).map(|v| v.join(" "));
        assert_eq!(
            line(
                Terminal::Rex {
                    block: "block:1".into()
                },
                Direction::Right
            )
            .unwrap(),
            "rex run --json --shell=none --focus=false --label limtui -b block:1 --split right --ratio 40 --cwd /w -- /bin/limtui demo"
        );
        assert_eq!(
            line(Terminal::Tmux { pane: "%3".into() }, Direction::Left).unwrap(),
            "tmux split-window -d -P -F #{pane_id} -h -b -t %3 -l 40% -c /w -- /bin/limtui demo"
        );
        assert_eq!(
            line(Terminal::Wezterm { pane: "4".into() }, Direction::Down).unwrap(),
            "wezterm cli split-pane --pane-id 4 --bottom --percent 40 --cwd /w -- /bin/limtui demo"
        );
        assert_eq!(
            line(Terminal::Kitty { window: "2".into() }, Direction::Right).unwrap(),
            "kitten @ launch --location=vsplit --keep-focus --type=window --next-to id:2 --bias 40 --cwd /w -- /bin/limtui demo"
        );
        assert!(line(Terminal::Kitty { window: "2".into() }, Direction::Up).is_err());
    }

    #[test]
    fn kittys_layout_is_the_tab_of_the_window_split() {
        let ls = serde_json::json!([{
            "tabs": [
                {"layout": "stack", "windows": [{"id": 1}]},
                {"layout": "tall", "windows": [{"id": 3}, {"id": 2}]},
            ]
        }]);
        assert_eq!(kitty_layout(&ls, "2").as_deref(), Some("tall"));
        assert_eq!(kitty_layout(&ls, "1").as_deref(), Some("stack"));
        assert_eq!(kitty_layout(&ls, "9"), None);
        assert_eq!(kitty_layout(&ls, "x"), None);
    }
}
