//! Plays a device in this terminal, and passes it the mouse and the keys.
//!
//! LIMVIEW_LOG names a file for what happens and a line of numbers a second.

use std::io::BufRead;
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
    let console = shown.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let saved = console.and_then(|c| c.stop());
    // Not waited for: a frame still on its way would hold it up.
    runtime.shutdown_background();
    screen::forget_in_flight();
    drop(view);
    drop(raw);
    // Said once the terminal is its own again.
    if let Some(saved) = saved {
        log.note(&saved);
        eprintln!("{saved}");
    }
    if let Err(e) = &result {
        log.note(&format!("error: {e}"));
    }
    result
}

pub(crate) async fn told_to_stop() {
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
        let mut about = About::of(kind, machine.map_or("demo", |m| m.id.as_str()));
        about.reach = machine.and_then(|m| m.reach.clone());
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
    let told = console.clone();
    let heard = move |message: &serde_json::Value| {
        if let Some(console) = &told {
            console.heard(message);
        }
    };
    let result = match (machine, clock) {
        (Some(machine), _) => {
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
        (None, Some(clock)) => pretend(&screen, clock, rx, &heard, log).await,
        (None, None) => Ok(()),
    };
    ticker.abort();
    result
}

/// The most times a lost connection is made again before giving up.
const TRIES: u32 = 6;

/// Connects again, while the view runs, to a machine whose connection was
/// lost: `retry` says when.
async fn keep_up(
    machine: &Machine,
    screen: &Arc<Screen>,
    input: &mut UnboundedReceiver<Vec<u8>>,
    asks: &mut UnboundedReceiver<serde_json::Value>,
    heard: &(dyn Fn(&serde_json::Value) + Sync),
    console: Option<&Arc<Console>>,
    log: &Log,
) -> Result<(), String> {
    let (kind, id, reach) = (machine.kind, machine.id.clone(), machine.reach.clone());
    retry(
        (machine.url.clone(), machine.token.clone()),
        async |url: &str, token: &str| {
            let said = log.clone();
            // How it connects is for the log; the console says what people
            // need to know.
            let say = move |line: String| said.quiet(&line);
            link::run(url, token, screen, input, asks, heard, say).await
        },
        async || {
            let (id, reach) = (id.clone(), reach.clone());
            tokio::task::spawn_blocking(move || lim::again(kind, &id, reach.as_deref()))
                .await
                .unwrap_or_else(|e| lim::Again::Unreachable(e.to_string()))
        },
        async |tries: u32| tokio::time::sleep(Duration::from_secs(1 << (tries - 1).min(4))).await,
        |why: &str| {
            log.note(&format!("connection lost: {why}; connecting again"));
            if let Some(console) = console {
                console.link(Link::Reconnecting);
            }
        },
    )
    .await
}

/// Connects, and again when the connection is lost after it showed the
/// machine: after a wait, a second and then twice as long each time up to
/// sixteen, to wherever Limrun says it streams now. It gives up after TRIES
/// tries in a row that showed nothing, when it never showed the machine, and
/// when the machine is gone; Limrun that cannot be reached is asked again.
/// `spec/reconnect.spock` says what holds; this tells its `spock::reconnect`
/// trace.
async fn retry(
    mut at: (String, String),
    mut connect: impl AsyncFnMut(&str, &str) -> Result<(), link::Ended>,
    mut ask: impl AsyncFnMut() -> lim::Again,
    mut wait: impl AsyncFnMut(u32),
    mut lost: impl FnMut(&str),
) -> Result<(), String> {
    let (mut tries, mut shown) = (0, false);
    told_reconnect("init", None, "Linked", tries, shown);
    loop {
        let ended = match connect(&at.0, &at.1).await {
            Ok(()) => return Ok(()),
            Err(ended) => ended,
        };
        let how = if ended.played { "Played" } else { "Failed" };
        if ended.played {
            (shown, tries) = (true, 0);
        } else if !shown {
            // It never showed: nothing to go back to.
            told_reconnect("dropped", Some(how), "Over(NeverShown)", tries, shown);
            return Err(ended.why);
        }
        if tries == TRIES {
            told_reconnect("dropped", Some(how), "Over(GaveUp)", tries, shown);
            return Err(ended.why);
        }
        tries += 1;
        told_reconnect("dropped", Some(how), "Waiting", tries, shown);
        lost(&ended.why);
        loop {
            wait(tries).await;
            told_reconnect("waited", None, "Asking", tries, shown);
            match ask().await {
                lim::Again::Streams { url, token } => {
                    told_reconnect("answered", Some("Streams"), "Linked", tries, shown);
                    at = (url, token);
                    break;
                }
                lim::Again::Gone(why) => {
                    told_reconnect("answered", Some("Gone"), "Over(MachineGone)", tries, shown);
                    return Err(why);
                }
                lim::Again::Unreachable(why) if tries == TRIES => {
                    told_reconnect(
                        "answered",
                        Some("Unreachable"),
                        "Over(GaveUp)",
                        tries,
                        shown,
                    );
                    return Err(why);
                }
                lim::Again::Unreachable(_) => {
                    tries += 1;
                    told_reconnect("answered", Some("Unreachable"), "Waiting", tries, shown);
                }
            }
        }
    }
}

/// Tells the `spock::reconnect` trace a step, as `spec/reconnect.spock`
/// names it. Nothing is made of it unless a test listens.
fn told_reconnect(action: &str, arg: Option<&str>, phase: &str, tries: u32, shown: bool) {
    if !tracing::enabled!(target: "spock::reconnect", tracing::Level::INFO) {
        return;
    }
    // "Over(GaveUp)" as the spec's JSON writes it: {"Over": "GaveUp"}.
    let phase = match phase
        .strip_prefix("Over(")
        .and_then(|p| p.strip_suffix(')'))
    {
        Some(why) => serde_json::json!({ "Over": why }),
        None => serde_json::json!(phase),
    };
    let state = serde_json::json!({ "phase": phase, "tries": tries, "shown": shown });
    match (action, arg) {
        ("init", _) => tracing::info!(target: "spock::reconnect", event = "init", state = %state),
        (_, Some(arg)) => {
            tracing::info!(target: "spock::reconnect", action, arg0 = arg, state = %state)
        }
        (_, None) => tracing::info!(target: "spock::reconnect", action, state = %state),
    }
}

/// Joins the viewer and the pretend phone directly.
async fn pretend(
    screen: &Arc<Screen>,
    clock: Arc<demo::Clock>,
    mut input: UnboundedReceiver<Vec<u8>>,
    heard: &(dyn Fn(&serde_json::Value) + Sync),
    log: &Log,
) -> Result<(), String> {
    let factory = PeerConnectionFactory::with_zero_playout_delay();
    let mut measure = tokio::time::interval(Duration::from_secs(1));
    let (began, mut before) = (Instant::now(), peer::Totals::default());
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
                peer::Event::State(s) => log.quiet(&format!("connection {s:?}")),
                peer::Event::Control(s) => log.quiet(&format!("control {s:?}")),
                peer::Event::Said(_) => {}
            },
            Some(c) = theirs.recv() => viewer.pc.add_ice_candidate(c).await.map_err(peer::text)?,
            Some(m) = received.recv() => log.quiet(&format!("device got {m:?}")),
            _ = measure.tick() => {
                let at = began.elapsed().as_secs_f64();
                if let Some(how) = peer::measured(&viewer.pc, &mut before, at).await {
                    heard(&how);
                }
            }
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
        let mut reader = input::Reader::new();
        let mut held = Held::default();
        while let Some(read) = reader.next(&mut stdin) {
            for input in read {
                // The footer's prompt, while open, takes what is typed.
                let typed = matches!(
                    input,
                    Input::Text(_) | Input::Paste(_) | Input::Key(_) | Input::Control(_)
                );
                if typed && console.as_ref().is_some_and(|c| c.key(&input)) {
                    continue;
                }
                // A finger or button down is let go first: the machine is
                // never left held.
                let lift = |held: &mut Held| {
                    for message in let_go(kind, held) {
                        let _ = out.send(message);
                    }
                };
                let messages = match input {
                    Input::Quit => return lift(&mut held),
                    Input::Shown(answer) => {
                        screen.answer(answer);
                        continue;
                    }
                    Input::Pixels(on) => {
                        screen.mouse_in_pixels(on);
                        continue;
                    }
                    Input::Focus(true) => continue,
                    Input::Focus(false) => {
                        if let Some(console) = &console {
                            console.left();
                        }
                        let_go(kind, &mut held)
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
                            Chrome::Quit => return lift(&mut held),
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
    /// Where the pointer last was on the device: where a finger lifts when
    /// the pointer is off the picture.
    last: Option<control::Point>,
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
    // What went down on the picture also comes up, wherever the mouse is,
    // even where the picture is being laid out again.
    let at = screen.point(x, y, held.buttons != 0);
    let at = if action == Action::Up {
        at.or(held.last)
    } else {
        at
    };
    match at {
        Some(point) => pointed(kind, held, action, button, point, code & 8 != 0),
        None => vec![],
    }
}

/// A button or a move at a point of the device, as its kind takes it. On a
/// phone, the primary button pressed with Alt puts down two fingers, the
/// second mirrored through the middle of the screen, to pinch with, as
/// Limrun's own viewer does; they lift with that button, Alt or not.
///
/// A button pressed that is down already came up unseen, in another window:
/// what it holds down is lifted first, so the phone never gets a finger put
/// down twice. `spec/fingers.spock` says what a phone gets; this tells its
/// `spock::fingers` trace.
fn pointed(
    kind: Kind,
    held: &mut Held,
    action: Action,
    button: i32,
    point: control::Point,
    alt: bool,
) -> Vec<Vec<u8>> {
    let mut said = vec![];
    let out = step(kind, held, action, button, point, alt, &mut said);
    if !is_desktop(kind) {
        let (event, button) = match action {
            Action::Down => ("press", Some(button)),
            Action::Up => ("release", Some(button)),
            Action::Move => ("drag", None),
        };
        told_fingers(event, button.map(|b| (b, alt)), held, &said);
    }
    out
}

/// The window lost the front: what goes up now is not seen, so all that is
/// down comes up.
fn let_go(kind: Kind, held: &mut Held) -> Vec<Vec<u8>> {
    let Some(point) = held.last else {
        return vec![];
    };
    let mut said = vec![];
    let mut out = vec![];
    for button in [1, 2, 4] {
        if held.buttons & button != 0 {
            out.extend(step(
                kind,
                held,
                Action::Up,
                button,
                point,
                false,
                &mut said,
            ));
        }
    }
    held.buttons = 0;
    if !is_desktop(kind) {
        told_fingers("leave", None, held, &said);
    }
    out
}

/// A finger of the phone's: the pointer's, and a pinch's mirrored one.
#[derive(Clone, Copy, Debug)]
enum Finger {
    One,
    Two,
}

fn step(
    kind: Kind,
    held: &mut Held,
    action: Action,
    button: i32,
    point: control::Point,
    alt: bool,
    said: &mut Vec<(Action, Finger)>,
) -> Vec<Vec<u8>> {
    let desktop = is_desktop(kind);
    held.last = Some(point);
    let was_down = held.buttons & button != 0;
    // Down already: it came up unseen. Up first, then down again.
    if action == Action::Down && was_down {
        let mut out = step(kind, held, Action::Up, button, point, alt, said);
        out.extend(step(kind, held, Action::Down, button, point, alt, said));
        return out;
    }
    if let Some(fingers) = held.pinch {
        return match action {
            Action::Move => {
                let moved = pinch_at(point);
                held.pinch = Some(moved);
                said.extend([(Action::Move, Finger::One), (Action::Move, Finger::Two)]);
                pinch(kind, Action::Move, moved)
            }
            Action::Up if button == 1 => {
                held.pinch = None;
                held.buttons &= !1;
                said.extend([(Action::Up, Finger::Two), (Action::Up, Finger::One)]);
                pinch(kind, Action::Up, fingers)
            }
            // Other buttons do nothing to a finger.
            _ => vec![],
        };
    }
    let pinched = !desktop && alt && action == Action::Down && button == 1;
    match action {
        Action::Down => held.buttons |= button,
        Action::Up if !was_down => return vec![],
        Action::Up => held.buttons &= !button,
        Action::Move => {}
    }
    if pinched {
        let fingers = pinch_at(point);
        held.pinch = Some(fingers);
        said.extend([(Action::Down, Finger::One), (Action::Down, Finger::Two)]);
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
    if finger {
        said.push((action, Finger::One));
    }
    finger
        .then(|| control::touch(action, point))
        .into_iter()
        .collect()
}

/// Tells the `spock::fingers` trace what the terminal said and what the phone
/// got, as `spec/fingers.spock` names them. Nothing is made of it unless a
/// test listens.
fn told_fingers(event: &str, pressed: Option<(i32, bool)>, held: &Held, said: &[(Action, Finger)]) {
    if !tracing::enabled!(target: "spock::fingers", tracing::Level::INFO) {
        return;
    }
    let name = |b: i32| match b {
        1 => "Primary",
        2 => "Secondary",
        _ => "Middle",
    };
    let down: Vec<&str> = [1, 2, 4]
        .into_iter()
        .filter(|b| held.buttons & b != 0)
        .map(name)
        .collect();
    let touches: Vec<serde_json::Value> = said
        .iter()
        .map(|(a, f)| serde_json::json!({ format!("{a:?}"): format!("{f:?}") }))
        .collect();
    let state = serde_json::json!({ "held": down, "pinch": held.pinch.is_some(), "said": touches });
    match (event, pressed) {
        ("press", Some((b, alt))) => {
            tracing::info!(target: "spock::fingers", action = "press", arg0 = name(b), arg1 = alt, state = %state);
        }
        ("release", Some((b, _))) => {
            tracing::info!(target: "spock::fingers", action = "release", arg0 = name(b), state = %state);
        }
        _ => tracing::info!(target: "spock::fingers", action = event, state = %state),
    }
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

    // The specs, and limview's runs checked against them.

    use spock_trace::{Spec, Trace};

    const FINGERS: Spec<'static> = Spec::new("spec/fingers.spock", Some("limview"));
    const RECONNECT: Spec<'static> = Spec::new("spec/reconnect.spock", Some("limview"));

    #[test]
    fn the_fingers_spec_holds() {
        FINGERS.assert_model_ok();
    }

    #[test]
    fn the_reconnect_spec_holds() {
        RECONNECT.assert_model_ok();
    }

    /// Taps, drags and pinches, a button let go unseen in another window and
    /// pressed again, the right button with a finger down, and the window
    /// left with fingers down.
    fn handled(kind: Kind) -> Trace {
        use Action::{Down, Move, Up};
        let trace = Trace::new();
        let _listening = spock_trace::tracing::capture_to(trace.clone());
        let state = serde_json::json!({ "held": [], "pinch": false, "said": [] });
        tracing::info!(target: "spock::fingers", event = "init", state = %state);
        let mut held = Held::default();
        let to = Point {
            x: 300,
            y: 400,
            ..AT
        };
        let mut one = |action, button, alt| pointed(kind, &mut held, action, button, to, alt);
        // A tap and a drag; a pinch.
        one(Down, 1, false);
        one(Move, 1, false);
        one(Up, 1, false);
        one(Down, 1, true);
        one(Move, 1, false);
        one(Up, 1, false);
        // Let go unseen, and pressed again: as a finger, and as a pinch.
        one(Down, 1, false);
        one(Down, 1, false);
        one(Down, 1, true);
        one(Down, 1, false);
        one(Up, 1, false);
        // The right button does nothing to the finger down.
        one(Down, 1, false);
        one(Down, 2, false);
        one(Up, 2, false);
        one(Move, 0, false);
        one(Up, 1, false);
        // The window left while dragging, and while pinching.
        one(Down, 1, false);
        one(Move, 1, false);
        let lifted = let_go(kind, &mut held);
        assert_eq!(lifted.len(), 1, "the finger down came up");
        let mut one = |action, button, alt| pointed(kind, &mut held, action, button, to, alt);
        one(Down, 1, true);
        let lifted = let_go(kind, &mut held);
        assert!(!lifted.is_empty(), "both fingers came up");
        assert!(held.pinch.is_none() && held.buttons == 0);
        pointed(kind, &mut held, Down, 1, to, false);
        pointed(kind, &mut held, Up, 1, to, false);
        trace
    }

    #[test]
    fn fingers_on_a_phone_follow_their_spec() {
        for kind in [Kind::Iphone, Kind::Android] {
            let trace = handled(kind);
            let matched = FINGERS.assert_conforms(&trace);
            for action in ["press", "release", "drag", "leave", "lose"] {
                assert!(
                    matched.actions.contains(&format!("State::{action}")),
                    "{kind:?} never took {action}: {:?}",
                    matched.actions
                );
            }
        }
    }

    #[test]
    fn as_limview_was_its_fingers_break_the_spec() {
        // The same run against limview before it recovered: the check has teeth.
        let trace = handled(Kind::Android);
        let before = spock_trace::check("spec/fingers.spock", Some("unseen_release"), &trace);
        assert!(
            before.is_err(),
            "the run should not match the old behaviour"
        );
    }

    /// Runs `retry` on a made-up machine: how each connection ends, and
    /// what Limrun says each time it is asked.
    async fn reconnected(
        connections: Vec<Result<(), link::Ended>>,
        answers: Vec<lim::Again>,
    ) -> (Result<(), String>, Vec<u32>, Trace) {
        let trace = Trace::new();
        let _listening = spock_trace::tracing::capture_to(trace.clone());
        let (mut connections, mut answers) = (
            std::collections::VecDeque::from(connections),
            std::collections::VecDeque::from(answers),
        );
        let mut waits = vec![];
        let ended = retry(
            ("wss://first".into(), "token".into()),
            async |_: &str, _: &str| connections.pop_front().expect("a connection too many"),
            async || answers.pop_front().expect("an answer too many"),
            async |tries: u32| waits.push(tries),
            |_: &str| {},
        )
        .await;
        (ended, waits, trace)
    }

    fn played() -> Result<(), link::Ended> {
        Err(link::Ended {
            why: "lost".into(),
            played: true,
        })
    }

    fn failed() -> Result<(), link::Ended> {
        Err(link::Ended {
            why: "nothing".into(),
            played: false,
        })
    }

    fn streams() -> lim::Again {
        lim::Again::Streams {
            url: "wss://again".into(),
            token: "token".into(),
        }
    }

    #[tokio::test]
    async fn no_network_for_a_moment_does_not_end_a_view() {
        use lim::Again::{Gone, Unreachable};
        let (ended, waits, trace) = reconnected(
            vec![played(), failed(), played()],
            vec![
                Unreachable("offline".into()),
                Unreachable("offline".into()),
                streams(),
                streams(),
                Gone("the iPhone machine has terminated".into()),
            ],
        )
        .await;
        assert_eq!(ended, Err("the iPhone machine has terminated".into()));
        assert_eq!(waits, [1, 2, 3, 4, 1]);
        let matched = RECONNECT.assert_conforms(&trace);
        assert!(matched.actions.contains("State::answered"));
    }

    #[tokio::test]
    async fn a_view_gives_up_as_its_spec_says() {
        // Never shown: nothing to go back to.
        let (ended, waits, trace) = reconnected(vec![failed()], vec![]).await;
        assert_eq!(ended, Err("nothing".into()));
        assert!(waits.is_empty());
        RECONNECT.assert_conforms(&trace);
        // Shown, then TRIES tries in a row that show nothing.
        let mut connections = vec![played()];
        connections.extend((0..TRIES).map(|_| failed()));
        let (ended, waits, trace) =
            reconnected(connections, (0..TRIES).map(|_| streams()).collect()).await;
        assert_eq!(ended, Err("nothing".into()));
        assert_eq!(waits, [1, 2, 3, 4, 5, 6]);
        RECONNECT.assert_conforms(&trace);
        // Closed by the person: no more.
        let (ended, _, trace) = reconnected(vec![played(), Ok(())], vec![streams()]).await;
        assert_eq!(ended, Ok(()));
        RECONNECT.assert_conforms(&trace);
    }

    #[tokio::test]
    async fn as_limview_was_no_network_ended_it() {
        let (_, _, trace) = reconnected(
            vec![played(), Ok(())],
            vec![lim::Again::Unreachable("offline".into()), streams()],
        )
        .await;
        let before = spock_trace::check("spec/reconnect.spock", Some("one_blip_ends_it"), &trace);
        assert!(
            before.is_err(),
            "the run should not match the old behaviour"
        );
    }
}
