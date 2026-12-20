//! A host that draws for itself: `--pipe` writes a line of JSON for each frame
//! and reads the room, the pointer and the keys as lines. Nothing here is one
//! host's own, so an agent's pane and a test use it alike.
//!
//! Out, one JSON object a line, by its `says`:
//!   machine    id, kind
//!   frame      shm, width, height, columns, rows, column, row
//!              (RGBA; the reader unlinks it; column and row: where in the room)
//!   error      text
//! and with the console, which is drawn by the same code as in a terminal:
//!   chrome     rows of runs [text, fg, bg, flags], mark   (what the console shows)
//!   mark       rgba, width, height, columns                (limtui's mark, at a size)
//!   copy       text           (for this computer's clipboard)
//!   notice     title, text    (a notice for the person)
//!   closed                    (the person closed the view)
//!
//! In, one line each:
//!   room <columns> <rows> <cell width> <cell height>   the room to draw in
//!   shown | dropped                                     what became of a frame
//!   again                                               send the frame once more
//!   pointer down|up|move <x> <y> [left|right|middle] [alt]
//!                                                       x and y from 0 to 1
//!   scroll <x> <y> <ticks>
//!   mouse <code> <x> <y> [up]     with the console: the mouse as a terminal
//!                                 reports it (SGR codes), x and y in pixels
//!   key <name or JSON character> [shift] [alt] [ctrl] [cmd]
//!   keys <JSON string>            a key's bytes, as a terminal sent them
//!   control <letter> | text <JSON string>
//!   focus in | focus out          the pane took or lost the keys
//!   quit

use serde_json::{Value, json};

use crate::control::Action;
use crate::input::{self, Input, Key, Mods, Struck};

#[derive(Debug, PartialEq)]
pub enum Said {
    Room {
        columns: u32,
        rows: u32,
        cell: (u32, u32),
    },
    Shown,
    Dropped,
    Again,
    Pointer {
        action: Action,
        /// 1 primary, 2 secondary, 4 middle.
        button: i32,
        x: f64,
        y: f64,
        /// Alt held: on a phone, the primary button pinches.
        alt: bool,
    },
    Scroll {
        x: f64,
        y: f64,
        ticks: f32,
    },
    /// The mouse as a terminal tells it, for the console.
    Mouse {
        code: u16,
        x: i32,
        y: i32,
        released: bool,
    },
    /// Keys, as the terminal's reader tells them.
    Keys(Vec<Input>),
    Text(String),
    /// Whether the host's pane has the keys.
    Focus(bool),
    Quit,
}

