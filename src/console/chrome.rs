//! The console's frame: its header with the machine's name and buttons,
//! the inspector's tabs, and the footer.

use super::*;

/// Draws it all, and says where what can be clicked is.
pub(super) fn draw(
    f: &mut Frame,
    about: &About,
    ui: &Ui,
    seen: &Seen,
    side: Option<&Side>,
    api: Option<&Api>,
) -> Drawing {
    let p = ui.parts;
    let mut drawn = Drawing::default();
    let fg = |c: Color| Style::new().fg(c);
    if p.header.height > 0 {
        f.render_widget(Block::new().style(Style::new().bg(PAGE)), f.area());
        drawn.mark = header(f, about, ui, &mut drawn.hits);
        f.render_widget(Block::new().style(Style::new().bg(color(STAGE))), p.stage);
        if p.inspector.width > 0 {
            inspector(f, about, ui, seen, (side, api), &mut drawn);
        }
        footer(f, ui, p.footer, &mut drawn);
    }
    if ui.picturing {
        // The picture's cells are its own: never written over.
        let buffer = f.buffer_mut();
        for y in p.picture.top()..p.picture.bottom() {
            for x in p.picture.left()..p.picture.right() {
                buffer[(x, y)].set_diff_option(CellDiffOption::Skip);
            }
        }
    } else if p.picture.height > 0 {
        let middle = Rect {
            y: p.picture.y + p.picture.height / 2,
            height: 1,
            ..p.picture
        };
        let waiting = format!("Connecting to {}…", about.id);
        f.render_widget(Line::styled(waiting, fg(MUTED)).centered(), middle);
    }
    drawn
}

/// What was drawn that can be clicked on.
#[derive(Default)]
pub(super) struct Drawing {
    pub(super) hits: Vec<(Rect, Hit)>,
    pub(super) rows: Vec<String>,
    pub(super) links: Vec<Opens>,
    /// The cells limtui's mark is shown over.
    pub(super) mark: Option<Rect>,
}

impl Drawing {
    /// A row that stands for `what` when clicked.
    pub(super) fn row(&mut self, at: Rect, what: String) {
        self.hits.push((at, Hit::Row(self.rows.len())));
        self.rows.push(what);
    }

    /// Something a click opens on this computer.
    pub(super) fn link(&mut self, at: Rect, opens: Opens) {
        self.hits.push((at, Hit::Link(self.links.len())));
        self.links.push(opens);
    }
}

pub(super) fn footer(f: &mut Frame, ui: &Ui, area: Rect, drawn: &mut Drawing) {
    let fg = |c: Color| Style::new().fg(c);
    f.render_widget(Block::new().style(Style::new().bg(PANEL)), area);
    if let Some(typed) = &ui.prompt {
        let line = Line::from(vec![
            Span::styled(" Open › ", fg(ACCENT).add_modifier(Modifier::BOLD)),
            Span::styled(typed.as_str(), fg(TEXT)),
            Span::styled("▏", fg(ACCENT)),
        ]);
        f.render_widget(line, area);
        // In a host's pane Esc gives the keys back: Open again cancels.
        let hint = if ui.hosted {
            "a web address, or an app's path · Enter · Open cancels "
        } else {
            "a web address, or an app's path · Enter · Esc "
        };
        if area.width as usize > typed.chars().count() + 12 + hint.len() {
            f.render_widget(Line::styled(hint, fg(FAINT)).right_aligned(), area);
        }
        return;
    }
    // A host's pane gives the keys back with Esc.
    let hint = match (ui.hosted, area.width > 80) {
        (false, true) => " Click the screen to use it · keys go to the machine · Ctrl+Q closes",
        (false, false) => " Keys go to the machine · Ctrl+Q closes",
        (true, true) => " Click the screen to use it · Esc gives the keys back · Ctrl+Q closes",
        (true, false) => " Esc gives the keys back · Ctrl+Q closes",
    };
    // What is said keeps its end, where a path's name is.
    let room = usize::from(area.width).saturating_sub(2);
    let fitted = |said: &str| {
        let n = said.chars().count();
        if n <= room {
            format!(" {said}")
        } else {
            format!(" …{}", said.chars().skip(n + 1 - room).collect::<String>())
        }
    };
    let said = match (&ui.flash, &ui.busy) {
        (Some((said, _)), _) => match said.strip_prefix("error: ") {
            Some(error) => Span::styled(fitted(error), fg(STOPPED)),
            None if ui.flash_opens.is_some() => {
                // A link: what it says opens with a click.
                let text = fitted(said);
                let width = (Line::raw(text.as_str()).width() as u16).min(area.width);
                let opens = ui.flash_opens.clone().unwrap_or(Opens::Url(String::new()));
                drawn.link(Rect { width, ..area }, opens);
                Span::styled(text, fg(TEXT).add_modifier(Modifier::UNDERLINED))
            }
            // Plain news in plain ink: only an error is red.
            None => Span::styled(fitted(said), fg(TEXT)),
        },
        (None, Some(busy)) => Span::styled(format!(" {busy}"), fg(WAITING)),
        (None, None) => match ui.hover.and_then(|hit| told(hit, ui)) {
            // The button under the pointer, said in words: where only its
            // icon fits, this is all that names it.
            Some((name, what)) => {
                let line = Line::from(vec![
                    Span::styled(format!(" {name}"), fg(TEXT).add_modifier(Modifier::BOLD)),
                    Span::styled(
                        format!(
                            " · {}",
                            cut(what, room.saturating_sub(name.chars().count() + 3))
                        ),
                        fg(MUTED),
                    ),
                ]);
                f.render_widget(line, area);
                return;
            }
            None => Span::styled(hint, fg(MUTED)),
        },
    };
    f.render_widget(Paragraph::new(said), area);
}

