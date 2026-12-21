//! What the person does in the console: keys, pastes and files dropped on
//! the terminal, and the mouse.

use super::*;

impl Console {
    /// Keys, while the footer's prompt is open: whether it took them.
    pub fn key(&mut self, input: &Input) -> bool {
        let ui = &mut self.ui;
        let Some(prompt) = ui.prompt.as_mut() else {
            return false;
        };
        match input {
            Input::Text(text) => prompt.push_str(text),
            Input::Paste(text) => prompt.push_str(text.lines().next().unwrap_or("")),
            Input::Key(Key::Backspace) => {
                prompt.pop();
            }
            Input::Control('u') => prompt.clear(),
            Input::Key(Key::Escape) => ui.prompt = None,
            Input::Key(Key::Enter) => {
                let said = ui.prompt.take().unwrap_or_default();
                self.open(&said);
            }
            _ => {}
        }
        self.redraw = true;
        true
    }

    /// Something pasted: taken when the prompt is open, or when it is a
    /// file this machine installs, dropped on the terminal. What is left is
    /// the machine's, to type; an iPhone's clipboard gets it too.
    pub fn paste(&mut self, text: &str) -> Option<String> {
        if self.ui.prompt.is_some() {
            self.key(&Input::Paste(text.to_owned()));
            return None;
        }
        match dropped(text).filter(|p| p.exists()) {
            Some(path) if self.about.installs(&path) => {
                self.install(path);
                None
            }
            _ => {
                if let Some(clipboard) = &self.clipboard {
                    clipboard.paste(text);
                }
                Some(text.to_owned())
            }
        }
    }

    /// The terminal's window lost the front: what was copied on an iPhone
    /// since is copied here too, to be pasted elsewhere. An iPhone says
    /// nothing of its clipboard by itself.
    pub fn left(&self) {
        if let Some(clipboard) = &self.clipboard {
            clipboard.left();
        }
    }

