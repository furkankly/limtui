//! What the console reads beside the picture: the machine's log, an app's
//! output, the apps' numbers, its model's name, an iPhone's clipboard,
//! each from the machine's API as it comes. A recording and an install are
//! `lim` commands, as an agent would run them: `lim` uploads and downloads.

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::api::{self, Reach};
use crate::lim::Kind;

/// The most log lines kept.
const LINES: usize = 1000;

/// One app's latest numbers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    pub name: String,
    pub cpu: f64,
    /// In megabytes.
    pub memory: Option<f64>,
    /// The most memory it has used, in megabytes.
    pub peak: Option<f64>,
    pub threads: Option<u64>,
    /// Bytes a second.
    pub disk_read: Option<f64>,
    pub disk_write: Option<f64>,
    /// Its busiest threads, by name, and their CPU.
    pub busiest: Vec<(String, f64)>,
}

/// How long a list of the device's apps is kept: one installed since shows
/// after it.
const RELIST: Duration = Duration::from_secs(30);

/// The seconds of an app's numbers kept, for its charts: ten minutes, as
/// Limrun's console keeps.
pub const HISTORY: usize = 600;

/// An app on the device, as it lists its apps.
#[derive(Clone, Debug, PartialEq)]
pub struct Installed {
    pub id: String,
    pub name: String,
    /// Installed by you, not the system's.
    pub yours: bool,
}

/// Which stream a line came from: the device's log, the apps' numbers, or
/// an app's output, by the watch it was read for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    Logs,
    Perf,
    Output(u64),
}

/// What the side's threads found, for the view to give it.
pub enum Said {
    Line(Stream, String),
    /// A stream ended by itself, and why.
    Ended(Stream, String),
    /// A stream ended because it was asked to.
    Stopped(Stream),
    Installed(Result<Vec<Installed>, String>),
    /// The device's time as its log began.
    CrashSince(String),
    /// Where an Android's log got to, to go on from.
    LogcatAt(api::Cursor),
    /// The logcat run on the machine now, or none.
    LogcatRun(Option<String>),
    /// The watch whose reader has the app log capture limview started, and
    /// the app; None for one it joined that is not limview's.
    Captured(u64, Option<String>),
}

/// The same app's crash told once in this long: a crash is logged by more
/// than one part of the system.
const CRASH_ONCE: Duration = Duration::from_secs(10);

/// How long an ended stream waits to start again.
const AGAIN: Duration = Duration::from_secs(10);

/// Whether a stream starts now: not while it runs, nor just after it ended.
fn starts(running: &mut bool, ended_at: Option<Instant>) -> bool {
    if *running || ended_at.is_some_and(|t| t.elapsed() < AGAIN) {
        return false;
    }
    *running = true;
    true
}

/// The machine, for what is asked of it on threads of their own: `lim`'s
/// commands and the machine's API.
#[derive(Clone)]
pub struct Device {
    kind: Kind,
    id: String,
    /// Where the machine's API is, and its token, as `lim` gave them when
    /// the view started: a Windows machine has it too.
    reach: Option<Arc<Reach>>,
}

/// What the console reads beside the picture, owned by the view: what the
/// streams said, and what reads them.
pub struct Side {
    device: Device,
    tell: crate::Tell<Said>,
    /// The machine's own API serves its apps: not a Windows machine's.
    lists_apps: bool,
    logs: VecDeque<String>,
    logging: bool,
    apps: HashMap<String, App>,
    /// Each app's CPU and memory, a sample a second.
    history: HashMap<String, VecDeque<(f64, Option<f64>)>>,
    measuring: bool,
    /// The apps on the device, once asked.
    installed: Option<Result<Vec<Installed>, String>>,
    /// When the apps were last listed.
    listed_at: Option<Instant>,
    listing: bool,
    /// The app whose output is followed, and what it said.
    watching: Option<String>,
    output: VecDeque<String>,
    output_ended: Option<String>,
    /// Which watch is the newest: lines of one before it are not shown.
    watch: u64,
    watcher: Option<Arc<AtomicBool>>,
    /// Where the app's output and the device's log are written as they
    /// come, once saved: the output's for the watch it was saved in.
    output_file: Option<(u64, std::fs::File)>,
    logs_file: Option<std::fs::File>,
    /// Apps seen to crash in the log, not yet told; and when each was last.
    crashes: Vec<String>,
    crashed_at: HashMap<String, Instant>,
    /// Android tells the app a line after its fatal exception.
    fatal: bool,
    /// The device's time as its log began, as Android's lines start: a
    /// crash before it is old, as logcat gives its newest lines first.
    crash_since: Option<String>,
    /// What the last stream said when it ended, when it ended badly.
    logs_ended: Option<String>,
    perf_ended: Option<String>,
    /// When each stream ended: it starts again a while after.
    logs_ended_at: Option<Instant>,
    perf_ended_at: Option<Instant>,
    /// What ends each stream read.
    running: Vec<(Stream, Arc<AtomicBool>)>,
    /// Where an Android's log got to, and its logcat run on the machine.
    logcat_at: api::Cursor,
    logcat_run: Option<String>,
    /// The app log capture limview started, on an Android, by the watch
    /// whose reader has it: one runs at a time.
    capture: Option<(u64, String)>,
}