/// What a button of the header does, for the footer while the pointer is on
/// it: its name, and what a click does.
pub(super) fn told(hit: Hit, ui: &Ui) -> Option<(&'static str, &'static str)> {
    Some(match hit {
        Hit::Back => ("Back", "Android's Back button"),
        Hit::Home => ("Home", "go to the Home screen"),
        Hit::Recents => ("Recents", "Android's recent apps"),
        Hit::Rotate => ("Rotate", "turn the device on its side, or upright again"),
        Hit::Inspect => (
            "Inspect",
            "point at the screen to see each element in the inspector",
        ),
        Hit::Sound => (
            "Sound",
            "play the device's sound on this computer's speakers",
        ),
        Hit::Record if ui.recording.is_some() => (
            "Stop recording",
            "save the video on this computer and open it",
        ),
        Hit::Record => (
            "Record",
            "record the screen; click again to save it and open it",
        ),
        // A host's pane takes no file dropped on it.
        Hit::Open if ui.hosted => (
            "Open",
            "a web address on the device, or the path of an app file to install",
        ),
        Hit::Open => (
            "Open",
            "a web address on the device, or an app file to install (or drop one on the terminal)",
        ),
        Hit::Screenshot => (
            "Screenshot",
            "save a picture of the screen on this computer",
        ),
        Hit::Connect => (
            "Connect",
            "Limrun's commands to use this machine from a terminal or an agent",
        ),
        Hit::Inspector => ("Inspector", "show or hide the panel on the right"),
        Hit::Close => ("Close", "close this view; the machine keeps running"),
        Hit::Tap => ("Tap", "tap the element where you clicked it"),
        Hit::CopySelector => ("Copy selector", "the call that taps it with Limrun's SDK"),
        Hit::CopyId => ("Copy id", "the element's id, to find it by"),
        _ => return None,
    })
}

/// `text` in at most `room` characters, its end cut where it must be.
fn cut(text: &str, room: usize) -> String {
    if text.chars().count() <= room {
        text.to_owned()
    } else {
        let kept: String = text.chars().take(room.saturating_sub(1)).collect();
        format!("{}…", kept.trim_end())
    }
}

