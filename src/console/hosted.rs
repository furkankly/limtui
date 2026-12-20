//! The console in a host's pane (`--pipe`), as in a terminal: drawn the same
//! by the same code, and only handed over differently. What a terminal is
//! sent as cells and escape sequences, a host is told as lines: the drawing
//! as rows of styled text, and the clipboard and notices as asks of its own.
//! Nothing a host cannot do is drawn otherwise here: the console says so in
//! its own words where they differ.

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::{Buffer, CellDiffOption};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use ratatui::text::Span;
use serde_json::{Value, json};

use crate::theme::STAGE;

/// The console's drawing for a host: kept in memory, and told whole.
pub(super) type Hosted = Terminal<TestBackend>;

pub(super) fn hosted(size: (u16, u16)) -> Option<Hosted> {
    Terminal::new(TestBackend::new(size.0, size.1)).ok()
}

/// What the host paints: each row as runs of one style, `[text, fg, bg,
/// flags]`, the colours `#rrggbb` or null for the host's own, the flags 1
/// bold and 2 underlined. Cells left to the picture are the stage's colour,
/// for the picture to lie on. `mark`: where limtui's mark goes.
pub(super) fn chrome(buffer: &Buffer, mark: Option<Rect>) -> String {
    let area = buffer.area;
    let stage = Color::Rgb(STAGE.0, STAGE.1, STAGE.2);
    let rows: Vec<Value> = (area.top()..area.bottom())
        .map(|y| {
            let mut runs: Vec<(String, Color, Color, u8)> = vec![];
            // Cells a wide character covers, after its own.
            let mut covered = 0;
            for x in area.left()..area.right() {
                if covered > 0 {
                    covered -= 1;
                    continue;
                }
                let cell = &buffer[(x, y)];
                let (text, fg, bg, flags) = if cell.diff_option == CellDiffOption::Skip {
                    (" ", Color::Reset, stage, 0)
                } else {
                    let mut flags = 0;
                    if cell.modifier.contains(Modifier::BOLD) {
                        flags |= 1;
                    }
                    if cell.modifier.contains(Modifier::UNDERLINED) {
                        flags |= 2;
                    }
                    (cell.symbol(), cell.fg, cell.bg, flags)
                };
                covered = Span::raw(text).width().saturating_sub(1);
                match runs.last_mut() {
                    Some(run) if (run.1, run.2, run.3) == (fg, bg, flags) => run.0 += text,
                    _ => runs.push((text.to_owned(), fg, bg, flags)),
                }
            }
            Value::from(
                runs.into_iter()
                    .map(|(text, fg, bg, flags)| json!([text, hex(fg), hex(bg), flags]))
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    let mark = mark.map(|m| json!({ "column": m.x, "row": m.y, "columns": m.width }));
    format!(
        "{}\n",
        json!({ "says": "chrome", "rows": rows, "mark": mark })
    )
}

/// limtui's mark, drawn at a cell's size: sent once a size, placed by each
/// drawing's `mark`.
pub(super) fn mark(cell: (u32, u32), columns: u16) -> String {
    let (pixels, width, height) = crate::logo::pixels(cell, columns);
    let line = json!({
        "says": "mark", "rgba": crate::screen::base64(&pixels),
        "width": width, "height": height, "columns": columns,
    });
    format!("{line}\n")
}

/// Text for the host to put on this computer's clipboard.
pub(super) fn copy(text: &str) -> String {
    format!("{}\n", json!({ "says": "copy", "text": text }))
}

/// A notice for the host to show.
pub(super) fn notice(title: &str, text: &str) -> String {
    format!(
        "{}\n",
        json!({ "says": "notice", "title": title, "text": text })
    )
}

fn hex(color: Color) -> Value {
    match color {
        Color::Rgb(r, g, b) => json!(format!("#{r:02x}{g:02x}{b:02x}")),
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Style;

    #[test]
    fn a_drawing_is_told_as_rows_of_runs_and_the_pictures_cells_as_the_stage() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 6, 2));
        let ink = Style::new().fg(Color::Rgb(0x1b, 0x1b, 0x1b));
        buffer.set_string(0, 0, "ab", ink.bg(Color::Rgb(0xff, 0xff, 0xff)));
        buffer.set_string(2, 0, "c", ink.add_modifier(Modifier::BOLD));
        // A wide character takes two cells, and is told once.
        buffer.set_string(3, 0, "界", ink);
        buffer[(0, 1)].set_diff_option(CellDiffOption::Skip);
        let line: Value =
            serde_json::from_str(&chrome(&buffer, Some(Rect::new(2, 0, 3, 1)))).unwrap();
        assert_eq!(line["says"], "chrome");
        assert_eq!(
            line["rows"][0],
            json!([
                ["ab", "#1b1b1b", "#ffffff", 0],
                ["c", "#1b1b1b", null, 1],
                ["界", "#1b1b1b", null, 0],
                [" ", null, null, 0]
            ])
        );
        assert_eq!(line["rows"][1][0], json!([" ", null, "#efede8", 0]));
        assert_eq!(line["rows"][1][1], json!(["     ", null, null, 0]));
        assert_eq!(line["mark"], json!({ "column": 2, "row": 0, "columns": 3 }));
    }

    #[test]
    fn the_mark_and_the_asks_are_lines_of_their_own() {
        let mark: Value = serde_json::from_str(&mark((10, 20), 3)).unwrap();
        assert_eq!(
            (mark["width"].clone(), mark["height"].clone()),
            (json!(30), json!(20))
        );
        assert_eq!(
            mark["rgba"].as_str().unwrap().len(),
            (30 * 20 * 4usize).div_ceil(3) * 4
        );
        let copied: Value = serde_json::from_str(&copy("a \"b\"")).unwrap();
        assert_eq!(copied, json!({ "says": "copy", "text": "a \"b\"" }));
        let said: Value = serde_json::from_str(&notice("App crashed", "x")).unwrap();
        assert_eq!(said["says"], "notice");
    }
}