/// What each kind of machine streams: its log, and its apps' numbers.
fn streams(kind: Kind) -> (Option<&'static str>, bool) {
    match kind {
        Kind::Iphone => (Some("syslog"), true),
        Kind::Android => (Some("logcat"), true),
        Kind::Macos => (None, true),
        Kind::Windows => (None, false),
    }
}

/// An iPhone's clipboard, through `simctl` on its machine, as `lim ios
/// clipboard` does.
impl crate::clipboard::Pasteboard for Device {
    fn get(&self) -> Result<String, String> {
        let text = api::simctl(&*self.reach()?, &["pbpaste", "booted"], None)?;
        Ok(text.strip_suffix('\n').unwrap_or(&text).to_owned())
    }

    fn set(&self, text: &str) -> Result<(), String> {
        api::simctl(&*self.reach()?, &["pbcopy", "booted"], Some(text)).map(drop)
    }
}

impl Device {
    /// The machine's API, as `lim` told it when the view started.
    fn reach(&self) -> Result<Arc<Reach>, String> {
        self.reach
            .clone()
            .ok_or_else(|| format!("lim gave no token for {}", self.id))
    }

    /// Runs a command on an Android, as `lim android adb-shell` does: what
    /// it printed.
    pub fn shell(&self, command: &str) -> Result<String, String> {
        api::shell(&*self.reach()?, command)
    }

    /// Runs `lim <kind> <args> --id <id>` to its end: what it printed, or why
    /// it failed.
    pub fn run(&self, args: &[&str]) -> Result<String, String> {
        let mut all = vec![self.kind.lim()];
        all.extend(args.iter().take_while(|a| **a != "--"));
        all.extend(["--id", self.id.as_str()]);
        all.extend(args.iter().skip_while(|a| **a != "--"));
        let out = lim(&all)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| format!("could not run lim: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            let said = String::from_utf8_lossy(&out.stderr);
            let last = said.lines().rev().map(plain).find(|l| !l.trim().is_empty());
            Err(lims_words(last.as_deref().unwrap_or("lim failed")))
        }
    }

    /// The device's model, where the machine tells it: "iPhone 16 Pro".
    pub fn model(&self) -> Option<String> {
        match self.kind {
            Kind::Iphone => model_in(&api::device_info(&*self.reach().ok()?).ok()?),
            Kind::Android => {
                let said = api::shell(&*self.reach().ok()?, "getprop ro.product.model").ok()?;
                let model = plain(said.trim());
                // A name, not a build's: "Pixel 9", not "sdk_gphone64_x86_64".
                let named = model.contains(' ') || !model.contains('_');
                (named && !model.is_empty() && model.len() < 60).then_some(model)
            }
            Kind::Windows | Kind::Macos => None,
        }
    }

    /// Opens a web address on a desktop, which has no command of its own for it.
    pub fn open_on_desktop(&self, url: &str) -> Result<(), String> {
        let command = match self.kind {
            Kind::Windows => format!("Start-Process {}", powershell_quoted(url)),
            Kind::Macos => format!("open '{}'", url.replace('\'', "'\\''")),
            Kind::Iphone | Kind::Android => return Err("a phone opens it itself".into()),
        };
        api::run(&*self.reach()?, &command)
    }
}

impl Side {
    /// `tell` gives the view what the side's threads find, for `take`.
    pub fn new(kind: Kind, id: &str, reach: Option<Arc<Reach>>, tell: crate::Tell<Said>) -> Self {
        Self {
            device: Device {
                kind,
                id: id.to_owned(),
                reach,
            },
            tell,
            lists_apps: api::Api::serves(kind),
            logs: VecDeque::new(),
            logging: false,
            apps: HashMap::new(),
            history: HashMap::new(),
            measuring: false,
            installed: None,
            listed_at: None,
            listing: false,
            watching: None,
            output: VecDeque::new(),
            output_ended: None,
            watch: 0,
            watcher: None,
            output_file: None,
            logs_file: None,
            crashes: vec![],
            crashed_at: HashMap::new(),
            fatal: false,
            crash_since: None,
            logs_ended: None,
            perf_ended: None,
            logs_ended_at: None,
            perf_ended_at: None,
            running: vec![],
            logcat_at: api::Cursor::default(),
            logcat_run: None,
            capture: None,
        }
    }

