//! Plays a device in this terminal, and passes it the mouse and the keys.
//!
//! SIDESCREEN_LOG names a file for what happens and a line of numbers a second.

use std::io::{Read, Write};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use libwebrtc::peer_connection_factory::{PeerConnectionFactory, RtcConfiguration};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;

use crate::control::{self, Action};
use crate::input::{self, Input};
use crate::lim::{Kind, Machine};
use crate::screen::{self, Screen};
use crate::{demo, link, peer};

type Log = Arc<Mutex<Option<std::fs::File>>>;

pub fn play(machine: &Machine) -> Result<(), String> {
    run(Some(machine))
}

/// A pretend phone on this computer, to try the terminal with.
pub fn demo() -> Result<(), String> {
    run(None)
}

fn run(machine: Option<&Machine>) -> Result<(), String> {
    let file = std::env::var_os("SIDESCREEN_LOG").and_then(|p| std::fs::File::create(p).ok());
    let log: Log = Arc::new(Mutex::new(file));
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    let raw = screen::Raw::enter()?;
    // Closes when the person quits, so that works while still connecting.
    let (quit_tx, quit_rx) = oneshot::channel::<()>();
    let view = screen::View::open();
    let result = runtime.block_on(async {
        tokio::select! {
            result = watch(machine, &log, quit_tx) => result,
            _ = quit_rx => Ok(()),
            // A closed pane or window ends here, so the machine is deleted.
            () = told_to_stop() => Ok(()),
        }
    });
    // Not waited for: a frame still on its way would hold it up.
    runtime.shutdown_background();
    drop(view);
    drop(raw);
    if let Err(e) = &result {
        note(&log, &format!("error: {e}"));
    }
    result
}

async fn told_to_stop() {
    let kinds = [
        SignalKind::hangup(),
        SignalKind::terminate(),
        SignalKind::interrupt(),
    ];
    let mut signals: Vec<_> = kinds.into_iter().filter_map(|k| signal(k).ok()).collect();
    let each = signals.iter_mut().map(|s| Box::pin(s.recv()));
    futures_util::future::select_all(each).await;
}

async fn watch(
    machine: Option<&Machine>,
    log: &Log,
    quit: oneshot::Sender<()>,
) -> Result<(), String> {
    let clock = machine.is_none().then(demo::Clock::new);
    let screen = Arc::new(Screen::new(clock.as_ref().map(|c| c.probe()))?);
    let (tx, rx) = unbounded_channel();
    let desktop = machine.is_some_and(|m| matches!(m.kind, Kind::Windows | Kind::Macos));
    listen(screen.clone(), desktop, tx, quit);
    let ticker = tokio::spawn(numbers(screen.clone(), clock.clone(), log.clone()));
    let result = match (machine, clock) {
        (Some(machine), _) => {
            let log = log.clone();
            let say = move |line: String| note(&log, &line);
            link::run(&machine.url, &machine.token, &screen, rx, say).await
        }
        (None, Some(clock)) => pretend(&screen, clock, rx, log).await,
        (None, None) => Ok(()),
    };
    ticker.abort();
    result
}

/// Joins the viewer and the pretend phone directly.
async fn pretend(
    screen: &Arc<Screen>,
    clock: Arc<demo::Clock>,
    mut input: UnboundedReceiver<Vec<u8>>,
    log: &Log,
) -> Result<(), String> {
    let factory = PeerConnectionFactory::with_zero_playout_delay();
    let (events_tx, mut events) = unbounded_channel();
    let (theirs_tx, mut theirs) = unbounded_channel();
    let (received_tx, mut received) = unbounded_channel();
    let viewer = peer::Viewer::new(&factory, RtcConfiguration::default(), screen, &events_tx)?;
    let device = demo::Device::new(&factory, clock, theirs_tx, received_tx)?;
    let answer = device.answer(viewer.offer().await?).await?;
    for line in answer
        .to_string()
        .lines()
        .filter(|l| l.starts_with("a=rtpmap"))
    {
        note(log, line);
    }
    viewer
        .pc
        .set_remote_description(answer)
        .await
        .map_err(peer::text)?;
    loop {
        tokio::select! {
            Some(event) = events.recv() => match event {
                peer::Event::Candidate(c) => device.pc.add_ice_candidate(c).await.map_err(peer::text)?,
                peer::Event::State(s) => note(log, &format!("connection {s:?}")),
                peer::Event::Control(s) => note(log, &format!("control {s:?}")),
            },
            Some(c) = theirs.recv() => viewer.pc.add_ice_candidate(c).await.map_err(peer::text)?,
            Some(m) = received.recv() => note(log, &format!("device got {m:?}")),
            message = input.recv() => {
                let Some(message) = message else { return Ok(()) };
                let _ = viewer.control.send(&message, true);
            }
        }
    }
}

