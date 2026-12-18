//! Limrun's console around the picture, as its web page lays it out: a
//! sidebar, a header with the machine's name and buttons, an inspector with
//! its numbers and events, and a footer. Drawn with ratatui, each draw
//! written in one go beside the picture, which is drawn in the stage.
//!
//! Keys all go to the machine; the console takes the mouse outside the
//! picture. Panels hide when the terminal is too narrow for them.

use std::collections::VecDeque;
use std::io::Write;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use ratatui::backend::CrosstermBackend;
use ratatui::buffer::CellDiffOption;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};
use ratatui::{Frame, Terminal, TerminalOptions, Viewport};

use crate::journal::{self, Event, Journal};
use crate::lim::Kind;
use crate::screen::{self, Screen, Stage};

// The console's look: a warm light page, white panels, Limrun's orange.
const PAGE: Color = Color::Rgb(0xF5, 0xF4, 0xF0);
const PANEL: Color = Color::Rgb(0xFF, 0xFF, 0xFF);
const STAGE: (u8, u8, u8) = (0xEF, 0xED, 0xE8);
const LINE: Color = Color::Rgb(0xE3, 0xE0, 0xD8);
const TEXT: Color = Color::Rgb(0x1B, 0x1B, 0x1B);
const MUTED: Color = Color::Rgb(0x6E, 0x6B, 0x66);
const FAINT: Color = Color::Rgb(0xA2, 0x9F, 0x98);
const ACCENT: Color = Color::Rgb(0xF0, 0x59, 0x2A);
const RUNNING: Color = Color::Rgb(0x1E, 0x9E, 0x5A);
const WAITING: Color = Color::Rgb(0xC9, 0x8A, 0x12);
const STOPPED: Color = Color::Rgb(0xC0, 0x39, 0x2B);
const SELECTED: Color = Color::Rgb(0xE9, 0xE6, 0xDF);

const SIDEBAR: u16 = 24;
const INSPECTOR: u16 = 38;
const HEADER: u16 = 3;
const FOOTER: u16 = 1;
/// From these widths the sidebar and the inspector fit beside a picture.
const SIDEBAR_FROM: u16 = 110;
const INSPECTOR_FROM: u16 = 90;
/// Below these there is no console, only the picture.
const SMALLEST: (u16, u16) = (40, 14);
/// The seconds the Stats tab shows.
const SECONDS: usize = 30;
/// How long the footer says what was done.
const FLASH: Duration = Duration::from_secs(4);
const SPARK: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

fn color((r, g, b): (u8, u8, u8)) -> Color {
    Color::Rgb(r, g, b)
}

/// What the machine is called, and whether it has a home button.
#[derive(Clone, Debug)]
pub struct About {
    pub name: &'static str,
    pub id: String,
    pub home: bool,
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
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tab {
    Stats,
    Events,
}

/// What can be clicked.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Home,
    Screenshot,
    Sidebar,
    Inspector,
    Close,
    Tab(Tab),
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
    sidebar: Rect,
    header: Rect,
    stage: Rect,
    /// The stage less a margin: the room the picture is fitted in.
    picture: Rect,
    inspector: Rect,
    footer: Rect,
}

