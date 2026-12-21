use super::*;
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use std::sync::mpsc::Receiver;

fn console(size: (u16, u16)) -> (Console, Receiver<screen::Paint>) {
    of(Some(Kind::Iphone), size, None)
}

fn of(
    kind: Option<Kind>,
    size: (u16, u16),
    wire: Option<Wire>,
) -> (Console, Receiver<screen::Paint>) {
    let about = About::of(kind, "ios_euca_01example");
    let (screen, painted) = Screen::for_tests();
    let console = Console::new(
        about,
        size,
        wire,
        None,
        Journal::new(None),
        screen,
        Arc::new(|_| {}),
    );
    (console, painted)
}

fn wired(
    kind: Kind,
) -> (
    Console,
    tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
    tokio::sync::mpsc::UnboundedReceiver<Value>,
) {
    let (control, controls) = tokio::sync::mpsc::unbounded_channel();
    let (asks, asked) = tokio::sync::mpsc::unbounded_channel();
    let (mut console, _) = of(Some(kind), (200, 60), Some(Wire { control, asks }));
    // Connected: asks reach the machine.
    console.heard(Heard::Asking(true));
    (console, controls, asked)
}

#[test]
fn nothing_is_asked_while_the_machine_cannot_be_asked() {
    let (mut console, _controls, mut asked) = wired(Kind::Iphone);
    console.open("example.com");
    assert_eq!(asked.try_recv().unwrap()["type"], "openUrl");
    // Signalling closed, the video playing on: Open says it cannot.
    console.heard(Heard::Asking(false));
    console.open("example.com");
    console.sound();
    assert!(asked.try_recv().is_err(), "nothing queued for later");
    let said = console.ui.flash.clone().unwrap().0;
    assert!(said.starts_with("error:"), "{said}");
    // Lost, and connected again: asks reach it again.
    console.heard(Heard::Asking(true));
    console.link(Link::Reconnecting);
    console.open("example.com");
    assert!(asked.try_recv().is_err(), "not while reconnecting");
    console.heard(Heard::Asking(true));
    console.open("example.com");
    assert_eq!(asked.try_recv().unwrap()["type"], "openUrl");
}

/// Laid out again, as the console does at each turn of its loop.
fn laid(console: &mut Console) {
    let ui = &mut console.ui;
    let area = Rect::new(0, 0, ui.size.0, ui.size.1);
    ui.parts = arrange(area, ui.inspector, ui.inspector_width, ui.fit);
}

fn drawn(console: &mut Console, seen: &Seen) -> ratatui::buffer::Buffer {
    let ui = &mut console.ui;
    let mut terminal = Terminal::new(TestBackend::new(ui.size.0, ui.size.1)).unwrap();
    let mut drawing = Drawing::default();
    // The frame's own: skipped cells never reach the backend.
    let buffer = terminal
        .draw(|f| drawing = draw(f, &console.about, ui, seen, None, None))
        .unwrap()
        .buffer
        .clone();
    (ui.hits, ui.rows, ui.links) = (drawing.hits, drawing.rows, drawing.links);
    buffer
}

fn text(buffer: &ratatui::buffer::Buffer) -> String {
    let area = buffer.area;
    (area.top()..area.bottom())
        .map(|y| {
            (area.left()..area.right())
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                + "\n"
        })
        .collect()
}

fn skipped(buffer: &ratatui::buffer::Buffer, x: u16, y: u16) -> bool {
    buffer[(x, y)].diff_option == CellDiffOption::Skip
}

fn seen() -> Seen {
    Seen {
        events: vec![],
        device: (1206, 2622),
    }
}

#[test]
fn panels_hide_where_there_is_no_room_for_them() {
    let wide = parts(Rect::new(0, 0, 140, 80), INSPECTOR);
    assert_eq!(wide.inspector.width, INSPECTOR);
    assert_eq!(
        wide.picture,
        Rect::new(2, HEADER + 1, 140 - INSPECTOR - 4, 80 - HEADER - FOOTER - 2)
    );
    let split = parts(Rect::new(0, 0, 70, 50), INSPECTOR);
    assert_eq!(split.inspector.width, 0);
    assert_eq!(
        split.picture,
        Rect::new(2, HEADER + 1, 66, 50 - HEADER - FOOTER - 2)
    );
    let hidden = parts(Rect::new(0, 0, 140, 80), 0);
    assert_eq!(hidden.picture.width, 136);
    let tiny = parts(Rect::new(0, 0, 30, 10), INSPECTOR);
    assert_eq!(tiny.picture, Rect::new(0, 0, 30, 10));
    assert_eq!(tiny.header.height, 0);
}

