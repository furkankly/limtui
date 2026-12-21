//! What the terminal sends: keys, the mouse, and its answers about pictures.

#[derive(Debug, PartialEq, Clone)]
pub enum Input {
    /// The terminal has taken a picture, by its id where it said one, or
    /// refused it and said why.
    Shown(Option<u32>, Result<(), String>),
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
    /// A paste past the most one holds: let go, the rest of it too.
    Overlong,
    /// The terminal's window came to the front, or left it.
    Focus(bool),
    Key(Key),
    /// A letter with Ctrl held.
    Control(char),
    /// A key with others held, which no input above says.
    Chord(Struck, Mods),
    Quit,
}

/// What was struck: a named key, or the character on the key.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Struck {
    Named(Key),
    Char(char),
}

/// The keys held with another. Cmd is what terminals call super.
#[derive(Debug, PartialEq, Clone, Copy, Default)]
pub struct Mods {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
    pub cmd: bool,
}

impl Mods {
    pub const ALT: Self = Self {
        shift: false,
        alt: true,
        ctrl: false,
        cmd: false,
    };

    /// A terminal's modifier number: one more than its bits. Caps and Num
    /// Lock are not held keys.
    fn of(number: u32) -> Self {
        let bits = number.saturating_sub(1);
        Self {
            shift: bits & 1 != 0,
            alt: bits & 2 != 0,
            ctrl: bits & 4 != 0,
            cmd: bits & 8 != 0,
        }
    }

    pub fn none(self) -> bool {
        self == Self::default()
    }
}

/// A key and what was held with it, as the simplest input that says it:
/// a key alone is a Key or Text, and Ctrl with a letter a Control, as
/// terminals that know no better tell them.
pub fn chord(key: Struck, mods: Mods) -> Option<Input> {
    let only = |m: Mods| mods == m;
    Some(match key {
        Struck::Char(c) if c.is_control() => return None,
        Struck::Named(key) if mods.none() => Input::Key(key),
        Struck::Char(c) if mods.none() => Input::Text(c.to_string()),
        // Shift with a character is the character it types.
        Struck::Char(c)
            if only(Mods {
                shift: true,
                ..Mods::default()
            }) =>
        {
            Input::Text(c.to_uppercase().collect())
        }
        Struck::Char(c @ 'a'..='z')
            if only(Mods {
                ctrl: true,
                ..Mods::default()
            }) =>
        {
            match c {
                'q' => Input::Quit,
                c => Input::Control(c),
            }
        }
        // An upper case letter, as some terminals tell one with Shift held.
        Struck::Char(c @ 'A'..='Z') => {
            return chord(
                Struck::Char(c.to_ascii_lowercase()),
                Mods {
                    shift: true,
                    ..mods
                },
            );
        }
        key => Input::Chord(key, mods),
    })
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
    Insert,
    /// F1 to F12.
    F(u8),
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
            // As Limrun's viewer: Insert where a Mac's keyboard has Help.
            Self::Insert => 0x72,
            Self::F(n) => {
                const F: [u16; 12] = [
                    0x7a, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6d, 0x67, 0x6f,
                ];
                F[usize::from(n.clamp(1, 12) - 1)]
            }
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
            Self::Insert => 124,
            Self::F(n) => 130 + i32::from(n.clamp(1, 12)),
        }
    }
}

/// Reads the terminal's input, whole inputs at a time.
pub struct Reader {
    bytes: Vec<u8>,
    chunk: [u8; 4096],
    /// Within a paste too long to hold, let go up to its end.
    dropping: bool,
}

/// How long an Escape waits for what would make it a sequence, a read cut
/// after it.
const ESCAPE_WAIT_MS: i32 = 30;

impl Reader {
    pub fn new() -> Self {
        Self {
            bytes: vec![],
            chunk: [0; 4096],
            dropping: false,
        }
    }

    /// The inputs read next, maybe none; None once nothing more can be read.
    pub fn next(&mut self, from: &mut impl std::io::Read) -> Option<Vec<Input>> {
        match from.read(&mut self.chunk) {
            Ok(n) if n > 0 => self.bytes.extend(&self.chunk[..n]),
            _ => return None,
        }
        if self.dropping {
            self.dropping = drop_paste(&mut self.bytes);
            if self.dropping {
                return Some(vec![]);
            }
        }
        let mut found = parse(&mut self.bytes);
        if found.contains(&Input::Overlong) {
            self.dropping = drop_paste(&mut self.bytes);
        }
        // An Escape alone is the key, unless the rest of a sequence follows
        // at once.
        if self.bytes == [0x1b] && !readable(ESCAPE_WAIT_MS) {
            self.bytes.clear();
            found.push(Input::Key(Key::Escape));
        }
        Some(found)
    }
}