    /// The machine, for a thread of its own.
    pub fn device(&self) -> Device {
        self.device.clone()
    }

    fn kind(&self) -> Kind {
        self.device.kind
    }

    pub fn has_logs(&self) -> bool {
        streams(self.kind()).0.is_some()
    }

    pub fn has_perf(&self) -> bool {
        streams(self.kind()).1
    }

    /// Takes in what a thread of the side's found.
    pub fn take(&mut self, said: Said) {
        match said {
            Said::Line(Stream::Logs, line) => self.log_line(&line),
            Said::Line(Stream::Perf, line) => {
                if let Some(app) = serde_json::from_str(&line).ok().as_ref().and_then(sample) {
                    let history = self.history.entry(app.name.clone()).or_default();
                    if history.len() == HISTORY {
                        history.pop_front();
                    }
                    history.push_back((app.cpu, app.memory));
                    self.apps.insert(app.name.clone(), app);
                }
            }
            Said::Line(Stream::Output(watch), line) => {
                if self.watch != watch {
                    return;
                }
                let line = output_line(&line);
                if let Some((_, file)) = self.output_file.as_mut().filter(|(w, _)| *w == watch) {
                    let _ = writeln!(file, "{line}");
                }
                if self.output.len() == LINES {
                    self.output.pop_front();
                }
                self.output.push_back(line);
            }
            Said::Ended(stream, why) => {
                self.running.retain(|(s, _)| *s != stream);
                match stream {
                    Stream::Logs => {
                        self.logs_ended = Some(why);
                        (self.logging, self.logs_ended_at) = (false, Some(Instant::now()));
                    }
                    Stream::Perf => {
                        self.perf_ended = Some(why);
                        (self.measuring, self.perf_ended_at) = (false, Some(Instant::now()));
                    }
                    Stream::Output(watch) => {
                        if self.watch == watch {
                            self.output_ended = Some(why);
                        }
                        self.let_go_capture(watch);
                    }
                }
            }
            Said::Stopped(stream) => {
                self.running.retain(|(s, _)| *s != stream);
                if let Stream::Output(watch) = stream {
                    self.let_go_capture(watch);
                }
            }
            Said::Installed(apps) => {
                (self.installed, self.listing) = (Some(apps), false);
                self.listed_at = Some(Instant::now());
            }
            Said::CrashSince(now) => self.crash_since = Some(now),
            Said::LogcatAt(cursor) => self.logcat_at = cursor,
            Said::LogcatRun(run) => self.logcat_run = run,
            Said::Captured(watch, Some(app)) => self.capture = Some((watch, app)),
            Said::Captured(watch, None) => {
                if self.capture.as_ref().is_some_and(|(w, _)| *w == watch) {
                    self.capture = None;
                }
            }
        }
    }

    /// A line of the device's log: kept, written where it is saved, and
    /// read for crashes.
    fn log_line(&mut self, line: &str) {
        let kind = self.kind();
        let line = plain(line);
        let crash = crashed(kind, &line, &mut self.fatal);
        if let Some(app) = crash.filter(|_| new(kind, &line, self.crash_since.as_deref())) {
            let again = self
                .crashed_at
                .get(&app)
                .is_some_and(|at| at.elapsed() < CRASH_ONCE);
            if !again {
                self.crashed_at.insert(app.clone(), Instant::now());
                self.crashes.push(app);
            }
        }
        let line = short(&line);
        if let Some(file) = self.logs_file.as_mut() {
            let _ = writeln!(file, "{line}");
        }
        if self.logs.len() == LINES {
            self.logs.pop_front();
        }
        self.logs.push_back(line);
    }

    /// The reader for `watch` ended: the capture it has is stopped, on a
    /// thread of its own. One a newer watch has is that one's.
    fn let_go_capture(&mut self, watch: u64) {
        if self.capture.as_ref().is_none_or(|(w, _)| *w != watch) {
            return;
        }
        self.capture = None;
        if let Some(reach) = self.device.reach.clone() {
            std::thread::spawn(move || api::stop_capture(&reach));
        }
    }