#[test]
fn a_panel_shows_where_the_picture_stays_large_beside_it() {
    // A phone in Rex's cells, 7 by 14 pixels.
    let phone = Some(Fit {
        shape: (1308, 2710),
        cell: (7, 14),
    });
    let shown = |p: Parts| p.inspector.width > 0;
    // Tall and narrow: the inspector costs it 5%.
    let pane = Rect::new(0, 0, 117, 88);
    assert!(shown(arrange(pane, None, INSPECTOR, phone)));
    // Narrower: it would cost the phone a third.
    let narrow = Rect::new(0, 0, 95, 88);
    assert!(!shown(arrange(narrow, None, INSPECTOR, phone)));
    // A click has the last word.
    assert!(!shown(arrange(pane, Some(false), INSPECTOR, phone)));
    assert!(shown(arrange(narrow, Some(true), INSPECTOR, phone)));
    // Before a picture, as wide as allows.
    assert!(shown(arrange(narrow, None, INSPECTOR, None)));
}

#[test]
fn it_reads_as_limruns_console() {
    let (mut console, _asked) = console((200, 40));
    let shown = text(&drawn(&mut console, &seen()));
    for words in [
        "iPhone",
        "ios_euca_01example",
        "Connecting",
        "Home",
        "Screenshot",
        "Close",
        "Stats",
        "Events",
        "Playback stats",
        "1206×2622",
        "Ctrl+Q",
        "limtui",
    ] {
        assert!(shown.contains(words), "no {words} in\n{shown}");
    }
}

#[test]
fn limtui_is_named_at_the_top_left_where_no_button_gives_way() {
    // The header's row, and the cells left for the mark.
    let header = |width: u16, mark: Option<u16>| {
        let (mut console, _asked) = console((width, 40));
        console.ui.mark = mark;
        laid(&mut console);
        let ui = &mut console.ui;
        let mut terminal = Terminal::new(TestBackend::new(width, 40)).unwrap();
        let mut drawing = Drawing::default();
        let buffer = terminal
            .draw(|f| drawing = draw(f, &console.about, ui, &seen(), None, None))
            .unwrap()
            .buffer
            .clone();
        let row = text(&buffer).lines().nth(1).unwrap().to_owned();
        let buttons: Vec<Hit> = drawing
            .hits
            .iter()
            .filter(|(at, _)| at.y == 1)
            .map(|(_, hit)| *hit)
            .collect();
        (row, drawing.mark, buttons, console)
    };
    // Wide: the mark, its name, and the machine's after.
    let (row, mark, ..) = header(200, Some(3));
    assert!(
        row.starts_with("      limtui  │  iPhone  ● Connecting"),
        "{row}"
    );
    assert_eq!(mark, Some(Rect::new(2, 1, 3, 1)));
    // Where the terminal tells no cell size: the name alone.
    let (row, mark, ..) = header(200, None);
    assert!(row.starts_with("  limtui  │  iPhone"), "{row}");
    assert_eq!(mark, None);
    // At every width, the buttons and their names are as they would be
    // without it: it gives way first.
    let mut seen_marked = false;
    for width in SMALLEST.0..=220 {
        let (row, mark, buttons, console) = header(width, Some(3));
        let name =
            console.about.name.chars().count() as u16 + "  ● Connecting".chars().count() as u16;
        let room = (width - 3).saturating_sub(name + 2);
        let (kept, named) = fitting(super::buttons(&console.about, &console.ui), room);
        assert_eq!(buttons.len(), kept.len(), "at {width}: {row}");
        let close_named = row.contains(" Close ");
        assert_eq!(close_named, named && !kept.is_empty(), "at {width}: {row}");
        if mark.is_some() && !row.contains("limtui") {
            seen_marked = true;
        }
    }
    assert!(seen_marked, "somewhere only the mark fits");
}