/// Lets go of a too long paste's bytes up to its end, and says whether it
/// has not come yet. Ctrl+Q, which a paste holds rarely, still quits: the
/// rest is read from it.
fn drop_paste(bytes: &mut Vec<u8>) -> bool {
    if let Some(end) = pasted(bytes) {
        bytes.drain(..end + 6);
        return false;
    }
    if let Some(quit) = bytes.iter().position(|c| *c == 0x11) {
        bytes.drain(..quit);
        return false;
    }
    // The end's start may be what came last.
    let keep = bytes.len().saturating_sub(5);
    bytes.drain(..keep);
    true
}

/// Whether the terminal has sent more within `ms`.
fn readable(ms: i32) -> bool {
    let mut fd = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one pollfd, owned here, for the length of the call.
    unsafe { libc::poll(&mut fd, 1, ms) > 0 }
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
        // What follows a paste too long to hold is the caller's to let go.
        let overlong = input == Some(Input::Overlong);
        found.extend(input);
        at += used;
        if overlong {
            break;
        }
    }
    bytes.drain(..at);
    found
}

/// The most a paste holds before its end comes: past it, it is let go. Each
/// read looks through it again for the end, so it bounds that too.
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

/// The most a terminal's answer about a picture holds.
const ANSWER_MOST: usize = 4096;

/// The first input and its length. `None`: the rest of it is still to come.
fn one(b: &[u8]) -> Option<(usize, Option<Input>)> {
    match b {
        // What the terminal says of a picture: `ESC _ G … ESC \`. Typed,
        // `ESC _` is Alt+_, and a third byte tells them apart.
        [0x1b, b'_'] => None,
        [0x1b, b'_', b'G', ..] => {
            let Some(end) = b.windows(2).position(|w| w == b"\x1b\\") else {
                // Never ending, it is no answer: let go of its start.
                return (b.len() > ANSWER_MOST || b.contains(&0x11)).then_some((1, None));
            };
            let body = String::from_utf8_lossy(&b[3..end]);
            let (keys, said) = body.split_once(';').unwrap_or((&body, ""));
            let id = keys
                .split(',')
                .find_map(|key| key.strip_prefix("i=")?.parse().ok());
            let shown = if said == "OK" {
                Ok(())
            } else {
                Err(said.to_owned())
            };
            Some((end + 2, Some(Input::Shown(id, shown))))
        }
        [0x1b, b'[', b'2', b'0', b'0', b'~', body @ ..] => match pasted(body) {
            Some(end) => {
                let text = String::from_utf8_lossy(&body[..end]).replace("\r\n", "\n");
                Some((6 + end + 6, Some(Input::Paste(text.replace('\r', "\n")))))
            }
            // A paste whose end has not come keeps what follows, but not
            // forever: Ctrl+Q still quits, typed as it comes, and past
            // PASTE_MOST the paste is let go, to its end.
            None if body.contains(&0x11) => Some((6, None)),
            None if body.len() > PASTE_MOST => Some((6, Some(Input::Overlong))),
            None => None,
        },
        [0x1b, b'[', ..] => {
            let end = 2 + b[2..].iter().position(|c| (0x40..=0x7e).contains(c))?;
            Some((end + 1, csi(&b[2..end], b[end])))
        }
        [0x1b, b'O', letter, ..] => Some((3, named(b"", *letter, true))),
        // Alone it may be the key, or a sequence cut by the read: the
        // reader waits a moment to tell.
        [0x1b] => None,
        // Alt and a key, as terminals without the kitty protocol tell it.
        [0x1b, b'\r', ..] => Some((2, chord(Struck::Named(Key::Enter), Mods::ALT))),
        [0x1b, 0x7f, ..] => Some((2, chord(Struck::Named(Key::Backspace), Mods::ALT))),
        [0x1b, c @ 0x20..=0x7e, ..] => Some((2, chord(Struck::Char(char::from(*c)), Mods::ALT))),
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
                // Its rest may still come; not after a key that is not it.
                Err(e) if e.error_len().is_none() && end.is_none() => return None,
                Err(e) if e.error_len().is_none() => return Some((1, None)),
                Err(_) => return Some((1, None)),
            };
            Some((whole.len(), Some(Input::Text(whole.to_owned()))))
        }
    }
}

/// The numbers of a sequence's fields, `;` between them: of each, its
/// first, before any `:`.
fn fields(params: &str) -> Vec<Option<u32>> {
    params
        .split(';')
        .map(|f| f.split(':').next()?.parse().ok())
        .collect()
}

