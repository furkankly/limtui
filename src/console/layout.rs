//! Where the console's parts go in the terminal: the header, the picture,
//! the inspector and the footer, as room allows.

use super::*;

/// Where each part is, in cells. With no console all but the picture are
/// empty.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(super) struct Parts {
    pub(super) header: Rect,
    pub(super) stage: Rect,
    /// The stage less a margin: the room the picture is fitted in.
    pub(super) picture: Rect,
    pub(super) inspector: Rect,
    pub(super) footer: Rect,
}

/// `inspector`: its width, or 0 for none.
pub(super) fn parts(area: Rect, inspector: u16) -> Parts {
    if area.width < SMALLEST.0 || area.height < SMALLEST.1 {
        return Parts {
            stage: area,
            picture: area,
            ..Parts::default()
        };
    }
    let inspect = if inspector > 0 && area.width >= INSPECTOR_FROM {
        inspector.min(area.width / 2)
    } else {
        0
    };
    let [body, footer] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(FOOTER)]).areas(area);
    let [header, below] =
        Layout::vertical([Constraint::Length(HEADER), Constraint::Min(0)]).areas(body);
    let [stage, inspector] =
        Layout::horizontal([Constraint::Min(0), Constraint::Length(inspect)]).areas(below);
    Parts {
        header,
        stage,
        picture: stage.inner(Margin::new(2, 1)),
        inspector,
        footer,
    }
}

/// The picture's shape, and a cell's size in pixels: what a picture fitted
/// in a part of the terminal comes to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Fit {
    pub(super) shape: (u32, u32),
    pub(super) cell: (u32, u32),
}

impl Fit {
    /// The scale of the picture fitted in `room`.
    pub(super) fn scale(&self, room: Rect) -> f64 {
        let along = |cells: u16, cell: u32, size: u32| {
            f64::from(cells) * f64::from(cell) / f64::from(size.max(1))
        };
        along(room.width, self.cell.0, self.shape.0).min(along(
            room.height,
            self.cell.1,
            self.shape.1,
        ))
    }
}

/// How much of its size the picture may give up for a panel: a tall phone
/// in a narrow pane would rather be large.
pub(super) const GIVEN_UP: f64 = 0.1;

/// The parts, with the inspector shown as asked or, where not asked, where
/// the picture stays nearly as large beside it.
pub(super) fn arrange(area: Rect, inspector: Option<bool>, width: u16, fit: Option<Fit>) -> Parts {
    let largest = parts(area, 0).picture;
    let keeps = |p: Parts| {
        fit.is_none_or(|fit| fit.scale(p.picture) >= (1.0 - GIVEN_UP) * fit.scale(largest))
    };
    let inspector = inspector.unwrap_or_else(|| keeps(parts(area, width)));
    parts(area, if inspector { width } else { 0 })
}
