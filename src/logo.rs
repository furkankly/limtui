//! limtui's mark, drawn for the console's header: one terminal split in two,
//! the agent's text on the left and a live device on the right. The same
//! shapes as `assets/icon.svg`, drawn at a cell's height so the terminal
//! shows it at its own size, sharp.

/// What the mark is drawn of, in the icon's units: its 64-wide view, of
/// which the terminal takes up x 3 to 61 and y 7 to 57.
const LEFT: f64 = 3.0;
const TOP: f64 = 7.0;
const WIDTH: f64 = 58.0;
const HEIGHT: f64 = 50.0;

const INK: [u8; 3] = [0x1B, 0x1B, 0x1B];
const PAPER: [u8; 3] = [0xF5, 0xF4, 0xF0];
const DIVIDER: [u8; 3] = [0x6E, 0x6B, 0x66];
const GREEN: [u8; 3] = [0x1E, 0x9E, 0x5A];

/// Cells smaller than this tell no size: the terminal did not say its own.
const SMALLEST_CELL: u32 = 8;

/// How many columns the mark takes in a row of cells of `cell` pixels, or
/// none where the terminal does not say its cells' size.
pub fn columns(cell: (u32, u32)) -> Option<u16> {
    let (width, height) = cell;
    if width < SMALLEST_CELL / 2 || height < SMALLEST_CELL {
        return None;
    }
    let wide = (f64::from(height) * WIDTH / HEIGHT).ceil() as u32;
    u16::try_from(wide.div_ceil(width)).ok()
}

/// The mark as RGBA pixels, filling the height of a row of cells of `cell`
/// pixels and as wide as its `columns`, clear round it.
pub fn pixels(cell: (u32, u32), columns: u16) -> (Vec<u8>, u32, u32) {
    let (w, h) = (cell.0 * u32::from(columns), cell.1);
    // A pixel's size, in the icon's units.
    let unit = HEIGHT / f64::from(h);
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            // The middle of the pixel, in the icon's units.
            let p = (
                LEFT + (f64::from(x) + 0.5) * unit,
                TOP + (f64::from(y) + 0.5) * unit,
            );
            let mut colour = [0.0f64; 4];
            for (rgb, distance) in shapes(p) {
                // Covered by how far inside the edge the pixel is.
                let cover = (0.5 - distance / unit).clamp(0.0, 1.0);
                over(&mut colour, rgb, cover);
            }
            let at = ((y * w + x) * 4) as usize;
            let alpha = colour[3];
            for c in 0..3 {
                let straight = if alpha > 0.0 { colour[c] / alpha } else { 0.0 };
                out[at + c] = (straight * 255.0).round() as u8;
            }
            out[at + 3] = (alpha * 255.0).round() as u8;
        }
    }
    (out, w, h)
}

/// The mark's picture id: this process's own, as the device's inside tmux
/// is, where views in other panes show theirs in the same terminal.
pub fn id() -> u32 {
    crate::screen::own_id(2)
}

/// The escape sequences that hand the terminal the mark, in pieces of the
/// size kitty takes, to be shown by `place`. Nothing is answered.
pub fn send(cell: (u32, u32), columns: u16) -> Vec<String> {
    let (pixels, w, h) = pixels(cell, columns);
    let id = id();
    let data = crate::screen::base64(&pixels);
    let pieces: Vec<&str> = data
        .as_bytes()
        .chunks(4096)
        .map(|piece| std::str::from_utf8(piece).unwrap_or_default())
        .collect();
    let last = pieces.len().saturating_sub(1);
    pieces
        .iter()
        .enumerate()
        .map(|(n, piece)| {
            let more = u8::from(n < last);
            if n == 0 {
                format!("\x1b_Ga=t,f=32,s={w},v={h},i={id},q=2,m={more};{piece}\x1b\\")
            } else {
                format!("\x1b_Gm={more};{piece}\x1b\\")
            }
        })
        .collect()
}

/// Shows the mark at the 0-based `column` and `row`. Inside tmux it is laid
/// out as placeholder cells the header draws itself, `columns` wide.
pub fn place(column: u16, row: u16, columns: u16, tmux: bool) -> String {
    if tmux {
        format!("\x1b_Ga=p,U=1,i={},p=1,c={columns},r=1,q=2\x1b\\", id())
    } else {
        let (row, column) = (row + 1, column + 1);
        format!("\x1b[{row};{column}H\x1b_Ga=p,i={},p=1,C=1,q=2\x1b\\", id())
    }
}

/// Takes the mark off the screen, keeping it to be placed again.
pub fn hide() -> String {
    format!("\x1b_Ga=d,d=i,i={},q=2\x1b\\", id())
}

/// The text of the cells standing for the mark inside tmux, in the
/// mark's colour: the first marked as its row's and column's first, and
/// with `top`, the mark that names its id's top byte.
pub fn cells(columns: u16, top: char) -> Vec<String> {
    use crate::placeholder::{CELL, MARKS};
    (0..columns)
        .map(|n| {
            if n == 0 {
                [CELL, MARKS[0], MARKS[0], top].iter().collect()
            } else {
                CELL.to_string()
            }
        })
        .collect()
}

/// Each shape's colour and how far `p` is outside it, back to front.
fn shapes(p: (f64, f64)) -> [([u8; 3], f64); 7] {
    [
        // The terminal.
        (INK, rounded_box(p, (3.0, 7.0, 58.0, 50.0), 9.0)),
        // Its split.
        (DIVIDER, rounded_box(p, (29.0, 12.0, 2.0, 40.0), 0.0)),
        // The agent's text.
        (PAPER, segment(p, (10.0, 20.0), (23.0, 20.0)) - 1.5),
        (PAPER, segment(p, (10.0, 28.0), (20.0, 28.0)) - 1.5),
        (PAPER, segment(p, (10.0, 36.0), (24.0, 36.0)) - 1.5),
        // The device, and its screen alive.
        (
            PAPER,
            rounded_box(p, (37.0, 15.0, 17.0, 34.0), 4.5).abs() - 1.5,
        ),
        (GREEN, circle(p, (45.5, 32.0), 3.5)),
    ]
}