pub fn read(line: &str) -> Option<Said> {
    let line = line.trim();
    let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
    let words: Vec<&str> = rest.split_whitespace().collect();
    let part = |i: usize| -> Option<f64> {
        let n: f64 = words.get(i)?.parse().ok()?;
        n.is_finite().then_some(n.clamp(0.0, 1.0))
    };
    Some(match word {
        "shown" => Said::Shown,
        "dropped" => Said::Dropped,
        "again" => Said::Again,
        "quit" => Said::Quit,
        "room" => {
            let n = |i: usize| words.get(i)?.parse::<u32>().ok().filter(|n| *n > 0);
            Said::Room {
                columns: n(0)?,
                rows: n(1)?,
                cell: (n(2)?, n(3)?),
            }
        }
        "pointer" => {
            let alt = words.last() == Some(&"alt") && words.len() > 3;
            let button = words.get(3).filter(|_| !(alt && words.len() == 4));
            if words.len() > 4 + usize::from(alt) {
                return None;
            }
            Said::Pointer {
                action: match *words.first()? {
                    "down" => Action::Down,
                    "up" => Action::Up,
                    "move" => Action::Move,
                    _ => return None,
                },
                x: part(1)?,
                y: part(2)?,
                button: match button.copied() {
                    None | Some("left") => 1,
                    Some("right") => 2,
                    Some("middle") => 4,
                    Some(_) => return None,
                },
                alt,
            }
        }
        "mouse" => {
            let n = |i: usize| words.get(i)?.parse::<i32>().ok().filter(|n| *n >= 0);
            let released = match words.get(3) {
                None => false,
                Some(&"up") => true,
                Some(_) => return None,
            };
            if words.len() > 4 {
                return None;
            }
            Said::Mouse {
                code: words.first()?.parse::<u16>().ok().filter(|c| *c < 256)?,
                x: n(1)?,
                y: n(2)?,
                released,
            }
        }
        "focus" => match rest.trim() {
            "in" => Said::Focus(true),
            "out" => Said::Focus(false),
            _ => return None,
        },
        "scroll" => Said::Scroll {
            x: part(0)?,
            y: part(1)?,
            ticks: words.get(2)?.parse().ok().filter(|t: &f32| t.is_finite())?,
        },
        "key" => {
            // A character as a JSON string, or a key's name; then what is held.
            let (key, held) = if rest.starts_with('"') {
                let mut strings = serde_json::Deserializer::from_str(rest).into_iter::<String>();
                let text = strings.next()?.ok()?;
                let mut chars = text.chars();
                let c = chars.next().filter(|_| chars.next().is_none())?;
                (Struck::Char(c), &rest[strings.byte_offset()..])
            } else {
                let held = rest.split_once(' ').map_or("", |(_, held)| held);
                (Struck::Named(named(words.first()?)?), held)
            };
            let mut mods = Mods::default();
            for word in held.split_whitespace() {
                let held = match word {
                    "shift" => &mut mods.shift,
                    "alt" => &mut mods.alt,
                    "ctrl" => &mut mods.ctrl,
                    "cmd" => &mut mods.cmd,
                    _ => return None,
                };
                *held = true;
            }
            Said::Keys(vec![input::chord(key, mods)?])
        }
        "keys" => match serde_json::from_str(rest).ok()? {
            Value::String(text) => Said::Keys(keys(text.into_bytes())?),
            _ => return None,
        },
        "control" => {
            let mut letters = words.first()?.chars();
            let letter = letters.next().filter(char::is_ascii_lowercase)?;
            letters
                .next()
                .is_none()
                .then_some(Said::Keys(vec![Input::Control(letter)]))?
        }
        "text" => match serde_json::from_str(rest).ok()? {
            Value::String(text) if !text.is_empty() => Said::Text(text),
            _ => return None,
        },
        _ => return None,
    })
}

/// A key by the name a host gives it.
fn named(name: &str) -> Option<Key> {
    Some(match name {
        "enter" => Key::Enter,
        "backspace" => Key::Backspace,
        "tab" => Key::Tab,
        "escape" => Key::Escape,
        "left" => Key::Left,
        "right" => Key::Right,
        "up" => Key::Up,
        "down" => Key::Down,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "delete" => Key::Delete,
        "insert" => Key::Insert,
        f => Key::F(
            f.strip_prefix('f')?
                .parse()
                .ok()
                .filter(|n| (1..=12).contains(n))?,
        ),
    })
}

/// The keys in what a terminal sent, read as the terminal's own are.
fn keys(mut bytes: Vec<u8>) -> Option<Vec<Input>> {
    let keys: Vec<Input> = input::parse(&mut bytes)
        .into_iter()
        .filter(|i| {
            matches!(
                i,
                Input::Key(_) | Input::Control(_) | Input::Chord(..) | Input::Text(_)
            )
        })
        .collect();
    // An Escape alone is the key, as the terminal's reader takes it in time.
    match (&keys[..], &bytes[..]) {
        ([], [0x1b]) => Some(vec![Input::Key(Key::Escape)]),
        ([], _) => None,
        _ => Some(keys),
    }
}

