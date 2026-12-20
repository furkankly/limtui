//! Lines that stream in: the app's output and the device's log, wrapped,
//! with their web addresses, and the events done on the device.

use super::*;

/// Lines of `text` at most `room` wide, the way the events wrap.
pub(super) fn lines_of(text: &str, room: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    wrapped(&chars, room.max(4))
        .into_iter()
        .map(|part| part.iter().collect())
        .collect()
}

/// A wrapped line, and the web addresses on it: the columns each takes,
/// and the whole address.
pub(super) struct Piece {
    pub(super) line: Line<'static>,
    pub(super) links: Vec<(u16, u16, String)>,
}

impl Piece {
    pub(super) fn plain(line: Line<'static>) -> Self {
        Self {
            line,
            links: vec![],
        }
    }
}

/// Lines cut to `width`, what runs on indented under them, each web address
/// in them underlined.
pub(super) fn pieces(lines: &[impl AsRef<str>], width: usize) -> Vec<Piece> {
    let fg = |c: Color| Style::new().fg(c);
    let room = width.saturating_sub(2).max(4);
    let mut all = vec![];
    for line in lines {
        let line = line.as_ref();
        let chars: Vec<char> = line.chars().collect();
        let found = urls(line);
        for (n, chunk) in chars.chunks(room).enumerate() {
            let from = n * room;
            let (indent, style) = if n == 0 {
                (0, fg(TEXT))
            } else {
                (2, fg(MUTED))
            };
            let mut spans = vec![Span::raw(" ".repeat(indent))];
            let mut links = vec![];
            let mut at = 0;
            for (start, end, url) in &found {
                let (s, e) = ((*start).max(from), (*end).min(from + chunk.len()));
                if s >= e {
                    continue;
                }
                let (s, e) = (s - from, e - from);
                spans.push(Span::styled(chunk[at..s].iter().collect::<String>(), style));
                let link = fg(ACCENT).add_modifier(Modifier::UNDERLINED);
                spans.push(Span::styled(chunk[s..e].iter().collect::<String>(), link));
                links.push(((indent + s) as u16, (indent + e) as u16, url.clone()));
                at = e;
            }
            spans.push(Span::styled(chunk[at..].iter().collect::<String>(), style));
            all.push(Piece {
                line: Line::from(spans),
                links,
            });
        }
    }
    all
}

/// The newest pieces that fit in `area`, the newest at the bottom; the web
/// addresses shown open with a click.
pub(super) fn show_pieces(f: &mut Frame, pieces: Vec<Piece>, area: Rect, drawn: &mut Drawing) {
    let skip = pieces.len().saturating_sub(area.height.into());
    for (n, piece) in pieces.into_iter().skip(skip).enumerate() {
        let y = area.y + n as u16;
        f.render_widget(piece.line, Rect::new(area.x, y, area.width, 1));
        for (from, to, url) in piece.links {
            let x = area.x + from;
            let width = to.min(area.width).saturating_sub(from);
            if width > 0 {
                drawn.link(Rect::new(x, y, width, 1), Opens::Url(url));
            }
        }
    }
}

