//! What happens: written to the file LIMVIEW_LOG names, and kept for the
//! console's Events tab.

use std::collections::VecDeque;
use std::io::Write;
use std::sync::Mutex;

/// The most events kept for the Events tab.
const KEPT: usize = 200;

pub struct Journal {
    file: Mutex<Option<std::fs::File>>,
    events: Mutex<VecDeque<Event>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// The time of day, as hours, minutes and seconds.
    pub at: String,
    pub text: String,
    pub error: bool,
}

impl Journal {
    pub fn new() -> Self {
        let file = std::env::var_os("LIMVIEW_LOG").and_then(|p| std::fs::File::create(p).ok());
        Self {
            file: Mutex::new(file),
            events: Mutex::default(),
        }
    }

    /// An event: in the log, and on the Events tab.
    pub fn note(&self, line: &str) {
        self.quiet(line);
        let mut events = self.events.lock().unwrap_or_else(|e| e.into_inner());
        if events.len() == KEPT {
            events.pop_front();
        }
        events.push_back(Event {
            at: clock(),
            text: line.to_owned(),
            error: line.starts_with("error"),
        });
    }

    /// An event the machine tells, at its own time: milliseconds since 1970.
    pub fn note_at(&self, ms: i64, line: &str) {
        self.quiet(line);
        let mut events = self.events.lock().unwrap_or_else(|e| e.into_inner());
        if events.len() == KEPT {
            events.pop_front();
        }
        events.push_back(Event {
            at: if ms > 0 { clock_of(ms / 1000) } else { clock() },
            text: line.to_owned(),
            error: false,
        });
    }

    /// In the log only: numbers, and what comes too often to read.
    pub fn quiet(&self, line: &str) {
        if let Some(file) = self.file.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            let _ = writeln!(file, "{line}");
        }
    }

    /// The newest events, oldest first.
    pub fn last(&self, count: usize) -> Vec<Event> {
        let events = self.events.lock().unwrap_or_else(|e| e.into_inner());
        events
            .iter()
            .skip(events.len().saturating_sub(count))
            .cloned()
            .collect()
    }
}

fn now() -> libc::tm {
    local(unsafe { libc::time(std::ptr::null_mut()) })
}

fn local(seconds: libc::time_t) -> libc::tm {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&seconds, &mut tm) };
    tm
}

/// The time of day here.
fn clock() -> String {
    let tm = now();
    format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)
}

/// The time of day here at seconds since 1970.
pub fn clock_of(seconds: i64) -> String {
    let tm = local(seconds as libc::time_t);
    format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)
}

/// Now, for a file's name: 20261219-011213.
pub fn stamp() -> String {
    let tm = now();
    format!(
        "{}{:02}{:02}-{:02}{:02}{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_events_tab_keeps_the_newest() {
        let journal = Journal {
            file: Mutex::new(None),
            events: Mutex::default(),
        };
        for n in 0..KEPT + 5 {
            journal.note(&format!("event {n}"));
        }
        journal.quiet("numbers");
        journal.note("error: it ended");
        let last = journal.last(2);
        assert_eq!(last[0].text, format!("event {}", KEPT + 4));
        assert!(last[1].error && !last[0].error);
        assert_eq!(journal.last(1000).len(), KEPT);
    }
}
