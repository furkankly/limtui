//! Limrun's signalling: a WebSocket to the machine that trades the offer, the
//! answer and the addresses. The video and the input do not go through it.

use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use libwebrtc::data_channel::DataChannelState;
use libwebrtc::ice_candidate::IceCandidate;
use libwebrtc::peer_connection::PeerConnectionState;
use libwebrtc::peer_connection_factory::{
    IceServer, IceTransportsType, PeerConnectionFactory, RtcConfiguration,
};
use libwebrtc::session_description::{SdpType, SessionDescription};
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio_tungstenite::tungstenite::Message;

use crate::peer::{Event, Viewer, text};
use crate::screen::Screen;

const CONNECT: Duration = Duration::from_secs(20);

/// Runs until the person quits (`input` ends) or the device goes away.
pub async fn run(
    url: &str,
    token: &str,
    screen: &Arc<Screen>,
    mut input: UnboundedReceiver<Vec<u8>>,
    log: impl Fn(String),
) -> Result<(), String> {
    // Nothing else picks one, and without it the first connection panics.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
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
    let session = format!("sidescreen-{}", std::process::id());
    let mut send = async |mut message: Value| {
        message["sessionId"] = json!(session);
        let sent = out.send(Message::text(message.to_string())).await;
        sent.map_err(|_| "the machine closed the connection".to_owned())
    };
    send(json!({ "type": "requestRtcConfiguration" })).await?;

    let factory = PeerConnectionFactory::with_zero_playout_delay();
    let (tx, mut events) = unbounded_channel();
    let mut viewer: Option<Viewer> = None;
    let (mut open, mut answered, mut signalling) = (false, false, true);
    let mut early: Vec<IceCandidate> = vec![];
    let mut nudge = tokio::time::interval(Duration::from_millis(250));
    let mut alive = tokio::time::interval(Duration::from_secs(10));
    let deadline = tokio::time::sleep(CONNECT);
    tokio::pin!(deadline);

    loop {
        tokio::select! {
            message = messages.next(), if signalling => {
                let Some(Ok(message)) = message else {
                    // The video can go on without it, once it plays.
                    if open { signalling = false; log("signalling closed".into()); continue; }
                    return Err("the machine closed the connection".into());
                };
                let Message::Text(body) = message else { continue };
                let Ok(message) = serde_json::from_str::<Value>(&body) else { continue };
                let kind = message["type"].as_str().unwrap_or("");
                log(format!("got {kind}"));
                match (kind, &viewer) {
                    ("rtcConfiguration", None) => {
                        let config = configuration(&message["rtcConfiguration"]);
                        let new = Viewer::new(&factory, config, screen, &tx)?;
                        let offer = new.offer().await?;
                        send(json!({ "type": "offer", "sdp": offer.to_string() })).await?;
                        viewer = Some(new);
                    }
                    ("answer", Some(v)) => {
                        let sdp = message["sdp"].as_str().unwrap_or("");
                        for line in sdp.lines().filter(|l| l.starts_with("a=rtpmap")) {
                            log(line.to_owned());
                        }
                        let answer = SessionDescription::parse(sdp, SdpType::Answer).map_err(text)?;
                        v.pc.set_remote_description(answer).await.map_err(text)?;
                        answered = true;
                        for candidate in early.drain(..) {
                            v.pc.add_ice_candidate(candidate).await.map_err(text)?;
                        }
                    }
                    ("candidate", Some(v)) => {
                        let candidate = IceCandidate::parse(
                            message["sdpMid"].as_str().unwrap_or("0"),
                            message["sdpMLineIndex"].as_i64().unwrap_or(0) as i32,
                            message["candidate"].as_str().unwrap_or(""),
                        );
                        match candidate {
                            Ok(c) if answered => v.pc.add_ice_candidate(c).await.map_err(text)?,
                            Ok(c) => early.push(c),
                            Err(_) => log("skipped an address".into()),
                        }
                    }
                    ("signalingError", _) => {
                        let why = message["error"].as_str().unwrap_or("unknown");
                        return Err(format!("the machine refused: {why}"));
                    }
                    _ => {}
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
                    if matches!(state, PeerConnectionState::Failed | PeerConnectionState::Closed) {
                        return Err("the connection to the machine was lost".into());
                    }
                }
                Event::Control(state) => {
                    log(format!("control {state:?}"));
                    open |= state == DataChannelState::Open;
                }
            },
            message = input.recv() => {
                let Some(message) = message else { break };
                if let (true, Some(v)) = (open, &viewer) {
                    let _ = v.control.send(&message, true);
                }
            }
            // A still screen sends nothing new until it is asked.
            _ = nudge.tick(), if open && screen.stats.shown.load(Relaxed) == 0 => {
                send(json!({ "type": "requestFrame" })).await?;
            }
            _ = alive.tick() => { let _ = send(json!({ "type": "keepAlive" })).await; }
            () = &mut deadline, if !open => return Err("the video did not connect".into()),
        }
    }
    if let Some(v) = viewer {
        v.pc.close();
    }
    Ok(())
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

fn escape(token: &str) -> String {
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
