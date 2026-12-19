//! Machines, through the `lim` command: it holds the sign-in, and it is what
//! the agent drives the same machine with. limview asks it once which
//! machine, where it streams, and its token; the machine's API is asked
//! after that. Starting and deleting machines are Limrun's, never this.

use std::process::{Command, Stdio};
use std::sync::Arc;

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
    /// Opens the stream only.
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
            token: text("/status/streamToken")?,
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
/// token, where it has one. Never one made in its place.
pub fn again(kind: Kind, id: &str, reach: Option<&Reach>) -> Again {
    if let Some(reach) = reach {
        return match crate::api::instance(reach, kind.lim(), id) {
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
        };
    }
    match lim(&[
        kind.lim(),
        "get",
        id,
        "--json",
        "--no-create",
        "--no-daemon",
    ]) {
        Ok(record) => match Machine::from_record(kind, &record) {
            Ok(machine) => Again::Streams {
                url: machine.url,
                token: machine.token,
            },
            Err(why) if ended(&record) => Again::Gone(why),
            Err(why) => Again::Unreachable(why),
        },
        Err(why) if gone(&why) => Again::Gone(why),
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

/// What `lim` says of a machine it does not know.
fn gone(said: &str) -> bool {
    let said = said.to_lowercase();
    ["not found", "404", "no such", "does not exist"]
        .iter()
        .any(|s| said.contains(s))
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
             `lim ios create` (or android, windows, macos), or name one: limview open <id>"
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
    serde_json::from_str(&run(args)?).map_err(|e| format!("could not read what lim said: {e}"))
}

fn run(args: &[&str]) -> Result<String, String> {
    let out = Command::new("lim")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                "lim is not installed: npm install -g lim, then lim login".into()
            }
            _ => format!("could not run lim: {e}"),
        })?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "lim {} {} failed: {}",
            args[0],
            args[1],
            said.trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_id_names_its_kind() {
        assert_eq!(Kind::of_id("ios_euca_01ma2v"), Some(Kind::Iphone));
        assert_eq!(Kind::of_id("windows_euca_01ma2v"), Some(Kind::Windows));
        assert_eq!(Kind::of_id("windows_"), None);
        assert_eq!(Kind::of_id("xcode_euca_01"), None);
        assert_eq!(Kind::of_id("windows_a --all"), None);
    }

    #[test]
    fn a_machine_streams_with_the_stream_token_and_keeps_its_own_apart() {
        let record = json!({
            "metadata": { "id": "ios_1" },
            "status": { "endpointWebSocketUrl": "wss://x", "streamToken": "s", "token": "secret",
                "apiUrl": "https://x/api" },
        });
        let machine = Machine::from_record(Kind::Iphone, &record).unwrap();
        assert_eq!(machine.token, "s");
        assert_eq!(machine.reach.as_ref().map(|r| r.token()), Some("secret"));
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
