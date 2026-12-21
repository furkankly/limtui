//! Limrun's signalling: a WebSocket to the machine that trades the offer, the
//! answer and the addresses. The video and the input do not go through it;
//! the console's asks do, and what the machine says of its own, such as its
//! clipboard.

use std::time::Duration;

use futures_util::{FutureExt, SinkExt, StreamExt};
use libwebrtc::data_channel::DataChannelState;
use libwebrtc::ice_candidate::IceCandidate;
use libwebrtc::peer_connection::PeerConnectionState;
use libwebrtc::peer_connection_factory::native::PeerConnectionFactoryExt;
use libwebrtc::peer_connection_factory::{
    IceServer, IceTransportsType, PeerConnectionFactory, RtcConfiguration,
};
use libwebrtc::session_description::{SdpType, SessionDescription};
use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio_tungstenite::tungstenite::Message;

use crate::peer::{Event, Viewer, text};
use crate::screen::Screen;

const CONNECT: Duration = Duration::from_secs(20);
/// How long a connection may go, from its start, without a picture.
const FIRST_PICTURE: Duration = Duration::from_secs(40);

/// What a connection hears for the console: the machine's own messages,
/// and what the connection itself finds.
#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    /// A message of the machine's, as it sent it.
    Machine(Value),
    /// Whether asks reach the machine now.
    Asking(bool),
    /// Whether the machine sends its sound.
    Sound(bool),
    /// What the console is to say.
    Said(String),
    /// How the stream did over the last second: `peer::Totals::since`.
    How(Value),
}

/// Whether an answer takes sound: an audio part it did not turn down (port
/// 0). Limrun's iPhones and Androids do; its Windows machines answer with
/// video alone.
pub fn sends_sound(answer: &str) -> bool {
    answer
        .lines()
        .any(|l| l.starts_with("m=audio ") && !l.starts_with("m=audio 0 "))
}

/// Why a connection ended, and whether it had played, that is shown a
/// picture: one that did may be made again.
#[derive(Debug)]
pub struct Ended {
    pub why: String,
    pub played: bool,
}

/// Runs until the person quits (`input` ends) or the device goes away.
/// `asks` go to the machine as they are; `heard` is what it says besides the
/// connection's own; `pictures` is woken when a picture is shown.
#[allow(clippy::too_many_arguments)]
pub async fn run(
    url: &str,
    token: &str,
    screen: &Screen,
    pictures: &Notify,
    input: &mut UnboundedReceiver<Vec<u8>>,
    asks: &mut UnboundedReceiver<Value>,
    heard: &(dyn Fn(Heard) + Sync),
    log: impl Fn(String),
) -> Result<(), Ended> {
    // A picture of a connection before is not this one's.
    let _ = pictures.notified().now_or_never();
    let (mut open, mut played) = (false, false);
    let result = connected(
        url,
        token,
        screen,
        (pictures, &mut played),
        input,
        asks,
        heard,
        &log,
        &mut open,
    )
    .await;
    result.map_err(|why| Ended { why, played })
}