/// LIMTUI_CONSOLE_PREVIEW=<file.svg> writes the console as an SVG, with
/// LIMTUI_CONSOLE_PICTURE=<file.png> (the device in its frame, as a
/// screenshot saves it) where the picture is: for the README.
#[test]
fn a_preview_of_the_console() {
    let Some(path) = std::env::var_os("LIMTUI_CONSOLE_PREVIEW") else {
        return;
    };
    let (mut console, _asked) = console((150, 44));
    console.ui.model = Some("iPhone 17 Pro".into());
    console.ui.picturing = true;
    console.ui.tab = Tab::Events;
    let event = |at: &str, text: &str| Event {
        at: at.into(),
        text: text.into(),
        error: false,
    };
    let seen = Seen {
        events: vec![event("22:16:02", "Tap (603, 1850)")],
        device: (1206, 2622),
    };
    let buffer = drawn(&mut console, &seen);
    let (cw, ch) = (8.4_f64, 17.0_f64);
    let rgb = |c: Color, or: Color| match if c == Color::Reset { or } else { c } {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => "#000000".into(),
    };
    let area = buffer.area;
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
         viewBox=\"0 0 {w} {h}\" font-family=\"JetBrains Mono, SF Mono, Menlo, Apple Symbols, STIXGeneral, monospace\" \
         font-size=\"14\">\n<rect width=\"{w}\" height=\"{h}\" fill=\"{page}\"/>\n",
        w = f64::from(area.width) * cw,
        h = f64::from(area.height) * ch,
        page = rgb(PAGE, PAGE),
    );
    let escape = |t: &str| {
        t.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let cell = &buffer[(x, y)];
            let bg = rgb(cell.bg, PAGE);
            if bg != rgb(PAGE, PAGE) {
                svg += &format!(
                    "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{ch}\" fill=\"{bg}\"/>",
                    f64::from(x) * cw,
                    f64::from(y) * ch,
                    cw + 0.3
                );
            }
        }
        for x in area.left()..area.right() {
            let cell = &buffer[(x, y)];
            let symbol = cell.symbol();
            if skipped(&buffer, x, y) || symbol.trim().is_empty() {
                continue;
            }
            let bold = cell.modifier.contains(Modifier::BOLD);
            svg += &format!(
                "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"{}\"{}>{}</text>",
                f64::from(x) * cw,
                f64::from(y) * ch + ch * 0.76,
                rgb(cell.fg, TEXT),
                if bold { " font-weight=\"700\"" } else { "" },
                escape(symbol)
            );
        }
        svg += "\n";
    }
    if let Some(picture) = std::env::var_os("LIMTUI_CONSOLE_PICTURE") {
        let p = console.ui.parts.picture;
        svg += &format!(
            "<image x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" \
             preserveAspectRatio=\"xMidYMid meet\" xlink:href=\"{}\"/>\n",
            f64::from(p.x) * cw,
            f64::from(p.y) * ch + ch * 0.5,
            f64::from(p.width) * cw,
            f64::from(p.height) * ch - ch,
            picture.to_string_lossy()
        );
    }
    svg += "</svg>\n";
    std::fs::write(path, svg).unwrap();
}

#[test]
fn the_pictures_cells_are_left_to_it() {
    let (mut console, _asked) = console((140, 40));
    console.ui.picturing = true;
    let buffer = drawn(&mut console, &seen());
    let p = console.ui.parts.picture;
    assert!(skipped(&buffer, p.x, p.y) && skipped(&buffer, p.right() - 1, p.bottom() - 1));
    assert!(!skipped(&buffer, p.x - 1, p.y) && !skipped(&buffer, p.x, p.bottom()));
    assert!(text(&buffer).contains("Running"));
}

