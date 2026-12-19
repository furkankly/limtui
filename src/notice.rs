//! A desktop notification, for what ends while the view may not be looked
//! at: a build, an app that crashed. The terminal shows it where it can
//! (OSC 9, or kitty's OSC 99); else the system does, on this computer.

use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq)]
enum How {
    /// `ESC ] 9 ; text BEL`: Ghostty, WezTerm, iTerm2.
    Osc9,
    /// kitty's own, OSC 99.
    Kitty,
    /// `osascript`, on a Mac.
    Mac,
    /// `notify-send`, on Linux.
    Linux,
}

/// How this terminal and computer show one. Inside tmux the terminal is not
/// known, so the system shows it; over SSH the system is another's, so the
/// terminal does.
fn how(env: &impl Fn(&str) -> Option<String>) -> How {
    let set = |name: &str| env(name).filter(|v| !v.is_empty());
    let program = set("TERM_PROGRAM").unwrap_or_default().to_ascii_lowercase();
    let term = set("TERM").unwrap_or_default();
    let remote = set("SSH_CONNECTION").is_some() || set("SSH_TTY").is_some();
    let kitty = term == "xterm-kitty" || (set("KITTY_WINDOW_ID").is_some() && program.is_empty());
    if kitty {
        return How::Kitty;
    }
    if remote || matches!(program.as_str(), "ghostty" | "wezterm" | "iterm.app") {
        return How::Osc9;
    }
    if cfg!(target_os = "macos") {
        How::Mac
    } else {
        How::Linux
    }
}

/// Text that cannot end the sequence it is put in.
fn clean(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

/// What the terminal is sent, where it shows it.
fn sequence(how: How, title: &str, body: &str) -> Option<String> {
    let (title, body) = (clean(title), clean(body));
    match how {
        How::Osc9 => Some(format!("\x1b]9;{title}: {body}\x07")),
        How::Kitty => Some(format!(
            "\x1b]99;i=limview:d=0;{title}\x1b\\\x1b]99;i=limview:d=1:p=body;{body}\x1b\\"
        )),
        How::Mac | How::Linux => None,
    }
}

/// Shows `title` and `body` as a notification. Never waits. `through`
/// sends an escape sequence to the terminal.
pub fn notify(title: &str, body: &str, through: &dyn Fn(&str)) {
    let how = how(&|name: &str| std::env::var(name).ok());
    if let Some(sequence) = sequence(how, title, body) {
        through(&sequence);
        return;
    }
    let (title, body) = (clean(title), clean(body));
    let mut command = if how == How::Mac {
        // Given as arguments: nothing in them is read as AppleScript.
        let mut c = Command::new("osascript");
        c.args([
            "-e",
            "on run argv",
            "-e",
            "display notification (item 2 of argv) with title (item 1 of argv)",
            "-e",
            "end run",
            &title,
            &body,
        ]);
        c
    } else {
        let mut c = Command::new("notify-send");
        c.args([&title, &body]);
        c
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Ok(mut child) = command.spawn() {
        std::thread::spawn(move || child.wait());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |name| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| (*v).to_owned())
        }
    }

    #[test]
    fn each_terminal_shows_it_its_own_way() {
        assert_eq!(how(&env(&[("TERM_PROGRAM", "ghostty")])), How::Osc9);
        assert_eq!(how(&env(&[("TERM", "xterm-kitty")])), How::Kitty);
        let system = if cfg!(target_os = "macos") {
            How::Mac
        } else {
            How::Linux
        };
        // tmux hides the terminal; Rex shows none of these.
        assert_eq!(
            how(&env(&[("TERM_PROGRAM", "tmux"), ("TERM", "tmux-256color")])),
            system
        );
        assert_eq!(how(&env(&[("TERM_PROGRAM", "rex")])), system);
        assert_eq!(
            how(&env(&[("TERM_PROGRAM", "tmux"), ("SSH_TTY", "/dev/ttys1")])),
            How::Osc9
        );
    }

    #[test]
    fn its_words_cannot_end_the_sequence() {
        assert_eq!(
            sequence(How::Osc9, "Build", "ok\x07\x1b]0;x").unwrap(),
            "\x1b]9;Build: ok]0;x\x07"
        );
        assert!(sequence(How::Kitty, "a", "b").unwrap().contains("p=body;b"));
        assert_eq!(sequence(How::Mac, "a", "b"), None);
    }
}