#[allow(clippy::too_many_arguments)]
async fn connected(
    url: &str,
    token: &str,
    screen: &Screen,
    (pictures, shown): (&Notify, &mut bool),
    input: &mut UnboundedReceiver<Vec<u8>>,
    asks: &mut UnboundedReceiver<Value>,
    heard: &(dyn Fn(Heard) + Sync),
    log: &impl Fn(String),
    open: &mut bool,
) -> Result<(), String> {
    crate::api::tls();
    let mark = if url.contains('?') { '&' } else { '?' };
    let url = format!("{url}{mark}token={}", escape(token));
    // The error could hold the address, and the address holds the token.
    let (ws, _) = tokio::time::timeout(CONNECT, tokio_tungstenite::connect_async(url))
        .await
        .map_err(|_| "the machine did not answer")?
        .map_err(|e| match e {
            tokio_tungstenite::tungstenite::Error::Http(r) => format!("refused: {}", r.status()),
            _ => "could not reach the machine".to_owned(),
        })?;
    let (mut out, mut messages) = ws.split();
    // What was asked while there was no connection is stale: an element tree
    // long gone, a page no longer wanted. The console asks again.
    while asks.try_recv().is_ok() {}
    heard(Heard::Asking(true));
    let session = format!("limtui-{}", std::process::id());
    let mut send = async |mut message: Value| {
        message["sessionId"] = json!(session);
        let sent = out.send(Message::text(message.to_string())).await;
        sent.map_err(|_| "the machine closed the connection".to_owned())
    };
    send(json!({ "type": "requestRtcConfiguration" })).await?;

    let factory = PeerConnectionFactory::with_zero_playout_delay();
    let (tx, mut events) = unbounded_channel();
    let mut viewer: Option<Viewer> = None;
    let (mut answered, mut signalling) = (false, true);
    // Unplugged however this ends.
    let mut speakers = Speakers(&factory, false);
    // A still screen sends nothing new until it is asked: asked till this
    // connection shows a picture.
    let mut early: Vec<IceCandidate> = vec![];
    let mut nudge = tokio::time::interval(Duration::from_millis(250));
    let mut alive = tokio::time::interval(Duration::from_secs(10));
    // How the stream is doing, each second it plays.
    let mut measure = tokio::time::interval(Duration::from_secs(1));
    let (began, mut before) = (std::time::Instant::now(), crate::peer::Totals::default());
    let deadline = tokio::time::sleep(CONNECT);
    tokio::pin!(deadline);
    let pictureless = tokio::time::sleep(FIRST_PICTURE);
    tokio::pin!(pictureless);

    loop {
        tokio::select! {
            message = messages.next(), if signalling => {
                let Some(Ok(message)) = message else {
                    // The video can go on without it, once it plays.
                    if *open {
                        signalling = false;
                        log("signalling closed".into());
                        heard(Heard::Asking(false));
                        continue;
                    }
                    return Err("the machine closed the connection".into());
                };
                let Message::Text(body) = message else { continue };
                let Ok(message) = serde_json::from_str::<Value>(&body) else { continue };
                let kind = message["type"].as_str().unwrap_or("");
                // Asked for again and again while the inspector is open.
                if !kind.ends_with("Result") {
                    log(format!("got {kind}"));
                }
                match (kind, &viewer) {
                    ("rtcConfiguration", None) => {
                        let config = configuration(&message["rtcConfiguration"]);
                        let new = Viewer::new(&factory, config, screen, &tx)?;
                        let offer = new.offer().await?;
                        // As Limrun's viewer offers: the machine's sound comes
                        // only to a viewer that offered to take it, muted till
                        // speakerAudio turns it on.
                        let offer = json!({ "type": "offer", "speakerAudio": true, "sdp": offer.to_string() });
                        send(offer).await?;
                        viewer = Some(new);
                    }
                    ("answer", Some(v)) => {
                        let sdp = message["sdp"].as_str().unwrap_or("");
                        for line in sdp.lines().filter(|l| l.starts_with("a=rtpmap")) {
                            log(line.to_owned());
                        }
                        heard(Heard::Sound(sends_sound(sdp)));
                        let answer = SessionDescription::parse(sdp, SdpType::Answer).map_err(text)?;
                        v.pc.set_remote_description(answer).await.map_err(text)?;
                        answered = true;
                        for candidate in early.drain(..) {
                            if let Err(e) = v.pc.add_ice_candidate(candidate).await {
                                log(format!("skipped an address: {}", text(e)));
                            }
                        }
                    }
                    ("candidate", Some(v)) => {
                        let candidate = IceCandidate::parse(
                            message["sdpMid"].as_str().unwrap_or("0"),
                            message["sdpMLineIndex"].as_i64().unwrap_or(0) as i32,
                            message["candidate"].as_str().unwrap_or(""),
                        );
                        match candidate {
                            // One address the connection cannot take is not the
                            // end of it, as in Limrun's viewer.
                            Ok(c) if answered => {
                                if let Err(e) = v.pc.add_ice_candidate(c).await {
                                    log(format!("skipped an address: {}", text(e)));
                                }
                            }
                            Ok(c) => early.push(c),
                            Err(_) => log("skipped an address".into()),
                        }
                    }
                    // As Limrun's viewer: only a refusal of this session's own
                    // offer, or of its configuration, ends the connection.
                    ("signalingError", _) => {
                        let why = message["error"].as_str().unwrap_or("unknown");
                        let ours = message["sessionId"].as_str() == Some(session.as_str());
                        let setup = matches!(
                            message["requestType"].as_str(),
                            Some("offer" | "requestRtcConfiguration")
                        );
                        if ours && setup {
                            return Err(format!("the machine refused: {why}"));
                        }
                        log(format!("the machine refused something else: {why}"));
                    }
                    _ => heard(Heard::Machine(message)),
                }
            }
            Some(event) = events.recv() => match event {
                Event::Candidate(c) => send(json!({
                    "type": "candidate",
                    "candidate": c.candidate(),
                    "sdpMid": c.sdp_mid(),
                    "sdpMLineIndex": c.sdp_mline_index(),
                })).await?,
                Event::State(state) => {
                    log(format!("connection {state:?}"));
                    // Before the control channel opens a failed connection is
                    // waited out, as Limrun's viewer does: the machine's first
                    // address can fail at once while the routes that work are
                    // still on their way. The deadline ends it.
                    let failed = state == PeerConnectionState::Failed && *open;
                    if failed || state == PeerConnectionState::Closed {
                        return Err("the connection to the machine was lost".into());
                    }
                }
                Event::Control(state) => {
                    log(format!("control {state:?}"));
                    // Without it nothing reaches the machine: as lost.
                    if *open && state == DataChannelState::Closed {
                        return Err("the machine closed its control channel".into());
                    }
                    *open |= state == DataChannelState::Open;
                }
                // As scrcpy's devices say their clipboard: 0, a length, the text.
                Event::Said(bytes) => match bytes.as_slice() {
                    [0, a, b, c, d, text @ ..] if u32::from_be_bytes([*a, *b, *c, *d]) as usize == text.len() => {
                        let text = String::from_utf8_lossy(text);
                        heard(Heard::Machine(json!({ "type": "clipboardChanged", "text": text })));
                    }
                    [kind, ..] => log(format!("the machine said {} bytes of kind {kind}", bytes.len())),
                    [] => {}
                },
            },
            message = input.recv() => {
                let Some(message) = message else { break };
                if let (true, Some(v)) = (*open, &viewer) {
                    let _ = v.control.send(&message, true);
                }
            }
            Some(ask) = asks.recv() => {
                // Nowhere to send it: let go, never kept for later.
                if !signalling {
                    log(format!("not asked, without signalling: {}", ask["type"]));
                    continue;
                }
                // The machine's sound plays through this computer's speakers
                // from the first time it is asked for; it is muted, not
                // unplugged, after.
                if ask["type"] == "speakerAudio" && ask["enabled"] == true && !speakers.1 {
                    factory.set_adm_recording_enabled(false);
                    factory.set_adm_playout_enabled(true);
                    speakers.1 = factory.acquire_platform_adm();
                    log(format!("speakers {}", if speakers.1 { "on" } else { "unavailable" }));
                    if !speakers.1 {
                        let text = "error: this computer's speakers could not be used";
                        heard(Heard::Said(text.into()));
                    }
                }
                send(ask).await?;
            }
            // Only a picture of this connection: the last one's, drawn again
            // for a mark or a resize, says nothing of it.
            () = pictures.notified(), if !*shown => {
                *shown = viewer.as_ref().is_some_and(Viewer::framed);
            }
            _ = nudge.tick(), if *open && !*shown => {
                send(json!({ "type": "requestFrame" })).await?;
            }
            _ = alive.tick() => { let _ = send(json!({ "type": "keepAlive" })).await; }
            _ = measure.tick(), if *open => {
                if let Some(v) = &viewer {
                    let at = began.elapsed().as_secs_f64();
                    if let Some(how) = crate::peer::measured(&v.pc, &mut before, at).await {
                        heard(Heard::How(how));
                    }
                }
            }
            () = &mut deadline, if !*open => return Err("the video did not connect".into()),
            () = &mut pictureless, if !*shown => {
                return Err("the machine sent no picture".into());
            }
        }
    }
    // The viewer, dropped, closes its connection.
    drop(viewer);
    Ok(())
}

