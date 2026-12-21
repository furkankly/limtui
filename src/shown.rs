//! Which machines a view shows now, so that `--split` opens no second view of
//! one, learns when the view it opened is up or why it is not, and `close`
//! reaches it. Each view listens on a socket of its own in this user's
//! folder, and says there what it shows. A view that ended, however it
//! ended, answers no more: the system refuses its socket, and the file left
//! is removed. Nothing is ever signalled from outside: asked to close, a view
//! quits as Ctrl+Q has it quit.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::split::Place;

/// The longest path a socket takes, on any of the systems limtui runs on.
const SOCKET_PATH_MOST: usize = 100;

/// How long a view has to answer.
const ANSWER: Duration = Duration::from_secs(2);

/// This user's own folder, made only they can write to: None where it is
/// someone else's, or open to others. Where a socket's path there would be
/// too long, under /tmp.
fn folder() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let me = unsafe { libc::getuid() };
    let name = format!("limtui-shown-{me}");
    let mut folder = base.join(&name);
    // Room for "/4294967295.sock".
    if folder.as_os_str().len() + 16 > SOCKET_PATH_MOST {
        folder = Path::new("/tmp").join(&name);
    }
    let _ = std::fs::DirBuilder::new().mode(0o700).create(&folder);
    let meta = std::fs::symlink_metadata(&folder).ok()?;
    (meta.is_dir() && meta.uid() == me && meta.mode() & 0o022 == 0).then_some(folder)
}

/// A view that runs now.
pub struct View {
    pub id: String,
    pub pid: u32,
    pub state: State,
    pub error: Option<String>,
    /// Its pane, in a terminal limtui splits.
    pub place: Option<Place>,
    socket: PathBuf,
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

    fn of(word: Option<&str>) -> Self {
        match word {
            Some("showing") => Self::Showing,
            Some("failed") => Self::Failed,
            _ => Self::Starting,
        }
    }
}

/// A view's own entry: its socket, answered while the view lives, and
/// removed when the entry is dropped.
pub struct Entry {
    socket: Option<PathBuf>,
    said: Option<Sender<Value>>,
    record: Value,
}

impl Entry {
    pub fn new(id: &str, place: Option<Place>) -> Self {
        let pid = std::process::id();
        let record = json!({
            "id": id,
            "pid": pid,
            "state": State::Starting.word(),
            "error": null,
            "terminal": place.as_ref().map(|p| &p.terminal),
            "pane": place.as_ref().map(|p| &p.pane),
            "at": place.as_ref().and_then(|p| p.at.as_ref()),
        });
        let socket = folder().map(|f| f.join(format!("{pid}.sock")));
        let listener = socket.as_ref().and_then(|path| {
            let _ = std::fs::remove_file(path);
            UnixListener::bind(path).ok()
        });
        let Some(listener) = listener else {
            return Self {
                socket: None,
                said: None,
                record,
            };
        };
        let (said, news) = channel::<Value>();
        let mut known = record.clone();
        // The record is this thread's: what changes comes to it.
        std::thread::spawn(move || {
            for asker in listener.incoming().flatten() {
                while let Ok(news) = news.try_recv() {
                    known = news;
                }
                answer(asker, &known);
            }
        });
        Self {
            socket,
            said: Some(said),
            record,
        }
    }

    pub fn set(&mut self, state: State, error: Option<&str>) {
        self.record["state"] = json!(state.word());
        self.record["error"] = json!(error);
        if let Some(said) = &self.said {
            let _ = said.send(self.record.clone());
        }
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        if let Some(socket) = &self.socket {
            let _ = std::fs::remove_file(socket);
        }
    }
}

/// Whether `close` asked this view to close.
static CLOSING: AtomicBool = AtomicBool::new(false);

/// How many times `close` asked: once more while the view closes ends it
/// at once.
static ASKED: AtomicU32 = AtomicU32::new(0);

/// Wakes the view once `close` asks it to close, however long after.
pub fn asked_to_close() -> &'static Notify {
    static ASKED: OnceLock<Notify> = OnceLock::new();
    ASKED.get_or_init(Notify::new)
}

/// Whether `close` asked this view to close, for what waits without a runtime.
pub fn closing() -> bool {
    CLOSING.load(Ordering::Acquire)
}