fn parts(area: Rect, sidebar: bool, inspector: bool) -> Parts {
    if area.width < SMALLEST.0 || area.height < SMALLEST.1 {
        return Parts {
            stage: area,
            picture: area,
            ..Parts::default()
        };
    }
    let side = if sidebar && area.width >= SIDEBAR_FROM {
        SIDEBAR
    } else {
        0
    };
    let inspect = if inspector && area.width >= INSPECTOR_FROM {
        INSPECTOR
    } else {
        0
    };
    let [body, footer] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(FOOTER)]).areas(area);
    let [sidebar, main] =
        Layout::horizontal([Constraint::Length(side), Constraint::Min(0)]).areas(body);
    let [header, below] =
        Layout::vertical([Constraint::Length(HEADER), Constraint::Min(0)]).areas(main);
    let [stage, inspector] =
        Layout::horizontal([Constraint::Min(0), Constraint::Length(inspect)]).areas(below);
    Parts {
        sidebar,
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

/// The parts, with each panel shown as asked or, where not asked, where the
/// picture stays nearly as large beside it. The inspector is wanted first.
fn arrange(area: Rect, sidebar: Option<bool>, inspector: Option<bool>, fit: Option<Fit>) -> Parts {
    let largest = parts(area, false, false).picture;
    let keeps = |p: Parts| {
        fit.is_none_or(|fit| fit.scale(p.picture) >= (1.0 - GIVEN_UP) * fit.scale(largest))
    };
    let inspector = inspector.unwrap_or_else(|| keeps(parts(area, false, true)));
    let sidebar = sidebar.unwrap_or_else(|| keeps(parts(area, true, inspector)));
    parts(area, sidebar, inspector)
}

/// A second's numbers.
#[derive(Clone, Copy, Default, Debug)]
struct Second {
    fps: f64,
    dropped: u64,
    draw_ms: f64,
    terminal_ms: f64,
}

struct Ui {
    size: (u16, u16),
    /// Shown or hidden by a click; until then, as there is room.
    sidebar: Option<bool>,
    inspector: Option<bool>,
    fit: Option<Fit>,
    tab: Tab,
    hover: Option<Hit>,
    /// Whether a picture has been drawn: its cells are the picture's then.
    picturing: bool,
    seconds: VecDeque<Second>,
    /// Said in the footer for a while, in place of the hint.
    flash: Option<(String, Instant)>,
    parts: Parts,
    hits: Vec<(Rect, Hit)>,
}

/// What a draw shows besides the console's own state.
struct Seen {
    events: Vec<Event>,
    /// The device's screen, and its picture with the frame.
    sizes: ((u32, u32), (u32, u32)),
    tmux: bool,
}

enum Ask {
    Redraw,
    Screenshot,
}

pub struct Console {
    about: About,
    ui: Mutex<Ui>,
    asks: Sender<Ask>,
    /// Set once the view closes: nothing is drawn after.
    stopped: Mutex<bool>,
}

/// What ratatui writes, held and written to the terminal in one go when it
/// flushes, so no picture lands in the middle of it.
struct Held(Vec<u8>);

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

impl Console {
    /// Draws the console and gives the screen its stage, so the first
    /// picture is drawn there; then keeps it drawn.
    pub fn start(screen: Arc<Screen>, journal: Arc<Journal>, about: About) -> Arc<Self> {
        let size = screen::size().unwrap_or((80, 24));
        let (asks, asked) = channel();
        let console = Arc::new(Self::new(about, size, asks));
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

    fn new(about: About, size: (u16, u16), asks: Sender<Ask>) -> Self {
        let area = Rect::new(0, 0, size.0, size.1);
        Self {
            about,
            ui: Mutex::new(Ui {
                size,
                sidebar: None,
                inspector: None,
                fit: None,
                tab: Tab::Stats,
                hover: None,
                picturing: false,
                seconds: VecDeque::new(),
                flash: None,
                parts: parts(area, true, true),
                hits: vec![],
            }),
            asks,
            stopped: Mutex::new(false),
        }
    }

    fn ui(&self) -> MutexGuard<'_, Ui> {
        self.ui.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Draws nothing more: the view is closing.
    pub fn stop(&self) {
        *self.stopped.lock().unwrap_or_else(|e| e.into_inner()) = true;
    }

    /// The mouse at a cell. `dragging`: a button went down on the picture,
    /// and the machine has the mouse till it comes up.
    pub fn mouse(
        &self,
        code: u16,
        (column, row): (i32, i32),
        released: bool,
        dragging: bool,
    ) -> Chrome {
        if dragging {
            return Chrome::Picture;
        }
        let inside = |r: &Rect| {
            (i32::from(r.x)..i32::from(r.right())).contains(&column)
                && (i32::from(r.y)..i32::from(r.bottom())).contains(&row)
        };
        let mut ui = self.ui();
        let hit = if inside(&ui.parts.picture) {
            None
        } else {
            ui.hits.iter().find(|(r, _)| inside(r)).map(|(_, hit)| *hit)
        };
        if ui.hover != hit {
            ui.hover = hit;
            let _ = self.asks.send(Ask::Redraw);
        }
        if inside(&ui.parts.picture) {
            return Chrome::Picture;
        }
        // The left button going down; not a move, nor the wheel.
        let pressed = code & (32 | 64) == 0 && code & 3 == 0 && !released;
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
            Some(Hit::Sidebar) => ui.sidebar = Some(ui.parts.sidebar.width == 0),
            Some(Hit::Inspector) => ui.inspector = Some(ui.parts.inspector.width == 0),
            Some(Hit::Tab(tab)) => ui.tab = tab,
            None => return Chrome::Used,
        }
        let _ = self.asks.send(Ask::Redraw);
        Chrome::Used
    }

    /// Draws when asked, each second, and when the terminal's size changes.
    fn keep(&self, mut terminal: Drawn, asked: Receiver<Ask>, screen: &Screen, journal: &Journal) {
        let stats = &screen.stats;
        let count = || {
            [
                stats.shown.load(Relaxed),
                stats.refused.load(Relaxed) + stats.unanswered.load(Relaxed),
                stats.prepare_us.load(Relaxed),
                stats.terminal_us.load(Relaxed),
            ]
        };
        let (mut last, mut then) = (count(), Instant::now());
        let mut placed = None;
        let mut first = true;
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
                let now = count();
                let by = |i: usize| now[i] - last[i];
                let each = |i: usize| by(i) as f64 / by(0).max(1) as f64 / 1000.0;
                if ui.seconds.len() == SECONDS {
                    ui.seconds.pop_front();
                }
                ui.seconds.push_back(Second {
                    fps: by(0) as f64 / then.elapsed().as_secs_f64(),
                    dropped: by(1),
                    draw_ms: each(2),
                    terminal_ms: each(3),
                });
                (last, then, redraw) = (now, Instant::now(), true);
            }
            if !ui.picturing && stats.shown.load(Relaxed) > 0 {
                // What the stage said goes, under the picture.
                (ui.picturing, redraw, again) = (true, true, true);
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
            ui.parts = arrange(area, ui.sidebar, ui.inspector, ui.fit);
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
                    sizes: *stats.sizes.lock().unwrap_or_else(|e| e.into_inner()),
                    tmux: std::env::var_os("TMUX").is_some(),
                };
                let stopped = self.stopped.lock().unwrap_or_else(|e| e.into_inner());
                if *stopped {
                    return;
                }
                let mut hits = vec![];
                let _ = terminal.draw(|f| hits = draw(f, &self.about, &ui, &seen));
                ui.hits = hits;
            }
            drop(ui);
            if again {
                screen.again();
            }
            if let Some(Ask::Screenshot) = ask {
                let name = format!("limview-{}-{}.png", self.about.id, journal::stamp());
                let path = std::env::current_dir().unwrap_or_default().join(name);
                screen.screenshot(path.clone());
                screen.again();
                let said = if path.exists() {
                    journal.note(&format!("screenshot saved: {}", path.display()));
                    format!(
                        "Screenshot saved: {name}",
                        name = path.file_name().unwrap_or_default().to_string_lossy()
                    )
                } else {
                    journal.note("error: no picture to save yet");
                    "No picture to save yet".to_owned()
                };
                self.ui().flash = Some((said, Instant::now()));
                let _ = self.asks.send(Ask::Redraw);
            }
        }
    }
}

