//! What the console has `lim` do beside the picture: the machine's log and
//! its apps' numbers, a recording, an install, its model's name. Each is a
//! `lim` command, as an agent would run it; limview holds no token for them.

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::Value;

use crate::lim::Kind;

/// The most log lines kept.
const LINES: usize = 1000;

/// One app's latest numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub name: String,
    pub cpu: f64,
    /// In megabytes.
    pub memory: Option<f64>,
}

#[derive(Default)]
struct Kept {
    logs: VecDeque<String>,
    logging: bool,
    apps: HashMap<String, App>,
    measuring: bool,
    /// What the last stream said when it ended, when it ended badly.
    logs_ended: Option<String>,
    perf_ended: Option<String>,
    running: Vec<Child>,
}

pub struct Side {
    kind: Kind,
    id: String,
    kept: Arc<Mutex<Kept>>,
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

impl Side {
    pub fn new(kind: Kind, id: &str) -> Self {
        Self {
            kind,
            id: id.to_owned(),
            kept: Arc::default(),
        }
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn has_logs(&self) -> bool {
        streams(self.kind).0.is_some()
    }

    pub fn has_perf(&self) -> bool {
        streams(self.kind).1
    }

    /// Starts the machine's log, once.
    pub fn logs(&self) {
        let Some(command) = streams(self.kind).0 else {
            return;
        };
        if std::mem::replace(&mut self.kept().logging, true) {
            return;
        }
        let args = [self.kind.lim(), command, "--id", self.id.as_str()];
        self.stream(
            &args,
            |kept, line| {
                if kept.logs.len() == LINES {
                    kept.logs.pop_front();
                }
                kept.logs.push_back(short(&plain(line)));
            },
            |kept, said| kept.logs_ended = Some(said),
        );
    }

    /// Starts the apps' numbers, a sample of each a second, once.
    pub fn perf(&self) {
        if !self.has_perf() || std::mem::replace(&mut self.kept().measuring, true) {
            return;
        }
        let args = [
            self.kind.lim(),
            "perf",
            "--follow",
            "--json",
            "--id",
            self.id.as_str(),
        ];
        self.stream(
            &args,
            |kept, line| {
                if let Some(app) = serde_json::from_str(line).ok().as_ref().and_then(sample) {
                    kept.apps.insert(app.name.clone(), app);
                }
            },
            |kept, said| kept.perf_ended = Some(said),
        );
    }

    fn stream(
        &self,
        args: &[&str],
        each: impl Fn(&mut Kept, &str) + Send + 'static,
        ended: impl Fn(&mut Kept, String) + Send + 'static,
    ) {
        let child = lim(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(e) => {
                ended(&mut self.kept(), format!("could not run lim: {e}"));
                return;
            }
        };
        let (out, err) = (child.stdout.take(), child.stderr.take());
        self.kept().running.push(child);
        let kept = self.kept.clone();
        std::thread::spawn(move || {
            if let Some(out) = out {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    each(&mut kept.lock().unwrap_or_else(|e| e.into_inner()), &line);
                }
            }
            let mut said = String::new();
            if let Some(err) = err {
                let lines = BufReader::new(err).lines().map_while(Result::ok);
                said = lines
                    .map(|l| plain(&l))
                    .filter(|l| !l.trim().is_empty())
                    .last()
                    .unwrap_or_default();
            }
            let said = if said.is_empty() {
                "it ended".to_owned()
            } else {
                said
            };
            ended(&mut kept.lock().unwrap_or_else(|e| e.into_inner()), said);
        });
    }

    /// The newest log lines, oldest first, and why it ended if it did.
    pub fn log_lines(&self, count: usize) -> (Vec<String>, Option<String>) {
        let kept = self.kept();
        let from = kept.logs.len().saturating_sub(count);
        (
            kept.logs.iter().skip(from).cloned().collect(),
            kept.logs_ended.clone(),
        )
    }

    /// The apps, busiest first, and why the numbers ended if they did.
    pub fn apps(&self) -> (Vec<App>, Option<String>) {
        let kept = self.kept();
        let mut apps: Vec<App> = kept.apps.values().cloned().collect();
        apps.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(a.name.cmp(&b.name)));
        (apps, kept.perf_ended.clone())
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
            Err(last
                .unwrap_or_else(|| "lim failed".into())
                .trim()
                .to_owned())
        }
    }

    /// The device's model, where the machine tells it: "iPhone 16 Pro".
    pub fn model(&self) -> Option<String> {
        match self.kind {
            Kind::Iphone => {
                let info: Value =
                    serde_json::from_str(&self.run(&["info", "--json"]).ok()?).ok()?;
                model_in(&info)
            }
            Kind::Android => {
                let said = self
                    .run(&["adb-shell", "--", "getprop", "ro.product.model"])
                    .ok()?;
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
            Kind::Windows => format!("Start-Process '{}'", url.replace('\'', "''")),
            Kind::Macos => format!("open '{}'", url.replace('\'', "'\\''")),
            Kind::Iphone | Kind::Android => return Err("a phone opens it itself".into()),
        };
        self.run(&["run", "--", command.as_str()]).map(drop)
    }

    /// Ends every stream.
    pub fn stop(&self) {
        for mut child in self.kept().running.drain(..) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for Side {
    fn drop(&mut self) {
        self.stop();
    }
}

fn lim(args: &[&str]) -> Command {
    let mut command = Command::new("lim");
    command.args(args).stdin(Stdio::null());
    command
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
    Some(App { name, cpu, memory })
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
                memory: Some(150.0)
            })
        );
        let app = sample(&json!({"package": "com.android.chrome", "cpu": 3.0, "rssKb": 204_800}));
        assert_eq!(app.unwrap().memory, Some(200.0));
        assert_eq!(sample(&json!({"note": "warming up"})), None);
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
}
