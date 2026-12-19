//! What only the machine's own API tells: what is done on the device, for
//! the Events tab, what passes through a tunnel, for Network, and a build
//! machine's builds as they run. Limrun's
//! console reads both with the machine's token, which the stream's token does
//! not open. limview asks `lim` for it, keeps it in memory only, and never
//! writes it to the log, the screen or an error.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use crate::journal::Journal;
use crate::lim::Kind;
use crate::link::escape;

/// The most requests kept, as Limrun's console keeps.
const REQUESTS: usize = 250;
/// How often the tunnel is asked about.
const TUNNEL: Duration = Duration::from_secs(3);
/// How long an ended stream waits before it is read again.
const AGAIN: Duration = Duration::from_secs(10);

/// Where the machine's API is, and its token.
pub struct Reach {
    pub api: String,
    pub ws: String,
    token: String,
    /// Its MCP server, where it has one.
    pub mcp: Option<String>,
    /// An Android's ADB relay.
    pub adb: Option<String>,
}

impl std::fmt::Debug for Reach {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reach")
            .field("api", &self.api)
            .field("token", &"…")
            .finish_non_exhaustive()
    }
}

impl Reach {
    pub fn from_record(record: &Value) -> Result<Self, String> {
        let record = record.get("instance").unwrap_or(record);
        let text = |key: &str| {
            record
                .pointer(&format!("/status/{key}"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        let missing = |what: &str| format!("lim gave no {what} for the machine");
        Ok(Self {
            api: text("apiUrl")
                .ok_or_else(|| missing("API address"))?
                .trim_end_matches('/')
                .to_owned(),
            ws: text("endpointWebSocketUrl").ok_or_else(|| missing("socket"))?,
            token: text("token").ok_or_else(|| missing("token"))?,
            mcp: text("mcpUrl"),
            adb: text("adbWebSocketUrl"),
        })
    }

    /// A build machine's: its API and token, and no device's socket.
    pub fn of_builder(record: &Value) -> Result<Self, String> {
        let record = record.get("instance").unwrap_or(record);
        let text = |key: &str| {
            record
                .pointer(&format!("/status/{key}"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        Ok(Self {
            api: text("apiUrl")
                .ok_or("lim gave no API address for the machine")?
                .trim_end_matches('/')
                .to_owned(),
            ws: String::new(),
            token: text("token").ok_or("lim gave no token for the machine")?,
            mcp: None,
            adb: None,
        })
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}?token={}", self.api, escape(&self.token))
    }

    /// What a failure says, with the token taken out wherever it was put.
    fn scrub(&self, said: &str) -> String {
        said.replace(&escape(&self.token), "…")
            .replace(&self.token, "…")
    }
}

/// A request that passed through the tunnel.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub status: Option<u16>,
    pub ms: Option<f64>,
    pub bytes: Option<u64>,
    /// All the tunnel told of it: an entry of a HAR file.
    pub entry: Value,
}

/// The machine's tunnel, as its API tells.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Tunnel {
    #[default]
    Asking,
    None,
    Active {
        id: String,
        state: String,
        selectors: Vec<String>,
        inspecting: bool,
    },
    Failed(String),
}

#[derive(Default)]
struct Kept {
    tunnel: Tunnel,
    requests: VecDeque<Request>,
    /// The tunnel whose requests are read.
    reading: Option<String>,
    events: bool,
    network: bool,
    /// Why `lim` could not tell the machine's API, last asked.
    unreached: Option<String>,
    reaching: bool,
}

pub struct Api {
    kind: Kind,
    id: String,
    reach: Mutex<Option<Arc<Reach>>>,
    kept: Mutex<Kept>,
    closing: AtomicBool,
}

impl Api {
    pub fn new(kind: Kind, id: &str) -> Arc<Self> {
        Arc::new(Self {
            kind,
            id: id.to_owned(),
            reach: Mutex::default(),
            kept: Mutex::default(),
            closing: AtomicBool::new(false),
        })
    }

    /// One whose API is known already, for tests.
    #[cfg(test)]
    pub fn reached_with(kind: Kind, record: &Value) -> Arc<Self> {
        let api = Self::new(kind, "test");
        let reach = Reach::from_record(record).unwrap();
        *api.reach.lock().unwrap() = Some(Arc::new(reach));
        api
    }

    /// Whether Limrun's console shows these for the kind: not for Windows.
    pub fn serves(kind: Kind) -> bool {
        kind != Kind::Windows
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The machine's API, asked of `lim` once.
    pub fn reach(&self) -> Result<Arc<Reach>, String> {
        let mut reach = self.reach.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(reach) = reach.as_ref() {
            return Ok(reach.clone());
        }
        let found = Arc::new(crate::lim::reach(self.kind, &self.id)?);
        *reach = Some(found.clone());
        Ok(found)
    }

    /// The machine's API where `lim` has told it already.
    pub fn reached(&self) -> Option<Arc<Reach>> {
        self.reach.try_lock().ok()?.clone()
    }

    /// The machine's API, or why `lim` could not tell it; None while it is
    /// asked, in the background.
    pub fn known(self: &Arc<Self>) -> Option<Result<Arc<Reach>, String>> {
        if let Some(reach) = self.reached() {
            return Some(Ok(reach));
        }
        let mut kept = self.kept();
        if let Some(why) = kept.unreached.clone() {
            return Some(Err(why));
        }
        if !std::mem::replace(&mut kept.reaching, true) {
            let me = self.clone();
            std::thread::spawn(move || {
                let why = me.reach().err();
                let mut kept = me.kept();
                (kept.unreached, kept.reaching) = (why, false);
            });
        }
        None
    }

    /// The apps on the device, as it lists them itself.
    pub fn apps(&self) -> Result<Vec<crate::side::Installed>, String> {
        let reach = self.reach()?;
        let answer = ask(&reach, "listApps", json!({}))?;
        Ok(crate::side::installed(&apps_in(&answer)))
    }

    /// Ends what it reads, at its next line.
    pub fn stop(&self) {
        self.closing.store(true, Relaxed);
    }

    /// What is done on the device, as events of the journal's, from now on.
    pub fn events(self: &Arc<Self>, journal: Arc<Journal>) {
        if std::mem::replace(&mut self.kept().events, true) {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            // Each read again replays what came before: told once.
            let mut newest = 0;
            let mut said = None;
            while !me.closing.load(Relaxed) {
                let read = me.reach().and_then(|reach| {
                    start_events(&reach)?;
                    let url = reach.url("/session/events/events");
                    sse(&url, &reach, &me.closing, |event, _, data| {
                        if event == "replayed" {
                            return;
                        }
                        let Ok(v) = serde_json::from_str::<Value>(data) else {
                            return;
                        };
                        let ts = v["ts"].as_i64().unwrap_or_default();
                        if ts != 0 && ts <= newest {
                            return;
                        }
                        newest = newest.max(ts);
                        if let Some(text) = described(&v) {
                            journal.note_at(ts, &text);
                        }
                    })
                });
                if let Err(why) = read
                    && said.as_ref() != Some(&why)
                {
                    journal.note(&format!(
                        "error: the device's events could not be read: {why}"
                    ));
                    said = Some(why);
                }
                std::thread::sleep(AGAIN);
            }
        });
    }

    /// Asks about the tunnel now and then, and reads its requests while one
    /// is inspected.
    pub fn network(self: &Arc<Self>) {
        if std::mem::replace(&mut self.kept().network, true) {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            while !me.closing.load(Relaxed) {
                let tunnel = me.reach().and_then(|reach| tunnel(&reach));
                let tunnel = tunnel.unwrap_or_else(Tunnel::Failed);
                let read = match &tunnel {
                    Tunnel::Active {
                        id,
                        inspecting: true,
                        ..
                    } => Some(id.clone()),
                    _ => None,
                };
                let start = {
                    let mut kept = me.kept();
                    kept.tunnel = tunnel;
                    let start = read.is_some() && kept.reading != read;
                    if start {
                        kept.reading = read.clone();
                    }
                    start
                };
                if let (true, Some(tunnel)) = (start, read) {
                    me.requests_of(tunnel);
                }
                std::thread::sleep(TUNNEL);
            }
        });
    }

    fn requests_of(self: &Arc<Self>, tunnel: String) {
        let me = self.clone();
        std::thread::spawn(move || {
            let path = format!("/tunnel/{}/inspection/events", escape(&tunnel));
            let mut last = 0;
            while !me.closing.load(Relaxed) && me.kept().reading.as_ref() == Some(&tunnel) {
                let _ = me.reach().and_then(|reach| {
                    sse(&reach.url(&path), &reach, &me.closing, |_, _, data| {
                        let Ok(v) = serde_json::from_str::<Value>(data) else {
                            return;
                        };
                        let sequence = v["sequence"].as_u64().unwrap_or_default();
                        if sequence != 0 && sequence <= last {
                            return;
                        }
                        last = last.max(sequence);
                        if v["type"] == "complete"
                            && let Some(request) = request(&v["data"])
                        {
                            let mut kept = me.kept();
                            if kept.requests.len() == REQUESTS {
                                kept.requests.pop_front();
                            }
                            kept.requests.push_back(request);
                        }
                    })
                });
                std::thread::sleep(AGAIN);
            }
        });
    }

    /// The requests kept, as a HAR file: what browsers' tools open.
    pub fn har(&self) -> String {
        let entries: Vec<Value> = self
            .kept()
            .requests
            .iter()
            .map(|r| r.entry.clone())
            .collect();
        har(entries)
    }

    /// The tunnel, and the newest requests, oldest first.
    pub fn requests(&self) -> (Tunnel, Vec<Request>) {
        let kept = self.kept();
        (kept.tunnel.clone(), kept.requests.iter().cloned().collect())
    }
}

/// An event of the device's in a line, as Limrun's console says it.
pub fn described(e: &Value) -> Option<String> {
    let kind = e["type"].as_str()?;
    let label = match kind {
        "tap" => "Tap",
        "drag" => "Drag",
        "scroll" => "Scroll",
        "key" => "Key",
        "text" => "Text",
        "command" => "Command",
        other => other,
    };
    let detail = match e["summary"].as_str().filter(|s| !s.is_empty()) {
        Some(summary) => summary.to_owned(),
        None => {
            let n = |key: &str| e[key].as_f64();
            let mut parts = vec![];
            if let (Some(x), Some(y)) = (n("x"), n("y")) {
                parts.push(format!("({}, {})", x.round(), y.round()));
            }
            if let (Some(x), Some(y)) = (n("toX"), n("toY")) {
                parts.push(format!("→ ({}, {})", x.round(), y.round()));
            }
            if let Some(count) = e["count"].as_u64() {
                parts.push(format!("×{count}"));
            }
            if let Some(ms) = e["durationMs"].as_u64() {
                parts.push(format!("{ms}ms"));
            }
            parts.join(" ")
        }
    };
    Some(if detail.is_empty() {
        label.to_owned()
    } else {
        format!("{label} {detail}")
    })
}

/// A request from the HAR entry the tunnel tells when it completes.
fn request(entry: &Value) -> Option<Request> {
    let asked = &entry["request"];
    let answer = &entry["response"];
    let size = |v: &Value| v.as_i64().filter(|n| *n >= 0).map(|n| n as u64);
    Some(Request {
        method: asked["method"].as_str()?.to_owned(),
        url: asked["url"].as_str()?.to_owned(),
        status: answer["status"]
            .as_u64()
            .filter(|s| *s > 0)
            .map(|s| s as u16),
        ms: entry["time"].as_f64().filter(|t| *t >= 0.0),
        bytes: size(&answer["content"]["size"]).or_else(|| size(&answer["bodySize"])),
        entry: entry.clone(),
    })
}

fn har(entries: Vec<Value>) -> String {
    let log = json!({ "log": {
        "version": "1.2",
        "creator": { "name": "limview", "version": env!("CARGO_PKG_VERSION") },
        "entries": entries,
    }});
    serde_json::to_string_pretty(&log).unwrap_or_default()
}

/// The tunnel, from what `/tunnel/status` says.
fn tunnel_of(status: &Value) -> Tunnel {
    let active = &status["active"];
    if !active.is_object() {
        return Tunnel::None;
    }
    Tunnel::Active {
        id: active["tunnelId"].as_str().unwrap_or_default().to_owned(),
        state: active["state"].as_str().unwrap_or("unknown").to_owned(),
        selectors: active["selectors"]
            .as_array()
            .map(|all| {
                all.iter()
                    .filter_map(|s| s["value"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
        inspecting: active["inspection"]["enabled"].as_bool() == Some(true),
    }
}

fn agent() -> ureq::Agent {
    use ureq::tls::{TlsConfig, TlsProvider};
    let crypto = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    ureq::Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::Rustls)
                .unversioned_rustls_crypto_provider(crypto)
                .build(),
        )
        .timeout_connect(Some(Duration::from_secs(10)))
        // A stream says something at least this often, to keep it open.
        .timeout_per_read(Some(Duration::from_secs(90)))
        .http_status_as_error(false)
        .build()
        .new_agent()
}

fn get(url: &str, reach: &Reach) -> Result<ureq::http::Response<ureq::Body>, String> {
    let answer = agent()
        .get(url)
        .call()
        .map_err(|e| reach.scrub(&e.to_string()))?;
    match answer.status().as_u16() {
        200 => Ok(answer),
        403 | 401 => Err("the machine refused the token lim has for it".into()),
        code => Err(format!("the machine answered {code}")),
    }
}

fn tunnel(reach: &Reach) -> Result<Tunnel, String> {
    let mut answer = get(&reach.url("/tunnel/status"), reach)?;
    let text = answer
        .body_mut()
        .read_to_string()
        .map_err(|e| reach.scrub(&e.to_string()))?;
    let status: Value =
        serde_json::from_str(&text).map_err(|_| "the tunnel's status is unclear")?;
    Ok(tunnel_of(&status))
}

/// Reads server-sent events till they end or the view closes: each its
/// name, its id and its data.
fn sse(
    url: &str,
    reach: &Reach,
    closing: &AtomicBool,
    each: impl FnMut(&str, &str, &str),
) -> Result<(), String> {
    let answer = get(url, reach)?;
    let reader = BufReader::new(answer.into_body().into_reader());
    read_sse(reader, closing, each).map_err(|e| reach.scrub(&e.to_string()))
}

fn read_sse(
    reader: impl BufRead,
    closing: &AtomicBool,
    mut each: impl FnMut(&str, &str, &str),
) -> std::io::Result<()> {
    let (mut event, mut id, mut data) = (String::new(), String::new(), String::new());
    for line in reader.lines() {
        if closing.load(Relaxed) {
            break;
        }
        let line = line?;
        if line.is_empty() {
            if !data.is_empty() || !event.is_empty() {
                each(&event, &id, data.trim_end_matches('\n'));
            }
            (event, data) = (String::new(), String::new());
            continue;
        }
        let (field, value) = line.split_once(':').unwrap_or((line.as_str(), ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => event = value.to_owned(),
            "id" => id = value.to_owned(),
            "data" => {
                data.push_str(value);
                data.push('\n');
            }
            _ => {}
        }
    }
    Ok(())
}

/// What a build machine tells of a build, as Limrun's Build logs page reads
/// it from `/exec/…/events`.
#[derive(Clone, Debug, PartialEq)]
pub enum Exec {
    /// The build's id: first, whether it runs or is told again.
    Meta(String),
    /// A line it wrote, either stream; a command it ran, as `$ command`.
    Line(String),
    /// How it ended: 0 succeeded, below 0 cancelled, else failed.
    Exit(i64),
}

/// A build a build machine keeps, as Limrun's account API lists it for its
/// Build activity.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BuildLog {
    pub id: String,
    pub status: String,
    pub exit: Option<i64>,
    pub finished_ms: Option<i64>,
    /// How long the build tool ran.
    pub took_ms: Option<i64>,
    pub error: Option<String>,
    /// Where its whole log is, for a while: no token in it.
    pub download: Option<String>,
}

/// The largest build log read whole.
const LOG_BYTES: u64 = 64 * 1024 * 1024;

/// Limrun's account API, where `lim` and the console list builds; the
/// machine's token opens a machine's own there.
fn account() -> String {
    std::env::var("LIMRUN_BASE_URL")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| "https://api.limrun.com".into())
        .trim_end_matches('/')
        .to_owned()
}

/// `2026-12-19T18:14:47.112561Z` in milliseconds since 1970.
fn epoch_ms(text: &str) -> Option<i64> {
    let (date, time) = text.trim_end_matches('Z').split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>());
    let (y, m, day) = (d.next()?.ok()?, d.next()?.ok()?, d.next()?.ok()?);
    let (clock, frac) = time.split_once('.').unwrap_or((time, ""));
    let mut c = clock.split(':').map(|p| p.parse::<i64>());
    let (h, min, sec) = (c.next()?.ok()?, c.next()?.ok()?, c.next()?.ok()?);
    let ms: i64 = format!("{frac:0<3}")[..3].parse().ok()?;
    // Days from 1970 to the date, by its civil calendar.
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + h) * 60 + min) * 60_000 + sec * 1000 + ms)
}

