//! Limrun's console around the picture, as its web page lays it out: a
//! header with the machine's name, its id and buttons, an inspector with its
//! numbers and events, and a footer. Drawn with ratatui, each draw
//! written in one go beside the picture, which is drawn in the stage.
//!
//! Keys all go to the machine, but for the footer's prompt when it is open;
//! the console takes the mouse outside the picture, and on it while
//! inspecting. Panels hide when the terminal is too narrow for them.

use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use ratatui::backend::CrosstermBackend;
use ratatui::buffer::CellDiffOption;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};
use ratatui::{Frame, Terminal, TerminalOptions, Viewport};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;

use crate::api::{Api, Request, Tunnel};
use crate::clipboard::Clipboard;
use crate::control;
use crate::input::{Input, Key};
use crate::inspect::{self, Tree};
use crate::journal::{self, Event, Journal};
use crate::lim::Kind;
use crate::notice;
use crate::screen::{self, Mark, Screen, Stage};
use crate::side::Side;
use crate::split;

// The console's look: a warm light page, white panels, Limrun's orange.
pub(crate) const PAGE: Color = Color::Rgb(0xF5, 0xF4, 0xF0);
pub(crate) const PANEL: Color = Color::Rgb(0xFF, 0xFF, 0xFF);
pub(crate) const STAGE: (u8, u8, u8) = (0xEF, 0xED, 0xE8);
pub(crate) const LINE: Color = Color::Rgb(0xE3, 0xE0, 0xD8);
pub(crate) const TEXT: Color = Color::Rgb(0x1B, 0x1B, 0x1B);
pub(crate) const MUTED: Color = Color::Rgb(0x6E, 0x6B, 0x66);
pub(crate) const FAINT: Color = Color::Rgb(0xA2, 0x9F, 0x98);
pub(crate) const ACCENT: Color = Color::Rgb(0xF0, 0x59, 0x2A);
pub(crate) const RUNNING: Color = Color::Rgb(0x1E, 0x9E, 0x5A);
pub(crate) const WAITING: Color = Color::Rgb(0xC9, 0x8A, 0x12);
pub(crate) const STOPPED: Color = Color::Rgb(0xC0, 0x39, 0x2B);
pub(crate) const SELECTED: Color = Color::Rgb(0xE9, 0xE6, 0xDF);
/// The inspector's chosen element, beside the accent of the one pointed at.
const CHOSEN: (u8, u8, u8) = (0x2F, 0x6F, 0xEB);

const INSPECTOR: u16 = 38;
const HEADER: u16 = 3;
const FOOTER: u16 = 1;
/// From this width the inspector fits beside a picture.
const INSPECTOR_FROM: u16 = 90;
/// Below these there is no console, only the picture.
const SMALLEST: (u16, u16) = (40, 14);
/// The inspector's narrowest, when dragged.
const NARROWEST: u16 = 30;
/// The seconds the Stats tab shows.
const SECONDS: usize = 30;
/// How often the inspector asks for the screen's elements.
const READ_TREE: Duration = Duration::from_millis(1500);
/// How long the footer says what was done.
const FLASH: Duration = Duration::from_secs(4);
const SPARK: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

pub(crate) fn color((r, g, b): (u8, u8, u8)) -> Color {
    Color::Rgb(r, g, b)
}

/// What the machine is called, and whether it has a home button.
#[derive(Clone, Debug)]
pub struct About {
    pub name: &'static str,
    pub id: String,
    pub home: bool,
    /// None is the test screen.
    pub kind: Option<Kind>,
    /// The machine's API, as `lim` told it at the start.
    pub reach: Option<Arc<crate::api::Reach>>,
}

impl About {
    /// None is the test screen.
    pub fn of(kind: Option<Kind>, id: &str) -> Self {
        let (name, home) = match kind {
            Some(Kind::Iphone) => ("iPhone", true),
            Some(Kind::Android) => ("Android device", true),
            Some(Kind::Windows) => ("Windows", false),
            Some(Kind::Macos) => ("macOS", false),
            None => ("Test screen", true),
        };
        Self {
            name,
            id: id.to_owned(),
            home,
            kind,
            reach: None,
        }
    }

    fn phone(&self) -> bool {
        matches!(self.kind, Some(Kind::Iphone | Kind::Android))
    }

    /// What the footer's prompt installs, by the end of a file's name.
    fn installs(&self, path: &Path) -> bool {
        let name = path.to_string_lossy().to_ascii_lowercase();
        let ends: &[&str] = match self.kind {
            Some(Kind::Iphone) => &[".ipa", ".app", ".zip", ".tar.gz"],
            Some(Kind::Android) => &[".apk", ".apks"],
            Some(Kind::Macos) => &[".app", ".dmg", ".pkg", ".zip"],
            Some(Kind::Windows) => &[".exe", ".msi", ".msix", ".appx", ".zip"],
            None => &[],
        };
        ends.iter()
            .any(|end| name.trim_end_matches('/').ends_with(end))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tab {
    Element,
    /// One app's output, as Limrun's Console tab.
    Console,
    Stats,
    Events,
    Network,
    Logs,
    Perf,
    Connect,
}

impl Tab {
    fn name(self) -> &'static str {
        match self {
            Self::Element => "Element",
            Self::Console => "Console",
            Self::Stats => "Stats",
            Self::Events => "Events",
            Self::Network => "Network",
            Self::Logs => "Logs",
            Self::Perf => "Perf",
            Self::Connect => "Connect",
        }
    }
}

/// What can be clicked.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Back,
    Home,
    Recents,
    Rotate,
    Inspect,
    Sound,
    Record,
    Open,
    Screenshot,
    Inspector,
    Close,
    Connect,
    Tab(Tab),
    /// The inspector's edge, dragged to size it.
    Edge,
    /// The Console tab's app, to choose another.
    Pick,
    /// Clears the Console tab's output.
    Clear,
    /// The Perf tab's way back from one app to all.
    AllApps,
    /// A row of the tab shown: an app to watch or measure, or a command to
    /// copy, as `Ui::rows` names it.
    Row(usize),
    /// Something to open on this computer, as `Ui::links` names it.
    Link(usize),
    /// Saves the tab shown to a file.
    Save,
}

/// What a click on a link opens, on this computer.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Opens {
    File(PathBuf),
    /// Shown in its folder: a file with no app to open it.
    Folder(PathBuf),
    Url(String),
}

/// How the console reaches the machine: its control channel, and its
/// signalling socket.
pub struct Wire {
    pub control: UnboundedSender<Vec<u8>>,
    pub asks: UnboundedSender<Value>,
}

/// Where the connection is, as the header says it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Link {
    Connecting,
    Running,
    Reconnecting,
}

/// What the mouse did, for the player.
#[derive(PartialEq, Debug)]
pub enum Chrome {
    /// On the picture: the machine's.
    Picture,
    /// Taken by the console.
    Used,
    Home,
    Quit,
}

/// Where each part is, in cells. With no console all but the picture are
/// empty.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Parts {
    header: Rect,
    stage: Rect,
    /// The stage less a margin: the room the picture is fitted in.
    picture: Rect,
    inspector: Rect,
    footer: Rect,
}

/// `inspector`: its width, or 0 for none.
fn parts(area: Rect, inspector: u16) -> Parts {
    if area.width < SMALLEST.0 || area.height < SMALLEST.1 {
        return Parts {
            stage: area,
            picture: area,
            ..Parts::default()
        };
    }
    let inspect = if inspector > 0 && area.width >= INSPECTOR_FROM {
        inspector.min(area.width / 2)
    } else {
        0
    };
    let [body, footer] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(FOOTER)]).areas(area);
    let [header, below] =
        Layout::vertical([Constraint::Length(HEADER), Constraint::Min(0)]).areas(body);
    let [stage, inspector] =
        Layout::horizontal([Constraint::Min(0), Constraint::Length(inspect)]).areas(below);
    Parts {
        header,
        stage,
        picture: stage.inner(Margin::new(2, 1)),
        inspector,
        footer,
    }
}

/// The picture's shape, and a cell's size in pixels: what a picture fitted
/// in a part of the terminal comes to.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Fit {
    shape: (u32, u32),
    cell: (u32, u32),
}

impl Fit {
    /// The scale of the picture fitted in `room`.
    fn scale(&self, room: Rect) -> f64 {
        let along = |cells: u16, cell: u32, size: u32| {
            f64::from(cells) * f64::from(cell) / f64::from(size.max(1))
        };
        along(room.width, self.cell.0, self.shape.0).min(along(
            room.height,
            self.cell.1,
            self.shape.1,
        ))
    }
}

/// How much of its size the picture may give up for a panel: a tall phone
/// in a narrow pane would rather be large.
const GIVEN_UP: f64 = 0.1;

/// The parts, with the inspector shown as asked or, where not asked, where
/// the picture stays nearly as large beside it.
fn arrange(area: Rect, inspector: Option<bool>, width: u16, fit: Option<Fit>) -> Parts {
    let largest = parts(area, 0).picture;
    let keeps = |p: Parts| {
        fit.is_none_or(|fit| fit.scale(p.picture) >= (1.0 - GIVEN_UP) * fit.scale(largest))
    };
    let inspector = inspector.unwrap_or_else(|| keeps(parts(area, width)));
    parts(area, if inspector { width } else { 0 })
}

/// A second's numbers.
#[derive(Clone, Copy, Default, Debug)]
struct Second {
    fps: f64,
    /// Frames lost on the way or never drawn.
    dropped: u64,
}

struct Ui {
    size: (u16, u16),
    /// Shown or hidden by a click; until then, as there is room.
    inspector: Option<bool>,
    fit: Option<Fit>,
    tab: Tab,
    hover: Option<Hit>,
    /// Whether a picture has been drawn: its cells are the picture's then.
    picturing: bool,
    seconds: VecDeque<Second>,
    /// Whether the machine sends its sound, once its answer says.
    sound_comes: Option<bool>,
    /// How the stream did in the last second, as the link measured it.
    how: Option<Value>,
    /// Frames the stream dropped since the last second was counted.
    dropped_there: u64,
    /// Said in the footer for a while, in place of the hint.
    flash: Option<(String, Instant)>,
    /// Said in the footer till it is done: "Installing Maps.ipa…".
    busy: Option<String>,
    parts: Parts,
    hits: Vec<(Rect, Hit)>,
    inspector_width: u16,
    /// The inspector's edge is being dragged.
    sizing: bool,
    link: Link,
    /// Asks reach the machine: its signalling is open.
    asking: bool,
    /// The pictures shown when the connection was lost: more mean it is back.
    shown_when_lost: Option<u64>,
    /// The device's model, once the machine says it.
    model: Option<String>,
    sound: bool,
    /// On its side, as Android was last turned.
    turned: bool,
    /// An Android being turned.
    turning: bool,
    /// The recording this view started, by its id, and since when.
    recording: Option<(String, Instant)>,
    /// A recording starting or stopping.
    recorder_busy: bool,
    /// The footer's prompt, while open, and what is typed in it.
    prompt: Option<String>,
    inspect: Inspecting,
    /// What each `Hit::Row` of the tab drawn stands for.
    rows: Vec<String>,
    /// What each `Hit::Link` drawn opens.
    links: Vec<Opens>,
    /// What a click on the footer's words opens, while they are said.
    flash_opens: Option<Opens>,
    /// The Console tab's list of apps is open.
    choosing: bool,
    /// How far a list is scrolled.
    scroll: usize,
    /// The Perf tab's app, shown alone.
    measured: Option<String>,
    /// The Connect tab is open.
    connect: bool,
}

#[derive(Default)]
struct Inspecting {
    on: bool,
    tree: Option<Tree>,
    error: Option<String>,
    read_at: Option<Instant>,
    asked_at: Option<Instant>,
    asked: u64,
    /// Where the mouse is on the device's screen, in parts of it.
    pointer: Option<(f64, f64)>,
    hovered: Option<usize>,
    chosen: Option<usize>,
}

impl Inspecting {
    /// The element under the pointer, in the tree read last.
    fn hover(&mut self) {
        self.hovered = match (&self.tree, self.pointer) {
            (Some(tree), Some((x, y))) => tree.at(x * tree.screen.0, y * tree.screen.1),
            _ => None,
        };
    }

    fn marks(&self) -> Vec<Mark> {
        let Some(tree) = &self.tree else {
            return vec![];
        };
        let (w, h) = tree.screen;
        let mark = |i: usize, color, filled| {
            let f = tree.elements.get(i)?.frame;
            Some(Mark {
                left: f.x / w,
                top: f.y / h,
                width: f.width / w,
                height: f.height / h,
                color,
                filled,
            })
        };
        let accent = (0xF0, 0x59, 0x2A);
        let chosen = self.chosen.and_then(|i| mark(i, CHOSEN, false));
        let hovered = self.hovered.and_then(|i| mark(i, accent, true));
        chosen.into_iter().chain(hovered).collect()
    }
}

/// What a draw shows besides the console's own state.
struct Seen {
    events: Vec<Event>,
    /// The device's screen, in its pixels.
    device: (u32, u32),
}

enum Ask {
    Redraw,
    Screenshot,
    /// The inspector's boxes changed.
    Marks,
}

pub struct Console {
    about: About,
    ui: Mutex<Ui>,
    asks: Sender<Ask>,
    /// Set once the view closes: nothing is drawn after.
    stopped: Mutex<bool>,
    wire: Option<Wire>,
    /// What `lim` does for it. None for the test screen.
    side: Option<Arc<Side>>,
    /// What only the machine's API tells. None where Limrun shows none of it.
    api: Option<Arc<Api>>,
    journal: Arc<Journal>,
    /// An iPhone's clipboard, kept in step with this computer's.
    clipboard: OnceLock<Clipboard>,
}

/// What ratatui writes, held and written to the terminal in one go when it
/// flushes, so no picture lands in the middle of it.
pub(crate) struct Held(pub(crate) Vec<u8>);

impl Write for Held {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.0.is_empty() {
            return Ok(());
        }
        let mut out = b"\x1b[?2026h".to_vec();
        out.append(&mut self.0);
        out.extend_from_slice(b"\x1b[?2026l");
        screen::write(&out)
    }
}

type Drawn = Terminal<CrosstermBackend<Held>>;

/// How long a close waits for a recording starting or being saved: `lim`
/// downloads it to save it.
const RECORDING_WAIT: Duration = Duration::from_secs(60);

