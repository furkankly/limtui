//! The inspector's Connect tab: how to reach the machine from here.

use super::*;

/// What the Connect tab offers to copy: shown with the token hidden, copied
/// whole. Limrun's Connect dialog's commands.
pub(super) fn commands(about: &About, api: Option<&Api>) -> Vec<(&'static str, String, String)> {
    let Some(reach) = api.and_then(|a| a.reached()) else {
        return vec![];
    };
    let kind = about.kind.map_or("ios", Kind::lim);
    let quoted = |text: &str| format!("'{}'", text.replace('\'', "'\"'\"'"));
    let hidden = "'••••'";
    let line = |token: &str| {
        let mut said = format!(
            "lim {kind} set-instance \\\n  --api-url {} \\\n  --token {token}",
            quoted(&reach.api)
        );
        if about.kind == Some(Kind::Android) {
            if let Some(adb) = &reach.adb {
                said += &format!(" \\\n  --adb-websocket-url {}", quoted(adb));
            }
            said += "\nlim android connect";
        }
        said
    };
    let mut all = vec![("Command line", line(hidden), line(&quoted(reach.token())))];
    if let Some(mcp) = &reach.mcp {
        let agent = |token: &str| {
            format!(
                "claude mcp add simulator --transport http \\\n  {} \\\n  --header {token}",
                quoted(mcp)
            )
        };
        all.push((
            "Coding agents",
            agent("'Authorization: Bearer ••••'"),
            agent(&quoted(&format!("Authorization: Bearer {}", reach.token()))),
        ));
    }
    all
}

/// The Connect tab: how to use this machine from a terminal or an agent.
pub(super) fn connect(
    f: &mut Frame,
    (about, ui): (&About, &Ui),
    api: Option<&Api>,
    area: Rect,
    drawn: &mut Drawing,
) {
    let fg = |c: Color| Style::new().fg(c);
    let width = usize::from(area.width);
    let mut y = area.y;
    let put = |f: &mut Frame, y: &mut u16, line: Line| {
        if *y < area.bottom() {
            f.render_widget(line, Rect::new(area.x, *y, area.width, 1));
        }
        *y += 1;
    };
    let said = |f: &mut Frame, y: &mut u16, text: &str, style: Style| {
        for piece in lines_of(text, width) {
            put(f, y, Line::styled(piece, style));
        }
    };
    said(
        f,
        &mut y,
        "Connect your terminal or coding agent to this machine.",
        fg(MUTED),
    );
    let Some(api) = api else {
        return;
    };
    let all = commands(about, Some(api));
    if all.is_empty() {
        y += 1;
        said(
            f,
            &mut y,
            "lim gave no token for this machine.",
            fg(STOPPED),
        );
        return;
    }
    let kind = about.kind;
    for (title, shown, copied) in all {
        y += 1;
        said(f, &mut y, title, fg(TEXT).add_modifier(Modifier::BOLD));
        let about_it = match (title, kind) {
            ("Command line", Some(Kind::Macos)) => {
                "Run it once to connect. Subsequent lim macos commands target it."
            }
            ("Command line", Some(Kind::Android)) => {
                "Run it once to connect. The second command opens a tunnel for local ADB."
            }
            ("Command line", _) => "Run it once to connect.",
            _ => "Connect through this machine's MCP server.",
        };
        said(f, &mut y, about_it, fg(MUTED));
        let from = y;
        let n = drawn.rows.len();
        let hovered = ui.hover == Some(Hit::Row(n));
        for piece in shown.lines().flat_map(|l| lines_of(l, width)) {
            let style = fg(ACCENT).bg(if hovered { SELECTED } else { PANEL });
            put(f, &mut y, Line::styled(piece, style));
        }
        let at = Rect::new(
            area.x,
            from,
            area.width,
            y.min(area.bottom()).saturating_sub(from),
        );
        drawn.row(at, copied);
    }
    y += 1;
    said(f, &mut y, "Click a command to copy it.", fg(FAINT));
}
