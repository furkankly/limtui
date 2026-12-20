//! Machines, through the `lim` command: it holds the sign-in, and it is what
//! the agent drives the same machine with. limtui asks it once which
//! machine, where it streams, and its token; the machine's API is asked
//! after that. Starting and deleting machines are Limrun's, never this.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::api::Reach;

use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Windows,
    Macos,
    Iphone,
    Android,
}

impl Kind {
    /// An id starts with its kind: `windows_euca_01ma…`.
    pub fn of_id(id: &str) -> Option<Self> {
        let (kind, rest) = id.split_once('_')?;
        let plain = rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if rest.is_empty() || !plain {
            return None;
        }
        [Self::Windows, Self::Macos, Self::Iphone, Self::Android]
            .into_iter()
            .find(|k| k.lim() == kind)
    }

    /// A Mac or a Windows machine: keys, a mouse and a pointer's wheel. Not
    /// a phone: fingers, and its own buttons.
    pub fn is_desktop(self) -> bool {
        matches!(self, Self::Windows | Self::Macos)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Iphone => "iphone",
            other => other.lim(),
        }
    }

    /// What `lim` calls it.
    pub fn lim(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Macos => "macos",
            Self::Iphone => "ios",
            Self::Android => "android",
        }
    }
}

pub struct Machine {
    pub id: String,
    pub kind: Kind,
    pub url: String,
    /// Opens the stream: the machine's own token, or where its record has
    /// none its stream token. An Android lets a stream token send it input
    /// and nothing else: it closes the control channel at a paste.
    pub token: String,
    /// The machine's API and its token, from the same record: None where it
    /// has none.
    pub reach: Option<Arc<Reach>>,
}

impl Machine {
    fn from_record(kind: Kind, record: &Value) -> Result<Self, String> {
        let record = record.get("instance").unwrap_or(record);
        let said = |path: &str| record.pointer(path).and_then(Value::as_str);
        if let Some(state @ ("terminated" | "terminating" | "stopped")) = said("/status/state") {
            let why =
                said("/status/terminationReason").map_or(String::new(), |r| format!(" ({r})"));
            return Err(format!("the {} machine has {state}{why}", kind.name()));
        }
        let text = |path: &str| {
            record
                .pointer(path)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| format!("the {} machine has no {path}, is it running?", kind.name()))
        };
        Ok(Self {
            id: text("/metadata/id")?,
            kind,
            url: text("/status/endpointWebSocketUrl")?,
            token: match said("/status/token").filter(|t| !t.is_empty()) {
                Some(token) => token.to_owned(),
                None => text("/status/streamToken")?,
            },
            reach: Reach::from_record(record).ok().map(Arc::new),
        })
    }
}

/// A machine by its id. Never one made in its place, should it be gone.
pub fn get(kind: Kind, id: &str) -> Result<Machine, String> {
    let record = lim(&[
        kind.lim(),
        "get",
        id,
        "--json",
        "--no-create",
        "--no-daemon",
    ])?;
    Machine::from_record(kind, &record)
}

/// What Limrun says of a machine asked about again, to connect to it again.
pub enum Again {
    /// It runs, and streams there.
    Streams { url: String, token: String },
    /// It was deleted, or stopped.
    Gone(String),
    /// No answer that says: no network, say. Worth asking again.
    Unreachable(String),
}

/// Asks of a machine again: Limrun's account API, with the machine's own
/// token. Never one made in its place.
pub fn again(kind: Kind, id: &str, reach: Option<&Reach>) -> Again {
    let Some(reach) = reach else {
        return Again::Unreachable(format!("lim gave no token for {id}"));
    };
    match crate::api::instance(reach, kind.lim(), id) {
        Ok(Some(record)) => match Machine::from_record(kind, &record) {
            Ok(machine) => Again::Streams {
                url: machine.url,
                token: machine.token,
            },
            Err(why) if ended(&record) => Again::Gone(why),
            Err(why) => Again::Unreachable(why),
        },
        Ok(None) => Again::Gone(format!("Limrun no longer knows {id}")),
        Err(why) => Again::Unreachable(why),
    }
}

