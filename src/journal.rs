//! What happens: written to the file LIMVIEW_LOG names, and kept for the
//! console's Events tab.

use std::collections::VecDeque;
use std::io::Write;
use std::sync::Arc;

/// The most events kept for the Events tab.
const KEPT: usize = 200;

/// Where what happens goes: the log file, a line written whole at a time,
/// and whoever follows the events.
#[derive(Clone)]
pub struct Journal {
    file: Option<Arc<std::fs::File>>,
    follower: Option<crate::Tell<Event>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// The time of day, as hours, minutes and seconds.
    pub at: String,
    pub text: String,
    pub error: bool,
}

impl Journal {
    /// `follower` is told each event, for the Events tab.
    pub fn new(follower: Option<crate::Tell<Event>>) -> Self {
        let file = std::env::var_os("LIMVIEW_LOG")
            .and_then(|p| std::fs::File::create(p).ok())
            .map(Arc::new);
        Self { file, follower }
    }

    fn told(&self, event: Event) {
        if let Some(follower) = &self.follower {
            follower(event);
        }
    }

    /// An event: in the log, and on the Events tab.
    pub fn note(&self, line: &str) {
        self.quiet(line);
        self.told(Event {
            at: clock(),
            text: line.to_owned(),
            error: line.starts_with("error"),
        });
    }

    /// An event the machine tells, at its own time: milliseconds since 1970.
    pub fn note_at(&self, ms: i64, line: &str) {
        self.quiet(line);
        self.told(Event {
            at: if ms > 0 { clock_of(ms / 1000) } else { clock() },
            text: line.to_owned(),
            error: false,
        });
    }

    /// In the log only: numbers, and what comes too often to read.
    pub fn quiet(&self, line: &str) {
        if let Some(file) = &self.file {
            // One write for the line: lines from threads never mix.
            let _ = (&**file).write_all(format!("{line}\n").as_bytes());
        }
    }
}

/// The newest events, as the Events tab shows them.
#[derive(Default)]
pub struct Events(VecDeque<Event>);

impl Events {
    pub fn push(&mut self, event: Event) {
        if self.0.len() == KEPT {
            self.0.pop_front();
        }
        self.0.push_back(event);
    }

    /// The newest events, oldest first.
    pub fn last(&self, count: usize) -> Vec<Event> {
        self.0
            .iter()
            .skip(self.0.len().saturating_sub(count))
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
        let (tell, told) = std::sync::mpsc::channel();
        let journal = Journal::new(Some(Arc::new(move |e| {
            let _ = tell.send(e);
        })));
        for n in 0..KEPT + 5 {
            journal.note(&format!("event {n}"));
        }
        journal.quiet("numbers");
        journal.note("error: it ended");
        let mut events = Events::default();
        for event in told.try_iter() {
            events.push(event);
        }
        let last = events.last(2);
        assert_eq!(last[0].text, format!("event {}", KEPT + 4));
        assert!(last[1].error && !last[0].error);
        assert_eq!(events.last(1000).len(), KEPT);
    }
}
