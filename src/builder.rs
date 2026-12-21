//! A build machine in the console: Xcode's or Gradle's sandbox. As on
//! Limrun's page, its builds are listed, each with how it ended, and the one
//! chosen shows its output, to copy or save. The terminal adds the rest: a
//! search, the next error a key away, an error's file opened in the editor
//! at its line, the log in less beside, and a notification when a build
//! ends. Like a device, the machine is only looked at.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use serde_json::Value;

use crate::api::{self, Exec, Reach};
use crate::desktop::{self, Opens};
use crate::input::{Input, Key};
use crate::screen;
use crate::side::plain;
use crate::split;
use crate::theme;
use crate::tui;

/// The most lines of a build's log kept.
const LINES: usize = 20_000;
/// How long to wait before asking the machine's stream again while no build
/// runs.
const ASK: Duration = Duration::from_secs(3);
/// How often Limrun's list of builds is asked for again.
const RELIST: Duration = Duration::from_secs(5);
/// How often the machine's state is asked for.
const ASK_MACHINE: Duration = Duration::from_secs(10);
/// The list of builds' width.
const LIST: u16 = 32;
const FLASH: Duration = Duration::from_secs(5);
/// Limrun's blue, for a build that runs.
const BUSY: Color = Color::Rgb(0x2F, 0x6F, 0xD6);
/// A line found, marked.
const FOUND: Color = Color::Rgb(0xFF, 0xE5, 0x8F);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Builder {
    Xcode,
    Gradle,
}

impl Builder {
    pub fn of_id(id: &str) -> Option<Self> {
        let (kind, rest) = id.split_once('_')?;
        let plain = !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        match kind {
            "xcode" if plain => Some(Self::Xcode),
            "gradle" if plain => Some(Self::Gradle),
            _ => None,
        }
    }

    fn lim(self) -> &'static str {
        match self {
            Self::Xcode => "xcode",
            Self::Gradle => "gradle",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Xcode => "Xcode build machine",
            Self::Gradle => "Android build machine",
        }
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Whether a build's status is its last: Limrun's words.
fn over(status: &str) -> bool {
    matches!(
        status,
        "SUCCEEDED" | "FAILED" | "CANCELLED" | "CANCELED" | "INCOMPLETE"
    )
}

/// One build, as Limrun's list or the machine's stream tells it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Build {
    id: String,
    /// Limrun's word, in capitals: RUNNING, SUCCEEDED, FAILED…
    status: String,
    exit: Option<i64>,
    log: Vec<String>,
    /// Its whole log is here, as Limrun keeps it once the build is over.
    whole: bool,
    /// Lines were dropped from its start, past LINES, while it was followed.
    cut: bool,
    /// When it ended, in milliseconds since 1970: as Limrun's list says,
    /// else when this view saw it end.
    ended_ms: Option<i64>,
    /// How long the build tool ran, as Limrun's list says.
    took_ms: Option<i64>,
    /// Where its whole log is, for a while, as Limrun's list says.
    download: Option<String>,
}

impl Build {
    fn over(&self) -> bool {
        over(&self.status)
    }

    /// One of Limrun's list: its log fetched when it is chosen.
    fn listed(l: &api::BuildLog) -> Self {
        Self {
            id: l.id.clone(),
            status: l.status.clone(),
            exit: l.exit,
            ended_ms: l.finished_ms,
            took_ms: l.took_ms,
            download: l.download.clone(),
            ..Self::default()
        }
    }

    /// When it began: its id is `build-` and that time in nanoseconds.
    fn started_ms(&self) -> Option<i64> {
        let ns: i64 = self.id.rsplit('-').next()?.parse().ok()?;
        (ns > 1_000_000_000_000_000_000).then_some(ns / 1_000_000)
    }

    /// How long it took, in seconds: as the build says at its end, else as
    /// seen from here.
    fn took(&self) -> Option<f64> {
        if let Some(ms) = self.took_ms {
            return Some(ms as f64 / 1000.0);
        }
        for line in self.log.iter().rev().take(80) {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("Build completed in ")
                && let Some(s) = span(rest)
            {
                return Some(s);
            }
            let gradle = line.starts_with("BUILD SUCCESSFUL") || line.starts_with("BUILD FAILED");
            if gradle
                && let Some((_, rest)) = line.split_once(" in ")
                && let Some(s) = span(rest)
            {
                return Some(s);
            }
        }
        let start = self.started_ms()?;
        let end = if self.over() {
            self.ended_ms?
        } else {
            now_ms()
        };
        Some((end - start).max(0) as f64 / 1000.0)
    }

    /// Its badge: a mark, a word and their colour.
    fn badge(&self) -> (&'static str, &'static str, Color) {
        match self.status.as_str() {
            "SUCCEEDED" => ("✓", "Succeeded", theme::RUNNING),
            "FAILED" => ("✗", "Failed", theme::STOPPED),
            "CANCELLED" | "CANCELED" => ("⊘", "Cancelled", theme::MUTED),
            "INCOMPLETE" => ("◌", "Incomplete", theme::WAITING),
            "" => ("·", "Ended", theme::MUTED),
            _ => {
                let turn = ["◐", "◓", "◑", "◒"][(now_ms() / 250 % 4) as usize];
                (turn, "Running", BUSY)
            }
        }
    }
}

/// A log line as drawn: its colours taken out, and the emoji variation
/// selector (`⚙️`), which terminals measure apart, so the line keeps its place.
fn shown(line: &str) -> String {
    plain(line).replace('\u{fe0f}', "")
}

/// "5.08s", "1m 3s", "2 mins 4.5 secs": in seconds.
fn span(text: &str) -> Option<f64> {
    let mut total = None;
    let mut words = text.split_whitespace().peekable();
    while let Some(word) = words.next() {
        let digits: String = word
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let Ok(n) = digits.parse::<f64>() else {
            break;
        };
        let mut unit = word[digits.len()..].to_owned();
        if unit.is_empty() {
            unit = words.next().unwrap_or_default().to_owned();
        }
        let unit = unit.trim_end_matches(['.', ',']);
        let by = match unit {
            "ms" => 0.001,
            "s" | "sec" | "secs" | "second" | "seconds" => 1.0,
            "m" | "min" | "mins" | "minute" | "minutes" => 60.0,
            "h" | "hr" | "hrs" | "hour" | "hours" => 3600.0,
            _ => break,
        };
        total = Some(total.unwrap_or(0.0) + n * by);
    }
    total
}

/// Seconds as Limrun's page says them: 5s, 1m 3s.
fn length(seconds: f64) -> String {
    let s = seconds.round() as i64;
    if s < 60 {
        format!("{s}s")
    } else {
        format!("{}m {}s", s / 60, s % 60)
    }
}

/// What can be clicked.
#[derive(Clone, Debug, PartialEq)]
enum Hit {
    Close,
    /// Limrun's page for this machine.
    Console,
    Build(String),
    Copy,
    Save,
    Errors,
    Find,
    Link(usize),
}

/// What a link opens.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    Here(Opens),
    /// A file of the build, at a line, where the machine keeps it: opened
    /// from this computer's copy.
    Spot(String, u32),
}

#[derive(Default)]
struct Seen {
    record: Option<Value>,
    /// Why it could not be asked, last time.
    trouble: Option<String>,
    /// Newest first.
    builds: Vec<Build>,
    /// The build shown; none, the newest.
    chosen: Option<String>,
    /// The first row shown, scrolled back; none, the newest rows.
    top: Option<usize>,
    /// A line to bring into view at the next draw.
    jump: Option<usize>,
    /// The line found, by a search or as the next error.
    mark: Option<usize>,
    /// Rows and the rows' room, as last drawn.
    rows: usize,
    height: usize,
    /// The build its live stream tells of now.
    following: Option<String>,
    asking: HashSet<String>,
    /// Builds whose log could not be had: not asked again till chosen again.
    unfetched: HashSet<String>,
    /// The build the scroll, mark and jump belong to.
    viewing: Option<String>,
    /// The first look at its builds is done: those after are new.
    looked: bool,
    /// Limrun's list is being asked for; when it last answered; when to
    /// ask again, soon after a build ended.
    listing: bool,
    listed_at: Option<Instant>,
    relist_at: Option<Instant>,
    /// Builds seen to end, to notify of; and how many were.
    notices: Vec<(String, String)>,
    notified: usize,
    /// A search being typed, and the one made.
    typing: Option<String>,
    query: Option<String>,
    flash: Option<(String, Instant, Option<Opens>)>,
}

impl Seen {
    fn shown(&self) -> Option<&Build> {
        match &self.chosen {
            Some(id) => self.builds.iter().find(|b| &b.id == id),
            None => self.builds.first(),
        }
    }

    fn say(&mut self, said: impl Into<String>, opens: Option<Opens>) {
        self.flash = Some((said.into(), Instant::now(), opens));
    }

    /// Scrolls by rows: up is less. Never past either end.
    fn scroll(&mut self, by: isize) {
        let max = self.rows.saturating_sub(self.height);
        let now = self.top.unwrap_or(max).min(max);
        let next = (now as isize + by).clamp(0, max as isize) as usize;
        self.top = (next < max).then_some(next);
    }

    /// Chooses a build, its log shown from its end.
    fn choose(&mut self, id: Option<String>) {
        if let Some(id) = &id {
            // Chosen again: its log is asked for again.
            self.unfetched.remove(id);
        }
        let newest = self.builds.first().map(|b| &b.id);
        self.chosen = id.filter(|id| Some(id) != newest);
        (self.top, self.mark, self.jump) = (None, None, None);
    }
}