    /// Starts the machine's log, once.
    pub fn logs(&mut self) {
        if !self.has_logs() {
            return;
        }
        if !starts(&mut self.logging, self.logs_ended_at) {
            return;
        }
        self.logs_ended = None;
        // Read again after it ended, the log goes on from where it got to:
        // crashes count from the device's time when it was first read.
        let kind = self.kind();
        if kind == Kind::Android && self.crash_since.is_none() {
            // Asked apart: the log's start does not wait for it.
            let (device, tell) = (self.device(), self.tell.clone());
            std::thread::spawn(move || {
                let Ok(said) = device.shell("date '+%m-%d %H:%M:%S'") else {
                    return;
                };
                let now = said.lines().map(str::trim).rfind(|l| stamped(l).is_some());
                if let Some(now) = now {
                    tell(Said::CrashSince(now.to_owned()));
                }
            });
        }
        let (from, tell) = (self.logcat_at.clone(), self.tell.clone());
        self.follow(Stream::Logs, move |reach, stop, each| match kind {
            Kind::Iphone => api::syslog(reach, stop, each),
            _ => {
                let mut cursor = from;
                let run = &mut |run: Option<&str>| tell(Said::LogcatRun(run.map(str::to_owned)));
                let read = api::logcat(reach, LINES, stop, &mut cursor, run, each);
                tell(Said::LogcatAt(cursor));
                read
            }
        });
    }

    /// Starts the apps' numbers, a sample of each a second, once.
    pub fn perf(&mut self) {
        if !self.has_perf() || !starts(&mut self.measuring, self.perf_ended_at) {
            return;
        }
        self.perf_ended = None;
        self.follow(Stream::Perf, api::performance);
    }

    /// The apps on the device, as it lists them, asked in the background:
    /// again after a while, sooner after a failure.
    pub fn installed(&mut self) -> Option<&Result<Vec<Installed>, String>> {
        let fresh = match (&self.installed, self.listed_at) {
            (Some(Ok(_)), Some(at)) => at.elapsed() < RELIST,
            (Some(Err(_)), Some(at)) => at.elapsed() < AGAIN,
            _ => false,
        };
        if !fresh && !self.listing {
            self.listing = true;
            let (reach, tell) = (self.device.reach.clone(), self.tell.clone());
            let (kind, lists) = (self.kind(), self.lists_apps);
            std::thread::spawn(move || {
                let apps = match reach.filter(|_| lists) {
                    Some(reach) => api::apps(&reach),
                    None => Err(format!("the {} machine lists no apps", kind.name())),
                };
                tell(Said::Installed(apps));
            });
        }
        self.installed.as_ref()
    }

    /// The apps as last listed, without asking again.
    pub fn listed(&self) -> Option<&Result<Vec<Installed>, String>> {
        self.installed.as_ref()
    }

    /// Follows one app's output, in place of the one followed before.
    pub fn watch(&mut self, app: &str) {
        if self.watching.as_deref() == Some(app) && self.output_ended.is_none() {
            return;
        }
        self.watch += 1;
        self.watching = Some(app.to_owned());
        self.output.clear();
        self.output_ended = None;
        if let Some(before) = self.watcher.take() {
            before.store(true, Relaxed);
        }
        let watch = self.watch;
        // The capture limview started goes to this reader: the one before
        // no longer stops it when it ends.
        let ours = self.capture.take().map(|(_, app)| app);
        let (app, tell) = (app.to_owned(), self.tell.clone());
        let stop = self.follow(Stream::Output(watch), move |reach, stop, each| {
            let captured = &mut |app: Option<&str>| {
                tell(Said::Captured(watch, app.map(str::to_owned)));
            };
            api::app_log(reach, &app, ours.as_deref(), captured, stop, each)
        });
        self.watcher = Some(stop);
    }

    /// The app followed, its newest lines, and why it ended if it did.
    pub fn output(&self, count: usize) -> (Option<&str>, Vec<&str>, Option<&str>) {
        let from = self.output.len().saturating_sub(count);
        (
            self.watching.as_deref(),
            self.output.iter().skip(from).map(String::as_str).collect(),
            self.output_ended.as_deref(),
        )
    }

    /// Writes the followed app's output to `path`, and what it says after as
    /// it comes.
    pub fn save_output(&mut self, path: &std::path::Path) -> std::io::Result<()> {
        let mut file = std::fs::File::create(path)?;
        for line in &self.output {
            writeln!(file, "{line}")?;
        }
        self.output_file = Some((self.watch, file));
        Ok(())
    }

    /// Writes the device's log to `path`, and what it says after as it comes.
    pub fn save_logs(&mut self, path: &std::path::Path) -> std::io::Result<()> {
        let mut file = std::fs::File::create(path)?;
        for line in &self.logs {
            writeln!(file, "{line}")?;
        }
        self.logs_file = Some(file);
        Ok(())
    }