fn build_logs_of(answer: &Value) -> Vec<BuildLog> {
    let text = |v: &Value, k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    answer
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            Some(BuildLog {
                id: text(v, "id")?,
                status: text(v, "status").unwrap_or_default().to_ascii_uppercase(),
                exit: v.get("exitCode").and_then(Value::as_i64),
                finished_ms: text(v, "finishedAt").as_deref().and_then(epoch_ms),
                took_ms: v.get("buildDurationMs").and_then(Value::as_i64),
                error: text(v, "error"),
                download: text(v, "downloadUrl"),
            })
        })
        .collect()
}

/// The builds a build machine keeps (`xcode` or `gradle`), as Limrun's
/// console lists them: asked with the machine's token, in a header.
pub fn build_logs(reach: &Reach, kind: &str, machine: &str) -> Result<Vec<BuildLog>, String> {
    let url = format!(
        "{}/v1/{kind}_instances/{}/build_logs",
        account(),
        escape(machine)
    );
    let mut answer = agent()
        .get(&url)
        .header("Authorization", &format!("Bearer {}", reach.token))
        .call()
        .map_err(|e| reach.scrub(&e.to_string()))?;
    match answer.status().as_u16() {
        200 => {}
        403 | 401 => return Err("Limrun refused the token lim has for the machine".into()),
        code => return Err(format!("Limrun answered {code} for its builds")),
    }
    let text = answer
        .body_mut()
        .read_to_string()
        .map_err(|e| reach.scrub(&e.to_string()))?;
    let answer: Value =
        serde_json::from_str(&text).map_err(|_| "Limrun's list of builds is unclear")?;
    Ok(build_logs_of(&answer))
}