impl Console {
    /// Draws the console and gives the screen its stage, so the first
    /// picture is drawn there; then keeps it drawn.
    pub fn start(
        screen: Arc<Screen>,
        journal: Arc<Journal>,
        about: About,
        wire: Option<Wire>,
    ) -> Arc<Self> {
        let size = screen::size().unwrap_or((80, 24));
        let (asks, asked) = channel();
        let side = about.kind.map(|kind| Arc::new(Side::new(kind, &about.id)));
        let api = about
            .kind
            .filter(|kind| Api::serves(*kind))
            .map(|_| Api::new(&about.id));
        if let (Some(api), Some(reach)) = (&api, &about.reach) {
            api.seed(reach.clone());
        }
        if let (Some(side), Some(reach)) = (&side, &about.reach) {
            side.reach_with(reach.clone());
        }
        if let (Some(side), Some(api)) = (&side, &api) {
            side.with_api(api.clone());
        }
        let mut console = Self::new(about, size, asks, wire, side, journal.clone());
        // What is done on the device shows from the start, as on Limrun's.
        if let Some(api) = &api {
            api.events(journal.clone());
        }
        console.api = api;
        let console = Arc::new(console);
        if let Some(side) = console.side.clone() {
            let (told, asked) = (console.clone(), side.clone());
            std::thread::spawn(move || {
                if let Some(model) = asked.model() {
                    told.ui().model = Some(model);
                    let _ = told.asks.send(Ask::Redraw);
                }
            });
            // An iPhone says nothing of its clipboard by itself.
            if console.about.kind == Some(Kind::Iphone) {
                let me = Arc::downgrade(&console);
                let clipboard = Clipboard::start(side, move |text| {
                    if let Some(me) = me.upgrade()
                        && screen::copy(text)
                    {
                        me.flash("Copied from the device's clipboard");
                    }
                });
                let _ = console.clipboard.set(clipboard);
            }
        }
        let area = Rect::new(0, 0, size.0, size.1);
        let terminal = Terminal::with_options(
            CrosstermBackend::new(Held(vec![])),
            TerminalOptions {
                viewport: Viewport::Fixed(area),
            },
        );
        let Ok(terminal) = terminal else {
            return console;
        };
        let kept = console.clone();
        std::thread::spawn(move || kept.keep(terminal, asked, &screen, &journal));
        console
    }

    fn new(
        about: About,
        size: (u16, u16),
        asks: Sender<Ask>,
        wire: Option<Wire>,
        side: Option<Arc<Side>>,
        journal: Arc<Journal>,
    ) -> Self {
        let area = Rect::new(0, 0, size.0, size.1);
        Self {
            about,
            wire,
            side,
            api: None,
            journal,
            clipboard: OnceLock::new(),
            ui: Mutex::new(Ui {
                size,
                inspector: None,
                fit: None,
                tab: Tab::Stats,
                hover: None,
                picturing: false,
                seconds: VecDeque::new(),
                sound_comes: None,
                how: None,
                dropped_there: 0,
                flash: None,
                busy: None,
                parts: parts(area, INSPECTOR),
                hits: vec![],
                inspector_width: INSPECTOR,
                sizing: false,
                link: Link::Connecting,
                asking: false,
                shown_when_lost: None,
                model: None,
                sound: false,
                turned: false,
                turning: false,
                recording: None,
                recorder_busy: false,
                prompt: None,
                inspect: Inspecting::default(),
                rows: vec![],
                links: vec![],
                flash_opens: None,
                choosing: false,
                scroll: 0,
                measured: None,
                connect: false,
            }),
            asks,
            stopped: Mutex::new(false),
        }
    }

