//! What the console does on the machine for the person: opening an
//! address, installing an app, recording, rotating, sound and saving a tab.

use super::*;

/// How long a close waits for a recording starting or being saved: `lim`
/// downloads it to save it.
pub const RECORDING_WAIT: Duration = Duration::from_secs(60);

/// How long saving a recording may take: `lim` stops it and downloads it.
pub(super) const SAVING_MOST: Duration = Duration::from_secs(300);

/// Stops a recording, by its id, and saves it in the saves folder.
pub(super) fn save(device: &Device, machine: &str, id: &str) -> (String, Option<PathBuf>) {
    let name = format!("limtui-{machine}-{}.mp4", journal::stamp());
    let path = unused(place(&name));
    let file = path.to_string_lossy();
    // Its own, by id: never a recording an agent started on the machine.
    // Bounded, as a close waits for it.
    let stop = ["record", "stop", id, "-o", file.as_ref()];
    match device.run_within(&stop, Some(SAVING_MOST)) {
        Ok(_) => (format!("Recording saved: {}", homely(&path)), Some(path)),
        Err(e) => (format!("error: could not save the recording: {e}"), None),
    }
}

impl Console {
    /// Runs a job on a thread of its own, said as busy in the footer till
    /// it is done: what it says then.
    pub(super) fn job(
        &mut self,
        busy: String,
        job: impl FnOnce(Device) -> String + Send + 'static,
    ) {
        let Some(device) = self.side.as_ref().map(Side::device) else {
            return;
        };
        self.ui.busy = Some(busy);
        self.redraw = true;
        let tell = self.tell.clone();
        std::thread::spawn(move || tell(Said::Done(job(device))));
    }

    /// What the prompt was given: a file to install, or a web address.
    pub(super) fn open(&mut self, said: &str) {
        let said = said.trim();
        if said.is_empty() {
            return;
        }
        if let Some(path) = dropped(said).filter(|p| p.exists()) {
            if self.about.installs(&path) {
                self.install(path);
            } else {
                self.flash(&format!("{} is no app for this machine", path.display()));
            }
            return;
        }
        if said.contains(char::is_whitespace) || !said.contains(['.', ':']) {
            self.flash(&format!("Neither a file here nor a web address: {said}"));
            return;
        }
        let url = if said.contains("://") {
            said.to_owned()
        } else {
            format!("https://{said}")
        };
        if self.about.phone() {
            if !self.ui.asking {
                self.flash(&format!(
                    "error: could not open {url}: the machine cannot be asked now"
                ));
                return;
            }
            self.ask(json!({ "type": "openUrl", "url": url }));
            self.flash(&format!("Opened {url}"));
            return;
        }
        self.job(format!("Opening {url}…"), move |device| {
            match device.open_on_desktop(&url) {
                Ok(()) => format!("Opened {url}"),
                Err(e) => format!("error: could not open {url}: {e}"),
            }
        });
    }

    pub(super) fn install(&mut self, path: PathBuf) {
        if self.side.is_none() {
            return;
        }
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        self.journal.note(&format!("installing {}", path.display()));
        self.job(format!("Installing {name}…"), move |device| {
            let file = path.to_string_lossy();
            match device.run(&["install", file.as_ref()]) {
                Ok(_) => format!("Installed {name}"),
                Err(e) => format!("error: could not install {name}: {e}"),
            }
        });
    }

    pub(super) fn record(&mut self) {
        let Some(device) = self.side.as_ref().map(Side::device) else {
            return;
        };
        if self.ui.recorder_busy {
            return;
        }
        self.ui.recorder_busy = true;
        let started = self.ui.recording.clone();
        self.ui.busy = Some(
            if started.is_some() {
                "Saving the recording…"
            } else {
                "Starting a recording…"
            }
            .to_owned(),
        );
        self.redraw = true;
        let (tell, machine) = (self.tell.clone(), self.about.id.clone());
        std::thread::spawn(move || match started {
            Some((id, _)) => {
                let (said, saved) = save(&device, &machine, &id);
                tell(Said::Saved(said, saved));
            }
            None => {
                // Named, so it is this view's to stop.
                let id = format!("limtui-{}-{}", std::process::id(), journal::stamp());
                let started = device.run(&["record", "start", id.as_str()]);
                tell(Said::Started(started.map(|_| id)));
            }
        });
    }

    /// The end of what a thread did: said in the footer.
    pub(super) fn done(&mut self, said: &str) {
        self.ui.busy = None;
        self.flash(said);
    }

