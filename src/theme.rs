//! limtui's look, in its console and its build view: a warm light page,
//! white panels, Limrun's orange.

use ratatui::style::Color;

pub(crate) const PAGE: Color = Color::Rgb(0xF5, 0xF4, 0xF0);
pub(crate) const PANEL: Color = Color::Rgb(0xFF, 0xFF, 0xFF);
pub(crate) const STAGE: (u8, u8, u8) = (0xEF, 0xED, 0xE8);
pub(crate) const LINE: Color = Color::Rgb(0xE3, 0xE0, 0xD8);
pub(crate) const TEXT: Color = Color::Rgb(0x1B, 0x1B, 0x1B);
pub(crate) const MUTED: Color = Color::Rgb(0x6E, 0x6B, 0x66);
pub(crate) const FAINT: Color = Color::Rgb(0xA2, 0x9F, 0x98);
pub(crate) const ACCENT: Color = Color::Rgb(0xF0, 0x59, 0x2A);
pub(crate) const RUNNING: Color = Color::Rgb(0x1E, 0x9E, 0x5A);
pub(crate) const WAITING: Color = Color::Rgb(0xC9, 0x8A, 0x12);
pub(crate) const STOPPED: Color = Color::Rgb(0xC0, 0x39, 0x2B);
pub(crate) const SELECTED: Color = Color::Rgb(0xE9, 0xE6, 0xDF);

pub(crate) fn color((r, g, b): (u8, u8, u8)) -> Color {
    Color::Rgb(r, g, b)
}