    fn ui(&self) -> MutexGuard<'_, Ui> {
        self.ui.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Draws nothing more: the view is closing. A recording it started is
    /// saved first, as Record would: a recording left running could not be
    /// stopped by a later view. What became of it, to say.
    pub fn stop(&self) -> Option<String> {
        let saved = self.side.as_ref().and_then(|side| {
            // One starting or saving is waited for, a while: it is never
            // stopped twice, nor left to start after the view is gone.
            let waited = Instant::now();
            while self.ui().recorder_busy {
                if waited.elapsed() > RECORDING_WAIT {
                    return Some(
                        "error: the recording was still starting or saving; it may run on, on the machine"
                            .to_owned(),
                    );
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let (id, _) = self.ui().recording.clone()?;
            self.ui().busy = Some("Saving the recording…".into());
            self.redraw();
            Some(self.save(side, &id).0)
        });
        *self.stopped.lock().unwrap_or_else(|e| e.into_inner()) = true;
        if let Some(side) = &self.side {
            side.stop();
        }
        if let Some(api) = &self.api {
            api.stop();
        }
        saved
    }

    /// Stops this view's recording, and saves it in the saves folder.
    fn save(&self, side: &Side, id: &str) -> (String, Option<PathBuf>) {
        let name = format!("limview-{}-{}.mp4", self.about.id, journal::stamp());
        let path = place(&name);
        let file = path.to_string_lossy();
        // Its own, by id: never a recording an agent started on the machine.
        match side.run(&["record", "stop", id, "-o", file.as_ref()]) {
            Ok(_) => {
                self.ui().recording = None;
                (format!("Recording saved: {}", homely(&path)), Some(path))
            }
            Err(e) => (format!("error: could not save the recording: {e}"), None),
        }
    }

    fn redraw(&self) {
        let _ = self.asks.send(Ask::Redraw);
    }

    /// Says something in the footer for a while, and in the events.
    fn flash(&self, said: &str) {
        let mut chars = said.chars();
        let first = chars.next().map(|c| c.to_lowercase().to_string());
        self.journal
            .note(&(first.unwrap_or_default() + chars.as_str()));
        let mut ui = self.ui();
        ui.flash = Some((said.to_owned(), Instant::now()));
        ui.flash_opens = None;
        drop(ui);
        self.redraw();
    }

    /// Says something that a click on it opens.
    fn flash_to(&self, said: &str, opens: Opens) {
        self.flash(said);
        self.ui().flash_opens = Some(opens);
    }

    fn control(&self, message: Vec<u8>) {
        if let Some(wire) = &self.wire {
            let _ = wire.control.send(message);
        }
    }

    fn ask(&self, message: Value) {
        if let Some(wire) = &self.wire {
            let _ = wire.asks.send(message);
        }
    }

    /// Where the connection is.
    pub fn link(&self, link: Link) {
        let mut ui = self.ui();
        if link == Link::Reconnecting {
            // Nothing is measured till it is back.
            (ui.asking, ui.how) = (false, None);
        }
        if ui.link != link {
            ui.link = link;
            ui.shown_when_lost = None;
            drop(ui);
            self.redraw();
        }
    }

    /// What the machine says besides the connection's own.
    pub fn heard(self: &Arc<Self>, message: &Value) {
        if message["type"] == crate::link::ASKING {
            self.ui().asking = message["open"] == true;
            return;
        }
        if message["type"] == crate::peer::HOW {
            let mut ui = self.ui();
            ui.dropped_there += message["dropped"].as_u64().unwrap_or(0);
            ui.how = Some(message.clone());
            return;
        }
        if message["type"] == crate::link::SOUND {
            let mut ui = self.ui();
            ui.sound_comes = message["comes"].as_bool();
            // No Sound to click where none comes.
            if ui.sound_comes == Some(false) {
                ui.sound = false;
            }
            drop(ui);
            self.redraw();
            return;
        }
        if message["type"] == crate::link::SAID {
            self.flash(message["text"].as_str().unwrap_or_default());
            return;
        }
        if let Some(answer) = inspect::answer(message) {
            let mut ui = self.ui();
            let inspect = &mut ui.inspect;
            if !inspect.on {
                return;
            }
            match answer {
                Ok(tree) => {
                    // The same element chosen, where it still is.
                    let chosen = inspect
                        .chosen
                        .and_then(|i| inspect.tree.as_ref()?.elements.get(i).cloned());
                    inspect.chosen = chosen.and_then(|c| {
                        tree.elements
                            .iter()
                            .position(|e| e.frame == c.frame && e.label == c.label)
                    });
                    (inspect.tree, inspect.error) = (Some(tree), None);
                    inspect.read_at = Some(Instant::now());
                    inspect.hover();
                }
                Err(why) => inspect.error = Some(why),
            }
            drop(ui);
            let _ = self.asks.send(Ask::Marks);
            return;
        }
        if message["type"] == "clipboardChanged"
            && let Some(text) = message["text"].as_str()
            && screen::copy(text)
        {
            self.flash("Copied from the device's clipboard");
        }
    }

    /// Keys, while the footer's prompt is open: whether it took them.
    pub fn key(self: &Arc<Self>, input: &Input) -> bool {
        let mut ui = self.ui();
        let Some(prompt) = ui.prompt.as_mut() else {
            return false;
        };
        match input {
            Input::Text(text) => prompt.push_str(text),
            Input::Paste(text) => prompt.push_str(text.lines().next().unwrap_or("")),
            Input::Key(Key::Backspace) => {
                prompt.pop();
            }
            Input::Control('u') => prompt.clear(),
            Input::Key(Key::Escape) => ui.prompt = None,
            Input::Key(Key::Enter) => {
                let said = ui.prompt.take().unwrap_or_default();
                drop(ui);
                self.open(&said);
                self.redraw();
                return true;
            }
            _ => {}
        }
        drop(ui);
        self.redraw();
        true
    }

    /// Something pasted: taken when the prompt is open, or when it is a
    /// file this machine installs, dropped on the terminal. What is left is
    /// the machine's, to type; an iPhone's clipboard gets it too.
    pub fn paste(self: &Arc<Self>, text: &str) -> Option<String> {
        if self.ui().prompt.is_some() {
            self.key(&Input::Paste(text.to_owned()));
            return None;
        }
        match dropped(text).filter(|p| p.exists()) {
            Some(path) if self.about.installs(&path) => {
                self.install(path);
                None
            }
            _ => {
                if let Some(clipboard) = self.clipboard.get() {
                    clipboard.paste(text);
                }
                Some(text.to_owned())
            }
        }
    }

    /// The terminal's window lost the front: what was copied on an iPhone
    /// since is copied here too, to be pasted elsewhere. An iPhone says
    /// nothing of its clipboard by itself.
    pub fn left(self: &Arc<Self>) {
        if let Some(clipboard) = self.clipboard.get() {
            clipboard.left();
        }
    }

    /// What the prompt was given: a file to install, or a web address.
    fn open(self: &Arc<Self>, said: &str) {
        let said = said.trim();
        if said.is_empty() {
            return;
        }
        if let Some(path) = dropped(said).filter(|p| p.exists()) {
            if self.about.installs(&path) {
                self.install(path);
            } else {
                self.flash(&format!("{} is no app for this machine", path.display()));
            }
            return;
        }
        if said.contains(char::is_whitespace) || !said.contains(['.', ':']) {
            self.flash(&format!("Neither a file here nor a web address: {said}"));
            return;
        }
        let url = if said.contains("://") {
            said.to_owned()
        } else {
            format!("https://{said}")
        };
        if self.about.phone() {
            if !self.ui().asking {
                self.flash(&format!(
                    "error: could not open {url}: the machine cannot be asked now"
                ));
                return;
            }
            self.ask(json!({ "type": "openUrl", "url": url }));
            self.flash(&format!("Opened {url}"));
            return;
        }
        let Some(side) = self.side.clone() else {
            return;
        };
        self.ui().busy = Some(format!("Opening {url}…"));
        self.redraw();
        let me = self.clone();
        std::thread::spawn(move || {
            let said = match side.open_on_desktop(&url) {
                Ok(()) => format!("Opened {url}"),
                Err(e) => format!("error: could not open {url}: {e}"),
            };
            me.done(&said);
        });
    }

    fn install(self: &Arc<Self>, path: PathBuf) {
        let Some(side) = self.side.clone() else {
            return;
        };
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        self.ui().busy = Some(format!("Installing {name}…"));
        self.journal.note(&format!("installing {}", path.display()));
        self.redraw();
        let me = self.clone();
        std::thread::spawn(move || {
            let file = path.to_string_lossy();
            let said = match side.run(&["install", file.as_ref()]) {
                Ok(_) => format!("Installed {name}"),
                Err(e) => format!("error: could not install {name}: {e}"),
            };
            me.done(&said);
        });
    }

    fn record(self: &Arc<Self>) {
        let Some(side) = self.side.clone() else {
            return;
        };
        let mut ui = self.ui();
        if ui.recorder_busy {
            return;
        }
        ui.recorder_busy = true;
        let started = ui.recording.clone();
        ui.busy = Some(
            if started.is_some() {
                "Saving the recording…"
            } else {
                "Starting a recording…"
            }
            .to_owned(),
        );
        drop(ui);
        self.redraw();
        let me = self.clone();
        std::thread::spawn(move || {
            let said = match started {
                Some((id, _)) => {
                    let (said, saved) = me.save(&side, &id);
                    me.ui().recorder_busy = false;
                    me.ui().busy = None;
                    // Opened at once, as a screenshot is: it was asked for.
                    match saved {
                        Some(path) => {
                            let said = match show(&path) {
                                Ok(()) => said,
                                Err(e) => format!("error: {said}, but could not open it: {e}"),
                            };
                            me.flash_to(&said, Opens::File(path));
                        }
                        None => me.flash(&said),
                    }
                    return;
                }
                None => {
                    // Named, so it is this view's to stop.
                    let id = format!("limview-{}-{}", std::process::id(), journal::stamp());
                    match side.run(&["record", "start", id.as_str()]) {
                        Ok(_) => {
                            me.ui().recording = Some((id, Instant::now()));
                            "Recording".to_owned()
                        }
                        Err(e) => format!("error: could not start a recording: {e}"),
                    }
                }
            };
            me.ui().recorder_busy = false;
            me.done(&said);
        });
    }

    /// The end of what a thread did: said in the footer.
    fn done(&self, said: &str) {
        self.ui().busy = None;
        self.flash(said);
    }

    /// An iPhone turns a quarter at a time, by Limrun's message; Android,
    /// which closes its picture's control channel at that message, by its
    /// own setting, upright or on its side.
    fn rotate(self: &Arc<Self>, sideways: bool) {
        if self.about.kind != Some(Kind::Android) {
            self.control(control::rotate());
            self.journal.note("turned the device");
            return;
        }
        let Some(side) = self.side.clone() else {
            return;
        };
        // One turn at a time: clicks while one is asked are let go.
        if std::mem::replace(&mut self.ui().turning, true) {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let turn = if sideways { "1" } else { "0" };
            let done = side.shell(&format!(
                "settings put system accelerometer_rotation 0 && settings put system user_rotation {turn}"
            ));
            let mut ui = me.ui();
            ui.turning = false;
            if done.is_ok() {
                ui.turned = sideways;
            }
            drop(ui);
            match done {
                Ok(_) => me.journal.note("turned the device"),
                Err(e) => me.flash(&format!("error: could not turn it: {e}")),
            }
        });
    }

    fn sound(self: &Arc<Self>) {
        let mut ui = self.ui();
        if !ui.asking {
            drop(ui);
            self.flash("error: the machine's sound cannot be asked for now");
            return;
        }
        ui.sound = !ui.sound;
        let on = ui.sound;
        drop(ui);
        self.ask(json!({ "type": "speakerAudio", "enabled": on }));
        self.flash(if on {
            "Sound on, through this computer's speakers"
        } else {
            "Sound off"
        });
    }

    fn inspect(self: &Arc<Self>) {
        let mut ui = self.ui();
        let on = !ui.inspect.on;
        ui.inspect = Inspecting {
            on,
            ..Inspecting::default()
        };
        ui.tab = if on { Tab::Element } else { Tab::Stats };
        // Shown, even where it was left out for room.
        if on && ui.parts.inspector.width == 0 {
            ui.inspector = Some(true);
        }
        drop(ui);
        let _ = self.asks.send(Ask::Marks);
        self.redraw();
    }

    /// The mouse at a cell, and where it is on the device's screen, in parts
    /// of it. `dragging`: a button went down on the picture, and the machine
    /// has the mouse till it comes up.
    pub fn mouse(
        self: &Arc<Self>,
        code: u16,
        (column, row): (i32, i32),
        released: bool,
        dragging: bool,
        part: Option<(f64, f64)>,
    ) -> Chrome {
        if dragging {
            return Chrome::Picture;
        }
        let inside = |r: &Rect| {
            (i32::from(r.x)..i32::from(r.right())).contains(&column)
                && (i32::from(r.y)..i32::from(r.bottom())).contains(&row)
        };
        // The left button going down; not a move, nor the wheel.
        let pressed = code & (32 | 64) == 0 && code & 3 == 0 && !released;
        let mut ui = self.ui();
        if ui.sizing {
            if released {
                ui.sizing = false;
            } else {
                let right = i32::from(ui.size.0);
                // A terminal made narrow mid-drag leaves no room to widen.
                let narrowest = i32::from(NARROWEST);
                let wide = (right - column).clamp(narrowest, (right / 2).max(narrowest));
                ui.inspector_width = wide as u16;
            }
            drop(ui);
            self.redraw();
            return Chrome::Used;
        }
        let on_picture = inside(&ui.parts.picture);
        let hit = if on_picture {
            None
        } else {
            ui.hits.iter().find(|(r, _)| inside(r)).map(|(_, hit)| *hit)
        };
        if ui.hover != hit {
            ui.hover = hit;
            let _ = self.asks.send(Ask::Redraw);
        }
        if on_picture && ui.inspect.on {
            // Pointing at elements, not using the device.
            let inspect = &mut ui.inspect;
            inspect.pointer = part;
            let before = (inspect.hovered, inspect.chosen);
            inspect.hover();
            if pressed {
                inspect.chosen = inspect.hovered;
                ui.tab = Tab::Element;
            }
            if before != (ui.inspect.hovered, ui.inspect.chosen) {
                let _ = self.asks.send(Ask::Marks);
                let _ = self.asks.send(Ask::Redraw);
            }
            return Chrome::Used;
        }
        if on_picture {
            return Chrome::Picture;
        }
        // The wheel scrolls a list in the inspector.
        if code & 64 != 0 && !released && inside(&ui.parts.inspector) {
            ui.scroll = if code & 1 == 0 {
                ui.scroll.saturating_sub(3)
            } else {
                ui.scroll + 3
            };
            drop(ui);
            self.redraw();
            return Chrome::Used;
        }
        if !pressed {
            return Chrome::Used;
        }
        match hit {
            Some(Hit::Home) => return Chrome::Home,
            Some(Hit::Close) => return Chrome::Quit,
            Some(Hit::Screenshot) => {
                let _ = self.asks.send(Ask::Screenshot);
                return Chrome::Used;
            }
            Some(Hit::Inspector) => ui.inspector = Some(ui.parts.inspector.width == 0),
            Some(Hit::Tab(tab)) => {
                if ui.tab != tab {
                    (ui.scroll, ui.choosing) = (0, false);
                }
                ui.tab = tab;
                self.opened(tab);
            }
            Some(Hit::Connect) => {
                ui.connect = !ui.connect;
                if ui.connect {
                    ui.tab = Tab::Connect;
                    // Shown, as Limrun's dialog is.
                    if ui.parts.inspector.width == 0 && ui.size.0 >= INSPECTOR_FROM {
                        ui.inspector = Some(true);
                    }
                } else if ui.tab == Tab::Connect {
                    ui.tab = Tab::Stats;
                }
            }
            Some(Hit::Pick) => {
                (ui.choosing, ui.scroll) = (!ui.choosing, 0);
            }
            Some(Hit::Clear) => {
                if let Some(side) = &self.side {
                    side.clear_output();
                }
            }
            Some(Hit::AllApps) => ui.measured = None,
            Some(Hit::Link(n)) => {
                let Some(opens) = ui.links.get(n).cloned() else {
                    return Chrome::Used;
                };
                drop(ui);
                if let Err(e) = open_here(&opens) {
                    self.flash(&format!("error: could not open it: {e}"));
                }
                return Chrome::Used;
            }
            Some(Hit::Save) => {
                let tab = ui.tab;
                drop(ui);
                self.save_tab(tab);
                return Chrome::Used;
            }
            Some(Hit::Row(n)) => {
                let Some(row) = ui.rows.get(n).cloned() else {
                    return Chrome::Used;
                };
                match ui.tab {
                    Tab::Console => {
                        if let Some(side) = &self.side {
                            side.watch(&row);
                        }
                        (ui.choosing, ui.scroll) = (false, 0);
                    }
                    Tab::Perf => (ui.measured, ui.scroll) = (Some(row), 0),
                    _ => {
                        drop(ui);
                        if screen::copy(&row) {
                            self.flash("Copied the command");
                        } else {
                            self.flash("error: could not copy the command");
                        }
                        return Chrome::Used;
                    }
                }
            }
            Some(Hit::Edge) => ui.sizing = true,
            Some(Hit::Open) => {
                ui.prompt = if ui.prompt.is_some() {
                    None
                } else {
                    Some(String::new())
                };
            }
            Some(Hit::Back) => {
                drop(ui);
                for m in control::key(4) {
                    self.control(m);
                }
                return Chrome::Used;
            }
            Some(Hit::Recents) => {
                drop(ui);
                for m in control::key(187) {
                    self.control(m);
                }
                return Chrome::Used;
            }
            Some(Hit::Rotate) => {
                let sideways = !ui.turned;
                drop(ui);
                self.rotate(sideways);
                return Chrome::Used;
            }
            Some(Hit::Inspect) => {
                drop(ui);
                self.inspect();
                return Chrome::Used;
            }
            Some(Hit::Sound) => {
                drop(ui);
                self.sound();
                return Chrome::Used;
            }
            Some(Hit::Record) => {
                drop(ui);
                self.record();
                return Chrome::Used;
            }
            None => return Chrome::Used,
        }
        let _ = self.asks.send(Ask::Redraw);
        Chrome::Used
    }

    /// Tells of an app that crashed, by a notification: the device's log is
    /// read for it from the start.
    /// Called with the view's state held: it takes no lock of its own.
    fn crashes(&self, on: &str, journal: &Journal) {
        let Some(side) = self.side.as_ref().filter(|s| s.watches_crashes()) else {
            return;
        };
        // Started, and started again a while after it ends.
        side.logs();
        for app in side.crashes() {
            notice::notify("App crashed", &format!("{app} crashed on the {on}"));
            journal.note(&format!("error: {app} crashed"));
        }
    }

    /// Saves the tab shown to the saves folder: an app's output or the
    /// device's log, written on as it comes and followed in a split where
    /// the terminal makes one; the requests as a HAR file.
    fn save_tab(self: &Arc<Self>, tab: Tab) {
        let here = saves();
        let stamp = journal::stamp();
        let (Some(side), id) = (&self.side, &self.about.id) else {
            return;
        };
        let (path, saved, what) = match tab {
            Tab::Console => {
                let (Some(app), _, _) = side.output(0) else {
                    self.flash("error: watch an app first");
                    return;
                };
                let path = here.join(format!("limview-{app}-{stamp}.log"));
                (
                    path.clone(),
                    side.save_output(&path),
                    format!("{app}'s output"),
                )
            }
            Tab::Logs => {
                let path = here.join(format!("limview-{id}-log-{stamp}.log"));
                (
                    path.clone(),
                    side.save_logs(&path),
                    "the device's log".to_owned(),
                )
            }
            Tab::Network => {
                let Some(api) = &self.api else {
                    return;
                };
                let path = here.join(format!("limview-{id}-{stamp}.har"));
                let count = api.requests().1.len();
                let saved = std::fs::write(&path, api.har());
                let said = match saved {
                    Ok(()) => format!("Saved {count} requests as HAR: {}", homely(&path)),
                    Err(e) => format!("error: could not save the requests: {e}"),
                };
                self.flash_to(&said, Opens::Folder(path));
                return;
            }
            _ => return,
        };
        if let Err(e) = saved {
            self.flash(&format!("error: could not save {what}: {e}"));
            return;
        }
        // Followed beside, where it can be searched and scrolled.
        let terminal = split::detect(&|name: &str| std::env::var(name).ok());
        let program = [
            "less".to_owned(),
            "+F".to_owned(),
            path.to_string_lossy().into(),
        ];
        let cwd = here.to_string_lossy();
        let followed = terminal
            .ok()
            .is_some_and(|t| t.open(split::Direction::Down, 40, &cwd, &program).is_ok());
        let said = if followed {
            format!("Saving {what}, followed below: {}", homely(&path))
        } else {
            format!("Saving {what}: {}", homely(&path))
        };
        self.flash_to(&said, Opens::File(path));
    }

    /// Starts what a tab shows, as it opens.
    fn opened(self: &Arc<Self>, tab: Tab) {
        if let Some(side) = &self.side {
            match tab {
                Tab::Logs => side.logs(),
                Tab::Perf => side.perf(),
                Tab::Console => drop(side.installed()),
                _ => {}
            }
        }
        if let (Tab::Network, Some(api)) = (tab, &self.api) {
            api.network();
        }
    }

    /// Draws when asked, each second, and when the terminal's size changes.
    fn keep(&self, mut terminal: Drawn, asked: Receiver<Ask>, screen: &Screen, journal: &Journal) {
        let stats = &screen.stats;
        let count = || {
            [
                stats.shown.load(Relaxed),
                stats.refused.load(Relaxed) + stats.unanswered.load(Relaxed),
            ]
        };
        let (mut last, mut then) = (count(), Instant::now());
        let mut placed = None;
        let mut first = true;
        let mut streamed = Instant::now();
        loop {
            let ask = match asked.recv_timeout(Duration::from_millis(100)) {
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => None,
                Ok(ask) => Some(ask),
            };
            let mut redraw = first || matches!(ask, Some(Ask::Redraw));
            first = false;
            // Drawn anew after: a full clear takes the picture away too.
            let mut again = false;
            let mut ui = self.ui();
            if let Some(size) = screen::size().filter(|s| *s != ui.size) {
                ui.size = size;
                let _ = terminal.resize(Rect::new(0, 0, size.0, size.1));
                (redraw, again) = (true, true);
            }
            if ui
                .flash
                .as_ref()
                .is_some_and(|(_, at)| at.elapsed() > FLASH)
            {
                (ui.flash, redraw) = (None, true);
            }
            if then.elapsed() >= Duration::from_secs(1) {
                let on = ui.model.clone().unwrap_or(self.about.name.to_owned());
                self.crashes(&on, journal);
                let now = count();
                let by = |i: usize| now[i] - last[i];
                if ui.seconds.len() == SECONDS {
                    ui.seconds.pop_front();
                }
                let there = std::mem::take(&mut ui.dropped_there);
                ui.seconds.push_back(Second {
                    fps: by(0) as f64 / then.elapsed().as_secs_f64(),
                    dropped: by(1) + there,
                });
                (last, then, redraw) = (now, Instant::now(), true);
            }
            if ui.link == Link::Reconnecting {
                let shown = stats.shown.load(Relaxed);
                match ui.shown_when_lost {
                    None => ui.shown_when_lost = Some(shown),
                    // A picture of the new connection's: a still screen
                    // sends one, when asked.
                    Some(then) if shown > then => {
                        (ui.link, ui.shown_when_lost, redraw) = (Link::Running, None, true);
                        journal.note("connected again");
                        // A new connection starts muted.
                        if ui.sound {
                            self.ask(json!({ "type": "speakerAudio", "enabled": true }));
                        }
                    }
                    Some(_) => {}
                }
            }
            if !ui.picturing && stats.shown.load(Relaxed) > 0 {
                // What the stage said goes, under the picture.
                (ui.picturing, redraw, again) = (true, true, true);
                journal.note("connected");
            }
            let (_, picture) = *stats.sizes.lock().unwrap_or_else(|e| e.into_inner());
            let fit = (picture.0 > 0).then(|| Fit {
                shape: picture,
                cell: screen.cell_size(),
            });
            if fit != ui.fit {
                (ui.fit, redraw) = (fit, true);
            }
            let area = Rect::new(0, 0, ui.size.0, ui.size.1);
            ui.parts = arrange(area, ui.inspector, ui.inspector_width, ui.fit);
            let reading = ui.inspect.on
                && ui.asking
                && ui
                    .inspect
                    .asked_at
                    .is_none_or(|at| at.elapsed() > READ_TREE);
            if reading {
                ui.inspect.asked += 1;
                ui.inspect.asked_at = Some(Instant::now());
                let iphone = self.about.kind == Some(Kind::Iphone);
                self.ask(inspect::ask(iphone, ui.inspect.asked));
            }
            // What streams in shows as it comes.
            if matches!(
                ui.tab,
                Tab::Logs | Tab::Perf | Tab::Console | Tab::Network | Tab::Events | Tab::Connect
            ) && streamed.elapsed() > Duration::from_millis(400)
            {
                (redraw, streamed) = (true, Instant::now());
            }
            if placed != Some(ui.parts.picture) {
                placed = Some(ui.parts.picture);
                let p = ui.parts.picture;
                screen.stage(Some(Stage {
                    column: p.x,
                    row: p.y,
                    columns: p.width,
                    rows: p.height,
                    background: STAGE,
                }));
                again = true;
            }
            if redraw || again {
                let seen = Seen {
                    events: journal.last(area.height.into()),
                    device: stats.sizes.lock().unwrap_or_else(|e| e.into_inner()).0,
                };
                let stopped = self.stopped.lock().unwrap_or_else(|e| e.into_inner());
                if *stopped {
                    return;
                }
                let mut drawing = Drawing::default();
                let side = self.side.as_deref();
                let api = self.api.as_ref();
                let _ = terminal.draw(|f| drawing = draw(f, &self.about, &ui, &seen, side, api));
                (ui.hits, ui.rows, ui.links) = (drawing.hits, drawing.rows, drawing.links);
            }
            let marks = matches!(ask, Some(Ask::Marks)).then(|| ui.inspect.marks());
            drop(ui);
            if let Some(marks) = marks {
                screen.marks(marks);
                again = true;
            }
            if again {
                screen.again();
            }
            if let Some(Ask::Screenshot) = ask {
                let name = format!("limview-{}-{}.png", self.about.id, journal::stamp());
                let path = place(&name);
                let saved = screen.screenshot(path.clone());
                // Saved, and opened at once, as the person asked for it.
                let said = match &saved {
                    Ok(true) => {
                        journal.note(&format!("screenshot saved: {}", homely(&path)));
                        match show(&path) {
                            Ok(()) => format!("Screenshot saved: {}", homely(&path)),
                            Err(e) => {
                                format!(
                                    "error: saved {}, but could not open it: {e}",
                                    homely(&path)
                                )
                            }
                        }
                    }
                    Ok(false) => {
                        journal.note("error: no picture to save yet");
                        "No picture to save yet".to_owned()
                    }
                    Err(e) => {
                        let said = format!("error: could not save the screenshot: {e}");
                        journal.note(&said);
                        said
                    }
                };
                let mut ui = self.ui();
                ui.flash = Some((said, Instant::now()));
                // Its path opens it again, with a click.
                ui.flash_opens = matches!(saved, Ok(true)).then(|| Opens::File(path.clone()));
                drop(ui);
                let _ = self.asks.send(Ask::Redraw);
            }
        }
    }
}

/// Opens a file as a double click on it would, in the app that shows it.
fn show(path: &Path) -> std::io::Result<()> {
    open_here(&Opens::File(path.to_owned()))
}

/// Opens a file, a folder or a web address on this computer.
pub(crate) fn open_here(opens: &Opens) -> std::io::Result<()> {
    // Only a web page: an address the machine or a log gave is never an app
    // or a script opened here.
    if let Opens::Url(url) = opens {
        let lower = url.to_ascii_lowercase();
        if !(lower.starts_with("https://") || lower.starts_with("http://")) {
            return Err(std::io::Error::other("only a web address opens here"));
        }
    }
    let mut opener = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(windows) {
        // Not `cmd /C start`, which would read `&` in a path or address as
        // another command.
        let mut start = std::process::Command::new("rundll32");
        start.arg("url.dll,FileProtocolHandler");
        start
    } else {
        std::process::Command::new("xdg-open")
    };
    match opens {
        Opens::File(path) => drop(opener.arg(path)),
        Opens::Url(url) => drop(opener.arg(url)),
        // In its folder, chosen there where the system can.
        Opens::Folder(path) if cfg!(target_os = "macos") => drop(opener.arg("-R").arg(path)),
        Opens::Folder(path) => drop(opener.arg(path.parent().unwrap_or(Path::new(".")))),
    }
    let mut child = opener
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    // Waited for apart, so it leaves no zombie and the console waits for nothing.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Where the files limview saves go, made when first needed:
/// `~/Downloads/limview`, or `LIMVIEW_SAVES` where it is set.
pub(crate) fn saves() -> PathBuf {
    let folder = std::env::var_os("LIMVIEW_SAVES")
        .filter(|f| !f.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
            Some(PathBuf::from(home).join("Downloads").join("limview"))
        })
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    // Should it not be made, saving there says why.
    let _ = std::fs::create_dir_all(&folder);
    folder
}

/// Where a file limview saves goes: a screenshot, a recording, a log.
pub(crate) fn place(name: &str) -> PathBuf {
    saves().join(name)
}

/// A path as people write it: the home folder as ~.
pub(crate) fn homely(path: &Path) -> String {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    match home
        .as_deref()
        .and_then(|home| path.strip_prefix(home).ok())
    {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// Draws it all, and says where what can be clicked is.
fn draw(
    f: &mut Frame,
    about: &About,
    ui: &Ui,
    seen: &Seen,
    side: Option<&Side>,
    api: Option<&Arc<Api>>,
) -> Drawing {
    let p = ui.parts;
    let mut drawn = Drawing::default();
    let fg = |c: Color| Style::new().fg(c);
    if p.header.height > 0 {
        f.render_widget(Block::new().style(Style::new().bg(PAGE)), f.area());
        header(f, about, ui, &mut drawn.hits);
        f.render_widget(Block::new().style(Style::new().bg(color(STAGE))), p.stage);
        if p.inspector.width > 0 {
            inspector(f, about, ui, seen, (side, api), &mut drawn);
        }
        footer(f, ui, p.footer, &mut drawn);
    }
    if ui.picturing {
        // The picture's cells are its own: never written over.
        let buffer = f.buffer_mut();
        for y in p.picture.top()..p.picture.bottom() {
            for x in p.picture.left()..p.picture.right() {
                buffer[(x, y)].set_diff_option(CellDiffOption::Skip);
            }
        }
    } else if p.picture.height > 0 {
        let middle = Rect {
            y: p.picture.y + p.picture.height / 2,
            height: 1,
            ..p.picture
        };
        let waiting = format!("Connecting to {}…", about.id);
        f.render_widget(Line::styled(waiting, fg(MUTED)).centered(), middle);
    }
    drawn
}

/// What was drawn that can be clicked on.
#[derive(Default)]
struct Drawing {
    hits: Vec<(Rect, Hit)>,
    rows: Vec<String>,
    links: Vec<Opens>,
}

impl Drawing {
    /// A row that stands for `what` when clicked.
    fn row(&mut self, at: Rect, what: String) {
        self.hits.push((at, Hit::Row(self.rows.len())));
        self.rows.push(what);
    }

    /// Something a click opens on this computer.
    fn link(&mut self, at: Rect, opens: Opens) {
        self.hits.push((at, Hit::Link(self.links.len())));
        self.links.push(opens);
    }
}

fn footer(f: &mut Frame, ui: &Ui, area: Rect, drawn: &mut Drawing) {
    let fg = |c: Color| Style::new().fg(c);
    f.render_widget(Block::new().style(Style::new().bg(PANEL)), area);
    if let Some(typed) = &ui.prompt {
        let line = Line::from(vec![
            Span::styled(" Open › ", fg(ACCENT).add_modifier(Modifier::BOLD)),
            Span::styled(typed.as_str(), fg(TEXT)),
            Span::styled("▏", fg(ACCENT)),
        ]);
        f.render_widget(line, area);
        let hint = "a web address, or an app's path · Enter · Esc ";
        if area.width as usize > typed.chars().count() + 12 + hint.len() {
            f.render_widget(Line::styled(hint, fg(FAINT)).right_aligned(), area);
        }
        return;
    }
    let hint = if area.width > 80 {
        " Click the screen to use it · keys go to the machine · Ctrl+Q closes"
    } else {
        " Keys go to the machine · Ctrl+Q closes"
    };
    // What is said keeps its end, where a path's name is.
    let room = usize::from(area.width).saturating_sub(2);
    let fitted = |said: &str| {
        let n = said.chars().count();
        if n <= room {
            format!(" {said}")
        } else {
            format!(" …{}", said.chars().skip(n + 1 - room).collect::<String>())
        }
    };
    let said = match (&ui.flash, &ui.busy) {
        (Some((said, _)), _) => match said.strip_prefix("error: ") {
            Some(error) => Span::styled(fitted(error), fg(STOPPED)),
            None if ui.flash_opens.is_some() => {
                // A link: what it says opens with a click.
                let text = fitted(said);
                let width = (Line::raw(text.as_str()).width() as u16).min(area.width);
                let opens = ui.flash_opens.clone().unwrap_or(Opens::Url(String::new()));
                drawn.link(Rect { width, ..area }, opens);
                Span::styled(text, fg(ACCENT).add_modifier(Modifier::UNDERLINED))
            }
            None => Span::styled(fitted(said), fg(ACCENT)),
        },
        (None, Some(busy)) => Span::styled(format!(" {busy}"), fg(WAITING)),
        (None, None) => Span::styled(hint, fg(MUTED)),
    };
    f.render_widget(Paragraph::new(said), area);
}

fn buttons(about: &About, ui: &Ui) -> Vec<(Hit, &'static str, String, bool, u8)> {
    let mut all = vec![];
    let mut add =
        |hit, glyph, name: &str, on, keep| all.push((hit, glyph, name.to_owned(), on, keep));
    let phone = about.phone();
    if about.kind == Some(Kind::Android) {
        add(Hit::Back, "◁", "Back", false, 7);
    }
    if about.home {
        add(Hit::Home, "⌂", "Home", false, 9);
    }
    if about.kind == Some(Kind::Android) {
        add(Hit::Recents, "▢", "Recents", false, 5);
    }
    if phone {
        add(Hit::Rotate, "⟳", "Rotate", false, 4);
        add(Hit::Inspect, "⌖", "Inspect", ui.inspect.on, 3);
    }
    if about.kind.is_some() && ui.sound_comes != Some(false) {
        add(Hit::Sound, "♪", "Sound", ui.sound, 3);
    }
    if about.kind.is_some() {
        let recording = ui.recording.as_ref().map(|(_, at)| {
            let s = at.elapsed().as_secs();
            format!("{}:{:02}", s / 60, s % 60)
        });
        match recording {
            Some(time) => add(Hit::Record, "■", &time, true, 6),
            None => add(Hit::Record, "●", "Record", false, 2),
        }
        add(Hit::Open, "⇪", "Open", ui.prompt.is_some(), 2);
    }
    add(Hit::Screenshot, "◉", "Screenshot", false, 8);
    if about.kind.is_some_and(Api::serves) {
        add(Hit::Connect, "⌁", "Connect", ui.connect, 2);
    }
    if ui.size.0 >= INSPECTOR_FROM {
        add(
            Hit::Inspector,
            "▣",
            "Inspector",
            ui.parts.inspector.width > 0,
            1,
        );
    }
    add(Hit::Close, "✕", "Close", false, 10);
    all
}

fn header(f: &mut Frame, about: &About, ui: &Ui, hits: &mut Vec<(Rect, Hit)>) {
    let area = ui.parts.header;
    f.render_widget(
        Block::new()
            .borders(Borders::BOTTOM)
            .border_style(Style::new().fg(LINE)),
        area,
    );
    let line = Rect {
        x: area.x + 2,
        y: area.y + 1,
        width: area.width.saturating_sub(3),
        height: 1,
    };
    let (dot, word) = match (ui.link, ui.picturing) {
        (Link::Reconnecting, _) => (WAITING, "Reconnecting"),
        (_, true) => (RUNNING, "Running"),
        (_, false) => (WAITING, "Connecting"),
    };
    let name = Line::from(vec![
        Span::styled(
            ui.model.as_deref().unwrap_or(about.name),
            Style::new().fg(TEXT).add_modifier(Modifier::BOLD),
        ),
        Span::styled("  ● ", Style::new().fg(dot)),
        Span::styled(word, Style::new().fg(MUTED)),
    ]);
    let named_to = line.x + name.width() as u16;
    let room = line.width.saturating_sub(name.width() as u16 + 2);
    f.render_widget(name, line);
    // The machine's id after its name, where the buttons leave it room.
    let id = Span::styled(about.id.as_str(), Style::new().fg(FAINT));
    let id_to = named_to + 3 + id.width() as u16;

    let mut icons = buttons(about, ui);
    // With their names where they all fit; a glyph alone where not; and the
    // least wanted left out where even those do not.
    let named = |icons: &[(Hit, &str, String, bool, u8)]| -> u16 {
        icons.iter().map(|i| i.2.chars().count() as u16 + 5).sum()
    };
    while icons.len() as u16 * 4 > room {
        let Some(least) = icons
            .iter()
            .enumerate()
            .min_by_key(|(_, i)| i.4)
            .map(|(n, _)| n)
        else {
            return;
        };
        icons.remove(least);
    }
    let with_names = named(&icons) <= room;
    let mut x = line.right();
    for (hit, glyph, label, on, _) in icons.into_iter().rev() {
        let text = if with_names {
            format!(" {glyph} {label} ")
        } else {
            format!(" {glyph} ")
        };
        let width = Line::raw(text.as_str()).width() as u16;
        x -= width;
        let at = Rect::new(x, line.y, width, 1);
        let lit = on || ui.hover == Some(hit);
        let warn = (hit == Hit::Close && ui.hover == Some(hit)) || (hit == Hit::Record && on);
        let style = Style::new()
            .fg(if warn { STOPPED } else { TEXT })
            .bg(if lit { SELECTED } else { PAGE });
        f.render_widget(Span::styled(text, style), at);
        hits.push((at, hit));
        x -= 1;
    }
    if id_to < x {
        f.render_widget(id, Rect::new(named_to + 3, line.y, id_to - named_to - 3, 1));
    }
}

/// The inspector's tabs for a machine.
fn tabs(about: &About, ui: &Ui, side: Option<&Side>) -> Vec<Tab> {
    let mut tabs = vec![];
    if ui.inspect.on {
        tabs.push(Tab::Element);
    }
    // In the order of Limrun's console, ours after.
    let kind = about.kind;
    if kind.is_some_and(Api::serves) {
        tabs.push(Tab::Console);
    }
    tabs.push(Tab::Events);
    if kind.is_some_and(Api::serves) {
        tabs.push(Tab::Network);
    }
    if side.is_some_and(Side::has_perf) {
        tabs.push(Tab::Perf);
    }
    tabs.push(Tab::Stats);
    if side.is_some_and(Side::has_logs) && kind.is_some() {
        tabs.push(Tab::Logs);
    }
    if ui.connect {
        tabs.push(Tab::Connect);
    }
    tabs
}

fn inspector(
    f: &mut Frame,
    about: &About,
    ui: &Ui,
    seen: &Seen,
    (side, api): (Option<&Side>, Option<&Arc<Api>>),
    drawn: &mut Drawing,
) {
    let area = ui.parts.inspector;
    let block = Block::new()
        .borders(Borders::LEFT)
        .border_style(
            Style::new().fg(if ui.sizing || ui.hover == Some(Hit::Edge) {
                ACCENT
            } else {
                LINE
            }),
        )
        .style(Style::new().bg(PANEL));
    let inner = block.inner(area);
    f.render_widget(block, area);
    drawn.hits.push((Rect { width: 1, ..area }, Hit::Edge));
    let fg = |c: Color| Style::new().fg(c);

    // The tabs, on as many rows as they take.
    let (mut x, mut y) = (inner.x + 1, inner.y + 1);
    for tab in tabs(about, ui, side) {
        let name = tab.name();
        if x + name.len() as u16 > inner.right() && x > inner.x + 1 {
            (x, y) = (inner.x + 1, y + 1);
        }
        if x + name.len() as u16 > inner.right() || y + 2 >= inner.bottom() {
            break;
        }
        let at = Rect::new(x, y, name.len() as u16, 1);
        let style = if ui.tab == tab {
            fg(TEXT).add_modifier(Modifier::UNDERLINED | Modifier::BOLD)
        } else if ui.hover == Some(Hit::Tab(tab)) {
            fg(TEXT)
        } else {
            fg(MUTED)
        };
        f.render_widget(Span::styled(name, style), at);
        drawn.hits.push((at, Hit::Tab(tab)));
        x += name.len() as u16 + 2;
    }
    let rule = Rect::new(inner.x, y + 1, inner.width, 1);
    f.render_widget(Span::styled("─".repeat(inner.width.into()), fg(LINE)), rule);
    let body = Rect {
        y: y + 2,
        height: inner.bottom().saturating_sub(y + 2),
        ..inner
    }
    .inner(Margin::new(1, 0));
    let below = Rect {
        y: body.y + 1,
        height: body.height.saturating_sub(1),
        ..body
    };
    let saves = match ui.tab {
        Tab::Console => !ui.choosing && side.is_some_and(|s| s.output(0).0.is_some()),
        Tab::Logs => side.is_some(),
        Tab::Network => api.is_some_and(|a| !a.requests().1.is_empty()),
        _ => false,
    };
    if saves && body.height > 0 && body.width > 8 {
        let at = Rect::new(body.right() - 8, body.y, 8, 1);
        let lit = ui.hover == Some(Hit::Save);
        let style = fg(TEXT).bg(if lit { SELECTED } else { PAGE });
        f.render_widget(Span::styled(" ⇩ Save ", style), at);
        drawn.hits.push((at, Hit::Save));
    }

    match ui.tab {
        Tab::Stats => stats(f, ui, seen, body),
        Tab::Events => {
            let lines = if seen.events.is_empty() {
                vec![Line::styled(
                    "No events yet. Use the device to see them here.",
                    fg(FAINT),
                )]
            } else {
                events(&seen.events, below.width, below.height)
            };
            f.render_widget(Paragraph::new(lines), below);
        }
        Tab::Logs => {
            let (lines, ended) = side
                .map(|s| s.log_lines(below.height.into()))
                .unwrap_or_default();
            // Each line wrapped, the newest at the bottom.
            let width = usize::from(below.width.max(8));
            let mut shown = pieces(&lines, width);
            let mut say = |text: &str, style: Style| {
                let said = lines_of(text, width).into_iter();
                shown.extend(said.map(|l| Piece::plain(Line::styled(l, style))));
            };
            if lines.is_empty() {
                say("Waiting for the machine's log…", fg(FAINT));
            }
            if let Some(why) = ended {
                say(&format!("The log ended: {why}"), fg(STOPPED));
            }
            show_pieces(f, shown, below, drawn);
        }
        Tab::Console => app_output(f, ui, side, below, drawn),
        Tab::Network => network(f, about, api, below, drawn),
        Tab::Connect => connect(f, (about, ui), api, below, drawn),
        Tab::Perf if ui.measured.is_some() => {
            let name = ui.measured.clone().unwrap_or_default();
            measured(f, side, &name, below, drawn);
        }
        Tab::Perf => {
            let (apps, ended) = side.map(Side::apps).unwrap_or_default();
            let width = usize::from(below.width);
            let name_room = width.saturating_sub(17).max(6);
            let mut lines = vec![Line::from(vec![
                Span::styled(format!("{:<name_room$}", "App"), fg(MUTED)),
                Span::styled(format!("{:>7}", "CPU"), fg(MUTED)),
                Span::styled(format!("{:>10}", "Memory"), fg(MUTED)),
            ])];
            for app in &apps {
                let name: String = app.name.chars().take(name_room.saturating_sub(1)).collect();
                let memory = app.memory.map_or("—".to_owned(), |m| format!("{m:.0} MB"));
                let at = below.y + lines.len() as u16;
                if at < below.bottom() {
                    drawn.row(Rect::new(below.x, at, below.width, 1), app.name.clone());
                }
                lines.push(Line::from(vec![
                    Span::styled(format!("{name:<name_room$}"), fg(TEXT)),
                    Span::styled(format!("{:>6.1}%", app.cpu), fg(TEXT)),
                    Span::styled(format!("{memory:>10}"), fg(TEXT)),
                ]));
            }
            if !apps.is_empty() {
                lines.push(Line::raw(""));
                lines.push(Line::styled("Click an app for its charts.", fg(FAINT)));
            }
            if apps.is_empty() {
                lines.push(Line::styled(
                    "None of the apps you installed is running. System apps are not measured.",
                    fg(FAINT),
                ));
            }
            if let Some(why) = ended {
                lines.push(Line::styled(
                    format!("The numbers ended: {why}"),
                    fg(STOPPED),
                ));
            }
            f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), below);
        }
        Tab::Element => element(f, ui, below),
    }
}

/// The element pointed at, or chosen, on the Element tab.
fn element(f: &mut Frame, ui: &Ui, area: Rect) {
    let fg = |c: Color| Style::new().fg(c);
    let inspect = &ui.inspect;
    let mut lines = vec![];
    let picked = inspect.hovered.or(inspect.chosen);
    let found = inspect
        .tree
        .as_ref()
        .and_then(|t| Some((t, t.elements.get(picked?)?)));
    match found {
        _ if !inspect.on => lines.push(Line::styled(
            "Click Inspect, then point at the screen.",
            fg(FAINT),
        )),
        None if inspect.tree.is_none() => lines.push(Line::styled(
            inspect
                .error
                .as_deref()
                .map_or("Reading the screen…".to_owned(), |e| {
                    format!("The screen could not be read: {e}")
                }),
            fg(if inspect.error.is_some() {
                STOPPED
            } else {
                FAINT
            }),
        )),
        None => lines.push(Line::styled(
            "Point at the screen to see an element; click to keep it.",
            fg(FAINT),
        )),
        Some((tree, e)) => {
            let title = if e.label.is_empty() {
                e.kind.as_str()
            } else {
                e.label.as_str()
            };
            lines.push(Line::styled(
                title.to_owned(),
                fg(TEXT).add_modifier(Modifier::BOLD),
            ));
            let kept = inspect.hovered.is_none() || inspect.hovered == inspect.chosen;
            lines.push(Line::styled(
                if kept && inspect.chosen.is_some() {
                    "Chosen"
                } else {
                    "Under the pointer"
                },
                fg(if kept && inspect.chosen.is_some() {
                    color(CHOSEN)
                } else {
                    ACCENT
                }),
            ));
            let fr = e.frame;
            let unit = if tree.screen.0 < 1000.0 { "pt" } else { "px" };
            for (name, value) in [
                ("Type", e.kind.clone()),
                ("Label", e.label.clone()),
                ("Value", e.value.clone()),
                ("Identifier", e.id.clone()),
                (
                    "Frame",
                    format!(
                        "{:.0}, {:.0}  {:.0}×{:.0} {unit}",
                        fr.x, fr.y, fr.width, fr.height
                    ),
                ),
                ("Enabled", if e.enabled { "yes" } else { "no" }.to_owned()),
                ("Focused", if e.focused { "yes" } else { "no" }.to_owned()),
            ] {
                lines.push(Line::raw(""));
                lines.push(Line::styled(name, fg(MUTED)));
                lines.push(Line::styled(
                    if value.is_empty() {
                        "—".to_owned()
                    } else {
                        value
                    },
                    fg(TEXT),
                ));
            }
        }
    }
    if let Some(tree) = &inspect.tree {
        lines.push(Line::raw(""));
        let age = inspect.read_at.map_or(0, |at| at.elapsed().as_secs());
        lines.push(Line::styled(
            format!("{} elements · read {age} s ago", tree.elements.len()),
            fg(FAINT),
        ));
    }
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
}

/// Lines of `text` at most `room` wide, the way the events wrap.
fn lines_of(text: &str, room: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    wrapped(&chars, room.max(4))
        .into_iter()
        .map(|part| part.iter().collect())
        .collect()
}

/// The web addresses in `text`: where each starts and ends, in characters,
/// and the address.
pub(crate) fn urls(text: &str) -> Vec<(usize, usize, String)> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = vec![];
    let mut at = 0;
    while at < chars.len() {
        let rest: String = chars[at..chars.len().min(at + 8)].iter().collect();
        if !(rest.starts_with("http://") || rest.starts_with("https://")) {
            at += 1;
            continue;
        }
        let mut end = at;
        while end < chars.len() && !chars[end].is_whitespace() && !"\"'<>`".contains(chars[end]) {
            end += 1;
        }
        // Not the stop or bracket that follows it in a sentence.
        while end > at && ".,;:!?)]}".contains(chars[end - 1]) {
            end -= 1;
        }
        let url: String = chars[at..end].iter().collect();
        if url.len() > "https://".len() {
            found.push((at, end, url));
        }
        at = end.max(at + 1);
    }
    found
}