#[test]
fn clicks_on_the_console_are_its_own_and_on_the_picture_the_machines() {
    let (mut console, asked) = console((140, 40));
    drawn(&mut console, &seen());
    let p = console.ui.parts.picture;
    let middle = (i32::from(p.x + p.width / 2), i32::from(p.y + p.height / 2));
    assert_eq!(
        console.mouse(0, middle, false, false, None),
        Chrome::Picture
    );
    assert_eq!(
        console.mouse(0, at(&console, Hit::Close), false, false, None),
        Chrome::Quit
    );
    assert_eq!(
        console.mouse(0, at(&console, Hit::Home), false, false, None),
        Chrome::Home
    );
    // Released, or moved over, it does nothing but light up.
    assert_eq!(
        console.mouse(0, at(&console, Hit::Home), true, false, None),
        Chrome::Used
    );
    assert_eq!(
        console.mouse(32 + 3, at(&console, Hit::Home), false, false, None),
        Chrome::Used
    );
    assert_eq!(console.ui.hover, Some(Hit::Home));
    // A drag that began on the picture stays the machine's.
    assert_eq!(
        console.mouse(32, at(&console, Hit::Close), false, true, None),
        Chrome::Picture
    );
    console.mouse(0, at(&console, Hit::Inspector), false, false, None);
    assert_eq!(console.ui.inspector, Some(false));
    console.mouse(0, at(&console, Hit::Tab(Tab::Events)), false, false, None);
    assert_eq!(console.ui.tab, Tab::Events);
    console.mouse(0, at(&console, Hit::Screenshot), false, false, None);
    assert!(
        asked
            .try_iter()
            .any(|a| matches!(a, screen::Paint::Screenshot(_)))
    );
}

#[test]
fn in_a_hosts_pane_the_console_says_what_differs_and_asks_the_host_to_copy() {
    let (mut console, painted) = console((140, 40));
    console.ui.hosted = true;
    let bottom = |b: &ratatui::buffer::Buffer| text(b).lines().last().unwrap().to_owned();
    // Esc gives the keys back to Claude Code, which no terminal does.
    let idle = bottom(&drawn(&mut console, &seen()));
    assert!(idle.contains("Esc gives the keys back"), "{idle}");
    // No file is dropped on a pane: Open takes its path.
    console.mouse(32 + 3, at(&console, Hit::Open), false, false, None);
    let said = bottom(&drawn(&mut console, &seen()));
    assert!(said.contains("the path of an app file"), "{said}");
    assert!(!said.contains("drop"), "{said}");
    // Esc gives the keys back, so the prompt says Open cancels it.
    console.mouse(0, at(&console, Hit::Open), false, false, None);
    console.mouse(0, at(&console, Hit::Open), true, false, None);
    let asking = bottom(&drawn(&mut console, &seen()));
    assert!(asking.contains("Open cancels"), "{asking}");
    console.ui.prompt = None;
    // The clipboard is the host's to reach: no escape sequence is written.
    while painted.try_recv().is_ok() {}
    assert!(console.copy("lim ios connect"));
    let written: Vec<u8> = painted
        .try_iter()
        .flat_map(|paint| match paint {
            screen::Paint::Write(bytes) => bytes,
            _ => vec![],
        })
        .collect();
    let line = String::from_utf8(written).unwrap();
    assert_eq!(line, "{\"says\":\"copy\",\"text\":\"lim ios connect\"}\n");
}

#[test]
fn the_footer_is_red_only_for_an_error() {
    let (mut console, _) = console((140, 40));
    // The style of the footer's first word.
    let first = |console: &mut Console| {
        let buffer = drawn(console, &seen());
        let y = buffer.area.bottom() - 1;
        buffer[(1, y)].style()
    };
    console.flash("Installed Demo.apk");
    assert_eq!(first(&mut console).fg, Some(TEXT));
    console.flash_to("Saved the screenshot", Opens::Folder("/tmp".into()));
    let link = first(&mut console);
    assert_eq!(link.fg, Some(TEXT));
    assert!(link.add_modifier.contains(Modifier::UNDERLINED));
    console.flash("error: could not install Demo.apk: no room");
    assert_eq!(first(&mut console).fg, Some(STOPPED));
}

