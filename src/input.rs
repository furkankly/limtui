//! What the terminal sends: keys, the mouse, and its answers about pictures.

#[derive(Debug, PartialEq)]
pub enum Input {
    /// The terminal has taken the picture, or refused it and said why.
    Shown(Result<(), String>),
    Mouse {
        code: u16,
        x: i32,
        y: i32,
        released: bool,
    },
    /// Whether the mouse is told in pixels.
    Pixels(bool),
    Text(String),
    /// Pasted, or a file dropped on the terminal, which pastes its path.
    Paste(String),
    /// The terminal's window came to the front, or left it.
    Focus(bool),
    Key(Key),
    /// A letter with Ctrl held.
    Control(char),
    Quit,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Key {
    Enter,
    Backspace,
    Tab,
    Escape,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Delete,
}

impl Key {
    /// Its place on a Mac's keyboard.
    pub fn desktop(self) -> u16 {
        match self {
            Self::Enter => 0x24,
            Self::Tab => 0x30,
            Self::Backspace => 0x33,
            Self::Escape => 0x35,
            Self::Home => 0x73,
            Self::PageUp => 0x74,
            Self::Delete => 0x75,
            Self::End => 0x77,
            Self::PageDown => 0x79,
            Self::Left => 0x7b,
            Self::Right => 0x7c,
            Self::Down => 0x7d,
            Self::Up => 0x7e,
        }
    }

    /// Android's code for it, which iPhones take too. Home is the phone's own.
    pub fn phone(self) -> i32 {
        match self {
            Self::Home => 3,
            Self::Up => 19,
            Self::Down => 20,
            Self::Left => 21,
            Self::Right => 22,
            Self::Tab => 61,
            Self::Enter => 66,
            Self::Backspace => 67,
            Self::PageUp => 92,
            Self::PageDown => 93,
            Self::Escape => 111,
            Self::Delete => 112,
            Self::End => 123,
        }
    }
}

/// Takes every whole input off the front of `bytes`.
pub fn parse(bytes: &mut Vec<u8>) -> Vec<Input> {
    let mut found = vec![];
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        let Some((used, input)) = one(rest) else {
            break;
        };
        found.extend(input);
        at += used;
    }
    bytes.drain(..at);
    found
}

/// The most a paste holds before its end comes: past it, it is typed as it
/// comes. Each read looks through it again for the end, so it bounds that too.
const PASTE_MOST: usize = 1 << 20;

/// Where a paste's end marker is in what follows its start.
fn pasted(body: &[u8]) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = body[from..].iter().position(|c| *c == 0x1b) {
        if body[from + at..].starts_with(b"\x1b[201~") {
            return Some(from + at);
        }
        from += at + 1;
    }
    None
}

/// The first input and its length. `None`: the rest of it is still to come.
fn one(b: &[u8]) -> Option<(usize, Option<Input>)> {
    match b {
        [0x1b, b'_', ..] => {
            let end = b.windows(2).position(|w| w == b"\x1b\\")?;
            let body = String::from_utf8_lossy(&b[2..end]);
            let said = body.split_once(';').map_or("", |(_, said)| said);
            let shown = if said == "OK" {
                Ok(())
            } else {
                Err(said.to_owned())
            };
            Some((end + 2, Some(Input::Shown(shown))))
        }
        [0x1b, b'[', b'2', b'0', b'0', b'~', body @ ..] => match pasted(body) {
            Some(end) => {
                let text = String::from_utf8_lossy(&body[..end]).replace("\r\n", "\n");
                Some((6 + end + 6, Some(Input::Paste(text.replace('\r', "\n")))))
            }
            // A paste whose end has not come keeps what follows, but not
            // forever: Ctrl+Q still quits, and past PASTE_MOST it is taken as
            // typed, as it comes. The start is let go.
            None if body.len() > PASTE_MOST || body.contains(&0x11) => Some((6, None)),
            None => None,
        },
        [0x1b, b'[', ..] => {
            let end = 2 + b[2..].iter().position(|c| (0x40..=0x7e).contains(c))?;
            Some((end + 1, csi(&b[2..end], b[end])))
        }
        [0x1b, b'O', letter, ..] => Some((3, named(b"", *letter).map(Input::Key))),
        // Alone it is the key. A sequence comes with its rest.
        [0x1b] => Some((1, Some(Input::Key(Key::Escape)))),
        [0x1b, ..] => Some((1, None)),
        [0x11, ..] => Some((1, Some(Input::Quit))), // Ctrl+Q
        [b'\r', ..] => Some((1, Some(Input::Key(Key::Enter)))),
        [b'\t', ..] => Some((1, Some(Input::Key(Key::Tab)))),
        [0x7f, ..] => Some((1, Some(Input::Key(Key::Backspace)))),
        [c @ 1..=26, ..] => Some((1, Some(Input::Control(char::from(c + b'a' - 1))))),
        [0..0x20, ..] => Some((1, None)),
        _ => {
            let end = b.iter().position(|c| *c < 0x20 || *c == 0x7f);
            let run = &b[..end.unwrap_or(b.len())];
            let whole = match std::str::from_utf8(run) {
                Ok(s) => s,
                // A character cut by the read: take what is before it.
                Err(e) if e.error_len().is_none() && e.valid_up_to() > 0 => {
                    std::str::from_utf8(&run[..e.valid_up_to()]).unwrap_or("")
                }
                Err(e) if e.error_len().is_none() => return None,
                Err(_) => return Some((1, None)),
            };
            Some((whole.len(), Some(Input::Text(whole.to_owned()))))
        }
    }
}

