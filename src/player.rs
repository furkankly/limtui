//! Plays a device in this terminal, and passes it the mouse and the keys.
//!
//! LIMVIEW_LOG names a file for what happens and a line of numbers a second.

use std::io::{BufRead, Read};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use libwebrtc::peer_connection_factory::{PeerConnectionFactory, RtcConfiguration};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;

use crate::console::{About, Chrome, Console, Link, Wire};
use crate::control::{self, Action};
use crate::input::{self, Input};
use crate::journal::Journal;
use crate::lim::{self, Kind, Machine};
use crate::pipe::{self, Said};
use crate::screen::{self, Out, Screen};
use crate::{demo, link, peer};

type Log = Arc<Journal>;

/// `console`: Limrun's console around the picture, in a terminal.
pub fn play(machine: &Machine, out: Out, console: bool) -> Result<(), String> {
    run(Some(machine), out, console)
}

/// A pretend phone on this computer, to try the terminal with.
pub fn demo(out: Out, console: bool) -> Result<(), String> {
    run(None, out, console)
}

fn run(machine: Option<&Machine>, out: Out, console: bool) -> Result<(), String> {
    let log: Log = Arc::new(Journal::new());
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    // A host draws for itself, and its pipe is no terminal.
    let raw = match out {
        Out::Terminal => Some(screen::Raw::enter()?),
        Out::Pipe => None,
    };
    // Closes when the person quits, so that works while still connecting.
    let (quit_tx, quit_rx) = oneshot::channel::<()>();
    let view = (out == Out::Terminal).then(screen::View::open);
    let shown = Arc::new(Mutex::new(None::<Arc<Console>>));
    let result = runtime.block_on(async {
        tokio::select! {
            result = watch(machine, out, console, &log, &shown, quit_tx) => result,
            _ = quit_rx => Ok(()),
            // A closed pane or window ends here; the machine runs on.
            () = told_to_stop() => Ok(()),
        }
    });
    if let Some(console) = shown.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        console.stop();
    }
    // Not waited for: a frame still on its way would hold it up.
    runtime.shutdown_background();
    screen::forget_in_flight();
    drop(view);
    drop(raw);
    if let Err(e) = &result {
        log.note(&format!("error: {e}"));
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
    out: Out,
    console: bool,
    log: &Log,
    shown: &Mutex<Option<Arc<Console>>>,
    quit: oneshot::Sender<()>,
) -> Result<(), String> {
    let clock = machine.is_none().then(demo::Clock::new);
    let kind = machine.map(|m| m.kind);
    let screen = Arc::new(Screen::new(clock.as_ref().map(|c| c.probe()), out, kind)?);
    let (tx, mut rx) = unbounded_channel();
    let (asks, mut asked) = unbounded_channel();
    // The test screen takes what an iPhone does.
    let takes = kind.unwrap_or(Kind::Iphone);
    let console = (console && out == Out::Terminal).then(|| {
        let about = About::of(kind, machine.map_or("demo", |m| m.id.as_str()));
        let wire = Wire {
            control: tx.clone(),
            asks,
        };
        Console::start(screen.clone(), log.clone(), about, Some(wire))
    });
    shown
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone_from(&console);
    log.note(
        match machine {
            Some(m) => format!("connecting to {}", m.id),
            None => "starting the test screen".to_owned(),
        }
        .as_str(),
    );
    match out {
        Out::Terminal => listen(screen.clone(), console.clone(), takes, tx, quit),
        Out::Pipe => listen_to_host(screen.clone(), takes, tx, quit),
    }
    let ticker = tokio::spawn(numbers(screen.clone(), clock.clone(), log.clone()));
    let result = match (machine, clock) {
        (Some(machine), _) => {
            let told = console.clone();
            let heard = move |message: &serde_json::Value| {
                if let Some(console) = &told {
                    console.heard(message);
                }
            };
            keep_up(
                machine,
                &screen,
                &mut rx,
                &mut asked,
                &heard,
                console.as_ref(),
                log,
            )
            .await
        }
        (None, Some(clock)) => pretend(&screen, clock, rx, log).await,
        (None, None) => Ok(()),
    };
    ticker.abort();
    result
}

/// The most times a lost connection is made again before giving up.
const TRIES: u32 = 6;

