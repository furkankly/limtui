//! A build machine in the console: Xcode's or Gradle's sandbox. It has no
//! screen, so the stage shows its build's log, and the inspector its state,
//! as `lim` reports them. Like a device, it is only looked at.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use ratatui::{Frame, Terminal, TerminalOptions, Viewport};
use serde_json::Value;

use crate::console::{self, Held};
use crate::input::{self, Input};
use crate::screen;
use crate::side::plain;

/// The most log lines kept.
const LINES: usize = 5000;
/// How often its state is asked for.
const ASK: Duration = Duration::from_secs(5);
/// A log still coming this long after it was asked for is of a build that
/// ran; one that was over comes whole at once.
const LIVE: Duration = Duration::from_secs(3);
const DETAILS: u16 = 40;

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

#[derive(Default)]
struct Seen {
    record: Option<Value>,
    /// Why it could not be asked, last time.
    trouble: Option<String>,
    log: VecDeque<String>,
    /// Lines up from the newest, when scrolled back.
    back: usize,
    following: Option<Child>,
    /// The view is closing: no log is followed after.
    closing: bool,
}

fn lock(seen: &Mutex<Seen>) -> MutexGuard<'_, Seen> {
    seen.lock().unwrap_or_else(|e| e.into_inner())
}

/// Shows a build machine till Ctrl+Q or Close.
pub fn run(builder: Builder, id: &str) -> Result<(), String> {
    // It must be there: never made in its place.
    let first = ask(builder, id)?;
    if let Some(state) = gone(&first) {
        return Err(format!("{id} has {state}"));
    }
    let _raw = screen::Raw::enter()?;
    let _view = screen::View::open();
    let seen = Arc::new(Mutex::new(Seen {
        record: Some(first),
        ..Seen::default()
    }));

    // Its state, now and then.
    let asked = seen.clone();
    let id_owned = id.to_owned();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(ASK);
            let answer = ask(builder, &id_owned);
            let mut s = lock(&asked);
            match answer {
                Ok(record) => (s.record, s.trouble) = (Some(record), None),
                Err(e) => s.trouble = Some(e),
            }
        }
    });

    // Its build's log, followed; asked again once a build ends, for the next.
    let followed = seen.clone();
    let id_owned = id.to_owned();
    std::thread::spawn(move || {
        loop {
            let child = Command::new("lim")
                .args([builder.lim(), "logs", "--follow", "--id", id_owned.as_str()])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn();
            let Ok(mut child) = child else { return };
            let out = child.stdout.take();
            {
                let mut s = lock(&followed);
                if s.closing {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                s.following = Some(child);
            }
            let mut fresh = true;
            let began = std::time::Instant::now();
            // Lines still coming a while after it began: a build was running.
            let mut live = false;
            if let Some(out) = out {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    live |= began.elapsed() > LIVE;
                    let mut s = lock(&followed);
                    // A build's log comes whole each time: shown once.
                    if fresh {
                        s.log.clear();
                        fresh = false;
                    }
                    if s.log.len() == LINES {
                        s.log.pop_front();
                    }
                    s.log.push_back(plain(&line));
                }
            }
            // Waited for without the lock: the view draws meanwhile.
            let child = lock(&followed).following.take();
            if let Some(mut child) = child {
                let _ = child.wait();
            }
            // A build followed as it ran has ended: told, as it may have
            // ended while nobody looked.
            let closing = lock(&followed).closing;
            if live && !closing {
                let ending = lock(&followed)
                    .log
                    .iter()
                    .rev()
                    .take(40)
                    .cloned()
                    .collect::<Vec<_>>();
                let said = format!("{id_owned}: {}", outcome(&ending));
                crate::notice::notify("Build ended", &said);
            }
            std::thread::sleep(ASK);
        }
    });

    // The terminal's keys and mouse.
    let (keys, typed) = std::sync::mpsc::channel();
    // `limview close`, or a closed terminal, closes it as Ctrl+Q does, so
    // the log followed ends with it.
    let told = keys.clone();
    std::thread::spawn(move || {
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .build()
        else {
            return;
        };
        runtime.block_on(crate::player::told_to_stop());
        let _ = told.send(Input::Quit);
    });
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let (mut bytes, mut chunk) = (vec![], [0; 4096]);
        loop {
            match stdin.read(&mut chunk) {
                Ok(n) if n > 0 => bytes.extend(&chunk[..n]),
                // Nothing more can be typed: the terminal is gone.
                _ => {
                    let _ = keys.send(Input::Quit);
                    return;
                }
            }
            for input in input::parse(&mut bytes) {
                if keys.send(input).is_err() {
                    return;
                }
            }
        }
    });

    let size = screen::size().unwrap_or((80, 24));
    let mut terminal = Terminal::with_options(
        CrosstermBackend::new(Held(vec![])),
        TerminalOptions {
            viewport: Viewport::Fixed(Rect::new(0, 0, size.0, size.1)),
        },
    )
    .map_err(|e| e.to_string())?;
    let mut size = size;
    let mut close = Rect::default();
    let mut pixels = false;
    let cell = || screen::cell_pixels();
    loop {
        if let Some(now) = screen::size().filter(|s| *s != size) {
            size = now;
            let _ = terminal.resize(Rect::new(0, 0, size.0, size.1));
        }
        {
            let s = lock(&seen);
            let _ = terminal.draw(|f| close = draw(f, builder, id, &s));
        }
        let first = match typed.recv_timeout(Duration::from_millis(250)) {
            Ok(first) => first,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return finish(&seen),
        };
        for input in std::iter::once(first).chain(typed.try_iter()) {
            match input {
                Input::Quit => return finish(&seen),
                Input::Pixels(on) => pixels = on,
                Input::Mouse {
                    code,
                    x,
                    y,
                    released,
                } => {
                    let (x, y) = if pixels {
                        let (cw, ch) = cell();
                        (x / cw as i32, y / ch as i32)
                    } else {
                        (x, y)
                    };
                    let mut s = lock(&seen);
                    match code {
                        64 => s.back = (s.back + 3).min(s.log.len()),
                        65 => s.back = s.back.saturating_sub(3),
                        0 if !released => {
                            let on = |r: Rect| {
                                (i32::from(r.x)..i32::from(r.right())).contains(&x)
                                    && (i32::from(r.y)..i32::from(r.bottom())).contains(&y)
                            };
                            if on(close) {
                                drop(s);
                                return finish(&seen);
                            }
                        }
                        _ => {}
                    }
                }
                Input::Key(input::Key::PageUp) => {
                    let mut s = lock(&seen);
                    s.back = (s.back + 20).min(s.log.len());
                }
                Input::Key(input::Key::PageDown) => {
                    let mut s = lock(&seen);
                    s.back = s.back.saturating_sub(20);
                }
                Input::Key(input::Key::End) => lock(&seen).back = 0,
                _ => {}
            }
        }
    }
}