    /// The apps seen to crash since last asked.
    pub fn crashes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.crashes)
    }

    /// Whether the device's log is watched for crashes: a phone's.
    pub fn watches_crashes(&self) -> bool {
        self.has_logs()
    }

    /// Clears what the followed app said, as Limrun's Clear console does.
    pub fn clear_output(&mut self) {
        self.output.clear();
    }

    /// An app's CPU and memory, a sample a second, oldest first.
    pub fn history(&self, app: &str) -> Vec<(f64, Option<f64>)> {
        self.history
            .get(app)
            .map(|h| h.iter().copied().collect())
            .unwrap_or_default()
    }

    /// Reads one of the machine's streams on a thread of its own, till what
    /// it returns is set: `read` is given the machine's API, that flag, and
    /// where each line goes. Each line, and how it ended, are told.
    fn follow(
        &mut self,
        stream: Stream,
        read: impl FnOnce(&Reach, &AtomicBool, &mut dyn FnMut(&str)) -> Result<(), String>
        + Send
        + 'static,
    ) -> Arc<AtomicBool> {
        let stop = Arc::new(AtomicBool::new(false));
        self.running.push((stream, stop.clone()));
        let (flag, reach, tell) = (stop.clone(), self.device.reach(), self.tell.clone());
        std::thread::spawn(move || {
            let each = &mut |line: &str| tell(Said::Line(stream, line.to_owned()));
            let said = reach.and_then(|reach| read(&reach, &flag, each));
            tell(if flag.load(Relaxed) {
                Said::Stopped(stream)
            } else {
                Said::Ended(stream, said.err().unwrap_or_else(|| "it ended".into()))
            });
        });
        stop
    }

    /// The newest log lines, oldest first, and why it ended if it did.
    pub fn log_lines(&self, count: usize) -> (Vec<&str>, Option<&str>) {
        let from = self.logs.len().saturating_sub(count);
        (
            self.logs.iter().skip(from).map(String::as_str).collect(),
            self.logs_ended.as_deref(),
        )
    }

    /// The apps, busiest first, and why the numbers ended if they did.
    pub fn apps(&self) -> (Vec<&App>, Option<&str>) {
        let mut apps: Vec<&App> = self.apps.values().collect();
        apps.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(a.name.cmp(&b.name)));
        (apps, self.perf_ended.as_deref())
    }

    /// Ends every stream, the logcat run on the machine and the app log
    /// capture limview started. Waits a moment for the machine.
    pub fn stop(&mut self) {
        for (_, stop) in self.running.drain(..) {
            stop.store(true, Relaxed);
        }
        let Some(reach) = self.device.reach.clone() else {
            return;
        };
        // At once: a reader waiting on a quiet stream would end them only
        // at its next line, after the view is gone.
        if let Some(run) = self.logcat_run.take() {
            api::end_logcat(&reach, &run);
        }
        if self.capture.take().is_some() {
            api::stop_capture(&reach);
        }
    }
}

fn lim(args: &[&str]) -> Command {
    let mut command = Command::new("lim");
    command.args(args).stdin(Stdio::null());
    command
}

/// The app a line of the device's log says crashed. An iPhone's launchd
/// says an app's service exited by a signal; Android says FATAL EXCEPTION,
/// and the app on a line after, or ANR for an app that stopped answering.
fn crashed(kind: Kind, line: &str, fatal: &mut bool) -> Option<String> {
    let word = |from: &str, ends: &[char]| -> Option<String> {
        let at = line.find(from)? + from.len();
        let rest = line[at..].trim_start();
        let app: String = rest.chars().take_while(|c| !ends.contains(c)).collect();
        (!app.is_empty()).then_some(app)
    };
    match kind {
        Kind::Iphone => {
            // Ended by whom closed it, not crashed.
            let closed = line.contains("SIGKILL") || line.contains("SIGTERM");
            let by_launchd = line.contains("exited due to SIG")
                || line.contains("exited abnormally")
                || line.contains("crashed");
            let by_runningboard = line.contains("Process exited") && line.contains("domain:signal");
            if closed {
                None
            } else if by_launchd && line.contains("UIKitApplication:") {
                word("UIKitApplication:", &['[', ')', ' '])
            } else if by_runningboard {
                word("app<", &['(', '>', ':'])
            } else {
                None
            }
        }
        Kind::Android => {
            if line.contains("FATAL EXCEPTION") {
                *fatal = true;
                return None;
            }
            if *fatal && let Some(app) = word("Process:", &[',', ' ', ':']) {
                *fatal = false;
                return Some(app);
            }
            word("ANR in", &[' ', ',', '(', ':'])
        }
        Kind::Macos | Kind::Windows => None,
    }
}

/// The time an Android log line starts with: `12-19 16:28:06`, which reads
/// in order as text.
fn stamped(line: &str) -> Option<&str> {
    let at = line.get(..14)?;
    let shape = at.bytes().enumerate().all(|(n, b)| match n {
        2 => b == b'-',
        5 => b == b' ',
        8 | 11 => b == b':',
        _ => b.is_ascii_digit(),
    });
    shape.then_some(at)
}

