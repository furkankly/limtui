//! The terminal as a screen: each frame goes through shared memory, with the
//! kitty graphics protocol carrying only its name.

use std::collections::VecDeque;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex, Once, PoisonError};
use std::time::{Duration, Instant};

use libwebrtc::video_frame::{
    BoxVideoFrame, I420Buffer, VideoBuffer, VideoFormatType, VideoRotation,
    native::VideoFrameBufferExt,
};
use serde_json::json;
use tokio::sync::Notify;

use crate::control::Point;
use crate::frame::{self, Framer, Look, Rect};
use crate::lim::Kind;
use crate::placeholder;

/// Inside tmux, which shows no pictures of its own: each picture command is
/// passed through to the terminal tmux runs in, and the picture is drawn by
/// placeholder cells, which tmux keeps in the pane as text. That terminal
/// answers tmux, not this, so frames are not answered for.
pub(crate) fn in_tmux() -> bool {
    std::env::var_os("TMUX").is_some_and(|v| !v.is_empty())
}

/// Whether the terminal answers no picture it is sent: inside tmux, where the
/// answer goes to tmux, and in WezTerm, which answers only a query. A frame is
/// then taken as shown once it is sent.
fn unanswered() -> bool {
    in_tmux() || std::env::var("TERM_PROGRAM").is_ok_and(|p| p == "WezTerm")
}

/// A picture command as it must go out: through tmux, every escape doubled.
fn picture(command: &str) -> String {
    if in_tmux() {
        format!("\x1bPtmux;{}\x1b\\", command.replace('\x1b', "\x1b\x1b"))
    } else {
        command.to_owned()
    }
}

/// Sends an escape sequence to the terminal, through tmux where it runs.
pub fn write_through(sequence: &str) -> std::io::Result<()> {
    write(picture(sequence).as_bytes())
}

/// One of this process's own picture ids, `n` of 1 to 7: its top byte from
/// the pid, so views in tmux panes of one terminal, which share its
/// pictures, seldom take each other's. Placeholders name it by `n` as one
/// of 256 colours, which any tmux passes on, and the top byte as a mark.
pub(crate) fn own_id(n: u32) -> u32 {
    ((1 + std::process::id() % 255) << 24) | (n & 7)
}

/// The picture's id inside tmux, where one placement is redrawn in place.
fn placed() -> u32 {
    own_id(1)
}

/// The first of the ids frames take in turn outside tmux, each new: below
/// 2^24, where no id of `own_id` is, so never the mark's.
const FIRST_FRAME: u32 = 8;

/// The id of the `n`th frame drawn outside tmux: a late answer for an earlier
/// one is never taken for it.
fn frame_id(n: u64) -> u32 {
    FIRST_FRAME + (n % u64::from((1 << 24) - FIRST_FRAME)) as u32
}

/// The other screen, no cursor, every mouse move, in pixels where known,
/// pastes marked as such, and the window's coming and going.
const ENTER: &[u8] =
    b"\x1b[?1049h\x1b[?25l\x1b[2J\x1b[?1003h\x1b[?1006h\x1b[?1016h\x1b[?2004h\x1b[?1004h\x1b[?1016$p\x1b[>1u";
const LEAVE: &[u8] =
    b"\x1b[<u\x1b[?1004l\x1b[?2004l\x1b[?1016l\x1b[?1006l\x1b[?1003l\x1b[?25h\x1b[?1049l";
/// Takes this view's pictures away. Inside tmux, by their ids: the terminal
/// tmux runs in shows other panes' pictures too.
fn clear() -> String {
    if in_tmux() {
        [placed(), crate::logo::id()]
            .iter()
            .map(|id| picture(&format!("\x1b_Ga=d,d=I,i={id},q=2\x1b\\")))
            .collect()
    } else {
        "\x1b_Ga=d,d=A,q=2\x1b\\".to_owned()
    }
}

/// A terminal that has not answered by now will not.
const ANSWER: Duration = Duration::from_millis(500);

/// Says, for each frame shown, how long ago it was made, where the frame
/// itself tells: its RGBA bytes, width and height.
pub type Probe = Box<dyn FnMut(&[u8], usize, usize) -> Option<Duration> + Send>;

/// Where the frames go.
#[derive(Clone, Copy, PartialEq)]
pub enum Out {
    /// Drawn in the terminal this runs in.
    Terminal,
    /// Named to a host that draws them, a line each: see `pipe`.
    Pipe,
}

/// What the picture's thread is asked.
pub(crate) enum Paint {
    /// A frame, and the video's thread waiting until it is drawn: frames
    /// that come meanwhile are skipped by the video, never queued.
    Frame(I420Buffer, Turn, SyncSender<()>),
    /// The newest frame once more.
    Again,
    Stage(Option<Stage>),
    Marks(Vec<Mark>),
    Screenshot(std::path::PathBuf),
    /// The terminal's answer for a picture, by its id where it said one.
    Answer(Option<u32>, Result<(), String>),
    /// The room a host has for the picture, in cells and a cell's pixels.
    Room(u32, u32, (u32, u32)),
    /// Bytes for the terminal, in their turn with the pictures.
    Write(Vec<u8>),
    /// No more: what is on its way is removed, and the thread ends.
    End(SyncSender<()>),
}

/// What the picture's thread tells the view.
pub enum Told {
    /// A picture was drawn.
    Painted(Looks, Counts),
    /// A screenshot asked for: saved, none to save yet, or why not.
    Shot(std::path::PathBuf, Result<bool, String>),
}

/// The terminal as the picture's thread has it: every write to it, and
/// every picture, go there in order.
#[derive(Clone)]
pub struct Screen {
    to: Sender<Paint>,
}

/// How the picture lies in the terminal, and how the terminal tells the
/// mouse: what the view needs to point at it.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Looks {
    window: Window,
    place: Place,
    mouse_in_pixels: bool,
}

/// What the picture's thread has done since it started.
#[derive(Clone, Default, Debug)]
pub struct Counts {
    pub shown: u64,
    pub refused: u64,
    pub unanswered: u64,
    /// Scaling, colours and the copy into shared memory.
    pub prepare_us: u64,
    /// From the escape sequence to the terminal's answer.
    pub terminal_us: u64,
    /// How old the frames shown were, where they tell.
    pub delay_us: u64,
    pub delays: u64,
    pub refusal: String,
    pub size: String,
    /// The device's screen, and the picture drawn of it, frame and all.
    pub device: (u32, u32),
    pub picture: (u32, u32),
}

/// A box over the device's screen, in parts of its width and height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
    pub color: (u8, u8, u8),
    /// Tinted inside too, not only outlined.
    pub filled: bool,
}

/// RGBA pixels of `size` laid at `at` in a picture of `whole`, the rest
/// `colour`; cut where they do not fit.
fn padded(
    pixels: &[u8],
    size: (u32, u32),
    whole: (u32, u32),
    at: (u32, u32),
    (r, g, b): (u8, u8, u8),
) -> Vec<u8> {
    if size == whole {
        return pixels.to_vec();
    }
    let mut out = [r, g, b, 255].repeat((whole.0 * whole.1) as usize);
    let x = at.0.min(whole.0.saturating_sub(size.0)) as usize;
    let y = at.1.min(whole.1.saturating_sub(size.1)) as usize;
    let width = (size.0 as usize).min(whole.0 as usize - x);
    for row in 0..(size.1 as usize).min(whole.1 as usize - y) {
        let from = row * size.0 as usize * 4;
        let into = ((y + row) * whole.0 as usize + x) * 4;
        out[into..into + width * 4].copy_from_slice(&pixels[from..from + width * 4]);
    }
    out
}