/// A build's whole log, from where the list says it is.
pub fn download(url: &str) -> Result<String, String> {
    let mut answer = agent().get(url).call().map_err(|e| e.to_string())?;
    match answer.status().as_u16() {
        200 => answer
            .body_mut()
            .with_config()
            .limit(LOG_BYTES)
            .read_to_string()
            .map_err(|e| e.to_string()),
        // Its link lasts a while: the list gives a new one.
        code => Err(format!("its log answered {code}")),
    }
}

/// An event's data: a JSON string where it is one, as the page reads it.
fn unquoted(data: &str) -> String {
    match serde_json::from_str::<Value>(data) {
        Ok(Value::String(s)) => s,
        _ => data.to_owned(),
    }
}

/// What one event of a build's stream says.
fn exec_of(event: &str, data: &str) -> Vec<Exec> {
    let data = unquoted(data);
    match event {
        "meta" => serde_json::from_str::<Value>(&data)
            .ok()
            .and_then(|m| {
                m.get("id")?
                    .as_str()
                    .map(|id| vec![Exec::Meta(id.to_owned())])
            })
            .unwrap_or_default(),
        "stdout" | "stderr" => data.lines().map(|l| Exec::Line(l.to_owned())).collect(),
        "command" => vec![Exec::Line(format!("$ {data}"))],
        "exitCode" => data
            .trim()
            .parse()
            .map(|c| vec![Exec::Exit(c)])
            .unwrap_or_default(),
        _ => vec![],
    }
}