pub(super) fn buttons(about: &About, ui: &Ui) -> Vec<Button> {
    let mut all = vec![];
    let mut add =
        |hit, glyph, name: &str, on, keep| all.push((hit, glyph, name.to_owned(), on, keep));
    let phone = about.phone();
    if about.kind == Some(Kind::Android) {
        add(Hit::Back, "◁", "Back", false, 7);
    }
    if about.home {
        add(Hit::Home, "⌂", "Home", false, 9);
    }
    if about.kind == Some(Kind::Android) {
        add(Hit::Recents, "▢", "Recents", false, 5);
    }
    if phone {
        add(Hit::Rotate, "⟳", "Rotate", false, 4);
        add(Hit::Inspect, "⌖", "Inspect", ui.inspect.on, 3);
    }
    if about.kind.is_some() && ui.sound_comes != Some(false) {
        add(Hit::Sound, "♪", "Sound", ui.sound, 3);
    }
    if about.kind.is_some() {
        let recording = ui.recording.as_ref().map(|(_, at)| {
            let s = at.elapsed().as_secs();
            format!("{}:{:02}", s / 60, s % 60)
        });
        match recording {
            Some(time) => add(Hit::Record, "■", &time, true, 6),
            None => add(Hit::Record, "●", "Record", false, 2),
        }
        add(Hit::Open, "⇪", "Open", ui.prompt.is_some(), 2);
    }
    add(Hit::Screenshot, "◉", "Screenshot", false, 8);
    if about.kind.is_some_and(Api::serves) {
        add(Hit::Connect, "⌁", "Connect", ui.connect, 2);
    }
    if ui.size.0 >= INSPECTOR_FROM {
        add(
            Hit::Inspector,
            "▣",
            "Inspector",
            ui.parts.inspector.width > 0,
            1,
        );
    }
    add(Hit::Close, "✕", "Close", false, 10);
    all
}

/// How limtui is named at the header's left: its mark and its name, its
/// mark alone, or its name where the terminal says no cell size.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Brand {
    Named(Option<u16>),
    Marked(u16),
}

impl Brand {
    /// Its columns, the gap after it included.
    pub(super) fn width(self) -> u16 {
        match self {
            Brand::Named(mark) => mark.map_or(0, |m| m + 1) + NAMED.chars().count() as u16,
            Brand::Marked(mark) => mark + 2,
        }
    }
}

/// The fewest characters of the device's name kept where the buttons want
/// its room: less-wanted buttons give way first.
const NAME_LEAST: u16 = 20;

/// The name, and what parts it from the machine's.
pub(super) const NAMED: &str = "limtui  │  ";