/// A record of a machine that ended.
fn ended(record: &Value) -> bool {
    let record = record.get("instance").unwrap_or(record);
    matches!(
        record.pointer("/status/state").and_then(Value::as_str),
        Some("terminated" | "terminating" | "stopped")
    )
}

/// The machine `lim` remembers for this folder's workspace (its git
/// repository, or a folder named with `lim set-workspace-dir`): the last one
/// created there, of any kind, that still runs. It is what an agent working
/// here drives.
pub fn here() -> Result<Machine, String> {
    let kinds = [Kind::Windows, Kind::Macos, Kind::Iphone, Kind::Android];
    // Never one made in its place: `get` would make one for a remembered
    // machine that is gone.
    let asked = std::thread::scope(|scope| {
        kinds
            .map(|kind| {
                scope.spawn(move || {
                    lim(&[kind.lim(), "get", "--json", "--no-create", "--no-daemon"])
                })
            })
            .map(|thread| {
                thread
                    .join()
                    .unwrap_or_else(|_| Err("lim broke off".into()))
            })
    });
    let (mut failed, mut answered) = (None, 0);
    let mut found = vec![];
    for (kind, answer) in kinds.into_iter().zip(asked) {
        match answer {
            Ok(record) => {
                answered += 1;
                found.extend(remembered(kind, &record));
            }
            Err(e) => failed = failed.or(Some(e)),
        }
    }
    // The newest: an ISO time sorts as text.
    found.sort_by(|a, b| a.0.cmp(&b.0));
    match (found.pop(), failed) {
        (Some((_, machine)), _) => Ok(machine),
        // No kind answered: lim's trouble, not a workspace without one.
        (None, Some(e)) if answered == 0 => Err(e),
        (None, _) => Err(
            "no machine was created in this workspace. Start one here with \
             `lim ios create` (or android, windows, macos), or name one: limtui open <id>"
                .into(),
        ),
    }
}

/// The machine in what `get` answered, with when it was made. With none
/// remembered `get` lists the organization's, which are not this workspace's.
fn remembered(kind: Kind, record: &Value) -> Option<(String, Machine)> {
    if !record.is_object() || record.get("items").is_some() {
        return None;
    }
    let machine = Machine::from_record(kind, record).ok()?;
    let inner = record.get("instance").unwrap_or(record);
    let made = inner.pointer("/metadata/createdAt").and_then(Value::as_str);
    Some((made.unwrap_or("").to_owned(), machine))
}

fn lim(args: &[&str]) -> Result<Value, String> {
    let said = run(args, None).map_err(|failed| match failed {
        Failed::Said(said) => format!("lim {} {} failed: {}", args[0], args[1], said.trim()),
        other => other.to_string(),
    })?;
    serde_json::from_str(&said).map_err(|e| format!("could not read what lim said: {e}"))
}

/// Why `lim` gave no answer.
#[derive(Debug, PartialEq)]
pub enum Failed {
    /// It is not on PATH.
    NotInstalled,
    /// It could not be started, for this reason.
    NotRun(String),
    /// It ran past the time it had, and was ended.
    TooLong(Duration),
    /// It failed, and said this on stderr.
    Said(String),
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::NotInstalled => {
                f.write_str("lim is not installed: npm install -g lim, then lim login")
            }
            Self::NotRun(why) => write!(f, "could not run lim: {why}"),
            Self::TooLong(wait) => write!(f, "lim did not finish in {} s", wait.as_secs()),
            Self::Said(said) => f.write_str(said.trim()),
        }
    }
}

/// Runs `lim` to its end, or ends it once `wait` has passed, where given:
/// what it printed. Every `lim` limtui runs runs here.
pub fn run(args: &[&str], wait: Option<Duration>) -> Result<String, Failed> {
    ran("lim", args, wait)
}