#[test]
fn a_button_under_the_pointer_says_what_it_does_in_the_footer() {
    let (mut console, _) = console((140, 40));
    let bottom = |b: &ratatui::buffer::Buffer| text(b).lines().last().unwrap().to_owned();
    let idle = bottom(&drawn(&mut console, &seen()));
    assert!(idle.contains("Ctrl+Q closes"), "{idle}");
    // Every button of the header has words, so an icon alone is never all.
    for hit in names(&console) {
        assert!(told(hit, &console.ui).is_some(), "{hit:?} says nothing");
    }
    console.mouse(32 + 3, at(&console, Hit::Open), false, false, None);
    let said = bottom(&drawn(&mut console, &seen()));
    assert!(
        said.starts_with(" Open · a web address on the device"),
        "{said}"
    );
    // What a click said stays until it goes: the hover waits for it.
    console.flash("Opened https://example.com");
    let flashed = bottom(&drawn(&mut console, &seen()));
    assert!(flashed.contains("Opened https://example.com"), "{flashed}");
    console.ui.flash = None;
    // Off the buttons: the hint again.
    let p = console.ui.parts.picture;
    console.mouse(
        32 + 3,
        (i32::from(p.x + 1), i32::from(p.y + 1)),
        false,
        false,
        None,
    );
    assert_eq!(bottom(&drawn(&mut console, &seen())), idle);
    // Narrow, where only icons fit, the words are cut to the footer.
    let (mut narrow, _) = self::console((60, 40));
    drawn(&mut narrow, &seen());
    narrow.mouse(32 + 3, at(&narrow, Hit::Close), false, false, None);
    let said = bottom(&drawn(&mut narrow, &seen()));
    assert!(said.starts_with(" Close · close this view"), "{said}");
    assert!(said.trim_end().chars().count() <= 60, "{said}");
}

#[test]
fn the_events_tab_shows_the_newest() {
    let (mut console, _asked) = console((140, 24));
    console.ui.tab = Tab::Events;
    let mut seen = seen();
    seen.events = (0..50)
        .map(|n| Event {
            at: "01:02:03".into(),
            text: format!("event {n}"),
            error: n == 49,
        })
        .collect();
    let shown = text(&drawn(&mut console, &seen));
    assert!(
        shown.contains("Event 49") && !shown.contains("Event 10 "),
        "{shown}"
    );
    // A long one wraps under its words, its end still shown.
    seen.events.push(Event {
        at: "01:02:04".into(),
        text: format!("screenshot saved: ~/{}/end.png", "folder/".repeat(10)),
        error: false,
    });
    let shown = text(&drawn(&mut console, &seen));
    assert!(shown.contains("01:02:04 Screenshot saved: ~/"), "{shown}");
    assert!(
        !shown.contains("fold\n") && !shown.contains(" er/"),
        "{shown}"
    );
    assert!(shown.contains("end.png"), "{shown}");
}

/// Where a button was drawn.
fn at(console: &Console, hit: Hit) -> (i32, i32) {
    let r = console.ui.hits.iter().find(|(_, h)| *h == hit).unwrap().0;
    (i32::from(r.x), i32::from(r.y))
}

fn names(console: &Console) -> Vec<Hit> {
    let ui = &console.ui;
    buttons(&console.about, ui)
        .into_iter()
        .map(|b| b.0)
        .collect()
}

#[test]
fn each_machine_has_its_own_buttons() {
    use Hit::*;
    let (phone, _) = of(Some(Kind::Android), (200, 60), None);
    assert_eq!(
        names(&phone),
        [
            Back, Home, Recents, Rotate, Inspect, Sound, Record, Open, Screenshot, Connect,
            Inspector, Close
        ]
    );
    let (iphone, _) = of(Some(Kind::Iphone), (200, 60), None);
    assert!(!names(&iphone).contains(&Back) && names(&iphone).contains(&Inspect));
    let (mac, _) = of(Some(Kind::Macos), (200, 60), None);
    assert_eq!(
        names(&mac),
        [Sound, Record, Open, Screenshot, Connect, Inspector, Close]
    );
    let (mut desktop, _) = of(Some(Kind::Windows), (200, 60), None);
    assert_eq!(
        names(&desktop),
        [Sound, Record, Open, Screenshot, Inspector, Close]
    );
    let (demo, _) = of(None, (200, 60), None);
    assert_eq!(names(&demo), [Home, Screenshot, Inspector, Close]);
    // A machine whose answer has no sound: no Sound.
    desktop.heard(Heard::Sound(false));
    assert_eq!(
        names(&desktop),
        [Record, Open, Screenshot, Inspector, Close]
    );
}

#[test]
fn each_machine_has_limruns_tabs_and_ours_after() {
    use Tab::*;
    let tabs_of = |kind: Option<Kind>| {
        let (console, _) = of(kind, (200, 60), None);
        let side = kind.map(|k| Side::new(k, "x", None, Arc::new(|_| {})));
        let ui = &console.ui;
        tabs(&console.about, ui, side.as_ref())
    };
    assert_eq!(
        tabs_of(Some(Kind::Iphone)),
        [Console, Events, Network, Perf, Stats, Logs]
    );
    assert_eq!(
        tabs_of(Some(Kind::Android)),
        [Console, Events, Network, Perf, Stats, Logs]
    );
    assert_eq!(
        tabs_of(Some(Kind::Macos)),
        [Console, Events, Network, Perf, Stats]
    );
    assert_eq!(tabs_of(Some(Kind::Windows)), [Events, Stats]);
    assert_eq!(tabs_of(None), [Events, Stats]);
}