/// What reaches the view's loop, which alone holds what is seen: the
/// terminal's input, and what Limrun and the machine answered. Each is
/// asked on a thread of its own, which only asks and sends.
enum Msg {
    Input(Input),
    /// The machine's record, asked now and then.
    Record(Result<Option<Value>, String>),
    /// Limrun's list of its builds.
    Listed(Result<Vec<api::BuildLog>, String>),
    /// What the running build's stream tells.
    Exec(Exec),
    /// The stream ended: whether a build ran, or why it could not be read.
    Streamed(Result<bool, String>),
    /// A build's whole log, fetched when it was chosen, with its exit code
    /// where the machine told it again; None where none could be had.
    Fetched {
        id: String,
        log: Option<Vec<String>>,
        exit: Option<i64>,
    },
}

/// Takes in what Limrun's list or the machine's stream says of a build;
/// says what to notify when it is seen to end while the view is open.
fn land(s: &mut Seen, mut new: Build) -> Option<(String, String)> {
    let looked = s.looked;
    let followed = s.following.as_ref() == Some(&new.id);
    let ended = match s.builds.iter_mut().find(|b| b.id == new.id) {
        Some(old) => {
            let ended = !old.over() && new.over();
            // A running build's snapshot is not put over the lines followed;
            // a list's entry, with no log, over none.
            let fuller = new.over() || (!followed && new.log.len() >= old.log.len());
            if (!new.log.is_empty() || new.whole) && fuller {
                (old.log, old.whole, old.cut) = (std::mem::take(&mut new.log), new.whole, new.cut);
            }
            // An ended build stays ended: a list asked before its end can
            // come in after it, saying it runs (spec/builds.spock).
            if !old.over() || new.over() {
                old.status = new.status;
            }
            old.exit = new.exit.or(old.exit);
            old.ended_ms = new.ended_ms.or(old.ended_ms);
            old.took_ms = new.took_ms.or(old.took_ms);
            old.download = new.download.or(old.download.take());
            if ended {
                old.ended_ms.get_or_insert(now_ms());
            }
            ended.then(|| old.id.clone())
        }
        None => {
            // A build that began and ended between two looks.
            let ended = looked && new.over();
            if ended {
                new.ended_ms.get_or_insert(now_ms());
            }
            let id = new.id.clone();
            let at = s
                .builds
                .iter()
                .position(|b| b.started_ms() < new.started_ms())
                .unwrap_or(s.builds.len());
            s.builds.insert(at, new);
            ended.then_some(id)
        }
    };
    let id = ended.filter(|_| looked)?;
    let n = s.builds.len();
    let (at, build) = s.builds.iter().enumerate().find(|(_, b)| b.id == id)?;
    let title = match build.status.as_str() {
        "SUCCEEDED" => "Build succeeded",
        "FAILED" => "Build failed",
        "CANCELLED" | "CANCELED" => "Build cancelled",
        _ => "Build ended",
    };
    let mut body = format!("#{}", n - at);
    if let Some(took) = build.took() {
        body += &format!(" took {}", length(took));
    }
    if let Some(exit) = build.exit.filter(|e| *e != 0) {
        body += &format!(" (exit {exit})");
    }
    Some((title.to_owned(), body))
}

/// How a build ended, by its exit code, as Limrun's page reads it.
fn status_of(code: i64) -> &'static str {
    match code {
        0 => "SUCCEEDED",
        c if c < 0 => "CANCELLED",
        _ => "FAILED",
    }
}

/// Follows the build that runs, as Limrun's page does: the machine's stream
/// of it, from its start to its exit code; asked again a few seconds after,
/// as the machine says 404 while none runs. One small request each time,
/// not a log fetched again.
fn watch(tx: &Sender<Msg>, reach: &Reach, closing: &AtomicBool) {
    while !closing.load(Relaxed) {
        let answer = api::exec(reach, "active", closing, |event| {
            let _ = tx.send(Msg::Exec(event));
        });
        let wait = match &answer {
            Ok(true) => Duration::from_secs(1),
            Ok(false) => ASK,
            Err(_) => ASK_MACHINE,
        };
        if tx.send(Msg::Streamed(answer)).is_err() {
            return;
        }
        std::thread::sleep(wait);
    }
}

/// What the running build's stream tells, taken in.
fn told(s: &mut Seen, event: Exec) {
    match event {
        Exec::Meta(id) => {
            if !s.builds.iter().any(|b| b.id == id) {
                let running = Build {
                    id: id.clone(),
                    status: "RUNNING".into(),
                    ..Build::default()
                };
                take_in(s, running);
            }
            // It is told from its start, unless its whole log is here.
            if let Some(b) = s.builds.iter_mut().find(|b| b.id == id)
                && !b.whole
            {
                b.log.clear();
                b.cut = false;
            }
            s.following = Some(id);
            traced(s, "meta", None);
        }
        Exec::Line(line) => {
            let id = s.following.clone();
            if let Some(b) = s.builds.iter_mut().find(|b| Some(&b.id) == id.as_ref())
                && !b.whole
            {
                if b.log.len() >= LINES {
                    b.log.drain(..LINES / 10);
                    b.cut = true;
                }
                b.log.push(shown(&line));
            }
        }
        Exec::Exit(code) => {
            let id = s.following.take();
            let ended = s
                .builds
                .iter()
                .find(|b| Some(&b.id) == id.as_ref())
                .cloned();
            if let Some(mut build) = ended {
                // Cut while followed, its whole log is fetched.
                (build.status, build.exit, build.whole) =
                    (status_of(code).to_owned(), Some(code), !build.cut);
                take_in(s, build);
            }
            // Its record, with how long it took, is in the list soon.
            s.relist_at = Some(Instant::now() + Duration::from_secs(2));
            traced(s, "exit", None);
        }
    }
}

/// How its builds are asked for: the machine's API, with its token.
#[derive(Clone)]
struct Way {
    builder: Builder,
    machine: String,
    reach: Arc<Reach>,
}

/// Lands a build; one seen to end is to be notified of.
fn take_in(s: &mut Seen, build: Build) {
    if let Some(notice) = land(s, build) {
        s.notices.push(notice);
        s.notified += 1;
    }
}

/// Tells the `spock::builds` trace a step, as `spec/builds.spock` names it,
/// with the newest build as the one the spec follows. Nothing is made of it
/// unless a test listens.
fn traced(s: &Seen, action: &str, said: Option<&[api::BuildLog]>) {
    if !tracing::enabled!(target: "spock::builds", tracing::Level::INFO) {
        return;
    }
    let phase = |status: &str| if over(status) { "Done" } else { "Running" };
    let seen = match s.builds.first() {
        None => serde_json::json!("None"),
        Some(b) => serde_json::json!({ "Some": phase(&b.status) }),
    };
    let mut state = serde_json::json!({ "seen": seen, "looked": s.looked, "notices": s.notified });
    // What the list said of the build followed: nothing, where it had none.
    if let Some(said) = said {
        let id = s.builds.first().map(|b| b.id.as_str());
        state["said"] = match said.iter().find(|l| Some(l.id.as_str()) == id) {
            Some(l) => serde_json::json!(phase(&l.status)),
            None => serde_json::json!("Unborn"),
        };
    }
    tracing::info!(target: "spock::builds", action, state = %state);
}

/// Limrun's list is asked for: once at a time.
fn list_asked(s: &mut Seen) {
    (s.listing, s.relist_at) = (true, None);
    traced(s, "ask_list", None);
}

/// Asks Limrun for the machine's builds, as its console lists them.
fn ask_list(tx: &Sender<Msg>, way: &Way) {
    let (tx, way) = (tx.clone(), way.clone());
    std::thread::spawn(move || {
        let listed = api::build_logs(&way.reach, way.builder.lim(), &way.machine);
        let _ = tx.send(Msg::Listed(listed));
    });
}

/// A build's whole log, from where Limrun's list said it is; the list asked
/// again for a new link once that one has run out.
fn downloaded(way: &Way, id: &str, link: Option<String>) -> Option<Vec<String>> {
    let fresh = || {
        let all = api::build_logs(&way.reach, way.builder.lim(), &way.machine).ok()?;
        all.into_iter().find(|b| b.id == id)?.download
    };
    let text = link
        .and_then(|url| api::download(&url).ok())
        .or_else(|| api::download(&fresh()?).ok())?;
    Some(text.lines().map(shown).collect())
}

/// Fetches a build's whole log when it is chosen: told again by the
/// machine, else from Limrun's storage.
fn fetch(tx: &Sender<Msg>, way: &Way, id: &str, link: Option<String>) {
    let (tx, way, id) = (tx.clone(), way.clone(), id.to_owned());
    std::thread::spawn(move || {
        let (mut log, mut exit) = (vec![], None);
        let told = api::exec(
            &way.reach,
            &id,
            &AtomicBool::new(false),
            |event| match event {
                Exec::Line(line) => log.push(shown(&line)),
                Exec::Exit(code) => exit = Some(code),
                Exec::Meta(_) => {}
            },
        );
        let log = match (told, exit) {
            (Ok(true), Some(_)) => Some(log),
            _ => downloaded(&way, &id, link),
        };
        let _ = tx.send(Msg::Fetched { id, log, exit });
    });
}

/// Takes in what Limrun or the machine answered. Says whether it was the
/// first list: the running build is followed from then on.
fn answered(s: &mut Seen, machine: &str, msg: Msg) -> bool {
    match msg {
        Msg::Input(_) => {}
        Msg::Record(Ok(Some(record))) => (s.record, s.trouble) = (Some(record), None),
        Msg::Record(Ok(None)) => {
            s.trouble = Some(format!(
                "Limrun no longer knows {machine}, or refuses its token"
            ))
        }
        Msg::Record(Err(e)) => s.trouble = Some(e),
        Msg::Listed(listed) => {
            (s.listing, s.listed_at) = (false, Some(Instant::now()));
            let all = match listed {
                Ok(all) => all,
                // Asked again in a while. Till a list comes in, nothing is
                // told: what it holds ended before it was seen.
                Err(e) => {
                    s.trouble = Some(e);
                    traced(s, "fail_list", None);
                    return false;
                }
            };
            for log in &all {
                take_in(s, Build::listed(log));
            }
            // The first look is done: what ends after is told.
            let first = !std::mem::replace(&mut s.looked, true);
            traced(s, "answer_list", Some(&all));
            return first;
        }
        Msg::Exec(event) => told(s, event),
        Msg::Streamed(answer) => {
            s.following = None;
            if let Err(e) = answer {
                s.trouble = Some(e);
            }
        }
        Msg::Fetched { id, log, exit } => {
            s.asking.remove(&id);
            let known = s.builds.iter().find(|b| b.id == id).cloned();
            match known.zip(log) {
                Some((b, log)) => {
                    let build = Build {
                        status: exit.map_or(b.status.clone(), |c| status_of(c).to_owned()),
                        exit: exit.or(b.exit),
                        log,
                        whole: true,
                        cut: false,
                        ..b
                    };
                    take_in(s, build);
                }
                None => {
                    s.unfetched.insert(id.clone());
                    s.say(format!("error: no log of {id} could be had"), None);
                }
            }
        }
    }
    false
}

