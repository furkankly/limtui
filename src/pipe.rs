//! A host that draws for itself: `--pipe` writes a line of JSON for each frame
//! and reads the room, the pointer and the keys as lines. Nothing here is one
//! host's own, so an agent's pane and a test use it alike.
//!
//! Out, one JSON object a line, by its `says`:
//!   machine    id, kind
//!   frame      shm, width, height, columns, rows   (RGBA; the reader unlinks it)
//!   error      text
//!
//! In, one line each:
//!   room <columns> <rows> <cell width> <cell height>   the room to draw in
//!   shown | dropped                                     what became of a frame
//!   again                                               send the frame once more
//!   pointer down|up|move <x> <y> [left|right|middle] [alt]
//!                                                       x and y from 0 to 1
//!   scroll <x> <y> <ticks>
//!   key <name> | control <letter> | text <JSON string>
//!   quit

use serde_json::{Value, json};

use crate::control::Action;
use crate::input::Key;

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
    Key(Key),
    Control(char),
    Text(String),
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
        "scroll" => Said::Scroll {
            x: part(0)?,
            y: part(1)?,
            ticks: words.get(2)?.parse().ok().filter(|t: &f32| t.is_finite())?,
        },
        "key" => Said::Key(match *words.first()? {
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
            _ => return None,
        }),
        "control" => {
            let mut letters = words.first()?.chars();
            let letter = letters.next().filter(char::is_ascii_lowercase)?;
            letters.next().is_none().then_some(Said::Control(letter))?
        }
        "text" => match serde_json::from_str(rest).ok()? {
            Value::String(text) if !text.is_empty() => Said::Text(text),
            _ => return None,
        },
        _ => return None,
    })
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
        assert_eq!(read("key pageup"), Some(Said::Key(Key::PageUp)));
        assert_eq!(read("control c"), Some(Said::Control('c')));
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
