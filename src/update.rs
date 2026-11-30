//! Self-update from GitHub releases: the release's binary, checked against its SHA-256 file, replaces this one.
use crate::net;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const REPO: &str = "geoffwoollams/bedrock-uwp-downloader";
pub const ASSET: &str = "bedrock-uwp-downloader-x86_64";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Deserialize, Clone, Debug)]
pub struct Asset {
    pub name: String,
    pub browser_download_url: String,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

impl Release {
    fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|a| a.name == name)
    }
}

/// Compare dotted versions, ignoring a leading "v": "0.10.0" > "0.9.3".
pub fn newer(candidate: &str, current: &str) -> bool {
    fn parts(v: &str) -> Vec<u64> {
        v.trim_start_matches('v').split(['.', '-']).map(|p| p.parse().unwrap_or(0)).collect()
    }
    let (a, b) = (parts(candidate), parts(current));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

/// Running from a source checkout (cargo's target/ inside this repository): never replaced by an update.
pub fn dev_build() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    exe.ancestors().skip(1).any(|d| {
        std::fs::read_to_string(d.join("Cargo.toml")).map(|t| t.contains("name = \"bedrock-uwp-downloader\"")).unwrap_or(false)
    })
}

/// This binary's path. After an update has replaced the file, /proc/self/exe says "<path> (deleted)".
fn exe_path() -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?;
    let s = p.to_string_lossy();
    Some(PathBuf::from(s.strip_suffix(" (deleted)").unwrap_or(&s)))
}

/// Can this binary replace itself? Not a development build, and its folder is writable.
pub fn can_update() -> bool {
    if dev_build() {
        return false;
    }
    let Some(dir) = exe_path().and_then(|p| p.parent().map(Path::to_path_buf)) else { return false };
    let Ok(c) = std::ffi::CString::new(dir.to_string_lossy().as_bytes()) else { return false };
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

/// A newer release on GitHub, if there is one.
pub fn check() -> Result<Option<Release>, String> {
    let r: Release = net::agent()
        .get(&format!("https://api.github.com/repos/{REPO}/releases/latest"))
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("couldn't reach GitHub: {e}"))?
        .into_json()
        .map_err(|e| format!("unexpected answer from GitHub: {e}"))?;
    Ok((newer(&r.tag_name, VERSION) && r.asset(ASSET).is_some()).then_some(r))
}

/// Download the release's binary, check it, and put it in place of this one. The caller restarts.
pub fn apply(r: &Release, mut progress: impl FnMut(f32)) -> Result<PathBuf, String> {
    use std::os::unix::fs::PermissionsExt;
    let asset = r.asset(ASSET).ok_or("the release has no binary")?;
    let sum = r.asset(&format!("{ASSET}.sha256")).ok_or("the release has no checksum")?;
    let text = net::agent().get(&sum.browser_download_url).call().map_err(|e| e.to_string())?.into_string().map_err(|e| e.to_string())?;
    let expected = text.split_whitespace().next().unwrap_or("").to_lowercase();
    if expected.len() != 64 {
        return Err("unreadable checksum".into());
    }
    let cur = exe_path().ok_or("can't tell where this program is")?;
    let dir = cur.parent().ok_or("bad path")?;
    let tmp = dir.join(".bedrock-uwp-downloader.new");
    let resp = net::agent().get(&asset.browser_download_url).call().map_err(|e| format!("download failed: {e}"))?;
    let total: u64 = resp.header("Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut out = std::fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let mut reader = resp.into_reader();
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut done = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("download interrupted: {e}"))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        hash.update(&buf[..n]);
        done += n as u64;
        if total > 0 {
            progress(done as f32 / total as f32);
        }
    }
    drop(out);
    let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != expected {
        let _ = std::fs::remove_file(&tmp);
        return Err("the download doesn't match its checksum".into());
    }
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &cur).map_err(|e| e.to_string())?;
    Ok(cur)
}

/// Replace this process with the binary at `exe`, without arguments.
pub fn restart(exe: &Path) -> ! {
    use std::os::unix::process::CommandExt;
    let err = std::process::Command::new(exe).exec();
    eprintln!("couldn't restart: {err}");
    std::process::exit(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("v0.10.0", "0.9.3"));
        assert!(!newer("v0.1.0", "0.1.0"));
        assert!(newer("0.1.1", "0.1"));
    }
}