fn finish(seen: &Mutex<Seen>) -> Result<(), String> {
    let mut s = seen.lock().unwrap_or_else(|e| e.into_inner());
    s.closing = true;
    if let Some(mut child) = s.following.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
    Ok(())
}

/// How a build ended, from the last lines of its log, newest first: what
/// xcodebuild and Gradle print at their end.
fn outcome(newest_first: &[String]) -> &'static str {
    for line in newest_first {
        if line.contains("BUILD SUCCEEDED") || line.contains("BUILD SUCCESSFUL") {
            return "the build succeeded";
        }
        if line.contains("BUILD FAILED") || line.contains("FAILURE:") {
            return "the build failed";
        }
    }
    "it finished"
}

/// The machine's record, from `lim`.
fn ask(builder: Builder, id: &str) -> Result<Value, String> {
    let out = Command::new("lim")
        .args([
            builder.lim(),
            "get",
            id,
            "--json",
            "--no-create",
            "--no-daemon",
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run lim: {e}"))?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        let last = said.lines().rev().map(plain).find(|l| !l.trim().is_empty());
        return Err(last.unwrap_or_else(|| "lim failed".into()));
    }
    let record: Value = serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("could not read what lim said: {e}"))?;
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

/// Draws it, and says where Close is.
fn draw(f: &mut Frame, builder: Builder, id: &str, seen: &Seen) -> Rect {
    use console::{FAINT, LINE, MUTED, PAGE, PANEL, RUNNING, STOPPED, TEXT, WAITING};
    let fg = |c| Style::new().fg(c);
    let area = f.area();
    f.render_widget(Block::new().style(Style::new().bg(PAGE)), area);
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(area);
    let side = if area.width >= 90 { DETAILS } else { 0 };
    let [log, panel] =
        Layout::horizontal([Constraint::Min(0), Constraint::Length(side)]).areas(body);

    f.render_widget(
        Block::new().borders(Borders::BOTTOM).border_style(fg(LINE)),
        header,
    );
    let line = Rect {
        x: header.x + 2,
        y: header.y + 1,
        width: header.width.saturating_sub(3),
        height: 1,
    };
    let state = seen
        .record
        .as_ref()
        .and_then(|r| r.pointer("/status/state")?.as_str().map(str::to_owned))
        .unwrap_or_else(|| "unknown".into());
    let dot = match state.as_str() {
        "ready" | "running" => RUNNING,
        "terminated" | "terminating" | "stopped" => STOPPED,
        _ => WAITING,
    };
    let mut word = state.clone();
    if let Some(c) = word.get_mut(..1) {
        c.make_ascii_uppercase();
    }
    f.render_widget(
        Line::from(vec![
            Span::styled(builder.name(), fg(TEXT).add_modifier(Modifier::BOLD)),
            Span::styled("  ● ", fg(dot)),
            Span::styled(word, fg(MUTED)),
        ]),
        line,
    );
    let close = Rect {
        x: line.right().saturating_sub(9),
        y: line.y,
        width: 9,
        height: 1,
    };
    f.render_widget(Span::styled(" ✕ Close ", fg(TEXT)), close);

    // The build's log, newest at the bottom.
    let room = log.inner(Margin::new(2, 1));
    f.render_widget(
        Block::new().style(Style::new().bg(console::color(console::STAGE))),
        log,
    );
    let height = usize::from(room.height);
    let end = seen.log.len().saturating_sub(seen.back);
    let start = end.saturating_sub(height);
    let mut lines: Vec<Line> = seen
        .log
        .range(start..end)
        .map(|l| Line::styled(l.as_str(), fg(TEXT)))
        .collect();
    if seen.log.is_empty() {
        let b = builder.lim();
        lines.push(Line::styled(
            format!(
                "Nothing has run here yet. What lim {b} build or lim {b} run does here shows as it runs."
            ),
            fg(FAINT),
        ));
    }
    f.render_widget(Paragraph::new(lines), room);

    if side > 0 {
        let block = Block::new()
            .borders(Borders::LEFT)
            .border_style(fg(LINE))
            .style(Style::new().bg(PANEL));
        let inner = block.inner(panel).inner(Margin::new(1, 1));
        f.render_widget(block, panel);
        let mut lines = vec![
            Line::styled("Machine", fg(TEXT).add_modifier(Modifier::BOLD)),
            Line::raw(""),
            Line::styled("Id", fg(MUTED)),
            Line::styled(id.to_owned(), fg(TEXT)),
        ];
        for (name, value) in seen.record.as_ref().map(details).unwrap_or_default() {
            if name == "Id" || name == "Display name" {
                continue;
            }
            lines.push(Line::raw(""));
            lines.push(Line::styled(name, fg(MUTED)));
            lines.push(Line::styled(value, fg(TEXT)));
        }
        if let Some(trouble) = &seen.trouble {
            lines.push(Line::raw(""));
            lines.push(Line::styled(
                format!("Could not ask lim: {trouble}"),
                fg(STOPPED),
            ));
        }
        f.render_widget(
            Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: false }),
            inner,
        );
    }

    f.render_widget(Block::new().style(Style::new().bg(PANEL)), footer);
    let said = match () {
        () if seen.back > 0 => Span::styled(
            format!(
                " {} lines back · End for the newest · Ctrl+Q closes",
                seen.back
            ),
            fg(MUTED),
        ),
        () => Span::styled(
            " The wheel scrolls the log · Ctrl+Q closes · the machine runs on",
            fg(MUTED),
        ),
    };
    f.render_widget(Paragraph::new(said), footer);
    close
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_builds_end_is_read_from_its_last_lines() {
        let said = |lines: &[&str]| {
            let lines: Vec<String> = lines.iter().map(|l| (*l).to_owned()).collect();
            outcome(&lines)
        };
        assert_eq!(said(&["", "** BUILD SUCCEEDED **"]), "the build succeeded");
        assert_eq!(said(&["BUILD SUCCESSFUL in 41s"]), "the build succeeded");
        assert_eq!(
            said(&[
                "* What went wrong:",
                "FAILURE: Build failed with an exception."
            ]),
            "the build failed"
        );
        assert_eq!(said(&["hello"]), "it finished");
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
}