fn named(params: &[u8], end: u8) -> Option<Key> {
    // After a `;` come the modifiers.
    let number = params.split(|c| *c == b';').next().unwrap_or(b"");
    Some(match (number, end) {
        (_, b'A') => Key::Up,
        (_, b'B') => Key::Down,
        (_, b'C') => Key::Right,
        (_, b'D') => Key::Left,
        (_, b'H') | (b"1" | b"7", b'~') => Key::Home,
        (_, b'F') | (b"4" | b"8", b'~') => Key::End,
        (b"3", b'~') => Key::Delete,
        (b"5", b'~') => Key::PageUp,
        (b"6", b'~') => Key::PageDown,
        _ => return None,
    })
}

fn csi(params: &[u8], end: u8) -> Option<Input> {
    if params.is_empty() && matches!(end, b'I' | b'O') {
        return Some(Input::Focus(end == b'I'));
    }
    if let Some(key) = named(params, end) {
        return Some(Input::Key(key));
    }
    let params = std::str::from_utf8(params).ok()?;
    if let Some(mode) = params.strip_prefix("?1016;") {
        let on = mode.starts_with(['1', '3']);
        return (end == b'y').then_some(Input::Pixels(on));
    }
    let mut numbers = params.strip_prefix('<')?.split(';').map(str::parse::<i32>);
    let mut next = || numbers.next()?.ok();
    let (code, x, y) = (next()?, next()?, next()?);
    Some(Input::Mouse {
        code: u16::try_from(code).ok()?,
        x: x - 1,
        y: y - 1,
        released: end == b'm',
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(b: &[u8]) -> (Vec<Input>, Vec<u8>) {
        let mut bytes = b.to_vec();
        let found = parse(&mut bytes);
        (found, bytes)
    }

    #[test]
    fn an_answer_a_click_and_text_come_apart() {
        let (found, rest) = all(b"\x1b_Gi=1;OK\x1b\\\x1b[<0;11;21Mhi\r");
        assert_eq!(rest, b"");
        assert_eq!(
            found,
            [
                Input::Shown(Ok(())),
                Input::Mouse {
                    code: 0,
                    x: 10,
                    y: 20,
                    released: false
                },
                Input::Text("hi".into()),
                Input::Key(Key::Enter)
            ]
        );
    }

    #[test]
    fn a_cut_sequence_waits_for_its_end() {
        assert_eq!(all(b"\x1b[<0;1"), (vec![], b"\x1b[<0;1".to_vec()));
        assert_eq!(all(b"\x1b_Gi=1;E").1, b"\x1b_Gi=1;E");
        assert_eq!(all("a\u{15f}".as_bytes()[..2].as_ref()).1, [0xc5]);
    }

    #[test]
    fn keys_have_names() {
        use Key::*;
        let (found, rest) = all(b"\x1b[A\x1bOB\x1b[H\x1b[3~\t\x03\x1b");
        assert_eq!(rest, b"");
        let key = Input::Key;
        assert_eq!(
            found,
            [
                key(Up),
                key(Down),
                key(Home),
                key(Delete),
                key(Tab),
                Input::Control('c'),
                key(Escape)
            ]
        );
    }

    #[test]
    fn the_pixel_mode_is_read() {
        assert_eq!(all(b"\x1b[?1016;1$y").0, [Input::Pixels(true)]);
        assert_eq!(all(b"\x1b[?1016;0$y").0, [Input::Pixels(false)]);
    }

    #[test]
    fn the_window_says_when_it_is_left() {
        assert_eq!(
            all(b"\x1b[O\x1b[I").0,
            [Input::Focus(false), Input::Focus(true)]
        );
    }

    #[test]
    fn a_paste_comes_whole() {
        let (found, rest) = all(b"\x1b[200~/tmp/My App.ipa\r\nx\x1b[201~a");
        assert_eq!(rest, b"");
        assert_eq!(
            found,
            [
                Input::Paste("/tmp/My App.ipa\nx".into()),
                Input::Text("a".into())
            ]
        );
        assert_eq!(all(b"\x1b[200~half").0, []);
    }

    #[test]
    fn a_paste_that_never_ends_lets_go() {
        // Ctrl+Q still quits.
        let (found, _) = all(b"\x1b[200~half\x11");
        assert_eq!(found, [Input::Text("half".into()), Input::Quit]);
        // Past the most a paste holds, it is typed as it comes.
        let mut long = b"\x1b[200~".to_vec();
        long.extend(std::iter::repeat_n(b'a', PASTE_MOST + 1));
        let (found, rest) = all(&long);
        assert!(
            rest.is_empty() && matches!(&found[..], [Input::Text(t)] if t.len() == PASTE_MOST + 1)
        );
        // Its end, coming later, is nothing.
        assert_eq!(all(b"\x1b[201~b").0, [Input::Text("b".into())]);
    }

    #[test]
    fn a_long_paste_read_a_piece_at_a_time_is_quick() {
        let since = std::time::Instant::now();
        let mut bytes = b"\x1b[200~".to_vec();
        let mut found = vec![];
        for _ in 0..(PASTE_MOST / 4096 - 1) {
            bytes.extend([b'x'; 4096]);
            found.extend(parse(&mut bytes));
        }
        bytes.extend(b"\x1b[201~");
        found.extend(parse(&mut bytes));
        assert!(matches!(&found[..], [Input::Paste(t)] if t.len() == PASTE_MOST - 4096));
        let took = since.elapsed();
        eprintln!(
            "a paste of {} KiB in reads of 4 KiB: {took:?}",
            PASTE_MOST / 1024 - 4
        );
        assert!(took < std::time::Duration::from_secs(2), "{took:?}");
    }
}