/// The build machine's record, from `lim`, once it is known to run: it
/// holds the machine's API address and token. Never one made in its place.
pub fn first(builder: Builder, id: &str) -> Result<Value, String> {
    let first = ask(builder, id)?;
    if let Some(state) = gone(&first) {
        return Err(format!("{id} has {state}"));
    }
    Ok(first)
}

/// Shows a build machine till Ctrl+Q or Close, from its record.
pub fn run(builder: Builder, id: &str, first: Value) -> Result<(), String> {
    let _taken = tui::take()?;
    // The machine's own API, as Limrun's page reads it.
    let reach = Arc::new(Reach::of_builder(&first)?);
    let way = Way {
        builder,
        machine: id.to_owned(),
        reach: reach.clone(),
    };
    let closing = Arc::new(AtomicBool::new(false));
    // What is seen is the loop's alone; threads ask, and send what they got.
    let mut s = Seen {
        record: Some(first),
        ..Seen::default()
    };
    let (tx, rx) = std::sync::mpsc::channel::<Msg>();
    list_asked(&mut s);
    ask_list(&tx, &way);

    // Its state, now and then, from Limrun's account API.
    let (asked, machine) = (tx.clone(), id.to_owned());
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(ASK_MACHINE);
            let record = api::instance(&reach, builder.lim(), &machine);
            if asked.send(Msg::Record(record)).is_err() {
                return;
            }
        }
    });

    // `limtui close`, or a closed terminal, closes it as Ctrl+Q does, so
    // the log followed ends with it.
    let told = tx.clone();
    tui::on_stop(move || {
        let _ = told.send(Msg::Input(Input::Quit));
    });
    // The terminal's keys and mouse; when nothing more can be typed, the
    // terminal is gone.
    let (keys, gone) = (tx.clone(), tx.clone());
    tui::read_keys(
        move |input| keys.send(Msg::Input(input)).is_ok(),
        move || {
            let _ = gone.send(Msg::Input(Input::Quit));
        },
    );

    let mut size = screen::size().unwrap_or((80, 24));
    let mut terminal = tui::tui(size, None)?;
    let mut drawn = Drawn::default();
    let mut pixels = false;
    // Drawn when something changed, once for all that came at once.
    let mut changed = true;
    loop {
        changed |= tui::fit(&mut terminal, &mut size);
        if s.flash
            .as_ref()
            .is_some_and(|(_, at, _)| at.elapsed() > FLASH)
        {
            (s.flash, changed) = (None, true);
        }
        // The list again soon after a build ends, and now and then for one
        // too short for the stream to have seen.
        let due = s.relist_at.is_some_and(|at| Instant::now() >= at)
            || s.listed_at.is_some_and(|at| at.elapsed() >= RELIST);
        if due && !s.listing {
            list_asked(&mut s);
            ask_list(&tx, &way);
        }
        // A build shown anew is shown from its end.
        let shown = s.shown().map(|b| b.id.clone());
        if shown != s.viewing {
            (s.top, s.mark, s.jump) = (None, None, None);
            s.viewing = shown;
        }
        // An ended build's whole log, fetched when it is shown: not while
        // its stream still tells it, nor again once it could not be had.
        let missing = s
            .shown()
            .filter(|b| b.over() && !b.whole)
            .filter(|b| s.following.as_ref() != Some(&b.id) && !s.unfetched.contains(&b.id))
            .map(|b| (b.id.clone(), b.download.clone()));
        if let Some((build, link)) = missing
            && s.asking.insert(build.clone())
        {
            fetch(&tx, &way, &build, link);
        }
        if changed {
            let _ = terminal.draw(|f| drawn = draw(f, builder, id, &mut s));
            changed = false;
        }
        let first = match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(first) => first,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return finish(&closing),
        };
        for msg in std::iter::once(first).chain(rx.try_iter()) {
            changed = true;
            let Msg::Input(input) = msg else {
                if answered(&mut s, id, msg) {
                    let (tx, reach, closing) = (tx.clone(), way.reach.clone(), closing.clone());
                    std::thread::spawn(move || watch(&tx, &reach, &closing));
                }
                for (title, body) in s.notices.drain(..) {
                    crate::notice::notify(&title, &format!("{body}, on {id}"), &|s| {
                        let _ = screen::write_through(s);
                    });
                }
                continue;
            };
            let hit = match input {
                Input::Quit => return finish(&closing),
                Input::Pixels(on) => {
                    pixels = on;
                    None
                }
                Input::Mouse {
                    code,
                    x,
                    y,
                    released,
                } => {
                    let (x, y) = tui::in_cells((x, y), pixels, screen::cell_pixels());
                    match code {
                        64 => s.scroll(-3),
                        65 => s.scroll(3),
                        0 if !released => {}
                        _ => continue,
                    }
                    let on = |r: &Rect| {
                        (i32::from(r.x)..i32::from(r.right())).contains(&x)
                            && (i32::from(r.y)..i32::from(r.bottom())).contains(&y)
                    };
                    (code == 0)
                        .then(|| {
                            drawn
                                .hits
                                .iter()
                                .rev()
                                .find(|(r, _)| on(r))
                                .map(|(_, h)| h.clone())
                        })
                        .flatten()
                }
                Input::Key(key) => {
                    if let Some(typing) = s.typing.as_mut() {
                        match key {
                            Key::Backspace => {
                                typing.pop();
                            }
                            Key::Escape => s.typing = None,
                            Key::Enter => {
                                let query = s.typing.take().filter(|q| !q.is_empty());
                                s.query = query;
                                s.mark = None;
                                find(&mut s, true);
                            }
                            _ => {}
                        }
                        continue;
                    }
                    let page = s.height.max(2) as isize - 1;
                    match key {
                        Key::Up => s.scroll(-1),
                        Key::Down => s.scroll(1),
                        Key::PageUp => s.scroll(-page),
                        Key::PageDown => s.scroll(page),
                        Key::Home => s.top = Some(0),
                        Key::End => s.top = None,
                        Key::Escape => (s.query, s.mark) = (None, None),
                        _ => {}
                    }
                    None
                }
                // Pasted text is a search, never keys.
                Input::Paste(text) => {
                    if let Some(typing) = s.typing.as_mut() {
                        typing.push_str(&text.replace(['\n', '\r'], " "));
                    }
                    continue;
                }
                Input::Text(text) => {
                    if let Some(typing) = s.typing.as_mut() {
                        typing.push_str(&text.replace(['\n', '\r'], " "));
                        continue;
                    }
                    let mut hit = None;
                    for c in text.chars() {
                        // What follows `/` in the same keys is the search.
                        if let Some(typing) = s.typing.as_mut() {
                            if !matches!(c, '\n' | '\r') {
                                typing.push(c);
                            }
                            continue;
                        }
                        match c {
                            '/' => s.typing = Some(String::new()),
                            'n' => find(&mut s, true),
                            'N' => find(&mut s, false),
                            'e' => hit = Some(Hit::Errors),
                            'c' => hit = Some(Hit::Copy),
                            's' => hit = Some(Hit::Save),
                            'g' => s.top = Some(0),
                            'G' => s.top = None,
                            '[' | ']' => {
                                let at = s
                                    .shown()
                                    .and_then(|b| s.builds.iter().position(|o| o.id == b.id))
                                    .unwrap_or(0);
                                let next = if c == '[' {
                                    at + 1
                                } else {
                                    at.saturating_sub(1)
                                };
                                let id = s.builds.get(next).map(|b| b.id.clone());
                                if id.is_some() {
                                    s.choose(id);
                                }
                            }
                            _ => {}
                        }
                    }
                    hit
                }
                _ => None,
            };
            if let Some(hit) = hit
                && act(&mut s, &drawn, hit)
            {
                return finish(&closing);
            }
        }
    }
}

