//! What a view that fills this terminal needs, a machine's and a build's
//! alike: the terminal taken, raw and on a screen of its own; its keys and
//! mouse read on a thread; ratatui's drawing written in one go; and an end
//! when the view is told to stop.

use std::io::Write;

use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use ratatui::{Terminal, TerminalOptions, Viewport};
use tokio::signal::unix::{SignalKind, signal};

use crate::input::{self, Input};
use crate::screen::{self, Screen};

/// The terminal, taken for a view: raw, on its own screen. Given back when
/// dropped, its screen first.
pub struct Taken {
    _view: screen::View,
    _raw: screen::Raw,
}

pub fn take() -> Result<Taken, String> {
    let raw = screen::Raw::enter()?;
    Ok(Taken {
        _view: screen::View::open(),
        _raw: raw,
    })
}

/// Reads the terminal's keys and mouse on a thread of its own, giving each
/// to `each` while it takes them; `ended` once nothing more can be read.
pub fn read_keys(
    each: impl Fn(Input) -> bool + Send + 'static,
    ended: impl FnOnce() + Send + 'static,
) {
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut reader = input::Reader::new();
        while let Some(read) = reader.next(&mut stdin) {
            for input in read {
                if !each(input) {
                    return;
                }
            }
        }
        ended();
    });
}

/// Once the view is told to stop: a signal (a closed pane, window or
/// terminal), or `limtui close`, maybe asked before this listened.
pub async fn told_to_stop() {
    let kinds = [
        SignalKind::hangup(),
        SignalKind::terminate(),
        SignalKind::interrupt(),
    ];
    let mut signals: Vec<_> = kinds.into_iter().filter_map(|k| signal(k).ok()).collect();
    let each = signals.iter_mut().map(|s| Box::pin(s.recv()));
    tokio::select! {
        _ = futures_util::future::select_all(each) => {}
        () = crate::shown::asked_to_close().notified() => {}
    }
}

/// `told_to_stop` for a view with no runtime of its own: `then` runs on a
/// thread once it is told.
pub fn on_stop(then: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .build()
        else {
            return;
        };
        runtime.block_on(told_to_stop());
        then();
    });
}

/// The mouse at a cell: the terminal tells it in pixels, of cells of
/// `cell`, once asked to, and in cells before.
pub fn in_cells((x, y): (i32, i32), pixels: bool, (cw, ch): (u32, u32)) -> (i32, i32) {
    if pixels {
        (x / cw.max(1) as i32, y / ch.max(1) as i32)
    } else {
        (x, y)
    }
}

/// ratatui's terminal, drawn through `Held`, the size of the terminal.
pub type Tui = Terminal<CrosstermBackend<Held>>;

/// A `Tui` of `size` cells, written to `screen` where the picture is drawn
/// too, else straight to the terminal.
pub fn tui(size: (u16, u16), screen: Option<Screen>) -> Result<Tui, String> {
    Terminal::with_options(
        CrosstermBackend::new(Held(vec![], screen)),
        TerminalOptions {
            viewport: Viewport::Fixed(Rect::new(0, 0, size.0, size.1)),
        },
    )
    .map_err(|e| e.to_string())
}

/// Fits `tui` to the terminal, where its size changed from `size`: whether
/// it did, which is a full draw.
pub fn fit(tui: &mut Tui, size: &mut (u16, u16)) -> bool {
    let Some(now) = screen::size().filter(|s| s != size) else {
        return false;
    };
    *size = now;
    let _ = tui.resize(Rect::new(0, 0, now.0, now.1));
    true
}

/// What ratatui writes, held and written to the terminal in one go when it
/// flushes, so no picture lands in the middle of it: through the picture's
/// thread, where a view has one.
pub struct Held(Vec<u8>, Option<Screen>);

impl Write for Held {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.0.is_empty() {
            return Ok(());
        }
        let mut out = b"\x1b[?2026h".to_vec();
        out.append(&mut self.0);
        out.extend_from_slice(b"\x1b[?2026l");
        match &self.1 {
            Some(screen) => {
                screen.write(out);
                Ok(())
            }
            None => screen::write(&out),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mouse_is_found_in_cells_however_it_is_told() {
        assert_eq!(in_cells((25, 41), false, (10, 20)), (25, 41));
        assert_eq!(in_cells((25, 41), true, (10, 20)), (2, 2));
        // A terminal that has not said its cell yet divides by nothing.
        assert_eq!(in_cells((25, 41), true, (0, 0)), (25, 41));
    }
}
