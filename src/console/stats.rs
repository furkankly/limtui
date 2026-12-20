//! The inspector's Stats and Perf tabs: how the stream does, second by
//! second, and how an app does.

use super::*;

/// The Perf tab's one app: its numbers, and charts of its last ten minutes,
/// as Limrun's Performance tab.
pub(super) fn measured(
    f: &mut Frame,
    side: Option<&Side>,
    name: &str,
    area: Rect,
    drawn: &mut Drawing,
) {
    let fg = |c: Color| Style::new().fg(c);
    let Some(side) = side else {
        return;
    };
    let (apps, _) = side.apps();
    let app = apps.into_iter().find(|a| a.name == name);
    let history = side.history(name);
    let width = usize::from(area.width);
    let back = Rect::new(area.x, area.y, 11.min(area.width), 1);
    f.render_widget(Span::styled("‹ All apps", fg(ACCENT)), back);
    drawn.hits.push((back, Hit::AllApps));
    let mut lines = vec![
        Line::raw(""),
        Line::styled(name.to_owned(), fg(TEXT).add_modifier(Modifier::BOLD)),
    ];
    let Some(app) = app else {
        lines.push(Line::styled("It is not running.", fg(FAINT)));
        f.render_widget(Paragraph::new(lines), area);
        return;
    };
    let none = || "—".to_owned();
    let pair = |lines: &mut Vec<Line>, a: (&str, String), b: (&str, String)| {
        lines.push(Line::raw(""));
        lines.push(Line::from(vec![
            Span::styled(format!("{:<17}", a.0), fg(MUTED)),
            Span::styled(b.0.to_owned(), fg(MUTED)),
        ]));
        lines.push(Line::from(vec![
            Span::styled(format!("{:<17}", a.1), fg(TEXT)),
            Span::styled(b.1, fg(TEXT)),
        ]));
    };
    let mb = |m: Option<f64>| m.map_or_else(none, |m| format!("{m:.1} MB"));
    let rate = |r: Option<f64>| r.map_or_else(none, |r| format!("{}/s", bytes(r)));
    pair(
        &mut lines,
        ("CPU", format!("{:.1}%", app.cpu)),
        ("Memory", mb(app.memory)),
    );
    pair(
        &mut lines,
        ("Peak", mb(app.peak)),
        ("Threads", app.threads.map_or_else(none, |t| t.to_string())),
    );
    pair(
        &mut lines,
        ("Disk read", rate(app.disk_read)),
        ("Disk write", rate(app.disk_write)),
    );
    let chart = |lines: &mut Vec<Line>, title: &str, values: Vec<f64>, peak: String| {
        lines.push(Line::raw(""));
        lines.push(Line::from(vec![
            Span::styled(title.to_owned(), fg(MUTED)),
            Span::styled(
                format!(
                    "{:>w$}",
                    peak,
                    w = width.saturating_sub(title.chars().count())
                ),
                fg(FAINT),
            ),
        ]));
        lines.push(Line::styled(spark(&values, width), fg(ACCENT)));
        let minutes = (values.len() as f64 / 60.0).ceil().max(1.0);
        lines.push(Line::from(vec![
            Span::styled(format!("-{minutes:.0}m"), fg(FAINT)),
            Span::styled(
                format!("{:>w$}", "now", w = width.saturating_sub(4)),
                fg(FAINT),
            ),
        ]));
    };
    let cpu: Vec<f64> = history.iter().map(|h| h.0).collect();
    let memory: Vec<f64> = history.iter().map(|h| h.1.unwrap_or(0.0)).collect();
    let top = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
    chart(
        &mut lines,
        "CPU",
        cpu.clone(),
        format!("peak {:.0}%", top(&cpu)),
    );
    chart(
        &mut lines,
        "Memory",
        memory.clone(),
        format!("peak {:.0} MB", top(&memory)),
    );
    lines.push(Line::raw(""));
    lines.push(Line::styled("Busiest threads", fg(MUTED)));
    if app.busiest.is_empty() {
        lines.push(Line::styled(
            "No thread is using measurable CPU.",
            fg(FAINT),
        ));
    }
    for (thread, cpu) in &app.busiest {
        let name = if thread.is_empty() {
            "Unnamed thread"
        } else {
            thread
        };
        let name: String = name.chars().take(width.saturating_sub(8)).collect();
        lines.push(Line::from(vec![
            Span::styled(format!("{name:<w$}", w = width.saturating_sub(7)), fg(TEXT)),
            Span::styled(format!("{cpu:>6.1}%"), fg(TEXT)),
        ]));
    }
    f.render_widget(
        Paragraph::new(lines),
        Rect {
            y: area.y + 1,
            height: area.height.saturating_sub(1),
            ..area
        },
    );
}