/// A key, as `CSI number ; modifiers end` or `SS3 end` tells it. `ss3`:
/// after `ESC O`, where R is F3; after `CSI` it is the cursor's place.
fn named(params: &[u8], end: u8, ss3: bool) -> Option<Input> {
    let params = std::str::from_utf8(params).ok()?;
    if params.starts_with(['?', '<', '>', '=']) {
        return None;
    }
    let numbers = fields(params);
    let number = numbers.first().copied().flatten();
    let mods = Mods::of(numbers.get(1).copied().flatten().unwrap_or(1));
    let key = match (number, end) {
        (_, b'A') => Key::Up,
        (_, b'B') => Key::Down,
        (_, b'C') => Key::Right,
        (_, b'D') => Key::Left,
        (_, b'H') | (Some(1 | 7), b'~') => Key::Home,
        (_, b'F') | (Some(4 | 8), b'~') => Key::End,
        // Shift+Tab.
        (_, b'Z') => {
            return chord(
                Struck::Named(Key::Tab),
                Mods {
                    shift: true,
                    ..mods
                },
            );
        }
        (_, b'P') | (Some(11), b'~') => Key::F(1),
        (_, b'Q') | (Some(12), b'~') => Key::F(2),
        (_, b'R') if ss3 => Key::F(3),
        (Some(13), b'~') => Key::F(3),
        (_, b'S') | (Some(14), b'~') => Key::F(4),
        // F5 is 15, then a gap before F6 at 17 and before F11 at 23.
        (Some(n @ 15..=24), b'~') if n != 16 && n != 22 => {
            Key::F(n as u8 - 10 - u8::from(n > 16) - u8::from(n > 22))
        }
        (Some(2), b'~') => Key::Insert,
        (Some(3), b'~') => Key::Delete,
        (Some(5), b'~') => Key::PageUp,
        (Some(6), b'~') => Key::PageDown,
        // xterm's other keys: `CSI 27 ; modifiers ; code ~`.
        (Some(27), b'~') => return struck(numbers.get(2).copied().flatten()?, mods),
        // The kitty keyboard protocol's: `CSI code ; modifiers u`.
        (Some(code), b'u') => return struck(code, mods),
        _ => return None,
    };
    chord(Struck::Named(key), mods)
}

/// A key the kitty protocol tells by its code: Unicode's, or its own for the
/// keypad.
fn struck(code: u32, mods: Mods) -> Option<Input> {
    let key = match code {
        27 => Struck::Named(Key::Escape),
        13 | 57414 => Struck::Named(Key::Enter),
        9 => Struck::Named(Key::Tab),
        127 | 8 => Struck::Named(Key::Backspace),
        // The keypad's digits, then . / * - + and, past its Enter, =.
        57399..=57408 => Struck::Char(char::from_digit(code - 57399, 10)?),
        57409..=57413 | 57415 => Struck::Char(match code {
            57409 => '.',
            57410 => '/',
            57411 => '*',
            57412 => '-',
            57413 => '+',
            _ => '=',
        }),
        57344.. => return None,
        code => Struck::Char(char::from_u32(code)?),
    };
    chord(key, mods)
}