/// Does what a click or a key asks; says whether the view closes.
fn act(s: &mut Seen, drawn: &Drawn, hit: Hit) -> bool {
    match hit {
        Hit::Close => return true,
        Hit::Console => {
            let machine = drawn.machine.clone();
            let url = format!("https://console.limrun.com/builds/{machine}");
            if let Err(e) = desktop::open_here(&Opens::Url(url)) {
                s.say(format!("error: could not open Limrun's page: {e}"), None);
            }
        }
        Hit::Build(id) => s.choose(Some(id)),
        Hit::Find => s.typing = Some(String::new()),
        Hit::Errors => {
            let Some(build) = s.shown() else {
                return false;
            };
            let errors: Vec<usize> = (0..build.log.len())
                .filter(|&i| failing(&build.log[i]))
                .collect();
            let from = s.mark;
            let next = errors
                .iter()
                .find(|&&i| from.is_none_or(|m| i > m))
                .or(errors.first())
                .copied();
            match next {
                Some(line) => (s.mark, s.jump) = (Some(line), Some(line)),
                None => s.say("No errors in this log", None),
            }
        }
        Hit::Copy => {
            let Some((n, build)) = numbered(s) else {
                return false;
            };
            if build.log.is_empty() {
                s.say("Nothing to copy yet", None);
                return false;
            }
            let text = build.log.join("\n");
            let lines = build.log.len();
            let said = if screen::copy(&text, &|s| {
                let _ = screen::write_through(s);
            }) {
                format!("Copied the log of #{n}: {lines} lines")
            } else {
                "error: could not copy the log".to_owned()
            };
            s.say(said, None);
        }
        Hit::Save => {
            let Some((n, build)) = numbered(s) else {
                return false;
            };
            // An earlier save of it is kept: this one is named apart.
            let path = crate::console::unused(desktop::place(&format!(
                "limtui-{}-{}.log",
                drawn.machine, build.id
            )));
            let mut text = build.log.join("\n");
            text.push('\n');
            if let Err(e) = std::fs::write(&path, text) {
                s.say(format!("error: could not save the log: {e}"), None);
                return false;
            }
            // Beside, in less, where it can be searched as a terminal does.
            let terminal = split::detect(&|name: &str| std::env::var(name).ok());
            let program = [
                "less".to_owned(),
                "+G".to_owned(),
                path.to_string_lossy().into(),
            ];
            let cwd = std::env::current_dir().unwrap_or_default();
            let opened = terminal.ok().is_some_and(|t| {
                t.open(split::Direction::Down, 40, &cwd.to_string_lossy(), &program)
                    .is_ok()
            });
            let shown = desktop::homely(&path);
            let said = if opened {
                format!("Saved the log of #{n}, open below in less: {shown}")
            } else {
                format!("Saved the log of #{n}: {shown}")
            };
            s.say(said, Some(Opens::File(path)));
        }
        Hit::Link(n) => {
            let Some(target) = drawn.links.get(n).cloned() else {
                return false;
            };
            let said = match target {
                Target::Here(opens) => desktop::open_here(&opens)
                    .err()
                    .map(|e| format!("error: could not open it: {e}")),
                Target::Spot(remote, line) => {
                    let here = std::env::current_dir().unwrap_or_default();
                    Some(match local_of(Path::new(&remote), &here) {
                        Some(path) => edit(&path, line),
                        None => {
                            let name = remote.rsplit('/').next().unwrap_or(&remote);
                            format!("error: {name} is not under {}", desktop::homely(&here))
                        }
                    })
                }
            };
            if let Some(said) = said {
                s.say(said, None);
            }
        }
    }
    false
}

/// The build shown and its number, as Limrun's page numbers them.
fn numbered(s: &Seen) -> Option<(usize, Build)> {
    let build = s.shown()?;
    let at = s.builds.iter().position(|b| b.id == build.id)?;
    Some((s.builds.len() - at, build.clone()))
}

/// Moves to the next line with what was searched, or the one before.
fn find(s: &mut Seen, onward: bool) {
    let Some(query) = s.query.clone().map(|q| q.to_lowercase()) else {
        return;
    };
    let Some(build) = s.shown() else {
        return;
    };
    let found: Vec<usize> = (0..build.log.len())
        .filter(|&i| build.log[i].to_lowercase().contains(&query))
        .collect();
    let next = match (onward, s.mark) {
        (true, Some(m)) => found.iter().find(|&&i| i > m).or(found.first()),
        (false, Some(m)) => found.iter().rev().find(|&&i| i < m).or(found.last()),
        (true, None) => found.first(),
        (false, None) => found.last(),
    }
    .copied();
    match next {
        Some(line) => {
            let at = found.iter().position(|&i| i == line).unwrap_or(0) + 1;
            (s.mark, s.jump) = (Some(line), Some(line));
            s.say(format!("“{query}”: {at} of {}", found.len()), None);
        }
        None => s.say(format!("No “{query}” in this log"), None),
    }
}

fn finish(closing: &AtomicBool) -> Result<(), String> {
    closing.store(true, Relaxed);
    Ok(())
}

/// A line that tells of an error: the compiler's, Kotlin's, the build's end.
/// Limrun's formatter marks them `[x]`, or `❌` in colour.
fn failing(line: &str) -> bool {
    let start = line.trim_start();
    line.contains("error:")
        || start.starts_with("[x]")
        || start.starts_with('❌')
        || line.starts_with("e: ")
        || line.contains("BUILD FAILED")
}

/// A line that warns: the compiler's, Kotlin's, the formatter's `[!]`.
fn warning(line: &str) -> bool {
    let start = line.trim_start();
    line.contains("warning:")
        || start.starts_with("[!]")
        || start.starts_with("⚠️")
        || line.starts_with("w: ")
}

/// How a line reads: errors red, warnings amber, the end green.
fn class(line: &str) -> Style {
    let lower = line.to_ascii_lowercase();
    if failing(line) || lower.contains("build failed") {
        Style::new().fg(theme::STOPPED)
    } else if warning(line) {
        Style::new().fg(theme::WAITING)
    } else if lower.contains("build succeeded") || lower.contains("build successful") {
        Style::new().fg(theme::RUNNING).add_modifier(Modifier::BOLD)
    } else if line.starts_with("$ ") {
        Style::new().fg(theme::MUTED)
    } else {
        Style::new().fg(theme::TEXT)
    }
}

