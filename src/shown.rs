//! Which machines a view shows now, so that `--split` opens no second view of
//! one, and learns when the view it opened is up or why it is not. A file a
//! view, named by its process; gone with the view, or skipped once its process
//! is.

use std::path::PathBuf;

use serde_json::{Value, json};

fn folder() -> PathBuf {
    std::env::temp_dir().join("limview-shown")
}

/// A view's own entry, removed when it is dropped.
pub struct Entry {
    path: PathBuf,
    id: String,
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
    pub fn new(id: &str) -> Self {
        let entry = Self {
            path: folder().join(format!("{}.json", std::process::id())),
            id: id.to_owned(),
        };
        entry.set(State::Starting, None);
        entry
    }

    pub fn set(&self, state: State, error: Option<&str>) {
        let _ = std::fs::create_dir_all(folder());
        let record = json!({ "id": self.id, "pid": std::process::id(), "state": state.word(), "error": error });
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
pub fn of(id: &str) -> Vec<(u32, State, Option<String>)> {
    views(Some(id))
        .into_iter()
        .map(|(_, pid, state, why)| (pid, state, why))
        .collect()
}

/// Every view whose process still runs, of one machine or of all: the
/// machine's id, the process, its state, and why it failed.
pub fn views(id: Option<&str>) -> Vec<(String, u32, State, Option<String>)> {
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
        found.push((
            its.to_owned(),
            pid,
            state,
            record["error"].as_str().map(str::to_owned),
        ));
    }
    found
}

/// Ends views, of one machine or of all, as closing them would: the machine
/// runs on. Which machines' views were ended.
pub fn close(id: Option<&str>) -> Vec<String> {
    let mut closed = vec![];
    for (its, pid, _, _) in views(id) {
        if pid != std::process::id()
            && unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) } == 0
        {
            closed.push(its);
        }
    }
    closed
}

fn alive(pid: u32) -> bool {
    pid != 0 && unsafe { libc::kill(pid as libc::pid_t, 0) } == 0
}
