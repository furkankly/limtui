//! `lim`'s and limview's settings, handed to a view in a split: the
//! terminal starts it with its own environment, and a setting may hold a key
//! (`LIM_API_KEY`), which never goes on a command line, where any process on
//! this computer can read it. They go in a file only this user can read,
//! named on the split's command line, which the view reads and removes as it
//! starts.

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

/// The variable that names the file.
pub const VAR: &str = "LIMVIEW_SETTINGS";

/// Whether a variable is `lim`'s or limview's.
fn ours(name: &str) -> bool {
    name.starts_with("LIM") && name != VAR
}

/// Writes this process's settings to a file of their own: its path, or
/// None where there are none.
pub fn write() -> Result<Option<PathBuf>, String> {
    write_of(std::env::vars_os())
}

fn write_of(
    vars: impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
) -> Result<Option<PathBuf>, String> {
    let settings: BTreeMap<String, String> = vars
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .filter(|(name, _)| ours(name))
        .collect();
    if settings.is_empty() {
        return Ok(None);
    }
    let path = std::env::temp_dir().join(format!(
        "limview-settings-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .map_err(|e| format!("could not hand the split its settings: {e}"))?;
    let text = serde_json::to_string(&settings).map_err(|e| e.to_string())?;
    file.write_all(text.as_bytes())
        .map_err(|e| format!("could not hand the split its settings: {e}"))?;
    Ok(Some(path))
}

/// Takes in the settings a split was handed, and removes their file. Run
/// first, before any thread starts.
pub fn read() {
    let Some(path) = std::env::var_os(VAR).map(PathBuf::from) else {
        return;
    };
    // SAFETY: called first in main, while this is the only thread.
    unsafe { std::env::remove_var(VAR) };
    let text = std::fs::read_to_string(&path);
    let _ = std::fs::remove_file(&path);
    let Ok(settings) = text.map(|t| serde_json::from_str::<BTreeMap<String, String>>(&t)) else {
        return;
    };
    for (name, value) in settings.into_iter().flatten().filter(|(n, _)| ours(n)) {
        // SAFETY: as above.
        unsafe { std::env::set_var(name, value) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_go_by_a_file_only_this_user_reads() {
        use std::os::unix::fs::PermissionsExt;
        let vars = [
            ("LIM_API_KEY", "key"),
            ("LIMVIEW_LOG", "/l"),
            ("PATH", "/bin"),
            (VAR, "x"),
        ]
        .map(|(n, v)| (n.into(), v.into()));
        let path = write_of(vars.into_iter()).unwrap().unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(mode & 0o077, 0, "no one else reads it");
        let got: BTreeMap<String, String> = serde_json::from_str(&text).unwrap();
        // Only lim's and limview's go.
        assert_eq!(
            got.keys().collect::<Vec<_>>(),
            ["LIMVIEW_LOG", "LIM_API_KEY"]
        );
        assert_eq!(write_of(std::iter::empty()).unwrap(), None);
    }
}
