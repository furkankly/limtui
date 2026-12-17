//! Machines, through the `lim` command: it holds the sign-in, and it is what
//! the agent drives the same machine with.

use std::process::{Command, Stdio};

use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Windows,
    Macos,
    Iphone,
    Android,
}

impl Kind {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "windows" => Self::Windows,
            "macos" | "mac" => Self::Macos,
            "iphone" | "ios" => Self::Iphone,
            "android" => Self::Android,
            _ => return None,
        })
    }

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

/// The display name that marks a machine as one sidescreen started.
const NAME: &str = "sidescreen";

pub struct Machine {
    pub id: String,
    pub kind: Kind,
    pub url: String,
    /// Opens the stream only. The token that reaches the machine's API stays
    /// with `lim`.
    pub token: String,
}

impl Machine {
    fn from_record(kind: Kind, record: &Value) -> Result<Self, String> {
        let record = record.get("instance").unwrap_or(record);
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
        })
    }
}

pub fn create(kind: Kind) -> Result<Machine, String> {
    eprintln!("Starting {}…", kind.name());
    let mut args = vec![
        kind.lim(),
        "create",
        "--json",
        "--quiet",
        "--no-open",
        "--display-name",
        NAME,
        // Minutes are paid for: should sidescreen die without deleting it.
        "--inactivity-timeout",
        "5m",
        "--hard-timeout",
        "1h",
    ];
    if kind == Kind::Android {
        args.push("--no-connect");
    }
    let record = lim(&args)?;
    Machine::from_record(kind, &record).inspect_err(|_| {
        let id = record
            .pointer("/metadata/id")
            .or(record.pointer("/instance/metadata/id"));
        if let Some(id) = id.and_then(Value::as_str) {
            let _ = delete(kind, id);
        }
    })
}

pub fn get(kind: Kind, id: &str) -> Result<Machine, String> {
    Machine::from_record(kind, &lim(&[kind.lim(), "get", id, "--json"])?)
}

pub fn delete(kind: Kind, id: &str) -> Result<(), String> {
    run(&[kind.lim(), "delete", id, "--quiet"]).map(drop)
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
             `lim ios create` (or android, windows, macos), or name one: sidescreen open <id>"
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

/// The running machines sidescreen started, asking for all the kinds at once.
pub fn started() -> Result<Vec<Value>, String> {
    let kinds = [Kind::Windows, Kind::Macos, Kind::Iphone, Kind::Android];
    let lists = std::thread::scope(|scope| {
        kinds
            .map(|kind| scope.spawn(move || lim(&[kind.lim(), "list", "--json"])))
            .map(|thread| {
                thread
                    .join()
                    .unwrap_or_else(|_| Err("lim broke off".into()))
            })
    });
    let mut found = vec![];
    for (kind, list) in kinds.into_iter().zip(lists) {
        found.extend(ours(kind, &list?));
    }
    Ok(found)
}

fn ours(kind: Kind, list: &Value) -> Vec<Value> {
    let items = list.get("items").unwrap_or(list).as_array();
    items
        .into_iter()
        .flatten()
        .filter(|m| m.pointer("/metadata/displayName").and_then(Value::as_str) == Some(NAME))
        .map(|m| json!({ "id": m.pointer("/metadata/id"), "kind": kind.name() }))
        .collect()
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

    #[test]
    fn an_id_names_its_kind() {
        assert_eq!(Kind::of_id("ios_euca_01ma2v"), Some(Kind::Iphone));
        assert_eq!(Kind::of_id("windows_euca_01ma2v"), Some(Kind::Windows));
        assert_eq!(Kind::of_id("windows_"), None);
        assert_eq!(Kind::of_id("xcode_euca_01"), None);
        assert_eq!(Kind::of_id("windows_a --all"), None);
    }

    #[test]
    fn a_machine_takes_the_stream_token_only() {
        let record = json!({
            "metadata": { "id": "ios_1" },
            "status": { "endpointWebSocketUrl": "wss://x", "streamToken": "s", "token": "secret" },
        });
        let machine = Machine::from_record(Kind::Iphone, &record).unwrap();
        assert_eq!(machine.token, "s");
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

    #[test]
    fn only_machines_by_our_name_are_ours() {
        let list = json!([
            { "metadata": { "id": "ios_1", "displayName": "sidescreen" } },
            { "metadata": { "id": "ios_2", "displayName": "theirs" } },
            { "metadata": { "id": "ios_3" } },
        ]);
        let found = ours(Kind::Iphone, &list);
        assert_eq!(found, [json!({ "id": "ios_1", "kind": "iphone" })]);
    }
}