/// Draws it all, and says where what can be clicked is.
fn draw(f: &mut Frame, about: &About, ui: &Ui, seen: &Seen) -> Vec<(Rect, Hit)> {
    let p = ui.parts;
    let mut hits = vec![];
    let fg = |c: Color| Style::new().fg(c);
    if p.header.height > 0 {
        f.render_widget(Block::new().style(Style::new().bg(PAGE)), f.area());
        sidebar(f, about, p.sidebar);
        header(f, about, ui, &mut hits);
        f.render_widget(Block::new().style(Style::new().bg(color(STAGE))), p.stage);
        if p.inspector.width > 0 {
            inspector(f, ui, seen, &mut hits);
        }
        let latest = ui
            .seconds
            .back()
            .map_or(String::new(), |s| format!("{:.0} fps ", s.fps));
        let hint = if p.footer.width > 80 {
            " Click the screen to use it · keys go to the machine · Ctrl+Q closes"
        } else {
            " Keys go to the machine · Ctrl+Q closes"
        };
        f.render_widget(Block::new().style(Style::new().bg(PANEL)), p.footer);
        let said = match &ui.flash {
            Some((said, _)) => Span::styled(format!(" {said}"), fg(ACCENT)),
            None => Span::styled(hint, fg(MUTED)),
        };
        f.render_widget(Paragraph::new(said), p.footer);
        f.render_widget(Line::styled(latest, fg(FAINT)).right_aligned(), p.footer);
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
    hits
}

fn sidebar(f: &mut Frame, about: &About, area: Rect) {
    if area.width == 0 {
        return;
    }
    let block = Block::new()
        .borders(Borders::RIGHT)
        .border_style(Style::new().fg(LINE));
    let inner = block.inner(area).inner(Margin::new(1, 0));
    f.render_widget(block, area);
    let row = |n: u16, height: u16| Rect {
        y: inner.y + n,
        height: height.min(inner.height.saturating_sub(n)),
        ..inner
    };
    let logo = Line::from(vec![
        Span::styled("⬡ ", Style::new().fg(ACCENT)),
        Span::styled("Limrun", Style::new().fg(TEXT).add_modifier(Modifier::BOLD)),
    ]);
    f.render_widget(logo, row(1, 1));
    f.render_widget(Span::styled("VIEWING", Style::new().fg(FAINT)), row(3, 1));
    let chosen = row(5, 1);
    f.render_widget(Block::new().style(Style::new().bg(SELECTED)), chosen);
    let name = Line::from(vec![
        Span::styled("▌ ", Style::new().fg(ACCENT)),
        Span::styled(about.name, Style::new().fg(TEXT)),
    ]);
    f.render_widget(name, chosen);
    let id = Paragraph::new(Span::styled(about.id.as_str(), Style::new().fg(MUTED)))
        .wrap(Wrap { trim: false });
    f.render_widget(id, row(6, 3).inner(Margin::new(1, 0)));
    if inner.height > 10 {
        let last = row(inner.height - 1, 1);
        f.render_widget(Span::styled("limview", Style::new().fg(FAINT)), last);
    }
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
    let (dot, word) = if ui.picturing {
        (RUNNING, "Running")
    } else {
        (WAITING, "Connecting")
    };
    let name = Line::from(vec![
        Span::styled(
            about.name,
            Style::new().fg(TEXT).add_modifier(Modifier::BOLD),
        ),
        Span::styled("  ● ", Style::new().fg(dot)),
        Span::styled(word, Style::new().fg(MUTED)),
    ]);
    let room = line.width.saturating_sub(name.width() as u16 + 2);
    f.render_widget(name, line);

    let mut icons = vec![];
    if about.home {
        icons.push((Hit::Home, "⌂", "Home", false));
    }
    icons.push((Hit::Screenshot, "◉", "Screenshot", false));
    if ui.size.0 >= SIDEBAR_FROM {
        icons.push((Hit::Sidebar, "▤", "Sidebar", ui.parts.sidebar.width > 0));
    }
    if ui.size.0 >= INSPECTOR_FROM {
        icons.push((
            Hit::Inspector,
            "▣",
            "Inspector",
            ui.parts.inspector.width > 0,
        ));
    }
    icons.push((Hit::Close, "✕", "Close", false));
    // With their names where they all fit; a glyph alone where not.
    let named: u16 = icons.iter().map(|i| i.2.len() as u16 + 5).sum();
    let short: u16 = icons.iter().map(|_| 4).sum();
    if short > room {
        return;
    }
    let mut x = line.right();
    for (hit, glyph, label, on) in icons.into_iter().rev() {
        let text = if named <= room {
            format!(" {glyph} {label} ")
        } else {
            format!(" {glyph} ")
        };
        let width = Line::raw(text.as_str()).width() as u16;
        x -= width;
        let at = Rect::new(x, line.y, width, 1);
        let lit = on || ui.hover == Some(hit);
        let style = Style::new()
            .fg(if hit == Hit::Close && ui.hover == Some(hit) {
                STOPPED
            } else {
                TEXT
            })
            .bg(if lit { SELECTED } else { PAGE });
        f.render_widget(Span::styled(text, style), at);
        hits.push((at, hit));
        x -= 1;
    }
}

fn inspector(f: &mut Frame, ui: &Ui, seen: &Seen, hits: &mut Vec<(Rect, Hit)>) {
    let area = ui.parts.inspector;
    let block = Block::new()
        .borders(Borders::LEFT)
        .border_style(Style::new().fg(LINE))
        .style(Style::new().bg(PANEL));
    let inner = block.inner(area);
    f.render_widget(block, area);
    let fg = |c: Color| Style::new().fg(c);

    let mut x = inner.x + 1;
    for (tab, name) in [(Tab::Stats, "Stats"), (Tab::Events, "Events")] {
        let at = Rect::new(x, inner.y + 1, name.len() as u16, 1);
        let style = if ui.tab == tab {
            fg(TEXT).add_modifier(Modifier::UNDERLINED | Modifier::BOLD)
        } else if ui.hover == Some(Hit::Tab(tab)) {
            fg(TEXT)
        } else {
            fg(MUTED)
        };
        f.render_widget(Span::styled(name, style), at);
        hits.push((at, Hit::Tab(tab)));
        x += name.len() as u16 + 3;
    }
    let rule = Rect::new(inner.x, inner.y + 2, inner.width, 1);
    f.render_widget(Span::styled("─".repeat(inner.width.into()), fg(LINE)), rule);
    let body = Rect {
        y: inner.y + 3,
        height: inner.height.saturating_sub(3),
        ..inner
    }
    .inner(Margin::new(1, 0));

    match ui.tab {
        Tab::Stats => stats(f, ui, seen, body),
        Tab::Events => {
            let room = usize::from(body.height.saturating_sub(1));
            let events = &seen.events[seen.events.len().saturating_sub(room)..];
            let lines: Vec<Line> = if events.is_empty() {
                vec![Line::styled("No events yet", fg(FAINT))]
            } else {
                events
                    .iter()
                    .map(|e| {
                        Line::from(vec![
                            Span::styled(format!("{} ", e.at), fg(FAINT)),
                            Span::styled(e.text.as_str(), fg(if e.error { STOPPED } else { TEXT })),
                        ])
                    })
                    .collect()
            };
            let below = Rect {
                y: body.y + 1,
                height: body.height.saturating_sub(1),
                ..body
            };
            f.render_widget(Paragraph::new(lines), below);
        }
    }
}

fn stats(f: &mut Frame, ui: &Ui, seen: &Seen, body: Rect) {
    let fg = |c: Color| Style::new().fg(c);
    let mut lines = vec![];
    let title = Line::from(vec![Span::styled(
        "Playback stats",
        fg(TEXT).add_modifier(Modifier::BOLD),
    )]);
    lines.push(title);
    let size = |(w, h): (u32, u32)| {
        if w == 0 {
            "—".to_owned()
        } else {
            format!("{w}×{h}")
        }
    };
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
    let (device, picture) = seen.sizes;
    pair(
        &mut lines,
        ("Picture", size(picture)),
        ("Device", size(device)),
    );
    let drawn = if seen.tmux {
        "kitty, via tmux"
    } else {
        "kitty"
    };
    pair(
        &mut lines,
        ("Drawn with", drawn.to_owned()),
        ("Pixels through", "shared memory".to_owned()),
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
    let ms = |n: Option<f64>| n.map_or("—".to_owned(), |n| format!("{n:.1} ms"));
    let dropped: u64 = ui.seconds.iter().map(|s| s.dropped).sum();
    pair(
        &mut lines,
        (
            "Last second",
            latest.map_or("—".to_owned(), |s| format!("{:.0} fps", s.fps)),
        ),
        ("Dropped (30 s)", dropped.to_string()),
    );
    let drawing = latest.filter(|s| s.fps > 0.0);
    pair(
        &mut lines,
        ("Draw time", ms(drawing.map(|s| s.draw_ms))),
        (
            "Terminal",
            // tmux answers for no picture.
            if seen.tmux {
                "untold (tmux)".to_owned()
            } else {
                ms(drawing.map(|s| s.terminal_ms))
            },
        ),
    );
    let p = ui.parts.picture;
    pair(
        &mut lines,
        ("Room", format!("{}×{} cells", p.width, p.height)),
        ("", String::new()),
    );
    let below = Rect {
        y: body.y + 1,
        height: body.height.saturating_sub(1),
        ..body
    };
    let used = lines.len() as u16 + 1;
    f.render_widget(Paragraph::new(lines), below);
    let note = "Draw time is limview's: scaling, colours and the frame. Terminal is from the picture sent to the terminal's answer.";
    let under = Rect {
        y: below.y + used,
        height: below.height.saturating_sub(used),
        ..below
    };
    f.render_widget(
        Paragraph::new(Span::styled(note, fg(FAINT))).wrap(Wrap { trim: true }),
        under,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;

    fn console(size: (u16, u16)) -> (Console, Receiver<Ask>) {
        let (asks, asked) = channel();
        let about = About::of(Some(Kind::Iphone), "ios_euca_01example");
        (Console::new(about, size, asks), asked)
    }

    fn drawn(console: &Console, seen: &Seen) -> ratatui::buffer::Buffer {
        let mut ui = console.ui();
        let mut terminal = Terminal::new(TestBackend::new(ui.size.0, ui.size.1)).unwrap();
        let mut hits = vec![];
        // The frame's own: skipped cells never reach the backend.
        let buffer = terminal
            .draw(|f| hits = draw(f, &console.about, &ui, seen))
            .unwrap()
            .buffer
            .clone();
        ui.hits = hits;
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
            sizes: ((1206, 2622), (546, 1190)),
            tmux: false,
        }
    }

    #[test]
    fn panels_hide_where_there_is_no_room_for_them() {
        let wide = parts(Rect::new(0, 0, 140, 80), true, true);
        assert_eq!(
            (wide.sidebar.width, wide.inspector.width),
            (SIDEBAR, INSPECTOR)
        );
        assert_eq!(
            wide.picture,
            Rect::new(
                SIDEBAR + 2,
                HEADER + 1,
                140 - SIDEBAR - INSPECTOR - 4,
                80 - HEADER - FOOTER - 2
            )
        );
        let split = parts(Rect::new(0, 0, 70, 50), true, true);
        assert_eq!((split.sidebar.width, split.inspector.width), (0, 0));
        assert_eq!(
            split.picture,
            Rect::new(2, HEADER + 1, 66, 50 - HEADER - FOOTER - 2)
        );
        let hidden = parts(Rect::new(0, 0, 140, 80), false, false);
        assert_eq!(hidden.picture.width, 136);
        let tiny = parts(Rect::new(0, 0, 30, 10), true, true);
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
        let shown = |p: Parts| (p.sidebar.width > 0, p.inspector.width > 0);
        // Tall and narrow: the inspector costs it 5%, the sidebar much more.
        let pane = Rect::new(0, 0, 117, 88);
        assert_eq!(shown(arrange(pane, None, None, phone)), (false, true));
        // Wide: room for both.
        assert_eq!(
            shown(arrange(Rect::new(0, 0, 220, 60), None, None, phone)),
            (true, true)
        );
        // A click has the last word.
        assert_eq!(
            shown(arrange(pane, Some(true), Some(false), phone)),
            (true, false)
        );
        // Before a picture, as wide as allows.
        assert_eq!(shown(arrange(pane, None, None, None)), (true, true));
    }

    #[test]
    fn it_reads_as_limruns_console() {
        let (console, _asked) = console((140, 40));
        let shown = text(&drawn(&console, &seen()));
        for words in [
            "Limrun",
            "VIEWING",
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
        assert_eq!(console.mouse(0, middle, false, false), Chrome::Picture);
        assert_eq!(console.mouse(0, at(Hit::Close), false, false), Chrome::Quit);
        assert_eq!(console.mouse(0, at(Hit::Home), false, false), Chrome::Home);
        // Released, or moved over, it does nothing but light up.
        assert_eq!(console.mouse(0, at(Hit::Home), true, false), Chrome::Used);
        assert_eq!(
            console.mouse(32 + 3, at(Hit::Home), false, false),
            Chrome::Used
        );
        assert_eq!(console.ui().hover, Some(Hit::Home));
        // A drag that began on the picture stays the machine's.
        assert_eq!(
            console.mouse(32, at(Hit::Close), false, true),
            Chrome::Picture
        );
        console.mouse(0, at(Hit::Inspector), false, false);
        assert_eq!(console.ui().inspector, Some(false));
        console.mouse(0, at(Hit::Tab(Tab::Events)), false, false);
        assert_eq!(console.ui().tab, Tab::Events);
        console.mouse(0, at(Hit::Screenshot), false, false);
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
            shown.contains("event 49") && !shown.contains("event 10 "),
            "{shown}"
        );
    }
}
