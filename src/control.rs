//! The control channel's messages, as Limrun's own client writes them:
//! limrun/typescript-sdk, packages/ui/src/core/webrtc-messages.ts.

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Down = 0,
    Up = 1,
    Move = 2,
}

/// A point on the device's screen, in its pixels, with the screen's size.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Point {
    pub x: i32,
    pub y: i32,
    pub width: u16,
    pub height: u16,
}

/// A finger on a phone.
pub fn touch(action: Action, p: Point) -> Vec<u8> {
    let mut m = vec![2, action as u8];
    m.extend(0i64.to_le_bytes());
    m.extend(p.x.to_le_bytes());
    m.extend(p.y.to_le_bytes());
    m.extend(p.width.to_le_bytes());
    m.extend(p.height.to_le_bytes());
    let pressure: u16 = if action == Action::Up { 0 } else { 0xffff };
    m.extend(pressure.to_le_bytes());
    m.extend([0; 8]); // No mouse buttons.
    m
}

/// Two fingers on an iPhone at once, as one message.
pub fn two_fingers(action: Action, a: Point, b: Point) -> Vec<u8> {
    let mut m = vec![18, action as u8];
    for p in [a, b] {
        m.extend(p.x.to_le_bytes());
        m.extend(p.y.to_le_bytes());
    }
    m.extend(a.width.to_le_bytes());
    m.extend(a.height.to_le_bytes());
    m.extend(0u16.to_le_bytes());
    m
}

/// One of two fingers on an Android phone, told apart by `id`. As Limrun's
/// viewer sends them: pressed all through, with the primary button.
pub fn finger(action: Action, id: i64, p: Point) -> Vec<u8> {
    let mut m = vec![2, action as u8];
    m.extend(id.to_le_bytes());
    m.extend(p.x.to_le_bytes());
    m.extend(p.y.to_le_bytes());
    m.extend(p.width.to_le_bytes());
    m.extend(p.height.to_le_bytes());
    m.extend(0xffffu16.to_le_bytes());
    m.extend(1i32.to_le_bytes());
    m.extend(1i32.to_le_bytes());
    m
}

/// A desktop's pointer. `buttons`: 1 primary, 2 secondary, 4 middle.
pub fn mouse(action: Action, p: Point, buttons: i32) -> Vec<u8> {
    let mut m = vec![40, action as u8];
    m.extend(p.x.to_le_bytes());
    m.extend(p.y.to_le_bytes());
    m.extend(p.width.to_le_bytes());
    m.extend(p.height.to_le_bytes());
    m.extend(buttons.to_le_bytes());
    m
}

/// A desktop's wheel, in pixels: across, and down.
pub fn scroll(p: Point, dx: f32, dy: f32) -> Vec<u8> {
    let mut m = vec![42];
    m.extend(p.x.to_le_bytes());
    m.extend(p.y.to_le_bytes());
    m.extend(p.width.to_le_bytes());
    m.extend(p.height.to_le_bytes());
    m.extend(dx.to_le_bytes());
    m.extend(dy.to_le_bytes());
    m
}

pub fn typed(text: &str) -> Vec<u8> {
    let mut m = vec![1];
    m.extend((text.len() as u32).to_be_bytes());
    m.extend(text.as_bytes());
    m
}

/// Turns an iPhone a quarter. Android closes its control channel at it.
pub fn rotate() -> Vec<u8> {
    vec![11]
}

/// A phone's key, by Android key code, pressed and let go.
pub fn key(code: i32) -> [Vec<u8>; 2] {
    key_held(code, 0)
}

/// A phone's key with others held, in Android's meta state: Shift 1, Alt 2,
/// Ctrl 0x1000, Meta (Cmd) 0x10000.
pub fn key_held(code: i32, meta: i32) -> [Vec<u8>; 2] {
    [0u8, 1].map(|action| {
        let mut m = vec![0, action];
        m.extend(code.to_le_bytes());
        m.extend(0i32.to_le_bytes()); // Not a repeat.
        m.extend(meta.to_le_bytes());
        m
    })
}

/// A desktop's key, by where it is on a Mac's US keyboard. Windows takes the
/// same codes.
pub fn desktop_key(code: u16, modifiers: &[u16]) -> Vec<Vec<u8>> {
    let one = |action: u8, code: u16| {
        let [low, high] = code.to_le_bytes();
        vec![41, action, low, high]
    };
    let down = modifiers.iter().chain([&code]).map(|c| one(0, *c));
    let up = [&code].into_iter().chain(modifiers.iter().rev());
    down.chain(up.map(|c| one(1, *c))).collect()
}

pub const SHIFT: u16 = 0x38;
pub const CONTROL: u16 = 0x3b;
pub const COMMAND: u16 = 0x37;
pub const OPTION: u16 = 0x3a;
/// V on a Mac's keyboard.
pub const V: u16 = 0x09;

/// Puts text on the machine's clipboard, as Limrun's viewer does before a
/// Mac's Cmd+V: the kind, a sequence of 0, whether to paste it too, then
/// its length and the text.
pub fn clipboard(text: &str, paste: bool) -> Vec<u8> {
    let mut m = vec![9];
    m.extend(0u64.to_be_bytes());
    m.push(u8::from(paste));
    m.extend((text.len() as u32).to_be_bytes());
    m.extend(text.as_bytes());
    m
}

