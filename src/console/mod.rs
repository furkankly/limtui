//! Limrun's console around the picture, as its web page lays it out: a
//! header with the machine's name, its id and buttons, an inspector with its
//! numbers and events, and a footer. Drawn with ratatui, each draw
//! written in one go beside the picture, which is drawn in the stage.
//!
//! Keys all go to the machine, but for the footer's prompt when it is open;
//! the console takes the mouse outside the picture, and on it while
//! inspecting. Panels hide when the terminal is too narrow for them.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::Frame;
use ratatui::buffer::CellDiffOption;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;

use crate::api::{self, Api, Request, Tunnel};
use crate::clipboard::Clipboard;
use crate::control;
use crate::desktop::{Opens, homely, open_here, place, saves, show, urls};
use crate::input::{Input, Key};
use crate::inspect::{self, Tree};
use crate::journal::{self, Event, Journal};
use crate::lim::Kind;
use crate::link::Heard;
use crate::logo;
use crate::notice;
use crate::screen::{self, Counts, Mark, Screen, Stage};
use crate::side::{self, Device, Side};
use crate::split;
use crate::theme::*;
use crate::tui::{self, Tui};

mod actions;
mod chrome;
mod connect;
mod hosted;
mod inputs;
mod inspector;
mod layout;
mod network;
mod output;
mod stats;
#[cfg(test)]
mod tests;

use actions::*;
use chrome::*;
use connect::*;
use inputs::*;
use inspector::*;
use layout::*;
use network::*;
use output::*;
use stats::*;

pub use actions::RECORDING_WAIT;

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
        self.kind.is_some_and(|k| !k.is_desktop())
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
    /// The chosen element's actions, as Limrun's viewer has them.
    Tap,
    CopySelector,
    CopyId,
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
    /// A tap at this part of the device's screen, across and down.
    Tap(f64, f64),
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
    /// The columns limtui's mark takes in the header, where the terminal
    /// says its cells' size; and whether it is drawn by tmux's cells.
    mark: Option<u16>,
    tmux: bool,
    /// Drawn in a host's pane, which gives the console no pastes.
    hosted: bool,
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
    /// Where the chosen element was clicked: where Tap taps, as in Limrun's
    /// viewer.
    chosen_at: Option<(f64, f64)>,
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

/// What the console's threads tell it, through the view.
pub enum Said {
    Side(side::Said),
    Api(api::Said),
    Event(Event),
    /// What a job on a thread of its own came to: said in the footer.
    Done(String),
    Model(String),
    /// A recording started, by its id, or why not.
    Started(Result<String, String>),
    /// A recording stopped: what to say, and where it was saved.
    Saved(String, Option<PathBuf>),
    /// An Android turned on its side or upright, or why not.
    Turned(bool, Result<(), String>),
    /// Copied on an iPhone, to copy here too.
    Copied(String),
}

/// Where the mark was shown, at what cell size, in a terminal of what size.
type Marked = (Rect, (u32, u32), (u16, u16));

/// Where the console is drawn: the terminal it runs in, or a host's pane,
/// told what to paint. Everything else is the same in both.
enum Drawn {
    Terminal(Tui),
    Host(hosted::Hosted),
}

/// The console, owned by the view: what it shows, and what it reads.
pub struct Console {
    about: About,
    ui: Ui,
    wire: Option<Wire>,
    /// What the console reads of the machine. None for the test screen.
    side: Option<Side>,
    /// What only the machine's API tells. None where Limrun shows none of it.
    api: Option<Api>,
    journal: Journal,
    events: journal::Events,
    /// An iPhone's clipboard, kept in step with this computer's.
    clipboard: Option<Clipboard>,
    screen: Screen,
    tell: crate::Tell<Said>,
    /// None once the view closes: nothing is drawn after.
    terminal: Option<Drawn>,
    /// A host's cell, in pixels: a terminal's is asked of it.
    host_cell: (u32, u32),
    /// What the picture's thread last said it did, and a cell's pixels.
    counts: Counts,
    cell: (u32, u32),
    /// The counts at the last second, and when that was.
    last: [u64; 2],
    then: Instant,
    /// Where the picture was last staged.
    placed: Option<Rect>,
    /// Where the mark was last shown, at what cell size, in a terminal of
    /// what size: a resize clears the screen, and the mark goes with it.
    marked: Option<Marked>,
    /// The cell size and columns the mark was last sent at.
    mark_sent: Option<((u32, u32), u16)>,
    /// When a tab that streams was last drawn.
    streamed: Instant,
    /// Drawn at the next turn; and the picture after, as a full clear takes
    /// it away too.
    redraw: bool,
    again: bool,
}