/// Plays the machine, and connects again when the connection is lost after
/// it played, as long as the machine runs.
async fn keep_up(
    machine: &Machine,
    screen: &Arc<Screen>,
    input: &mut UnboundedReceiver<Vec<u8>>,
    asks: &mut UnboundedReceiver<serde_json::Value>,
    heard: &(dyn Fn(&serde_json::Value) + Sync),
    console: Option<&Arc<Console>>,
    log: &Log,
) -> Result<(), String> {
    let (mut url, mut token) = (machine.url.clone(), machine.token.clone());
    let mut tries = 0;
    loop {
        let said = log.clone();
        let say = move |line: String| said.note(&line);
        let ended = match link::run(&url, &token, screen, input, asks, heard, say).await {
            Ok(()) => return Ok(()),
            Err(ended) => ended,
        };
        if ended.played {
            tries = 0;
        } else if tries == 0 {
            // It never played: nothing to go back to.
            return Err(ended.why);
        }
        tries += 1;
        if tries > TRIES {
            return Err(ended.why);
        }
        log.note(&format!("connection lost: {}; connecting again", ended.why));
        if let Some(console) = console {
            console.link(Link::Reconnecting);
        }
        tokio::time::sleep(Duration::from_secs(1 << (tries - 1).min(4))).await;
        // Only to a machine that still runs, and wherever it streams now.
        let (kind, id) = (machine.kind, machine.id.clone());
        let now = tokio::task::spawn_blocking(move || lim::get(kind, &id))
            .await
            .map_err(|e| e.to_string())??;
        (url, token) = (now.url, now.token);
    }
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
        log.quiet(line);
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
                peer::Event::State(s) => log.note(&format!("connection {s:?}")),
                peer::Event::Control(s) => log.note(&format!("control {s:?}")),
                peer::Event::Said(_) => {}
            },
            Some(c) = theirs.recv() => viewer.pc.add_ice_candidate(c).await.map_err(peer::text)?,
            Some(m) = received.recv() => log.quiet(&format!("device got {m:?}")),
            message = input.recv() => {
                let Some(message) = message else { return Ok(()) };
                let _ = viewer.control.send(&message, true);
            }
        }
    }
}