/// One line to the host.
pub fn say(says: &str, mut more: Value) {
    more["says"] = json!(says);
    let _ = crate::screen::write(format!("{more}\n").as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_read() {
        let room = Said::Room {
            columns: 40,
            rows: 30,
            cell: (10, 20),
        };
        assert_eq!(read("room 40 30 10 20"), Some(room));
        assert_eq!(read("shown\n"), Some(Said::Shown));
        let mouse = |code, released| Said::Mouse {
            code,
            x: 125,
            y: 41,
            released,
        };
        assert_eq!(read("mouse 0 125 41"), Some(mouse(0, false)));
        assert_eq!(read("mouse 0 125 41 up"), Some(mouse(0, true)));
        assert_eq!(read("mouse 35 125 41"), Some(mouse(35, false)));
        assert_eq!(read("mouse 0 -1 41"), None);
        assert_eq!(read("mouse 0 1 41 down"), None);
        assert_eq!(read("focus out"), Some(Said::Focus(false)));
        assert_eq!(read("focus sideways"), None);
        let down = Said::Pointer {
            action: Action::Down,
            button: 2,
            x: 0.5,
            y: 1.0,
            alt: false,
        };
        assert_eq!(read("pointer down 0.5 1.5 right"), Some(down));
        let pinch = |action, alt| Said::Pointer {
            action,
            button: 1,
            x: 0.25,
            y: 0.75,
            alt,
        };
        assert_eq!(
            read("pointer down 0.25 0.75 left alt"),
            Some(pinch(Action::Down, true))
        );
        assert_eq!(
            read("pointer move 0.25 0.75 alt"),
            Some(pinch(Action::Move, true))
        );
        assert_eq!(
            read("pointer up 0.25 0.75 left"),
            Some(pinch(Action::Up, false))
        );
        let keys = |k: &[Input]| Some(Said::Keys(k.to_vec()));
        assert_eq!(read("key pageup"), keys(&[Input::Key(Key::PageUp)]));
        assert_eq!(read("control c"), keys(&[Input::Control('c')]));
        // What is held, by name; a character as JSON, a space too.
        let held = |shift, alt, ctrl, cmd| Mods {
            shift,
            alt,
            ctrl,
            cmd,
        };
        assert_eq!(
            read("key f5 shift alt"),
            keys(&[Input::Chord(
                Struck::Named(Key::F(5)),
                held(true, true, false, false)
            )])
        );
        assert_eq!(
            read(r#"key " " ctrl"#),
            keys(&[Input::Chord(
                Struck::Char(' '),
                held(false, false, true, false)
            )])
        );
        assert_eq!(read(r#"key "q" ctrl"#), keys(&[Input::Quit]));
        assert_eq!(
            read(r#"key "s" cmd"#),
            keys(&[Input::Chord(
                Struck::Char('s'),
                held(false, false, false, true)
            )])
        );
        // A key the host has no name for, as the terminal's bytes.
        assert_eq!(
            read(r#"keys "\u001b[1;2A\u001bOP""#),
            keys(&[
                Input::Chord(Struck::Named(Key::Up), held(true, false, false, false)),
                Input::Key(Key::F(1))
            ])
        );
        assert_eq!(read(r#"keys "\u001b""#), keys(&[Input::Key(Key::Escape)]));
        assert_eq!(
            read(r#"text "a  \"b\"""#),
            Some(Said::Text("a  \"b\"".into()))
        );
    }

    #[test]
    fn what_is_not_a_line_is_nothing() {
        for line in [
            "",
            "room 0 30 10 20",
            "room 40 30",
            "pointer down x 1",
            "pointer hover 0 0",
            "pointer down 0 0 fourth",
            "pointer down 0 0 left alt more",
            "pointer down 0 0 alt left",
            "scroll 0 0 NaN",
            "key f13",
            "key enter hyper",
            r#"key "ab" ctrl"#,
            r#"keys "\u001b[<0;1;1M""#,
            "control C",
            "control cc",
            "text hello",
            "text \"\"",
            "frame",
        ] {
            assert_eq!(read(line), None, "{line}");
        }
    }
}