/// Values as a sparkline `width` wide: the newest at the right, each cell
/// the mean of the samples it stands for.
pub(super) fn spark(values: &[f64], width: usize) -> String {
    if values.is_empty() || width == 0 {
        return String::new();
    }
    let per = values.len().div_ceil(width);
    let cells: Vec<f64> = values
        .rchunks(per)
        .rev()
        .map(|c| c.iter().sum::<f64>() / c.len() as f64)
        .collect();
    let peak = cells.iter().copied().fold(0.0, f64::max).max(f64::EPSILON);
    let drawn: String = cells
        .iter()
        .map(|v| SPARK[((v / peak) * 7.0).round().clamp(0.0, 7.0) as usize])
        .collect();
    format!("{drawn:>width$}")
}

pub(super) fn stats(f: &mut Frame, ui: &Ui, seen: &Seen, body: Rect) {
    let fg = |c: Color| Style::new().fg(c);
    let mut lines = vec![];
    let title = Line::from(vec![Span::styled(
        "Playback stats",
        fg(TEXT).add_modifier(Modifier::BOLD),
    )]);
    lines.push(title);
    // Two in a row, each its name above its value.
    let pair = |lines: &mut Vec<Line>, a: (&str, String), b: (&str, String)| {
        lines.push(Line::raw(""));
        lines.push(Line::from(vec![
            Span::styled(format!("{:<17}", a.0), fg(MUTED)),
            Span::styled(b.0.to_owned(), fg(MUTED)),
        ]));
        lines.push(Line::from(vec![
            Span::styled(format!("{:<17}", a.1), fg(TEXT)),
            Span::styled(b.1, fg(TEXT)),
        ]));
    };
    let none = || "—".to_owned();
    let how = ui.how.as_ref();
    let number = |key: &str| how.and_then(|h| h[key].as_f64());
    let ms = |key: &str| {
        number(key).map_or_else(none, |n| {
            if n < 1.0 {
                "<1 ms".to_owned()
            } else {
                format!("{n:.0} ms")
            }
        })
    };
    let (w, h) = seen.device;
    pair(
        &mut lines,
        ("Screen", if w == 0 { none() } else { format!("{w}×{h}") }),
        ("Round trip", ms("round_trip_ms")),
    );
    lines.push(Line::raw(""));
    let width = usize::from(body.width);
    lines.push(Line::from(vec![
        Span::styled("Frames a second", fg(MUTED)),
        Span::styled(
            format!("{:>w$}", "last 30 s", w = width.saturating_sub(15)),
            fg(FAINT),
        ),
    ]));
    let peak = ui.seconds.iter().map(|s| s.fps).fold(1.0, f64::max);
    let spark: String = ui
        .seconds
        .iter()
        .map(|s| SPARK[((s.fps / peak) * 7.0).round().clamp(0.0, 7.0) as usize])
        .collect();
    lines.push(Line::styled(format!("{spark:>SECONDS$}"), fg(ACCENT)));
    let latest = ui.seconds.back().copied();
    let dropped: u64 = ui.seconds.iter().map(|s| s.dropped).sum();
    pair(
        &mut lines,
        (
            "Last second",
            latest.map_or_else(none, |s| format!("{:.0} fps", s.fps)),
        ),
        ("Dropped (30 s)", dropped.to_string()),
    );
    let bitrate = number("kbps").map_or_else(none, |k| {
        if k >= 1000.0 {
            format!("{:.1} Mbps", k / 1000.0)
        } else {
            format!("{k:.0} kbps")
        }
    });
    pair(
        &mut lines,
        ("Bitrate", bitrate),
        ("Buffer delay", ms("buffer_ms")),
    );
    let freezes = how
        .and_then(|h| h["freezes"].as_u64())
        .map_or_else(none, |n| n.to_string());
    pair(&mut lines, ("Freezes", freezes), ("Sound", sound(ui)));
    f.render_widget(
        Paragraph::new(lines),
        Rect {
            y: body.y + 1,
            height: body.height.saturating_sub(1),
            ..body
        },
    );
}

/// Whether the machine's sound reaches this computer, as Stats says it.
pub(super) fn sound(ui: &Ui) -> String {
    if ui.sound_comes == Some(false) {
        return "none from this machine".to_owned();
    }
    if !ui.sound {
        return "off".to_owned();
    }
    let how = ui.how.as_ref();
    let kbps = how.and_then(|h| h["audio_kbps"].as_f64()).unwrap_or(0.0);
    let level = how.and_then(|h| h["audio_level"].as_f64()).unwrap_or(0.0);
    match (kbps > 0.0, level >= 0.001) {
        (false, _) => "nothing comes".to_owned(),
        (true, false) => "on, silent".to_owned(),
        (true, true) => "playing".to_owned(),
    }
}
