//! The receiving end of one device: a video track in, a control channel out.

use futures_util::StreamExt;
use libwebrtc::MediaType;
use libwebrtc::data_channel::{DataChannel, DataChannelInit, DataChannelState};
use libwebrtc::ice_candidate::IceCandidate;
use libwebrtc::media_stream_track::MediaStreamTrack;
use libwebrtc::peer_connection::{OfferOptions, PeerConnection, PeerConnectionState};
use libwebrtc::peer_connection_factory::{PeerConnectionFactory, RtcConfiguration};
use libwebrtc::rtp_transceiver::{RtpTransceiverDirection, RtpTransceiverInit};
use libwebrtc::session_description::SessionDescription;
use libwebrtc::video_stream::native::NativeVideoStream;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::watch;

use crate::screen::Screen;

pub enum Event {
    Candidate(IceCandidate),
    State(PeerConnectionState),
    Control(DataChannelState),
    /// What the machine sends on the control channel.
    Said(Vec<u8>),
}

pub struct Viewer {
    pub pc: PeerConnection,
    pub control: DataChannel,
    /// Dropped with the viewer, which ends the thread drawing its video:
    /// closing the connection does not end the track's stream, and a thread
    /// waiting on it would wait for ever.
    _drawn: watch::Sender<()>,
    /// A frame came on this connection's own video: a picture shown before
    /// it is the last connection's, drawn again.
    framed: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for Viewer {
    /// However the connection ends: the thread drawing its video ends with it.
    fn drop(&mut self) {
        self.control.close();
        self.pc.close();
    }
}

impl Viewer {
    pub fn new(
        factory: &PeerConnectionFactory,
        config: RtcConfiguration,
        screen: &Screen,
        events: &UnboundedSender<Event>,
    ) -> Result<Self, String> {
        let pc = factory.create_peer_connection(config).map_err(text)?;

        let tx = events.clone();
        pc.on_ice_candidate(Some(Box::new(move |c| {
            let _ = tx.send(Event::Candidate(c));
        })));
        let tx = events.clone();
        pc.on_connection_state_change(Some(Box::new(move |s| {
            let _ = tx.send(Event::State(s));
        })));

        let runtime = tokio::runtime::Handle::current();
        let screen = screen.clone();
        let (drawn, ended) = watch::channel(());
        let framed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let got = framed.clone();
        pc.on_track(Some(Box::new(move |event| {
            let MediaStreamTrack::Video(track) = event.track else {
                return;
            };
            let (runtime, screen, mut ended) = (runtime.clone(), screen.clone(), ended.clone());
            let got = got.clone();
            // Drawing waits for the terminal, so it gets a thread. The stream
            // keeps one frame, the newest: a slow terminal skips, never lags.
            std::thread::spawn(move || {
                let mut frames = NativeVideoStream::new(track);
                loop {
                    let frame = runtime.block_on(async {
                        tokio::select! {
                            frame = frames.next() => frame,
                            // Nothing is ever sent: this is the viewer's end.
                            _ = ended.changed() => None,
                        }
                    });
                    let Some(frame) = frame else { break };
                    got.store(true, std::sync::atomic::Ordering::Release);
                    screen.show(&frame);
                }
            });
        })));

        // The machine's sound, first as Limrun's own viewer asks for it. It
        // plays once the console turns it on.
        pc.add_transceiver_for_media(
            MediaType::Audio,
            RtpTransceiverInit {
                direction: RtpTransceiverDirection::RecvOnly,
                stream_ids: vec![],
                send_encodings: vec![],
            },
        )
        .map_err(text)?;
        let video = pc
            .add_transceiver_for_media(
                MediaType::Video,
                RtpTransceiverInit {
                    direction: RtpTransceiverDirection::RecvOnly,
                    stream_ids: vec![],
                    send_encodings: vec![],
                },
            )
            .map_err(text)?;
        // What Limrun's machines encode in hardware, best first.
        let mut codecs = factory
            .get_rtp_receiver_capabilities(MediaType::Video)
            .codecs;
        codecs.sort_by_key(|c| match c.mime_type.to_ascii_lowercase().as_str() {
            "video/h265" => 0,
            "video/h264" => 1,
            _ => 2,
        });
        video.set_codec_preferences(codecs).map_err(text)?;

        let control = pc
            .create_data_channel("control", control_channel())
            .map_err(text)?;
        let tx = events.clone();
        control.on_state_change(Some(Box::new(move |s| {
            let _ = tx.send(Event::Control(s));
        })));
        let tx = events.clone();
        control.on_message(Some(Box::new(move |m| {
            let _ = tx.send(Event::Said(m.data.to_vec()));
        })));
        Ok(Self {
            pc,
            control,
            _drawn: drawn,
            framed,
        })
    }

    /// Whether a frame has come on this connection's video.
    pub fn framed(&self) -> bool {
        self.framed.load(std::sync::atomic::Ordering::Acquire)
    }