impl Console {
    /// The console, drawn at its first turn, which gives the screen its
    /// stage: the first picture is drawn there. `tell` takes what its
    /// threads find back to the view, for `take`.
    pub fn start(
        screen: Screen,
        journal: Journal,
        about: About,
        wire: Option<Wire>,
        tell: crate::Tell<Said>,
        hosted: bool,
    ) -> Self {
        // A host gives its room once it has drawn the pane.
        let size = if hosted {
            (80, 24)
        } else {
            screen::size().unwrap_or((80, 24))
        };
        let side = about.kind.map(|kind| {
            let tell = tell.clone();
            Side::new(
                kind,
                &about.id,
                about.reach.clone(),
                Arc::new(move |said| tell(Said::Side(said))),
            )
        });
        let mut api = about.kind.filter(|kind| Api::serves(*kind)).map(|_| {
            let tell = tell.clone();
            Api::new(
                &about.id,
                about.reach.clone(),
                Arc::new(move |said| tell(Said::Api(said))),
            )
        });
        // What is done on the device shows from the start, as on Limrun's.
        if let Some(api) = &mut api {
            api.events(journal.clone());
        }
        let mut console = Self::new(about, size, wire, side, journal, screen, tell);
        console.api = api;
        if let Some(device) = console.side.as_ref().map(Side::device) {
            let tell = console.tell.clone();
            let asked = device.clone();
            std::thread::spawn(move || {
                if let Some(model) = asked.model() {
                    tell(Said::Model(model));
                }
            });
            // An iPhone says nothing of its clipboard by itself.
            if console.about.kind == Some(Kind::Iphone) {
                let tell = console.tell.clone();
                let bring = move |text: &str| tell(Said::Copied(text.to_owned()));
                console.clipboard = Some(Clipboard::start(device, bring));
            }
        }
        console.ui.hosted = hosted;
        console.terminal = if hosted {
            hosted::hosted(size).map(Drawn::Host)
        } else {
            tui::tui(size, Some(console.screen.clone()))
                .ok()
                .map(Drawn::Terminal)
        };
        console
    }

    /// The room a host gives the console, in cells of `cell` pixels.
    pub fn room(&mut self, columns: u16, rows: u16, cell: (u32, u32)) {
        if self.ui.size != (columns, rows) || self.host_cell != cell {
            (self.ui.size, self.host_cell) = ((columns, rows), cell);
            (self.redraw, self.again) = (true, true);
        }
    }

    /// A cell's size in pixels: the host's, or as the terminal says it.
    fn cell_now(&self) -> (u32, u32) {
        if self.ui.hosted {
            self.host_cell
        } else {
            screen::cell_pixels()
        }
    }

    fn new(
        about: About,
        size: (u16, u16),
        wire: Option<Wire>,
        side: Option<Side>,
        journal: Journal,
        screen: Screen,
        tell: crate::Tell<Said>,
    ) -> Self {
        let area = Rect::new(0, 0, size.0, size.1);
        Self {
            about,
            wire,
            side,
            api: None,
            journal,
            events: journal::Events::default(),
            clipboard: None,
            screen,
            tell,
            terminal: None,
            host_cell: (0, 0),
            counts: Counts::default(),
            cell: (1, 1),
            last: [0; 2],
            then: Instant::now(),
            placed: None,
            marked: None,
            mark_sent: None,
            streamed: Instant::now(),
            redraw: true,
            again: false,
            ui: Ui {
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
                mark: None,
                tmux: screen::in_tmux(),
                hosted: false,
            },
        }
    }

    /// Whether a recording is starting or being saved: a close waits for it,
    /// so it is never stopped twice, nor left to start after the view is
    /// gone. Asked as the view closes, which it marks: a stop asked while it
    /// waits ends the view at once.
    pub fn recorder_busy(&self) -> bool {
        tui::ending();
        self.ui.recorder_busy
    }

    /// Draws nothing more: the view is closing. A recording it started is
    /// saved first, as Record would: a recording left running could not be
    /// stopped by a later view. What became of it, to say.
    pub fn stop(&mut self) -> Option<String> {
        // Saving may take minutes: a stop asked meanwhile ends the view at once.
        tui::ending();
        let device = self.side.as_ref().map(Side::device);
        let saved = device.and_then(|device| {
            if self.ui.recorder_busy {
                return Some(
                    "error: the recording was still starting or saving; it may run on, on the machine"
                        .to_owned(),
                );
            }
            let (id, _) = self.ui.recording.clone()?;
            self.ui.busy = Some("Saving the recording…".into());
            self.redraw = true;
            self.tick();
            Some(save(&device, &self.about.id, &id).0)
        });
        self.terminal = None;
        if let Some(side) = &mut self.side {
            side.stop();
        }
        if let Some(api) = &mut self.api {
            api.stop();
        }
        saved
    }