    /// An iPhone turns a quarter at a time, by Limrun's message; Android,
    /// which closes its picture's control channel at that message, by its
    /// own setting, upright or on its side.
    pub(super) fn rotate(&mut self, sideways: bool) {
        if self.about.kind != Some(Kind::Android) {
            self.control(control::rotate());
            self.journal.note("turned the device");
            return;
        }
        let Some(device) = self.side.as_ref().map(Side::device) else {
            return;
        };
        // One turn at a time: clicks while one is asked are let go.
        if std::mem::replace(&mut self.ui.turning, true) {
            return;
        }
        let tell = self.tell.clone();
        std::thread::spawn(move || {
            let turn = if sideways { "1" } else { "0" };
            let done = device.shell(&format!(
                "settings put system accelerometer_rotation 0 && settings put system user_rotation {turn}"
            ));
            tell(Said::Turned(sideways, done.map(drop)));
        });
    }

    pub(super) fn sound(&mut self) {
        if !self.ui.asking {
            self.flash("error: the machine's sound cannot be asked for now");
            return;
        }
        self.ui.sound = !self.ui.sound;
        let on = self.ui.sound;
        self.ask(json!({ "type": "speakerAudio", "enabled": on }));
        self.flash(if on {
            "Sound on, through this computer's speakers"
        } else {
            "Sound off"
        });
    }

    pub(super) fn inspect(&mut self) {
        let ui = &mut self.ui;
        let on = !ui.inspect.on;
        ui.inspect = Inspecting {
            on,
            ..Inspecting::default()
        };
        ui.tab = if on { Tab::Element } else { Tab::Stats };
        // Shown, even where it was left out for room.
        if on && ui.parts.inspector.width == 0 {
            ui.inspector = Some(true);
        }
        self.marked();
    }

    /// Saves the tab shown to the saves folder: an app's output or the
    /// device's log, written on as it comes and followed in a split where
    /// the terminal makes one; the requests as a HAR file.
    pub(super) fn save_tab(&mut self, tab: Tab) {
        let here = saves();
        let stamp = journal::stamp();
        let (Some(side), id) = (&mut self.side, &self.about.id) else {
            return;
        };
        let (path, saved, what) = match tab {
            Tab::Console => {
                let Some(app) = side.output(0).0.map(str::to_owned) else {
                    self.flash("error: watch an app first");
                    return;
                };
                let path = unused(here.join(format!("limtui-{app}-{stamp}.log")));
                (
                    path.clone(),
                    side.save_output(&path),
                    format!("{app}'s output"),
                )
            }
            Tab::Logs => {
                let path = unused(here.join(format!("limtui-{id}-log-{stamp}.log")));
                (
                    path.clone(),
                    side.save_logs(&path),
                    "the device's log".to_owned(),
                )
            }
            Tab::Network => {
                let Some(api) = &self.api else {
                    return;
                };
                let path = unused(here.join(format!("limtui-{id}-{stamp}.har")));
                let count = api.requests().1.len();
                let saved = std::fs::write(&path, api.har());
                let said = match saved {
                    Ok(()) => format!("Saved {count} requests as HAR: {}", homely(&path)),
                    Err(e) => format!("error: could not save the requests: {e}"),
                };
                self.flash_to(&said, Opens::Folder(path));
                return;
            }
            _ => return,
        };
        if let Err(e) = saved {
            self.flash(&format!("error: could not save {what}: {e}"));
            return;
        }
        // Followed beside, where it can be searched and scrolled.
        let terminal = split::detect(&|name: &str| std::env::var(name).ok());
        let program = [
            "less".to_owned(),
            "+F".to_owned(),
            path.to_string_lossy().into(),
        ];
        let cwd = here.to_string_lossy();
        let followed = terminal
            .ok()
            .is_some_and(|t| t.open(split::Direction::Down, 40, &cwd, &program).is_ok());
        let said = if followed {
            format!("Saving {what}, followed below: {}", homely(&path))
        } else {
            format!("Saving {what}: {}", homely(&path))
        };
        self.flash_to(&said, Opens::File(path));
    }

    /// Starts what a tab shows, as it opens.
    pub(super) fn opened(&mut self, tab: Tab) {
        if let Some(side) = &mut self.side {
            match tab {
                Tab::Logs => side.logs(),
                Tab::Perf => side.perf(),
                Tab::Console => {
                    side.installed();
                }
                _ => {}
            }
        }
        if let (Tab::Network, Some(api)) = (tab, &mut self.api) {
            api.network();
        }
    }
}