/// A wrapped line, and the web addresses on it: the columns each takes,
/// and the whole address.
struct Piece {
    line: Line<'static>,
    links: Vec<(u16, u16, String)>,
}

impl Piece {
    fn plain(line: Line<'static>) -> Self {
        Self {
            line,
            links: vec![],
        }
    }
}

/// Lines cut to `width`, what runs on indented under them, each web address
/// in them underlined.
fn pieces(lines: &[String], width: usize) -> Vec<Piece> {
    let fg = |c: Color| Style::new().fg(c);
    let room = width.saturating_sub(2).max(4);
    let mut all = vec![];
    for line in lines {
        let chars: Vec<char> = line.chars().collect();
        let found = urls(line);
        for (n, chunk) in chars.chunks(room).enumerate() {
            let from = n * room;
            let (indent, style) = if n == 0 {
                (0, fg(TEXT))
            } else {
                (2, fg(MUTED))
            };
            let mut spans = vec![Span::raw(" ".repeat(indent))];
            let mut links = vec![];
            let mut at = 0;
            for (start, end, url) in &found {
                let (s, e) = ((*start).max(from), (*end).min(from + chunk.len()));
                if s >= e {
                    continue;
                }
                let (s, e) = (s - from, e - from);
                spans.push(Span::styled(chunk[at..s].iter().collect::<String>(), style));
                let link = fg(ACCENT).add_modifier(Modifier::UNDERLINED);
                spans.push(Span::styled(chunk[s..e].iter().collect::<String>(), link));
                links.push(((indent + s) as u16, (indent + e) as u16, url.clone()));
                at = e;
            }
            spans.push(Span::styled(chunk[at..].iter().collect::<String>(), style));
            all.push(Piece {
                line: Line::from(spans),
                links,
            });
        }
    }
    all
}