/// Reads a build's stream, the running one (`active`) or one by its id,
/// from its start to its end. Says whether there was one: the machine says
/// 404 while none runs, or for one it no longer keeps.
pub fn exec(
    reach: &Reach,
    build: &str,
    closing: &AtomicBool,
    mut each: impl FnMut(Exec),
) -> Result<bool, String> {
    let url = format!(
        "{}&encoding=json",
        reach.url(&format!("/exec/{build}/events"))
    );
    let answer = agent()
        .get(&url)
        .call()
        .map_err(|e| reach.scrub(&e.to_string()))?;
    match answer.status().as_u16() {
        200 => {}
        404 => return Ok(false),
        403 | 401 => return Err("the machine refused the token lim has for it".into()),
        code => return Err(format!("the machine answered {code}")),
    }
    let reader = BufReader::new(answer.into_body().into_reader());
    read_sse(reader, closing, |event, _, data| {
        exec_of(event, data).into_iter().for_each(&mut each);
    })
    .map_err(|e| reach.scrub(&e.to_string()))?;
    Ok(true)
}

/// Asks the machine to tell what is done on it, as Limrun's console does
/// when it opens.
fn start_events(reach: &Reach) -> Result<(), String> {
    match ask(reach, "startEventCapture", json!({ "persist": false })) {
        // A capture already running tells all the same.
        Err(why) if why.contains("already") => Ok(()),
        other => other.map(drop),
    }
}