    pub async fn offer(&self) -> Result<SessionDescription, String> {
        // Unset, so that the transceiver's own direction holds.
        let options = OfferOptions {
            ice_restart: false,
            offer_to_receive_audio: None,
            offer_to_receive_video: None,
        };
        let offer = self.pc.create_offer(options).await.map_err(text)?;
        self.pc
            .set_local_description(offer.clone())
            .await
            .map_err(text)?;
        Ok(offer)
    }
}

/// Both ends open it by number, with nothing to announce it.
pub fn control_channel() -> DataChannelInit {
    DataChannelInit {
        ordered: true,
        negotiated: true,
        id: 1,
        ..Default::default()
    }
}

pub fn text(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}

/// How the stream is doing, in totals since it began: told as each second's
/// change, as Limrun's console says it.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Totals {
    /// The time it was read, in seconds.
    pub at: f64,
    /// Seconds there and back, as last measured.
    pub round_trip: Option<f64>,
    pub video_bytes: u64,
    pub freezes: u32,
    pub dropped: u32,
    /// Seconds frames waited to be shown, all told, and how many.
    pub waited: f64,
    pub emitted: u64,
    pub audio_bytes: u64,
    /// Sound's energy and its length in seconds, all told.
    pub energy: f64,
    pub heard: f64,
}

impl Totals {
    pub fn of(report: &[libwebrtc::stats::RtcStats], at: f64) -> Self {
        use libwebrtc::stats::{IceCandidatePairState, RtcStats};
        let mut totals = Self {
            at,
            ..Self::default()
        };
        for stats in report {
            match stats {
                RtcStats::CandidatePair(c) => {
                    let pair = &c.candidate_pair;
                    // Measured once it was answered: on one computer, 0.
                    if pair.nominated
                        && pair.state == Some(IceCandidatePairState::Succeeded)
                        && pair.responses_received > 0
                    {
                        totals.round_trip = Some(pair.current_round_trip_time);
                    }
                }
                RtcStats::InboundRtp(i) if i.stream.kind == "video" => {
                    let s = &i.inbound;
                    totals.video_bytes += s.bytes_received;
                    totals.freezes += s.freeze_count;
                    totals.dropped += s.frames_dropped;
                    totals.waited += s.jitter_buffer_delay;
                    totals.emitted += s.jitter_buffer_emitted_count;
                }
                RtcStats::InboundRtp(i) if i.stream.kind == "audio" => {
                    let s = &i.inbound;
                    totals.audio_bytes += s.bytes_received;
                    totals.energy += s.total_audio_energy;
                    totals.heard += s.total_samples_duration;
                }
                _ => {}
            }
        }
        totals
    }

    /// The change since `before`, as the console is told it.
    pub fn since(&self, before: &Self) -> serde_json::Value {
        let seconds = (self.at - before.at).max(0.001);
        let kbps = |now: u64, then: u64| now.saturating_sub(then) as f64 * 8.0 / 1000.0 / seconds;
        let emitted = self.emitted.saturating_sub(before.emitted);
        let heard = self.heard - before.heard;
        serde_json::json!({
            "round_trip_ms": self.round_trip.map(|s| s * 1000.0),
            "kbps": kbps(self.video_bytes, before.video_bytes),
            "buffer_ms": (emitted > 0).then(|| (self.waited - before.waited) / emitted as f64 * 1000.0),
            "freezes": self.freezes,
            "dropped": self.dropped.saturating_sub(before.dropped),
            "audio_kbps": kbps(self.audio_bytes, before.audio_bytes),
            // As loud as a full scale sine is 0.7; quiet below 0.001.
            "audio_level": (heard > 0.0).then(|| ((self.energy - before.energy) / heard).max(0.0).sqrt()),
        })
    }
}

/// Reads how `pc`'s stream is doing, and what changed since `before`.
pub async fn measured(
    pc: &PeerConnection,
    before: &mut Totals,
    at: f64,
) -> Option<serde_json::Value> {
    let report = pc.get_stats().await.ok()?;
    let now = Totals::of(&report, at);
    let told = (before.at > 0.0).then(|| now.since(before));
    *before = now;
    told
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seconds_change_is_told_as_limruns_console_says_it() {
        let before = Totals {
            at: 10.0,
            video_bytes: 1_000_000,
            waited: 2.0,
            emitted: 100,
            dropped: 3,
            audio_bytes: 10_000,
            energy: 1.0,
            heard: 5.0,
            ..Totals::default()
        };
        let now = Totals {
            at: 12.0,
            round_trip: Some(0.042),
            video_bytes: 1_500_000,
            freezes: 1,
            dropped: 5,
            waited: 3.2,
            emitted: 160,
            audio_bytes: 14_000,
            energy: 1.5,
            heard: 7.0,
        };
        let told = now.since(&before);
        assert!((told["round_trip_ms"].as_f64().unwrap() - 42.0).abs() < 1e-9);
        // 500 kB in 2 s.
        assert!((told["kbps"].as_f64().unwrap() - 2000.0).abs() < 1e-9);
        // 1.2 s over 60 frames.
        assert!((told["buffer_ms"].as_f64().unwrap() - 20.0).abs() < 1e-9);
        assert_eq!(
            (told["freezes"].as_u64(), told["dropped"].as_u64()),
            (Some(1), Some(2))
        );
        assert!((told["audio_kbps"].as_f64().unwrap() - 16.0).abs() < 1e-9);
        // 0.5 of energy over 2 s.
        assert!((told["audio_level"].as_f64().unwrap() - 0.5).abs() < 1e-9);
        // With nothing new, no buffer delay and no level, never a division by 0.
        let still = now.since(&Totals { at: 11.0, ..now });
        assert!(still["buffer_ms"].is_null() && still["audio_level"].is_null());
        assert_eq!(still["kbps"], 0.0);
    }
}
