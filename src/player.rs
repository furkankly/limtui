//! Plays a device in this terminal, and passes it the mouse and the keys.
//!
//! The view's state is one loop's: what is down on the device, how the
//! picture lies, and the console. The terminal, the host, the picture's
//! thread, the connection and the console's own threads each tell it what
//! happened, and nothing is shared.
//!
//! LIMTUI_LOG names a file for what happens and a line of numbers a second.

use std::io::BufRead;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use libwebrtc::peer_connection_factory::{PeerConnectionFactory, RtcConfiguration};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::{Notify, oneshot};

use crate::console::{self, About, Chrome, Console, Link, Wire};
use crate::control::{self, Action};
use crate::input::{self, Input, Mods, Struck};
use crate::journal::Journal;
use crate::lim::{self, Kind, Machine};
use crate::pipe::{self, Said};
use crate::screen::{Counts, Looks, Out, Screen, Told};
use crate::tui;
use crate::{demo, link, peer};

/// What reaches the view's loop.
enum Msg {
    Input(Input),
    /// The terminal or the host said no more.
    Ended,
    Host(Said),
    Screen(Told),
    Heard(link::Heard),
    Link(Link),
    Console(console::Said),
    /// The connection ended, or the view was told to stop.
    Close,
}

type Tell = crate::Tell<Msg>;

/// How often the view's loop turns when nothing is told it.
const TICK: Duration = Duration::from_millis(100);

/// How long a closing connection has to send what was let go of.
const LETTING_GO: Duration = Duration::from_millis(300);

/// The most messages taken between two turns of the console: a flood still
/// leaves it turning.
const TAKEN_MOST: usize = 256;

/// `console`: Limrun's console around the picture, in a terminal.
pub fn play(machine: &Machine, out: Out, console: bool) -> Result<(), String> {
    run(Some(machine), out, console)
}

/// A pretend phone on this computer, to try the terminal with.
pub fn demo(out: Out, console: bool) -> Result<(), String> {
    run(None, out, console)
}

fn run(machine: Option<&Machine>, out: Out, console: bool) -> Result<(), String> {
    let (tell, told) = std::sync::mpsc::channel();
    let tell: Tell = Arc::new(move |msg| {
        let _ = tell.send(msg);
    });
    // In a host's pane the console is drawn by the host, from what it is told.
    let hosted = out == Out::Pipe;
    let journal = Journal::new(console.then(|| {
        let tell = tell.clone();
        Arc::new(move |event| tell(Msg::Console(console::Said::Event(event)))) as _
    }));
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    // A host draws for itself, and its pipe is no terminal.
    let taken = (out == Out::Terminal).then(tui::take).transpose()?;
    let clock = machine.is_none().then(demo::Clock::new);
    let kind = machine.map(|m| m.kind);
    let pictures = Arc::new(Notify::new());
    let screen = Screen::start(
        clock.map(demo::Clock::probe),
        out,
        kind,
        {
            let tell = tell.clone();
            Arc::new(move |told| tell(Msg::Screen(told)))
        },
        Some(pictures.clone()),
    )?;
    let (control, mut controls) = unbounded_channel();
    let (asks, mut asked) = unbounded_channel();
    let console = console.then(|| {
        let mut about = About::of(kind, machine.map_or("demo", |m| m.id.as_str()));
        about.reach = machine.and_then(|m| m.reach.clone());
        let wire = Wire {
            control: control.clone(),
            asks,
        };
        let tell = tell.clone();
        let tell = Arc::new(move |said| tell(Msg::Console(said)));
        Console::start(
            screen.clone(),
            journal.clone(),
            about,
            Some(wire),
            tell,
            hosted,
        )
    });
    journal.note(
        match machine {
            Some(m) => format!("connecting to {}", m.id),
            None => "starting the test screen".to_owned(),
        }
        .as_str(),
    );
    match out {
        Out::Terminal => {
            let (each, ended) = (tell.clone(), tell.clone());
            tui::read_keys(
                move |input| {
                    each(Msg::Input(input));
                    true
                },
                move || ended(Msg::Ended),
            );
        }
        Out::Pipe => read_host(tell.clone()),
    }
    // Closes when the person quits, so that works while still connecting:
    // true if the player let go of something held, which is still to go out.
    let (quit, mut asked_to_quit) = oneshot::channel::<bool>();
    let player = Player {
        // The test screen takes what an iPhone does.
        kind: kind.unwrap_or(Kind::Iphone),
        held: Held::default(),
        looks: Looks::default(),
        // A host tells the mouse in pixels.
        pixels: hosted,
        console,
        out: control,
        screen: screen.clone(),
        journal: journal.clone(),
        numbers: Numbers::default(),
    };
    let looped = std::thread::spawn(move || player.run(&told, quit));
    let result = runtime.block_on(async {
        let heard = |heard: link::Heard| tell(Msg::Heard(heard));
        let connected = async {
            match (machine, clock) {
                (Some(machine), _) => {
                    let lost = || tell(Msg::Link(Link::Reconnecting));
                    let wire = (&*pictures, &mut controls, &mut asked);
                    keep_up(machine, &screen, wire, &heard, lost, &journal).await
                }
                (None, Some(clock)) => pretend(&screen, clock, controls, &heard, &journal).await,
                (None, None) => Ok(()),
            }
        };
        tokio::pin!(connected);
        let let_go = tokio::select! {
            result = &mut connected => return result,
            let_go = &mut asked_to_quit => let_go,
            // A closed pane or window ends here; the machine runs on.
            () = tui::told_to_stop() => {
                tell(Msg::Close);
                (&mut asked_to_quit).await
            }
        };
        // The connection carries what the player let go of before it ends:
        // the machine is never left held.
        if let_go == Ok(true) {
            let _ = tokio::time::timeout(LETTING_GO, &mut connected).await;
        }
        Ok(())
    });
    tell(Msg::Close);
    let saved = looped.join().unwrap_or(None);
    // Not waited for: a frame still on its way would hold it up.
    runtime.shutdown_background();
    drop(taken);
    // Said once the terminal is its own again.
    if let Some(saved) = saved {
        journal.note(&saved);
        eprintln!("{saved}");
    }
    if let Err(e) = &result {
        journal.note(&format!("error: {e}"));
    }
    result
}