/// How many times `close` asked this view to close.
pub fn times_asked() -> u32 {
    ASKED.load(Ordering::Acquire)
}

/// Answers one asker: what this view shows, or, asked to close, closes it
/// as a closed pane would.
fn answer(asker: UnixStream, known: &Value) {
    let _ = asker.set_read_timeout(Some(ANSWER));
    let mut asked = String::new();
    let mut reader = BufReader::new(&asker);
    if reader.read_line(&mut asked).is_err() {
        return;
    }
    let mut asker = &asker;
    match asked.trim() {
        "about" => {
            let _ = writeln!(asker, "{known}");
        }
        "close" => {
            let _ = writeln!(asker, "{{\"closing\":true}}");
            // Kept till the view listens for it: asked while it starts, it
            // starts and ends at once, and gives the terminal back.
            CLOSING.store(true, Ordering::Release);
            ASKED.fetch_add(1, Ordering::AcqRel);
            asked_to_close().notify_one();
        }
        _ => {}
    }
}

/// Asks the view at `socket` one thing: its answer, or None where no view
/// listens there any more.
fn ask(socket: &Path, what: &str) -> Option<Value> {
    let mut stream = UnixStream::connect(socket).ok()?;
    stream.set_read_timeout(Some(ANSWER)).ok()?;
    writeln!(stream, "{what}").ok()?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).ok()?;
    serde_json::from_str(&line).ok()
}

/// Every view of a machine that runs: its state, and why it failed.
pub fn of(id: &str) -> Vec<View> {
    views(Some(id))
}

/// Every view that runs, of one machine or of all. A socket no view answers
/// on is a dead view's, and is removed.
pub fn views(id: Option<&str>) -> Vec<View> {
    let Some(files) = folder().and_then(|f| std::fs::read_dir(f).ok()) else {
        return vec![];
    };
    let mut found = vec![];
    for file in files.flatten() {
        let socket = file.path();
        if socket.extension().and_then(|e| e.to_str()) != Some("sock") {
            continue;
        }
        let Some(record) = ask(&socket, "about") else {
            // Refused: its view is gone.
            if UnixStream::connect(&socket).is_err() {
                let _ = std::fs::remove_file(&socket);
            }
            continue;
        };
        let Some(its) = record["id"].as_str() else {
            continue;
        };
        if id.is_some_and(|id| id != its) {
            continue;
        }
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
            pid: record["pid"].as_u64().unwrap_or(0) as u32,
            state: State::of(record["state"].as_str()),
            error: text("error"),
            place,
            socket,
        });
    }
    found
}

/// Closes views, of one machine or of all, as closing them would: the
/// machine runs on. Which machines' views were asked to close.
pub fn close(id: Option<&str>) -> Vec<String> {
    let me = std::process::id();
    views(id)
        .into_iter()
        .filter(|view| view.pid != me && ask(&view.socket, "close").is_some())
        .map(|view| view.id)
        .collect()
}

/// Closes a view and waits a while until it has ended.
pub fn end(view: &View) {
    if view.pid == std::process::id() || ask(&view.socket, "close").is_none() {
        return;
    }
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until && UnixStream::connect(&view.socket).is_ok() {
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_is_known_while_it_answers() {
        let mut entry = Entry::new("demo-socket-test", None);
        let me = std::process::id();
        let found = of("demo-socket-test");
        assert!(
            found
                .iter()
                .any(|v| v.pid == me && v.state == State::Starting)
        );
        entry.set(State::Failed, Some("no picture"));
        let found = of("demo-socket-test");
        assert_eq!(found[0].state, State::Failed);
        assert_eq!(found[0].error.as_deref(), Some("no picture"));
        drop(entry);
        assert!(of("demo-socket-test").is_empty(), "gone with its entry");
    }

    #[test]
    fn a_socket_nobody_answers_on_is_removed() {
        let folder = folder().unwrap();
        let socket = folder.join("4294967295.sock");
        drop(UnixListener::bind(&socket));
        assert!(socket.exists());
        assert!(views(None).iter().all(|v| v.pid != u32::MAX));
        assert!(!socket.exists(), "a dead view's socket is removed");
    }
}