/// Where a line names a file at a line, as compilers do: `/a/b.swift:6:35:`
/// or Kotlin's `file:///a/b.kt:6:3`. In characters, with the path and line.
fn spots(line: &str) -> Vec<(usize, usize, String, u32)> {
    let chars: Vec<char> = line.chars().collect();
    let mut found = vec![];
    let mut at = 0;
    while at < chars.len() {
        let kotlin = at >= 7 && chars[at - 7..at].iter().collect::<String>() == "file://";
        let starts = chars[at] == '/' && (at == 0 || kotlin || " \t('\"`".contains(chars[at - 1]));
        if !starts {
            at += 1;
            continue;
        }
        let mut end = at;
        while end < chars.len() && !" \t:'\"()<>,`".contains(chars[end]) {
            end += 1;
        }
        let path: String = chars[at..end].iter().collect();
        let mut digits = String::new();
        if chars.get(end) == Some(&':') {
            digits = chars[end + 1..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .collect();
        }
        let named = path.rsplit('/').next().is_some_and(|n| n.contains('.'));
        let start = if at >= 7 && chars[at - 7..at].iter().collect::<String>() == "file://" {
            at - 7
        } else {
            at
        };
        match digits.parse::<u32>() {
            Ok(n) if named => {
                let stop = end + 1 + digits.len();
                found.push((start, stop, path, n));
                at = stop;
            }
            _ => at = end.max(at + 1),
        }
    }
    found
}

/// This computer's copy of a file the build names: where the build machine
/// synced it from. lim syncs the folder it runs in to `…/workspaces/<its
/// name>/`; else the deepest end of the path found here.
fn local_of(remote: &Path, here: &Path) -> Option<PathBuf> {
    // Only a file of this folder: a path in a log never opens one elsewhere.
    let root = here.canonicalize().ok()?;
    let under = |p: PathBuf| {
        let c = p.canonicalize().ok()?;
        (c.starts_with(&root) && c.is_file()).then_some(p)
    };
    if let Some(found) = under(remote.to_owned()) {
        return Some(found);
    }
    let text = remote.to_string_lossy();
    if let Some(at) = text.find("/workspaces/") {
        let rest = &text[at + "/workspaces/".len()..];
        if let Some((name, inside)) = rest.split_once('/') {
            let ours = here.file_name().is_some_and(|n| n == name);
            let tries = [
                ours.then(|| here.join(inside)),
                Some(here.join(name).join(inside)),
            ];
            if let Some(found) = tries.into_iter().flatten().find_map(under) {
                return Some(found);
            }
        }
    }
    let parts: Vec<_> = remote
        .components()
        .filter(|c| matches!(c, std::path::Component::Normal(_)))
        .collect();
    (1..parts.len())
        .map(|from| parts[from..].iter().fold(here.to_owned(), |p, c| p.join(c)))
        .find_map(under)
}

/// Opens a file at a line: in the editor `$VISUAL` or `$EDITOR` names, a
/// terminal one in a split beside; else as a double click does. Says what
/// it did.
fn edit(path: &Path, line: u32) -> String {
    let shown = desktop::homely(path);
    let editor = ["VISUAL", "EDITOR"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|e| !e.trim().is_empty());
    let spawn = |words: Vec<String>| {
        let mut child = Command::new(&words[0])
            .args(&words[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        std::thread::spawn(move || child.wait());
        Some(())
    };
    if let Some(editor) = editor {
        let mut words: Vec<String> = editor.split_whitespace().map(str::to_owned).collect();
        let name = Path::new(&words[0])
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let at = format!("{}:{line}", path.display());
        let window = match name.as_str() {
            "code" | "code-insiders" | "codium" | "cursor" | "windsurf" => {
                words.extend(["-g".to_owned(), at]);
                true
            }
            "zed" | "subl" => {
                words.push(at);
                true
            }
            _ => false,
        };
        if window {
            if spawn(words).is_some() {
                return format!("Opened {shown} at line {line} in {name}");
            }
        } else {
            words.extend([format!("+{line}"), path.to_string_lossy().into_owned()]);
            let terminal = split::detect(&|name: &str| std::env::var(name).ok());
            let cwd = std::env::current_dir().unwrap_or_default();
            let opened = terminal.ok().is_some_and(|t| {
                t.open(split::Direction::Right, 50, &cwd.to_string_lossy(), &words)
                    .is_ok()
            });
            if opened {
                return format!("Opened {shown} at line {line} in {name}, beside");
            }
        }
    }
    match open_as_text(path) {
        Ok(()) => format!("Opened {shown} (set $EDITOR to open it at line {line})"),
        Err(e) => format!("error: could not open {shown}: {e}"),
    }
}

/// Kinds of file a double click runs, installs or follows rather than shows.
const RUN_BY_A_CLICK: [&str; 22] = [
    "app",
    "command",
    "tool",
    "pkg",
    "mpkg",
    "dmg",
    "fileloc",
    "terminal",
    "webloc",
    "inetloc",
    "url",
    "desktop",
    "sh",
    "bash",
    "zsh",
    "csh",
    "workflow",
    "scpt",
    "scptd",
    "applescript",
    "prefPane",
    "jar",
];

/// Opens a file the build named as text, never run: in the text editor on a
/// Mac, which `open -t` uses whatever the file is; elsewhere only a plain
/// file of no kind a double click runs, nor marked to be run.
fn open_as_text(path: &Path) -> Result<(), String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("it is no file".into());
    }
    if cfg!(target_os = "macos") {
        let mut child = Command::new("open")
            .arg("-t")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        std::thread::spawn(move || child.wait());
        return Ok(());
    }
    use std::os::unix::fs::PermissionsExt;
    let kind = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let runs = RUN_BY_A_CLICK.iter().any(|k| k.eq_ignore_ascii_case(&kind));
    if runs || meta.permissions().mode() & 0o111 != 0 {
        return Err("it could run if opened: set $EDITOR to open it".into());
    }
    desktop::open_here(&Opens::File(path.to_owned())).map_err(|e| e.to_string())
}

/// The machine's record, from `lim`, once: it holds the token.
fn ask(builder: Builder, id: &str) -> Result<Value, String> {
    let args = [
        builder.lim(),
        "get",
        id,
        "--json",
        "--no-create",
        "--no-daemon",
    ];
    let said = crate::lim::run(&args, None).map_err(|failed| match failed {
        crate::lim::Failed::Said(said) => {
            let last = said.lines().rev().map(plain).find(|l| !l.trim().is_empty());
            last.unwrap_or_else(|| "lim failed".into())
        }
        other => other.to_string(),
    })?;
    let record: Value =
        serde_json::from_str(&said).map_err(|e| format!("could not read what lim said: {e}"))?;
    Ok(record.get("instance").cloned().unwrap_or(record))
}

/// Its state when it no longer runs.
fn gone(record: &Value) -> Option<String> {
    let state = record.pointer("/status/state")?.as_str()?;
    matches!(state, "terminated" | "terminating" | "stopped").then(|| {
        let why = record
            .pointer("/status/terminationReason")
            .and_then(Value::as_str);
        why.map_or(state.to_owned(), |w| format!("{state} ({w})"))
    })
}

/// What its record says, as names and values: never a token or an address
/// that holds one.
fn details(record: &Value) -> Vec<(String, String)> {
    let mut found = vec![];
    let mut todo = vec![(String::new(), record)];
    while let Some((path, v)) = todo.pop() {
        match v {
            Value::Object(o) => {
                for (k, v) in o.iter().rev() {
                    todo.push((
                        if path.is_empty() {
                            k.clone()
                        } else {
                            format!("{path}.{k}")
                        },
                        v,
                    ));
                }
            }
            Value::Array(a) if !a.is_empty() => {
                let all: Vec<String> = a
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect();
                if !all.is_empty() {
                    found.push((path, all.join(", ")));
                }
            }
            Value::String(s) if !s.is_empty() => found.push((path, s.clone())),
            Value::Number(n) => found.push((path, n.to_string())),
            Value::Bool(b) => found.push((path, b.to_string())),
            _ => {}
        }
    }
    let secret = |k: &str| {
        let k = k.to_ascii_lowercase();
        [
            "token", "url", "uri", "secret", "key", "pass", "auth", "cred", "endpoint",
        ]
        .iter()
        .any(|w| k.contains(w))
            || k.ends_with(".name")
    };
    // A value that carries a token, whatever its key.
    let carries = |v: &str| v.contains("token=") || v.contains("://");
    found
        .into_iter()
        .filter(|(k, v)| !secret(k) && !carries(v))
        .map(|(k, v)| {
            let short = k.rsplit('.').next().unwrap_or(&k);
            // "createdAt" as "Created at".
            let mut name = String::new();
            for (i, c) in short.chars().enumerate() {
                if c.is_uppercase() && i > 0 {
                    name.push(' ');
                    name.extend(c.to_lowercase());
                } else if i == 0 {
                    name.extend(c.to_uppercase());
                } else {
                    name.push(c);
                }
            }
            (name, v)
        })
        .collect()
}

/// What was drawn that can be clicked.
#[derive(Default)]
struct Drawn {
    hits: Vec<(Rect, Hit)>,
    links: Vec<Target>,
    machine: String,
}

impl Drawn {
    fn link(&mut self, at: Rect, target: Target) {
        self.hits.push((at, Hit::Link(self.links.len())));
        self.links.push(target);
    }
}

/// The machine's state, as a word with its colour.
fn state_of(s: &Seen) -> (String, Color) {
    let state = s
        .record
        .as_ref()
        .and_then(|r| r.pointer("/status/state")?.as_str().map(str::to_owned))
        .unwrap_or_else(|| "unknown".into());
    let dot = match state.as_str() {
        "ready" | "running" => theme::RUNNING,
        "terminated" | "terminating" | "stopped" => theme::STOPPED,
        _ => theme::WAITING,
    };
    let mut word = state;
    if let Some(c) = word.get_mut(..1) {
        c.make_ascii_uppercase();
    }
    (word, dot)
}

/// A button's words, as the console draws them.
fn button(text: &str) -> Span<'static> {
    Span::styled(
        format!(" {text} "),
        Style::new().fg(theme::TEXT).bg(theme::SELECTED),
    )
}

fn draw(f: &mut Frame, builder: Builder, id: &str, s: &mut Seen) -> Drawn {
    use crate::theme::{LINE, PAGE, TEXT};
    let mut drawn = Drawn {
        machine: id.to_owned(),
        ..Drawn::default()
    };
    let fg = |c| Style::new().fg(c);
    let area = f.area();
    f.render_widget(Block::new().style(Style::new().bg(PAGE)), area);
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(area);
    let listed = if area.width >= 80 { LIST } else { 0 };
    let [list, output] =
        Layout::horizontal([Constraint::Length(listed), Constraint::Min(0)]).areas(body);

    // Its name and state; Limrun's page for it, and Close.
    f.render_widget(
        Block::new().borders(Borders::BOTTOM).border_style(fg(LINE)),
        header,
    );
    let line = Rect::new(
        header.x + 2,
        header.y + 1,
        header.width.saturating_sub(3),
        1,
    );
    let (word, dot) = state_of(s);
    f.render_widget(
        Line::from(vec![
            Span::styled(builder.name(), fg(TEXT).add_modifier(Modifier::BOLD)),
            Span::styled("  ● ", fg(dot)),
            Span::styled(word, fg(theme::MUTED)),
        ]),
        line,
    );
    let close = Rect::new(line.right().saturating_sub(9), line.y, 9, 1);
    f.render_widget(button("✕ Close"), close);
    drawn.hits.push((close, Hit::Close));
    if line.width > 60 {
        let page = Rect::new(close.x.saturating_sub(18), line.y, 17, 1);
        f.render_widget(button("↗ Limrun's page"), page);
        drawn.hits.push((page, Hit::Console));
    }

    activity(f, s, list, &mut drawn);
    let first = log(f, builder, s, output, listed == 0, &mut drawn);
    bottom(f, s, footer, first, &mut drawn);
    drawn
}

/// The builds, newest first, as Limrun's Build activity; the machine below.
fn activity(f: &mut Frame, s: &Seen, area: Rect, drawn: &mut Drawn) {
    use crate::theme::{FAINT, LINE, MUTED, PANEL, SELECTED, STOPPED, TEXT};
    if area.width == 0 || area.height < 4 {
        return;
    }
    let fg = |c| Style::new().fg(c);
    let block = Block::new()
        .borders(Borders::RIGHT)
        .border_style(fg(LINE))
        .style(Style::new().bg(PANEL));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let mut facts = vec![("State".to_owned(), state_of(s).0)];
    for (name, value) in s.record.as_ref().map(details).unwrap_or_default() {
        if !matches!(name.as_str(), "Id" | "Display name" | "State") {
            facts.push((name, value));
        }
    }
    let below = (facts.len() as u16 + 3).min(inner.height / 2);
    let [builds, machine] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(below)]).areas(inner);

    let title = Rect::new(
        builds.x + 1,
        builds.y + 1,
        builds.width.saturating_sub(2),
        1,
    );
    f.render_widget(
        Span::styled("Build activity", fg(TEXT).add_modifier(Modifier::BOLD)),
        title,
    );
    if !s.builds.is_empty() {
        f.render_widget(
            Line::styled(s.builds.len().to_string(), fg(MUTED)).right_aligned(),
            title,
        );
    }
    if s.builds.is_empty() {
        let at = Rect {
            y: title.y + 2,
            ..title
        };
        f.render_widget(Span::styled("No builds yet.", fg(FAINT)), at);
    }
    let shown = s.shown().map(|b| b.id.clone());
    let mut y = title.y + 2;
    let count = s.builds.len();
    for (i, b) in s.builds.iter().enumerate() {
        if y + 2 > builds.bottom() {
            break;
        }
        let rows = Rect::new(builds.x, y, builds.width, 2);
        if shown.as_ref() == Some(&b.id) {
            f.render_widget(Block::new().style(Style::new().bg(SELECTED)), rows);
        }
        let (mark, word, color) = b.badge();
        let first = Rect::new(builds.x + 1, y, builds.width.saturating_sub(2), 1);
        f.render_widget(
            Line::from(vec![
                Span::styled(format!("{mark} "), fg(color).add_modifier(Modifier::BOLD)),
                Span::styled(word, fg(TEXT)),
            ]),
            first,
        );
        if let Some(ms) = b.started_ms() {
            let clock = crate::journal::clock_of(ms / 1000);
            f.render_widget(Line::styled(clock, fg(MUTED)).right_aligned(), first);
        }
        let mut second = format!("  #{}", count - i);
        if let Some(took) = b.took() {
            second += &format!(" · {}", length(took));
        }
        if let Some(exit) = b.exit.filter(|e| *e != 0) {
            second += &format!(" · exit {exit}");
        }
        let colour = if b.status == "FAILED" { STOPPED } else { MUTED };
        f.render_widget(Span::styled(second, fg(colour)), Rect { y: y + 1, ..first });
        drawn.hits.push((rows, Hit::Build(b.id.clone())));
        y += 3;
    }

    if machine.height >= 3 {
        f.render_widget(
            Span::styled("─".repeat(machine.width.into()), fg(LINE)),
            Rect {
                height: 1,
                ..machine
            },
        );
        let mut lines = vec![Line::styled(
            "Machine",
            fg(TEXT).add_modifier(Modifier::BOLD),
        )];
        let name_width = facts
            .iter()
            .map(|(n, _)| n.chars().count() + 1)
            .max()
            .unwrap_or(8)
            .min(15);
        for (name, value) in facts {
            let value = moment(&value).unwrap_or(value);
            let mut name: String = name.chars().take(name_width - 1).collect();
            name = format!("{name:<name_width$}");
            lines.push(Line::from(vec![
                Span::styled(name, fg(MUTED)),
                Span::styled(value, fg(TEXT)),
            ]));
        }
        if let Some(trouble) = &s.trouble {
            lines.push(Line::styled(
                format!("Could not ask Limrun: {trouble}"),
                fg(STOPPED),
            ));
        }
        let room = Rect::new(
            machine.x + 1,
            machine.y + 1,
            machine.width.saturating_sub(2),
            machine.height - 1,
        );
        f.render_widget(Paragraph::new(lines), room);
    }
}