/// Lays RGBA pixels over a colour: what was clear is that colour after.
fn onto(pixels: &mut [u8], (r, g, b): (u8, u8, u8)) {
    for p in pixels.as_chunks_mut::<4>().0 {
        let a = u32::from(p[3]);
        if a == 255 {
            continue;
        }
        for (c, under) in p.iter_mut().zip([r, g, b]) {
            *c = ((u32::from(*c) * a + u32::from(under) * (255 - a)) / 255) as u8;
        }
        p[3] = 255;
    }
}

/// Draws boxes on a picture whose device screen is at `screen`.
fn mark(pixels: &mut [u8], image: (u32, u32), screen: Rect, marks: &[Mark]) {
    let (iw, ih) = (image.0 as i64, image.1 as i64);
    let thick = (i64::from(screen.width) / 250).max(2);
    for m in marks {
        let x0 = i64::from(screen.x) + (m.left * f64::from(screen.width)).round() as i64;
        let y0 = i64::from(screen.y) + (m.top * f64::from(screen.height)).round() as i64;
        let x1 = x0 + (m.width * f64::from(screen.width)).round() as i64;
        let y1 = y0 + (m.height * f64::from(screen.height)).round() as i64;
        let (sx1, sy1) = (
            i64::from(screen.x + screen.width),
            i64::from(screen.y + screen.height),
        );
        let (x0, y0) = (x0.max(i64::from(screen.x)), y0.max(i64::from(screen.y)));
        let (x1, y1) = (x1.min(sx1).min(iw), y1.min(sy1).min(ih));
        let (r, g, b) = m.color;
        for y in y0..y1 {
            for x in x0..x1 {
                let edge = x < x0 + thick || x >= x1 - thick || y < y0 + thick || y >= y1 - thick;
                let at = ((y * iw + x) * 4) as usize;
                let Some(p) = pixels.get_mut(at..at + 3) else {
                    continue;
                };
                if edge {
                    p.copy_from_slice(&[r, g, b]);
                } else if m.filled {
                    // A fifth of the colour over what is there.
                    for (c, to) in p.iter_mut().zip([r, g, b]) {
                        *c = ((u16::from(*c) * 4 + u16::from(to)) / 5) as u8;
                    }
                }
            }
        }
    }
}

/// The part of the terminal the console leaves the picture, in cells from
/// its top left, and the colour it is erased with.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Stage {
    pub column: u16,
    pub row: u16,
    pub columns: u16,
    pub rows: u16,
    pub background: (u8, u8, u8),
}

impl Stage {
    /// Erases the stage, in its own colour: what was there goes, and the
    /// console's panels beside it stay.
    fn erase(&self) -> String {
        let (r, g, b) = self.background;
        let mut out = format!("\x1b[0m\x1b[48;2;{r};{g};{b}m");
        for row in 0..self.rows {
            let at = (self.row + row + 1, self.column + 1);
            out += &format!("\x1b[{};{}H\x1b[{}X", at.0, at.1, self.columns);
        }
        out + "\x1b[0m"
    }
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Window {
    columns: u32,
    rows: u32,
    width: u32,
    height: u32,
}

/// Where the picture is, in the terminal's pixels; the picture's own size,
/// and where the device's screen is in it; and the device's size.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Place {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    image: (u32, u32),
    screen: Rect,
    /// As held, turned.
    device: (u32, u32),
    turn: Turn,
}

/// How far a phone is turned from upright, clockwise: its picture comes
/// upright, and is turned this much to show it as it is held.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Turn {
    #[default]
    Upright,
    Quarter,
    Half,
    ThreeQuarters,
}

impl Turn {
    fn of(rotation: VideoRotation) -> Self {
        match rotation {
            VideoRotation::VideoRotation0 => Self::Upright,
            VideoRotation::VideoRotation90 => Self::Quarter,
            VideoRotation::VideoRotation180 => Self::Half,
            VideoRotation::VideoRotation270 => Self::ThreeQuarters,
        }
    }

    fn sideways(self) -> bool {
        matches!(self, Self::Quarter | Self::ThreeQuarters)
    }

    /// A size as shown, from as it comes, or back.
    fn shown(self, (w, h): (u32, u32)) -> (u32, u32) {
        if self.sideways() { (h, w) } else { (w, h) }
    }

    /// Where a point shown at (x, y) is in the picture as it came, of size
    /// (w, h).
    fn back(self, (x, y): (i64, i64), (w, h): (i64, i64)) -> (i64, i64) {
        match self {
            Self::Upright => (x, y),
            Self::Quarter => (y, h - 1 - x),
            Self::Half => (w - 1 - x, h - 1 - y),
            Self::ThreeQuarters => (w - 1 - y, x),
        }
    }

    /// RGBA pixels of size (w, h) as they come, turned to be shown.
    fn apply(self, pixels: &[u8], (w, h): (usize, usize)) -> Vec<u8> {
        let (sw, sh) = if self.sideways() { (h, w) } else { (w, h) };
        let mut out = vec![0; pixels.len()];
        for y in 0..sh {
            for x in 0..sw {
                let (fx, fy) = self.back((x as i64, y as i64), (w as i64, h as i64));
                let from = (fy as usize * w + fx as usize) * 4;
                let to = (y * sw + x) * 4;
                out[to..to + 4].copy_from_slice(&pixels[from..from + 4]);
            }
        }
        out
    }
}

impl Place {
    /// The largest that fits, in the middle, at the edge of a cell.
    fn fit(window: Window, device: (u32, u32)) -> Self {
        let (w, h) = (f64::from(device.0), f64::from(device.1));
        let scale = (f64::from(window.width) / w).min(f64::from(window.height) / h);
        // Even, because the video's colours come in pairs of pixels.
        let even = |n: f64| ((n as u32) & !1).max(2);
        let (width, height) = (even(w * scale), even(h * scale));
        let (cw, ch) = window.cell();
        let middle =
            |space: u32, size: u32, cell: u32| space.saturating_sub(size) / 2 / cell * cell;
        Self {
            x: middle(window.width, width, cw),
            y: middle(window.height, height, ch),
            width,
            height,
            device,
            ..Self::default()
        }
        .whole()
    }

    /// The picture as it is placed, the device's screen all of it.
    fn whole(self) -> Self {
        Self {
            image: (self.width, self.height),
            screen: Rect {
                x: 0,
                y: 0,
                width: self.width,
                height: self.height,
            },
            ..self
        }
    }

    /// Showing a device in its frame: the frame's picture, and its screen.
    fn framed(self, look: Look, device: (u32, u32)) -> Self {
        Self {
            image: look.device,
            screen: look.screen,
            device,
            ..self
        }
    }

    /// The nearest to the device's shape in whole cells, which is what a host
    /// lays a picture out in. It fills them, so it is drawn to their size.
    fn cells(window: Window, device: (u32, u32)) -> Self {
        let (w, h) = (f64::from(device.0), f64::from(device.1));
        let scale = (f64::from(window.width) / w).min(f64::from(window.height) / h);
        let (cw, ch) = window.cell();
        let whole = |pixels: f64, cell: u32, most: u32| {
            ((pixels / f64::from(cell)).round() as u32).clamp(1, most.max(1))
        };
        let columns = whole(w * scale, cw, window.columns);
        let rows = whole(h * scale, ch, window.rows);
        let even = |n: u32| (n & !1).clamp(2, 4096);
        Self {
            x: 0,
            y: 0,
            width: even(columns * cw),
            height: even(rows * ch),
            device,
            ..Self::default()
        }
        .whole()
    }

