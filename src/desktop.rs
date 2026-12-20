//! This computer: opening a file, a folder or a web address on it, and
//! where what limtui saves goes.

use std::path::{Path, PathBuf};

/// What a click on a link opens, on this computer.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Opens {
    File(PathBuf),
    /// Shown in its folder: a file with no app to open it.
    Folder(PathBuf),
    Url(String),
}

/// Opens a file as a double click on it would, in the app that shows it.
pub(crate) fn show(path: &Path) -> std::io::Result<()> {
    open_here(&Opens::File(path.to_owned()))
}

/// Opens a file, a folder or a web address on this computer.
pub(crate) fn open_here(opens: &Opens) -> std::io::Result<()> {
    // Only a web page: an address the machine or a log gave is never an app
    // or a script opened here.
    if let Opens::Url(url) = opens {
        let lower = url.to_ascii_lowercase();
        if !(lower.starts_with("https://") || lower.starts_with("http://")) {
            return Err(std::io::Error::other("only a web address opens here"));
        }
    }
    // limtui runs on macOS and Linux only.
    let mut opener = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else {
        std::process::Command::new("xdg-open")
    };
    match opens {
        Opens::File(path) => drop(opener.arg(path)),
        Opens::Url(url) => drop(opener.arg(url)),
        // In its folder, chosen there where the system can.
        Opens::Folder(path) if cfg!(target_os = "macos") => drop(opener.arg("-R").arg(path)),
        Opens::Folder(path) => drop(opener.arg(path.parent().unwrap_or(Path::new(".")))),
    }
    let mut child = opener
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    // Waited for apart, so it leaves no zombie and the console waits for nothing.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Where the files limtui saves go, made when first needed:
/// `~/Downloads/limtui`, or `LIMTUI_SAVES` where it is set.
pub(crate) fn saves() -> PathBuf {
    let folder = std::env::var_os("LIMTUI_SAVES")
        .filter(|f| !f.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
            Some(PathBuf::from(home).join("Downloads").join("limtui"))
        })
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    // Should it not be made, saving there says why.
    let _ = std::fs::create_dir_all(&folder);
    folder
}

/// Where a file limtui saves goes: a screenshot, a recording, a log.
pub(crate) fn place(name: &str) -> PathBuf {
    saves().join(name)
}

/// A path as people write it: the home folder as ~.
pub(crate) fn homely(path: &Path) -> String {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    match home
        .as_deref()
        .and_then(|home| path.strip_prefix(home).ok())
    {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// The web addresses in `text`: where each starts and ends, in characters,
/// and the address.
pub(crate) fn urls(text: &str) -> Vec<(usize, usize, String)> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = vec![];
    let mut at = 0;
    while at < chars.len() {
        let rest: String = chars[at..chars.len().min(at + 8)].iter().collect();
        if !(rest.starts_with("http://") || rest.starts_with("https://")) {
            at += 1;
            continue;
        }
        let mut end = at;
        while end < chars.len() && !chars[end].is_whitespace() && !"\"'<>`".contains(chars[end]) {
            end += 1;
        }
        // Not the stop or bracket that follows it in a sentence.
        while end > at && ".,;:!?)]}".contains(chars[end - 1]) {
            end -= 1;
        }
        let url: String = chars[at..end].iter().collect();
        if url.len() > "https://".len() {
            found.push((at, end, url));
        }
        at = end.max(at + 1);
    }
    found
}