/// The key that types `c` on a US keyboard, and whether Shift is held.
pub fn us_key(c: char) -> Option<(u16, bool)> {
    const KEYS: [(char, char, u16); 50] = [
        // A pasted line's end, and a tab.
        ('\n', '\n', 0x24),
        ('\t', '\t', 0x30),
        ('a', 'A', 0x00),
        ('s', 'S', 0x01),
        ('d', 'D', 0x02),
        ('f', 'F', 0x03),
        ('h', 'H', 0x04),
        ('g', 'G', 0x05),
        ('z', 'Z', 0x06),
        ('x', 'X', 0x07),
        ('c', 'C', 0x08),
        ('v', 'V', 0x09),
        ('b', 'B', 0x0b),
        ('q', 'Q', 0x0c),
        ('w', 'W', 0x0d),
        ('e', 'E', 0x0e),
        ('r', 'R', 0x0f),
        ('y', 'Y', 0x10),
        ('t', 'T', 0x11),
        ('1', '!', 0x12),
        ('2', '@', 0x13),
        ('3', '#', 0x14),
        ('4', '$', 0x15),
        ('6', '^', 0x16),
        ('5', '%', 0x17),
        ('=', '+', 0x18),
        ('9', '(', 0x19),
        ('7', '&', 0x1a),
        ('-', '_', 0x1b),
        ('8', '*', 0x1c),
        ('0', ')', 0x1d),
        (']', '}', 0x1e),
        ('o', 'O', 0x1f),
        ('u', 'U', 0x20),
        ('[', '{', 0x21),
        ('i', 'I', 0x22),
        ('p', 'P', 0x23),
        ('l', 'L', 0x25),
        ('j', 'J', 0x26),
        ('\'', '"', 0x27),
        ('k', 'K', 0x28),
        (';', ':', 0x29),
        ('\\', '|', 0x2a),
        (',', '<', 0x2b),
        ('/', '?', 0x2c),
        ('n', 'N', 0x2d),
        ('m', 'M', 0x2e),
        ('.', '>', 0x2f),
        (' ', ' ', 0x31),
        ('`', '~', 0x32),
    ];
    KEYS.iter()
        .find(|(plain, shifted, _)| [*plain, *shifted].contains(&c))
        .map(|(plain, _, code)| (*code, c != *plain))
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: Point = Point {
        x: 100,
        y: 200,
        width: 720,
        height: 1616,
    };

    #[test]
    fn messages_have_the_lengths_the_device_expects() {
        assert_eq!(touch(Action::Down, P).len(), 32);
        assert_eq!(mouse(Action::Move, P, 0).len(), 18);
        assert_eq!(scroll(P, 0.0, 1.0).len(), 21);
        // As Limrun's viewer encodes it: 14 bytes, then the text.
        assert_eq!(
            clipboard("hé", false),
            [
                vec![9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3],
                "hé".as_bytes().to_vec()
            ]
            .concat()
        );
        assert_eq!(key(3)[0].len(), 14);
        assert_eq!(typed("ş@"), [1, 0, 0, 0, 3, 0xc5, 0x9f, b'@']);
    }

    #[test]
    fn a_pasted_line_ends_with_enter_on_a_desktop() {
        assert_eq!(us_key('\n'), Some((0x24, false)));
        assert_eq!(us_key('\t'), Some((0x30, false)));
    }

    #[test]
    fn a_shifted_key_holds_shift_around_it() {
        assert_eq!(us_key('a'), Some((0, false)));
        assert_eq!(us_key('?'), Some((0x2c, true)));
        assert_eq!(us_key(' '), Some((0x31, false)));
        assert_eq!(us_key('ş'), None);
        let sent = desktop_key(0x2c, &[SHIFT]);
        let order: Vec<_> = sent.iter().map(|m| (m[1], m[2])).collect();
        assert_eq!(order, [(0, 0x38), (0, 0x2c), (1, 0x2c), (1, 0x38)]);
    }

    #[test]
    fn a_touch_is_laid_out_as_limruns() {
        let m = touch(Action::Up, P);
        assert_eq!(m[..2], [2, 1]);
        assert_eq!(m[10..14], 100i32.to_le_bytes());
        assert_eq!(m[14..18], 200i32.to_le_bytes());
        assert_eq!(m[18..22], [0xd0, 0x02, 0x50, 0x06]);
        assert_eq!(m[22..24], [0, 0]);
    }

    #[test]
    fn two_fingers_are_laid_out_as_limruns() {
        let other = Point {
            x: 619,
            y: 1415,
            ..P
        };
        let m = two_fingers(Action::Move, P, other);
        assert_eq!(m.len(), 24);
        assert_eq!(m[..2], [18, 2]);
        assert_eq!(m[2..6], 100i32.to_le_bytes());
        assert_eq!(m[6..10], 200i32.to_le_bytes());
        assert_eq!(m[10..14], 619i32.to_le_bytes());
        assert_eq!(m[14..18], 1415i32.to_le_bytes());
        assert_eq!(m[18..22], [0xd0, 0x02, 0x50, 0x06]);
        assert_eq!(m[22..24], [0, 0]);

        let f = finger(Action::Up, -2, P);
        assert_eq!(f.len(), 32);
        assert_eq!(f[..2], [2, 1]);
        assert_eq!(f[2..10], (-2i64).to_le_bytes());
        assert_eq!(f[22..24], [0xff, 0xff]);
        assert_eq!(f[24..32], [1, 0, 0, 0, 1, 0, 0, 0]);
    }

    #[test]
    fn a_turn_is_as_limrun_sends_it() {
        assert_eq!(rotate(), [11]);
    }
}