    /// The mouse at a cell, and where it is on the device's screen, in parts
    /// of it. `dragging`: a button went down on the picture, and the machine
    /// has the mouse till it comes up.
    pub fn mouse(
        &mut self,
        code: u16,
        (column, row): (i32, i32),
        released: bool,
        dragging: bool,
        part: Option<(f64, f64)>,
    ) -> Chrome {
        if dragging {
            return Chrome::Picture;
        }
        let inside = |r: &Rect| {
            (i32::from(r.x)..i32::from(r.right())).contains(&column)
                && (i32::from(r.y)..i32::from(r.bottom())).contains(&row)
        };
        // The left button going down; not a move, nor the wheel.
        let pressed = code & (32 | 64) == 0 && code & 3 == 0 && !released;
        let ui = &mut self.ui;
        if ui.sizing {
            if released {
                ui.sizing = false;
            } else {
                let right = i32::from(ui.size.0);
                // A terminal made narrow mid-drag leaves no room to widen.
                let narrowest = i32::from(NARROWEST);
                let wide = (right - column).clamp(narrowest, (right / 2).max(narrowest));
                ui.inspector_width = wide as u16;
            }
            self.redraw = true;
            return Chrome::Used;
        }
        let on_picture = inside(&ui.parts.picture);
        let hit = if on_picture {
            None
        } else {
            ui.hits.iter().find(|(r, _)| inside(r)).map(|(_, hit)| *hit)
        };
        if ui.hover != hit {
            ui.hover = hit;
            self.redraw = true;
        }
        if on_picture && ui.inspect.on {
            // Pointing at elements, not using the device.
            let inspect = &mut ui.inspect;
            inspect.pointer = part;
            let before = (inspect.hovered, inspect.chosen);
            inspect.hover();
            if pressed {
                inspect.chosen = inspect.hovered;
                inspect.chosen_at = part.filter(|_| inspect.chosen.is_some());
                ui.tab = Tab::Element;
            }
            if before != (ui.inspect.hovered, ui.inspect.chosen) {
                self.marked();
            }
            return Chrome::Used;
        }
        if on_picture {
            return Chrome::Picture;
        }
        // The wheel scrolls a list in the inspector, up and down only.
        if code & 64 != 0 && code & 2 == 0 && !released && inside(&ui.parts.inspector) {
            ui.scroll = if code & 1 == 0 {
                ui.scroll.saturating_sub(3)
            } else {
                ui.scroll + 3
            };
            self.redraw = true;
            return Chrome::Used;
        }
        if !pressed {
            return Chrome::Used;
        }
        match hit {
            Some(Hit::Home) => return Chrome::Home,
            Some(Hit::Close) => return Chrome::Quit,
            Some(Hit::Screenshot) => {
                let name = format!("limtui-{}-{}.png", self.about.id, journal::stamp());
                self.screen.screenshot(unused(place(&name)));
            }
            Some(Hit::Inspector) => ui.inspector = Some(ui.parts.inspector.width == 0),
            Some(Hit::Tab(tab)) => {
                if ui.tab != tab {
                    (ui.scroll, ui.choosing) = (0, false);
                }
                ui.tab = tab;
                self.opened(tab);
            }
            Some(Hit::Connect) => {
                ui.connect = !ui.connect;
                if ui.connect {
                    ui.tab = Tab::Connect;
                    // Shown, as Limrun's dialog is.
                    if ui.parts.inspector.width == 0 && ui.size.0 >= INSPECTOR_FROM {
                        ui.inspector = Some(true);
                    }
                } else if ui.tab == Tab::Connect {
                    ui.tab = Tab::Stats;
                }
            }
            Some(Hit::Pick) => {
                (ui.choosing, ui.scroll) = (!ui.choosing, 0);
            }
            Some(Hit::Clear) => {
                if let Some(side) = &mut self.side {
                    side.clear_output();
                }
            }
            Some(Hit::AllApps) => ui.measured = None,
            Some(Hit::Link(n)) => {
                if let Some(opens) = ui.links.get(n).cloned()
                    && let Err(e) = open_here(&opens)
                {
                    self.flash(&format!("error: could not open it: {e}"));
                }
            }
            Some(Hit::Save) => {
                let tab = ui.tab;
                self.save_tab(tab);
            }
            Some(Hit::Row(n)) => {
                let Some(row) = ui.rows.get(n).cloned() else {
                    return Chrome::Used;
                };
                match ui.tab {
                    Tab::Console => {
                        (ui.choosing, ui.scroll) = (false, 0);
                        if let Some(side) = &mut self.side {
                            side.watch(&row);
                        }
                    }
                    Tab::Perf => (ui.measured, ui.scroll) = (Some(row), 0),
                    _ => {
                        if self.copy(&row) {
                            self.flash("Copied the command");
                        } else {
                            self.flash("error: could not copy the command");
                        }
                    }
                }
            }
            Some(Hit::Edge) => ui.sizing = true,
            Some(Hit::Tap) => {
                if let Some((x, y)) = ui.inspect.chosen_at {
                    return Chrome::Tap(x, y);
                }
            }
            Some(hit @ (Hit::CopySelector | Hit::CopyId)) => {
                let element = ui
                    .inspect
                    .tree
                    .as_ref()
                    .zip(ui.inspect.chosen)
                    .and_then(|(tree, i)| tree.elements.get(i));
                let (text, what) = match (hit, element) {
                    (Hit::CopySelector, Some(e)) => (e.selector.clone(), "the selector"),
                    (_, Some(e)) => (Some(e.id.clone()), "the id"),
                    _ => (None, ""),
                };
                if let Some(text) = text.filter(|t| !t.is_empty()) {
                    if self.copy(&text) {
                        self.flash(&format!("Copied {what}"));
                    } else {
                        self.flash(&format!("error: could not copy {what}"));
                    }
                }
            }
            Some(Hit::Open) => {
                ui.prompt = if ui.prompt.is_some() {
                    None
                } else {
                    Some(String::new())
                };
            }
            Some(Hit::Back) => {
                for m in control::key(4) {
                    self.control(m);
                }
            }
            Some(Hit::Recents) => {
                for m in control::key(187) {
                    self.control(m);
                }
            }
            Some(Hit::Rotate) => {
                let sideways = !ui.turned;
                self.rotate(sideways);
            }
            Some(Hit::Inspect) => self.inspect(),
            Some(Hit::Sound) => self.sound(),
            Some(Hit::Record) => self.record(),
            None => {}
        }
        self.redraw = true;
        Chrome::Used
    }
}

/// A path as a terminal pastes a file dropped on it: plain, quoted, or with
/// its spaces escaped; `~` for home. None for more than one line.
pub(super) fn dropped(text: &str) -> Option<PathBuf> {
    let text = text.trim();
    if text.is_empty() || text.contains('\n') {
        return None;
    }
    let unquoted = ['\'', '"']
        .iter()
        .find_map(|q| text.strip_prefix(*q)?.strip_suffix(*q))
        .map(str::to_owned)
        .unwrap_or_else(|| {
            let mut out = String::new();
            let mut chars = text.chars();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    out.extend(chars.next());
                } else {
                    out.push(c);
                }
            }
            out
        });
    let path = match unquoted.strip_prefix("~/") {
        Some(rest) => PathBuf::from(std::env::var_os("HOME")?).join(rest),
        None => PathBuf::from(unquoted),
    };
    (path.is_absolute() || path.exists()).then_some(path)
}