    /// Whole cells in the device's shape, in the middle: what placeholder
    /// cells can cover.
    fn cells_in_the_middle(window: Window, device: (u32, u32)) -> Self {
        let mut place = Self::cells(window, device);
        let (cw, ch) = window.cell();
        place.width = place.width / cw * cw;
        place.height = place.height / ch * ch;
        place.x = (window.columns.saturating_sub(place.width / cw) / 2) * cw;
        place.y = (window.rows.saturating_sub(place.height / ch) / 2) * ch;
        place.whole()
    }

    /// The device's point at a terminal pixel. Only the screen is the
    /// device's: its frame is not. `clamp`: off the screen, its nearest edge.
    fn point(&self, x: i32, y: i32, clamp: bool) -> Option<Point> {
        if self.width == 0 || self.height == 0 || self.screen.width == 0 || self.screen.height == 0
        {
            return None;
        }
        // The terminal may draw the picture larger or smaller than it is: in
        // tmux, fitted to whole cells with its shape kept, in their middle.
        let (iw, ih) = (
            f64::from(self.image.0.max(1)),
            f64::from(self.image.1.max(1)),
        );
        let scale = (f64::from(self.width) / iw).min(f64::from(self.height) / ih);
        let (ox, oy) = (
            (f64::from(self.width) - iw * scale) / 2.0,
            (f64::from(self.height) - ih * scale) / 2.0,
        );
        let along = |at: i32, from: u32, offset: f64| {
            ((f64::from(at) - f64::from(from) - offset) / scale).floor() as i64
        };
        let x = along(x, self.x, ox) - i64::from(self.screen.x);
        let y = along(y, self.y, oy) - i64::from(self.screen.y);
        let (w, h) = (i64::from(self.screen.width), i64::from(self.screen.height));
        let (x, y) = if clamp {
            (x.clamp(0, w - 1), y.clamp(0, h - 1))
        } else if (0..w).contains(&x) && (0..h).contains(&y) {
            (x, y)
        } else {
            return None;
        };
        let (dw, dh) = (i64::from(self.device.0), i64::from(self.device.1));
        // A turned iPhone takes points as it is held, as Limrun's viewer
        // sends them: it turns them itself.
        Some(Point {
            x: (x * dw / w) as i32,
            y: (y * dh / h) as i32,
            width: dw as u16,
            height: dh as u16,
        })
    }

    /// Where a terminal pixel is on the device's screen as shown, in parts
    /// of its width and height.
    fn part(&self, x: i32, y: i32) -> Option<(f64, f64)> {
        let p = Place {
            turn: Turn::Upright,
            ..*self
        }
        .point(x, y, false)?;
        Some((
            f64::from(p.x) / f64::from(p.width.max(1)),
            f64::from(p.y) / f64::from(p.height.max(1)),
        ))
    }
}

impl Window {
    fn now() -> Option<Self> {
        let mut s: libc::winsize = unsafe { std::mem::zeroed() };
        let got = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut s) };
        let window = Self {
            columns: s.ws_col.into(),
            rows: s.ws_row.into(),
            width: s.ws_xpixel.into(),
            height: s.ws_ypixel.into(),
        };
        let known = window.columns > 0 && window.rows > 0 && window.width > 0 && window.height > 0;
        (got == 0 && known).then_some(window)
    }

    fn cell(&self) -> (u32, u32) {
        let each = |pixels: u32, cells: u32| (pixels / cells.max(1)).max(1);
        (each(self.width, self.columns), each(self.height, self.rows))
    }
}

impl Screen {
    /// Starts the picture's thread. `kind`: the machine's, which picks its
    /// frame; None is the test screen, framed as an iPhone. `told` hears what
    /// it drew; `shown` is woken when a picture is shown, for the connection
    /// to know it plays.
    pub fn start(
        probe: Option<Probe>,
        out: Out,
        kind: Option<Kind>,
        told: crate::Tell<Told>,
        shown: Option<Arc<Notify>>,
    ) -> Result<Self, String> {
        if out == Out::Terminal {
            Window::now().ok_or("this terminal does not say its size in pixels")?;
        }
        let (to, asked) = channel();
        let mut painter = Painter {
            out,
            kind,
            tmux: in_tmux(),
            unanswered: unanswered(),
            framer: Framer::new(None),
            kept: None,
            probe,
            told,
            shown,
            room: None,
            looks: Looks::default(),
            stage: None,
            frames: 0,
            handed: VecDeque::new(),
            marks: vec![],
            shot: None,
            counts: Counts::default(),
            waiting: None,
            next: None,
            again: false,
            in_flight: None,
            last: None,
        };
        std::thread::spawn(move || painter.run(&asked));
        Ok(Self { to })
    }

    fn ask(&self, paint: Paint) {
        let _ = self.to.send(paint);
    }

    /// A screen with no thread: what it is asked is kept, to be looked at.
    #[cfg(test)]
    pub(crate) fn for_tests() -> (Self, Receiver<Paint>) {
        let (to, asked) = channel();
        (Self { to }, asked)
    }

    /// Draws a frame of the video, and returns once it is drawn, or skipped.
    pub fn show(&self, frame: &BoxVideoFrame) {
        let (done, drawn) = sync_channel(1);
        self.ask(Paint::Frame(
            frame.buffer.to_i420(),
            Turn::of(frame.rotation),
            done,
        ));
        let _ = drawn.recv();
    }

    /// The newest frame once more: the room changed, or the host lost it. A
    /// still screen sends no frame of its own.
    pub fn again(&self) {
        self.ask(Paint::Again);
    }

    /// Where the picture goes from now: drawn there when asked `again`.
    pub fn stage(&self, stage: Option<Stage>) {
        self.ask(Paint::Stage(stage));
    }

    /// The boxes drawn over the device's screen from now.
    pub fn marks(&self, marks: Vec<Mark>) {
        self.ask(Paint::Marks(marks));
    }

    /// Saves the picture shown, in its frame: told as `Told::Shot`.
    pub fn screenshot(&self, path: std::path::PathBuf) {
        self.ask(Paint::Screenshot(path));
    }

    pub fn answer(&self, id: Option<u32>, answer: Result<(), String>) {
        self.ask(Paint::Answer(id, answer));
    }

    /// The room a host has for the picture: drawn anew where it changed.
    pub fn room(&self, columns: u32, rows: u32, cell: (u32, u32)) {
        self.ask(Paint::Room(columns, rows, cell));
    }

    /// Writes to the terminal, in turn with the pictures.
    pub fn write(&self, bytes: Vec<u8>) {
        self.ask(Paint::Write(bytes));
    }

    /// Sends an escape sequence to the terminal, through tmux where it runs.
    pub fn write_through(&self, sequence: &str) {
        self.write(picture(sequence).into_bytes());
    }

    /// Draws no more, and removes what is on its way. Waits a moment for it.
    pub fn end(&self) {
        let (done, ended) = sync_channel(1);
        self.ask(Paint::End(done));
        let _ = ended.recv_timeout(Duration::from_secs(2));
    }
}

