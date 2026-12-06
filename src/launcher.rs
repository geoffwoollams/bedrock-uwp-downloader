//! Finding Pogue (github.com/geoffwoollams/pogue; formerly wine-uwp-gui and UWP Launcher), to hand it a downloaded
//! package to install.
use std::path::{Path, PathBuf};

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn data_home() -> PathBuf {
    match std::env::var_os("XDG_DATA_HOME") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => home().join(".local/share"),
    }
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata().map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

/// The program in a desktop entry's Exec line: its first word, unquoted.
fn exec_program(entry: &str) -> Option<PathBuf> {
    let line = entry.lines().find_map(|l| l.trim().strip_prefix("Exec="))?.trim();
    let prog = match line.strip_prefix('"') {
        Some(rest) => &rest[..rest.find('"')?],
        None => line.split_whitespace().next()?,
    };
    Some(PathBuf::from(prog))
}

/// Pogue's binary: its installed copy, `pogue` on PATH, or whatever its menu entry starts. Pogue 0.4 and older were
/// called wine-uwp-gui (installed as ~/.local/share/wine-uwp-gui/bin/wine-uwp-gui, menu entry wine-uwp-gui.desktop),
/// which is looked for too: Pogue 0.5 moves those to its new names when it first starts, leaving links by the old ones.
pub fn find() -> Option<PathBuf> {
    for installed in [data_home().join("pogue/bin/pogue"), data_home().join("wine-uwp-gui/bin/wine-uwp-gui")] {
        if is_executable(&installed) {
            return Some(installed);
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for name in ["pogue", "pogue-x86_64", "wine-uwp-gui"] {
            if let Some(p) = std::env::split_paths(&path).map(|d| d.join(name)).find(|p| is_executable(p)) {
                return Some(p);
            }
        }
    }
    ["pogue.desktop", "wine-uwp-gui.desktop"].into_iter().find_map(|name| {
        let entry = std::fs::read_to_string(data_home().join("applications").join(name)).ok()?;
        exec_program(&entry).filter(|p| p.is_absolute() && is_executable(p))
    })
}

/// Open `package` in Pogue, which offers to install it.
pub fn open(exe: &Path, package: &Path) -> Result<(), String> {
    std::process::Command::new(exe)
        .arg(package)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("couldn't start Pogue: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_lines() {
        assert_eq!(exec_program("[Desktop Entry]\nExec=\"/a b/wine-uwp-gui\" %F\n"), Some(PathBuf::from("/a b/wine-uwp-gui")));
        assert_eq!(exec_program("Exec=/opt/wine-uwp-gui %F"), Some(PathBuf::from("/opt/wine-uwp-gui")));
        assert_eq!(exec_program("Exec=\"/h/.local/share/pogue/bin/pogue\" %F"), Some(PathBuf::from("/h/.local/share/pogue/bin/pogue")));
        assert_eq!(exec_program("Name=x"), None);
    }
}