/// The newest pieces that fit in `area`, the newest at the bottom; the web
/// addresses shown open with a click.
fn show_pieces(f: &mut Frame, pieces: Vec<Piece>, area: Rect, drawn: &mut Drawing) {
    let skip = pieces.len().saturating_sub(area.height.into());
    for (n, piece) in pieces.into_iter().skip(skip).enumerate() {
        let y = area.y + n as u16;
        f.render_widget(piece.line, Rect::new(area.x, y, area.width, 1));
        for (from, to, url) in piece.links {
            let x = area.x + from;
            let width = to.min(area.width).saturating_sub(from);
            if width > 0 {
                drawn.link(Rect::new(x, y, width, 1), Opens::Url(url));
            }
        }
    }
}

/// The Console tab: one app's output, as Limrun's, and the apps to choose.
fn app_output(f: &mut Frame, ui: &Ui, side: Option<&Side>, area: Rect, drawn: &mut Drawing) {
    let fg = |c: Color| Style::new().fg(c);
    let Some(side) = side else {
        return;
    };
    if area.height < 3 {
        return;
    }
    let installed = side.installed();
    let (watching, output, ended) = side.output(usize::from(area.height) * 4);
    let name_of = |id: &str| {
        installed
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|apps| apps.iter().find(|a| a.id == id))
            .map_or(id.to_owned(), |a| a.name.clone())
    };
    // What is watched, to choose another, on the right; Clear on the left.
    let width = usize::from(area.width);
    let chosen = watching
        .as_deref()
        .map_or("Watch an app…".to_owned(), name_of);
    let room = width.saturating_sub(14).max(6);
    let chosen: String = chosen.chars().take(room).collect();
    let pick = format!(" {chosen} ▾ ");
    let pick_width = Line::raw(pick.as_str()).width() as u16;
    let at = Rect::new(
        area.right().saturating_sub(pick_width),
        area.y,
        pick_width.min(area.width),
        1,
    );
    let lit = ui.choosing || ui.hover == Some(Hit::Pick);
    f.render_widget(
        Span::styled(pick, fg(TEXT).bg(if lit { SELECTED } else { PAGE })),
        at,
    );
    drawn.hits.push((at, Hit::Pick));
    let clear = Rect::new(area.x, area.y, 1, 1);
    f.render_widget(
        Span::styled(
            "⊘",
            fg(if ui.hover == Some(Hit::Clear) {
                TEXT
            } else {
                MUTED
            }),
        ),
        clear,
    );
    drawn.hits.push((clear, Hit::Clear));
    f.render_widget(
        Span::styled(" App output", fg(MUTED)),
        Rect::new(area.x + 1, area.y, 11.min(area.width.saturating_sub(1)), 1),
    );
    let list = Rect {
        y: area.y + 2,
        height: area.height - 2,
        ..area
    };
    if ui.choosing || watching.is_none() {
        let apps = match installed {
            None => {
                let asking = Line::styled("Asking the device for its apps…", fg(FAINT));
                f.render_widget(asking, list);
                return;
            }
            Some(Err(why)) => {
                let failed = Paragraph::new(Line::styled(
                    format!("The apps could not be listed: {why}"),
                    fg(STOPPED),
                ))
                .wrap(Wrap { trim: false });
                f.render_widget(failed, list);
                return;
            }
            Some(Ok(apps)) => apps,
        };
        let rows = usize::from(list.height);
        let from = ui.scroll.min(apps.len().saturating_sub(rows));
        for (n, app) in apps.iter().skip(from).take(rows).enumerate() {
            let at = Rect::new(list.x, list.y + n as u16, list.width, 1);
            let name: String = app.name.chars().take(width.saturating_sub(2)).collect();
            let spare = width.saturating_sub(name.chars().count() + 3);
            let id: String = app.id.chars().take(spare).collect();
            let line = Line::from(vec![
                Span::styled(if app.yours { "● " } else { "  " }, fg(color(CHOSEN))),
                Span::styled(name, fg(TEXT)),
                Span::styled(format!(" {id}"), fg(FAINT)),
            ]);
            let hovered = ui.hover == Some(Hit::Row(drawn.rows.len()));
            let style = if hovered {
                Style::new().bg(SELECTED)
            } else {
                Style::new()
            };
            f.render_widget(Paragraph::new(line).style(style), at);
            drawn.row(at, app.id.clone());
        }
        if apps.is_empty() {
            f.render_widget(Line::styled("The device lists no apps.", fg(FAINT)), list);
        }
        return;
    }
    // Its output, each line wrapped, the newest at the bottom.
    let mut shown = pieces(&output, width);
    let mut say = |text: &str, style: Style| {
        let lines = lines_of(text, width);
        shown.extend(
            lines
                .into_iter()
                .map(|l| Piece::plain(Line::styled(l, style))),
        );
    };
    if output.is_empty() {
        say(
            "Nothing yet. What the app logs shows here as it runs.",
            fg(FAINT),
        );
    }
    if let Some(why) = ended {
        say(&format!("Its output ended: {why}"), fg(STOPPED));
    }
    let count = output.len();
    let room = Rect {
        height: list.height.saturating_sub(1),
        ..list
    };
    show_pieces(f, shown, room, drawn);
    let messages = format!(
        "{count} {}",
        if count == 1 { "message" } else { "messages" }
    );
    f.render_widget(
        Line::styled(messages, fg(FAINT)),
        Rect::new(list.x, list.bottom() - 1, list.width, 1),
    );
}