    /// Takes in what one of its threads found.
    pub fn take(&mut self, said: Said) {
        match said {
            Said::Side(said) => {
                if let Some(side) = &mut self.side {
                    side.take(said);
                }
            }
            Said::Api(said) => {
                if let Some(api) = &mut self.api {
                    api.take(said);
                }
            }
            Said::Event(event) => self.events.push(event),
            Said::Done(said) => self.done(&said),
            Said::Model(model) => {
                self.ui.model = Some(model);
                self.redraw = true;
            }
            Said::Started(started) => {
                self.ui.recorder_busy = false;
                match started {
                    Ok(id) => {
                        self.ui.recording = Some((id, Instant::now()));
                        self.done("Recording");
                    }
                    Err(e) => self.done(&format!("error: could not start a recording: {e}")),
                }
            }
            Said::Saved(said, saved) => {
                self.ui.recorder_busy = false;
                self.ui.busy = None;
                match saved {
                    Some(path) => {
                        self.ui.recording = None;
                        // Opened at once, as a screenshot is: it was asked for.
                        let said = match show(&path) {
                            Ok(()) => said,
                            Err(e) => format!("error: {said}, but could not open it: {e}"),
                        };
                        self.flash_to(&said, Opens::File(path));
                    }
                    None => self.flash(&said),
                }
            }
            Said::Turned(sideways, turned) => {
                self.ui.turning = false;
                match turned {
                    Ok(()) => {
                        self.ui.turned = sideways;
                        self.journal.note("turned the device");
                    }
                    Err(e) => self.flash(&format!("error: could not turn it: {e}")),
                }
            }
            Said::Copied(text) => {
                if self.copy(&text) {
                    self.flash("Copied from the device's clipboard");
                }
            }
        }
    }

    /// Puts text on this computer's clipboard: whether it was put there. A
    /// host is asked to, as it reaches the clipboard wherever it runs.
    fn copy(&self, text: &str) -> bool {
        if self.ui.hosted {
            self.screen.write(hosted::copy(text).into_bytes());
            return true;
        }
        screen::copy(text, &|sequence| self.screen.write_through(sequence))
    }

    /// What the picture's thread did: drawn, and how the picture lies.
    pub fn painted(&mut self, counts: Counts, cell: (u32, u32)) {
        (self.counts, self.cell) = (counts, cell);
    }

    /// A screenshot saved, or why not: said, and opened at once, as the
    /// person asked for it.
    pub fn shot(&mut self, path: &Path, saved: Result<bool, String>) {
        let said = match &saved {
            Ok(true) => {
                self.journal
                    .note(&format!("screenshot saved: {}", homely(path)));
                match show(path) {
                    Ok(()) => format!("Screenshot saved: {}", homely(path)),
                    Err(e) => format!("error: saved {}, but could not open it: {e}", homely(path)),
                }
            }
            Ok(false) => {
                self.journal.note("error: no picture to save yet");
                "No picture to save yet".to_owned()
            }
            Err(e) => {
                let said = format!("error: could not save the screenshot: {e}");
                self.journal.note(&said);
                said
            }
        };
        self.ui.flash = Some((said, Instant::now()));
        // Its path opens it again, with a click.
        self.ui.flash_opens = matches!(saved, Ok(true)).then(|| Opens::File(path.to_owned()));
        self.redraw = true;
    }

    /// Says something in the footer for a while, and in the events.
    fn flash(&mut self, said: &str) {
        let mut chars = said.chars();
        let first = chars.next().map(|c| c.to_lowercase().to_string());
        self.journal
            .note(&(first.unwrap_or_default() + chars.as_str()));
        self.ui.flash = Some((said.to_owned(), Instant::now()));
        self.ui.flash_opens = None;
        self.redraw = true;
    }