impl Looks {
    /// As drawn, with the mouse told as the view last heard.
    pub fn told(self, mouse_in_pixels: bool) -> Self {
        Self {
            mouse_in_pixels,
            ..self
        }
    }

    /// A host's room, till a picture is drawn in it: its clicks land in
    /// cells of its size, so the console's buttons work while it connects.
    pub fn roomed(self, columns: u32, rows: u32, (cw, ch): (u32, u32)) -> Self {
        if self.window.columns != 0 {
            return self;
        }
        let window = Window {
            columns,
            rows,
            width: columns * cw,
            height: rows * ch,
        };
        Self { window, ..self }
    }

    /// A cell's size in pixels, as last drawn.
    pub fn cell_size(&self) -> (u32, u32) {
        self.window.cell()
    }

    /// The cell under the mouse.
    pub fn cell(&self, x: i32, y: i32) -> (i32, i32) {
        // Before the first picture, the terminal's own: the console's
        // buttons work while it connects.
        let (cw, ch) = if self.window.columns == 0 {
            cell_pixels()
        } else {
            self.window.cell()
        };
        crate::tui::in_cells((x, y), self.mouse_in_pixels, (cw, ch))
    }

    /// The device's point at a part of the picture, each from 0 to 1.
    pub fn at(&self, x: f64, y: f64) -> Option<Point> {
        let (width, height) = self.place.device;
        let on = |part: f64, size: u32| ((part * f64::from(size)) as i64).min(i64::from(size) - 1);
        (width > 0 && height > 0).then_some(Point {
            x: on(x, width) as i32,
            y: on(y, height) as i32,
            width: width as u16,
            height: height as u16,
        })
    }

    /// The mouse in the terminal's pixels: in the middle of its cell where
    /// the terminal tells cells.
    fn pixel(&self, x: i32, y: i32) -> (i32, i32) {
        let (cw, ch) = self.window.cell();
        if self.mouse_in_pixels {
            (x, y)
        } else {
            (x * cw as i32 + cw as i32 / 2, y * ch as i32 + ch as i32 / 2)
        }
    }

    /// Where the mouse is on the device's screen as it is shown, in parts of
    /// its width and height: what the inspector points at.
    pub fn part(&self, x: i32, y: i32) -> Option<(f64, f64)> {
        let (x, y) = self.pixel(x, y);
        self.place.part(x, y)
    }

    /// The device's point under the mouse. `clamp`: a drag that left the
    /// picture goes on at its edge.
    pub fn point(&self, x: i32, y: i32, clamp: bool) -> Option<Point> {
        let (x, y) = self.pixel(x, y);
        self.place.point(x, y, clamp)
    }
}

/// A picture given to the terminal and not yet answered for.
struct Waiting {
    name: String,
    id: u32,
    started: Instant,
    prepared: Instant,
    done: Option<SyncSender<()>>,
    /// The device's screen as drawn, for the probe.
    pixels: Option<(Vec<u8>, usize, usize)>,
    size: String,
    device: (u32, u32),
    picture: (u32, u32),
}

/// The picture's thread: the terminal and everything drawn in it are its
/// own.
struct Painter {
    out: Out,
    /// Which frame the picture is drawn in: none for a host, which draws its own.
    kind: Option<Kind>,
    tmux: bool,
    /// The terminal answers no frame: see `unanswered`.
    unanswered: bool,
    framer: Framer,
    /// The newest frame at the device's size.
    kept: Option<(I420Buffer, Turn)>,
    probe: Option<Probe>,
    told: crate::Tell<Told>,
    shown: Option<Arc<Notify>>,
    /// The room a host gave.
    room: Option<Window>,
    looks: Looks,
    /// Where the console wants the picture; none, all of the terminal.
    stage: Option<Stage>,
    frames: u64,
    /// Inside tmux, the frames handed on lately: nobody says when one was
    /// read, so the one before last is removed.
    handed: VecDeque<String>,
    /// Boxes drawn over the device's screen: the inspector's.
    marks: Vec<Mark>,
    /// Where the next picture drawn is saved.
    shot: Option<std::path::PathBuf>,
    counts: Counts,
    waiting: Option<Waiting>,
    /// A frame that came while one was waiting.
    next: Option<(I420Buffer, Turn, SyncSender<()>)>,
    /// Drawn anew once the picture waiting is answered for.
    again: bool,
    /// The frame in shared memory not yet answered for, which nobody else
    /// would remove should this end first.
    in_flight: Option<String>,
    /// The id of the picture drawn last, taken away once the next is drawn.
    last: Option<u32>,
}

