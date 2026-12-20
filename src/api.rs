//! The machine's own API, read as Limrun's console and `lim` read it: the
//! device's log, its apps' output and numbers, what is done on it, what
//! passes through a tunnel, a build machine's builds, and the machine's
//! record. All of it opens with the machine's token, which `lim` hands over
//! once as the view starts; limtui keeps it in memory only, and never
//! writes it to the log, the screen or an error.
//!
//! One HTTP client serves the whole view. Limrun documents the token, the
//! account API and `apiUrl`; the paths under `apiUrl` are those
//! `@limrun/api` 0.102.0 reads, and a failure names the path that failed.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};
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
    /// What the machine is, by its id: it says where its control socket is.
    kind: Option<Kind>,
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

/// What a machine's record says under `status`, if anything.
fn status_of(record: &Value, key: &str) -> Option<String> {
    record
        .pointer(&format!("/status/{key}"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

impl Reach {
    pub fn from_record(record: &Value) -> Result<Self, String> {
        let record = record.get("instance").unwrap_or(record);
        let text = |key: &str| status_of(record, key);
        let missing = |what: &str| format!("lim gave no {what} for the machine");
        let id = record.pointer("/metadata/id").and_then(Value::as_str);
        Ok(Self {
            kind: id.and_then(Kind::of_id),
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
        let text = |key: &str| status_of(record, key);
        Ok(Self {
            api: text("apiUrl")
                .ok_or("lim gave no API address for the machine")?
                .trim_end_matches('/')
                .to_owned(),
            ws: String::new(),
            token: text("token").ok_or("lim gave no token for the machine")?,
            kind: None,
            mcp: None,
            adb: None,
        })
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    /// A path of the machine's API. The token goes in a header, never here.
    fn at(&self, path: &str) -> String {
        format!("{}{path}", self.api)
    }

    fn bearer(&self) -> String {
        format!("Bearer {}", self.token)
    }

    /// The machine's control socket, where `@limrun/api` opens it: an
    /// iPhone's at `/signaling`, an Android's at `/ws`, a desktop's where its
    /// record says. A socket takes its token in its address.
    fn control(&self) -> String {
        let base = self
            .api
            .replacen("https://", "wss://", 1)
            .replacen("http://", "ws://", 1);
        let url = match self.kind {
            Some(Kind::Iphone) => format!("{base}/signaling"),
            Some(Kind::Android) => format!("{base}/ws"),
            _ => self.ws.clone(),
        };
        let mark = if url.contains('?') { '&' } else { '?' };
        format!("{url}{mark}token={}", escape(&self.token))
    }

    /// A URL's path, to say which failed.
    fn path_of<'a>(&self, url: &'a str) -> &'a str {
        let path = url.strip_prefix(self.api.as_str()).unwrap_or(url);
        path.split('?').next().unwrap_or(path)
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

/// What the API's threads found, for the view to give it.
pub enum Said {
    Tunnel(Tunnel),
    /// A request through a tunnel, by the tunnel's id.
    Request(String, Request),
    /// limtui started the device's event capture, and stops it.
    EventsStarted,
}

/// What the machine's API tells beside the picture, owned by the view: the
/// tunnel and its requests, and what reads them.
pub struct Api {
    id: String,
    reach: Option<Arc<Reach>>,
    tell: crate::Tell<Said>,
    tunnel: Tunnel,
    requests: VecDeque<Request>,
    /// The tunnel whose requests are read, and what ends its reader.
    reading: Option<(String, Arc<AtomicBool>)>,
    events: bool,
    network: bool,
    events_started: bool,
    closing: Arc<AtomicBool>,
}

impl Api {
    /// `reach`: the machine's API, as `lim` told it when the view started.
    /// `tell` gives the view what its threads find, for `take`.
    pub fn new(id: &str, reach: Option<Arc<Reach>>, tell: crate::Tell<Said>) -> Self {
        Self {
            id: id.to_owned(),
            reach,
            tell,
            tunnel: Tunnel::default(),
            requests: VecDeque::new(),
            reading: None,
            events: false,
            network: false,
            events_started: false,
            closing: Arc::default(),
        }
    }

    /// One whose API is known already, for tests.
    #[cfg(test)]
    pub fn reached_with(record: &Value) -> Self {
        let reach = Reach::from_record(record).unwrap();
        Self::new("test", Some(Arc::new(reach)), Arc::new(|_| {}))
    }

    /// Whether Limrun's console shows these for the kind: not for Windows.
    pub fn serves(kind: Kind) -> bool {
        kind != Kind::Windows
    }

    /// The machine's API, as `lim` told it when the view started.
    fn reach(&self) -> Result<Arc<Reach>, String> {
        self.reached()
            .ok_or_else(|| format!("lim gave no token for {}", self.id))
    }

    /// The machine's API, if `lim` told it.
    pub fn reached(&self) -> Option<Arc<Reach>> {
        self.reach.clone()
    }

    /// Takes in what a thread of the API's found.
    pub fn take(&mut self, said: Said) {
        match said {
            Said::Tunnel(tunnel) => {
                let read = match &tunnel {
                    Tunnel::Active {
                        id,
                        inspecting: true,
                        ..
                    } => Some(id.clone()),
                    _ => None,
                };
                self.tunnel = tunnel;
                // A tunnel no longer inspected, or another: its reader ends.
                if self.reading.as_ref().map(|(id, _)| id) != read.as_ref() {
                    if let Some((_, stop)) = self.reading.take() {
                        stop.store(true, Relaxed);
                    }
                    if let Some(id) = read {
                        let stop = Arc::new(AtomicBool::new(false));
                        self.requests_of(id.clone(), stop.clone());
                        self.reading = Some((id, stop));
                    }
                }
            }
            Said::Request(tunnel, request) => {
                // Another tunnel's now, or none: not this one's.
                if self.reading.as_ref().map(|(id, _)| id) != Some(&tunnel) {
                    return;
                }
                if self.requests.len() == REQUESTS {
                    self.requests.pop_front();
                }
                self.requests.push_back(request);
            }
            Said::EventsStarted => self.events_started = true,
        }
    }

    /// Ends what it reads, at its next line, and the event capture it
    /// started.
    pub fn stop(&mut self) {
        self.closing.store(true, Relaxed);
        if let Some((_, stop)) = self.reading.take() {
            stop.store(true, Relaxed);
        }
        let started = std::mem::take(&mut self.events_started);
        if started && let Ok(reach) = self.reach() {
            let _ = ask_within(&reach, "stopEventCapture", json!({}), STOPPING);
        }
    }

    /// What is done on the device, as events of the journal's, from now on.
    pub fn events(&mut self, journal: Journal) {
        if std::mem::replace(&mut self.events, true) {
            return;
        }
        let (reach, closing, tell) = (self.reach(), self.closing.clone(), self.tell.clone());
        std::thread::spawn(move || {
            // Each read again replays what came before: told once.
            let mut newest = 0;
            let mut said = None;
            while !closing.load(Relaxed) {
                let read = reach.clone().and_then(|reach| {
                    if start_events(&reach)? {
                        tell(Said::EventsStarted);
                    }
                    let url = reach.at("/session/events/events");
                    sse(&url, &reach, &closing, |event, _, data| {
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
                match read {
                    Err(why) if said.as_ref() != Some(&why) => {
                        journal.note(&format!(
                            "error: the device's events could not be read: {why}"
                        ));
                        said = Some(why);
                    }
                    Err(_) => {}
                    // Read again: an error after is told again.
                    Ok(()) => said = None,
                }
                std::thread::sleep(AGAIN);
            }
        });
    }

    /// Asks about the tunnel now and then: its requests are read while one
    /// is inspected.
    pub fn network(&mut self) {
        if std::mem::replace(&mut self.network, true) {
            return;
        }
        let (reach, closing, tell) = (self.reach(), self.closing.clone(), self.tell.clone());
        std::thread::spawn(move || {
            while !closing.load(Relaxed) {
                let tunnel = reach.clone().and_then(|reach| tunnel(&reach));
                tell(Said::Tunnel(tunnel.unwrap_or_else(Tunnel::Failed)));
                std::thread::sleep(TUNNEL);
            }
        });
    }

    fn requests_of(&self, tunnel: String, stop: Arc<AtomicBool>) {
        let (reach, tell) = (self.reach(), self.tell.clone());
        std::thread::spawn(move || {
            let path = format!("/tunnel/{}/inspection/events", escape(&tunnel));
            let mut last = 0;
            while !stop.load(Relaxed) {
                let _ = reach.clone().and_then(|reach| {
                    sse(&reach.at(&path), &reach, &stop, |_, _, data| {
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
                            tell(Said::Request(tunnel.clone(), request));
                        }
                    })
                });
                if !stop.load(Relaxed) {
                    std::thread::sleep(AGAIN);
                }
            }
        });
    }

    /// The requests kept, as a HAR file: what browsers' tools open.
    pub fn har(&self) -> String {
        har(self.requests.iter().map(|r| r.entry.clone()).collect())
    }

    /// The tunnel, and the newest requests, oldest first.
    pub fn requests(&self) -> (&Tunnel, &VecDeque<Request>) {
        (&self.tunnel, &self.requests)
    }
}

/// The apps on the device, as it lists them itself.
pub fn apps(reach: &Reach) -> Result<Vec<crate::side::Installed>, String> {
    let answer = ask(reach, "listApps", json!({}))?;
    Ok(crate::side::installed(&apps_in(&answer)))
}

/// An event of the device's in a line, as Limrun's console says it.
fn described(e: &Value) -> Option<String> {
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
        "creator": { "name": "limtui", "version": env!("CARGO_PKG_VERSION") },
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

/// The view's one HTTP client: its connections are kept, and used again.
fn agent() -> ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(client).clone()
}

fn client() -> ureq::Agent {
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

/// Why the machine's API gave no answer of 200.
#[derive(Debug, PartialEq)]
enum NoAnswer {
    /// The request did not reach it, or broke on the way: as said.
    Unreached(String),
    /// It refused the token `lim` has for it.
    Refused,
    /// It answered this, for this path.
    Answered(u16, String),
}

impl NoAnswer {
    /// Whether asking again would be answered the same.
    fn lasts(&self) -> bool {
        matches!(self, Self::Refused | Self::Answered(404, _))
    }
}

impl std::fmt::Display for NoAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Unreached(why) => f.write_str(why),
            Self::Refused => f.write_str("the machine refused the token lim has for it"),
            Self::Answered(code, path) => write!(f, "the machine answered {code} for {path}"),
        }
    }
}

fn get(url: &str, reach: &Reach) -> Result<ureq::http::Response<ureq::Body>, String> {
    reached(url, reach).map_err(|e| e.to_string())
}

/// As `get`, saying why there was no answer as a `NoAnswer`.
fn reached(url: &str, reach: &Reach) -> Result<ureq::http::Response<ureq::Body>, NoAnswer> {
    let answer = agent()
        .get(url)
        .header("Authorization", &reach.bearer())
        .call()
        .map_err(|e| NoAnswer::Unreached(reach.scrub(&e.to_string())))?;
    answered(answer, url, reach)
}

/// An answer of 200, or what the machine said instead and where.
fn answered(
    answer: ureq::http::Response<ureq::Body>,
    url: &str,
    reach: &Reach,
) -> Result<ureq::http::Response<ureq::Body>, NoAnswer> {
    match answer.status().as_u16() {
        200 => Ok(answer),
        403 | 401 => Err(NoAnswer::Refused),
        code => Err(NoAnswer::Answered(code, reach.path_of(url).to_string())),
    }
}

/// Posts JSON to the machine's API: what it answered.
fn post(reach: &Reach, path: &str, body: &Value) -> Result<Value, String> {
    let url = reach.at(path);
    let answer = agent()
        .post(&url)
        .header("Authorization", &reach.bearer())
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .map_err(|e| reach.scrub(&e.to_string()))?;
    let text = answered(answer, &url, reach)
        .map_err(|e| e.to_string())?
        .body_mut()
        .read_to_string()
        .map_err(|e| reach.scrub(&e.to_string()))?;
    serde_json::from_str(&text).map_err(|_| format!("{path} answered unclearly"))
}

/// Ends something on the machine, waiting a moment at most: a close waits
/// for it.
fn delete(reach: &Reach, path: &str) {
    let _ = agent()
        .delete(&reach.at(path))
        .config()
        .timeout_global(Some(STOPPING))
        .build()
        .header("Authorization", &reach.bearer())
        .call();
}

fn tunnel(reach: &Reach) -> Result<Tunnel, String> {
    let mut answer = get(&reach.at("/tunnel/status"), reach)?;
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
    mut reader: impl BufRead,
    closing: &AtomicBool,
    mut each: impl FnMut(&str, &str, &str),
) -> std::io::Result<()> {
    let (mut event, mut id, mut data) = (String::new(), String::new(), String::new());
    let mut raw = vec![];
    loop {
        raw.clear();
        // A line read whole, bytes that are no UTF-8 made readable: one
        // stray byte never stops the stream.
        let read = reader.read_until(b'\n', &mut raw)?;
        if read == 0 || closing.load(Relaxed) {
            break;
        }
        let text = String::from_utf8_lossy(&raw);
        let line = text.trim_end_matches(['\n', '\r']);
        if line.is_empty() {
            if !data.is_empty() || !event.is_empty() {
                each(&event, &id, data.trim_end_matches('\n'));
            }
            (event, data) = (String::new(), String::new());
            continue;
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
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
    // The last event, where the stream ended with no blank line after it.
    if !data.is_empty() && !closing.load(Relaxed) {
        each(&event, &id, data.trim_end_matches('\n'));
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
    // The machine's token goes there: never over plain HTTP.
    std::env::var("LIMRUN_BASE_URL")
        .ok()
        .filter(|u| u.trim().starts_with("https://"))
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
    let ms: i64 = frac
        .chars()
        .chain(std::iter::repeat('0'))
        .take(3)
        .collect::<String>()
        .parse()
        .ok()?;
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
        .header("Authorization", &reach.bearer())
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
    let url = reach.at(&format!("/exec/{}/events?encoding=json", escape(build)));
    let answer = agent()
        .get(&url)
        .header("Authorization", &reach.bearer())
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

/// Runs a command line on a Mac or Windows machine, in its shell, as `lim
/// macos run` and `lim windows run` do: started with `POST /exec`, then
/// followed to its exit code. Says what it wrote last where it failed.
pub fn run(reach: &Reach, line: &str) -> Result<(), String> {
    let started = post(
        reach,
        "/exec",
        &json!({ "command": "run", "commandLine": line, "cwd": ".", "timeoutSeconds": 60 }),
    )?;
    let id = started["execId"]
        .as_str()
        .ok_or("the machine started no command")?
        .to_owned();
    let (mut said, mut exit) = (vec![], None);
    // Its stream is there as soon as it starts; asked again should it not be yet.
    for _ in 0..5 {
        let told = exec(reach, &id, &AtomicBool::new(false), |event| match event {
            Exec::Line(line) if !line.starts_with("$ ") => said.push(line),
            Exec::Exit(code) => exit = Some(code),
            _ => {}
        })?;
        if told {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    match exit {
        Some(0) => Ok(()),
        Some(code) => {
            let last = said.iter().rev().find(|l| !l.trim().is_empty());
            Err(match last {
                Some(last) => format!("it exited {code}: {}", last.trim()),
                None => format!("it exited {code}"),
            })
        }
        None => Err("the machine did not say how the command ended".into()),
    }
}

/// Asks the machine to tell what is done on it, as Limrun's console does
/// when it opens. Whether limtui started it: one already running, Limrun's
/// console's say, tells all the same, and is not limtui's to stop.
fn start_events(reach: &Reach) -> Result<bool, String> {
    match ask(reach, "startEventCapture", json!({ "persist": false })) {
        Err(why) if why.contains("already") => Ok(false),
        other => other.map(|_| true),
    }
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
}

/// How long a stop on closing waits: the view does not wait on a machine
/// that is gone.
const STOPPING: Duration = Duration::from_secs(3);

/// Picks rustls's crypto for the sockets tokio-tungstenite opens: nothing
/// else picks one, and without it the first connection panics. Once is
/// enough; again is harmless.
pub fn tls() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

/// Opens the machine's control socket, waiting at most `wait`.
async fn connect(reach: &Reach, wait: Duration) -> Result<Socket, String> {
    tls();
    let wait = wait.min(Duration::from_secs(10));
    // The error could hold the address, and the address holds the token.
    let (ws, _) = tokio::time::timeout(wait, tokio_tungstenite::connect_async(reach.control()))
        .await
        .map_err(|_| "the machine did not answer".to_owned())?
        .map_err(|e| match e {
            tokio_tungstenite::tungstenite::Error::Http(r) => {
                format!("the machine's control socket refused: {}", r.status())
            }
            _ => "could not reach the machine's control socket".to_owned(),
        })?;
    Ok(ws)
}

/// Sends one request over the control socket and keeps what it hears till
/// `heard` says the last is in: None for another's, Some(true) for the last.
fn talk(
    reach: &Reach,
    request: &Value,
    wait: Duration,
    mut heard: impl FnMut(&Value) -> Option<bool>,
) -> Result<Vec<Value>, String> {
    runtime()?.block_on(async {
        let mut ws = connect(reach, wait).await?;
        ws.send(Message::text(request.to_string()))
            .await
            .map_err(|_| "the machine closed the connection".to_owned())?;
        let mut kept = vec![];
        let done = tokio::time::timeout(wait, async {
            while let Some(Ok(message)) = ws.next().await {
                let Message::Text(text) = message else {
                    continue;
                };
                let Ok(v) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                if let Some(last) = heard(&v) {
                    kept.push(v);
                    if last {
                        return true;
                    }
                }
            }
            false
        })
        .await;
        let _ = ws.close(None).await;
        match done {
            Ok(true) => Ok(kept),
            _ => Err("the machine did not answer".to_owned()),
        }
    })
}

/// Asks the machine one thing over its socket, as Limrun's console does: its
/// answer, or why there was none.
fn ask(reach: &Reach, kind: &str, params: Value) -> Result<Value, String> {
    ask_within(reach, kind, params, Duration::from_secs(10))
}

/// Asks, waiting at most `wait` for the socket and again for the answer.
fn ask_within(
    reach: &Reach,
    kind: &str,
    mut params: Value,
    wait: Duration,
) -> Result<Value, String> {
    let id = format!("limtui-{kind}");
    params["type"] = json!(kind);
    params["id"] = json!(id);
    let result = format!("{kind}Result");
    let answer = talk(reach, &params, wait, |v| {
        (v["id"] == id.as_str() || v["type"] == result.as_str()).then_some(true)
    })?
    .pop()
    .unwrap_or_default();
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

/// What the device says of itself: its model, its screen, its system.
pub fn device_info(reach: &Reach) -> Result<Value, String> {
    let answer = ask(reach, "deviceInfo", json!({}))?;
    Ok(answer.get("payload").cloned().unwrap_or(answer))
}

/// Runs a shell command on an Android: what it printed.
pub fn shell(reach: &Reach, command: &str) -> Result<String, String> {
    let answer = ask(reach, "adbShell", json!({ "command": command }))?;
    let answer = answer.get("payload").unwrap_or(&answer);
    let text = |key: &str| {
        String::from_utf8_lossy(&unbase64(answer[key].as_str().unwrap_or(""))).into_owned()
    };
    match answer["exitCode"].as_i64() {
        Some(0) | None => Ok(text("stdout")),
        Some(code) => Err(reach.scrub(&format!("it exited {code}: {}", text("stderr").trim()))),
    }
}

/// Runs `simctl` on an iPhone's machine, as `lim ios simctl` does: what it
/// printed. Its output comes in pieces, the last with its exit code.
pub fn simctl(reach: &Reach, args: &[&str], stdin: Option<&str>) -> Result<String, String> {
    let id = "limtui-simctl";
    let mut request = json!({ "type": "simctl", "id": id, "args": args });
    if let Some(stdin) = stdin {
        request["stdin"] = json!(base64(stdin.as_bytes()));
    }
    let heard = talk(reach, &request, Duration::from_secs(15), |v| {
        (v["id"] == id).then(|| v.get("exitCode").is_some() || !v["error"].is_null())
    })?;
    let (mut out, mut err) = (vec![], vec![]);
    for v in &heard {
        out.extend(unbase64(v["stdout"].as_str().unwrap_or("")));
        err.extend(unbase64(v["stderr"].as_str().unwrap_or("")));
    }
    let last = heard.last().cloned().unwrap_or_default();
    if let Some(why) = last["error"].as_str() {
        return Err(reach.scrub(why));
    }
    match last["exitCode"].as_i64() {
        Some(0) => Ok(String::from_utf8_lossy(&out).into_owned()),
        code => Err(reach.scrub(&format!(
            "simctl exited {}: {}",
            code.unwrap_or(-1),
            String::from_utf8_lossy(&err).trim()
        ))),
    }
}

/// The name of the event a reader is told each time its stream opens.
const OPENED: &str = "limtui:opened";

/// Reads server-sent events from `path` till `stop`, opening it again when
/// it drops, as `lim` keeps following. `each` is told OPENED each time it
/// opens. Only a stream that will not open ends it, with why.
fn follow(
    reach: &Reach,
    path: &str,
    stop: &AtomicBool,
    mut each: impl FnMut(&str, &str),
) -> Result<(), String> {
    // Seconds before it is opened again: longer each time nothing came.
    let mut wait = 1;
    while !stop.load(Relaxed) {
        let answer = match reached(&reach.at(path), reach) {
            Ok(answer) => answer,
            // Refused, or no such stream: it will not open.
            Err(why) if why.lasts() => return Err(why.to_string()),
            // No network for a moment, say: asked again.
            Err(_) => {
                pause(stop, wait);
                wait = (wait * 2).min(16);
                continue;
            }
        };
        each(OPENED, "");
        let reader = BufReader::new(answer.into_body().into_reader());
        // A stream that drops, or is quiet past the client's wait, is
        // opened again.
        let mut heard = false;
        let _ = read_sse(reader, stop, |event, _, data| {
            heard = true;
            each(event, data)
        });
        wait = if heard { 1 } else { (wait * 2).min(16) };
        pause(stop, wait);
    }
    Ok(())
}

/// Waits some seconds, or till `stop`.
fn pause(stop: &AtomicBool, seconds: u64) {
    for _ in 0..seconds * 10 {
        if stop.load(Relaxed) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The milliseconds since 1970.
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// How old a sample replayed may be and still be shown, as `lim` shows.
const CURRENT_MS: i64 = 5000;

/// The running apps' numbers, each sample as its JSON, till `stop`. The
/// history replayed first is left out, but for what is current.
pub fn performance(
    reach: &Reach,
    stop: &AtomicBool,
    each: &mut dyn FnMut(&str),
) -> Result<(), String> {
    let mut replayed = false;
    follow(
        reach,
        "/session/performance/events",
        stop,
        |event, data| match event {
            OPENED => replayed = false,
            "replayed" => replayed = true,
            _ => {
                let ts = serde_json::from_str::<Value>(data)
                    .ok()
                    .and_then(|v| v["ts"].as_i64());
                if replayed || ts.is_some_and(|ts| now_ms() - ts <= CURRENT_MS) {
                    each(data);
                }
            }
        },
    )
}

/// The iPhone's log, a line at a time, till `stop`: subscribed to over its
/// control socket, and again should the socket drop.
pub fn syslog(reach: &Reach, stop: &AtomicBool, each: &mut dyn FnMut(&str)) -> Result<(), String> {
    let id = "limtui-syslog";
    runtime()?.block_on(async {
        while !stop.load(Relaxed) {
            let mut ws = connect(reach, Duration::from_secs(10)).await?;
            ws.send(Message::text(
                json!({ "type": "streamSyslog", "id": id }).to_string(),
            ))
            .await
            .map_err(|_| "the machine closed the connection".to_owned())?;
            loop {
                if stop.load(Relaxed) {
                    let end = json!({ "type": "streamSyslogTerminate", "id": id });
                    let _ = ws.send(Message::text(end.to_string())).await;
                    let _ = ws.close(None).await;
                    return Ok(());
                }
                let message = match tokio::time::timeout(Duration::from_secs(1), ws.next()).await {
                    Err(_) => continue,
                    Ok(Some(Ok(message))) => message,
                    // Dropped: subscribed to again.
                    Ok(_) => break,
                };
                let Message::Text(text) = message else {
                    continue;
                };
                let Ok(v) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                if v["id"] != id {
                    continue;
                }
                if let Some(why) = v["error"].as_str() {
                    return Err(reach.scrub(why));
                }
                for line in v["lines"].as_array().into_iter().flatten() {
                    if let Some(line) = line.as_str() {
                        each(line);
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        Ok(())
    })
}

/// A logcat line's time, `12-19 19:57:28.944`, as `logcat -T` takes it.
fn stamp_of(line: &str) -> Option<&str> {
    let stamp = line.get(..18)?;
    let shape = stamp.bytes().enumerate().all(|(i, b)| match i {
        2 => b == b'-',
        5 => b == b' ',
        8 | 11 => b == b':',
        14 => b == b'.',
        _ => b.is_ascii_digit(),
    });
    shape.then_some(stamp)
}

/// An Android's log, a line at a time, till `stop`: its newest `tail`
/// lines, then each as it comes. A logcat run that ends is run again from
/// the newest line's time, each line told once.
pub fn logcat(
    reach: &Reach,
    tail: usize,
    stop: &AtomicBool,
    cursor: &mut Cursor,
    told_run: &mut dyn FnMut(Option<&str>),
    each: &mut dyn FnMut(&str),
) -> Result<(), String> {
    // Where the last run got to, should this be a run again after one ended.
    let (mut since, mut at_since) = std::mem::take(cursor);
    while !stop.load(Relaxed) {
        let from = since.clone().unwrap_or_else(|| tail.to_string());
        let run = post(reach, "/logcat", &json!({ "args": ["-T", from] }))?;
        let run = run["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("the machine started no logcat")?
            .to_owned();
        told_run(Some(&run));
        let failed = get(
            &reach.at(&format!("/logcat/{}/events", escape(&run))),
            reach,
        )
        .and_then(|answer| {
            let mut failed = None;
            let reader = BufReader::new(answer.into_body().into_reader());
            let _ = read_sse(reader, stop, |_, _, data| {
                let Ok(v) = serde_json::from_str::<Value>(data) else {
                    return;
                };
                for line in v["lines"].as_array().into_iter().flatten() {
                    let Some(line) = line.as_str() else { continue };
                    match stamp_of(line) {
                        Some(stamp) if since.as_deref() == Some(stamp) => {
                            if at_since.iter().any(|l| l == line) {
                                continue;
                            }
                            at_since.push(line.to_owned());
                        }
                        Some(stamp) => {
                            since = Some(stamp.to_owned());
                            at_since = vec![line.to_owned()];
                        }
                        None => {}
                    }
                    each(line);
                }
                if let Some(why) = v["error"].as_str() {
                    failed = Some(why.to_owned());
                }
            });
            failed.map_or(Ok(()), Err)
        });
        *cursor = (since.clone(), at_since.clone());
        // Its run ends with it, as `lim` ends it.
        told_run(None);
        delete(reach, &format!("/logcat/{}", escape(&run)));
        failed.map_err(|why| reach.scrub(&why))?;
        if !stop.load(Relaxed) {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    Ok(())
}

/// Where an Android's log got to: the newest line's time, and the lines
/// at that time, told already.
pub type Cursor = (Option<String>, Vec<String>);

/// Ends a logcat run on the machine, at once: its reader may wait on a
/// quiet log, and the view does not.
pub fn end_logcat(reach: &Reach, run: &str) {
    delete(reach, &format!("/logcat/{}", escape(run)));
}

/// The app a capture already runs for, in the machine's refusal.
fn already_for(why: &str) -> Option<String> {
    let rest = why.split("already active for ").nth(1)?;
    let app = rest.split_whitespace().next()?;
    Some(app.trim_end_matches(['.', ',', ';', ':']).to_owned())
}

/// Starts an Android app's log capture, as `lim android app-log --follow`
/// does: one runs at a time. `ours`: the app of the one limtui started, if
/// one runs. One for another app is stopped first; one for this app is
/// joined. `captured` is told the app of the capture limtui has from then
/// on, or none where it joined one not its own.
fn capture(
    reach: &Reach,
    app: &str,
    mut ours: Option<&str>,
    captured: &mut dyn FnMut(Option<&str>),
) -> Result<(), String> {
    for _ in 0..2 {
        let why = match ask(reach, "startAppLogCapture", json!({ "bundleId": app })) {
            Ok(_) => {
                captured(Some(app));
                return Ok(());
            }
            Err(why) => why,
        };
        match already_for(&why) {
            // Ours: this reader's now. Another's: read, never stopped.
            Some(active) if active == app => {
                captured((ours == Some(app)).then_some(app));
                return Ok(());
            }
            Some(active) if ours == Some(active.as_str()) => {
                let _ = ask(reach, "stopAppLogCapture", json!({}));
                ours = None;
                captured(None);
            }
            Some(active) => {
                return Err(format!(
                    "{active}'s log is captured, and one app's is at a time"
                ));
            }
            None => return Err(why),
        }
    }
    Err("the app's log capture would not start".into())
}

/// Stops the app log capture that runs: limtui's, as only the view that
/// started one asks.
pub fn stop_capture(reach: &Reach) {
    let _ = ask_within(reach, "stopAppLogCapture", json!({}), STOPPING);
}

/// An app's output, a line at a time, till `stop`: an iPhone's or a Mac's
/// as the machine serves it; an Android's from a capture of its log, as
/// `lim` reads it, each line once though the capture replays.
pub fn app_log(
    reach: &Reach,
    app: &str,
    ours: Option<&str>,
    captured: &mut dyn FnMut(Option<&str>),
    stop: &AtomicBool,
    each: &mut dyn FnMut(&str),
) -> Result<(), String> {
    if reach.kind != Some(Kind::Android) {
        let path = format!("/app-logs/stream?bundleId={}", escape(app));
        return follow(reach, &path, stop, |event, data| {
            if event != OPENED {
                each(data);
            }
        });
    }
    capture(reach, app, ours, captured)?;
    let (mut newest, mut at_newest) = (0, Vec::<String>::new());
    let read = follow(reach, "/session/applogs/events", stop, |event, data| {
        if event == OPENED || event == "replayed" {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(data) else {
            return;
        };
        let (ts, Some(line)) = (v["ts"].as_i64().unwrap_or(0), v["line"].as_str()) else {
            return;
        };
        // What the capture held of another app before it was this one's.
        if v["bundleId"].as_str().is_some_and(|b| b != app) {
            return;
        }
        if ts < newest || (ts == newest && at_newest.iter().any(|l| l == line)) {
            return;
        }
        if ts > newest {
            (newest, at_newest) = (ts, vec![]);
        }
        at_newest.push(line.to_owned());
        each(line);
    });
    // The view stops the capture, if it is still its.
    read
}

/// The machine's record, as Limrun's account API keeps it, asked with the
/// machine's own token. None once Limrun no longer knows it; a refused
/// token, which may pass, is an error.
pub fn instance(reach: &Reach, kind: &str, id: &str) -> Result<Option<Value>, String> {
    let url = format!("{}/v1/{kind}_instances/{}", account(), escape(id));
    let mut answer = agent()
        .get(&url)
        .header("Authorization", &reach.bearer())
        .call()
        .map_err(|e| reach.scrub(&e.to_string()))?;
    match answer.status().as_u16() {
        200 => {}
        404 => return Ok(None),
        403 | 401 => return Err("Limrun refused the machine's token".into()),
        code => return Err(format!("Limrun answered {code} for the machine")),
    }
    let text = answer
        .body_mut()
        .read_to_string()
        .map_err(|e| reach.scrub(&e.to_string()))?;
    let record: Value =
        serde_json::from_str(&text).map_err(|_| "Limrun's record of the machine is unclear")?;
    Ok(Some(record.get("instance").cloned().unwrap_or(record)))
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(BASE64[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn unbase64(text: &str) -> Vec<u8> {
    let (mut out, mut n, mut bits) = (vec![], 0u32, 0);
    for b in text.bytes() {
        let Some(v) = BASE64.iter().position(|c| *c == b) else {
            continue;
        };
        n = (n << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
            n &= (1 << bits) - 1;
        }
    }
    out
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
    fn a_stray_byte_or_a_missing_last_line_loses_no_event() {
        let text = b"data: a\xff b\r\n\r\ndata: last";
        let mut seen = vec![];
        read_sse(&text[..], &AtomicBool::new(false), |_, _, d| {
            seen.push(d.to_owned())
        })
        .unwrap();
        assert_eq!(seen, ["a\u{fffd} b", "last"]);
    }

    #[test]
    fn a_stream_that_will_not_open_is_told_from_one_that_may() {
        let path = |p: &str| p.to_owned();
        assert!(NoAnswer::Refused.lasts());
        assert!(NoAnswer::Answered(404, path("/logcat/x/events")).lasts());
        assert!(!NoAnswer::Answered(502, path("/session/applogs/events")).lasts());
        assert!(!NoAnswer::Unreached("io: connection reset".into()).lasts());
        // Said as it was before it had a type.
        assert_eq!(
            NoAnswer::Refused.to_string(),
            "the machine refused the token lim has for it"
        );
        assert_eq!(
            NoAnswer::Answered(404, path("/logcat/x/events")).to_string(),
            "the machine answered 404 for /logcat/x/events"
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
        assert_eq!(reach.at("/p"), "https://x/v1/i/p");
        assert_eq!(reach.control(), "wss://x/s?token=se%2Fcret");
        assert_eq!(reach.scrub(&reach.control()), "wss://x/s?token=…");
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

    #[test]
    fn each_machine_has_its_control_socket_where_the_sdk_opens_it() {
        let of = |id: &str| {
            Reach::from_record(&json!({"metadata": {"id": id}, "status": {
                "apiUrl": "https://m/v1/x/api", "endpointWebSocketUrl": "wss://m/s?a=1", "token": "t"}}))
            .unwrap()
            .control()
        };
        assert_eq!(of("ios_euca_1"), "wss://m/v1/x/api/signaling?token=t");
        assert_eq!(of("android_euca_1"), "wss://m/v1/x/api/ws?token=t");
        assert_eq!(of("macos_euca_1"), "wss://m/s?a=1&token=t");
    }

    #[test]
    fn base64_goes_both_ways() {
        for text in ["", "a", "ab", "abc", "limtui probe", "çay ☕"] {
            assert_eq!(unbase64(&base64(text.as_bytes())), text.as_bytes());
        }
        assert_eq!(base64(b"limtui probes"), "bGltdHVpIHByb2Jlcw==");
    }

    #[test]
    fn logcat_lines_give_their_time() {
        let line = "12-19 19:57:28.944    53  1280 E android.system.suspend: Error";
        assert_eq!(stamp_of(line), Some("12-19 19:57:28.944"));
        assert_eq!(stamp_of("--------- beginning of main"), None);
        assert_eq!(stamp_of("12-19"), None);
    }

    #[test]
    fn a_capture_already_running_names_its_app() {
        assert_eq!(
            already_for("an app log capture is already active for com.a.b.").as_deref(),
            Some("com.a.b")
        );
        assert_eq!(already_for("no such app"), None);
    }
}