#[test]
fn tabs_that_do_not_fit_go_on_a_second_row() {
    let (mut console, _) = console((200, 60));
    console.ui.inspector = Some(true);
    laid(&mut console);
    // Drawn with a machine's side, so its tabs are all there.
    let ui = &mut console.ui;
    let side = Side::new(Kind::Iphone, "x", None, Arc::new(|_| {}));
    let mut terminal = Terminal::new(TestBackend::new(200, 60)).unwrap();
    let mut hits = vec![];
    terminal
        .draw(|f| hits = draw(f, &console.about, ui, &seen(), Some(&side), None).hits)
        .unwrap();
    let rows: Vec<u16> = [Tab::Console, Tab::Logs]
        .iter()
        .map(|t| hits.iter().find(|(_, h)| *h == Hit::Tab(*t)).unwrap().0.y)
        .collect();
    assert_eq!(rows[1], rows[0] + 1, "Logs wraps below Console");
    ui.hits = hits;
}

#[test]
fn connect_shows_limruns_commands_with_the_token_hidden() {
    let about = About::of(Some(Kind::Android), "android_1");
    let api = Api::reached_with(
        &json!({"status": {"apiUrl": "https://x/i", "endpointWebSocketUrl": "wss://x/s",
            "token": "secret", "mcpUrl": "https://x/i/mcp", "adbWebSocketUrl": "wss://x/adb"}}),
    );
    let all = commands(&about, Some(&api));
    assert_eq!(all.len(), 2);
    let (title, shown, copied) = &all[0];
    assert_eq!(*title, "Command line");
    assert!(!shown.contains("secret") && shown.contains("••••"));
    assert_eq!(
        copied,
        "lim android set-instance \\\n  --api-url 'https://x/i' \\\n  --token 'secret' \\\n  --adb-websocket-url 'wss://x/adb'\nlim android connect"
    );
    let (_, shown, copied) = &all[1];
    assert!(!shown.contains("secret"));
    assert!(copied.starts_with("claude mcp add simulator --transport http"));
    assert!(copied.ends_with("--header 'Authorization: Bearer secret'"));
}

#[test]
fn web_addresses_in_a_log_are_links_wherever_it_wraps() {
    assert_eq!(
        urls("see https://a.b/c, or (http://x.y/z).")
            .iter()
            .map(|u| u.2.as_str())
            .collect::<Vec<_>>(),
        ["https://a.b/c", "http://x.y/z"]
    );
    assert!(urls("https:// alone").is_empty());
    // 18 wide: 16 a piece, the address running onto the second.
    let line = "go https://example.com/long/path now".to_owned();
    let all = pieces(&[line], 18);
    assert_eq!(all.len(), 3);
    let link = "https://example.com/long/path".to_owned();
    assert_eq!(all[0].links, vec![(3, 16, link.clone())]);
    assert_eq!(all[1].links, vec![(2, 18, link)]);
    assert!(all[2].links.is_empty(), "the address ended before \" now\"");
}

#[test]
fn a_sparkline_keeps_the_newest_at_the_right() {
    assert_eq!(spark(&[0.0, 1.0], 4), "  ▁█");
    // Six samples in three cells: each the mean of two.
    assert_eq!(spark(&[0.0, 0.0, 1.0, 1.0, 2.0, 2.0], 3), "▁▅█");
    assert_eq!(spark(&[], 3), "");
}

#[test]
fn a_request_reads_in_a_line() {
    let request = Request {
        method: "GET".into(),
        url: "http://localhost:8080/api/items?page=2".into(),
        status: Some(200),
        ms: Some(12.4),
        bytes: Some(2048),
        entry: Value::Null,
    };
    let line = request_line(&request, 60).to_string();
    assert_eq!(line, "GET 200 localhost:8080/api/items?page=2 12 ms 2.0 KB");
    let narrow = request_line(&request, 30).to_string();
    assert!(
        narrow.chars().count() <= 30 && narrow.contains('…'),
        "{narrow}"
    );
}