impl Painter {
    fn run(&mut self, asked: &Receiver<Paint>) {
        loop {
            let paint = match &self.waiting {
                Some(w) => {
                    let left = ANSWER.saturating_sub(w.prepared.elapsed());
                    match asked.recv_timeout(left) {
                        Ok(paint) => paint,
                        Err(RecvTimeoutError::Timeout) => {
                            self.answered(false, true);
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                None => match asked.recv() {
                    Ok(paint) => paint,
                    Err(_) => break,
                },
            };
            match paint {
                Paint::Frame(buffer, turn, done) if self.waiting.is_some() => {
                    // One that came before is let go: this is newer.
                    self.next = Some((buffer, turn, done));
                }
                Paint::Frame(buffer, turn, done) => {
                    self.kept = Some((buffer, turn));
                    self.draw(Some(done));
                }
                Paint::Again => self.redraw(),
                // Drawn there when asked again: after what is written
                // around it.
                Paint::Stage(stage) => {
                    self.stage = stage;
                    self.looks.place = Place::default();
                }
                Paint::Marks(marks) => {
                    self.marks = marks;
                    self.redraw();
                }
                Paint::Screenshot(path) => {
                    if self.kept.is_none() {
                        (self.told)(Told::Shot(path, Ok(false)));
                    } else {
                        self.shot = Some(path);
                        self.redraw();
                    }
                }
                Paint::Answer(id, answer) => {
                    let Some(waiting) = &self.waiting else {
                        continue;
                    };
                    // An answer for another picture, come late.
                    if id.is_some_and(|id| id != waiting.id) {
                        continue;
                    }
                    let taken = answer.is_ok();
                    match answer {
                        Ok(()) => self.counts.shown += 1,
                        Err(why) => {
                            self.counts.refusal = why;
                            self.counts.refused += 1;
                        }
                    }
                    self.answered(taken, false);
                }
                Paint::Room(columns, rows, cell) => {
                    let room = Some(Window {
                        columns,
                        rows,
                        width: columns.saturating_mul(cell.0),
                        height: rows.saturating_mul(cell.1),
                    });
                    if self.room != room {
                        self.room = room;
                        self.redraw();
                    }
                }
                Paint::Write(bytes) => {
                    let _ = write(&bytes);
                }
                Paint::End(done) => {
                    self.ended();
                    let _ = done.send(());
                    return;
                }
            }
        }
        self.ended();
    }

    /// Removes what it put in shared memory: this is ending.
    fn ended(&mut self) {
        for name in self
            .in_flight
            .take()
            .into_iter()
            .chain(self.handed.drain(..))
        {
            unlink(&name);
        }
        if let Some(waiting) = self.waiting.take()
            && let Some(done) = waiting.done
        {
            let _ = done.send(());
        }
    }

    /// The newest frame drawn again, now or once the one waiting is
    /// answered for.
    fn redraw(&mut self) {
        if self.waiting.is_some() {
            self.again = true;
        } else if self.kept.is_some() {
            self.draw(None);
        }
    }

    fn tell(&self) {
        (self.told)(Told::Painted(self.looks, self.counts.clone()));
    }

    /// Draws the newest frame. `done` is told once it is drawn or skipped.
    fn draw(&mut self, done: Option<SyncSender<()>>) {
        let skip = |done: Option<SyncSender<()>>| {
            if let Some(done) = done {
                let _ = done.send(());
            }
        };
        let window = match self.out {
            Out::Terminal => Window::now(),
            Out::Pipe => self.room,
        };
        let (Some(window), Some((full, turn))) = (window, self.kept.as_mut()) else {
            return skip(done);
        };
        let turn = *turn;
        let started = Instant::now();
        // The console's stage, as a terminal of its own, and where it starts.
        let (cw, ch) = window.cell();
        // A host given the console lays it out as a terminal would: only
        // how the picture reaches it differs.
        let stage = self.stage;
        let framed = self.out == Out::Terminal || stage.is_some();
        // Whole cells, where the picture is scaled to them: in tmux, and in a
        // host's pane.
        let in_cells = self.tmux || self.out == Out::Pipe;
        let (room, origin) = match stage {
            Some(s) => (
                Window {
                    columns: s.columns.into(),
                    rows: s.rows.into(),
                    width: u32::from(s.columns) * cw,
                    height: u32::from(s.rows) * ch,
                },
                (u32::from(s.column) * cw, u32::from(s.row) * ch),
            ),
            None => (window, (0, 0)),
        };
        // As the device is held: a phone turned on its side sends its
        // picture upright, and says how it is turned.
        let native = (full.width(), full.height());
        let device = turn.shown(native);
        // In the console the device is drawn in Limrun's frame for it.
        if framed {
            let wanted = frame::placement(self.kind, device);
            if self.framer.placement() != wanted.as_ref() {
                self.framer = Framer::new(wanted);
            }
        }
        let shape = self.framer.shape().unwrap_or(device);
        let mut place = match self.out {
            Out::Pipe if stage.is_none() => Place::cells(window, device),
            _ if in_cells => Place::cells_in_the_middle(room, shape),
            _ => Place::fit(room, shape),
        };
        place.x += origin.0;
        place.y += origin.1;
        if framed {
            let look = self.framer.look(device, (place.width, place.height));
            place = place.framed(look, device);
            if !in_cells {
                // Drawn at its own size.
                (place.width, place.height) = look.device;
            }
        }
        place.turn = turn;
        let (sw, sh) = (place.screen.width as usize, place.screen.height as usize);
        // Scaled as it comes, and turned after.
        let (nw, nh) = turn.shown((sw as u32, sh as u32));
        let (nw, nh) = (nw as usize, nh as usize);

        let scaled;
        let small = if native == (nw as u32, nh as u32) {
            &*full
        } else {
            scaled = full.scale(nw as i32, nh as i32);
            &scaled
        };
        let mut screen_pixels = vec![0; sw * sh * 4];
        // libyuv names the bytes of a little-endian word: ABGR is R, G, B, A.
        let format = VideoFormatType::ABGR;
        VideoFrameBufferExt::to_argb(
            small,
            format,
            &mut screen_pixels,
            nw as u32 * 4,
            nw as i32,
            nh as i32,
        );
        if turn != Turn::Upright {
            screen_pixels = turn.apply(&screen_pixels, (nw, nh));
        }
        let mut pixels = if framed {
            self.framer.compose(&screen_pixels)
        } else {
            screen_pixels.clone()
        };
        let (w, h) = (place.image.0 as usize, place.image.1 as usize);
        let screenshot = self.shot.take();
        // A host draws the picture over its own background, not the stage's:
        // what the frame leaves clear is the stage's colour, as in a terminal.
        let clear = (self.out == Out::Pipe)
            .then_some(stage)
            .flatten()
            .map(|s| s.background);
        let unblended = match (clear, &screenshot) {
            // A screenshot keeps the frame's own clear corners.
            (Some(_), Some(_)) => Some(pixels.clone()),
            _ => None,
        };
        if let Some(colour) = clear {
            onto(&mut pixels, colour);
        }
        if let Some(path) = screenshot {
            let pixels = unblended.as_ref().unwrap_or(&pixels);
            let rgba = image::ExtendedColorType::Rgba8;
            let saved = image::save_buffer(&path, pixels, w as u32, h as u32, rgba);
            (self.told)(Told::Shot(
                path,
                saved.map(|()| true).map_err(|e| e.to_string()),
            ));
        }
        // Over the picture, never in a screenshot.
        if !self.marks.is_empty() {
            mark(&mut pixels, place.image, place.screen, &self.marks);
        }

        // A host fits the picture to the cells it names, and shows its own
        // background where it falls short: it is made to fill them, in the
        // stage's colour, where it lies in them.
        let (columns, rows) = (place.width.div_ceil(cw), place.height.div_ceil(ch));
        let (w, h) = match clear {
            Some(colour) => {
                let whole = (columns * cw, rows * ch);
                let at = (place.x % cw, place.y % ch);
                pixels = padded(&pixels, (w as u32, h as u32), whole, at, colour);
                (whole.0 as usize, whole.1 as usize)
            }
            None => (w, h),
        };

        self.frames += 1;
        let name = format!("/limtui-{}-{}", std::process::id(), self.frames % 64);
        if let Err(e) = share(&name, &pixels) {
            self.counts.refused += 1;
            self.counts.refusal = e;
            return skip(done);
        }
        self.in_flight = Some(name.clone());
        let moved = self.looks.window != window || self.looks.place != place;
        (self.looks.window, self.looks.place) = (window, place);
        // Each frame a picture of its own, the one before taken away once it
        // is there, so one is always on the screen.
        let new = if self.tmux {
            placed()
        } else {
            frame_id(self.frames)
        };
        let (column, row) = (place.x / cw + 1, place.y / ch + 1);
        // What was there goes: all of the terminal, or only the stage.
        let clear = match stage {
            Some(stage) => stage.erase(),
            None => "\x1b[2J".to_owned(),
        };
        let out = if self.out == Out::Pipe {
            // Where in the room it goes, for a host that lays out the console.
            let line = json!({
                "says": "frame", "shm": name, "width": w, "height": h,
                "columns": columns, "rows": rows,
                "column": place.x / cw, "row": place.y / ch,
            });
            format!("{line}\n")
        } else if self.tmux {
            // One placement, replaced in place; its cells are laid out again
            // only when it moves.
            let cells = if moved {
                let (columns, rows) = (place.width / cw, place.height / ch);
                format!(
                    "{clear}{}",
                    placeholder::cells(
                        new,
                        column,
                        row,
                        columns,
                        rows,
                        stage.map(|s| s.background)
                    )
                )
            } else {
                String::new()
            };
            let send = picture(&format!(
                "\x1b_Ga=T,U=1,t=s,f=32,s={w},v={h},S={},i={new},c={},r={},q=2;{}\x1b\\",
                pixels.len(),
                place.width / cw,
                place.height / ch,
                base64(name.as_bytes()),
            ));
            format!("\x1b[?2026h{send}{cells}\x1b[?2026l")
        } else {
            let clear = if moved { clear.as_str() } else { "" };
            let old = self
                .last
                .map(|old| format!("\x1b_Ga=d,d=I,i={old},q=2\x1b\\"))
                .unwrap_or_default();
            format!(
                "\x1b[?2026h{clear}\x1b[{row};{column}H\
                 \x1b_Ga=T,t=s,f=32,s={w},v={h},S={},i={new},p=1,C=1;{}\x1b\\\
                 {old}\x1b[?2026l",
                pixels.len(),
                base64(name.as_bytes()),
            )
        };
        let prepared = Instant::now();
        if write(out.as_bytes()).is_err() {
            unlink(&name);
            self.in_flight = None;
            return skip(done);
        }
        self.last = Some(new);
        self.waiting = Some(Waiting {
            name,
            id: new,
            started,
            prepared,
            done,
            pixels: self.probe.is_some().then_some((screen_pixels, sw, sh)),
            size: format!("{}x{} as {sw}x{sh}", device.0, device.1),
            device,
            picture: place.image,
        });
        // Where no answer comes, a frame is taken as sent.
        if self.out == Out::Terminal && self.unanswered {
            self.counts.shown += 1;
            self.answered(true, false);
        }
    }

    /// The picture waiting was answered for, or never will be: `late`.
    fn answered(&mut self, taken: bool, late: bool) {
        let Some(waiting) = self.waiting.take() else {
            return;
        };
        let Waiting {
            name,
            started,
            prepared,
            done,
            pixels,
            size,
            device,
            picture,
            ..
        } = waiting;
        self.in_flight = None;
        if late {
            self.counts.unanswered += 1;
        }
        if !taken {
            // Nobody read it, so nobody removed it.
            unlink(&name);
        } else {
            if self.unanswered && self.out == Out::Terminal {
                self.handed.push_back(name);
                while self.handed.len() > 2 {
                    if let Some(old) = self.handed.pop_front() {
                        unlink(&old);
                    }
                }
            }
            let us = |d: Duration| d.as_micros() as u64;
            self.counts.prepare_us += us(prepared - started);
            self.counts.terminal_us += us(prepared.elapsed());
            (self.counts.size, self.counts.device, self.counts.picture) = (size, device, picture);
            if let (Some(probe), Some((pixels, w, h))) = (self.probe.as_mut(), pixels)
                && let Some(age) = probe(&pixels, w, h)
            {
                self.counts.delay_us += us(age);
                self.counts.delays += 1;
            }
            if let Some(shown) = &self.shown {
                shown.notify_one();
            }
        }
        self.tell();
        if let Some(done) = done {
            let _ = done.send(());
        }
        // What came meanwhile.
        if let Some((buffer, turn, done)) = self.next.take() {
            self.again = false;
            self.kept = Some((buffer, turn));
            self.draw(Some(done));
        } else if std::mem::take(&mut self.again) {
            self.draw(None);
        }
    }
}

/// Whether this terminal can show a device: asks it to take one pixel the way
/// every frame will come.
pub fn check() -> Result<(), String> {
    let _raw = Raw::enter()?;
    Window::now().ok_or("this terminal does not say its size in pixels")?;
    if in_tmux() {
        return check_tmux();
    }
    let name = format!("/limtui-{}-check", std::process::id());
    share(&name, &[0; 4])?;
    // Every terminal answers the second question, so the wait is short.
    let ask = format!(
        "\x1b_Ga=q,i=9,t=s,f=32,s=1,v=1,S=4;{}\x1b\\\x1b[c",
        base64(name.as_bytes())
    );
    let _ = write(ask.as_bytes());
    let said = listen_until(b'c', Duration::from_secs(2));
    unlink(&name);
    let said = String::from_utf8_lossy(&said);
    if said.contains("i=9;OK") {
        return Ok(());
    }
    Err(
        "this terminal cannot show the picture. Ghostty, kitty and Rex can, \
         on this computer and not over SSH"
            .into(),
    )
}

/// Inside tmux the terminal's answer goes to tmux, so tmux is asked instead:
/// whether it passes pictures on, and to which terminal.
fn check_tmux() -> Result<(), String> {
    let tmux = |args: &[&str]| {
        std::process::Command::new("tmux")
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_default()
    };
    let passes = tmux(&["show-options", "-Apv", "allow-passthrough"]);
    if !matches!(passes.as_str(), "on" | "all") {
        return Err("tmux passes no pictures on: run tmux set -g allow-passthrough on".into());
    }
    // A session's first command can ask before tmux has heard from its terminal,
    // and is told nothing: tmux learns it within a moment, so it is asked again.
    let mut outside = String::new();
    for _ in 0..10 {
        outside = tmux(&["display-message", "-p", "#{client_termtype}"]).to_lowercase();
        if !outside.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // WezTerm draws through tmux only off macOS: see split::WEZTERM_ON_MACOS.
    let wezterm = !cfg!(target_os = "macos") && outside.contains("wezterm");
    let draws = ["ghostty", "kitty", "rex"];
    if !wezterm && !draws.iter().any(|name| outside.contains(name)) {
        return Err(format!(
            "tmux runs in {}, which limtui cannot draw in from inside tmux. \
             Ghostty, kitty and Rex can",
            if outside.is_empty() {
                "a terminal that did not say which"
            } else {
                &outside
            }
        ));
    }
    Ok(())
}

/// Waits for a key, for `limtui close`, or for the time to pass.
pub fn wait_for_key(time: Duration) {
    let started = Instant::now();
    while let Some(left) = time.checked_sub(started.elapsed()) {
        if crate::shown::closing()
            || !listen_until(0, left.min(Duration::from_millis(200))).is_empty()
        {
            return;
        }
    }
}

/// What the terminal answers, up to `end` or until it has had its time.
fn listen_until(end: u8, time: Duration) -> Vec<u8> {
    let (started, mut said) = (Instant::now(), vec![]);
    while let Some(left) = time.checked_sub(started.elapsed()) {
        let mut stdin = libc::pollfd {
            fd: libc::STDIN_FILENO,
            events: libc::POLLIN,
            revents: 0,
        };
        let mut chunk = [0u8; 256];
        let got = unsafe {
            if libc::poll(&mut stdin, 1, left.as_millis() as i32) <= 0 {
                break;
            }
            libc::read(libc::STDIN_FILENO, chunk.as_mut_ptr().cast(), chunk.len())
        };
        if got <= 0 {
            break;
        }
        said.extend(&chunk[..got as usize]);
        if end == 0 || said.ends_with(&[end]) {
            break;
        }
    }
    said
}

/// The terminal as it was before a view made it raw, while one has it.
static RAW: Mutex<Option<libc::termios>> = Mutex::new(None);

/// Whether a view's own screen is up, to be given back.
static VIEWED: AtomicBool = AtomicBool::new(false);

/// The terminal in raw mode, put back when dropped.
pub struct Raw {
    old: libc::termios,
    /// Whether this is the one that took it, which gives it back.
    first: bool,
}

impl Raw {
    pub fn enter() -> Result<Self, String> {
        let mut old = unsafe { std::mem::zeroed::<libc::termios>() };
        if unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut old) } != 0 {
            return Err("run this in a terminal".into());
        }
        let mut raw = old;
        unsafe {
            libc::cfmakeraw(&mut raw);
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &raw);
        }
        let first = {
            let mut taken = RAW.lock().unwrap_or_else(PoisonError::into_inner);
            let first = taken.is_none();
            if first {
                *taken = Some(old);
            }
            first
        };
        give_back_on_panic();
        Ok(Self { old, first })
    }
}

/// Should anything panic, the terminal is given back before the message is
/// said, so it stays to be read, and the program ends: a view whose thread
/// died would draw on in a terminal that is no longer its own. Set once,
/// however often the terminal is taken.
fn give_back_on_panic() {
    static SET: Once = Once::new();
    SET.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            // Held till the end: nothing is drawn after the terminal is given back.
            let mut out = std::io::stdout().lock();
            give_back(&mut out);
            before(info);
            std::process::exit(101);
        }));
    });
}