/// Reads the host's lines till they end.
fn read_host(tell: Tell) {
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if let Some(said) = pipe::read(&line) {
                tell(Msg::Host(said));
            }
        }
        tell(Msg::Ended);
    });
}

/// The view's loop, and all it owns.
struct Player {
    kind: Kind,
    /// What the device was told is down.
    held: Held,
    /// How the picture lies, as last drawn.
    looks: Looks,
    /// Whether the terminal tells the mouse in pixels.
    pixels: bool,
    console: Option<Console>,
    /// The machine's control channel.
    out: UnboundedSender<Vec<u8>>,
    screen: Screen,
    journal: Journal,
    numbers: Numbers,
}

impl Player {
    /// Runs till the person quits, or the view is closed; `quit` is told
    /// then, which ends the connection. What became of a recording, to say.
    fn run(mut self, told: &Receiver<Msg>, quit: oneshot::Sender<bool>) -> Option<String> {
        loop {
            let first = match told.recv_timeout(TICK) {
                Ok(msg) => Some(msg),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            // What came meanwhile is taken too, then the console turns once:
            // a busy log costs a turn, not one a line, and keys and the
            // terminal's answers wait behind no turns.
            let mut waiting = first.into_iter().chain(told.try_iter().take(TAKEN_MOST));
            if !waiting.all(|msg| self.take(msg)) {
                break;
            }
            self.numbers.tick(&self.journal);
            if let Some(console) = &mut self.console {
                console.tick();
            }
            for message in wheel_rests(&mut self.held, false) {
                let _ = self.out.send(message);
            }
        }
        // A finger or button down is let go first, and the connection is
        // told to wait for it: the machine is never left held.
        let held = let_go(self.kind, &mut self.held);
        let let_go = !held.is_empty();
        for message in held {
            let _ = self.out.send(message);
        }
        let _ = quit.send(let_go);
        let saved = self.close(told);
        self.screen.end();
        saved
    }

    /// Waits a while for a recording starting or being saved, then saves
    /// the one this view started.
    fn close(&mut self, told: &Receiver<Msg>) -> Option<String> {
        let console = self.console.as_mut()?;
        let waited = Instant::now();
        while console.recorder_busy() && waited.elapsed() < console::RECORDING_WAIT {
            if let Ok(Msg::Console(said)) = told.recv_timeout(TICK) {
                console.take(said);
            }
            console.tick();
        }
        console.stop()
    }

    /// Takes in what it is told: false once the view ends.
    fn take(&mut self, msg: Msg) -> bool {
        match msg {
            Msg::Input(input) => return self.input(input),
            Msg::Host(said) => return self.host(said),
            Msg::Ended | Msg::Close => return false,
            Msg::Screen(Told::Painted(looks, counts)) => {
                self.looks = looks.told(self.pixels);
                if let Some(console) = &mut self.console {
                    console.painted(counts.clone(), looks.cell_size());
                }
                self.numbers.counts = counts;
            }
            Msg::Screen(Told::Shot(path, saved)) => {
                if let Some(console) = &mut self.console {
                    console.shot(&path, saved);
                }
            }
            Msg::Heard(heard) => {
                if let Some(console) = &mut self.console {
                    console.heard(heard);
                }
            }
            Msg::Link(link) => {
                if let Some(console) = &mut self.console {
                    console.link(link);
                }
            }
            Msg::Console(said) => {
                if let Some(console) = &mut self.console {
                    console.take(said);
                }
            }
        }
        true
    }

    /// Sends the machine what the person did: false if it can no longer
    /// be sent.
    fn send(&self, messages: Vec<Vec<u8>>) -> bool {
        messages.into_iter().all(|m| self.out.send(m).is_ok())
    }

    /// What the terminal said. Ctrl+Q or the console's Close ends the view.
    fn input(&mut self, input: Input) -> bool {
        let (kind, desktop) = (self.kind, self.kind.is_desktop());
        // The footer's prompt, while open, takes what is typed.
        let typed = matches!(
            input,
            Input::Text(_) | Input::Paste(_) | Input::Key(_) | Input::Control(_)
        );
        if typed && self.console.as_mut().is_some_and(|c| c.key(&input)) {
            return true;
        }
        let messages = match input {
            Input::Quit => return false,
            Input::Overlong => {
                self.journal
                    .note("error: the paste is over 1 MB, and was not sent");
                vec![]
            }
            Input::Shown(id, answer) => {
                self.screen.answer(id, answer);
                return true;
            }
            Input::Pixels(on) => {
                self.pixels = on;
                self.looks = self.looks.told(on);
                return true;
            }
            Input::Focus(true) => return true,
            Input::Focus(false) => {
                if let Some(console) = &self.console {
                    console.left();
                }
                let_go(kind, &mut self.held)
            }
            Input::Text(text) => typing(kind, &text),
            Input::Paste(text) => {
                // A file dropped on the terminal may be installed.
                let left = match &mut self.console {
                    Some(console) => console.paste(&text),
                    None => Some(text),
                };
                match left {
                    None => vec![],
                    // As Limrun's viewer pastes on a Mac and a phone: on its
                    // clipboard, and pasted. Any text, at once.
                    Some(text) if kind == Kind::Macos => pasted(kind, &text).unwrap_or_else(|| {
                        self.journal
                            .note("error: the paste is over 256 KB, and was not sent");
                        vec![]
                    }),
                    // On a phone too, and a paste past one message's room is
                    // typed: in pieces.
                    Some(text) if !desktop => {
                        pasted(kind, &text).unwrap_or_else(|| typed_on_phone(&text))
                    }
                    // Windows, which Limrun's viewer pastes nothing on: typed.
                    Some(text) => {
                        if text.chars().nth(TYPED_MOST).is_some() {
                            self.journal.note(&format!(
                                "error: typed the first {TYPED_MOST} characters of the paste"
                            ));
                        }
                        typed_on_desktop(&text)
                    }
                }
            }
            Input::Key(key) => pressed(kind, Struck::Named(key), Mods::default()),
            Input::Control(c) => pressed(kind, Struck::Char(c), CTRL),
            Input::Chord(key, mods) => pressed(kind, key, mods),
            Input::Mouse {
                code,
                x,
                y,
                released,
            } => {
                let looks = self.looks;
                // A press or a pinch on the picture keeps the mouse the
                // machine's till its button comes up.
                let dragging = self.held.buttons != 0;
                let chrome = self.console.as_mut().map_or(Chrome::Picture, |c| {
                    c.mouse(code, looks.cell(x, y), released, dragging, looks.part(x, y))
                });
                match chrome {
                    Chrome::Picture => {
                        pointer(&looks, kind, &mut self.held, code, (x, y), released)
                    }
                    Chrome::Used => vec![],
                    Chrome::Home if desktop => vec![],
                    Chrome::Home => control::key(input::Key::Home.phone()).to_vec(),
                    // As Limrun's viewer taps: down, and up a moment later.
                    Chrome::Tap(x, y) => match self.looks.at(x, y) {
                        Some(point) => {
                            let out = self.out.clone();
                            std::thread::spawn(move || {
                                std::thread::sleep(TAP_HELD);
                                let _ = out.send(control::touch(Action::Up, point));
                            });
                            vec![control::touch(Action::Down, point)]
                        }
                        None => vec![],
                    },
                    Chrome::Quit => return false,
                }
            }
        };
        self.send(messages)
    }

    /// What the host said.
    fn host(&mut self, said: Said) -> bool {
        let (kind, desktop) = (self.kind, self.kind.is_desktop());
        // With the console, the host is a terminal: what it says goes the
        // way a terminal's input does, and a close is told back to it.
        if self.console.is_some() {
            let input = match said {
                Said::Mouse {
                    code,
                    x,
                    y,
                    released,
                } => Input::Mouse {
                    code,
                    x,
                    y,
                    released,
                },
                Said::Text(text) => Input::Text(text),
                Said::Focus(has) => Input::Focus(has),
                // Ctrl+Q closes, as in a terminal.
                Said::Keys(keys) => {
                    let goes_on = keys.into_iter().all(|key| match key {
                        Input::Control('q') => self.input(Input::Quit),
                        key => self.input(key),
                    });
                    if !goes_on {
                        self.closed();
                    }
                    return goes_on;
                }
                said => return self.hosted(said, kind, desktop),
            };
            let goes_on = self.input(input);
            if !goes_on {
                self.closed();
            }
            return goes_on;
        }
        self.hosted(said, kind, desktop)
    }

    /// Tells the host the person closed the view.
    fn closed(&self) {
        self.screen
            .write(format!("{}\n", serde_json::json!({ "says": "closed" })).into_bytes());
    }

    /// What the host said of its room and the picture, or of the device
    /// itself where there is no console.
    fn hosted(&mut self, said: Said, kind: Kind, desktop: bool) -> bool {
        let messages = match said {
            Said::Quit => return false,
            Said::Shown => {
                self.screen.answer(None, Ok(()));
                return true;
            }
            Said::Dropped => {
                self.screen.answer(None, Err("the host dropped it".into()));
                return true;
            }
            Said::Room {
                columns,
                rows,
                cell,
            } => {
                self.screen.room(columns, rows, cell);
                self.looks = self.looks.roomed(columns, rows, cell);
                if let Some(console) = &mut self.console {
                    let most = |n: u32| n.min(u32::from(u16::MAX)) as u16;
                    console.room(most(columns), most(rows), cell);
                }
                return true;
            }
            // The mouse is for the console; without it, pointers.
            // The mouse and the focus are for the console; without it,
            // pointers, and nothing.
            Said::Mouse { .. } | Said::Focus(_) => vec![],
            Said::Again => {
                self.screen.again();
                return true;
            }
            Said::Pointer {
                action,
                button,
                x,
                y,
                alt,
            } => self
                .looks
                .at(x, y)
                .map(|point| pointed(kind, &mut self.held, action, button, point, alt))
                .unwrap_or_default(),
            Said::Scroll { x, y, ticks } if desktop => self
                .looks
                .at(x, y)
                .map(|point| control::scroll(point, 0.0, ticks * WHEEL_PIXELS))
                .into_iter()
                .collect(),
            // A phone's finger is dragged a turn at a time.
            Said::Scroll { x, y, ticks } => match self.looks.at(x, y) {
                Some(point) => {
                    let turn = if ticks < 0.0 { -1 } else { 1 };
                    let turns = ticks.abs().round().clamp(1.0, 5.0) as usize;
                    (0..turns)
                        .flat_map(|_| wheel(kind, &mut self.held, point, 0, turn))
                        .collect()
                }
                None => vec![],
            },
            Said::Text(text) => typing(kind, &text),
            Said::Keys(keys) => {
                let mut messages = vec![];
                for key in keys {
                    messages.extend(match key {
                        Input::Key(key) => pressed(kind, Struck::Named(key), Mods::default()),
                        Input::Control(c) => pressed(kind, Struck::Char(c), CTRL),
                        Input::Chord(key, mods) => pressed(kind, key, mods),
                        Input::Text(text) => typing(kind, &text),
                        Input::Quit => return false,
                        _ => vec![],
                    });
                }
                messages
            }
        };
        self.send(messages)
    }
}

/// The picture's numbers, written to the log a second at a time.
#[derive(Default)]
struct Numbers {
    counts: Counts,
    last: Counts,
    then: Option<Instant>,
}

impl Numbers {
    fn tick(&mut self, journal: &Journal) {
        let then = *self.then.get_or_insert_with(Instant::now);
        if then.elapsed() < Duration::from_secs(1) {
            return;
        }
        let (now, last) = (&self.counts, &self.last);
        let shown = now.shown - last.shown;
        let each = |now: u64, last: u64, n: u64| (now - last) as f64 / n.max(1) as f64 / 1000.0;
        journal.quiet(&format!(
            "fps {:.0} prepare {:.1}ms terminal {:.1}ms end-to-end {:.0}ms refused {} unanswered {} {} {}",
            shown as f64 / then.elapsed().as_secs_f64(),
            each(now.prepare_us, last.prepare_us, shown),
            each(now.terminal_us, last.terminal_us, shown),
            each(now.delay_us, last.delay_us, now.delays - last.delays),
            now.refused,
            now.unanswered,
            now.size,
            now.refusal,
        ));
        (self.last, self.then) = (self.counts.clone(), Some(Instant::now()));
    }
}

/// The most times a lost connection is made again before giving up.
const TRIES: u32 = 6;

/// The times a first connection that showed nothing is made again: Limrun's
/// viewer connects three times in all, for a connection can fail for nothing
/// but the route it found.
const FIRST: u32 = 2;

/// Connects again, while the view runs, to a machine whose connection was
/// lost: `retry` says when. `lost` is told each time it is.
async fn keep_up(
    machine: &Machine,
    screen: &Screen,
    (pictures, input, asks): (
        &Notify,
        &mut UnboundedReceiver<Vec<u8>>,
        &mut UnboundedReceiver<serde_json::Value>,
    ),
    heard: &(dyn Fn(link::Heard) + Sync),
    lost: impl Fn(),
    log: &Journal,
) -> Result<(), String> {
    let (kind, id, reach) = (machine.kind, machine.id.clone(), machine.reach.clone());
    retry(
        (machine.url.clone(), machine.token.clone()),
        async |url: &str, token: &str| {
            let said = log.clone();
            // How it connects is for the log; the console says what people
            // need to know.
            let say = move |line: String| said.quiet(&line);
            link::run(url, token, screen, pictures, input, asks, heard, say).await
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
            lost();
        },
    )
    .await
}

/// Connects, and again when the connection is lost: after a wait, a second
/// and then twice as long each time up to sixteen, to wherever Limrun says it
/// streams now. It gives up after TRIES tries in a row that showed nothing,
/// after FIRST more when it never showed the machine, and when the machine is
/// gone; Limrun that cannot be reached is asked again.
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
        }
        // Given up on: a machine that never showed, there is nothing to go
        // back to.
        let (most, over) = if shown {
            (TRIES, "Over(GaveUp)")
        } else {
            (FIRST, "Over(NeverShown)")
        };
        if tries == most {
            told_reconnect("dropped", Some(how), over, tries, shown);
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
                lim::Again::Unreachable(why) if tries == most => {
                    told_reconnect("answered", Some("Unreachable"), over, tries, shown);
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
    screen: &Screen,
    clock: demo::Clock,
    mut input: UnboundedReceiver<Vec<u8>>,
    heard: &(dyn Fn(link::Heard) + Sync),
    log: &Journal,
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
                    heard(link::Heard::How(how));
                }
            }
            message = input.recv() => {
                let Some(message) = message else { return Ok(()) };
                let _ = viewer.control.send(&message, true);
            }
        }
    }
}