/// Reads the terminal. Its end, or Ctrl+Q, drops `quit`, which ends the player.
fn listen(
    screen: Arc<Screen>,
    desktop: bool,
    out: UnboundedSender<Vec<u8>>,
    quit: oneshot::Sender<()>,
) {
    std::thread::spawn(move || {
        let _quit = quit;
        let mut stdin = std::io::stdin().lock();
        let (mut bytes, mut chunk) = (vec![], [0; 4096]);
        let mut held = 0;
        loop {
            match stdin.read(&mut chunk) {
                Ok(n) if n > 0 => bytes.extend(&chunk[..n]),
                _ => return,
            }
            for input in input::parse(&mut bytes) {
                let messages = match input {
                    Input::Quit => return,
                    Input::Shown(answer) => {
                        screen.answer(answer);
                        continue;
                    }
                    Input::Pixels(on) => {
                        screen.mouse_in_pixels(on);
                        continue;
                    }
                    Input::Text(text) if desktop => typed_on_desktop(&text),
                    Input::Text(text) => vec![control::typed(&text)],
                    Input::Key(key) if desktop => control::desktop_key(key.desktop(), &[]),
                    Input::Key(key) => control::key(key.phone()).to_vec(),
                    Input::Control(c) if desktop => match control::us_key(c) {
                        Some((code, _)) => control::desktop_key(code, &[control::CONTROL]),
                        None => vec![],
                    },
                    Input::Control(_) => vec![],
                    Input::Mouse {
                        code,
                        x,
                        y,
                        released,
                    } => pointer(&screen, desktop, &mut held, code, (x, y), released)
                        .into_iter()
                        .collect(),
                };
                for message in messages {
                    if out.send(message).is_err() {
                        return;
                    }
                }
            }
        }
    });
}

/// Desktops take keys, not text. What a US keyboard lacks is left out.
fn typed_on_desktop(text: &str) -> Vec<Vec<u8>> {
    text.chars()
        .filter_map(control::us_key)
        .flat_map(|(code, shift)| {
            let held: &[u16] = if shift { &[control::SHIFT] } else { &[] };
            control::desktop_key(code, held)
        })
        .collect()
}

/// `held` is the mask of the buttons the device was told are down.
fn pointer(
    screen: &Screen,
    desktop: bool,
    held: &mut i32,
    code: u16,
    (x, y): (i32, i32),
    released: bool,
) -> Option<Vec<u8>> {
    // Bits 4, 8 and 16 are modifiers, 32 is a move, 64 the wheel.
    if code & 64 != 0 {
        let point = screen.point(x, y, false)?;
        let dy = if code & 1 == 0 { -60.0 } else { 60.0 };
        return (desktop && code & 2 == 0).then(|| control::scroll(point, dy));
    }
    let button = [1, 4, 2, 0][usize::from(code & 3)];
    let action = match (code & 32 != 0, released) {
        (true, _) => Action::Move,
        (_, true) => Action::Up,
        (_, false) => Action::Down,
    };
    // What went down on the picture also comes up, wherever the mouse is.
    let point = screen.point(x, y, *held != 0)?;
    match action {
        Action::Down => *held |= button,
        Action::Up if *held & button == 0 => return None,
        Action::Up => *held &= !button,
        Action::Move => {}
    }
    if desktop {
        return Some(control::mouse(action, point, *held));
    }
    // A finger has one button and no hover.
    let finger = match action {
        Action::Move => *held & 1 != 0,
        _ => button == 1,
    };
    finger.then(|| control::touch(action, point))
}

async fn numbers(screen: Arc<Screen>, clock: Option<Arc<demo::Clock>>, log: Log) {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let stats = &screen.stats;
    let (mut last, mut then) = ([0; 5], Instant::now());
    loop {
        tick.tick().await;
        let (total, count) = clock.as_ref().map_or((0, 0), |c| {
            (c.total_us.load(Relaxed), c.count.load(Relaxed))
        });
        let now = [
            stats.shown.load(Relaxed),
            stats.prepare_us.load(Relaxed),
            stats.terminal_us.load(Relaxed),
            total,
            count,
        ];
        let by = |i: usize| (now[i] - last[i]) as f64;
        let each = |i: usize, n: f64| by(i) / n.max(1.0) / 1000.0;
        note(
            &log,
            &format!(
                "fps {:.0} prepare {:.1}ms terminal {:.1}ms end-to-end {:.0}ms refused {} unanswered {} {} {}",
                by(0) / then.elapsed().as_secs_f64(),
                each(1, by(0)),
                each(2, by(0)),
                each(3, by(4)),
                stats.refused.load(Relaxed),
                stats.unanswered.load(Relaxed),
                stats.size.lock().unwrap(),
                stats.refusal.lock().unwrap(),
            ),
        );
        (last, then) = (now, Instant::now());
    }
}

fn note(log: &Log, line: &str) {
    if let Some(file) = log.lock().unwrap().as_mut() {
        let _ = writeln!(file, "{line}");
    }
}
