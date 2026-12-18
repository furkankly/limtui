//! The terminal as a screen: each frame goes through shared memory, with the
//! kitty graphics protocol carrying only its name.

use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use libwebrtc::video_frame::{
    BoxVideoFrame, I420Buffer, VideoBuffer, VideoFormatType, native::VideoFrameBufferExt,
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

/// The picture's id inside tmux, where one placement is redrawn in place.
const PLACED: u8 = 77;

/// The other screen, no cursor, every mouse move, in pixels where known.
const ENTER: &[u8] = b"\x1b[?1049h\x1b[?25l\x1b[2J\x1b[?1003h\x1b[?1006h\x1b[?1016h\x1b[?1016$p";
const LEAVE: &[u8] = b"\x1b[?1016l\x1b[?1006l\x1b[?1003l\x1b[?25h\x1b[?1049l";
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

pub struct Screen {
    out: Out,
    /// Which frame the picture is drawn in: none for a host, which draws its own.
    kind: Option<Kind>,
    framer: Mutex<Framer>,
    /// The newest frame at the device's size. Held while one is drawn, so
    /// frames are drawn one at a time.
    kept: Mutex<Option<I420Buffer>>,
    state: Mutex<State>,
    answered: Condvar,
    probe: Option<Probe>,
    pub stats: Stats,
    /// Inside tmux, the frames handed on lately: nobody says when one was
    /// read, so the one before last is removed.
    handed: Mutex<std::collections::VecDeque<String>>,
    /// Where the next picture drawn is saved, as a PNG in its frame.
    capture: Mutex<Option<std::path::PathBuf>>,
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
    device: (u32, u32),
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
        // The terminal may draw the picture larger or smaller than it is.
        let along = |at: i32, from: u32, shown: u32, size: u32| {
            i64::from(at - from as i32) * i64::from(size) / i64::from(shown)
        };
        let x = along(x, self.x, self.width, self.image.0) - i64::from(self.screen.x);
        let y = along(y, self.y, self.height, self.image.1) - i64::from(self.screen.y);
        let (w, h) = (i64::from(self.screen.width), i64::from(self.screen.height));
        let (x, y) = if clamp {
            (x.clamp(0, w - 1), y.clamp(0, h - 1))
        } else if (0..w).contains(&x) && (0..h).contains(&y) {
            (x, y)
        } else {
            return None;
        };
        let (dw, dh) = (i64::from(self.device.0), i64::from(self.device.1));
        Some(Point {
            x: (x * dw / w) as i32,
            y: (y * dh / h) as i32,
            width: dw as u16,
            height: dh as u16,
        })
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
        })
    }

    /// Where the picture goes from now. It is drawn there anew with the
    /// next frame, or by `again`.
    pub fn stage(&self, stage: Option<Stage>) {
        let mut state = self.state();
        state.stage = stage;
        state.place = Place::default();
    }

    /// Saves the next picture drawn, in its frame. `again` draws one.
    pub fn screenshot(&self, path: std::path::PathBuf) {
        *self.capture.lock().unwrap_or_else(|e| e.into_inner()) = Some(path);
    }

    /// A cell's size in pixels, as last drawn.
    pub fn cell_size(&self) -> (u32, u32) {
        self.state().window.cell()
    }

    /// The cell under the mouse.
    pub fn cell(&self, x: i32, y: i32) -> (i32, i32) {
        let state = self.state();
        let (cw, ch) = state.window.cell();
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
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        self.draw(kept.insert(frame.buffer.to_i420()));
    }

    /// The newest frame once more: the room changed, or the host lost it. A
    /// still screen sends no frame of its own.
    pub fn again(&self) {
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(full) = kept.as_mut() {
            self.draw(full);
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

    fn draw(&self, full: &mut I420Buffer) {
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
        let device = (full.width(), full.height());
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
        let (sw, sh) = (place.screen.width as usize, place.screen.height as usize);

        let scaled;
        let small = if device == (place.screen.width, place.screen.height) {
            &*full
        } else {
            scaled = full.scale(sw as i32, sh as i32);
            &scaled
        };
        let mut screen_pixels = vec![0; sw * sh * 4];
        // libyuv names the bytes of a little-endian word: ABGR is R, G, B, A.
        let format = VideoFormatType::ABGR;
        VideoFrameBufferExt::to_argb(
            small,
            format,
            &mut screen_pixels,
            place.screen.width * 4,
            sw as i32,
            sh as i32,
        );
        let pixels = if self.out == Out::Terminal {
            framer.compose(&screen_pixels)
        } else {
            screen_pixels.clone()
        };
        drop(framer);
        let (w, h) = (place.image.0 as usize, place.image.1 as usize);
        let asked = self
            .capture
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(path) = asked.filter(|_| self.out == Out::Terminal) {
            let rgba = image::ExtendedColorType::Rgba8;
            let _ = image::save_buffer(path, &pixels, w as u32, h as u32, rgba);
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
                    placeholder::cells(PLACED, column, row, columns, rows)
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
        let (width, height) = self.state().place.device;
        let on = |part: f64, size: u32| ((part * f64::from(size)) as i32).min(size as i32 - 1);
        (width > 0 && height > 0).then(|| Point {
            x: on(x, width),
            y: on(y, height),
            width: width as u16,
            height: height as u16,
        })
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
    fn base64_pads() {
        assert_eq!(base64(b"/a"), "L2E=");
        assert_eq!(base64(b"/ab"), "L2Fi");
        assert_eq!(base64(b"/abc"), "L2FiYw==");
    }
}