/// The most bytes of text a phone is sent in one message: a large paste
/// goes in pieces, never as one message past what the channel carries.
const TYPED_PIECE: usize = 300;

/// The most characters typed on a desktop, two to four messages each: past
/// it a paste is cut, never millions of keys.
const TYPED_MOST: usize = 10_000;
/// The most text a clipboard message carries: the control channel takes
/// messages of 256 KiB at most, and closes at a larger one (tried on an
/// iPhone, 2026-12-21). Limrun's viewer lets larger ones go.
const PASTED_MOST: usize = (256 << 10) - 14;

/// Text typed, as the machine takes it: from the terminal and from a host
/// alike.
fn typing(kind: Kind, text: &str) -> Vec<Vec<u8>> {
    if kind.is_desktop() {
        typed_on_desktop(text)
    } else {
        typed_on_phone(text)
    }
}

const CTRL: Mods = Mods {
    shift: false,
    alt: false,
    ctrl: true,
    cmd: false,
};

/// A key and the keys held with it, as Limrun's viewer sends them: to a
/// desktop each held key goes down first and up last; a phone takes Android's
/// code with what is held in its meta state, and Cmd or Ctrl and M is its
/// Menu key.
fn pressed(kind: Kind, key: Struck, mods: Mods) -> Vec<Vec<u8>> {
    if kind.is_desktop() {
        let (code, shift) = match key {
            Struck::Named(key) => (key.desktop(), false),
            Struck::Char(c) => match control::us_key(c) {
                Some(found) => found,
                None => return vec![],
            },
        };
        let held = [
            (mods.cmd, control::COMMAND),
            (mods.ctrl, control::CONTROL),
            (mods.alt, control::OPTION),
            (mods.shift || shift, control::SHIFT),
        ];
        let held: Vec<u16> = held.iter().filter(|h| h.0).map(|h| h.1).collect();
        return control::desktop_key(code, &held);
    }
    // Android's Menu key, as in Limrun's viewer; an iPhone has none.
    if kind == Kind::Android && key == Struck::Char('m') && (mods.cmd || mods.ctrl) {
        return control::key(PHONE_MENU).to_vec();
    }
    let code = match key {
        Struck::Named(key) => key.phone(),
        Struck::Char(c) => match phone_code(c) {
            Some(code) => code,
            None => return vec![],
        },
    };
    let meta = [
        (mods.shift, 1),
        (mods.alt, 2),
        (mods.ctrl, 0x1000),
        (mods.cmd, 0x10000),
    ];
    let meta = meta.iter().filter(|m| m.0).map(|m| m.1).sum();
    control::key_held(code, meta).to_vec()
}

