//! The inspector: its edge, its tabs and the tab shown, and on the Element
//! tab the element pointed at or chosen.

use super::*;

pub(super) fn inspector(
    f: &mut Frame,
    about: &About,
    ui: &Ui,
    seen: &Seen,
    (side, api): (Option<&Side>, Option<&Api>),
    drawn: &mut Drawing,
) {
    let area = ui.parts.inspector;
    let block = Block::new()
        .borders(Borders::LEFT)
        .border_style(
            Style::new().fg(if ui.sizing || ui.hover == Some(Hit::Edge) {
                ACCENT
            } else {
                LINE
            }),
        )
        .style(Style::new().bg(PANEL));
    let inner = block.inner(area);
    f.render_widget(block, area);
    drawn.hits.push((Rect { width: 1, ..area }, Hit::Edge));
    let fg = |c: Color| Style::new().fg(c);

    // The tabs, on as many rows as they take.
    let (mut x, mut y) = (inner.x + 1, inner.y + 1);
    for tab in tabs(about, ui, side) {
        let name = tab.name();
        if x + name.len() as u16 > inner.right() && x > inner.x + 1 {
            (x, y) = (inner.x + 1, y + 1);
        }
        if x + name.len() as u16 > inner.right() || y + 2 >= inner.bottom() {
            break;
        }
        let at = Rect::new(x, y, name.len() as u16, 1);
        let style = if ui.tab == tab {
            fg(TEXT).add_modifier(Modifier::UNDERLINED | Modifier::BOLD)
        } else if ui.hover == Some(Hit::Tab(tab)) {
            fg(TEXT)
        } else {
            fg(MUTED)
        };
        f.render_widget(Span::styled(name, style), at);
        drawn.hits.push((at, Hit::Tab(tab)));
        x += name.len() as u16 + 2;
    }
    let rule = Rect::new(inner.x, y + 1, inner.width, 1);
    f.render_widget(Span::styled("─".repeat(inner.width.into()), fg(LINE)), rule);
    let body = Rect {
        y: y + 2,
        height: inner.bottom().saturating_sub(y + 2),
        ..inner
    }
    .inner(Margin::new(1, 0));
    let below = Rect {
        y: body.y + 1,
        height: body.height.saturating_sub(1),
        ..body
    };
    let saves = match ui.tab {
        Tab::Console => !ui.choosing && side.is_some_and(|s| s.output(0).0.is_some()),
        Tab::Logs => side.is_some(),
        Tab::Network => api.is_some_and(|a| !a.requests().1.is_empty()),
        _ => false,
    };
    if saves && body.height > 0 && body.width > 8 {
        let at = Rect::new(body.right() - 8, body.y, 8, 1);
        let lit = ui.hover == Some(Hit::Save);
        let style = fg(TEXT).bg(if lit { SELECTED } else { PAGE });
        f.render_widget(Span::styled(" ⇩ Save ", style), at);
        drawn.hits.push((at, Hit::Save));
    }

    match ui.tab {
        Tab::Stats => stats(f, ui, seen, body),
        Tab::Events => {
            let lines = if seen.events.is_empty() {
                vec![Line::styled(
                    "No events yet. Use the device to see them here.",
                    fg(FAINT),
                )]
            } else {
                events(&seen.events, below.width, below.height)
            };
            f.render_widget(Paragraph::new(lines), below);
        }
        Tab::Logs => {
            let (lines, ended) = side
                .map(|s| s.log_lines(below.height.into()))
                .unwrap_or_default();
            // Each line wrapped, the newest at the bottom.
            let width = usize::from(below.width.max(8));
            let mut shown = pieces(&lines, width);
            let mut say = |text: &str, style: Style| {
                let said = lines_of(text, width).into_iter();
                shown.extend(said.map(|l| Piece::plain(Line::styled(l, style))));
            };
            if lines.is_empty() {
                say("Waiting for the machine's log…", fg(FAINT));
            }
            if let Some(why) = ended {
                say(&format!("The log ended: {why}"), fg(STOPPED));
            }
            show_pieces(f, shown, below, drawn);
        }
        Tab::Console => app_output(f, ui, side, below, drawn),
        Tab::Network => network(f, about, api, below, drawn),
        Tab::Connect => connect(f, (about, ui), api, below, drawn),
        Tab::Perf if ui.measured.is_some() => {
            let name = ui.measured.clone().unwrap_or_default();
            measured(f, side, &name, below, drawn);
        }
        Tab::Perf => {
            let (apps, ended) = side.map(Side::apps).unwrap_or_default();
            let width = usize::from(below.width);
            let name_room = width.saturating_sub(17).max(6);
            let mut lines = vec![Line::from(vec![
                Span::styled(format!("{:<name_room$}", "App"), fg(MUTED)),
                Span::styled(format!("{:>7}", "CPU"), fg(MUTED)),
                Span::styled(format!("{:>10}", "Memory"), fg(MUTED)),
            ])];
            for app in &apps {
                let name: String = app.name.chars().take(name_room.saturating_sub(1)).collect();
                let memory = app.memory.map_or("—".to_owned(), |m| format!("{m:.0} MB"));
                let at = below.y + lines.len() as u16;
                if at < below.bottom() {
                    drawn.row(Rect::new(below.x, at, below.width, 1), app.name.clone());
                }
                lines.push(Line::from(vec![
                    Span::styled(format!("{name:<name_room$}"), fg(TEXT)),
                    Span::styled(format!("{:>6.1}%", app.cpu), fg(TEXT)),
                    Span::styled(format!("{memory:>10}"), fg(TEXT)),
                ]));
            }
            if !apps.is_empty() {
                lines.push(Line::raw(""));
                lines.push(Line::styled("Click an app for its charts.", fg(FAINT)));
            }
            if apps.is_empty() {
                lines.push(Line::styled(
                    "None of the apps you installed is running. System apps are not measured.",
                    fg(FAINT),
                ));
            }
            if let Some(why) = ended {
                lines.push(Line::styled(
                    format!("The numbers ended: {why}"),
                    fg(STOPPED),
                ));
            }
            f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), below);
        }
        Tab::Element => element(f, ui, below, drawn),
    }
}