/// Puts `rgb`, covering `cover` of the pixel, over premultiplied `colour`.
fn over(colour: &mut [f64; 4], rgb: [u8; 3], cover: f64) {
    for c in 0..3 {
        colour[c] = f64::from(rgb[c]) / 255.0 * cover + colour[c] * (1.0 - cover);
    }
    colour[3] = cover + colour[3] * (1.0 - cover);
}

/// How far `p` is outside a box of `(x, y, width, height)` with corners
/// rounded by `radius`; inside, less than 0.
fn rounded_box(p: (f64, f64), (x, y, w, h): (f64, f64, f64, f64), radius: f64) -> f64 {
    let middle = (x + w / 2.0, y + h / 2.0);
    let q = (
        (p.0 - middle.0).abs() - (w / 2.0 - radius),
        (p.1 - middle.1).abs() - (h / 2.0 - radius),
    );
    let outside = q.0.max(0.0).hypot(q.1.max(0.0));
    outside + q.0.max(q.1).min(0.0) - radius
}

/// How far `p` is from the segment from `a` to `b`.
fn segment(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (along, ap) = ((b.0 - a.0, b.1 - a.1), (p.0 - a.0, p.1 - a.1));
    let t = ((ap.0 * along.0 + ap.1 * along.1) / (along.0 * along.0 + along.1 * along.1))
        .clamp(0.0, 1.0);
    (ap.0 - along.0 * t).hypot(ap.1 - along.1 * t)
}

/// How far `p` is outside a circle.
fn circle(p: (f64, f64), middle: (f64, f64), radius: f64) -> f64 {
    (p.0 - middle.0).hypot(p.1 - middle.1) - radius
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * width + x) * 4) as usize;
        pixels[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn the_mark_fills_a_rows_height_in_whole_columns() {
        // Ghostty's cells on a Retina screen, and a plain screen's.
        assert_eq!(columns((16, 34)), Some(3));
        assert_eq!(columns((8, 17)), Some(3));
        assert_eq!(columns((10, 20)), Some(3));
        // A terminal that says no size has no mark.
        assert_eq!(columns((1, 1)), None);
        assert_eq!(columns((0, 0)), None);
        let (pixels, w, h) = pixels((16, 34), 3);
        assert_eq!((w, h), (48, 34));
        assert_eq!(pixels.len(), 48 * 34 * 4);
    }

    #[test]
    fn it_is_sent_once_in_pieces_and_placed_where_asked() {
        // 3 columns of 16 by 34: 6528 bytes of pixels, 8704 in base64.
        let sent = send((16, 34), 3);
        assert_eq!(sent.len(), 3);
        let id = id();
        assert!(sent[0].starts_with(&format!("\x1b_Ga=t,f=32,s=48,v=34,i={id},q=2,m=1;")));
        assert!(sent[1].starts_with("\x1b_Gm=1;"));
        assert!(sent[2].starts_with("\x1b_Gm=0;"));
        let data: String = sent
            .iter()
            .map(|s| s.split_once(';').unwrap().1.trim_end_matches("\x1b\\"))
            .collect();
        assert_eq!(data.len(), 8704);
        // Shown where asked, the cursor left where it was.
        assert_eq!(
            place(2, 1, 3, false),
            format!("\x1b[2;3H\x1b_Ga=p,i={id},p=1,C=1,q=2\x1b\\")
        );
        // Inside tmux, over the cells that stand for it.
        assert_eq!(
            place(2, 1, 3, true),
            format!("\x1b_Ga=p,U=1,i={id},p=1,c=3,r=1,q=2\x1b\\")
        );
        assert_eq!(
            cells(3, '\u{30E}'),
            [
                "\u{10EEEE}\u{305}\u{305}\u{30E}",
                "\u{10EEEE}",
                "\u{10EEEE}"
            ]
        );
        assert!(hide().contains(&format!("i={id},")));
        // This process's own, which a placeholder names by one of 256
        // colours and a mark, and never the device's.
        assert_eq!(id & 0x00FF_FF00, 0);
        assert_ne!(id, crate::screen::own_id(1));
    }

    #[test]
    fn it_is_the_icons_shapes_and_clear_round_them() {
        let (cell, cols) = ((20, 50), 3);
        let (pixels, w, h) = pixels(cell, cols);
        // In the icon's units a pixel is one: x 3 + px, y 7 + py.
        let icon = |x: f64, y: f64| at(&pixels, w, (x - 3.0) as u32, (y - 7.0) as u32);
        // The terminal's ink, between its shapes.
        assert_eq!(icon(16.0, 45.0), [0x1B, 0x1B, 0x1B, 255]);
        // The split, the agent's text, and the device's green.
        assert_eq!(icon(30.0, 30.0), [0x6E, 0x6B, 0x66, 255]);
        assert_eq!(icon(15.0, 20.0), [0xF5, 0xF4, 0xF0, 255]);
        assert_eq!(icon(45.0, 32.0), [0x1E, 0x9E, 0x5A, 255]);
        // Its rounded corner shows what is behind, and so does the room
        // right of it in the last column.
        assert_eq!(at(&pixels, w, 0, 0)[3], 0);
        assert_eq!(at(&pixels, w, w - 1, h / 2)[3], 0);
    }
}