/// Android's Menu key.
const PHONE_MENU: i32 = 82;

/// Android's code for the key a character is on, unshifted.
fn phone_code(c: char) -> Option<i32> {
    let at = |from: char| c as i32 - from as i32;
    Some(match c {
        'a'..='z' => 29 + at('a'),
        '0'..='9' => 7 + at('0'),
        ',' => 55,
        '.' => 56,
        ' ' => 62,
        '`' => 68,
        '-' => 69,
        '=' => 70,
        '[' => 71,
        ']' => 72,
        '\\' => 73,
        ';' => 74,
        '\'' => 75,
        '/' => 76,
        '*' => 17,
        '+' => 81,
        _ => return None,
    })
}

/// Text typed on a phone, in pieces of at most TYPED_PIECE bytes, each
/// whole characters.
fn typed_on_phone(text: &str) -> Vec<Vec<u8>> {
    let mut pieces = vec![];
    let mut rest = text;
    while !rest.is_empty() {
        let mut end = rest.len().min(TYPED_PIECE);
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        // A character longer than a piece still goes, whole.
        if end == 0 {
            end = rest.chars().next().map_or(rest.len(), char::len_utf8);
        }
        pieces.push(control::typed(&rest[..end]));
        rest = &rest[end..];
    }
    pieces
}