fn csi(params: &[u8], end: u8) -> Option<Input> {
    if params.is_empty() && matches!(end, b'I' | b'O') {
        return Some(Input::Focus(end == b'I'));
    }
    if let Some(key) = named(params, end, false) {
        return Some(key);
    }
    let params = std::str::from_utf8(params).ok()?;
    if let Some(mode) = params.strip_prefix("?1016;") {
        let on = mode.starts_with(['1', '3']);
        return (end == b'y').then_some(Input::Pixels(on));
    }
    let mut numbers = params.strip_prefix('<')?.split(';').map(str::parse::<i32>);
    let mut next = || numbers.next()?.ok();
    let (code, x, y) = (next()?, next()?, next()?);
    // Bit 128: the mouse's own back and forward buttons, no button a device
    // has. Its low bits would read as the primary button's.
    if code & 128 != 0 {
        return None;
    }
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
                Input::Shown(Some(1), Ok(())),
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
    fn the_mouse_s_back_and_forward_buttons_are_no_click() {
        // Back pressed and let go, forward pressed, back held and moved.
        let (found, rest) = all(b"\x1b[<128;5;5M\x1b[<128;5;5m\x1b[<129;5;5M\x1b[<160;6;5Ma");
        assert_eq!(rest, b"");
        assert_eq!(found, [Input::Text("a".into())]);
    }

    #[test]
    fn a_cut_sequence_waits_for_its_end() {
        assert_eq!(all(b"\x1b[<0;1"), (vec![], b"\x1b[<0;1".to_vec()));
        assert_eq!(all(b"\x1b_Gi=1;E").1, b"\x1b_Gi=1;E");
        assert_eq!(all("a\u{15f}".as_bytes()[..2].as_ref()).1, [0xc5]);
        assert_eq!(all(b"\x1b").1, b"\x1b");
    }

    #[test]
    fn what_cannot_be_whole_never_holds_up_what_follows() {
        // A character's start, then a key: it never ends.
        assert_eq!(
            all(b"\xc5\rb").0,
            [Input::Key(Key::Enter), Input::Text("b".into())]
        );
        // Alt+_ typed, which is no answer about a picture.
        assert_eq!(
            all(b"\x1b_ab").0,
            [
                Input::Chord(Struck::Char('_'), Mods::ALT),
                Input::Text("ab".into())
            ]
        );
        // An answer that never ends lets go, for Ctrl+Q at once.
        assert_eq!(
            all(b"\x1b_Gi=1;\x11").0,
            [Input::Text("_Gi=1;".into()), Input::Quit]
        );
        let mut long = b"\x1b_G".to_vec();
        long.extend(std::iter::repeat_n(b'a', ANSWER_MOST));
        assert!(all(&long).1.is_empty());
    }

    #[test]
    fn keys_have_names() {
        use Key::*;
        // An Escape last waits for the reader to tell it is alone.
        let (found, rest) = all(b"\x1b[A\x1bOB\x1b[H\x1b[3~\t\x03\x1b");
        assert_eq!(rest, b"\x1b");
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
            ]
        );
    }

    #[test]
    fn keys_held_with_others_are_read_as_kitty_and_xterm_tell_them() {
        use Key::*;
        let held = |shift, alt, ctrl, cmd| Mods {
            shift,
            alt,
            ctrl,
            cmd,
        };
        let chord = |key, mods| Input::Chord(key, mods);
        let (found, rest) = all(concat!(
            // The kitty protocol: Escape, Cmd+S, Ctrl+Shift+Z, Alt+Enter,
            // Ctrl+Q and Ctrl+C, the keypad's 5, and Caps Lock held with a.
            "\x1b[27u\x1b[115;9u\x1b[122;6u\x1b[13;3u\x1b[113;5u\x1b[99;5u\x1b[57404u\x1b[97;65u",
            // xterm: Shift+Up, Ctrl+Alt+Delete, F1 and Cmd+F1, F3, F5, F12
            // and Ctrl+F11, Shift+Tab, Insert, and Ctrl+1 as its other keys.
            "\x1b[1;2A\x1b[3;7~\x1bOP\x1b[1;9P\x1bOR\x1b[15~\x1b[24~\x1b[23;5~\x1b[Z\x1b[2~\x1b[27;5;49~",
            // Alt+x and Alt+Backspace, as ESC before them.
            "\x1bx\x1b\x7f",
            // The kitty protocol's answer to its query, and a cursor's place: nothing.
            "\x1b[?1u\x1b[12;3R",
        ).as_bytes());
        assert_eq!(rest, b"");
        assert_eq!(
            found,
            [
                Input::Key(Escape),
                chord(Struck::Char('s'), held(false, false, false, true)),
                chord(Struck::Char('z'), held(true, false, true, false)),
                chord(Struck::Named(Enter), Mods::ALT),
                Input::Quit,
                Input::Control('c'),
                Input::Text("5".into()),
                Input::Text("a".into()),
                chord(Struck::Named(Up), held(true, false, false, false)),
                chord(Struck::Named(Delete), held(false, true, true, false)),
                Input::Key(F(1)),
                chord(Struck::Named(F(1)), held(false, false, false, true)),
                Input::Key(F(3)),
                Input::Key(F(5)),
                Input::Key(F(12)),
                chord(Struck::Named(F(11)), held(false, false, true, false)),
                chord(Struck::Named(Tab), held(true, false, false, false)),
                Input::Key(Insert),
                chord(Struck::Char('1'), held(false, false, true, false)),
                chord(Struck::Char('x'), Mods::ALT),
                chord(Struck::Named(Backspace), Mods::ALT),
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
        // Past the most a paste holds, it is let go, up to its end.
        let mut reader = Reader::new();
        let mut long = b"\x1b[200~".to_vec();
        long.extend(std::iter::repeat_n(b'a', PASTE_MOST + 1));
        let mut found = vec![];
        for piece in long.chunks(4096) {
            found.extend(reader.next(&mut &piece[..]).unwrap());
        }
        found.extend(reader.next(&mut &b"aaa\x1b[20"[..]).unwrap());
        found.extend(reader.next(&mut &b"1~b"[..]).unwrap());
        assert_eq!(found, [Input::Overlong, Input::Text("b".into())]);
        // Ctrl+Q within it still quits.
        let mut reader = Reader::new();
        let mut found = vec![];
        for piece in long.chunks(4096) {
            found.extend(reader.next(&mut &piece[..]).unwrap());
        }
        found.extend(reader.next(&mut &b"aa\x11"[..]).unwrap());
        assert_eq!(found, [Input::Overlong, Input::Quit]);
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