/// The Network tab: what passes through the machine's tunnel, as Limrun's.
fn network(f: &mut Frame, about: &About, api: Option<&Arc<Api>>, area: Rect, drawn: &mut Drawing) {
    let fg = |c: Color| Style::new().fg(c);
    let Some(api) = api else {
        return;
    };
    let (tunnel, requests) = api.requests();
    let width = usize::from(area.width);
    let mut lines: Vec<Line> = vec![];
    let wrap = |lines: &mut Vec<Line>, text: &str, style: Style| {
        lines.extend(
            lines_of(text, width)
                .into_iter()
                .map(|l| Line::styled(l, style)),
        );
    };
    match &tunnel {
        Tunnel::Asking => lines.push(Line::styled("Asking about its tunnel…", fg(FAINT))),
        Tunnel::Failed(why) => wrap(
            &mut lines,
            &format!("Its tunnel could not be asked about: {why}"),
            fg(STOPPED),
        ),
        Tunnel::None => {
            lines.push(Line::styled(
                "No tunnel connected",
                fg(TEXT).add_modifier(Modifier::BOLD),
            ));
            lines.push(Line::raw(""));
            wrap(
                &mut lines,
                "No tunnel is running. Start one here to route the device's traffic through this computer and see it here:",
                fg(MUTED),
            );
            lines.push(Line::raw(""));
            let kind = about.kind.map_or("ios", Kind::lim);
            wrap(
                &mut lines,
                &format!(
                    "lim {kind} tunnel --selector localhost:8080 --persist --id {}",
                    about.id
                ),
                fg(ACCENT),
            );
        }
        Tunnel::Active {
            state,
            selectors,
            inspecting,
            ..
        } => {
            lines.push(Line::from(vec![
                Span::styled("Tunnel ", fg(TEXT).add_modifier(Modifier::BOLD)),
                Span::styled(state.clone(), fg(RUNNING)),
            ]));
            if !selectors.is_empty() {
                wrap(&mut lines, &selectors.join(", "), fg(MUTED));
            }
            lines.push(Line::raw(""));
            if !inspecting {
                wrap(
                    &mut lines,
                    "Network inspection is disabled for this tunnel.",
                    fg(FAINT),
                );
            } else if requests.is_empty() {
                wrap(&mut lines, "No inspected requests yet.", fg(FAINT));
            }
        }
    }
    let used = (lines.len() as u16).min(area.height);
    f.render_widget(Paragraph::new(lines), area);
    if !matches!(
        tunnel,
        Tunnel::Active {
            inspecting: true,
            ..
        }
    ) || requests.is_empty()
    {
        return;
    }
    let list = Rect {
        y: area.y + used,
        height: area.height.saturating_sub(used + 1),
        ..area
    };
    let newest = requests
        .iter()
        .skip(requests.len().saturating_sub(list.height.into()));
    // Each opens its address on this computer: the tunnel's other end.
    for (n, r) in newest.enumerate() {
        let at = Rect::new(list.x, list.y + n as u16, list.width, 1);
        f.render_widget(request_line(r, width), at);
        drawn.link(at, Opens::Url(r.url.clone()));
    }
    let count = requests.len();
    let said = format!(
        "{count} {}",
        if count == 1 { "request" } else { "requests" }
    );
    f.render_widget(
        Line::styled(said, fg(FAINT)),
        Rect::new(area.x, area.bottom().saturating_sub(1), area.width, 1),
    );
}

/// A request in a line: its method, status, where, time and size.
fn request_line(r: &Request, width: usize) -> Line<'static> {
    let fg = |c: Color| Style::new().fg(c);
    let status = r.status.map_or("—".to_owned(), |s| s.to_string());
    let status_color = match r.status {
        Some(200..=399) => RUNNING,
        Some(_) => STOPPED,
        None => FAINT,
    };
    let ms = r.ms.map_or(String::new(), |ms| format!(" {ms:.0} ms"));
    let size = r
        .bytes
        .map_or(String::new(), |b| format!(" {}", bytes(b as f64)));
    let tail = format!("{ms}{size}");
    let at = r
        .url
        .split_once("://")
        .map_or(r.url.as_str(), |(_, rest)| rest);
    let room = width.saturating_sub(r.method.len() + status.len() + tail.len() + 2);
    let at: String = if at.chars().count() > room {
        at.chars().take(room.saturating_sub(1)).collect::<String>() + "…"
    } else {
        at.to_owned()
    };
    Line::from(vec![
        Span::styled(
            format!("{} ", r.method),
            fg(TEXT).add_modifier(Modifier::BOLD),
        ),
        Span::styled(status, fg(status_color)),
        Span::styled(format!(" {at}"), fg(TEXT)),
        Span::styled(tail, fg(MUTED)),
    ])
}

fn bytes(n: f64) -> String {
    if n >= 1024.0 * 1024.0 {
        format!("{:.1} MB", n / 1024.0 / 1024.0)
    } else if n >= 1024.0 {
        format!("{:.1} KB", n / 1024.0)
    } else {
        format!("{n:.0} B")
    }
}

/// What the Connect tab offers to copy: shown with the token hidden, copied
/// whole. Limrun's Connect dialog's commands.
fn commands(about: &About, api: Option<&Arc<Api>>) -> Vec<(&'static str, String, String)> {
    let Some(reach) = api.and_then(|a| a.reached()) else {
        return vec![];
    };
    let kind = about.kind.map_or("ios", Kind::lim);
    let quoted = |text: &str| format!("'{}'", text.replace('\'', "'\"'\"'"));
    let hidden = "'••••'";
    let line = |token: &str| {
        let mut said = format!(
            "lim {kind} set-instance \\\n  --api-url {} \\\n  --token {token}",
            quoted(&reach.api)
        );
        if about.kind == Some(Kind::Android) {
            if let Some(adb) = &reach.adb {
                said += &format!(" \\\n  --adb-websocket-url {}", quoted(adb));
            }
            said += "\nlim android connect";
        }
        said
    };
    let mut all = vec![("Command line", line(hidden), line(&quoted(reach.token())))];
    if let Some(mcp) = &reach.mcp {
        let agent = |token: &str| {
            format!(
                "claude mcp add simulator --transport http \\\n  {} \\\n  --header {token}",
                quoted(mcp)
            )
        };
        all.push((
            "Coding agents",
            agent("'Authorization: Bearer ••••'"),
            agent(&quoted(&format!("Authorization: Bearer {}", reach.token()))),
        ));
    }
    all
}

/// The Connect tab: how to use this machine from a terminal or an agent.
fn connect(
    f: &mut Frame,
    (about, ui): (&About, &Ui),
    api: Option<&Arc<Api>>,
    area: Rect,
    drawn: &mut Drawing,
) {
    let fg = |c: Color| Style::new().fg(c);
    let width = usize::from(area.width);
    let mut y = area.y;
    let put = |f: &mut Frame, y: &mut u16, line: Line| {
        if *y < area.bottom() {
            f.render_widget(line, Rect::new(area.x, *y, area.width, 1));
        }
        *y += 1;
    };
    let said = |f: &mut Frame, y: &mut u16, text: &str, style: Style| {
        for piece in lines_of(text, width) {
            put(f, y, Line::styled(piece, style));
        }
    };
    said(
        f,
        &mut y,
        "Connect your terminal or coding agent to this machine.",
        fg(MUTED),
    );
    let Some(api) = api else {
        return;
    };
    let all = commands(about, Some(api));
    if all.is_empty() {
        y += 1;
        said(
            f,
            &mut y,
            "lim gave no token for this machine.",
            fg(STOPPED),
        );
        return;
    }
    let kind = about.kind;
    for (title, shown, copied) in all {
        y += 1;
        said(f, &mut y, title, fg(TEXT).add_modifier(Modifier::BOLD));
        let about_it = match (title, kind) {
            ("Command line", Some(Kind::Macos)) => {
                "Run it once to connect. Subsequent lim macos commands target it."
            }
            ("Command line", Some(Kind::Android)) => {
                "Run it once to connect. The second command opens a tunnel for local ADB."
            }
            ("Command line", _) => "Run it once to connect.",
            _ => "Connect through this machine's MCP server.",
        };
        said(f, &mut y, about_it, fg(MUTED));
        let from = y;
        let n = drawn.rows.len();
        let hovered = ui.hover == Some(Hit::Row(n));
        for piece in shown.lines().flat_map(|l| lines_of(l, width)) {
            let style = fg(ACCENT).bg(if hovered { SELECTED } else { PANEL });
            put(f, &mut y, Line::styled(piece, style));
        }
        let at = Rect::new(
            area.x,
            from,
            area.width,
            y.min(area.bottom()).saturating_sub(from),
        );
        drawn.row(at, copied);
    }
    y += 1;
    said(f, &mut y, "Click a command to copy it.", fg(FAINT));
}

/// The Perf tab's one app: its numbers, and charts of its last ten minutes,
/// as Limrun's Performance tab.
fn measured(f: &mut Frame, side: Option<&Side>, name: &str, area: Rect, drawn: &mut Drawing) {
    let fg = |c: Color| Style::new().fg(c);
    let Some(side) = side else {
        return;
    };
    let (apps, _) = side.apps();
    let app = apps.into_iter().find(|a| a.name == name);
    let history = side.history(name);
    let width = usize::from(area.width);
    let back = Rect::new(area.x, area.y, 11.min(area.width), 1);
    f.render_widget(Span::styled("‹ All apps", fg(ACCENT)), back);
    drawn.hits.push((back, Hit::AllApps));
    let mut lines = vec![
        Line::raw(""),
        Line::styled(name.to_owned(), fg(TEXT).add_modifier(Modifier::BOLD)),
    ];
    let Some(app) = app else {
        lines.push(Line::styled("It is not running.", fg(FAINT)));
        f.render_widget(Paragraph::new(lines), area);
        return;
    };
    let none = || "—".to_owned();
    let pair = |lines: &mut Vec<Line>, a: (&str, String), b: (&str, String)| {
        lines.push(Line::raw(""));
        lines.push(Line::from(vec![
            Span::styled(format!("{:<17}", a.0), fg(MUTED)),
            Span::styled(b.0.to_owned(), fg(MUTED)),
        ]));
        lines.push(Line::from(vec![
            Span::styled(format!("{:<17}", a.1), fg(TEXT)),
            Span::styled(b.1, fg(TEXT)),
        ]));
    };
    let mb = |m: Option<f64>| m.map_or_else(none, |m| format!("{m:.1} MB"));
    let rate = |r: Option<f64>| r.map_or_else(none, |r| format!("{}/s", bytes(r)));
    pair(
        &mut lines,
        ("CPU", format!("{:.1}%", app.cpu)),
        ("Memory", mb(app.memory)),
    );
    pair(
        &mut lines,
        ("Peak", mb(app.peak)),
        ("Threads", app.threads.map_or_else(none, |t| t.to_string())),
    );
    pair(
        &mut lines,
        ("Disk read", rate(app.disk_read)),
        ("Disk write", rate(app.disk_write)),
    );
    let chart = |lines: &mut Vec<Line>, title: &str, values: Vec<f64>, peak: String| {
        lines.push(Line::raw(""));
        lines.push(Line::from(vec![
            Span::styled(title.to_owned(), fg(MUTED)),
            Span::styled(
                format!(
                    "{:>w$}",
                    peak,
                    w = width.saturating_sub(title.chars().count())
                ),
                fg(FAINT),
            ),
        ]));
        lines.push(Line::styled(spark(&values, width), fg(ACCENT)));
        let minutes = (values.len() as f64 / 60.0).ceil().max(1.0);
        lines.push(Line::from(vec![
            Span::styled(format!("-{minutes:.0}m"), fg(FAINT)),
            Span::styled(
                format!("{:>w$}", "now", w = width.saturating_sub(4)),
                fg(FAINT),
            ),
        ]));
    };
    let cpu: Vec<f64> = history.iter().map(|h| h.0).collect();
    let memory: Vec<f64> = history.iter().map(|h| h.1.unwrap_or(0.0)).collect();
    let top = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
    chart(
        &mut lines,
        "CPU",
        cpu.clone(),
        format!("peak {:.0}%", top(&cpu)),
    );
    chart(
        &mut lines,
        "Memory",
        memory.clone(),
        format!("peak {:.0} MB", top(&memory)),
    );
    lines.push(Line::raw(""));
    lines.push(Line::styled("Busiest threads", fg(MUTED)));
    if app.busiest.is_empty() {
        lines.push(Line::styled(
            "No thread is using measurable CPU.",
            fg(FAINT),
        ));
    }
    for (thread, cpu) in &app.busiest {
        let name = if thread.is_empty() {
            "Unnamed thread"
        } else {
            thread
        };
        let name: String = name.chars().take(width.saturating_sub(8)).collect();
        lines.push(Line::from(vec![
            Span::styled(format!("{name:<w$}", w = width.saturating_sub(7)), fg(TEXT)),
            Span::styled(format!("{cpu:>6.1}%"), fg(TEXT)),
        ]));
    }
    f.render_widget(
        Paragraph::new(lines),
        Rect {
            y: area.y + 1,
            height: area.height.saturating_sub(1),
            ..area
        },
    );
}