/// A paste, as Limrun's viewer sends it: on a Mac's clipboard, then Cmd+V;
/// on an iPhone's, which pastes it too. None when one message cannot carry it.
fn pasted(kind: Kind, text: &str) -> Option<Vec<Vec<u8>>> {
    (text.len() <= PASTED_MOST).then(|| {
        if kind.is_desktop() {
            let mut out = vec![control::clipboard(text, false)];
            out.extend(control::desktop_key(control::V, &[control::COMMAND]));
            out
        } else {
            vec![control::clipboard(text, true)]
        }
    })
}

/// Desktops take keys, not text. What a US keyboard lacks is left out, and
/// what is past TYPED_MOST.
fn typed_on_desktop(text: &str) -> Vec<Vec<u8>> {
    text.chars()
        .take(TYPED_MOST)
        .filter_map(control::us_key)
        .flat_map(|(code, shift)| {
            let held: &[u16] = if shift { &[control::SHIFT] } else { &[] };
            control::desktop_key(code, held)
        })
        .collect()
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
    /// The finger the wheel drags on a phone, while it scrolls.
    wheel: Option<Wheeling>,
}

/// A phone has no wheel: as in Limrun's viewer, the wheel drags a finger,
/// which lifts once the wheel stops.
struct Wheeling {
    /// Where the finger went down, and where it is.
    from: control::Point,
    at: control::Point,
    /// When the wheel last turned.
    turned: Instant,
}

