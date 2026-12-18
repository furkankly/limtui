//! Which machines a view shows now, so that `--split` opens no second view of
//! one, and learns when the view it opened is up or why it is not. A file a
//! view, named by its process; gone with the view, or skipped once its process
//! is.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::split::Place;

fn folder() -> PathBuf {
    std::env::temp_dir().join("limview-shown")
}

/// A view's own entry, removed when it is dropped.
pub struct Entry {
    path: PathBuf,
    id: String,
    place: Option<Place>,
}

/// A view that runs now.
pub struct View {
    pub id: String,
    pub pid: u32,
    pub state: State,
    pub error: Option<String>,
    /// Its pane, in a terminal limview splits.
    pub place: Option<Place>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Starting,
    Showing,
    Failed,
}

impl State {
    fn word(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Showing => "showing",
            Self::Failed => "failed",
        }
    }
}

impl Entry {
    pub fn new(id: &str, place: Option<Place>) -> Self {
        let entry = Self {
            path: folder().join(format!("{}.json", std::process::id())),
            id: id.to_owned(),
            place,
        };
        entry.set(State::Starting, None);
        entry
    }

    pub fn set(&self, state: State, error: Option<&str>) {
        let _ = std::fs::create_dir_all(folder());
        let place = self.place.as_ref();
        let record = json!({
            "id": self.id,
            "pid": std::process::id(),
            "state": state.word(),
            "error": error,
            "terminal": place.map(|p| &p.terminal),
            "pane": place.map(|p| &p.pane),
            "at": place.and_then(|p| p.at.as_ref()),
        });
        // Whole or not at all: written aside, then put in place.
        let aside = self.path.with_extension("new");
        if std::fs::write(&aside, record.to_string()).is_ok() {
            let _ = std::fs::rename(&aside, &self.path);
        }
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Every view of a machine whose process still runs: its state, and why it failed.
pub fn of(id: &str) -> Vec<View> {
    views(Some(id))
}

/// Every view whose process still runs, of one machine or of all.
pub fn views(id: Option<&str>) -> Vec<View> {
    let Ok(files) = std::fs::read_dir(folder()) else {
        return vec![];
    };
    let mut found = vec![];
    for file in files.flatten() {
        let path = file.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Some(record) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            continue;
        };
        let pid = record["pid"].as_u64().unwrap_or(0) as u32;
        if !alive(pid) {
            // Its view was killed outright.
            let _ = std::fs::remove_file(&path);
            continue;
        }
        let Some(its) = record["id"].as_str() else {
            continue;
        };
        if id.is_some_and(|id| id != its) {
            continue;
        }
        let state = match record["state"].as_str() {
            Some("showing") => State::Showing,
            Some("failed") => State::Failed,
            _ => State::Starting,
        };
        let text = |key: &str| record[key].as_str().map(str::to_owned);
        let place = match (text("terminal"), text("pane")) {
            (Some(terminal), Some(pane)) => Some(Place {
                terminal,
                pane,
                at: text("at"),
            }),
            _ => None,
        };
        found.push(View {
            id: its.to_owned(),
            pid,
            state,
            error: text("error"),
            place,
        });
    }
    found
}

/// Ends views, of one machine or of all, as closing them would: the machine
/// runs on. Which machines' views were ended.
pub fn close(id: Option<&str>) -> Vec<String> {
    let mut closed = vec![];
    for view in views(id) {
        if view.pid != std::process::id()
            && unsafe { libc::kill(view.pid as libc::pid_t, libc::SIGTERM) } == 0
        {
            closed.push(view.id);
        }
    }
    closed
}

/// Ends a view and waits until it has ended: asked first, then made to.
pub fn end(pid: u32) {
    if pid == std::process::id() {
        return;
    }
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    for _ in 0..30 {
        if !alive(pid) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
}

fn alive(pid: u32) -> bool {
    pid != 0 && unsafe { libc::kill(pid as libc::pid_t, 0) } == 0
}