/// A time as Limrun gives it, `2026-12-19T17:47:09Z`, shortly: `12-19 17:47 UTC`.
fn moment(value: &str) -> Option<String> {
    let (date, time) = value.split_once('T')?;
    let ok = date.len() == 10 && date.is_ascii() && date.as_bytes()[4] == b'-';
    let clock = time
        .get(..5)
        .filter(|t| t.is_ascii() && time.ends_with('Z'))?;
    ok.then(|| format!("{} {clock} UTC", &date[5..]))
}

/// Characters lowered one for one, so places in them are places in the line.
fn lowered(text: &str) -> Vec<char> {
    text.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

/// The build's output, as Limrun's Output: its badge, Copy and Save, and
/// its lines, numbered and wrapped, the newest at the bottom unless
/// scrolled back. Says the first line shown when scrolled back.
fn log(
    f: &mut Frame,
    builder: Builder,
    s: &mut Seen,
    area: Rect,
    narrow: bool,
    drawn: &mut Drawn,
) -> Option<usize> {
    use crate::theme::{ACCENT, FAINT, LINE, MUTED, SELECTED, STOPPED, TEXT, WAITING};
    if area.width < 16 || area.height < 4 {
        return None;
    }
    let fg = |c| Style::new().fg(c);
    let bar = Rect::new(area.x + 2, area.y + 1, area.width.saturating_sub(4), 1);
    let rule = Rect::new(area.x, area.y + 2, area.width, 1);
    let room = Rect::new(
        area.x + 1,
        area.y + 3,
        area.width.saturating_sub(2),
        area.height.saturating_sub(3),
    );
    f.render_widget(Span::styled("─".repeat(rule.width.into()), fg(LINE)), rule);

    let Some(at) = s
        .shown()
        .and_then(|b| s.builds.iter().position(|o| o.id == b.id))
    else {
        f.render_widget(
            Span::styled("Output", fg(TEXT).add_modifier(Modifier::BOLD)),
            bar,
        );
        let b = builder.lim();
        let said = format!(
            "Nothing has run here yet. What lim {b} build or lim {b} run does here shows as it runs."
        );
        f.render_widget(
            Paragraph::new(Line::styled(said, fg(FAINT)))
                .wrap(ratatui::widgets::Wrap { trim: false }),
            room,
        );
        (s.rows, s.height) = (0, room.height.into());
        return None;
    };
    let build = &s.builds[at];
    let lines = &build.log;

    // Its badge, and what can be done with its log.
    let (mark, word, color) = build.badge();
    let mut left = vec![
        Span::styled(
            format!("#{}  ", s.builds.len() - at),
            fg(TEXT).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("{mark} {word}"), fg(color)),
    ];
    if let Some(ms) = build.started_ms() {
        left.push(Span::styled(
            format!(" · {}", crate::journal::clock_of(ms / 1000)),
            fg(MUTED),
        ));
    }
    if let Some(took) = build.took() {
        left.push(Span::styled(format!(" · {}", length(took)), fg(MUTED)));
    }
    if narrow && s.builds.len() > 1 {
        left.push(Span::styled("  [ ] builds", fg(FAINT)));
    }
    f.render_widget(Line::from(left), bar);
    let errors = lines.iter().filter(|l| failing(l)).count();
    let warnings = lines.iter().filter(|l| warning(l)).count();
    let mut buttons: Vec<(String, Option<Hit>, Style)> = vec![];
    if errors > 0 {
        let plural = if errors == 1 { "error" } else { "errors" };
        buttons.push((
            format!(" ✗ {errors} {plural} "),
            Some(Hit::Errors),
            fg(STOPPED).bg(SELECTED),
        ));
    }
    if warnings > 0 {
        buttons.push((format!(" ⚠ {warnings} "), None, fg(WAITING)));
    }
    for (text, hit) in [
        ("⌕ Find", Hit::Find),
        ("⧉ Copy", Hit::Copy),
        ("⇩ Save", Hit::Save),
    ] {
        buttons.push((format!(" {text} "), Some(hit), fg(TEXT).bg(SELECTED)));
    }
    let mut x = bar.right();
    for (text, hit, style) in buttons.into_iter().rev() {
        let width = Line::raw(text.as_str()).width() as u16;
        if x < bar.x + width + 30 {
            break;
        }
        x -= width;
        let at = Rect::new(x, bar.y, width, 1);
        f.render_widget(Span::styled(text, style), at);
        if let Some(hit) = hit {
            drawn.hits.push((at, hit));
        }
        x -= 1;
    }

    // Each line cut to the room, numbered at its start.
    let gutter = lines.len().max(1).to_string().len() + 1;
    let width = usize::from(room.width).saturating_sub(gutter + 1).max(8);
    let mut layout: Vec<(usize, usize)> = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        let pieces = line.chars().count().div_ceil(width).max(1);
        layout.extend((0..pieces).map(|p| (i, p * width)));
    }
    let height = usize::from(room.height);
    let max = layout.len().saturating_sub(height);
    let mut top = s.top;
    if let Some(line) = s.jump.take()
        && let Some(row) = layout.iter().position(|(l, _)| *l == line)
    {
        let wanted = row.saturating_sub(height / 3).min(max);
        top = (wanted < max).then_some(wanted);
    }
    let first = top.unwrap_or(max).min(max);
    let query = s.query.as_deref().map(lowered);
    let marked = s.mark;
    let build = &s.builds[at];
    let lines = &build.log;

    if lines.is_empty() {
        let said = if build.over() {
            "Getting its log…"
        } else {
            "Starting…"
        };
        f.render_widget(Span::styled(said, fg(FAINT)), room);
    }
    for (k, &(i, start)) in layout.iter().skip(first).take(height).enumerate() {
        let y = room.y + k as u16;
        let line = &lines[i];
        let number = if start == 0 {
            format!("{:>w$} ", i + 1, w = gutter - 1)
        } else {
            " ".repeat(gutter)
        };
        let numbered = if marked == Some(i) {
            fg(ACCENT).add_modifier(Modifier::BOLD)
        } else {
            fg(FAINT)
        };
        f.render_widget(
            Span::styled(number, numbered),
            Rect::new(room.x, y, gutter as u16, 1),
        );

        let chars: Vec<char> = line.chars().collect();
        let end = (start + width).min(chars.len());
        let base = if marked == Some(i) {
            class(line).bg(SELECTED)
        } else {
            class(line)
        };
        let mut styles = vec![base; end - start];
        let mut links: Vec<Option<usize>> = vec![None; end - start];
        let mut targets: Vec<Target> = vec![];
        let mut places: Vec<(usize, usize, Target)> = desktop::urls(line)
            .into_iter()
            .map(|(a, b, url)| (a, b, Target::Here(Opens::Url(url))))
            .collect();
        places.extend(
            spots(line)
                .into_iter()
                .map(|(a, b, path, n)| (a, b, Target::Spot(path, n))),
        );
        for (a, b, target) in places {
            let (a, b) = (a.max(start), b.min(end));
            if a >= b {
                continue;
            }
            targets.push(target);
            for c in a..b {
                styles[c - start] = styles[c - start].add_modifier(Modifier::UNDERLINED);
                links[c - start] = Some(targets.len() - 1);
            }
        }
        if let Some(query) = query.as_ref().filter(|q| !q.is_empty()) {
            let low = lowered(line);
            let mut from = 0;
            while from + query.len() <= low.len() {
                if low[from..from + query.len()] == query[..] {
                    for c in from.max(start)..(from + query.len()).min(end) {
                        styles[c - start] = styles[c - start].bg(FOUND);
                    }
                    from += query.len();
                } else {
                    from += 1;
                }
            }
        }
        // Runs of one style and one link, each a span.
        let mut spans = vec![];
        let mut x = room.x + gutter as u16;
        let mut c = start;
        while c < end {
            let (style, link) = (styles[c - start], links[c - start]);
            let mut stop = c + 1;
            while stop < end && styles[stop - start] == style && links[stop - start] == link {
                stop += 1;
            }
            let text: String = chars[c..stop].iter().collect();
            let cells = Line::raw(text.as_str()).width() as u16;
            if let Some(link) = link {
                drawn.link(Rect::new(x, y, cells, 1), targets[link].clone());
            }
            x += cells;
            spans.push(Span::styled(text, style));
            c = stop;
        }
        let text_at = Rect::new(
            room.x + gutter as u16,
            y,
            room.width.saturating_sub(gutter as u16),
            1,
        );
        f.render_widget(Line::from(spans), text_at);
    }
    (s.top, s.rows, s.height) = (top, layout.len(), height);
    top.map(|row| layout.get(row).map_or(0, |(l, _)| l + 1))
}