/// Reads the terminal. Its end, Ctrl+Q or the console's Close drops `quit`,
/// which ends the player.
fn listen(
    screen: Arc<Screen>,
    console: Option<Arc<Console>>,
    kind: Kind,
    out: UnboundedSender<Vec<u8>>,
    quit: oneshot::Sender<()>,
) {
    let desktop = is_desktop(kind);
    std::thread::spawn(move || {
        let _quit = quit;
        let mut stdin = std::io::stdin().lock();
        let (mut bytes, mut chunk) = (vec![], [0; 4096]);
        let mut held = Held::default();
        loop {
            match stdin.read(&mut chunk) {
                Ok(n) if n > 0 => bytes.extend(&chunk[..n]),
                _ => return,
            }
            for input in input::parse(&mut bytes) {
                // The footer's prompt, while open, takes what is typed.
                let typed = matches!(
                    input,
                    Input::Text(_) | Input::Paste(_) | Input::Key(_) | Input::Control(_)
                );
                if typed && console.as_ref().is_some_and(|c| c.key(&input)) {
                    continue;
                }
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
                    Input::Focus(here) => {
                        if let (false, Some(console)) = (here, &console) {
                            console.left();
                        }
                        continue;
                    }
                    Input::Text(text) if desktop => typed_on_desktop(&text),
                    Input::Text(text) => vec![control::typed(&text)],
                    Input::Paste(text) => {
                        // A file dropped on the terminal may be installed.
                        let left = match &console {
                            Some(console) => console.paste(&text),
                            None => Some(text),
                        };
                        match left {
                            None => vec![],
                            Some(text) if desktop => typed_on_desktop(&text),
                            // Typed: Limrun's clipboard message closes a
                            // phone's control channel.
                            Some(text) => vec![control::typed(&text)],
                        }
                    }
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
                    } => {
                        // A press or a pinch on the picture keeps the mouse
                        // the machine's till its button comes up.
                        let chrome = console.as_ref().map_or(Chrome::Picture, |c| {
                            let part = screen.part(x, y);
                            c.mouse(code, screen.cell(x, y), released, held.buttons != 0, part)
                        });
                        match chrome {
                            Chrome::Picture => {
                                pointer(&screen, kind, &mut held, code, (x, y), released)
                            }
                            Chrome::Used => vec![],
                            Chrome::Home if desktop => vec![],
                            Chrome::Home => control::key(input::Key::Home.phone()).to_vec(),
                            Chrome::Quit => return,
                        }
                    }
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

/// Reads the host's lines. Their end, or `quit`, drops `quit`.
fn listen_to_host(
    screen: Arc<Screen>,
    kind: Kind,
    out: UnboundedSender<Vec<u8>>,
    quit: oneshot::Sender<()>,
) {
    let desktop = is_desktop(kind);
    // Drawing waits for the host's answer, which only this thread reads, so
    // a frame asked for again is drawn on another.
    let (again, asked) = std::sync::mpsc::channel::<()>();
    let redrawn = screen.clone();
    std::thread::spawn(move || {
        while asked.recv().is_ok() {
            redrawn.again();
        }
    });
    std::thread::spawn(move || {
        let _quit = quit;
        let mut held = Held::default();
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { return };
            let Some(said) = pipe::read(&line) else {
                continue;
            };
            let messages = match said {
                Said::Quit => return,
                Said::Shown => {
                    screen.answer(Ok(()));
                    continue;
                }
                Said::Dropped => {
                    screen.answer(Err("the host dropped it".into()));
                    continue;
                }
                Said::Room {
                    columns,
                    rows,
                    cell,
                } => {
                    if screen.room(columns, rows, cell) {
                        let _ = again.send(());
                    }
                    continue;
                }
                Said::Again => {
                    let _ = again.send(());
                    continue;
                }
                Said::Pointer {
                    action,
                    button,
                    x,
                    y,
                    alt,
                } => screen
                    .at(x, y)
                    .map(|point| pointed(kind, &mut held, action, button, point, alt))
                    .unwrap_or_default(),
                Said::Scroll { x, y, ticks } if desktop => screen
                    .at(x, y)
                    .map(|point| control::scroll(point, ticks * 60.0))
                    .into_iter()
                    .collect(),
                Said::Scroll { .. } => vec![],
                Said::Text(text) if desktop => typed_on_desktop(&text),
                Said::Text(text) => vec![control::typed(&text)],
                Said::Key(key) if desktop => control::desktop_key(key.desktop(), &[]),
                Said::Key(key) => control::key(key.phone()).to_vec(),
                Said::Control(c) if desktop => match control::us_key(c) {
                    Some((code, _)) => control::desktop_key(code, &[control::CONTROL]),
                    None => vec![],
                },
                Said::Control(_) => vec![],
            };
            for message in messages {
                if out.send(message).is_err() {
                    return;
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

fn is_desktop(kind: Kind) -> bool {
    matches!(kind, Kind::Windows | Kind::Macos)
}

/// What the device was told is down.
#[derive(Default)]
struct Held {
    /// 1 primary, 2 secondary, 4 middle.
    buttons: i32,
    /// The two fingers of a pinch, where they last were.
    pinch: Option<[control::Point; 2]>,
}

fn pointer(
    screen: &Screen,
    kind: Kind,
    held: &mut Held,
    code: u16,
    (x, y): (i32, i32),
    released: bool,
) -> Vec<Vec<u8>> {
    // Bits 4, 8 and 16 are Shift, Alt and Ctrl, 32 is a move, 64 the wheel.
    if code & 64 != 0 {
        let Some(point) = screen.point(x, y, false) else {
            return vec![];
        };
        let dy = if code & 1 == 0 { -60.0 } else { 60.0 };
        return (is_desktop(kind) && code & 2 == 0)
            .then(|| control::scroll(point, dy))
            .into_iter()
            .collect();
    }
    let button = [1, 4, 2, 0][usize::from(code & 3)];
    let action = match (code & 32 != 0, released) {
        (true, _) => Action::Move,
        (_, true) => Action::Up,
        (_, false) => Action::Down,
    };
    // What went down on the picture also comes up, wherever the mouse is.
    match screen.point(x, y, held.buttons != 0) {
        Some(point) => pointed(kind, held, action, button, point, code & 8 != 0),
        None => vec![],
    }
}

/// A button or a move at a point of the device, as its kind takes it. On a
/// phone, the primary button pressed with Alt puts down two fingers, the
/// second mirrored through the middle of the screen, to pinch with, as
/// Limrun's own viewer does; they lift with that button, Alt or not.
fn pointed(
    kind: Kind,
    held: &mut Held,
    action: Action,
    button: i32,
    point: control::Point,
    alt: bool,
) -> Vec<Vec<u8>> {
    let desktop = is_desktop(kind);
    if let Some(fingers) = held.pinch {
        return match action {
            Action::Move => {
                let moved = pinch_at(point);
                held.pinch = Some(moved);
                pinch(kind, Action::Move, moved)
            }
            Action::Up if button == 1 => {
                held.pinch = None;
                held.buttons &= !1;
                pinch(kind, Action::Up, fingers)
            }
            // Other buttons do nothing to a finger.
            _ => vec![],
        };
    }
    let pinched = !desktop && alt && action == Action::Down && button == 1;
    match action {
        Action::Down => held.buttons |= button,
        Action::Up if held.buttons & button == 0 => return vec![],
        Action::Up => held.buttons &= !button,
        Action::Move => {}
    }
    if pinched {
        let fingers = pinch_at(point);
        held.pinch = Some(fingers);
        return pinch(kind, Action::Down, fingers);
    }
    if desktop {
        return vec![control::mouse(action, point, held.buttons)];
    }
    // A finger has one button and no hover.
    let finger = match action {
        Action::Move => held.buttons & 1 != 0,
        _ => button == 1,
    };
    finger
        .then(|| control::touch(action, point))
        .into_iter()
        .collect()
}

/// The pointer's finger, and the other mirrored through the middle.
fn pinch_at(p: control::Point) -> [control::Point; 2] {
    let mirrored = control::Point {
        x: i32::from(p.width) - 1 - p.x,
        y: i32::from(p.height) - 1 - p.y,
        ..p
    };
    [p, mirrored]
}

/// Two fingers as the phone takes them: an iPhone in one message, Android as
/// a finger each, the first down first and up last.
fn pinch(kind: Kind, action: Action, [a, b]: [control::Point; 2]) -> Vec<Vec<u8>> {
    if kind != Kind::Android {
        return vec![control::two_fingers(action, a, b)];
    }
    let (first, second) = (
        control::finger(action, -1, a),
        control::finger(action, -2, b),
    );
    match action {
        Action::Up => vec![second, first],
        _ => vec![first, second],
    }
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
        log.quiet(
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

#[cfg(test)]
mod tests {
    use super::*;
    use control::Point;

    const AT: Point = Point {
        x: 100,
        y: 200,
        width: 1206,
        height: 2622,
    };
    const MIRRORED: Point = Point {
        x: 1105,
        y: 2421,
        ..AT
    };

    #[test]
    fn alt_and_the_primary_button_pinch_an_iphone() {
        let mut held = Held::default();
        let down = pointed(Kind::Iphone, &mut held, Action::Down, 1, AT, true);
        assert_eq!(down, [control::two_fingers(Action::Down, AT, MIRRORED)]);
        // Alt may be let go: the pinch goes on until the button comes up.
        let to = Point {
            x: 300,
            y: 400,
            ..AT
        };
        let moved = pointed(Kind::Iphone, &mut held, Action::Move, 1, to, false);
        let other = Point {
            x: 905,
            y: 2221,
            ..AT
        };
        assert_eq!(moved, [control::two_fingers(Action::Move, to, other)]);
        assert!(pointed(Kind::Iphone, &mut held, Action::Down, 2, AT, false).is_empty());
        let up = pointed(Kind::Iphone, &mut held, Action::Up, 1, AT, false);
        assert_eq!(up, [control::two_fingers(Action::Up, to, other)]);
        assert_eq!(held.buttons, 0);
        // After it, a press is one finger again.
        let one = pointed(Kind::Iphone, &mut held, Action::Down, 1, AT, false);
        assert_eq!(one, [control::touch(Action::Down, AT)]);
    }

    #[test]
    fn android_takes_a_finger_each() {
        let mut held = Held::default();
        let down = pointed(Kind::Android, &mut held, Action::Down, 1, AT, true);
        let first = control::finger(Action::Down, -1, AT);
        assert_eq!(down, [first, control::finger(Action::Down, -2, MIRRORED)]);
        let up = pointed(Kind::Android, &mut held, Action::Up, 1, AT, true);
        let last = control::finger(Action::Up, -1, AT);
        assert_eq!(up, [control::finger(Action::Up, -2, MIRRORED), last]);
    }

    #[test]
    fn alt_does_not_pinch_a_desktop_or_another_button() {
        let mut held = Held::default();
        let down = pointed(Kind::Windows, &mut held, Action::Down, 1, AT, true);
        assert_eq!(down, [control::mouse(Action::Down, AT, 1)]);
        let mut held = Held::default();
        assert!(pointed(Kind::Iphone, &mut held, Action::Down, 2, AT, true).is_empty());
        assert!(held.pinch.is_none());
    }

    #[test]
    fn the_mirror_stays_on_the_screen() {
        let corner = Point { x: 0, y: 0, ..AT };
        let [_, other] = pinch_at(corner);
        assert_eq!((other.x, other.y), (1205, 2621));
    }
}