/// Whether a line is of now, not of the log kept before it was asked for.
/// An iPhone's log comes as it is written.
fn new(kind: Kind, line: &str, since: Option<&str>) -> bool {
    match kind {
        Kind::Android => since.is_some_and(|since| stamped(line).is_some_and(|at| at >= since)),
        _ => true,
    }
}

/// What `lim` said of a failure: the message of its JSON, where it said one.
fn lims_words(said: &str) -> String {
    let said = said.trim();
    serde_json::from_str::<Value>(said)
        .ok()
        .and_then(|v| {
            let error = v.get("error")?;
            error
                .get("message")
                .and_then(Value::as_str)
                .or_else(|| error.as_str())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| said.to_owned())
}

/// What an app's sample says, whatever `lim` names its fields.
fn sample(v: &Value) -> Option<App> {
    let v = v.get("sample").unwrap_or(v);
    let object = v.as_object()?;
    let name = [
        "app",
        "bundleId",
        "bundle_id",
        "package",
        "packageName",
        "name",
        "process",
        "command",
    ]
    .iter()
    .find_map(|k| object.get(*k).and_then(Value::as_str))?
    .to_owned();
    let number = |words: &[&str]| {
        object.iter().find_map(|(k, v)| {
            let k = k.to_ascii_lowercase();
            words
                .iter()
                .any(|w| k.contains(w))
                .then(|| v.as_f64())
                .flatten()
        })
    };
    let cpu = number(&["cpu"])?;
    let exact = |key: &str| object.get(key).and_then(Value::as_f64);
    let memory = number(&["mem", "rss", "footprint"]).map(|m| {
        // Bytes, kilobytes or megabytes: whichever gives a phone's sizes.
        if m > 64.0 * 1024.0 * 1024.0 {
            m / 1024.0 / 1024.0
        } else if m > 64.0 * 1024.0 {
            m / 1024.0
        } else {
            m
        }
    });
    let megabytes = |b: f64| b / 1024.0 / 1024.0;
    let busiest = object
        .get("topThreads")
        .and_then(Value::as_array)
        .map(|all| {
            all.iter()
                .filter_map(|t| {
                    let name = t["name"].as_str().unwrap_or("").to_owned();
                    Some((name, t["cpuPercent"].as_f64()?))
                })
                .take(5)
                .collect()
        })
        .unwrap_or_default();
    Some(App {
        name,
        cpu,
        memory,
        peak: exact("peakFootprintBytes").map(megabytes),
        threads: object.get("threadCount").and_then(Value::as_u64),
        disk_read: exact("diskReadBytesPerSecond"),
        disk_write: exact("diskWriteBytesPerSecond"),
        busiest,
    })
}

/// The apps the device lists, yours first, then by name.
pub(crate) fn installed(v: &Value) -> Vec<Installed> {
    let all = v
        .as_array()
        .or_else(|| v.get("apps").and_then(Value::as_array))
        .cloned()
        .unwrap_or_default();
    let mut apps: Vec<Installed> = all
        .iter()
        .filter_map(|a| {
            let id = ["bundleId", "packageName", "package", "id"]
                .iter()
                .find_map(|k| a.get(*k).and_then(Value::as_str))
                .or_else(|| a.as_str())?
                .to_owned();
            let name = ["name", "label", "displayName"]
                .iter()
                .find_map(|k| a.get(*k).and_then(Value::as_str))
                .filter(|n| !n.is_empty())
                .unwrap_or(&id)
                .to_owned();
            let kind = a["installType"].as_str().unwrap_or("").to_ascii_lowercase();
            let yours = kind.contains("user") || a["system"] == Value::Bool(false);
            Some(Installed { id, name, yours })
        })
        .collect();
    apps.sort_by(|a, b| {
        b.yours
            .cmp(&a.yours)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    apps
}

/// A line of an app's output: plain, or JSON with its line.
fn output_line(line: &str) -> String {
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return plain(line);
    };
    let text = ["line", "message", "text", "msg", "log"]
        .iter()
        .find_map(|k| v.get(*k).and_then(Value::as_str));
    match text {
        Some(text) => plain(text),
        None if v.is_object() => plain(line),
        None => plain(v.as_str().unwrap_or(line)),
    }
}

/// A model's name, wherever `info` puts it.
fn model_in(info: &Value) -> Option<String> {
    let info = info
        .get("device")
        .or_else(|| info.get("info"))
        .unwrap_or(info);
    ["model", "modelName", "deviceName", "deviceType", "name"]
        .iter()
        .find_map(|k| info.get(*k).and_then(Value::as_str))
        .map(str::to_owned)
        .filter(|m| !m.is_empty())
}

/// A log line with its time of day only: "00:09:59 D SpringBoard…" for
/// "2026-12-19 00:09:59.287907 D SpringBoard…", or Android's "12-19 …".
fn short(line: &str) -> String {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let mut words = line.splitn(3, ' ');
    let (Some(date), Some(time)) = (words.next(), words.next()) else {
        return line.to_owned();
    };
    let dated = date.split('-').all(digits) && date.contains('-');
    let (clock, fraction) = time.split_once('.').unwrap_or((time, "0"));
    let timed = clock.split(':').all(digits) && clock.matches(':').count() == 2 && digits(fraction);
    if dated && timed {
        format!("{clock} {}", words.next().unwrap_or("").trim_start())
    } else {
        line.to_owned()
    }
}

/// Text as one PowerShell word, in single quotes. PowerShell ends such a
/// string at a typographic single quote too, so each is doubled as `'` is.
fn powershell_quoted(text: &str) -> String {
    let mut quoted = String::from("'");
    for c in text.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
            quoted.push(c);
        }
        quoted.push(c);
    }
    quoted.push('\'');
    quoted
}