/// Asks the machine one thing over its socket, as Limrun's console does: its
/// answer, or why there was none.
fn ask(reach: &Reach, kind: &str, mut params: Value) -> Result<Value, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let id = format!("limview-{kind}");
    params["type"] = json!(kind);
    params["id"] = json!(id);
    let answer = runtime.block_on(async {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let mark = if reach.ws.contains('?') { '&' } else { '?' };
        let url = format!("{}{mark}token={}", reach.ws, escape(&reach.token));
        let wait = Duration::from_secs(10);
        // The error could hold the address, and the address holds the token.
        let (mut ws, _) = tokio::time::timeout(wait, tokio_tungstenite::connect_async(url))
            .await
            .map_err(|_| "the machine did not answer".to_owned())?
            .map_err(|e| match e {
                tokio_tungstenite::tungstenite::Error::Http(r) => {
                    format!("refused: {}", r.status())
                }
                _ => "could not reach the machine".to_owned(),
            })?;
        ws.send(Message::text(params.to_string()))
            .await
            .map_err(|_| "the machine closed the connection".to_owned())?;
        let result = format!("{kind}Result");
        let answer = tokio::time::timeout(wait, async {
            while let Some(Ok(message)) = ws.next().await {
                let Message::Text(text) = message else {
                    continue;
                };
                let Ok(v) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                if v["id"] == id.as_str() || v["type"] == result.as_str() {
                    return Some(v);
                }
            }
            None
        })
        .await;
        let _ = ws.close(None).await;
        answer
            .ok()
            .flatten()
            .ok_or_else(|| "the machine did not answer".to_owned())
    })?;
    if answer["result"] == "failure" || !answer["error"].is_null() {
        let why = answer["message"]
            .as_str()
            .or_else(|| answer["error"].as_str())
            .or_else(|| answer["error"]["message"].as_str())
            .unwrap_or("it was refused");
        return Err(reach.scrub(why));
    }
    Ok(answer)
}