/// How long the inspector's Tap holds its finger down, as Limrun's viewer does.
const TAP_HELD: Duration = Duration::from_millis(60);

/// A desktop's wheel: the pixels each turn scrolls.
const WHEEL_PIXELS: f32 = 60.0;
/// A phone's: the part of the screen each turn drags a finger.
const WHEEL_PART: f64 = 1.0 / 12.0;
/// How long the wheel rests before the finger lifts. Limrun's viewer waits as long.
const WHEEL_REST: Duration = Duration::from_millis(WHEEL_REST_MS);
const WHEEL_REST_MS: u64 = 150;

/// The wheel turned at a point of the device, `across` and `down` turns
/// (each -1, 0 or 1: up and left are less): what the device is sent.
fn wheel(kind: Kind, held: &mut Held, point: control::Point, across: i8, down: i8) -> Vec<Vec<u8>> {
    if kind.is_desktop() {
        let pixels = |turns: i8| f32::from(turns) * WHEEL_PIXELS;
        return vec![control::scroll(point, pixels(across), pixels(down))];
    }
    // A finger or a pinch is down already: the wheel leaves it be.
    if held.buttons != 0 || held.pinch.is_some() {
        return vec![];
    }
    let (w, h) = (f64::from(point.width), f64::from(point.height));
    // The content follows the finger: a turn down drags it up.
    let (dx, dy) = (
        -f64::from(across) * w * WHEEL_PART,
        -f64::from(down) * h * WHEEL_PART,
    );
    let moved = |p: control::Point| control::Point {
        x: (f64::from(p.x) + dx).clamp(0.0, w - 1.0) as i32,
        y: (f64::from(p.y) + dy).clamp(0.0, h - 1.0) as i32,
        ..p
    };
    let mut out = vec![];
    let now = Instant::now();
    let mut wheeling = match held.wheel.take() {
        Some(wheeling) => wheeling,
        None => {
            // Away from the edge it drags toward, so a turn has room.
            let middle = |v: i32, of: f64, moves: bool| {
                if moves {
                    f64::from(v).clamp(of * 0.2, of * 0.8) as i32
                } else {
                    v
                }
            };
            let from = control::Point {
                x: middle(point.x, w, dx.abs() > dy.abs()),
                y: middle(point.y, h, dy.abs() >= dx.abs()),
                ..point
            };
            out.push(control::touch(Action::Down, from));
            Wheeling {
                from,
                at: from,
                turned: now,
            }
        }
    };
    let mut to = moved(wheeling.at);
    if to == wheeling.at {
        // At the edge: the finger lifts, and goes down where it began.
        out.push(control::touch(Action::Up, wheeling.at));
        out.push(control::touch(Action::Down, wheeling.from));
        to = moved(wheeling.from);
    }
    out.push(control::touch(Action::Move, to));
    (wheeling.at, wheeling.turned) = (to, now);
    held.wheel = Some(wheeling);
    out
}

/// Lifts the wheel's finger once the wheel has rested, or `now` when asked.
fn wheel_rests(held: &mut Held, now: bool) -> Vec<Vec<u8>> {
    match held.wheel.take() {
        Some(w) if now || w.turned.elapsed() >= WHEEL_REST => {
            vec![control::touch(Action::Up, w.at)]
        }
        wheeling => {
            held.wheel = wheeling;
            vec![]
        }
    }
}

