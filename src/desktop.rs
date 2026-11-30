//! Wayland desktops take a window's icon from the desktop entry named after its app id, not from the window. So
//! the window gets a hidden entry (NoDisplay: it isn't in the applications menu) and the icon it names:
//!   ~/.local/share/applications/bedrock-uwp-downloader.desktop
//!   ~/.local/share/icons/hicolor/256x256/apps/bedrock-uwp-downloader.png
//! They're only written, and the desktop's caches only refreshed, when something in them changed.
use crate::icon;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const APP_ID: &str = "bedrock-uwp-downloader";

fn data_home() -> PathBuf {
    match std::env::var_os("XDG_DATA_HOME") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp")).join(".local/share"),
    }
}

/// A path quoted for a desktop entry's Exec key.
fn exec_quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn entry(exe: &Path, icon: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Bedrock UWP Downloader\nComment=Download Minecraft Bedrock UWP packages\n\
         Exec={}\nIcon={}\nTerminal=false\nNoDisplay=true\nStartupWMClass={APP_ID}\n",
        exec_quote(&exe.to_string_lossy()),
        icon.display()
    )
}

/// Write `data` to `path` unless it already holds exactly that. True if it was written.
fn write_if_changed(path: &Path, data: &[u8]) -> bool {
    if std::fs::read(path).map(|d| d == data).unwrap_or(false) {
        return false;
    }
    let Some(dir) = path.parent() else { return false };
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let tmp = dir.join(format!(".{APP_ID}.tmp"));
    std::fs::write(&tmp, data).and_then(|_| std::fs::rename(&tmp, path)).is_ok()
}

fn run_quiet(cmd: &str, args: &[&std::ffi::OsStr]) {
    let _ = Command::new(cmd).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// Make sure the hidden entry and icon are in place and point at this binary.
pub fn ensure_entry() {
    let Ok(exe) = std::env::current_exe() else { return };
    let data = data_home();
    let icon_path = data.join("icons/hicolor/256x256/apps").join(format!("{APP_ID}.png"));
    let apps = data.join("applications");
    let wrote_icon = write_if_changed(&icon_path, &icon::png());
    let wrote_entry = write_if_changed(&apps.join(format!("{APP_ID}.desktop")), entry(&exe, &icon_path).as_bytes());
    if !(wrote_icon || wrote_entry) {
        return;
    }
    run_quiet("update-desktop-database", &[apps.as_os_str()]);
    let hicolor = data.join("icons/hicolor");
    run_quiet("gtk-update-icon-cache", &["-f".as_ref(), "-t".as_ref(), hicolor.as_os_str()]);
    run_quiet("kbuildsycoca6", &[]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries() {
        assert_eq!(exec_quote("/a b/x$y%z"), "\"/a b/x\\$y%%z\"");
        let e = entry(Path::new("/opt/bud"), Path::new("/i.png"));
        assert!(e.contains("\nExec=\"/opt/bud\"\n"));
        assert!(e.contains("\nNoDisplay=true\n"));
        assert!(e.contains("\nStartupWMClass=bedrock-uwp-downloader\n"));
    }
}