/// The apps a `listApps` answer names: in `apps`, as text or a list, or in
/// its payload.
fn apps_in(answer: &Value) -> Value {
    match &answer["apps"] {
        Value::String(text) => serde_json::from_str(text).unwrap_or_default(),
        Value::Array(_) => answer["apps"].clone(),
        _ => answer["payload"]["apps"].clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_read_as_limruns_console_says_them() {
        let said = |v: Value| described(&v).unwrap();
        assert_eq!(
            said(json!({"ts": 1, "type": "tap", "x": 200, "y": 400.4})),
            "Tap (200, 400)"
        );
        assert_eq!(
            said(json!({"type": "command", "summary": "openUrl https"})),
            "Command openUrl https"
        );
        assert_eq!(
            said(json!({"type": "text", "count": 5, "durationMs": 0})),
            "Text ×5 0ms"
        );
        assert_eq!(
            said(json!({"type": "drag", "x": 1, "y": 2, "toX": 3, "toY": 4})),
            "Drag (1, 2) → (3, 4)"
        );
        assert_eq!(said(json!({"type": "pinch"})), "pinch");
        assert_eq!(described(&json!({"ts": 1})), None);
    }

    #[test]
    fn server_sent_events_are_read_whole() {
        let text = "event: replayed\ndata: {}\n\nid: 1\ndata: {\"a\":\ndata: 1}\n\n: keepalive\n\nid: 2\ndata: x\n\n";
        let mut seen = vec![];
        read_sse(text.as_bytes(), &AtomicBool::new(false), |e, id, d| {
            seen.push((e.to_owned(), id.to_owned(), d.to_owned()));
        })
        .unwrap();
        assert_eq!(
            seen,
            [
                ("replayed".into(), "".into(), "{}".into()),
                ("".into(), "1".into(), "{\"a\":\n1}".into()),
                ("".into(), "2".into(), "x".into()),
            ]
        );
    }

    #[test]
    fn a_tunnel_and_its_requests_are_read() {
        assert_eq!(tunnel_of(&json!({})), Tunnel::None);
        let status = json!({"active": {"tunnelId": "t1", "state": "ready",
            "selectors": [{"id": "s", "kind": "route", "value": "localhost:8080"}],
            "inspection": {"enabled": true, "captureBodies": true, "maxBodyBytes": 1}}});
        assert_eq!(
            tunnel_of(&status),
            Tunnel::Active {
                id: "t1".into(),
                state: "ready".into(),
                selectors: vec!["localhost:8080".into()],
                inspecting: true
            }
        );
        let entry = json!({"time": 12.5, "request": {"method": "GET", "url": "http://localhost:8080/a"},
            "response": {"status": 200, "content": {"size": 2048}, "bodySize": -1}});
        assert_eq!(
            request(&entry),
            Some(Request {
                method: "GET".into(),
                url: "http://localhost:8080/a".into(),
                status: Some(200),
                ms: Some(12.5),
                bytes: Some(2048),
                entry: entry.clone()
            })
        );
        let file: Value = serde_json::from_str(&har(vec![entry.clone()])).unwrap();
        assert_eq!(file["log"]["version"], "1.2");
        assert_eq!(file["log"]["entries"][0], entry);
    }

    #[test]
    fn the_apps_are_found_wherever_the_answer_puts_them() {
        let one = json!([{"bundleId": "a", "name": "A"}]);
        assert_eq!(apps_in(&json!({"apps": one.to_string()})), one);
        assert_eq!(apps_in(&json!({"apps": one})), one);
        assert_eq!(apps_in(&json!({"payload": {"apps": one}})), one);
    }

    #[test]
    fn the_token_never_shows() {
        let reach = Reach::from_record(&json!({"status": {
            "apiUrl": "https://x/v1/i/", "endpointWebSocketUrl": "wss://x/s", "token": "se/cret"}}))
        .unwrap();
        assert_eq!(reach.api, "https://x/v1/i");
        assert!(!format!("{reach:?}").contains("se/cret"));
        let failed = format!("could not reach {}", reach.url("/p"));
        assert_eq!(
            reach.scrub(&failed),
            "could not reach https://x/v1/i/p?token=…"
        );
        assert_eq!(reach.scrub("bad se/cret"), "bad …");
    }

    #[test]
    fn a_builds_stream_reads_as_limruns_page_reads_it() {
        let meta = r#""{\"id\":\"build-1\",\"status\":\"RUNNING\"}""#;
        assert_eq!(exec_of("meta", meta), [Exec::Meta("build-1".into())]);
        assert_eq!(
            exec_of("stdout", r#""Generating\nWriting\n""#),
            [
                Exec::Line("Generating".into()),
                Exec::Line("Writing".into())
            ]
        );
        assert_eq!(
            exec_of("stderr", r#""** BUILD FAILED **""#),
            [Exec::Line("** BUILD FAILED **".into())]
        );
        assert_eq!(
            exec_of("command", r#""xcodegen generate""#),
            [Exec::Line("$ xcodegen generate".into())]
        );
        assert_eq!(exec_of("exitCode", r#""65""#), [Exec::Exit(65)]);
        assert!(exec_of("ping", "x").is_empty());
        let reach = Reach::of_builder(&json!({"status": {"apiUrl": "https://m/", "token": "t0k"}}))
            .unwrap();
        assert_eq!((reach.api.as_str(), reach.ws.as_str()), ("https://m", ""));
        assert!(Reach::of_builder(&json!({"status": {"apiUrl": "https://m"}})).is_err());
    }

    #[test]
    fn limruns_list_of_builds_reads_whole() {
        let answer = json!([{
            "id": "build-1797704082769959000", "status": "SUCCEEDED", "exitCode": 0,
            "startedAt": "2026-12-19T18:14:42.78621Z", "finishedAt": "2026-12-19T18:14:47.112561Z",
            "buildDurationMs": 4326, "downloadUrl": "https://logs.example/b?sig=1"
        }, {"status": "FAILED"}]);
        let all = build_logs_of(&answer);
        assert_eq!(all.len(), 1, "one with no id is left out");
        assert_eq!(all[0].finished_ms, Some(1_797_704_087_112));
        assert_eq!((all[0].exit, all[0].took_ms), (Some(0), Some(4326)));
        assert_eq!(
            all[0].download.as_deref(),
            Some("https://logs.example/b?sig=1")
        );
        assert_eq!(epoch_ms("1970-01-01T00:00:01Z"), Some(1000));
        assert_eq!(epoch_ms("2000-03-01T00:00:00.5Z"), Some(951_868_800_500));
        assert_eq!(epoch_ms("soon"), None);
    }
}
