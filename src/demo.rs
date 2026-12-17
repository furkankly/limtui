//! A pretend phone on this computer: the same WebRTC, encoder and control
//! channel, and no machine to pay for.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use libwebrtc::peer_connection::{AnswerOptions, PeerConnection};
use libwebrtc::peer_connection_factory::native::PeerConnectionFactoryExt;
use libwebrtc::peer_connection_factory::{PeerConnectionFactory, RtcConfiguration};
use libwebrtc::session_description::SessionDescription;
use libwebrtc::video_frame::{I420Buffer, VideoFrame, VideoRotation};
use libwebrtc::video_source::{VideoResolution, native::NativeVideoSource};
use tokio::sync::mpsc::UnboundedSender;

use crate::peer::{control_channel, text};
use crate::screen::Probe;

const SIZE: (u32, u32) = (1206, 2622);
/// A frame says its number in a row of black and white squares at the top.
const BITS: usize = 12;

pub struct Clock {
    sent: Mutex<Vec<Option<Instant>>>,
    pub total_us: AtomicU64,
    pub count: AtomicU64,
}

impl Clock {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            sent: Mutex::new(vec![None; 1 << BITS]),
            total_us: AtomicU64::new(0),
            count: AtomicU64::new(0),
        })
    }

    /// Reads the number off a shown frame: how long ago was it made?
    pub fn probe(self: &Arc<Self>) -> Probe {
        let clock = self.clone();
        Box::new(move |pixels, w, h| {
            let number = (0..BITS).fold(0, |n, bit| {
                let x = (2 * bit + 1) * w / (2 * BITS);
                let white = pixels[(h / 40 * w + x) * 4 + 1] > 128;
                n << 1 | usize::from(white)
            });
            if let Some(sent) = clock.sent.lock().unwrap()[number] {
                let us = sent.elapsed().as_micros() as u64;
                clock.total_us.fetch_add(us, Relaxed);
                clock.count.fetch_add(1, Relaxed);
            }
        })
    }
}

pub struct Device {
    pub pc: PeerConnection,
}

impl Device {
    pub fn new(
        factory: &PeerConnectionFactory,
        clock: Arc<Clock>,
        candidates: UnboundedSender<libwebrtc::ice_candidate::IceCandidate>,
        received: UnboundedSender<Vec<u8>>,
    ) -> Result<Self, String> {
        let pc = factory
            .create_peer_connection(RtcConfiguration::default())
            .map_err(text)?;
        pc.on_ice_candidate(Some(Box::new(move |c| {
            let _ = candidates.send(c);
        })));
        let control = pc
            .create_data_channel("control", control_channel())
            .map_err(text)?;
        control.on_message(Some(Box::new(move |m| {
            let _ = received.send(m.data.to_vec());
        })));
        let (width, height) = SIZE;
        let source = NativeVideoSource::new(VideoResolution { width, height }, true);
        let track = factory.create_video_track("screen", source.clone());
        pc.add_track(track.into(), &["screen"]).map_err(text)?;
        std::thread::spawn(move || film(&source, &clock));
        // Dropping the channel would close it.
        std::mem::forget(control);
        Ok(Self { pc })
    }

    pub async fn answer(&self, offer: SessionDescription) -> Result<SessionDescription, String> {
        self.pc.set_remote_description(offer).await.map_err(text)?;
        let answer = self
            .pc
            .create_answer(AnswerOptions::default())
            .await
            .map_err(text)?;
        self.pc
            .set_local_description(answer.clone())
            .await
            .map_err(text)?;
        Ok(answer)
    }
}

/// 60 frames a second: a red upper half, a blue lower one, a moving bar.
fn film(source: &NativeVideoSource, clock: &Clock) {
    let (w, h) = (SIZE.0 as usize, SIZE.1 as usize);
    let start = Instant::now();
    let mut number = 0u64;
    loop {
        let due = start + Duration::from_micros(number * 1_000_000 / 60);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let mut buffer = I420Buffer::new(SIZE.0, SIZE.1);
        let (sy, su, sv) = buffer.strides();
        let (sy, su, sv) = (sy as usize, su as usize, sv as usize);
        let (y, u, v) = buffer.data_mut();
        let bar = (number as usize * 12) % h;
        for row in 0..h {
            let line = &mut y[row * sy..row * sy + w];
            if row < h / 20 {
                for (x, luma) in line.iter_mut().enumerate() {
                    let bit = BITS - 1 - x * BITS / w;
                    *luma = if number >> bit & 1 == 1 { 235 } else { 16 };
                }
            } else {
                let lit = row.abs_diff(bar) < 40;
                line.fill(match (lit, row < h / 2) {
                    (true, _) => 235,
                    (false, true) => 81,
                    (false, false) => 41,
                });
            }
        }
        for row in 0..h.div_ceil(2) {
            let full = row * 2;
            let grey = full < h / 20 || full.abs_diff(bar) < 40;
            let (cu, cv) = match (grey, full < h / 2) {
                (true, _) => (128, 128),
                (false, true) => (90, 240),
                (false, false) => (240, 110),
            };
            u[row * su..(row + 1) * su].fill(cu);
            v[row * sv..(row + 1) * sv].fill(cv);
        }
        clock.sent.lock().unwrap()[number as usize % (1 << BITS)] = Some(Instant::now());
        source.capture_frame(&VideoFrame::new(VideoRotation::VideoRotation0, buffer));
        number += 1;
    }
}