#[test]
fn a_narrow_header_keeps_home_and_close() {
    let (mut console, _asked) = of(Some(Kind::Android), (60, 40), None);
    let shown = text(&drawn(&mut console, &seen()));
    let header = shown.lines().nth(1).unwrap().to_owned();
    assert!(header.contains('⌂') && header.contains('✕'), "{header}");
    assert!(!header.contains('⇪'), "{header}");
}

#[test]
fn a_long_model_name_is_cut_and_leaves_the_buttons_their_room() {
    let (mut console, _asked) = of(Some(Kind::Iphone), (120, 40), None);
    console.ui.model = Some("iPhone ".repeat(40));
    let shown = text(&drawn(&mut console, &seen()));
    let header = shown.lines().nth(1).unwrap().to_owned();
    assert!(header.contains('…') && header.contains('✕'), "{header}");
    // Every button, by its glyph at least.
    for button in buttons(&console.about, &console.ui) {
        assert!(header.contains(button.1), "{} in {header}", button.1);
    }
    // Narrow, Close still.
    let (mut console, _asked) = of(Some(Kind::Iphone), (40, 40), None);
    console.ui.model = Some("iPhone ".repeat(40));
    let shown = text(&drawn(&mut console, &seen()));
    let header = shown.lines().nth(1).unwrap().to_owned();
    assert!(header.contains('✕'), "{header}");
}

#[test]
fn the_prompt_takes_the_keys_and_opens_a_web_address_on_a_phone() {
    let (mut console, _controls, mut asked) = wired(Kind::Iphone);
    drawn(&mut console, &seen());
    assert!(
        !console.key(&Input::Text("x".into())),
        "no prompt, keys are the machine's"
    );
    console.mouse(0, at(&console, Hit::Open), false, false, None);
    assert!(console.key(&Input::Text("example.com/a".into())));
    assert!(console.key(&Input::Key(Key::Backspace)));
    assert!(text(&drawn(&mut console, &seen())).contains("Open › example.com/"));
    assert!(console.key(&Input::Key(Key::Enter)));
    assert_eq!(console.ui.prompt, None);
    assert_eq!(
        asked.try_recv().unwrap(),
        json!({"type": "openUrl", "url": "https://example.com/"})
    );
    // Escape closes it, and sends nothing.
    console.mouse(0, at(&console, Hit::Open), false, false, None);
    console.key(&Input::Text("x".into()));
    console.key(&Input::Key(Key::Escape));
    assert_eq!(console.ui.prompt, None);
    assert!(asked.try_recv().is_err());
}

#[test]
fn the_buttons_send_what_limruns_do() {
    let (mut console, mut controls, mut asked) = wired(Kind::Android);
    drawn(&mut console, &seen());
    // Android turns by its own setting, through adbShell: nothing on the channel.
    console.mouse(0, at(&console, Hit::Rotate), false, false, None);
    assert!(controls.try_recv().is_err());
    console.mouse(0, at(&console, Hit::Back), false, false, None);
    assert_eq!(controls.try_recv().unwrap(), control::key(4)[0]);
    assert_eq!(controls.try_recv().unwrap(), control::key(4)[1]);
    console.mouse(0, at(&console, Hit::Sound), false, false, None);
    assert_eq!(
        asked.try_recv().unwrap(),
        json!({"type": "speakerAudio", "enabled": true})
    );
    assert!(console.ui.sound);
}

