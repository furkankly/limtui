//! The terminal as a screen: each frame goes through shared memory, with the
//! kitty graphics protocol carrying only its name.

use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use libwebrtc::video_frame::{
    BoxVideoFrame, I420Buffer, VideoBuffer, VideoFormatType, VideoRotation,
    native::VideoFrameBufferExt,
};
use serde_json::json;

use crate::control::Point;
use crate::frame::{self, Framer, Look, Rect};
use crate::lim::Kind;
use crate::placeholder;

/// Inside tmux, which shows no pictures of its own: each picture command is
/// passed through to the terminal tmux runs in, and the picture is drawn by
/// placeholder cells, which tmux keeps in the pane as text. That terminal
/// answers tmux, not this, so frames are not answered for.
fn in_tmux() -> bool {
    static IN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IN.get_or_init(|| std::env::var_os("TMUX").is_some_and(|v| !v.is_empty()))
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

/// The picture's id inside tmux, where one placement is redrawn in place.
const PLACED: u8 = 77;

/// The other screen, no cursor, every mouse move, in pixels where known,
/// pastes marked as such, and the window's coming and going.
const ENTER: &[u8] =
    b"\x1b[?1049h\x1b[?25l\x1b[2J\x1b[?1003h\x1b[?1006h\x1b[?1016h\x1b[?2004h\x1b[?1004h\x1b[?1016$p";
const LEAVE: &[u8] = b"\x1b[?1004l\x1b[?2004l\x1b[?1016l\x1b[?1006l\x1b[?1003l\x1b[?25h\x1b[?1049l";
/// Takes every picture away.
const CLEAR: &str = "\x1b_Ga=d,d=A,q=2\x1b\\";

/// The frame given to the terminal or the host and not yet answered for, which
/// nobody else would remove should this end first; and whether it is ending.
static IN_FLIGHT: Mutex<(Option<String>, bool)> = Mutex::new((None, false));

fn in_flight() -> MutexGuard<'static, (Option<String>, bool)> {
    IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Removes a frame still on its way, and makes no more: this is ending, and a
/// thread still drawing would leave its next one behind.
pub fn forget_in_flight() {
    let mut flight = in_flight();
    flight.1 = true;
    if let Some(name) = flight.0.take() {
        unlink(&name);
    }
}

/// Puts a frame in shared memory and notes it as on its way, unless this is ending.
fn share_in_flight(name: &str, pixels: &[u8]) -> Result<bool, String> {
    let mut flight = in_flight();
    if flight.1 {
        return Ok(false);
    }
    share(name, pixels)?;
    flight.0 = Some(name.to_owned());
    Ok(true)
}

/// A terminal that has not answered by now will not.
const ANSWER: Duration = Duration::from_millis(500);

/// Looks at each frame shown: its RGBA bytes, width and height.
pub type Probe = Box<dyn Fn(&[u8], usize, usize) + Send + Sync>;

/// Where the frames go.
#[derive(Clone, Copy, PartialEq)]
pub enum Out {
    /// Drawn in the terminal this runs in.
    Terminal,
    /// Named to a host that draws them, a line each: see `pipe`.
    Pipe,
}

/// A screenshot asked for, and what became of it.
#[derive(Default)]
enum Capture {
    #[default]
    None,
    Asked(std::path::PathBuf),
    Saved(Result<(), String>),
}

pub struct Screen {
    out: Out,
    /// Which frame the picture is drawn in: none for a host, which draws its own.
    kind: Option<Kind>,
    framer: Mutex<Framer>,
    /// The newest frame at the device's size. Held while one is drawn, so
    /// frames are drawn one at a time.
    kept: Mutex<Option<(I420Buffer, Turn)>>,
    state: Mutex<State>,
    answered: Condvar,
    probe: Option<Probe>,
    pub stats: Stats,
    /// Inside tmux, the frames handed on lately: nobody says when one was
    /// read, so the one before last is removed.
    handed: Mutex<std::collections::VecDeque<String>>,
    /// Where the next picture drawn is saved, as a PNG in its frame; then
    /// whether it was.
    capture: Mutex<Capture>,
    /// Boxes drawn over the device's screen: the inspector's.
    marks: Mutex<Vec<Mark>>,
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

impl Drop for Screen {
    fn drop(&mut self) {
        for name in self
            .handed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
        {
            unlink(&name);
        }
    }
}

#[derive(Default)]
pub struct Stats {
    pub shown: AtomicU64,
    pub refused: AtomicU64,
    pub unanswered: AtomicU64,
    /// Scaling, colours and the copy into shared memory.
    pub prepare_us: AtomicU64,
    /// From the escape sequence to the terminal's answer.
    pub terminal_us: AtomicU64,
    pub refusal: Mutex<String>,
    pub size: Mutex<String>,
    /// The device's screen, and the picture drawn of it, frame and all.
    pub sizes: Mutex<((u32, u32), (u32, u32))>,
}

#[derive(Default)]
struct State {
    waiting: bool,
    /// Whether the frame last answered for was taken.
    taken: bool,
    /// The room a host gave.
    room: Option<Window>,
    mouse_in_pixels: bool,
    /// Where the console wants the picture; none, all of the terminal.
    stage: Option<Stage>,
    frames: u64,
    place: Place,
    window: Window,
}

#[derive(Clone, Copy, Default, PartialEq)]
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
    /// `kind`: the machine's, which picks its frame. None is the test
    /// screen, framed as an iPhone.
    pub fn new(probe: Option<Probe>, out: Out, kind: Option<Kind>) -> Result<Self, String> {
        if out == Out::Terminal {
            Window::now().ok_or("this terminal does not say its size in pixels")?;
        }
        Ok(Self {
            out,
            kind,
            framer: Mutex::new(Framer::new(None)),
            kept: Mutex::default(),
            state: Mutex::default(),
            answered: Condvar::new(),
            probe,
            stats: Stats::default(),
            handed: Mutex::default(),
            capture: Mutex::default(),
            marks: Mutex::default(),
        })
    }

    /// Where the picture goes from now. It is drawn there anew with the
    /// next frame, or by `again`.
    pub fn stage(&self, stage: Option<Stage>) {
        let mut state = self.state();
        state.stage = stage;
        state.place = Place::default();
    }

    /// Saves the picture shown, in its frame, drawing it once more: false
    /// while there is none, or why it could not be saved.
    pub fn screenshot(&self, path: std::path::PathBuf) -> Result<bool, String> {
        *self.capture.lock().unwrap_or_else(|e| e.into_inner()) = Capture::Asked(path);
        self.again();
        // None drawn: not saved later, unasked.
        match std::mem::take(&mut *self.capture.lock().unwrap_or_else(|e| e.into_inner())) {
            Capture::Saved(saved) => saved.map(|()| true),
            _ => Ok(false),
        }
    }

    /// The boxes drawn over the device's screen from now; `again` shows them.
    pub fn marks(&self, marks: Vec<Mark>) {
        *self.marks.lock().unwrap_or_else(|e| e.into_inner()) = marks;
    }

    /// A cell's size in pixels, as last drawn.
    pub fn cell_size(&self) -> (u32, u32) {
        self.state().window.cell()
    }

    /// The cell under the mouse.
    pub fn cell(&self, x: i32, y: i32) -> (i32, i32) {
        let state = self.state();
        // Before the first picture, the terminal's own: the console's
        // buttons work while it connects.
        let (cw, ch) = if state.window.columns == 0 {
            cell_pixels()
        } else {
            state.window.cell()
        };
        if state.mouse_in_pixels {
            (x / cw as i32, y / ch as i32)
        } else {
            (x, y)
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn show(&self, frame: &BoxVideoFrame) {
        let turn = Turn::of(frame.rotation);
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        let (full, turn) = kept.insert((frame.buffer.to_i420(), turn));
        self.draw(full, *turn);
    }

    /// The newest frame once more: the room changed, or the host lost it. A
    /// still screen sends no frame of its own.
    pub fn again(&self) {
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((full, turn)) = kept.as_mut() {
            self.draw(full, *turn);
        }
    }

    /// The room a host has for the picture, in cells and a cell's pixels.
    /// Whether it changed.
    pub fn room(&self, columns: u32, rows: u32, cell: (u32, u32)) -> bool {
        let room = Some(Window {
            columns,
            rows,
            width: columns.saturating_mul(cell.0),
            height: rows.saturating_mul(cell.1),
        });
        let mut state = self.state();
        let changed = state.room != room;
        state.room = room;
        changed
    }

    fn draw(&self, full: &mut I420Buffer, turn: Turn) {
        let window = match self.out {
            Out::Terminal => Window::now(),
            Out::Pipe => self.state().room,
        };
        let Some(window) = window else { return };
        let started = Instant::now();
        // The console's stage, as a terminal of its own, and where it starts.
        let (cw, ch) = window.cell();
        let stage = self.state().stage.filter(|_| self.out == Out::Terminal);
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
        // In a terminal the device is drawn in Limrun's frame for it.
        let mut framer = self.framer.lock().unwrap_or_else(|e| e.into_inner());
        if self.out == Out::Terminal {
            let wanted = frame::placement(self.kind, device);
            if framer.placement() != wanted.as_ref() {
                *framer = Framer::new(wanted);
            }
        }
        let shape = framer.shape().unwrap_or(device);
        let mut place = match self.out {
            Out::Terminal if in_tmux() => Place::cells_in_the_middle(room, shape),
            Out::Terminal => Place::fit(room, shape),
            Out::Pipe => Place::cells(window, device),
        };
        place.x += origin.0;
        place.y += origin.1;
        if self.out == Out::Terminal {
            let look = framer.look(device, (place.width, place.height));
            place = place.framed(look, device);
            if !in_tmux() {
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
        let mut pixels = if self.out == Out::Terminal {
            framer.compose(&screen_pixels)
        } else {
            screen_pixels.clone()
        };
        drop(framer);
        let (w, h) = (place.image.0 as usize, place.image.1 as usize);
        let mut capture = self.capture.lock().unwrap_or_else(|e| e.into_inner());
        if let (Capture::Asked(path), Out::Terminal) = (&*capture, self.out) {
            let rgba = image::ExtendedColorType::Rgba8;
            let saved = image::save_buffer(path, &pixels, w as u32, h as u32, rgba);
            *capture = Capture::Saved(saved.map_err(|e| e.to_string()));
        }
        drop(capture);
        // Over the picture, never in a screenshot.
        let marks = self.marks.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if !marks.is_empty() {
            mark(&mut pixels, place.image, place.screen, &marks);
        }

        let mut state = self.state();
        state.frames += 1;
        let name = format!("/limview-{}-{}", std::process::id(), state.frames % 64);
        match share_in_flight(&name, &pixels) {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => {
                self.stats.refused.fetch_add(1, Relaxed);
                *self.stats.refusal.lock().unwrap() = e;
                return;
            }
        }
        let moved = state.window != window || state.place != place;
        (state.window, state.place) = (window, place);
        // Two pictures take turns, so one is always on the screen.
        let (new, old) = if state.frames.is_multiple_of(2) {
            (1, 2)
        } else {
            (2, 1)
        };
        let (column, row) = (place.x / cw + 1, place.y / ch + 1);
        // What was there goes: all of the terminal, or only the stage.
        let clear = match stage {
            Some(stage) => stage.erase(),
            None => "\x1b[2J".to_owned(),
        };
        let out = if self.out == Out::Pipe {
            let line = json!({
                "says": "frame", "shm": name, "width": w, "height": h,
                "columns": place.width.div_ceil(cw), "rows": place.height.div_ceil(ch),
            });
            format!("{line}\n")
        } else if in_tmux() {
            // One placement, replaced in place; its cells are laid out again
            // only when it moves.
            let cells = if moved {
                let (columns, rows) = (place.width / cw, place.height / ch);
                format!(
                    "{clear}{}",
                    placeholder::cells(
                        PLACED,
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
                "\x1b_Ga=T,U=1,t=s,f=32,s={w},v={h},S={},i={PLACED},c={},r={},q=2;{}\x1b\\",
                pixels.len(),
                place.width / cw,
                place.height / ch,
                base64(name.as_bytes()),
            ));
            format!("\x1b[?2026h{send}{cells}\x1b[?2026l")
        } else {
            let clear = if moved { clear.as_str() } else { "" };
            format!(
                "\x1b[?2026h{clear}\x1b[{row};{column}H\
                 \x1b_Ga=T,t=s,f=32,s={w},v={h},S={},i={new},p=1,C=1;{}\x1b\\\
                 \x1b_Ga=d,d=I,i={old},q=2\x1b\\\x1b[?2026l",
                pixels.len(),
                base64(name.as_bytes()),
            )
        };
        // Inside tmux no answer comes: taken as sent.
        state.waiting = !(self.out == Out::Terminal && in_tmux());
        state.taken = !state.waiting;
        let prepared = Instant::now();
        if write(out.as_bytes()).is_err() {
            return;
        }
        if !state.waiting {
            self.stats.shown.fetch_add(1, Relaxed);
            let mut handed = self.handed.lock().unwrap_or_else(|e| e.into_inner());
            handed.push_back(name.clone());
            while handed.len() > 2 {
                if let Some(old) = handed.pop_front() {
                    unlink(&old);
                }
            }
        }
        // The next frame waits for this one, which sets the pace.
        let (state, late) = self
            .answered
            .wait_timeout_while(state, ANSWER, |s| s.waiting)
            .unwrap_or_else(|e| e.into_inner());
        let taken = state.taken;
        drop(state);
        in_flight().0.take();
        if late.timed_out() {
            self.stats.unanswered.fetch_add(1, Relaxed);
        }
        if !taken {
            // Nobody read it, so nobody removed it.
            unlink(&name);
            return;
        }
        if in_tmux() && self.out == Out::Terminal {
            // Removed with the frame after next, read or not.
            in_flight().0.take();
        }
        let us = |d: Duration| d.as_micros() as u64;
        self.stats
            .prepare_us
            .fetch_add(us(prepared - started), Relaxed);
        self.stats
            .terminal_us
            .fetch_add(us(prepared.elapsed()), Relaxed);
        *self.stats.size.lock().unwrap() = format!("{}x{} as {sw}x{sh}", device.0, device.1);
        *self.stats.sizes.lock().unwrap() = (device, place.image);
        if let Some(probe) = &self.probe {
            probe(&screen_pixels, sw, sh);
        }
    }

    pub fn answer(&self, answer: Result<(), String>) {
        match &answer {
            Ok(()) => self.stats.shown.fetch_add(1, Relaxed),
            Err(why) => {
                *self.stats.refusal.lock().unwrap() = why.clone();
                self.stats.refused.fetch_add(1, Relaxed)
            }
        };
        let mut state = self.state();
        state.taken = answer.is_ok();
        state.waiting = false;
        drop(state);
        self.answered.notify_all();
    }

    pub fn mouse_in_pixels(&self, on: bool) {
        self.state().mouse_in_pixels = on;
    }

    /// The device's point at a part of the picture, each from 0 to 1.
    pub fn at(&self, x: f64, y: f64) -> Option<Point> {
        let place = self.state().place;
        let (width, height) = place.device;
        let on = |part: f64, size: u32| ((part * f64::from(size)) as i64).min(i64::from(size) - 1);
        (width > 0 && height > 0).then_some(Point {
            x: on(x, width) as i32,
            y: on(y, height) as i32,
            width: width as u16,
            height: height as u16,
        })
    }

    /// Where the mouse is on the device's screen as it is shown, in parts of
    /// its width and height: what the inspector points at.
    pub fn part(&self, x: i32, y: i32) -> Option<(f64, f64)> {
        let state = self.state();
        let (cw, ch) = state.window.cell();
        let (x, y) = if state.mouse_in_pixels {
            (x, y)
        } else {
            (x * cw as i32 + cw as i32 / 2, y * ch as i32 + ch as i32 / 2)
        };
        state.place.part(x, y)
    }

    /// The device's point under the mouse. `clamp`: a drag that left the
    /// picture goes on at its edge.
    pub fn point(&self, x: i32, y: i32, clamp: bool) -> Option<Point> {
        let state = self.state();
        let (cw, ch) = state.window.cell();
        let (x, y) = if state.mouse_in_pixels {
            (x, y)
        } else {
            // The middle of the cell.
            (x * cw as i32 + cw as i32 / 2, y * ch as i32 + ch as i32 / 2)
        };
        state.place.point(x, y, clamp)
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
    let name = format!("/limview-{}-check", std::process::id());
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
    let outside = tmux(&["display-message", "-p", "#{client_termtype}"]).to_lowercase();
    let draws = ["ghostty", "kitty", "rex", "wezterm"];
    if !draws.iter().any(|name| outside.contains(name)) {
        return Err(format!(
            "tmux runs in {}, which limview cannot draw in from inside tmux. \
             Ghostty, kitty, Rex and WezTerm can",
            if outside.is_empty() {
                "a terminal that did not say which"
            } else {
                &outside
            }
        ));
    }
    Ok(())
}

/// Waits for a key, or for the time to pass.
pub fn wait_for_key(time: Duration) {
    let _ = listen_until(0, time);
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

/// The terminal in raw mode, put back when dropped.
pub struct Raw(libc::termios);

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
        Ok(Self(old))
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        // Discards what the terminal still says, or the shell would read it.
        unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &self.0) };
    }
}

/// The terminal given over to the picture, and given back when dropped.
pub struct View;

impl View {
    pub fn open() -> Self {
        let _ = write(ENTER);
        Self
    }
}

impl Drop for View {
    fn drop(&mut self) {
        let _ = write(picture(CLEAR).as_bytes());
        let _ = write(LEAVE);
    }
}

/// Puts text on this computer's clipboard: through the terminal when this
/// runs over SSH, where the terminal is on the person's computer; with
/// pbcopy on a Mac otherwise. Whether it was put there.
pub fn copy(text: &str) -> bool {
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
    let osc = format!("\x1b]52;c;{}\x07", base64(text.as_bytes()));
    write(picture(&osc).as_bytes()).is_ok()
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

fn base64(bytes: &[u8]) -> String {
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
    fn base64_pads() {
        assert_eq!(base64(b"/a"), "L2E=");
        assert_eq!(base64(b"/ab"), "L2Fi");
        assert_eq!(base64(b"/abc"), "L2FiYw==");
    }
}