fn pointer(
    looks: &Looks,
    kind: Kind,
    held: &mut Held,
    code: u16,
    (x, y): (i32, i32),
    released: bool,
) -> Vec<Vec<u8>> {
    // Bits 4, 8 and 16 are Shift, Alt and Ctrl, 32 is a move, 64 the wheel:
    // 64 up, 65 down, 66 left, 67 right.
    if code & 64 != 0 {
        // As in Limrun's viewer: Ctrl and the wheel is a zoom, which no
        // machine takes, and Alt held on a phone is for its pinch.
        let alt = code & 8 != 0 && !kind.is_desktop();
        let Some(point) = looks.point(x, y, false).filter(|_| code & 16 == 0 && !alt) else {
            return vec![];
        };
        let turn = if code & 1 == 0 { -1 } else { 1 };
        let (across, down) = if code & 2 == 0 { (0, turn) } else { (turn, 0) };
        return wheel(kind, held, point, across, down);
    }
    let button = [1, 4, 2, 0][usize::from(code & 3)];
    let action = match (code & 32 != 0, released) {
        (true, _) => Action::Move,
        (_, true) => Action::Up,
        (_, false) => Action::Down,
    };
    let mut out = vec![];
    // What went down on the picture also comes up, wherever the mouse is,
    // even where the picture is being laid out again.
    let at = looks.point(x, y, held.buttons != 0);
    let at = if action == Action::Up {
        at.or(held.last)
    } else {
        at
    };
    if let Some(point) = at {
        out.extend(pointed(kind, held, action, button, point, code & 8 != 0));
    }
    out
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
    // A press ends the wheel's drag first, from a terminal or a host: its
    // finger is the same as a press's.
    let mut out = if action == Action::Down {
        wheel_rests(held, true)
    } else {
        vec![]
    };
    out.extend(step(kind, held, action, button, point, alt, &mut said));
    if !kind.is_desktop() {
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
    let mut out = wheel_rests(held, true);
    let Some(point) = held.last else {
        return out;
    };
    let mut said = vec![];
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
    if !kind.is_desktop() {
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
    let desktop = kind.is_desktop();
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
            // Other buttons do nothing to a finger, but are held: pressed
            // again, they come up first, once.
            Action::Down => {
                held.buttons |= button;
                vec![]
            }
            Action::Up => {
                held.buttons &= !button;
                vec![]
            }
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
    fn keys_held_with_others_reach_a_machine_as_limruns_viewer_sends_them() {
        let (code, _) = control::us_key('c').unwrap();
        let copy = control::desktop_key(code, &[control::CONTROL]);
        assert_eq!(pressed(Kind::Macos, Struck::Char('c'), CTRL), copy);
        assert_eq!(pressed(Kind::Windows, Struck::Char('c'), CTRL), copy);
        // Cmd+Shift+S: Cmd down first, Shift, S, then up the other way.
        let mods = Mods {
            cmd: true,
            shift: true,
            ..Mods::default()
        };
        let (s, _) = control::us_key('s').unwrap();
        assert_eq!(
            pressed(Kind::Macos, Struck::Char('s'), mods),
            control::desktop_key(s, &[control::COMMAND, control::SHIFT])
        );
        // F5 alone, and Alt+F4.
        assert_eq!(
            pressed(Kind::Windows, Struck::Named(input::Key::F(4)), Mods::ALT),
            control::desktop_key(0x76, &[control::OPTION])
        );
        // A phone: Android's code, and what is held in its meta state.
        assert_eq!(
            pressed(Kind::Android, Struck::Char('c'), CTRL),
            control::key_held(31, 0x1000)
        );
        assert_eq!(
            pressed(Kind::Iphone, Struck::Named(input::Key::Left), mods),
            control::key_held(21, 0x10001)
        );
        assert_eq!(
            pressed(
                Kind::Android,
                Struck::Named(input::Key::F(12)),
                Mods::default()
            ),
            control::key(142)
        );
        // Cmd or Ctrl and M: the Menu key.
        assert_eq!(
            pressed(Kind::Android, Struck::Char('m'), CTRL),
            control::key(82)
        );
        assert!(pressed(Kind::Android, Struck::Char('é'), CTRL).is_empty());
        assert_eq!(typing(Kind::Android, "hi"), typed_on_phone("hi"));
        assert_eq!(typing(Kind::Macos, "hi"), typed_on_desktop("hi"));
    }

    #[test]
    fn a_paste_goes_on_a_mac_s_or_an_iphone_s_clipboard_whole_in_one_message() {
        let text = "dünya ✓ 日本語";
        let sent = pasted(Kind::Macos, text).unwrap();
        assert_eq!(sent[0], control::clipboard(text, false));
        assert_eq!(
            sent[1..],
            control::desktop_key(control::V, &[control::COMMAND])
        );
        // The largest is one message of 256 KiB, the most the channel takes.
        let most = "a".repeat(PASTED_MOST);
        assert_eq!(pasted(Kind::Macos, &most).unwrap()[0].len(), 256 << 10);
        assert!(pasted(Kind::Macos, &"a".repeat(PASTED_MOST + 1)).is_none());
        // An iPhone's clipboard takes it, and pastes it.
        assert_eq!(
            pasted(Kind::Iphone, text),
            Some(vec![control::clipboard(text, true)])
        );
    }

    #[test]
    fn a_large_paste_reaches_a_phone_in_pieces_of_whole_characters() {
        assert_eq!(typed_on_phone("hi"), [control::typed("hi")]);
        assert!(typed_on_phone("").is_empty());
        let text = "ş".repeat(400);
        let pieces = typed_on_phone(&text);
        assert_eq!(pieces.len(), 3);
        let mut joined = vec![];
        for piece in &pieces {
            assert!(piece.len() <= 5 + TYPED_PIECE, "{}", piece.len());
            joined.extend(&piece[5..]);
        }
        assert_eq!(String::from_utf8(joined).unwrap(), text);
        let keys = typed_on_desktop(&"a".repeat(TYPED_MOST + 5));
        assert_eq!(keys.len(), TYPED_MOST * control::desktop_key(4, &[]).len());
    }

    #[test]
    fn the_wheel_scrolls_a_desktop_both_ways_and_drags_a_phones_finger() {
        let mut held = Held::default();
        // A desktop scrolls, across and down.
        assert_eq!(
            wheel(Kind::Macos, &mut held, AT, -1, 0),
            [control::scroll(AT, -WHEEL_PIXELS, 0.0)]
        );
        assert_eq!(
            wheel(Kind::Windows, &mut held, AT, 0, 1),
            [control::scroll(AT, 0.0, WHEEL_PIXELS)]
        );
        assert!(held.wheel.is_none());
        // A phone: a finger goes down away from the top, where AT is, and
        // a turn down drags it up a twelfth of the screen.
        let from = Point { y: 524, ..AT };
        let step = 2622.0 * WHEEL_PART;
        let up = |p: Point, by: f64| Point {
            y: (f64::from(p.y) - by) as i32,
            ..p
        };
        let first = wheel(Kind::Iphone, &mut held, AT, 0, 1);
        assert_eq!(
            first,
            [
                control::touch(Action::Down, from),
                control::touch(Action::Move, up(from, step))
            ]
        );
        let second = wheel(Kind::Iphone, &mut held, AT, 0, 1);
        let twice = up(up(from, step), step);
        assert_eq!(second, [control::touch(Action::Move, twice)]);
        // Turned on to the top, it lifts and goes down where it began.
        let mut said = vec![];
        for _ in 0..8 {
            said = wheel(Kind::Iphone, &mut held, AT, 0, 1);
        }
        assert_eq!(said.len(), 3, "{said:?}");
        assert_eq!(said[1], control::touch(Action::Down, from));
        // It lifts only once the wheel rests.
        assert!(wheel_rests(&mut held, false).is_empty());
        held.wheel.as_mut().unwrap().turned -= WHEEL_REST;
        let at = held.wheel.as_ref().unwrap().at;
        assert_eq!(
            wheel_rests(&mut held, false),
            [control::touch(Action::Up, at)]
        );
        assert!(held.wheel.is_none());
        // Sideways it moves across, from the middle part of the width.
        let across = wheel(Kind::Android, &mut held, AT, 1, 0);
        let from = Point { x: 241, ..AT };
        let left = Point {
            x: (241.0 - 1206.0 * WHEEL_PART) as i32,
            ..AT
        };
        assert_eq!(
            across,
            [
                control::touch(Action::Down, from),
                control::touch(Action::Move, left)
            ]
        );
        // A press lifts it first, from a terminal or a host's pointer line.
        let pressed = pointed(Kind::Android, &mut held, Action::Down, 1, AT, false);
        assert_eq!(
            pressed,
            [
                control::touch(Action::Up, left),
                control::touch(Action::Down, AT)
            ]
        );
        assert!(held.wheel.is_none());
        // Closing lifts it too.
        let mut held = Held::default();
        wheel(Kind::Android, &mut held, AT, 0, 1);
        assert!(!let_go(Kind::Android, &mut held).is_empty());
        assert!(held.wheel.is_none());
        // A finger already down: the wheel leaves it be.
        let mut held = Held::default();
        pointed(Kind::Iphone, &mut held, Action::Down, 1, AT, false);
        assert!(wheel(Kind::Iphone, &mut held, AT, 0, 1).is_empty());
    }

    #[test]
    fn another_button_pressed_again_through_a_pinch_comes_up_once() {
        let mut held = Held::default();
        pointed(Kind::Iphone, &mut held, Action::Down, 2, AT, false);
        pointed(Kind::Iphone, &mut held, Action::Down, 1, AT, true);
        // Up and down again while the pinch goes on: it ends, and nothing
        // goes to the phone for it.
        assert!(pointed(Kind::Iphone, &mut held, Action::Up, 2, AT, false).is_empty());
        assert!(pointed(Kind::Iphone, &mut held, Action::Down, 2, AT, false).is_empty());
        assert!(pointed(Kind::Iphone, &mut held, Action::Down, 2, AT, false).is_empty());
        assert_eq!(held.buttons, 3);
        let up = pointed(Kind::Iphone, &mut held, Action::Up, 1, AT, false);
        assert_eq!(up.len(), 1, "the pinch's fingers come up");
    }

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
        // The right button is still down, and comes up as nothing.
        assert_eq!(held.buttons, 2);
        assert!(pointed(Kind::Iphone, &mut held, Action::Up, 2, AT, false).is_empty());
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

    // The specs, and limtui's runs checked against them.

    use spock_trace::{Spec, Trace};

    const FINGERS: Spec<'static> = Spec::new("spec/fingers.spock", Some("limtui"));
    const RECONNECT: Spec<'static> = Spec::new("spec/reconnect.spock", Some("limtui"));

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
    fn as_limtui_was_its_fingers_break_the_spec() {
        // The same run against limtui before it recovered: the check has teeth.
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
        // Never shown: tried FIRST more times, as Limrun's viewer does, and
        // then nothing to go back to.
        let first = (0..=FIRST).map(|_| failed()).collect();
        let (ended, waits, trace) =
            reconnected(first, (0..FIRST).map(|_| streams()).collect()).await;
        assert_eq!(ended, Err("nothing".into()));
        assert_eq!(waits, [1, 2]);
        RECONNECT.assert_conforms(&trace);
        // A first connection that fails, and one that shows the machine.
        let (ended, _, trace) = reconnected(vec![failed(), Ok(())], vec![streams()]).await;
        assert_eq!(ended, Ok(()));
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
    async fn as_limtui_was_a_failed_first_connection_ended_it() {
        let (_, _, trace) = reconnected(vec![failed(), Ok(())], vec![streams()]).await;
        let before = spock_trace::check("spec/reconnect.spock", Some("gave_up_at_once"), &trace);
        assert!(
            before.is_err(),
            "the run should not match the old behaviour"
        );
    }

    #[tokio::test]
    async fn as_limtui_was_no_network_ended_it() {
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