/// The element pointed at, or chosen, on the Element tab.
pub(super) fn element(f: &mut Frame, ui: &Ui, area: Rect, drawn: &mut Drawing) {
    let fg = |c: Color| Style::new().fg(c);
    let inspect = &ui.inspect;
    // A chosen element's actions, as Limrun's viewer has them, on a row of
    // their own above it.
    let chosen = inspect
        .tree
        .as_ref()
        .zip(inspect.chosen)
        .and_then(|(tree, i)| Some((tree, tree.elements.get(i)?)))
        .filter(|_| inspect.on && inspect.hovered.is_none_or(|h| Some(h) == inspect.chosen));
    let area = match chosen {
        Some((tree, e)) if area.height > 2 => {
            let id = format!("Copy {}", tree.id_name);
            let mut actions = vec![(Hit::Tap, "Tap")];
            if e.selector.is_some() {
                actions.push((Hit::CopySelector, "Copy selector"));
            }
            if !e.id.is_empty() {
                actions.push((Hit::CopyId, id.as_str()));
            }
            let mut x = area.x;
            for (hit, name) in actions {
                let width = (name.chars().count() as u16 + 2).min(area.right().saturating_sub(x));
                if width < 3 {
                    break;
                }
                let at = Rect::new(x, area.y, width, 1);
                let style = if ui.hover == Some(hit) {
                    fg(PANEL).bg(ACCENT)
                } else {
                    fg(ACCENT).bg(SELECTED)
                };
                f.render_widget(Line::styled(format!(" {name} "), style), at);
                drawn.hits.push((at, hit));
                x += width + 1;
            }
            Rect {
                y: area.y + 2,
                height: area.height - 2,
                ..area
            }
        }
        _ => area,
    };
    let mut lines = vec![];
    let picked = inspect.hovered.or(inspect.chosen);
    let found = inspect
        .tree
        .as_ref()
        .and_then(|t| Some((t, t.elements.get(picked?)?)));
    match found {
        _ if !inspect.on => lines.push(Line::styled(
            "Click Inspect, then point at the screen.",
            fg(FAINT),
        )),
        None if inspect.tree.is_none() => lines.push(Line::styled(
            inspect
                .error
                .as_deref()
                .map_or("Reading the screen…".to_owned(), |e| {
                    format!("The screen could not be read: {e}")
                }),
            fg(if inspect.error.is_some() {
                STOPPED
            } else {
                FAINT
            }),
        )),
        None => lines.push(Line::styled(
            "Point at the screen to see an element; click to keep it.",
            fg(FAINT),
        )),
        Some((tree, e)) => {
            let title = if e.label.is_empty() {
                e.kind.as_str()
            } else {
                e.label.as_str()
            };
            lines.push(Line::styled(
                title.to_owned(),
                fg(TEXT).add_modifier(Modifier::BOLD),
            ));
            let kept = inspect.hovered.is_none() || inspect.hovered == inspect.chosen;
            lines.push(Line::styled(
                if kept && inspect.chosen.is_some() {
                    "Chosen"
                } else {
                    "Under the pointer"
                },
                fg(if kept && inspect.chosen.is_some() {
                    color(CHOSEN)
                } else {
                    ACCENT
                }),
            ));
            let fr = e.frame;
            let unit = if tree.screen.0 < 1000.0 { "pt" } else { "px" };
            for (name, value) in [
                ("Type", e.kind.clone()),
                ("Label", e.label.clone()),
                ("Value", e.value.clone()),
                ("Identifier", e.id.clone()),
                (
                    "Frame",
                    format!(
                        "{:.0}, {:.0}  {:.0}×{:.0} {unit}",
                        fr.x, fr.y, fr.width, fr.height
                    ),
                ),
                ("Enabled", if e.enabled { "yes" } else { "no" }.to_owned()),
                ("Focused", if e.focused { "yes" } else { "no" }.to_owned()),
            ] {
                lines.push(Line::raw(""));
                lines.push(Line::styled(name, fg(MUTED)));
                lines.push(Line::styled(
                    if value.is_empty() {
                        "—".to_owned()
                    } else {
                        value
                    },
                    fg(TEXT),
                ));
            }
        }
    }
    if let Some(tree) = &inspect.tree {
        lines.push(Line::raw(""));
        let age = inspect.read_at.map_or(0, |at| at.elapsed().as_secs());
        lines.push(Line::styled(
            format!("{} elements · read {age} s ago", tree.elements.len()),
            fg(FAINT),
        ));
    }
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
}