#[test]
fn inspecting_points_at_elements_and_keeps_the_mouse_from_the_machine() {
    let (mut console, _controls, _asked) = wired(Kind::Iphone);
    drawn(&mut console, &seen());
    // The inspector hidden first: inspecting shows it.
    console.ui.inspector = Some(false);
    laid(&mut console);
    assert_eq!(console.ui.parts.inspector.width, 0);
    console.mouse(0, at(&console, Hit::Inspect), false, false, None);
    assert_eq!(console.ui.tab, Tab::Element);
    laid(&mut console);
    assert!(console.ui.parts.inspector.width > 0);
    let tree = json!({"frame": {"x": 0, "y": 0, "width": 400, "height": 800},
        "children": [{"frame": {"x": 0, "y": 0, "width": 200, "height": 100}, "AXLabel": "Search", "type": "Button"}]});
    console.heard(Heard::Machine(
        json!({"type": "elementTreeResult", "id": "limtui-tree-1", "json": tree.to_string()}),
    ));
    let p = console.ui.parts.picture;
    let middle = (i32::from(p.x + p.width / 2), i32::from(p.y + p.height / 2));
    // A tenth across and down the device's screen: on the button.
    let device = Some((0.1, 0.1));
    assert_eq!(console.mouse(0, middle, false, false, device), Chrome::Used);
    assert_eq!(console.ui.inspect.chosen, Some(0));
    let marks = console.ui.inspect.marks();
    assert_eq!(marks.len(), 2);
    assert_eq!((marks[0].width, marks[0].height), (0.5, 0.125));
    assert!(text(&drawn(&mut console, &seen())).contains("Search"));
    // The chosen element's actions, as Limrun's viewer has them: no id
    // here, so no Copy AXUniqueId. Copied as a host would, not on this
    // computer's clipboard.
    console.ui.hosted = true;
    let shown = text(&drawn(&mut console, &seen()));
    assert!(
        shown.contains(" Tap ") && shown.contains(" Copy selector "),
        "{shown}"
    );
    assert!(!shown.contains("Copy AXUniqueId"), "{shown}");
    // Tap taps where it was chosen.
    assert_eq!(
        console.mouse(0, at(&console, Hit::Tap), false, false, None),
        Chrome::Tap(0.1, 0.1)
    );
    console.mouse(0, at(&console, Hit::CopySelector), false, false, None);
    assert_eq!(
        console.ui.flash.as_ref().map(|f| f.0.as_str()),
        Some("Copied the selector")
    );
    // Off again: the picture is the machine's.
    console.mouse(0, at(&console, Hit::Inspect), false, false, None);
    assert_eq!(
        console.mouse(0, middle, false, false, device),
        Chrome::Picture
    );
    assert!(console.ui.inspect.marks().is_empty());
}

#[test]
fn the_inspector_is_dragged_wider() {
    let (mut console, _asked) = console((200, 60));
    drawn(&mut console, &seen());
    let edge = console.ui.parts.inspector.x;
    let row = 20;
    console.mouse(0, (i32::from(edge), row), false, false, None);
    console.mouse(32, (150, row), false, false, None);
    console.mouse(0, (150, row), true, false, None);
    let width = console.ui.inspector_width;
    assert_eq!(width, 50);
    let area = Rect::new(0, 0, 200, 60);
    assert_eq!(arrange(area, None, width, None).inspector.width, 50);
    // The terminal made narrow mid-drag: the inspector keeps its least.
    let edge = i32::from(console.ui.parts.inspector.x);
    console.mouse(0, (edge, row), false, false, None);
    console.ui.size = (50, 60);
    console.mouse(32, (10, row), false, false, None);
    assert_eq!(console.ui.inspector_width, NARROWEST);
}

#[test]
fn a_dropped_file_reads_as_its_path() {
    assert_eq!(
        dropped("/tmp/My\\ App.ipa"),
        Some(PathBuf::from("/tmp/My App.ipa"))
    );
    assert_eq!(
        dropped("'/tmp/My App.ipa' "),
        Some(PathBuf::from("/tmp/My App.ipa"))
    );
    assert_eq!(dropped("hello world"), None);
    assert_eq!(dropped("/a\n/b"), None);
    let about = About::of(Some(Kind::Android), "android_1");
    assert!(about.installs(Path::new("/x/app-debug.apk")));
    assert!(!about.installs(Path::new("/x/notes.txt")));
}

#[test]
fn a_save_never_takes_an_earlier_ones_place() {
    let folder = std::env::temp_dir().join(format!("limtui-unused-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("limtui-x-20261221-120000.png");
    assert_eq!(unused(path.clone()), path);
    // Named once and not yet written, as a screenshot waits for a frame:
    // the next in that second is named apart all the same.
    assert_eq!(
        unused(path.clone()),
        folder.join("limtui-x-20261221-120000-2.png")
    );
    std::fs::write(folder.join("build.log"), "").unwrap();
    assert_eq!(unused(folder.join("build.log")), folder.join("build-2.log"));
    let _ = std::fs::remove_dir_all(&folder);
}
