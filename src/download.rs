//! Downloading a package: a fresh link from Microsoft's update service, then the file over HTTP into a `.part` file
//! that a later attempt carries on from, then a SHA-1 check against the bundled list before it gets its real name.
use crate::catalog::Version;
use crate::{fe3, net};
use sha1::{Digest, Sha1};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    Linking,
    Downloading,
    Checking,
}

/// The user's downloads folder: XDG_DOWNLOAD_DIR from ~/.config/user-dirs.dirs, else ~/Downloads.
pub fn downloads_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"));
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
    if let Ok(text) = std::fs::read_to_string(config.join("user-dirs.dirs")) {
        if let Some(dir) = parse_user_dirs(&text, &home) {
            return dir;
        }
    }
    home.join("Downloads")
}

fn parse_user_dirs(text: &str, home: &Path) -> Option<PathBuf> {
    let line = text.lines().map(str::trim).find(|l| l.starts_with("XDG_DOWNLOAD_DIR="))?;
    let value = line["XDG_DOWNLOAD_DIR=".len()..].trim_matches('"');
    let dir = match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None if value.starts_with('/') => PathBuf::from(value),
        None => return None,
    };
    (dir != *home).then_some(dir)
}

pub fn target(v: &Version, dir: &Path) -> PathBuf {
    dir.join(v.file_name())
}

fn part_path(dest: &Path) -> PathBuf {
    let mut s = dest.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

/// Already downloaded (judged by its size, which is quick; the SHA-1 was checked when it was saved).
pub fn is_downloaded(v: &Version, dir: &Path) -> bool {
    std::fs::metadata(target(v, dir)).map(|m| m.len() == v.size).unwrap_or(false)
}

/// Bytes of an unfinished download that a new attempt would carry on from.
pub fn partial(v: &Version, dir: &Path) -> u64 {
    std::fs::metadata(part_path(&target(v, dir))).map(|m| m.len()).unwrap_or(0)
}

pub fn sha1_file(path: &Path, cancel: &AtomicBool, mut progress: impl FnMut(u64)) -> Result<String, String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut h = Sha1::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        done += n as u64;
        progress(done);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Download `v` into `dir`. `report(stage, done, total)` is called often; `cancel` stops it, keeping the part
/// downloaded so far for next time. Returns the saved file.
pub fn download(
    v: &Version,
    dir: &Path,
    cancel: &AtomicBool,
    mut report: impl FnMut(Stage, u64, u64),
) -> Result<PathBuf, String> {
    let dest = target(v, dir);
    if is_downloaded(v, dir) {
        return Ok(dest);
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let part = part_path(&dest);
    if std::fs::metadata(&part).map(|m| m.len() > v.size).unwrap_or(false) {
        let _ = std::fs::remove_file(&part);
    }

    report(Stage::Linking, 0, v.size);
    let url = fe3::download_url(&v.update_id, &v.sha1)?;

    let mut failures = 0;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if have == v.size {
            break;
        }
        match fetch(&url, &part, have, v.size, cancel, &mut report) {
            Ok(()) => failures = 0,
            Err(Fetch::Fatal(e)) => return Err(e),
            Err(Fetch::Retry(e)) => {
                failures += 1;
                if failures > 5 {
                    return Err(format!("download interrupted: {e}"));
                }
                std::thread::sleep(std::time::Duration::from_secs(2 * failures));
            }
        }
    }

    report(Stage::Checking, 0, v.size);
    let got = sha1_file(&part, cancel, |d| report(Stage::Checking, d, v.size))?;
    if got != v.sha1 {
        let _ = std::fs::remove_file(&part);
        return Err(format!("the download is damaged (SHA-1 {got}, expected {}); it was removed, try again", v.sha1));
    }
    std::fs::rename(&part, &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    Ok(dest)
}

enum Fetch {
    Retry(String),
    Fatal(String),
}

fn fetch(
    url: &str,
    part: &Path,
    have: u64,
    total: u64,
    cancel: &AtomicBool,
    report: &mut impl FnMut(Stage, u64, u64),
) -> Result<(), Fetch> {
    let mut req = net::agent().get(url);
    if have > 0 {
        req = req.set("Range", &format!("bytes={have}-"));
    }
    let resp = match req.call() {
        Ok(r) => r,
        Err(ureq::Error::Status(403 | 404 | 410, _)) => {
            return Err(Fetch::Fatal("the download link expired; start the download again".into()))
        }
        Err(ureq::Error::Status(code, _)) if code >= 500 => return Err(Fetch::Retry(format!("HTTP {code}"))),
        Err(ureq::Error::Status(code, _)) => return Err(Fetch::Fatal(format!("Microsoft's server answered HTTP {code}"))),
        Err(e) => return Err(Fetch::Retry(e.to_string())),
    };
    let resumed = resp.status() == 206;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(part)
        .map_err(|e| Fetch::Fatal(format!("{}: {e}", part.display())))?;
    let mut done = if resumed { have } else { 0 };
    file.set_len(done).map_err(|e| Fetch::Fatal(e.to_string()))?;
    file.seek(std::io::SeekFrom::Start(done)).map_err(|e| Fetch::Fatal(e.to_string()))?;
    let mut reader = resp.into_reader();
    let mut buf = vec![0u8; 1 << 16];
    let mut last = std::time::Instant::now();
    report(Stage::Downloading, done, total);
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = file.flush();
            return Err(Fetch::Fatal("Cancelled".into()));
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                let _ = file.flush();
                return Err(Fetch::Retry(e.to_string()));
            }
        };
        if done + n as u64 > total {
            drop(file);
            let _ = std::fs::remove_file(part);
            return Err(Fetch::Fatal("the server sent more than the package's size".into()));
        }
        file.write_all(&buf[..n]).map_err(|e| Fetch::Fatal(format!("couldn't write {}: {e}", part.display())))?;
        done += n as u64;
        if last.elapsed().as_millis() >= 100 {
            report(Stage::Downloading, done, total);
            last = std::time::Instant::now();
        }
    }
    file.flush().map_err(|e| Fetch::Fatal(e.to_string()))?;
    report(Stage::Downloading, done, total);
    if done < total {
        return Err(Fetch::Retry("the connection closed early".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_dirs() {
        let home = Path::new("/home/u");
        assert_eq!(parse_user_dirs("XDG_DOWNLOAD_DIR=\"$HOME/Téléchargements\"\n", home), Some(home.join("Téléchargements")));
        assert_eq!(parse_user_dirs("XDG_DOWNLOAD_DIR=\"/data/dl\"", home), Some(PathBuf::from("/data/dl")));
        assert_eq!(parse_user_dirs("XDG_DOWNLOAD_DIR=\"$HOME/\"", home), None);
        assert_eq!(parse_user_dirs("XDG_MUSIC_DIR=\"$HOME/Music\"", home), None);
    }

    #[test]
    fn hashing() {
        let dir = std::env::temp_dir().join(format!("bud-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("x");
        std::fs::write(&f, b"abc").unwrap();
        let h = sha1_file(&f, &AtomicBool::new(false), |_| {}).unwrap();
        assert_eq!(h, "a9993e364706816aba3e25717850c26c9cd0d89d");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