/// This computer's speakers, while the machine's sound plays through them.
struct Speakers<'a>(&'a PeerConnectionFactory, bool);

impl Drop for Speakers<'_> {
    fn drop(&mut self) {
        if self.1 {
            self.0.release_platform_adm();
        }
    }
}

fn configuration(said: &Value) -> RtcConfiguration {
    let words = |v: &Value| match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a
            .iter()
            .filter_map(|s| s.as_str().map(str::to_owned))
            .collect(),
        _ => vec![],
    };
    let one = |v: &Value| v.as_str().unwrap_or("").to_owned();
    let mut config = RtcConfiguration::default();
    for server in said["iceServers"].as_array().into_iter().flatten() {
        config.ice_servers.push(IceServer {
            urls: words(&server["urls"]),
            username: one(&server["username"]),
            password: one(&server["credential"]),
        });
    }
    // As Limrun's client does: this computer's own addresses stay here.
    config.ice_transport_type = IceTransportsType::Relay;
    config
}

pub(crate) fn escape(token: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-._~".contains(&b);
    token
        .bytes()
        .map(|b| {
            if plain(b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::Out;

    /// A machine's signalling, as far as the offer: what limtui offered.
    async fn offered() -> Value {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/", listener.local_addr().unwrap());
        let machine = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            while let Some(Ok(Message::Text(body))) = ws.next().await {
                let message: Value = serde_json::from_str(&body).unwrap();
                match message["type"].as_str() {
                    Some("requestRtcConfiguration") => {
                        let config = json!({ "type": "rtcConfiguration", "rtcConfiguration": {} });
                        ws.send(Message::text(config.to_string())).await.unwrap();
                    }
                    Some("offer") => return message,
                    _ => {}
                }
            }
            panic!("no offer came");
        });
        let told: crate::Tell<crate::screen::Told> = std::sync::Arc::new(|_| {});
        let screen = Screen::start(None, Out::Pipe, Some(crate::Kind::Iphone), told, None).unwrap();
        let pictures = Notify::new();
        let (_input_tx, mut input) = unbounded_channel();
        let (_asks_tx, mut asks) = unbounded_channel();
        let viewing = run(
            &url,
            "t",
            &screen,
            &pictures,
            &mut input,
            &mut asks,
            &|_| {},
            |_| {},
        );
        // The machine first: once it has the offer it hangs up, and the
        // view may end in the same moment.
        tokio::select! {
            biased;
            offer = machine => offer.unwrap(),
            _ = viewing => panic!("it ended before it offered"),
        }
    }

    #[test]
    fn an_answer_says_whether_sound_comes() {
        let video = "v=0\r\nm=video 9 UDP/TLS/RTP/SAVPF 98\r\na=rtpmap:98 H264/90000\r\n";
        assert!(!sends_sound(video));
        assert!(!sends_sound(&format!(
            "{video}m=audio 0 UDP/TLS/RTP/SAVPF 0\r\n"
        )));
        assert!(sends_sound(&format!(
            "{video}m=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=rtpmap:111 opus/48000/2\r\n"
        )));
    }

    #[tokio::test]
    async fn the_offer_takes_the_machines_sound() {
        let offer = offered().await;
        // Without it Limrun's machine sends no sound, however Sound is asked.
        assert_eq!(offer["speakerAudio"], true, "{offer}");
        assert!(
            offer["sdp"].as_str().unwrap().contains("m=audio"),
            "{offer}"
        );
    }
}