/// The Console tab: one app's output, as Limrun's, and the apps to choose.
pub(super) fn app_output(
    f: &mut Frame,
    ui: &Ui,
    side: Option<&Side>,
    area: Rect,
    drawn: &mut Drawing,
) {
    let fg = |c: Color| Style::new().fg(c);
    let Some(side) = side else {
        return;
    };
    if area.height < 3 {
        return;
    }
    let installed = side.listed();
    let (watching, output, ended) = side.output(usize::from(area.height) * 4);
    let name_of = |id: &str| {
        installed
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|apps| apps.iter().find(|a| a.id == id))
            .map_or(id.to_owned(), |a| a.name.clone())
    };
    // What is watched, to choose another, on the right; Clear on the left.
    let width = usize::from(area.width);
    let chosen = watching.map_or("Watch an app…".to_owned(), name_of);
    let room = width.saturating_sub(14).max(6);
    let chosen: String = chosen.chars().take(room).collect();
    let pick = format!(" {chosen} ▾ ");
    let pick_width = Line::raw(pick.as_str()).width() as u16;
    let at = Rect::new(
        area.right().saturating_sub(pick_width),
        area.y,
        pick_width.min(area.width),
        1,
    );
    let lit = ui.choosing || ui.hover == Some(Hit::Pick);
    f.render_widget(
        Span::styled(pick, fg(TEXT).bg(if lit { SELECTED } else { PAGE })),
        at,
    );
    drawn.hits.push((at, Hit::Pick));
    let clear = Rect::new(area.x, area.y, 1, 1);
    f.render_widget(
        Span::styled(
            "⊘",
            fg(if ui.hover == Some(Hit::Clear) {
                TEXT
            } else {
                MUTED
            }),
        ),
        clear,
    );
    drawn.hits.push((clear, Hit::Clear));
    f.render_widget(
        Span::styled(" App output", fg(MUTED)),
        Rect::new(area.x + 1, area.y, 11.min(area.width.saturating_sub(1)), 1),
    );
    let list = Rect {
        y: area.y + 2,
        height: area.height - 2,
        ..area
    };
    if ui.choosing || watching.is_none() {
        let apps = match installed {
            None => {
                let asking = Line::styled("Asking the device for its apps…", fg(FAINT));
                f.render_widget(asking, list);
                return;
            }
            Some(Err(why)) => {
                let failed = Paragraph::new(Line::styled(
                    format!("The apps could not be listed: {why}"),
                    fg(STOPPED),
                ))
                .wrap(Wrap { trim: false });
                f.render_widget(failed, list);
                return;
            }
            Some(Ok(apps)) => apps,
        };
        let rows = usize::from(list.height);
        let from = ui.scroll.min(apps.len().saturating_sub(rows));
        for (n, app) in apps.iter().skip(from).take(rows).enumerate() {
            let at = Rect::new(list.x, list.y + n as u16, list.width, 1);
            let name: String = app.name.chars().take(width.saturating_sub(2)).collect();
            let spare = width.saturating_sub(name.chars().count() + 3);
            let id: String = app.id.chars().take(spare).collect();
            let line = Line::from(vec![
                Span::styled(if app.yours { "● " } else { "  " }, fg(color(CHOSEN))),
                Span::styled(name, fg(TEXT)),
                Span::styled(format!(" {id}"), fg(FAINT)),
            ]);
            let hovered = ui.hover == Some(Hit::Row(drawn.rows.len()));
            let style = if hovered {
                Style::new().bg(SELECTED)
            } else {
                Style::new()
            };
            f.render_widget(Paragraph::new(line).style(style), at);
            drawn.row(at, app.id.clone());
        }
        if apps.is_empty() {
            f.render_widget(Line::styled("The device lists no apps.", fg(FAINT)), list);
        }
        return;
    }
    // Its output, each line wrapped, the newest at the bottom.
    let mut shown = pieces(&output, width);
    let mut say = |text: &str, style: Style| {
        let lines = lines_of(text, width);
        shown.extend(
            lines
                .into_iter()
                .map(|l| Piece::plain(Line::styled(l, style))),
        );
    };
    if output.is_empty() {
        say(
            "Nothing yet. What the app logs shows here as it runs.",
            fg(FAINT),
        );
    }
    if let Some(why) = ended {
        say(&format!("Its output ended: {why}"), fg(STOPPED));
    }
    let count = output.len();
    let room = Rect {
        height: list.height.saturating_sub(1),
        ..list
    };
    show_pieces(f, shown, room, drawn);
    let messages = format!(
        "{count} {}",
        if count == 1 { "message" } else { "messages" }
    );
    f.render_widget(
        Line::styled(messages, fg(FAINT)),
        Rect::new(list.x, list.bottom() - 1, list.width, 1),
    );
}

/// The newest events that fit in `rows`, oldest first: each its time, then
/// its words from a capital, wrapped under them.
pub(super) fn events(events: &[journal::Event], width: u16, rows: u16) -> Vec<Line<'static>> {
    let fg = |c: Color| Style::new().fg(c);
    let mut lines = vec![];
    for e in events.iter().rev() {
        let indent = e.at.chars().count() + 1;
        let room = usize::from(width).saturating_sub(indent).max(8);
        let mut chars = e.text.chars();
        let first = chars.next().map(|c| c.to_uppercase().to_string());
        let text: Vec<char> = (first.unwrap_or_default() + chars.as_str())
            .chars()
            .collect();
        let style = fg(if e.error { STOPPED } else { TEXT });
        let mut own: Vec<Line> = wrapped(&text, room)
            .into_iter()
            .enumerate()
            .map(|(n, part)| {
                let at = if n == 0 {
                    format!("{} ", e.at)
                } else {
                    " ".repeat(indent)
                };
                Line::from(vec![
                    Span::styled(at, fg(FAINT)),
                    Span::styled(part.iter().collect::<String>(), style),
                ])
            })
            .collect();
        if lines.len() + own.len() > usize::from(rows) {
            break;
        }
        own.reverse();
        lines.extend(own);
    }
    lines.reverse();
    lines
}

/// `text` in lines of at most `room`, broken after a space or a `/` where
/// one is in the second half of the line, else where the line is full.
pub(super) fn wrapped(text: &[char], room: usize) -> Vec<&[char]> {
    let mut lines = vec![];
    let mut rest = text;
    while rest.len() > room {
        let at = rest[room / 2..room]
            .iter()
            .rposition(|c| *c == ' ' || *c == '/')
            .map_or(room, |i| room / 2 + i + 1);
        lines.push(&rest[..at]);
        rest = &rest[at..];
    }
    lines.push(rest);
    lines
}