/// Gives the terminal back, as far as it is still taken: its own screen,
/// with this view's pictures taken away, and its mode.
fn give_back(out: &mut impl Write) {
    leave_screen(out);
    let old = RAW.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(old) = old {
        unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &old) };
    }
}

/// Ends the program now, from any thread, the terminal given back first and
/// `said` said once it is: nothing waited for.
pub fn leave_now(said: &str, code: i32) -> ! {
    // Held till the end: nothing is drawn after the terminal is given back.
    let mut out = std::io::stdout().lock();
    give_back(&mut out);
    eprintln!("{said}");
    std::process::exit(code)
}

impl Drop for Raw {
    fn drop(&mut self) {
        if self.first {
            RAW.lock().unwrap_or_else(PoisonError::into_inner).take();
        }
        // Discards what the terminal still says, or the shell would read it.
        unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &self.old) };
    }
}

/// The terminal given over to the picture, and given back when dropped.
pub struct View;

impl View {
    pub fn open() -> Self {
        let _ = write(ENTER);
        VIEWED.store(true, Ordering::Release);
        hush_stderr();
        Self
    }
}

/// The terminal's own stderr, while a view has put another in its place.
static STDERR: Mutex<Option<libc::c_int>> = Mutex::new(None);

/// What a library prints while a view is up would land on its picture:
/// libwebrtc's OpenH264 warns on stderr on Linux. So while a view holds the
/// terminal, stderr goes to LIMTUI_LOG, or nowhere, and the terminal's own is
/// put back as the view leaves, before limtui says anything. A stderr that is
/// not the terminal is left as it is.
fn hush_stderr() {
    let mut kept = STDERR.lock().unwrap_or_else(PoisonError::into_inner);
    if kept.is_some() || unsafe { libc::isatty(libc::STDERR_FILENO) } != 1 {
        return;
    }
    let log = std::env::var_os("LIMTUI_LOG");
    let opened = log
        .and_then(|p| {
            std::fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(p)
                .ok()
        })
        .or_else(|| {
            std::fs::OpenOptions::new()
                .write(true)
                .open("/dev/null")
                .ok()
        });
    let Some(file) = opened else { return };
    let saved = unsafe { libc::dup(libc::STDERR_FILENO) };
    if saved < 0 {
        return;
    }
    use std::os::fd::AsRawFd;
    if unsafe { libc::dup2(file.as_raw_fd(), libc::STDERR_FILENO) } < 0 {
        unsafe { libc::close(saved) };
        return;
    }
    *kept = Some(saved);
}

