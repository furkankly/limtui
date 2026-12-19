//! The receiving end of one device: a video track in, a control channel out.

use std::sync::Arc;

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
}

impl Viewer {
    pub fn new(
        factory: &PeerConnectionFactory,
        config: RtcConfiguration,
        screen: &Arc<Screen>,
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
        pc.on_track(Some(Box::new(move |event| {
            let MediaStreamTrack::Video(track) = event.track else {
                return;
            };
            let (runtime, screen) = (runtime.clone(), screen.clone());
            // Drawing waits for the terminal, so it gets a thread. The stream
            // keeps one frame, the newest: a slow terminal skips, never lags.
            std::thread::spawn(move || {
                let mut frames = NativeVideoStream::new(track);
                while let Some(frame) = runtime.block_on(frames.next()) {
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
        Ok(Self { pc, control })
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
