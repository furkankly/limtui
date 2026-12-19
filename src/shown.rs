//! Which machines a view shows now, so that `--split` opens no second view of
//! one, and learns when the view it opened is up or why it is not. A file a
//! view, named by its process; gone with the view, or skipped once its process
//! is. A view holds a lock on a file of its own while it lives, which the
//! system lets go of however it ends: a process that holds none is no view,
//! even one given a dead view's number, and is never signalled.

use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::split::Place;

/// This user's own folder, made only they can write to: None where it is
/// someone else's, or open to others.
fn folder() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let me = unsafe { libc::getuid() };
    let folder = base.join(format!("limview-shown-{me}"));
    let _ = std::fs::DirBuilder::new().mode(0o700).create(&folder);
    let meta = std::fs::symlink_metadata(&folder).ok()?;
    (meta.is_dir() && meta.uid() == me && meta.mode() & 0o022 == 0).then_some(folder)
}

/// A view's own entry, removed when it is dropped.
pub struct Entry {
    path: PathBuf,
    id: String,
    place: Option<Place>,
    /// Its lock, held while the view lives.
    held: Option<(PathBuf, std::fs::File)>,
}

/// The lock a view's process holds.
fn lock_of(folder: &std::path::Path, pid: u32) -> PathBuf {
    folder.join(format!("{pid}.lock"))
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
        let pid = std::process::id();
        let folder = folder();
        let held = folder.as_ref().and_then(|folder| {
            let path = lock_of(folder, pid);
            let file = std::fs::File::create(&path).ok()?;
            let locked = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            (locked == 0).then_some((path, file))
        });
        let entry = Self {
            path: folder.unwrap_or_default().join(format!("{pid}.json")),
            id: id.to_owned(),
            place,
            held,
        };
        entry.set(State::Starting, None);
        entry
    }

    pub fn set(&self, state: State, error: Option<&str>) {
        // Unlocked, it would be taken for a dead view's.
        if self.held.is_none() {
            return;
        }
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
        if let Some((lock, _)) = &self.held {
            let _ = std::fs::remove_file(lock);
        }
    }
}

/// Every view of a machine whose process still runs: its state, and why it failed.
pub fn of(id: &str) -> Vec<View> {
    views(Some(id))
}

/// Every view whose process still runs, of one machine or of all.
pub fn views(id: Option<&str>) -> Vec<View> {
    let Some(files) = folder().and_then(|f| std::fs::read_dir(f).ok()) else {
        return vec![];
    };
    let mut found = vec![];
    for file in files.flatten() {
        let path = file.path();
        let stem = path.file_stem().and_then(|s| s.to_str());
        let pid: u32 = stem.and_then(|s| s.parse().ok()).unwrap_or(0);
        match path.extension().and_then(|e| e.to_str()) {
            Some("json") => {}
            // A dead view's leftovers.
            Some("new" | "lock") if !alive(pid) => {
                let _ = std::fs::remove_file(&path);
                continue;
            }
            _ => continue,
        }
        let Some(record) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            continue;
        };
        if record["pid"].as_u64() != Some(u64::from(pid)) || !alive(pid) {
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
            && alive(view.pid)
            && unsafe { libc::kill(view.pid as libc::pid_t, libc::SIGTERM) } == 0
        {
            closed.push(view.id);
        }
    }
    closed
}

/// Ends a view and waits until it has ended: asked first, then made to.
pub fn end(pid: u32) {
    if pid == std::process::id() || !alive(pid) {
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

/// Whether a view runs as `pid`: its lock is held.
fn alive(pid: u32) -> bool {
    let Some(folder) = folder().filter(|_| pid != 0) else {
        return false;
    };
    let Ok(file) = std::fs::File::open(lock_of(&folder, pid)) else {
        return false;
    };
    // Taken at once, it was held by no one; let go when `file` closes.
    unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_is_known_by_its_lock_not_its_number() {
        let entry = Entry::new("demo-lock-test", None);
        let me = std::process::id();
        assert!(alive(me), "held while the view lives");
        assert!(of("demo-lock-test").iter().any(|v| v.pid == me));
        drop(entry);
        assert!(!alive(me), "a process that holds no lock is no view");
        assert!(of("demo-lock-test").is_empty());
        // A number with no lock is never taken for a view.
        assert!(!alive(1));
    }
}
