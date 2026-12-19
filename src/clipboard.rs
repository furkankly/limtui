//! An iPhone's clipboard, kept in step with this computer's.
//!
//! An iPhone says nothing when its clipboard changes, so it is read when the
//! terminal's window loses the front, and what is new is copied here. A
//! paste is put on it. What it holds when the view opens is read first, so as
//! never to be copied: it is not new.
//!
//! Each is a call to the machine of a moment, done by one worker in the order
//! asked: a read asked after a paste sees the paste. Done on threads of their
//! own, a read could overtake the paste before it and copy here what the
//! iPhone held before. `spec/clipboard.spock` says what holds; this tells
//! its `spock::clipboard` trace.

use std::sync::mpsc::{Sender, channel};

use serde_json::{Value, json};

/// A device's clipboard.
pub trait Pasteboard: Send + Sync + 'static {
    fn get(&self) -> Result<String, String>;
    fn set(&self, text: &str) -> Result<(), String>;
}

impl<T: Pasteboard> Pasteboard for std::sync::Arc<T> {
    fn get(&self) -> Result<String, String> {
        (**self).get()
    }
    fn set(&self, text: &str) -> Result<(), String> {
        (**self).set(text)
    }
}

enum Ask {
    Put(String),
    Look,
}

pub struct Clipboard {
    asks: Sender<Ask>,
}

impl Clipboard {
    /// Reads what the device holds, then does what is asked, in order.
    /// `bring` copies what is new here.
    pub fn start(board: impl Pasteboard, bring: impl Fn(&str) + Send + 'static) -> Self {
        let (asks, asked) = channel();
        // The worker tells the same trace as the thread that made it.
        let dispatch = tracing::dispatcher::get_default(Clone::clone);
        std::thread::spawn(move || {
            tracing::dispatcher::with_default(&dispatch, || {
                let mut known: Option<String> = None;
                // A call that fails changes nothing, and tells nothing.
                if let Ok(text) = board.get() {
                    known.get_or_insert(text);
                    told("read", None, &known, None);
                }
                // What is asked meanwhile is taken in at once, so a look
                // with another right after it is seen as such.
                let mut waiting = std::collections::VecDeque::new();
                loop {
                    if waiting.is_empty() {
                        let Ok(ask) = asked.recv() else { break };
                        waiting.push_back(ask);
                    }
                    waiting.extend(asked.try_iter());
                    let Some(ask) = waiting.pop_front() else {
                        break;
                    };
                    match ask {
                        Ask::Look if matches!(waiting.front(), Some(Ask::Look)) => {
                            told("merge", None, &known, None);
                        }
                        Ask::Put(text) => {
                            if board.set(&text).is_ok() {
                                known = Some(text.clone());
                                told("put_there", Some(&text), &known, None);
                            }
                        }
                        Ask::Look => {
                            let Ok(text) = board.get() else { continue };
                            // Never an empty clipboard over this computer's.
                            let fresh =
                                known.as_ref().is_some_and(|k| *k != text) && !text.is_empty();
                            known = Some(text.clone());
                            if fresh {
                                bring(&text);
                            }
                            told("look", None, &known, Some(fresh.then_some(text.as_str())));
                        }
                    }
                }
            });
        });
        Self { asks }
    }

    /// Text pasted into the view: on the device's clipboard too.
    pub fn paste(&self, text: &str) {
        // Told before it is asked, so the worker's line comes after it.
        told("paste", Some(text), &None, None);
        let _ = self.asks.send(Ask::Put(text.to_owned()));
    }

    /// The terminal's window lost the front: what was copied on the device
    /// since is wanted here.
    pub fn left(&self) {
        told("leave", None, &None, None);
        let _ = self.asks.send(Ask::Look);
    }
}