/// The footer: a search being typed, what was just done, or the keys.
fn bottom(f: &mut Frame, s: &Seen, area: Rect, first: Option<usize>, drawn: &mut Drawn) {
    use crate::theme::{ACCENT, FAINT, MUTED, PANEL, STOPPED, TEXT};
    let fg = |c| Style::new().fg(c);
    f.render_widget(Block::new().style(Style::new().bg(PANEL)), area);
    if let Some(typed) = &s.typing {
        f.render_widget(
            Line::from(vec![
                Span::styled(" Find › ", fg(ACCENT).add_modifier(Modifier::BOLD)),
                Span::styled(typed.as_str(), fg(TEXT)),
                Span::styled("▏", fg(ACCENT)),
            ]),
            area,
        );
        f.render_widget(
            Line::styled("Enter finds · Esc ", fg(FAINT)).right_aligned(),
            area,
        );
        return;
    }
    if let Some((said, _, opens)) = &s.flash {
        let span = match (said.strip_prefix("error: "), opens) {
            (Some(error), _) => Span::styled(format!(" {error}"), fg(STOPPED)),
            (None, Some(opens)) => {
                let text = format!(" {said}");
                let width = (Line::raw(text.as_str()).width() as u16).min(area.width);
                drawn.link(Rect { width, ..area }, Target::Here(opens.clone()));
                Span::styled(text, fg(TEXT).add_modifier(Modifier::UNDERLINED))
            }
            // Plain news in plain ink: only an error is red.
            (None, None) => Span::styled(format!(" {said}"), fg(TEXT)),
        };
        f.render_widget(Paragraph::new(Line::from(span)), area);
        return;
    }
    let total = s.shown().map_or(0, |b| b.log.len());
    let said = match first {
        Some(line) => format!(" Line {line} of {total} · End for the newest · / finds · e the next error"),
        None if area.width > 110 => {
            " Wheel scrolls · / finds · e the next error · c copies · s saves · [ ] builds · an error's file opens in $EDITOR · Ctrl+Q closes".to_owned()
        }
        None => " / finds · e next error · c copies · s saves · Ctrl+Q closes".to_owned(),
    };
    let mark = "limtui ";
    let room_for_mark =
        Line::raw(said.as_str()).width() + mark.len() + 2 <= usize::from(area.width);
    f.render_widget(Paragraph::new(Span::styled(said, fg(MUTED))), area);
    // Whose view this is, at the right, where the hint leaves room.
    if room_for_mark {
        let style = fg(FAINT).add_modifier(Modifier::BOLD);
        f.render_widget(Line::styled(mark, style).right_aligned(), area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn build(id: &str, status: &str, log: &[&str]) -> Build {
        let status = status.to_ascii_uppercase();
        Build {
            id: id.into(),
            exit: Some(if status == "FAILED" { 65 } else { 0 }),
            log: log.iter().map(|l| shown(l)).collect(),
            whole: over(&status),
            status,
            ..Build::default()
        }
    }

    #[test]
    fn a_build_tells_its_start_its_time_and_its_end() {
        let b = build(
            "build-1797698997032745000",
            "failed",
            &["x", "Build completed in 1.416928s"],
        );
        assert_eq!(
            (b.status.as_str(), b.exit, b.whole),
            ("FAILED", Some(65), true)
        );
        assert_eq!(b.started_ms(), Some(1_797_698_997_032));
        assert_eq!(b.took().map(length).as_deref(), Some("1s"));
        assert_eq!(b.badge().1, "Failed");
        let g = build(
            "build-1797698997032745000",
            "SUCCEEDED",
            &["BUILD SUCCESSFUL in 1m 3s"],
        );
        assert_eq!(g.took(), Some(63.0));
        assert_eq!(span("2 mins 4.5 secs"), Some(124.5));
        assert!(!build("build-1", "RUNNING", &[]).over());
    }

    #[test]
    fn a_build_is_told_once_when_seen_to_end_and_never_before_the_first_look() {
        let mut s = Seen::default();
        // What ended before the view opened is not told.
        assert_eq!(
            land(
                &mut s,
                build("build-1797000000000000000", "SUCCEEDED", &["a"])
            ),
            None
        );
        s.looked = true;
        assert_eq!(
            land(
                &mut s,
                build("build-1798000000000000000", "RUNNING", &["b"])
            ),
            None
        );
        let told = land(
            &mut s,
            build(
                "build-1798000000000000000",
                "FAILED",
                &["b", "Build completed in 5s"],
            ),
        );
        assert_eq!(
            told,
            Some(("Build failed".to_owned(), "#2 took 5s (exit 65)".to_owned()))
        );
        assert_eq!(
            land(&mut s, build("build-1798000000000000000", "FAILED", &["b"])),
            None
        );
        // One that ran between two looks, and the list newest first.
        let told = land(
            &mut s,
            build("build-1799000000000000000", "SUCCEEDED", &["c"]),
        );
        assert_eq!(told.map(|t| t.0).as_deref(), Some("Build succeeded"));
        let ids: Vec<&str> = s.builds.iter().map(|b| &b.id[6..10]).collect();
        assert_eq!(ids, ["1799", "1798", "1797"]);
    }

    #[test]
    fn a_running_builds_snapshot_leaves_the_lines_followed() {
        let mut s = Seen::default();
        land(
            &mut s,
            build("build-1798000000000000000", "RUNNING", &["a"]),
        );
        s.following = Some("build-1798000000000000000".into());
        s.builds[0].log = vec!["a".into(), "b".into(), "c".into()];
        land(
            &mut s,
            build(
                "build-1798000000000000000",
                "RUNNING",
                &["a", "b", "c", "d"],
            ),
        );
        assert_eq!(s.builds[0].log.len(), 3, "followed lines kept");
        land(
            &mut s,
            build("build-1798000000000000000", "SUCCEEDED", &["whole"]),
        );
        assert_eq!(s.builds[0].log, ["whole"]);
    }

    #[test]
    fn limruns_list_fills_in_and_never_wipes_a_log() {
        let listed = |id: &str, status: &str| {
            Build::listed(&api::BuildLog {
                id: id.into(),
                status: status.into(),
                exit: Some(0),
                finished_ms: Some(1_797_704_087_112),
                took_ms: Some(4326),
                download: Some("https://logs/x".into()),
                ..api::BuildLog::default()
            })
        };
        let mut s = Seen::default();
        // The first look: listed, nothing told, no log yet.
        assert_eq!(
            land(&mut s, listed("build-1797000000000000000", "SUCCEEDED")),
            None
        );
        assert!(s.builds[0].log.is_empty() && !s.builds[0].whole);
        s.looked = true;
        // Followed as it ran, told at its end; then listed: its lines stay,
        // its time comes from the list.
        land(
            &mut s,
            build("build-1798000000000000000", "RUNNING", &["a", "b"]),
        );
        assert!(
            land(
                &mut s,
                build("build-1798000000000000000", "SUCCEEDED", &["a", "b"])
            )
            .is_some()
        );
        assert_eq!(
            land(&mut s, listed("build-1798000000000000000", "SUCCEEDED")),
            None
        );
        let b = &s.builds[0];
        assert_eq!(
            (b.log.len(), b.took().map(length).as_deref()),
            (2, Some("4s"))
        );
        assert_eq!(b.download.as_deref(), Some("https://logs/x"));
        // Too short for the stream: the list tells it.
        let told = land(&mut s, listed("build-1799000000000000000", "SUCCEEDED"));
        assert_eq!(told.map(|t| t.1).as_deref(), Some("#3 took 4s"));
    }

    #[test]
    fn scrolling_up_stops_at_the_top_and_down_follows_again() {
        let mut s = Seen {
            rows: 100,
            height: 20,
            ..Seen::default()
        };
        s.scroll(-3);
        assert_eq!(s.top, Some(77));
        s.scroll(-1000);
        assert_eq!(s.top, Some(0), "never past the first line");
        s.scroll(1000);
        assert_eq!(s.top, None, "back at the newest, following");
        let mut short = Seen {
            rows: 5,
            height: 20,
            ..Seen::default()
        };
        short.scroll(-3);
        assert_eq!(short.top, None, "a log that fits does not scroll");
    }

    #[test]
    fn an_errors_file_is_found_here_from_where_the_machine_built_it() {
        let line = "/Users/limrun/work/_eph/a2/main/state/workspaces/tiny/Tiny/TinyApp.swift:6:35: error: cannot find 'missing'";
        let found = spots(line);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].0, found[0].3), (0, 6));
        assert!(found[0].2.ends_with("tiny/Tiny/TinyApp.swift"));
        assert_eq!(spots("e: file:///a/b/Main.kt:12:3 Unresolved")[0].3, 12);
        assert!(spots("Created project at /a/Tiny.xcodeproj").is_empty());

        let root = std::env::temp_dir().join(format!("limtui-spot-{}", std::process::id()));
        let here = root.join("tiny");
        std::fs::create_dir_all(here.join("Tiny")).unwrap();
        std::fs::write(here.join("Tiny/TinyApp.swift"), "").unwrap();
        assert_eq!(
            local_of(Path::new(&found[0].2), &here),
            Some(here.join("Tiny/TinyApp.swift"))
        );
        // Run from the folder above, or from another machine's path.
        assert_eq!(
            local_of(Path::new(&found[0].2), &root),
            Some(here.join("Tiny/TinyApp.swift"))
        );
        assert_eq!(
            local_of(Path::new("/home/limrun/x/Tiny/TinyApp.swift"), &here),
            Some(here.join("Tiny/TinyApp.swift"))
        );
        assert_eq!(local_of(Path::new("/nowhere/Else.swift"), &here), None);
        // Never a file outside the folder, by its whole path or by `..`.
        std::fs::write(root.join("outside.swift"), "").unwrap();
        assert_eq!(local_of(&root.join("outside.swift"), &here), None);
        let up = "/x/workspaces/tiny/../outside.swift";
        assert_eq!(local_of(Path::new(up), &here), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn it_shows_its_builds_and_the_chosen_ones_output_as_limruns_page() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        let mut s = Seen::default();
        land(
            &mut s,
            build(
                "build-1797000000000000000",
                "SUCCEEDED",
                &["ok", "Build Succeeded"],
            ),
        );
        land(
            &mut s,
            build(
                "build-1798000000000000000",
                "FAILED",
                &[
                    "/w/workspaces/tiny/Tiny/A.swift:6:35: error: cannot find 'missing'",
                    "see https://example.com/help",
                    "** BUILD FAILED **",
                ],
            ),
        );
        let mut terminal = Terminal::new(TestBackend::new(140, 30)).unwrap();
        let mut drawn = Drawn::default();
        terminal
            .draw(|f| drawn = draw(f, Builder::Xcode, "xcode_1", &mut s))
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        for words in [
            "Build activity",
            "✗ Failed",
            "✓ Succeeded",
            "#2",
            "#1",
            "exit 65",
            "✗ 2 errors",
            "⧉ Copy",
            "⇩ Save",
            "Limrun's page",
            "1 /w/workspaces",
        ] {
            assert!(text.contains(words), "{words} not in the view");
        }
        let links: Vec<&Target> = drawn.links.iter().collect();
        assert!(links.contains(&&Target::Spot("/w/workspaces/tiny/Tiny/A.swift".into(), 6)));
        assert!(links.contains(&&Target::Here(Opens::Url(
            "https://example.com/help".into()
        ))));
        assert!(
            drawn
                .hits
                .iter()
                .any(|(_, h)| *h == Hit::Build("build-1797000000000000000".into()))
        );
        // The next error, then the older build chosen.
        act(&mut s, &drawn, Hit::Errors);
        s.choose(Some("build-1797000000000000000".into()));
        terminal
            .draw(|f| drawn = draw(f, Builder::Xcode, "xcode_1", &mut s))
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(
            text.contains("#1  ✓ Succeeded") && !text.contains("errors"),
            "the older build shown"
        );
    }

    #[test]
    fn errors_and_warnings_read_in_either_form() {
        assert!(failing(
            "[x] /w/A.swift:6:28: cannot find 'missing' in scope"
        ));
        assert!(failing("/w/A.swift:6:28: error: cannot find"));
        assert!(warning("[!] /w/A.swift:2:1: unused"));
        assert!(!failing("Building with Xcode 27.2"));
    }

    #[test]
    fn a_time_reads_shortly() {
        assert_eq!(
            moment("2026-12-19T17:47:09Z").as_deref(),
            Some("12-19 17:47 UTC")
        );
        assert_eq!(moment("eu-central1"), None);
    }

    #[test]
    fn a_builders_id_names_it() {
        assert_eq!(Builder::of_id("xcode_euca_01ab"), Some(Builder::Xcode));
        assert_eq!(Builder::of_id("gradle_euca_01ab"), Some(Builder::Gradle));
        assert_eq!(Builder::of_id("ios_euca_01ab"), None);
        assert_eq!(Builder::of_id("xcode_a b"), None);
    }

    #[test]
    fn its_details_keep_tokens_and_addresses_out() {
        let record = json!({
            "metadata": {"id": "xcode_1", "createdAt": "2026-12-19T01:00:00Z", "name": "users/u/xcode_1"},
            "spec": {"region": "eu-central1", "inactivityTimeout": "5m0s"},
            "status": {"state": "ready", "token": "secret", "apiUrl": "https://x/?token=y", "xcodeVersion": "26.1",
                "password": "secret", "credentials": {"user": "secret"}, "relay": "wss://r/?token=secret"},
        });
        let shown = details(&record);
        let text = format!("{shown:?}");
        assert!(
            text.contains("Created at") && text.contains("Xcode version") && text.contains("26.1"),
            "{text}"
        );
        assert!(
            !text.contains("secret") && !text.contains("https") && !text.contains("users/u"),
            "{text}"
        );
        assert_eq!(gone(&json!({"status": {"state": "terminated", "terminationReason": "InactivityTimeout"}})).as_deref(),
            Some("terminated (InactivityTimeout)"));
        assert_eq!(gone(&record), None);
    }

    const BUILDS: spock_trace::Spec<'static> =
        spock_trace::Spec::new("spec/builds.spock", Some("keeps_end"));
    const ID: &str = "build-1797698997032745000";

    fn listed(status: &str) -> Msg {
        Msg::Listed(Ok(vec![api::BuildLog {
            id: ID.into(),
            status: status.into(),
            exit: (status == "SUCCEEDED").then_some(0),
            finished_ms: None,
            took_ms: None,
            error: None,
            download: None,
        }]))
    }

    /// Runs the view's loop's steps on what is seen, listening to its trace.
    fn steps(take: impl FnOnce(&mut Seen)) -> (Seen, spock_trace::Trace) {
        let trace = spock_trace::Trace::new();
        let _listening = spock_trace::tracing::capture_to(trace.clone());
        let state = json!({ "seen": "None", "looked": false, "notices": 0 });
        tracing::info!(target: "spock::builds", event = "init", state = %state);
        let mut s = Seen::default();
        take(&mut s);
        (s, trace)
    }

    #[test]
    fn the_builds_spec_holds() {
        BUILDS.assert_model_ok();
    }

    #[test]
    fn a_list_from_before_a_build_ended_does_not_end_it_twice() {
        let (s, trace) = steps(|s| {
            list_asked(s);
            assert!(answered(s, "m", Msg::Listed(Ok(vec![]))), "the first list");
            // Asked as it runs, answered after the stream told its end.
            list_asked(s);
            answered(s, "m", Msg::Exec(Exec::Meta(ID.into())));
            answered(s, "m", Msg::Exec(Exec::Line("Compiling".into())));
            answered(s, "m", Msg::Exec(Exec::Exit(0)));
            assert!(!answered(s, "m", listed("RUNNING")));
            list_asked(s);
            answered(s, "m", listed("SUCCEEDED"));
        });
        assert_eq!(s.notified, 1);
        assert_eq!(s.notices[0].0, "Build succeeded");
        assert_eq!(s.builds[0].status, "SUCCEEDED");
        let matched = BUILDS.assert_conforms(&trace);
        for action in ["ask_list", "answer_list", "meta", "exit"] {
            assert!(
                matched.actions.contains(&format!("State::{action}")),
                "{action}"
            );
        }
        // As limtui first was, the late list made it run again.
        let before = spock_trace::check("spec/builds.spock", Some("stale_list"), &trace);
        assert!(
            before.is_err(),
            "the run should not match the old behaviour"
        );
    }

    #[test]
    fn a_build_ended_before_the_view_opened_is_not_told() {
        let (s, trace) = steps(|s| {
            list_asked(s);
            answered(s, "m", listed("SUCCEEDED"));
            list_asked(s);
            answered(s, "m", listed("SUCCEEDED"));
        });
        assert_eq!(s.notified, 0);
        BUILDS.assert_conforms(&trace);
    }

    #[test]
    fn a_failed_first_list_tells_nothing_of_what_ended_before() {
        let (s, trace) = steps(|s| {
            list_asked(s);
            assert!(!answered(s, "m", Msg::Listed(Err("offline".into()))));
            assert!(!s.looked, "no look yet");
            list_asked(s);
            assert!(answered(s, "m", listed("SUCCEEDED")), "the first list");
        });
        assert_eq!(s.notified, 0);
        let matched = BUILDS.assert_conforms(&trace);
        assert!(matched.actions.contains("State::fail_list"));
    }

    #[test]
    fn a_log_that_cannot_be_had_is_not_asked_again_till_chosen() {
        let (mut s, _) = steps(|s| {
            list_asked(s);
            answered(s, "m", listed("SUCCEEDED"));
        });
        assert!(s.asking.insert(ID.into()));
        answered(
            &mut s,
            "m",
            Msg::Fetched {
                id: ID.into(),
                log: None,
                exit: None,
            },
        );
        assert!(s.unfetched.contains(ID) && s.asking.is_empty());
        s.choose(Some(ID.into()));
        assert!(!s.unfetched.contains(ID), "chosen again, asked again");
        // An empty log, fetched, is whole: not asked again either.
        answered(
            &mut s,
            "m",
            Msg::Fetched {
                id: ID.into(),
                log: Some(vec![]),
                exit: Some(0),
            },
        );
        assert!(s.builds[0].whole);
    }

    #[test]
    fn a_long_build_followed_is_fetched_whole_at_its_end() {
        let (s, _) = steps(|s| {
            list_asked(s);
            answered(s, "m", Msg::Listed(Ok(vec![])));
            answered(s, "m", Msg::Exec(Exec::Meta(ID.into())));
            for n in 0..LINES + 5 {
                answered(s, "m", Msg::Exec(Exec::Line(format!("line {n}"))));
            }
            answered(s, "m", Msg::Exec(Exec::Exit(0)));
        });
        let b = &s.builds[0];
        assert!(b.cut && !b.whole, "its start was dropped: fetched whole");
        assert!(b.log.len() <= LINES);
    }

    #[test]
    fn a_build_seen_running_then_ended_in_a_list_is_told_once() {
        let (s, trace) = steps(|s| {
            list_asked(s);
            answered(s, "m", listed("RUNNING"));
            // Too short for the stream: the list tells its end.
            list_asked(s);
            answered(s, "m", listed("SUCCEEDED"));
            list_asked(s);
            answered(s, "m", listed("SUCCEEDED"));
        });
        assert_eq!(s.notified, 1);
        BUILDS.assert_conforms(&trace);
    }
}