    /// Says something that a click on it opens.
    fn flash_to(&mut self, said: &str, opens: Opens) {
        self.flash(said);
        self.ui.flash_opens = Some(opens);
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
    pub fn link(&mut self, link: Link) {
        let ui = &mut self.ui;
        if link == Link::Reconnecting {
            // Nothing is measured till it is back.
            (ui.asking, ui.how) = (false, None);
        }
        if ui.link != link {
            ui.link = link;
            ui.shown_when_lost = None;
            self.redraw = true;
        }
    }

    /// What the machine says besides the connection's own.
    pub fn heard(&mut self, heard: Heard) {
        let ui = &mut self.ui;
        let message = match heard {
            Heard::Asking(open) => {
                ui.asking = open;
                return;
            }
            Heard::How(how) => {
                ui.dropped_there += how["dropped"].as_u64().unwrap_or(0);
                ui.how = Some(how);
                return;
            }
            Heard::Sound(comes) => {
                ui.sound_comes = Some(comes);
                // No Sound to click where none comes.
                if !comes {
                    ui.sound = false;
                }
                self.redraw = true;
                return;
            }
            Heard::Said(text) => {
                self.flash(&text);
                return;
            }
            Heard::Machine(message) => message,
        };
        let message = &message;
        if let Some(answer) = inspect::answer(message) {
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
            self.marked();
            return;
        }
        if message["type"] == "clipboardChanged"
            && let Some(text) = message["text"].as_str()
            && self.copy(text)
        {
            self.flash("Copied from the device's clipboard");
        }
    }

    /// The inspector's boxes changed: drawn over the picture.
    fn marked(&mut self) {
        self.screen.marks(self.ui.inspect.marks());
        self.redraw = true;
    }

    /// Tells of an app that crashed, by a notification: the device's log is
    /// read for it from the start.
    fn crashes(&mut self) {
        let Some(side) = self.side.as_mut().filter(|s| s.watches_crashes()) else {
            return;
        };
        // Started, and started again a while after it ends.
        side.logs();
        let on = self.ui.model.clone().unwrap_or(self.about.name.to_owned());
        for app in side.crashes() {
            let said = format!("{app} crashed on the {on}");
            if self.ui.hosted {
                self.screen
                    .write(hosted::notice("App crashed", &said).into_bytes());
            } else {
                notice::notify("App crashed", &said, &|sequence| {
                    self.screen.write_through(sequence)
                });
            }
            self.journal.note(&format!("error: {app} crashed"));
        }
    }

    /// A turn of the view's loop: draws what changed, each second's numbers,
    /// and the terminal's new size.
    pub fn tick(&mut self) {
        // Said should the view end at once while it closes.
        tui::recording(self.ui.recording.is_some() || self.ui.recorder_busy);
        let Some(mut terminal) = self.terminal.take() else {
            return;
        };
        self.turn(&mut terminal);
        self.terminal = Some(terminal);
    }

    fn turn(&mut self, terminal: &mut Drawn) {
        let mut redraw = std::mem::take(&mut self.redraw);
        let mut again = std::mem::take(&mut self.again);
        let fitted = match terminal {
            Drawn::Terminal(t) => tui::fit(t, &mut self.ui.size),
            Drawn::Host(t) => {
                // Drawn anew at the host's room: a buffer in memory is made
                // at its size.
                let (columns, rows) = self.ui.size;
                let area = t.backend().buffer().area;
                let resized = (area.width, area.height) != (columns, rows);
                if resized && let Some(new) = hosted::hosted((columns, rows)) {
                    *t = new;
                }
                resized
            }
        };
        if fitted {
            (redraw, again) = (true, true);
        }
        let mark = logo::columns(self.cell_now());
        if mark != self.ui.mark {
            (self.ui.mark, redraw) = (mark, true);
        }
        if self
            .ui
            .flash
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() > FLASH)
        {
            (self.ui.flash, redraw) = (None, true);
        }
        let counts = &self.counts;
        let now = [counts.shown, counts.refused + counts.unanswered];
        if self.then.elapsed() >= Duration::from_secs(1) {
            self.crashes();
            let by = |i: usize| now[i] - self.last[i];
            let ui = &mut self.ui;
            if ui.seconds.len() == SECONDS {
                ui.seconds.pop_front();
            }
            let there = std::mem::take(&mut ui.dropped_there);
            ui.seconds.push_back(Second {
                fps: by(0) as f64 / self.then.elapsed().as_secs_f64(),
                dropped: by(1) + there,
            });
            (self.last, self.then, redraw) = (now, Instant::now(), true);
        }
        let shown = self.counts.shown;
        let ui = &mut self.ui;
        if ui.link == Link::Reconnecting {
            match ui.shown_when_lost {
                None => ui.shown_when_lost = Some(shown),
                // A picture of the new connection's: a still screen sends
                // one, when asked.
                Some(then) if shown > then => {
                    (ui.link, ui.shown_when_lost, redraw) = (Link::Running, None, true);
                    self.journal.note("connected again");
                    // A new connection starts muted.
                    if ui.sound {
                        self.ask(json!({ "type": "speakerAudio", "enabled": true }));
                    }
                }
                Some(_) => {}
            }
        }
        let ui = &mut self.ui;
        if !ui.picturing && shown > 0 {
            // What the stage said goes, under the picture.
            (ui.picturing, redraw, again) = (true, true, true);
            self.journal.note("connected");
        }
        let ui = &mut self.ui;
        let picture = self.counts.picture;
        let fit = (picture.0 > 0).then_some(Fit {
            shape: picture,
            cell: self.cell,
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
            let asked = ui.inspect.asked;
            self.ask(inspect::ask(iphone, asked));
        }
        let ui = &mut self.ui;
        // What streams in shows as it comes.
        let streams = matches!(
            ui.tab,
            Tab::Logs | Tab::Perf | Tab::Console | Tab::Network | Tab::Events | Tab::Connect
        );
        if streams && self.streamed.elapsed() > Duration::from_millis(400) {
            (redraw, self.streamed) = (true, Instant::now());
            // The apps, listed again now and then while they are shown.
            if ui.tab == Tab::Console
                && let Some(side) = &mut self.side
            {
                {
                    side.installed();
                };
            }
        }
        let ui = &mut self.ui;
        if self.placed != Some(ui.parts.picture) {
            self.placed = Some(ui.parts.picture);
            let p = ui.parts.picture;
            self.screen.stage(Some(Stage {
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
                events: self.events.last(area.height.into()),
                device: self.counts.device,
            };
            let mut drawing = Drawing::default();
            let (about, ui, side, api) =
                (&self.about, &self.ui, self.side.as_ref(), self.api.as_ref());
            let draws = |f: &mut Frame| drawing = draw(f, about, ui, &seen, side, api);
            match terminal {
                Drawn::Terminal(t) => {
                    let _ = t.draw(draws);
                    self.show_mark(drawing.mark);
                }
                Drawn::Host(t) => {
                    // Drawn in memory, which cannot fail.
                    let Ok(done) = t.draw(draws);
                    let line = hosted::chrome(done.buffer, drawing.mark);
                    self.send_mark(drawing.mark);
                    self.screen.write(line.into_bytes());
                }
            }
            let ui = &mut self.ui;
            (ui.hits, ui.rows, ui.links) = (drawing.hits, drawing.rows, drawing.links);
        }
        if again {
            self.screen.again();
        }
    }
}

impl Console {
    /// Sends a host limtui's mark where it was not yet sent at this size:
    /// each drawing says where it goes.
    fn send_mark(&mut self, at: Option<Rect>) {
        let cell = self.host_cell;
        if let Some(at) = at
            && self.mark_sent != Some((cell, at.width))
        {
            self.screen.write(hosted::mark(cell, at.width).into_bytes());
            self.mark_sent = Some((cell, at.width));
        }
    }

    /// Shows limtui's mark over the cells the header left it, after the
    /// text there: sent where it was not yet at this size, placed where it
    /// moved, and taken away where the header has no room for it.
    fn show_mark(&mut self, at: Option<Rect>) {
        let cell = screen::cell_pixels();
        let now = at.map(|at| (at, cell, self.ui.size));
        if now == self.marked {
            return;
        }
        match at {
            Some(at) => {
                if self.mark_sent != Some((cell, at.width)) {
                    for piece in logo::send(cell, at.width) {
                        self.screen.write_through(&piece);
                    }
                    self.mark_sent = Some((cell, at.width));
                }
                let place = logo::place(at.x, at.y, at.width, self.ui.tmux);
                self.screen.write_through(&place);
            }
            None => self.screen.write_through(&logo::hide()),
        }
        self.marked = now;
    }
}

/// `path`, or, where a file is there already or this program named it
/// before, the same with `-2`, `-3`… before its extension: no save takes an
/// earlier one's place, though two are asked for in one second.
pub(crate) fn unused(path: PathBuf) -> PathBuf {
    static NAMED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
    let mut named = NAMED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let taken = |p: &PathBuf| p.exists() || named.contains(p);
    let mut found = path.clone();
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let extension = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let mut n = 1;
    while taken(&found) {
        n += 1;
        found = path.with_file_name(format!("{stem}-{n}{extension}"));
    }
    named.push(found.clone());
    found
}
