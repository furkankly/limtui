//! The inspector's Network tab: the requests the machine's apps made.

use super::*;

/// The Network tab: what passes through the machine's tunnel, as Limrun's.
pub(super) fn network(
    f: &mut Frame,
    about: &About,
    api: Option<&Api>,
    area: Rect,
    drawn: &mut Drawing,
) {
    let fg = |c: Color| Style::new().fg(c);
    let Some(api) = api else {
        return;
    };
    let (tunnel, requests) = api.requests();
    let width = usize::from(area.width);
    let mut lines: Vec<Line> = vec![];
    let wrap = |lines: &mut Vec<Line>, text: &str, style: Style| {
        lines.extend(
            lines_of(text, width)
                .into_iter()
                .map(|l| Line::styled(l, style)),
        );
    };
    match &tunnel {
        Tunnel::Asking => lines.push(Line::styled("Asking about its tunnel…", fg(FAINT))),
        Tunnel::Failed(why) => wrap(
            &mut lines,
            &format!("Its tunnel could not be asked about: {why}"),
            fg(STOPPED),
        ),
        Tunnel::None => {
            lines.push(Line::styled(
                "No tunnel connected",
                fg(TEXT).add_modifier(Modifier::BOLD),
            ));
            lines.push(Line::raw(""));
            wrap(
                &mut lines,
                "No tunnel is running. Start one here to route the device's traffic through this computer and see it here:",
                fg(MUTED),
            );
            lines.push(Line::raw(""));
            let kind = about.kind.map_or("ios", Kind::lim);
            wrap(
                &mut lines,
                &format!(
                    "lim {kind} tunnel --selector localhost:8080 --persist --id {}",
                    about.id
                ),
                fg(ACCENT),
            );
        }
        Tunnel::Active {
            state,
            selectors,
            inspecting,
            ..
        } => {
            lines.push(Line::from(vec![
                Span::styled("Tunnel ", fg(TEXT).add_modifier(Modifier::BOLD)),
                Span::styled(state.clone(), fg(RUNNING)),
            ]));
            if !selectors.is_empty() {
                wrap(&mut lines, &selectors.join(", "), fg(MUTED));
            }
            lines.push(Line::raw(""));
            if !inspecting {
                wrap(
                    &mut lines,
                    "Network inspection is disabled for this tunnel.",
                    fg(FAINT),
                );
            } else if requests.is_empty() {
                wrap(&mut lines, "No inspected requests yet.", fg(FAINT));
            }
        }
    }
    let used = (lines.len() as u16).min(area.height);
    f.render_widget(Paragraph::new(lines), area);
    if !matches!(
        tunnel,
        Tunnel::Active {
            inspecting: true,
            ..
        }
    ) || requests.is_empty()
    {
        return;
    }
    let list = Rect {
        y: area.y + used,
        height: area.height.saturating_sub(used + 1),
        ..area
    };
    let newest = requests
        .iter()
        .skip(requests.len().saturating_sub(list.height.into()));
    // Each opens its address on this computer: the tunnel's other end.
    for (n, r) in newest.enumerate() {
        let at = Rect::new(list.x, list.y + n as u16, list.width, 1);
        f.render_widget(request_line(r, width), at);
        drawn.link(at, Opens::Url(r.url.clone()));
    }
    let count = requests.len();
    let said = format!(
        "{count} {}",
        if count == 1 { "request" } else { "requests" }
    );
    f.render_widget(
        Line::styled(said, fg(FAINT)),
        Rect::new(area.x, area.bottom().saturating_sub(1), area.width, 1),
    );
}

/// A request in a line: its method, status, where, time and size.
pub(super) fn request_line(r: &Request, width: usize) -> Line<'static> {
    let fg = |c: Color| Style::new().fg(c);
    let status = r.status.map_or("—".to_owned(), |s| s.to_string());
    let status_color = match r.status {
        Some(200..=399) => RUNNING,
        Some(_) => STOPPED,
        None => FAINT,
    };
    let ms = r.ms.map_or(String::new(), |ms| format!(" {ms:.0} ms"));
    let size = r
        .bytes
        .map_or(String::new(), |b| format!(" {}", bytes(b as f64)));
    let tail = format!("{ms}{size}");
    let at = r
        .url
        .split_once("://")
        .map_or(r.url.as_str(), |(_, rest)| rest);
    let room = width.saturating_sub(r.method.len() + status.len() + tail.len() + 2);
    let at: String = if at.chars().count() > room {
        at.chars().take(room.saturating_sub(1)).collect::<String>() + "…"
    } else {
        at.to_owned()
    };
    Line::from(vec![
        Span::styled(
            format!("{} ", r.method),
            fg(TEXT).add_modifier(Modifier::BOLD),
        ),
        Span::styled(status, fg(status_color)),
        Span::styled(format!(" {at}"), fg(TEXT)),
        Span::styled(tail, fg(MUTED)),
    ])
}

pub(super) fn bytes(n: f64) -> String {
    if n >= 1024.0 * 1024.0 {
        format!("{:.1} MB", n / 1024.0 / 1024.0)
    } else if n >= 1024.0 {
        format!("{:.1} KB", n / 1024.0)
    } else {
        format!("{n:.0} B")
    }
}