fn ran(program: &str, args: &[&str], wait: Option<Duration>) -> Result<String, Failed> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Failed::NotInstalled,
            _ => Failed::NotRun(e.to_string()),
        })?;
    // Read as it is written: a full pipe would stop it.
    let (out, err) = (drained(child.stdout.take()), drained(child.stderr.take()));
    let status = match wait {
        None => child.wait(),
        Some(wait) => {
            let until = Instant::now() + wait;
            loop {
                match child.try_wait() {
                    Ok(Some(status)) => break Ok(status),
                    Ok(None) if Instant::now() < until => {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    Ok(None) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(Failed::TooLong(wait));
                    }
                    Err(e) => break Err(e),
                }
            }
        }
    }
    .map_err(|e| Failed::NotRun(e.to_string()))?;
    let text = |read: JoinHandle<Vec<u8>>| {
        String::from_utf8_lossy(&read.join().unwrap_or_default()).into_owned()
    };
    if status.success() {
        Ok(text(out))
    } else {
        Err(Failed::Said(text(err)))
    }
}

/// All a pipe says, read on a thread of its own.
fn drained(pipe: Option<impl Read + Send + 'static>) -> JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut said = vec![];
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut said);
        }
        said
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_run_says_what_was_printed_or_why_it_failed() {
        let said = ran("sh", &["-c", "echo hi; echo there >&2"], None);
        assert_eq!(said, Ok("hi\n".into()));
        let failed = ran("sh", &["-c", "echo hi; echo no >&2; exit 3"], None);
        assert_eq!(failed, Err(Failed::Said("no\n".into())));
        let missing = ran("limtui-no-such-program", &[], None);
        assert_eq!(missing, Err(Failed::NotInstalled));
    }

    #[test]
    fn a_run_past_its_time_is_ended() {
        let wait = Duration::from_millis(200);
        let started = Instant::now();
        assert_eq!(ran("sleep", &["5"], Some(wait)), Err(Failed::TooLong(wait)));
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(ran("true", &[], Some(wait)), Ok(String::new()));
    }

    #[test]
    fn an_id_names_its_kind() {
        assert_eq!(Kind::of_id("ios_euca_01ma2v"), Some(Kind::Iphone));
        assert_eq!(Kind::of_id("windows_euca_01ma2v"), Some(Kind::Windows));
        assert_eq!(Kind::of_id("windows_"), None);
        assert_eq!(Kind::of_id("xcode_euca_01"), None);
        assert_eq!(Kind::of_id("windows_a --all"), None);
    }

    #[test]
    fn a_machine_streams_with_its_own_token_or_else_its_stream_token() {
        let record = json!({
            "metadata": { "id": "ios_1" },
            "status": { "endpointWebSocketUrl": "wss://x", "streamToken": "s", "token": "secret",
                "apiUrl": "https://x/api" },
        });
        let machine = Machine::from_record(Kind::Iphone, &record).unwrap();
        assert_eq!(machine.token, "secret");
        assert_eq!(machine.reach.as_ref().map(|r| r.token()), Some("secret"));
        let streams_only = json!({
            "metadata": { "id": "ios_1" },
            "status": { "endpointWebSocketUrl": "wss://x", "streamToken": "s", "token": "" },
        });
        assert_eq!(
            Machine::from_record(Kind::Iphone, &streams_only)
                .unwrap()
                .token,
            "s"
        );
        assert!(Machine::from_record(Kind::Iphone, &json!({ "status": {} })).is_err());
    }

    #[test]
    fn only_one_remembered_machine_is_the_workspaces() {
        let record = |id: &str| {
            json!({
                "metadata": { "id": id, "createdAt": "2026-12-18T01:00:00Z" },
                "status": { "endpointWebSocketUrl": "wss://x", "streamToken": "s" },
            })
        };
        let (made, machine) = remembered(Kind::Iphone, &record("ios_1")).unwrap();
        assert_eq!(
            (made.as_str(), machine.id.as_str()),
            ("2026-12-18T01:00:00Z", "ios_1")
        );
        // None remembered: a list of everyone's.
        assert!(remembered(Kind::Iphone, &json!([record("ios_2")])).is_none());
        assert!(remembered(Kind::Iphone, &json!({ "items": [record("ios_2")] })).is_none());
        // Remembered, and stopped since.
        let stopped = json!({ "metadata": { "id": "ios_3" }, "status": { "state": "terminated" } });
        assert!(remembered(Kind::Iphone, &stopped).is_none());
    }
}