/// A header's button: what a click on it is, its glyph and name, whether
/// it is on, and how much it is wanted where not all fit.
pub(super) type Button = (Hit, &'static str, String, bool, u8);

/// The header's buttons that fit in `room`, and whether with their names:
/// the least wanted left out first.
pub(super) fn fitting(mut icons: Vec<Button>, room: u16) -> (Vec<Button>, bool) {
    while icons.len() as u16 * 4 > room {
        let Some(least) = icons
            .iter()
            .enumerate()
            .min_by_key(|(_, i)| i.4)
            .map(|(n, _)| n)
        else {
            break;
        };
        icons.remove(least);
    }
    let named: u16 = icons.iter().map(|i| i.2.chars().count() as u16 + 5).sum();
    (icons, named <= room)
}

/// Draws the header, and says the cells limtui's mark is to be shown over.
pub(super) fn header(
    f: &mut Frame,
    about: &About,
    ui: &Ui,
    hits: &mut Vec<(Rect, Hit)>,
) -> Option<Rect> {
    let area = ui.parts.header;
    f.render_widget(
        Block::new()
            .borders(Borders::BOTTOM)
            .border_style(Style::new().fg(LINE)),
        area,
    );
    let mut line = Rect {
        x: area.x + 2,
        y: area.y + 1,
        width: area.width.saturating_sub(3),
        height: 1,
    };
    let (dot, word) = match (ui.link, ui.picturing) {
        (Link::Reconnecting, _) => (WAITING, "Reconnecting"),
        (_, true) => (RUNNING, "Running"),
        (_, false) => (WAITING, "Connecting"),
    };
    let icons = buttons(about, ui);
    // The device's name, cut where it would leave no room for every button
    // by its glyph, down to NAME_LEAST; never so long that Close gives way.
    let state = Line::from(vec![
        Span::styled("  ● ", Style::new().fg(dot)),
        Span::styled(word, Style::new().fg(MUTED)),
    ]);
    let beside = line.width.saturating_sub(state.width() as u16 + 2);
    let named_most = beside
        .saturating_sub(icons.len() as u16 * 4)
        .max(NAME_LEAST)
        .min(beside.saturating_sub(4))
        .max(1);
    let mut name = Line::from(Span::styled(
        cut(ui.model.as_deref().unwrap_or(about.name), named_most.into()),
        Style::new().fg(TEXT).add_modifier(Modifier::BOLD),
    ));
    name.spans.extend(state.spans);
    // limtui named first, where that leaves every button and its name as
    // they would be without it.
    let room_for = |line: Rect| line.width.saturating_sub(name.width() as u16 + 2);
    let without = fitting(icons.clone(), room_for(line));
    let fits = |brand: &Brand| {
        let left = room_for(line).checked_sub(brand.width());
        left.is_some_and(|left| {
            let with = fitting(icons.clone(), left);
            (with.0.len(), with.1) == (without.0.len(), without.1)
        })
    };
    let brands = match ui.mark {
        Some(mark) => vec![Brand::Named(Some(mark)), Brand::Marked(mark)],
        None => vec![Brand::Named(None)],
    };
    let brand = brands.into_iter().find(fits);
    let mut mark = None;
    if let Some(brand) = brand {
        let columns = match brand {
            Brand::Named(m) => m,
            Brand::Marked(m) => Some(m),
        };
        if let Some(columns) = columns {
            let at = Rect::new(line.x, line.y, columns, 1);
            // Inside tmux, the cells that stand for it are the header's own.
            if ui.tmux {
                let (colour, top) = crate::placeholder::naming(logo::id());
                let mark_colour = Color::Indexed(colour);
                let buffer = f.buffer_mut();
                for (n, text) in logo::cells(columns, top).iter().enumerate() {
                    buffer[(at.x + n as u16, at.y)]
                        .set_symbol(text)
                        .set_fg(mark_colour);
                }
            }
            mark = Some(at);
        }
        if let Brand::Named(m) = brand {
            let named = Line::from(vec![
                Span::styled(
                    "limtui",
                    Style::new().fg(MUTED).add_modifier(Modifier::BOLD),
                ),
                Span::styled("  │  ", Style::new().fg(FAINT)),
            ]);
            let x = line.x + m.map_or(0, |m| m + 1);
            f.render_widget(named, Rect::new(x, line.y, NAMED.chars().count() as u16, 1));
        }
        let width = brand.width();
        (line.x, line.width) = (line.x + width, line.width - width);
    }
    let named_to = line.x + name.width() as u16;
    let room = room_for(line);
    f.render_widget(name, line);
    // The machine's id after its name, where the buttons leave it room.
    let id = Span::styled(about.id.as_str(), Style::new().fg(FAINT));
    let id_to = named_to + 3 + id.width() as u16;

    let (icons, with_names) = fitting(icons, room);
    let mut x = line.right();
    for (hit, glyph, label, on, _) in icons.into_iter().rev() {
        let text = if with_names {
            format!(" {glyph} {label} ")
        } else {
            format!(" {glyph} ")
        };
        let width = Line::raw(text.as_str()).width() as u16;
        x -= width;
        let at = Rect::new(x, line.y, width, 1);
        let lit = on || ui.hover == Some(hit);
        let warn = (hit == Hit::Close && ui.hover == Some(hit)) || (hit == Hit::Record && on);
        let style = Style::new()
            .fg(if warn { STOPPED } else { TEXT })
            .bg(if lit { SELECTED } else { PAGE });
        f.render_widget(Span::styled(text, style), at);
        hits.push((at, hit));
        x -= 1;
    }
    if id_to < x {
        f.render_widget(id, Rect::new(named_to + 3, line.y, id_to - named_to - 3, 1));
    }
    mark
}

/// The inspector's tabs for a machine.
pub(super) fn tabs(about: &About, ui: &Ui, side: Option<&Side>) -> Vec<Tab> {
    let mut tabs = vec![];
    if ui.inspect.on {
        tabs.push(Tab::Element);
    }
    // In the order of Limrun's console, ours after.
    let kind = about.kind;
    if kind.is_some_and(Api::serves) {
        tabs.push(Tab::Console);
    }
    tabs.push(Tab::Events);
    if kind.is_some_and(Api::serves) {
        tabs.push(Tab::Network);
    }
    if side.is_some_and(Side::has_perf) {
        tabs.push(Tab::Perf);
    }
    tabs.push(Tab::Stats);
    if side.is_some_and(Side::has_logs) && kind.is_some() {
        tabs.push(Tab::Logs);
    }
    if ui.connect {
        tabs.push(Tab::Connect);
    }
    tabs
}