/// Tells the `spock::clipboard` trace a step, as `spec/clipboard.spock`
/// names it. `known` is left out for the steps that do not see it, and
/// `brought` for those that copy nothing here.
fn told(action: &str, text: Option<&str>, known: &Option<String>, brought: Option<Option<&str>>) {
    if !tracing::enabled!(target: "spock::clipboard", tracing::Level::INFO) {
        return;
    }
    let option = |t: Option<&str>| t.map_or(json!("None"), |t| json!({ "Some": t }));
    let mut state = serde_json::Map::new();
    if matches!(action, "read" | "put_there" | "look") {
        state.insert("known".into(), option(known.as_deref()));
    }
    if let Some(brought) = brought {
        state.insert("brought".into(), option(brought));
    }
    let state = Value::Object(state);
    match text {
        // As JSON, so a text that looks like a list stays a text.
        Some(text) => {
            let text = Value::String(text.to_owned());
            tracing::info!(target: "spock::clipboard", action, arg0 = %text, state = %state);
        }
        None => tracing::info!(target: "spock::clipboard", action, state = %state),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use spock_trace::{Spec, Trace};

    use super::*;

    const CLIPBOARD: Spec<'static> = Spec::new("spec/clipboard.spock", Some("ordered"));

    /// An iPhone's clipboard, slow to set as the machine is, that can lose its
    /// network.
    #[derive(Default)]
    struct Phone {
        holds: Mutex<String>,
        calls: Mutex<usize>,
        offline: Mutex<bool>,
    }

    impl Phone {
        fn holding(text: &str) -> Arc<Self> {
            let phone = Arc::new(Self::default());
            *phone.holds.lock().unwrap() = text.into();
            phone
        }

        fn called(&self) -> Result<(), String> {
            *self.calls.lock().unwrap() += 1;
            if *self.offline.lock().unwrap() {
                return Err("offline".into());
            }
            Ok(())
        }

        /// Waits till the worker has made `n` calls.
        fn after(&self, n: usize) {
            let since = Instant::now();
            while *self.calls.lock().unwrap() < n {
                assert!(
                    since.elapsed() < Duration::from_secs(5),
                    "the worker stopped"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    impl Pasteboard for Phone {
        fn get(&self) -> Result<String, String> {
            let holds = self.holds.lock().unwrap().clone();
            self.called().map(|()| holds)
        }

        fn set(&self, text: &str) -> Result<(), String> {
            // Long enough for a read to pass it.
            std::thread::sleep(Duration::from_millis(80));
            self.called()?;
            *self.holds.lock().unwrap() = text.into();
            Ok(())
        }
    }

    #[test]
    fn the_clipboard_spec_holds() {
        CLIPBOARD.assert_model_ok();
    }

    #[test]
    fn the_clipboard_follows_its_spec() {
        let trace = Trace::new();
        let _listening = spock_trace::tracing::capture_to(trace.clone());
        let state = json!({ "known": "None", "brought": "None" });
        tracing::info!(target: "spock::clipboard", event = "init", state = %state);
        let phone = Phone::holding("first");
        let brought = Arc::new(Mutex::new(vec![]));
        let copied = brought.clone();
        let clipboard = Clipboard::start(phone.clone(), move |text| {
            copied.lock().unwrap().push(text.to_owned());
        });
        // A paste, and the window left at once: the read waits for the paste.
        clipboard.paste("mine");
        clipboard.left();
        phone.after(3);
        // Copied on the iPhone: it comes here when the window is left.
        *phone.holds.lock().unwrap() = "other".into();
        clipboard.left();
        phone.after(4);
        clipboard.left();
        phone.after(5);
        // The window left again and again while a paste is put there: read
        // once for them.
        clipboard.paste("mine");
        clipboard.left();
        clipboard.left();
        phone.after(7);
        // No network: nothing changes.
        *phone.offline.lock().unwrap() = true;
        clipboard.left();
        phone.after(8);
        drop(clipboard);
        assert_eq!(*brought.lock().unwrap(), ["other"]);
        let matched = CLIPBOARD.assert_conforms(&trace);
        for action in ["read", "paste", "put_there", "leave", "look", "merge"] {
            assert!(
                matched.actions.contains(&format!("State::{action}")),
                "{action}"
            );
        }
    }
}