/// Puts the terminal's own stderr back, where a view had put another.
fn unhush_stderr() {
    let kept = STDERR.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(saved) = kept {
        unsafe {
            libc::dup2(saved, libc::STDERR_FILENO);
            libc::close(saved);
        }
    }
}

impl Drop for View {
    fn drop(&mut self) {
        leave_screen(&mut std::io::stdout().lock());
    }
}

/// Leaves the view's own screen, its pictures taken away, where it is still
/// up: once, whoever ends first.
fn leave_screen(out: &mut impl Write) {
    if VIEWED.swap(false, Ordering::AcqRel) {
        let _ = out.write_all(clear().as_bytes());
        let _ = out.write_all(LEAVE);
        let _ = out.flush();
    }
    unhush_stderr();
}

/// Puts text on this computer's clipboard: through the terminal when this
/// runs over SSH, where the terminal is on the person's computer; with
/// pbcopy on a Mac otherwise. Whether it was put there. `through` sends
/// an escape sequence to the terminal: a view's own turn, or `write_through`.
pub fn copy(text: &str, through: &dyn Fn(&str)) -> bool {
    let remote =
        std::env::var_os("SSH_CONNECTION").is_some() || std::env::var_os("SSH_TTY").is_some();
    if !remote && cfg!(target_os = "macos") {
        let child = std::process::Command::new("pbcopy")
            .stdin(std::process::Stdio::piped())
            .spawn();
        if let Ok(mut child) = child {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            return child.wait().is_ok_and(|s| s.success());
        }
    }
    through(&format!("\x1b]52;c;{}\x07", base64(text.as_bytes())));
    true
}

/// A cell's size in pixels, as the terminal says it now.
pub fn cell_pixels() -> (u32, u32) {
    Window::now().map_or((1, 1), |w| w.cell())
}

/// The terminal's size in cells.
pub fn size() -> Option<(u16, u16)> {
    Window::now().map(|w| (w.columns as u16, w.rows as u16))
}

pub fn write(bytes: &[u8]) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    out.write_all(bytes)?;
    out.flush()
}

/// Puts the pixels in shared memory. The terminal removes it once read.
fn share(name: &str, pixels: &[u8]) -> Result<(), String> {
    let c = std::ffi::CString::new(name).map_err(|e| e.to_string())?;
    let failed = |what: &str| Err(format!("{what}: {}", std::io::Error::last_os_error()));
    unsafe {
        libc::shm_unlink(c.as_ptr());
        let flags = libc::O_CREAT | libc::O_EXCL | libc::O_RDWR;
        let fd = libc::shm_open(c.as_ptr(), flags, 0o600);
        if fd < 0 {
            return failed("shm_open");
        }
        if libc::ftruncate(fd, pixels.len() as libc::off_t) != 0 {
            libc::close(fd);
            return failed("ftruncate");
        }
        let write = libc::PROT_READ | libc::PROT_WRITE;
        let at = libc::mmap(
            std::ptr::null_mut(),
            pixels.len(),
            write,
            libc::MAP_SHARED,
            fd,
            0,
        );
        libc::close(fd);
        if at == libc::MAP_FAILED {
            return failed("mmap");
        }
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), at.cast::<u8>(), pixels.len());
        libc::munmap(at, pixels.len());
    }
    Ok(())
}

fn unlink(name: &str) {
    if let Ok(c) = std::ffi::CString::new(name) {
        unsafe { libc::shm_unlink(c.as_ptr()) };
    }
}