/// Values as a sparkline `width` wide: the newest at the right, each cell
/// the mean of the samples it stands for.
fn spark(values: &[f64], width: usize) -> String {
    if values.is_empty() || width == 0 {
        return String::new();
    }
    let per = values.len().div_ceil(width);
    let cells: Vec<f64> = values
        .rchunks(per)
        .rev()
        .map(|c| c.iter().sum::<f64>() / c.len() as f64)
        .collect();
    let peak = cells.iter().copied().fold(0.0, f64::max).max(f64::EPSILON);
    let drawn: String = cells
        .iter()
        .map(|v| SPARK[((v / peak) * 7.0).round().clamp(0.0, 7.0) as usize])
        .collect();
    format!("{drawn:>width$}")
}

fn stats(f: &mut Frame, ui: &Ui, seen: &Seen, body: Rect) {
    let fg = |c: Color| Style::new().fg(c);
    let mut lines = vec![];
    let title = Line::from(vec![Span::styled(
        "Playback stats",
        fg(TEXT).add_modifier(Modifier::BOLD),
    )]);
    lines.push(title);
    // Two in a row, each its name above its value.
    let pair = |lines: &mut Vec<Line>, a: (&str, String), b: (&str, String)| {
        lines.push(Line::raw(""));
        lines.push(Line::from(vec![
            Span::styled(format!("{:<17}", a.0), fg(MUTED)),
            Span::styled(b.0.to_owned(), fg(MUTED)),
        ]));
        lines.push(Line::from(vec![
            Span::styled(format!("{:<17}", a.1), fg(TEXT)),
            Span::styled(b.1, fg(TEXT)),
        ]));
    };
    let none = || "—".to_owned();
    let how = ui.how.as_ref();
    let number = |key: &str| how.and_then(|h| h[key].as_f64());
    let ms = |key: &str| {
        number(key).map_or_else(none, |n| {
            if n < 1.0 {
                "<1 ms".to_owned()
            } else {
                format!("{n:.0} ms")
            }
        })
    };
    let (w, h) = seen.device;
    pair(
        &mut lines,
        ("Screen", if w == 0 { none() } else { format!("{w}×{h}") }),
        ("Round trip", ms("round_trip_ms")),
    );
    lines.push(Line::raw(""));
    let width = usize::from(body.width);
    lines.push(Line::from(vec![
        Span::styled("Frames a second", fg(MUTED)),
        Span::styled(
            format!("{:>w$}", "last 30 s", w = width.saturating_sub(15)),
            fg(FAINT),
        ),
    ]));
    let peak = ui.seconds.iter().map(|s| s.fps).fold(1.0, f64::max);
    let spark: String = ui
        .seconds
        .iter()
        .map(|s| SPARK[((s.fps / peak) * 7.0).round().clamp(0.0, 7.0) as usize])
        .collect();
    lines.push(Line::styled(format!("{spark:>SECONDS$}"), fg(ACCENT)));
    let latest = ui.seconds.back().copied();
    let dropped: u64 = ui.seconds.iter().map(|s| s.dropped).sum();
    pair(
        &mut lines,
        (
            "Last second",
            latest.map_or_else(none, |s| format!("{:.0} fps", s.fps)),
        ),
        ("Dropped (30 s)", dropped.to_string()),
    );
    let bitrate = number("kbps").map_or_else(none, |k| {
        if k >= 1000.0 {
            format!("{:.1} Mbps", k / 1000.0)
        } else {
            format!("{k:.0} kbps")
        }
    });
    pair(
        &mut lines,
        ("Bitrate", bitrate),
        ("Buffer delay", ms("buffer_ms")),
    );
    let freezes = how
        .and_then(|h| h["freezes"].as_u64())
        .map_or_else(none, |n| n.to_string());
    pair(&mut lines, ("Freezes", freezes), ("Sound", sound(ui)));
    f.render_widget(
        Paragraph::new(lines),
        Rect {
            y: body.y + 1,
            height: body.height.saturating_sub(1),
            ..body
        },
    );
}

/// The newest events that fit in `rows`, oldest first: each its time, then
/// its words from a capital, wrapped under them.
fn events(events: &[journal::Event], width: u16, rows: u16) -> Vec<Line<'static>> {
    let fg = |c: Color| Style::new().fg(c);
    let mut lines = vec![];
    for e in events.iter().rev() {
        let indent = e.at.chars().count() + 1;
        let room = usize::from(width).saturating_sub(indent).max(8);
        let mut chars = e.text.chars();
        let first = chars.next().map(|c| c.to_uppercase().to_string());
        let text: Vec<char> = (first.unwrap_or_default() + chars.as_str())
            .chars()
            .collect();
        let style = fg(if e.error { STOPPED } else { TEXT });
        let mut own: Vec<Line> = wrapped(&text, room)
            .into_iter()
            .enumerate()
            .map(|(n, part)| {
                let at = if n == 0 {
                    format!("{} ", e.at)
                } else {
                    " ".repeat(indent)
                };
                Line::from(vec![
                    Span::styled(at, fg(FAINT)),
                    Span::styled(part.iter().collect::<String>(), style),
                ])
            })
            .collect();
        if lines.len() + own.len() > usize::from(rows) {
            break;
        }
        own.reverse();
        lines.extend(own);
    }
    lines.reverse();
    lines
}

/// `text` in lines of at most `room`, broken after a space or a `/` where
/// one is in the second half of the line, else where the line is full.
fn wrapped(text: &[char], room: usize) -> Vec<&[char]> {
    let mut lines = vec![];
    let mut rest = text;
    while rest.len() > room {
        let at = rest[room / 2..room]
            .iter()
            .rposition(|c| *c == ' ' || *c == '/')
            .map_or(room, |i| room / 2 + i + 1);
        lines.push(&rest[..at]);
        rest = &rest[at..];
    }
    lines.push(rest);
    lines
}

/// Whether the machine's sound reaches this computer, as Stats says it.
fn sound(ui: &Ui) -> String {
    if ui.sound_comes == Some(false) {
        return "none from this machine".to_owned();
    }
    if !ui.sound {
        return "off".to_owned();
    }
    let how = ui.how.as_ref();
    let kbps = how.and_then(|h| h["audio_kbps"].as_f64()).unwrap_or(0.0);
    let level = how.and_then(|h| h["audio_level"].as_f64()).unwrap_or(0.0);
    match (kbps > 0.0, level >= 0.001) {
        (false, _) => "nothing comes".to_owned(),
        (true, false) => "on, silent".to_owned(),
        (true, true) => "playing".to_owned(),
    }
}