/// A line without its colours.
pub fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            continue;
        }
        if c == '\t' {
            out.push_str("  ");
        } else if !c.is_control() {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_sample_is_read_whatever_its_names() {
        let app = sample(
            &json!({"bundleId": "com.apple.Maps", "cpuPercent": 12.5, "memoryBytes": 157_286_400}),
        );
        assert_eq!(
            app,
            Some(App {
                name: "com.apple.Maps".into(),
                cpu: 12.5,
                memory: Some(150.0),
                ..App::default()
            })
        );
        let app = sample(
            &json!({"bundleId": "a.b", "cpuPercent": 1.0, "footprintBytes": 1_048_576,
            "peakFootprintBytes": 2_097_152, "threadCount": 9, "diskReadBytesPerSecond": 10.0,
            "diskWriteBytesPerSecond": 0.0, "topThreads": [{"name": "main", "cpuPercent": 0.5}]}),
        )
        .unwrap();
        assert_eq!((app.peak, app.threads), (Some(2.0), Some(9)));
        assert_eq!((app.disk_read, app.disk_write), (Some(10.0), Some(0.0)));
        assert_eq!(app.busiest, vec![("main".to_owned(), 0.5)]);
        let app = sample(&json!({"package": "com.android.chrome", "cpu": 3.0, "rssKb": 204_800}));
        assert_eq!(app.unwrap().memory, Some(200.0));
        assert_eq!(sample(&json!({"note": "warming up"})), None);
    }

    #[test]
    fn the_apps_listed_put_yours_first() {
        let apps = installed(&json!([
            {"bundleId": "com.apple.mobilesafari", "name": "Safari", "installType": "System"},
            {"bundleId": "com.you.app", "name": "zebra", "installType": "User"},
            {"bundleId": "com.apple.Maps", "name": "Maps", "installType": "System"},
            {"packageName": "com.android.chrome"}
        ]));
        let names: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["zebra", "com.android.chrome", "Maps", "Safari"]);
        assert!(apps[0].yours && !apps[2].yours);
    }

    #[test]
    fn an_apps_output_reads_as_its_lines() {
        assert_eq!(
            output_line(r#"{"ts":1,"bundleId":"a","line":"hi\tthere"}"#),
            "hi  there"
        );
        assert_eq!(output_line("plain words"), "plain words");
        assert_eq!(output_line(r#""quoted""#), "quoted");
    }

    #[test]
    fn a_web_address_stays_one_word_in_powershell() {
        assert_eq!(
            powershell_quoted("https://a.b/?q=it's"),
            "'https://a.b/?q=it''s'"
        );
        // A typographic quote would end the string: doubled, it is a quote.
        assert_eq!(
            powershell_quoted("https://a.b/\u{2019};calc"),
            "'https://a.b/\u{2019}\u{2019};calc'"
        );
    }

    #[test]
    fn an_ended_stream_waits_before_it_starts_again() {
        let mut running = false;
        assert!(starts(&mut running, None));
        assert!(!starts(&mut running, None), "not twice");
        running = false;
        assert!(
            !starts(&mut running, Some(Instant::now())),
            "not just after it ended"
        );
        assert!(starts(&mut running, Some(Instant::now() - AGAIN)));
    }

    #[test]
    fn a_log_line_keeps_its_time_of_day() {
        assert_eq!(
            short("2026-12-19 00:09:59.287907 D SpringBoard[1] hi"),
            "00:09:59 D SpringBoard[1] hi"
        );
        assert_eq!(
            short("12-19 00:09:59.287  1234  1234 D Tag: msg"),
            "00:09:59 1234  1234 D Tag: msg"
        );
        assert_eq!(short("}, with animation: true"), "}, with animation: true");
    }

    #[test]
    fn a_crash_in_the_log_names_its_app() {
        let mut fatal = false;
        let mut seen = |kind, line: &str| crashed(kind, line, &mut fatal);
        assert_eq!(
            seen(
                Kind::Iphone,
                "launchd_sim[1]: (UIKitApplication:com.you.app[a1b2][rb-legacy]) Service exited due to SIGABRT"
            )
            .as_deref(),
            Some("com.you.app")
        );
        assert_eq!(
            seen(
                Kind::Iphone,
                "SpringBoard: UIKitApplication:com.you.app launched"
            ),
            None
        );
        assert_eq!(
            seen(
                Kind::Iphone,
                "runningboardd: [app<com.you.app((null))>:10609] Process exited: <RBSProcessExitContext| specific, status:<RBSProcessExitStatus| domain:signal(2) code:SIGSEGV(11)>>"
            )
            .as_deref(),
            Some("com.you.app")
        );
        // Closed by a person or by Terminate: not a crash.
        assert_eq!(
            seen(
                Kind::Iphone,
                "launchd_sim: (UIKitApplication:com.you.app[a1b2][rb-legacy]) Service exited due to SIGKILL | sent by mobile"
            ),
            None
        );
        assert_eq!(
            seen(Kind::Android, "E AndroidRuntime: FATAL EXCEPTION: main"),
            None
        );
        assert_eq!(
            seen(
                Kind::Android,
                "E AndroidRuntime: Process: com.you.app:remote, PID: 4242"
            )
            .as_deref(),
            Some("com.you.app")
        );
        assert_eq!(
            seen(Kind::Android, "I Other: Process: com.else, PID: 1"),
            None
        );
        assert_eq!(
            seen(
                Kind::Android,
                "E ActivityManager: ANR in com.you.app (com.you.app/.Main)"
            )
            .as_deref(),
            Some("com.you.app")
        );
    }

    #[test]
    fn a_crash_from_before_the_log_was_asked_for_is_old() {
        let line = "12-19 16:28:06.591 82564 17028 E AndroidRuntime: Process: x, PID: 1";
        assert_eq!(stamped(line), Some("12-19 16:28:06"));
        assert_eq!(stamped("--------- beginning of main"), None);
        assert!(
            !new(Kind::Android, line, None),
            "the device's time not known yet"
        );
        assert!(!new(Kind::Android, line, Some("12-19 16:30:00")));
        assert!(new(Kind::Android, line, Some("12-19 16:28:06")));
        assert!(new(Kind::Iphone, "anything", None));
    }

    #[test]
    fn lims_failures_read_as_its_words() {
        assert_eq!(
            lims_words(
                r#"{"error":{"code":"CLI_ERROR","message":"command android:list-apps not found"}}"#
            ),
            "command android:list-apps not found"
        );
        assert_eq!(lims_words(" plain failure "), "plain failure");
    }

    #[test]
    fn colours_and_tabs_go() {
        assert_eq!(plain("\x1b[31merror\x1b[0m\there"), "error  here");
    }

    #[test]
    fn a_model_is_found() {
        assert_eq!(
            model_in(&json!({"device": {"model": "iPhone 16 Pro"}})).as_deref(),
            Some("iPhone 16 Pro")
        );
        assert_eq!(
            model_in(&json!({"deviceName": "iPhone 17"})).as_deref(),
            Some("iPhone 17")
        );
        assert_eq!(model_in(&json!({})), None);
    }

    /// The app log capture limview started is stopped only by the reader
    /// that has it: a reader of an earlier watch ending leaves a newer
    /// one's alone.
    #[test]
    fn a_capture_is_stopped_only_by_the_reader_that_has_it() {
        let mut side = Side::new(Kind::Android, "x", None, Arc::new(|_| {}));
        side.watch("com.one");
        side.take(Said::Captured(1, Some("com.one".into())));
        assert_eq!(side.capture, Some((1, "com.one".into())));
        // Another app: the capture goes with the new reader, which stops
        // the one before or takes it over.
        side.watch("com.two");
        assert_eq!(side.capture, None);
        side.take(Said::Captured(2, Some("com.two".into())));
        side.take(Said::Stopped(Stream::Output(1)));
        assert_eq!(side.capture, Some((2, "com.two".into())));
        // Joining one limview did not start: not its to stop.
        side.take(Said::Captured(2, None));
        assert_eq!(side.capture, None);
        side.take(Said::Captured(2, Some("com.two".into())));
        // An older reader saying it joined none leaves this one's.
        side.take(Said::Captured(1, None));
        assert_eq!(side.capture, Some((2, "com.two".into())));
        // Its own reader ending lets it go, and stops it.
        side.take(Said::Ended(Stream::Output(2), "it ended".into()));
        assert_eq!(side.capture, None);
        assert_eq!(side.output(0).2, Some("it ended"));
    }
}