pub(crate) fn base64(bytes: &[u8]) -> String {
    const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for three in bytes.chunks(3) {
        let n = three.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - three.len()));
        for i in 0..4 {
            let six = (n >> (18 - 6 * i) & 63) as usize;
            out.push(if i <= three.len() {
                SET[six] as char
            } else {
                '='
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hosts_picture_fills_its_cells_in_the_stages_colour() {
        let red = [255, 0, 0, 255];
        let pixels = red.repeat(2);
        let out = padded(&pixels, (2, 1), (3, 2), (1, 0), (1, 2, 3));
        let stage = [1, 2, 3, 255];
        let want: Vec<u8> = [stage, red, red, stage, stage, stage].concat();
        assert_eq!(out, want);
        assert_eq!(padded(&pixels, (2, 1), (2, 1), (0, 0), (1, 2, 3)), pixels);
    }

    #[test]
    fn what_the_frame_leaves_clear_is_the_stages_colour_for_a_host() {
        let mut pixels = vec![10, 20, 30, 255, 99, 99, 99, 0, 200, 0, 0, 128];
        onto(&mut pixels, (0xEF, 0xED, 0xE8));
        assert_eq!(
            pixels,
            vec![10, 20, 30, 255, 0xEF, 0xED, 0xE8, 255, 219, 118, 115, 255]
        );
    }

    const WINDOW: Window = Window {
        columns: 100,
        rows: 50,
        width: 1000,
        height: 1000,
    };

    #[test]
    fn a_phone_stands_in_the_middle_and_its_corners_map_back() {
        let place = Place::fit(WINDOW, (1206, 2622));
        assert_eq!((place.height, place.y), (1000, 0));
        assert_eq!((place.width, place.x), (458, 270));
        let at = |x, y| place.point(x, y, false).map(|p| (p.x, p.y));
        assert_eq!(at(270, 0), Some((0, 0)));
        assert_eq!(at(269, 0), None);
        let last = place.point(5000, 5000, true).unwrap();
        assert!(last.x >= 1203 && last.x < 1206 && last.y >= 2619 && last.y < 2622);
    }

    #[test]
    fn a_tap_in_a_frame_reaches_the_screen_and_not_the_frame() {
        // A 400 by 800 framed picture at 100, 0, its screen 40 in and 40 down.
        let screen = Rect {
            x: 40,
            y: 40,
            width: 320,
            height: 720,
        };
        let place = Place {
            x: 100,
            width: 400,
            height: 800,
            image: (400, 800),
            screen,
            device: (1206, 2622),
            ..Place::default()
        };
        let at = |x, y, clamp| place.point(x, y, clamp).map(|p| (p.x, p.y));
        assert_eq!(at(140, 40, false), Some((0, 0)));
        assert_eq!(at(120, 400, false), None, "the frame beside the screen");
        assert_eq!(
            at(120, 400, true).map(|p| p.0),
            Some(0),
            "a drag goes on at the edge"
        );
        let middle = at(300, 400, false).unwrap();
        assert!(
            (middle.0 - 603).abs() <= 4 && (middle.1 - 1311).abs() <= 4,
            "{middle:?}"
        );
        // Drawn twice as large by the terminal, the same point.
        let large = Place {
            x: 0,
            width: 800,
            height: 1600,
            ..place
        };
        assert_eq!(large.point(80, 80, false).map(|p| (p.x, p.y)), Some((0, 0)));
    }

    #[test]
    fn a_host_gets_whole_cells_of_the_devices_shape() {
        // 40 by 30 cells of 10 by 20 pixels: a phone is as tall as the room.
        let room = Window {
            columns: 40,
            rows: 30,
            width: 400,
            height: 600,
        };
        let place = Place::cells(room, (1206, 2622));
        assert_eq!((place.x, place.y), (0, 0));
        assert_eq!((place.width, place.height), (280, 600));
        // A desktop is as wide, and never no rows at all.
        assert_eq!(Place::cells(room, (1920, 1080)).width, 400);
        assert_eq!(Place::cells(room, (1920, 1080)).height, 220);
        assert_eq!(Place::cells(room, (4000, 10)).height, 20);
    }

    #[test]
    fn a_mark_outlines_its_part_of_the_screen_only() {
        let image = (40, 40);
        let mut pixels = vec![0; 40 * 40 * 4];
        let screen = Rect {
            x: 10,
            y: 10,
            width: 20,
            height: 20,
        };
        let red = Mark {
            left: 0.5,
            top: 0.5,
            width: 1.0,
            height: 1.0,
            color: (255, 0, 0),
            filled: true,
        };
        mark(&mut pixels, image, screen, &[red]);
        let at = |x: usize, y: usize| pixels[(y * 40 + x) * 4];
        // From the middle of the screen, cut at its edge.
        assert_eq!((at(20, 20), at(21, 21), at(29, 29)), (255, 255, 255));
        assert_eq!((at(19, 19), at(30, 30), at(25, 25)), (0, 0, 51));
    }

    #[test]
    fn a_picture_fitted_to_whole_cells_is_pointed_at_where_it_is_drawn() {
        // A box of cells 100×200 pixels, holding a picture of 50×80: drawn
        // twice its size, 100×160, with 20 pixels above and below it.
        let place = Place {
            x: 10,
            y: 30,
            width: 100,
            height: 200,
            image: (50, 80),
            screen: Rect {
                x: 0,
                y: 0,
                width: 50,
                height: 80,
            },
            device: (500, 800),
            ..Place::default()
        };
        let at = |x, y| place.point(x, y, false).map(|p| (p.x, p.y));
        assert_eq!(at(10, 50), Some((0, 0)), "the picture's top left");
        assert_eq!(at(109, 209), Some((490, 790)), "its bottom right");
        assert_eq!(at(60, 130), Some((250, 400)), "its middle");
        assert_eq!(
            at(60, 40),
            None,
            "the box above the picture is not the device"
        );
        // Drawn at its own size, as outside tmux: as before.
        let own = Place {
            width: 50,
            height: 80,
            ..place
        };
        assert_eq!(
            own.point(35, 70, false).map(|p| (p.x, p.y)),
            Some((250, 400))
        );
    }

    #[test]
    fn a_turned_phone_is_shown_turned() {
        // A 2×3 picture, its pixels numbered, turned a quarter: 3×2.
        let pixels: Vec<u8> = (0..6u8).flat_map(|n| [n, 0, 0, 255]).collect();
        let red = |p: &[u8]| p.chunks(4).map(|p| p[0]).collect::<Vec<_>>();
        // The bottom left comes to the top left, as turned clockwise.
        assert_eq!(
            red(&Turn::Quarter.apply(&pixels, (2, 3))),
            [4, 2, 0, 5, 3, 1]
        );
        assert_eq!(red(&Turn::Half.apply(&pixels, (2, 3))), [5, 4, 3, 2, 1, 0]);
        assert_eq!(
            red(&Turn::ThreeQuarters.apply(&pixels, (2, 3))),
            [1, 3, 5, 0, 2, 4]
        );
        assert_eq!(Turn::Upright.apply(&pixels, (2, 3)), pixels);
        assert_eq!(Turn::Quarter.shown((900, 1962)), (1962, 900));
    }

    #[test]
    fn each_frame_is_a_picture_of_its_own_and_the_marks_is_apart() {
        // A late answer for one frame is never taken for the next ones.
        assert_ne!(frame_id(1), frame_id(2));
        assert_ne!(frame_id(1), frame_id(3));
        // It wraps far on, back to the first.
        assert_eq!(frame_id(u64::from((1 << 24) - FIRST_FRAME)), FIRST_FRAME);
        assert!(frame_id(u64::from((1 << 24) - FIRST_FRAME) - 1) < 1 << 24);
        // This process's own ids, which placeholders name by a colour and a
        // mark, are above every frame's.
        for n in 1..8 {
            assert!(own_id(n) >= 1 << 24 && own_id(n) & 0x00FF_FFFF == n);
        }
        assert_ne!(placed(), crate::logo::id());
    }

    #[test]
    fn base64_pads() {
        assert_eq!(base64(b"/a"), "L2E=");
        assert_eq!(base64(b"/ab"), "L2Fi");
        assert_eq!(base64(b"/abc"), "L2FiYw==");
    }
}