/// A path as a terminal pastes a file dropped on it: plain, quoted, or with
/// its spaces escaped; `~` for home. None for more than one line.
fn dropped(text: &str) -> Option<PathBuf> {
    let text = text.trim();
    if text.is_empty() || text.contains('\n') {
        return None;
    }
    let unquoted = ['\'', '"']
        .iter()
        .find_map(|q| text.strip_prefix(*q)?.strip_suffix(*q))
        .map(str::to_owned)
        .unwrap_or_else(|| {
            let mut out = String::new();
            let mut chars = text.chars();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    out.extend(chars.next());
                } else {
                    out.push(c);
                }
            }
            out
        });
    let path = match unquoted.strip_prefix("~/") {
        Some(rest) => PathBuf::from(std::env::var_os("HOME")?).join(rest),
        None => PathBuf::from(unquoted),
    };
    (path.is_absolute() || path.exists()).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;

    fn console(size: (u16, u16)) -> (Arc<Console>, Receiver<Ask>) {
        of(Some(Kind::Iphone), size, None)
    }

    fn of(
        kind: Option<Kind>,
        size: (u16, u16),
        wire: Option<Wire>,
    ) -> (Arc<Console>, Receiver<Ask>) {
        let (asks, asked) = channel();
        let about = About::of(kind, "ios_euca_01example");
        let journal = Arc::new(Journal::new());
        (
            Arc::new(Console::new(about, size, asks, wire, None, journal)),
            asked,
        )
    }

    fn wired(
        kind: Kind,
    ) -> (
        Arc<Console>,
        tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
        tokio::sync::mpsc::UnboundedReceiver<Value>,
    ) {
        let (control, controls) = tokio::sync::mpsc::unbounded_channel();
        let (asks, asked) = tokio::sync::mpsc::unbounded_channel();
        let (console, _) = of(Some(kind), (200, 60), Some(Wire { control, asks }));
        // Connected: asks reach the machine.
        console.heard(&json!({ "type": crate::link::ASKING, "open": true }));
        (console, controls, asked)
    }

    #[test]
    fn nothing_is_asked_while_the_machine_cannot_be_asked() {
        let (console, _controls, mut asked) = wired(Kind::Iphone);
        console.open("example.com");
        assert_eq!(asked.try_recv().unwrap()["type"], "openUrl");
        // Signalling closed, the video playing on: Open says it cannot.
        console.heard(&json!({ "type": crate::link::ASKING, "open": false }));
        console.open("example.com");
        console.sound();
        assert!(asked.try_recv().is_err(), "nothing queued for later");
        let said = console.ui().flash.clone().unwrap().0;
        assert!(said.starts_with("error:"), "{said}");
        // Lost, and connected again: asks reach it again.
        console.heard(&json!({ "type": crate::link::ASKING, "open": true }));
        console.link(Link::Reconnecting);
        console.open("example.com");
        assert!(asked.try_recv().is_err(), "not while reconnecting");
        console.heard(&json!({ "type": crate::link::ASKING, "open": true }));
        console.open("example.com");
        assert_eq!(asked.try_recv().unwrap()["type"], "openUrl");
    }

    /// Laid out again, as the console does at each turn of its loop.
    fn laid(console: &Console) {
        let mut ui = console.ui();
        let area = Rect::new(0, 0, ui.size.0, ui.size.1);
        ui.parts = arrange(area, ui.inspector, ui.inspector_width, ui.fit);
    }

    fn drawn(console: &Console, seen: &Seen) -> ratatui::buffer::Buffer {
        let mut ui = console.ui();
        let mut terminal = Terminal::new(TestBackend::new(ui.size.0, ui.size.1)).unwrap();
        let mut drawing = Drawing::default();
        // The frame's own: skipped cells never reach the backend.
        let buffer = terminal
            .draw(|f| drawing = draw(f, &console.about, &ui, seen, None, None))
            .unwrap()
            .buffer
            .clone();
        (ui.hits, ui.rows, ui.links) = (drawing.hits, drawing.rows, drawing.links);
        buffer
    }

    fn text(buffer: &ratatui::buffer::Buffer) -> String {
        let area = buffer.area;
        (area.top()..area.bottom())
            .map(|y| {
                (area.left()..area.right())
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
                    + "\n"
            })
            .collect()
    }

    fn skipped(buffer: &ratatui::buffer::Buffer, x: u16, y: u16) -> bool {
        buffer[(x, y)].diff_option == CellDiffOption::Skip
    }

    fn seen() -> Seen {
        Seen {
            events: vec![],
            device: (1206, 2622),
        }
    }

    #[test]
    fn panels_hide_where_there_is_no_room_for_them() {
        let wide = parts(Rect::new(0, 0, 140, 80), INSPECTOR);
        assert_eq!(wide.inspector.width, INSPECTOR);
        assert_eq!(
            wide.picture,
            Rect::new(2, HEADER + 1, 140 - INSPECTOR - 4, 80 - HEADER - FOOTER - 2)
        );
        let split = parts(Rect::new(0, 0, 70, 50), INSPECTOR);
        assert_eq!(split.inspector.width, 0);
        assert_eq!(
            split.picture,
            Rect::new(2, HEADER + 1, 66, 50 - HEADER - FOOTER - 2)
        );
        let hidden = parts(Rect::new(0, 0, 140, 80), 0);
        assert_eq!(hidden.picture.width, 136);
        let tiny = parts(Rect::new(0, 0, 30, 10), INSPECTOR);
        assert_eq!(tiny.picture, Rect::new(0, 0, 30, 10));
        assert_eq!(tiny.header.height, 0);
    }

    #[test]
    fn a_panel_shows_where_the_picture_stays_large_beside_it() {
        // A phone in Rex's cells, 7 by 14 pixels.
        let phone = Some(Fit {
            shape: (1308, 2710),
            cell: (7, 14),
        });
        let shown = |p: Parts| p.inspector.width > 0;
        // Tall and narrow: the inspector costs it 5%.
        let pane = Rect::new(0, 0, 117, 88);
        assert!(shown(arrange(pane, None, INSPECTOR, phone)));
        // Narrower: it would cost the phone a third.
        let narrow = Rect::new(0, 0, 95, 88);
        assert!(!shown(arrange(narrow, None, INSPECTOR, phone)));
        // A click has the last word.
        assert!(!shown(arrange(pane, Some(false), INSPECTOR, phone)));
        assert!(shown(arrange(narrow, Some(true), INSPECTOR, phone)));
        // Before a picture, as wide as allows.
        assert!(shown(arrange(narrow, None, INSPECTOR, None)));
    }

    #[test]
    fn it_reads_as_limruns_console() {
        let (console, _asked) = console((200, 40));
        let shown = text(&drawn(&console, &seen()));
        for words in [
            "iPhone",
            "ios_euca_01example",
            "Connecting",
            "Home",
            "Screenshot",
            "Close",
            "Stats",
            "Events",
            "Playback stats",
            "1206×2622",
            "Ctrl+Q",
        ] {
            assert!(shown.contains(words), "no {words} in\n{shown}");
        }
    }

    #[test]
    fn the_pictures_cells_are_left_to_it() {
        let (console, _asked) = console((140, 40));
        console.ui().picturing = true;
        let buffer = drawn(&console, &seen());
        let p = console.ui().parts.picture;
        assert!(skipped(&buffer, p.x, p.y) && skipped(&buffer, p.right() - 1, p.bottom() - 1));
        assert!(!skipped(&buffer, p.x - 1, p.y) && !skipped(&buffer, p.x, p.bottom()));
        assert!(text(&buffer).contains("Running"));
    }

    #[test]
    fn clicks_on_the_console_are_its_own_and_on_the_picture_the_machines() {
        let (console, asked) = console((140, 40));
        drawn(&console, &seen());
        let at = |hit: Hit| {
            let r = console.ui().hits.iter().find(|(_, h)| *h == hit).unwrap().0;
            (i32::from(r.x), i32::from(r.y))
        };
        let p = console.ui().parts.picture;
        let middle = (i32::from(p.x + p.width / 2), i32::from(p.y + p.height / 2));
        assert_eq!(
            console.mouse(0, middle, false, false, None),
            Chrome::Picture
        );
        assert_eq!(
            console.mouse(0, at(Hit::Close), false, false, None),
            Chrome::Quit
        );
        assert_eq!(
            console.mouse(0, at(Hit::Home), false, false, None),
            Chrome::Home
        );
        // Released, or moved over, it does nothing but light up.
        assert_eq!(
            console.mouse(0, at(Hit::Home), true, false, None),
            Chrome::Used
        );
        assert_eq!(
            console.mouse(32 + 3, at(Hit::Home), false, false, None),
            Chrome::Used
        );
        assert_eq!(console.ui().hover, Some(Hit::Home));
        // A drag that began on the picture stays the machine's.
        assert_eq!(
            console.mouse(32, at(Hit::Close), false, true, None),
            Chrome::Picture
        );
        console.mouse(0, at(Hit::Inspector), false, false, None);
        assert_eq!(console.ui().inspector, Some(false));
        console.mouse(0, at(Hit::Tab(Tab::Events)), false, false, None);
        assert_eq!(console.ui().tab, Tab::Events);
        console.mouse(0, at(Hit::Screenshot), false, false, None);
        assert!(asked.try_iter().any(|a| matches!(a, Ask::Screenshot)));
    }

    #[test]
    fn the_events_tab_shows_the_newest() {
        let (console, _asked) = console((140, 24));
        console.ui().tab = Tab::Events;
        let mut seen = seen();
        seen.events = (0..50)
            .map(|n| Event {
                at: "01:02:03".into(),
                text: format!("event {n}"),
                error: n == 49,
            })
            .collect();
        let shown = text(&drawn(&console, &seen));
        assert!(
            shown.contains("Event 49") && !shown.contains("Event 10 "),
            "{shown}"
        );
        // A long one wraps under its words, its end still shown.
        seen.events.push(Event {
            at: "01:02:04".into(),
            text: format!("screenshot saved: ~/{}/end.png", "folder/".repeat(10)),
            error: false,
        });
        let shown = text(&drawn(&console, &seen));
        assert!(shown.contains("01:02:04 Screenshot saved: ~/"), "{shown}");
        assert!(
            !shown.contains("fold\n") && !shown.contains(" er/"),
            "{shown}"
        );
        assert!(shown.contains("end.png"), "{shown}");
    }

    fn names(console: &Console) -> Vec<Hit> {
        let ui = console.ui();
        buttons(&console.about, &ui)
            .into_iter()
            .map(|b| b.0)
            .collect()
    }

    #[test]
    fn each_machine_has_its_own_buttons() {
        use Hit::*;
        let (phone, _) = of(Some(Kind::Android), (200, 60), None);
        assert_eq!(
            names(&phone),
            [
                Back, Home, Recents, Rotate, Inspect, Sound, Record, Open, Screenshot, Connect,
                Inspector, Close
            ]
        );
        let (iphone, _) = of(Some(Kind::Iphone), (200, 60), None);
        assert!(!names(&iphone).contains(&Back) && names(&iphone).contains(&Inspect));
        let (mac, _) = of(Some(Kind::Macos), (200, 60), None);
        assert_eq!(
            names(&mac),
            [Sound, Record, Open, Screenshot, Connect, Inspector, Close]
        );
        let (desktop, _) = of(Some(Kind::Windows), (200, 60), None);
        assert_eq!(
            names(&desktop),
            [Sound, Record, Open, Screenshot, Inspector, Close]
        );
        let (demo, _) = of(None, (200, 60), None);
        assert_eq!(names(&demo), [Home, Screenshot, Inspector, Close]);
        // A machine whose answer has no sound: no Sound.
        desktop.heard(&serde_json::json!({ "type": crate::link::SOUND, "comes": false }));
        assert_eq!(
            names(&desktop),
            [Record, Open, Screenshot, Inspector, Close]
        );
    }

    #[test]
    fn each_machine_has_limruns_tabs_and_ours_after() {
        use Tab::*;
        let tabs_of = |kind: Option<Kind>| {
            let (console, _) = of(kind, (200, 60), None);
            let side = kind.map(|k| Side::new(k, "x"));
            let ui = console.ui();
            tabs(&console.about, &ui, side.as_ref())
        };
        assert_eq!(
            tabs_of(Some(Kind::Iphone)),
            [Console, Events, Network, Perf, Stats, Logs]
        );
        assert_eq!(
            tabs_of(Some(Kind::Android)),
            [Console, Events, Network, Perf, Stats, Logs]
        );
        assert_eq!(
            tabs_of(Some(Kind::Macos)),
            [Console, Events, Network, Perf, Stats]
        );
        assert_eq!(tabs_of(Some(Kind::Windows)), [Events, Stats]);
        assert_eq!(tabs_of(None), [Events, Stats]);
    }

    #[test]
    fn tabs_that_do_not_fit_go_on_a_second_row() {
        let (console, _) = console((200, 60));
        console.ui().inspector = Some(true);
        laid(&console);
        // Drawn with a machine's side, so its tabs are all there.
        let mut ui = console.ui();
        let side = Side::new(Kind::Iphone, "x");
        let mut terminal = Terminal::new(TestBackend::new(200, 60)).unwrap();
        let mut hits = vec![];
        terminal
            .draw(|f| hits = draw(f, &console.about, &ui, &seen(), Some(&side), None).hits)
            .unwrap();
        let rows: Vec<u16> = [Tab::Console, Tab::Logs]
            .iter()
            .map(|t| hits.iter().find(|(_, h)| *h == Hit::Tab(*t)).unwrap().0.y)
            .collect();
        assert_eq!(rows[1], rows[0] + 1, "Logs wraps below Console");
        ui.hits = hits;
    }

    #[test]
    fn connect_shows_limruns_commands_with_the_token_hidden() {
        let about = About::of(Some(Kind::Android), "android_1");
        let api = Api::reached_with(
            &json!({"status": {"apiUrl": "https://x/i", "endpointWebSocketUrl": "wss://x/s",
                "token": "secret", "mcpUrl": "https://x/i/mcp", "adbWebSocketUrl": "wss://x/adb"}}),
        );
        let all = commands(&about, Some(&api));
        assert_eq!(all.len(), 2);
        let (title, shown, copied) = &all[0];
        assert_eq!(*title, "Command line");
        assert!(!shown.contains("secret") && shown.contains("••••"));
        assert_eq!(
            copied,
            "lim android set-instance \\\n  --api-url 'https://x/i' \\\n  --token 'secret' \\\n  --adb-websocket-url 'wss://x/adb'\nlim android connect"
        );
        let (_, shown, copied) = &all[1];
        assert!(!shown.contains("secret"));
        assert!(copied.starts_with("claude mcp add simulator --transport http"));
        assert!(copied.ends_with("--header 'Authorization: Bearer secret'"));
    }

    #[test]
    fn web_addresses_in_a_log_are_links_wherever_it_wraps() {
        assert_eq!(
            urls("see https://a.b/c, or (http://x.y/z).")
                .iter()
                .map(|u| u.2.as_str())
                .collect::<Vec<_>>(),
            ["https://a.b/c", "http://x.y/z"]
        );
        assert!(urls("https:// alone").is_empty());
        // 18 wide: 16 a piece, the address running onto the second.
        let line = "go https://example.com/long/path now".to_owned();
        let all = pieces(&[line], 18);
        assert_eq!(all.len(), 3);
        let link = "https://example.com/long/path".to_owned();
        assert_eq!(all[0].links, vec![(3, 16, link.clone())]);
        assert_eq!(all[1].links, vec![(2, 18, link)]);
        assert!(all[2].links.is_empty(), "the address ended before \" now\"");
    }

    #[test]
    fn a_sparkline_keeps_the_newest_at_the_right() {
        assert_eq!(spark(&[0.0, 1.0], 4), "  ▁█");
        // Six samples in three cells: each the mean of two.
        assert_eq!(spark(&[0.0, 0.0, 1.0, 1.0, 2.0, 2.0], 3), "▁▅█");
        assert_eq!(spark(&[], 3), "");
    }

    #[test]
    fn a_request_reads_in_a_line() {
        let request = Request {
            method: "GET".into(),
            url: "http://localhost:8080/api/items?page=2".into(),
            status: Some(200),
            ms: Some(12.4),
            bytes: Some(2048),
            entry: Value::Null,
        };
        let line = request_line(&request, 60).to_string();
        assert_eq!(line, "GET 200 localhost:8080/api/items?page=2 12 ms 2.0 KB");
        let narrow = request_line(&request, 30).to_string();
        assert!(
            narrow.chars().count() <= 30 && narrow.contains('…'),
            "{narrow}"
        );
    }

    #[test]
    fn a_narrow_header_keeps_home_and_close() {
        let (console, _asked) = of(Some(Kind::Android), (60, 40), None);
        let shown = text(&drawn(&console, &seen()));
        let header = shown.lines().nth(1).unwrap().to_owned();
        assert!(header.contains('⌂') && header.contains('✕'), "{header}");
        assert!(!header.contains('⇪'), "{header}");
    }

    #[test]
    fn the_prompt_takes_the_keys_and_opens_a_web_address_on_a_phone() {
        let (console, _controls, mut asked) = wired(Kind::Iphone);
        drawn(&console, &seen());
        assert!(
            !console.key(&Input::Text("x".into())),
            "no prompt, keys are the machine's"
        );
        let at = |hit: Hit| {
            let r = console.ui().hits.iter().find(|(_, h)| *h == hit).unwrap().0;
            (i32::from(r.x), i32::from(r.y))
        };
        console.mouse(0, at(Hit::Open), false, false, None);
        assert!(console.key(&Input::Text("example.com/a".into())));
        assert!(console.key(&Input::Key(Key::Backspace)));
        assert!(text(&drawn(&console, &seen())).contains("Open › example.com/"));
        assert!(console.key(&Input::Key(Key::Enter)));
        assert_eq!(console.ui().prompt, None);
        assert_eq!(
            asked.try_recv().unwrap(),
            json!({"type": "openUrl", "url": "https://example.com/"})
        );
        // Escape closes it, and sends nothing.
        console.mouse(0, at(Hit::Open), false, false, None);
        console.key(&Input::Text("x".into()));
        console.key(&Input::Key(Key::Escape));
        assert_eq!(console.ui().prompt, None);
        assert!(asked.try_recv().is_err());
    }

    #[test]
    fn the_buttons_send_what_limruns_do() {
        let (console, mut controls, mut asked) = wired(Kind::Android);
        drawn(&console, &seen());
        let at = |hit: Hit| {
            let r = console.ui().hits.iter().find(|(_, h)| *h == hit).unwrap().0;
            (i32::from(r.x), i32::from(r.y))
        };
        // Android turns by its own setting, through adbShell: nothing on the channel.
        console.mouse(0, at(Hit::Rotate), false, false, None);
        assert!(controls.try_recv().is_err());
        console.mouse(0, at(Hit::Back), false, false, None);
        assert_eq!(controls.try_recv().unwrap(), control::key(4)[0]);
        assert_eq!(controls.try_recv().unwrap(), control::key(4)[1]);
        console.mouse(0, at(Hit::Sound), false, false, None);
        assert_eq!(
            asked.try_recv().unwrap(),
            json!({"type": "speakerAudio", "enabled": true})
        );
        assert!(console.ui().sound);
    }

    #[test]
    fn inspecting_points_at_elements_and_keeps_the_mouse_from_the_machine() {
        let (console, _controls, _asked) = wired(Kind::Iphone);
        drawn(&console, &seen());
        let at = |hit: Hit| {
            let r = console.ui().hits.iter().find(|(_, h)| *h == hit).unwrap().0;
            (i32::from(r.x), i32::from(r.y))
        };
        // The inspector hidden first: inspecting shows it.
        console.ui().inspector = Some(false);
        laid(&console);
        assert_eq!(console.ui().parts.inspector.width, 0);
        console.mouse(0, at(Hit::Inspect), false, false, None);
        assert_eq!(console.ui().tab, Tab::Element);
        laid(&console);
        assert!(console.ui().parts.inspector.width > 0);
        let tree = json!({"frame": {"x": 0, "y": 0, "width": 400, "height": 800},
            "children": [{"frame": {"x": 0, "y": 0, "width": 200, "height": 100}, "AXLabel": "Search", "type": "Button"}]});
        console.heard(
            &json!({"type": "elementTreeResult", "id": "limview-tree-1", "json": tree.to_string()}),
        );
        let p = console.ui().parts.picture;
        let middle = (i32::from(p.x + p.width / 2), i32::from(p.y + p.height / 2));
        // A tenth across and down the device's screen: on the button.
        let device = Some((0.1, 0.1));
        assert_eq!(console.mouse(0, middle, false, false, device), Chrome::Used);
        assert_eq!(console.ui().inspect.chosen, Some(0));
        let marks = console.ui().inspect.marks();
        assert_eq!(marks.len(), 2);
        assert_eq!((marks[0].width, marks[0].height), (0.5, 0.125));
        assert!(text(&drawn(&console, &seen())).contains("Search"));
        // Off again: the picture is the machine's.
        console.mouse(0, at(Hit::Inspect), false, false, None);
        assert_eq!(
            console.mouse(0, middle, false, false, device),
            Chrome::Picture
        );
        assert!(console.ui().inspect.marks().is_empty());
    }

    #[test]
    fn the_inspector_is_dragged_wider() {
        let (console, _asked) = console((200, 60));
        drawn(&console, &seen());
        let edge = console.ui().parts.inspector.x;
        let row = 20;
        console.mouse(0, (i32::from(edge), row), false, false, None);
        console.mouse(32, (150, row), false, false, None);
        console.mouse(0, (150, row), true, false, None);
        let width = console.ui().inspector_width;
        assert_eq!(width, 50);
        let area = Rect::new(0, 0, 200, 60);
        assert_eq!(arrange(area, None, width, None).inspector.width, 50);
        // The terminal made narrow mid-drag: the inspector keeps its least.
        // Its own statement: the guard is let go before `mouse` locks.
        let edge = i32::from(console.ui().parts.inspector.x);
        console.mouse(0, (edge, row), false, false, None);
        console.ui().size = (50, 60);
        console.mouse(32, (10, row), false, false, None);
        assert_eq!(console.ui().inspector_width, NARROWEST);
    }

    #[test]
    fn a_dropped_file_reads_as_its_path() {
        assert_eq!(
            dropped("/tmp/My\\ App.ipa"),
            Some(PathBuf::from("/tmp/My App.ipa"))
        );
        assert_eq!(
            dropped("'/tmp/My App.ipa' "),
            Some(PathBuf::from("/tmp/My App.ipa"))
        );
        assert_eq!(dropped("hello world"), None);
        assert_eq!(dropped("/a\n/b"), None);
        let about = About::of(Some(Kind::Android), "android_1");
        assert!(about.installs(Path::new("/x/app-debug.apk")));
        assert!(!about.installs(Path::new("/x/notes.txt")));
    }
}
