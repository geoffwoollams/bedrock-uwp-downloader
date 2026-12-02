//! The Minecraft Bedrock UWP builds this app knows, bundled in the binary (data/versions.json). UWP builds stopped
//! when Minecraft moved to GDK packages, so the list doesn't change. Each entry names its Windows Update update ID,
//! which Microsoft's update service turns into a download link, and the package's file name, size, SHA-1 and date,
//! recorded from Microsoft's servers when the list was made (scripts/gather-versions.py).
use serde::Deserialize;

const DATA: &str = include_str!("../data/versions.json");

#[derive(Deserialize, Clone, Debug)]
pub struct Version {
    /// "1.21.114.1"
    pub version: String,
    pub update_id: String,
    pub preview: bool,
    /// Microsoft's file name, "Microsoft.MinecraftUWP_1.21.11401.0_x64__8wekyb3d8bbwe.Appx"
    pub package: String,
    pub size: u64,
    /// Lower-case hex SHA-1 of the package, as Microsoft's update service gives it.
    pub sha1: String,
    /// When Microsoft published the file (unix seconds).
    pub date: u64,
}

impl Version {
    pub fn kind(&self) -> &'static str {
        if self.preview { "Preview" } else { "Release" }
    }

    /// The name the download is saved under: "Minecraft-UWP-1.21.114.1-x64.appx".
    pub fn file_name(&self) -> String {
        let kind = if self.preview { "Preview-" } else { "" };
        format!("Minecraft-UWP-{kind}{}-x64.appx", self.version)
    }

    fn numbers(&self) -> Vec<u64> {
        numbers(&self.version)
    }
}

fn numbers(v: &str) -> Vec<u64> {
    v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// Every version, newest first.
pub fn all() -> Vec<Version> {
    let mut v: Vec<Version> = serde_json::from_str(DATA).expect("bundled versions.json");
    v.sort_by_key(|x| std::cmp::Reverse(x.numbers()));
    v
}

/// The newest release and the newest preview of each series (1.21, 1.20, … 0.14), from a list that is newest first.
pub fn latest_per_series(versions: &[Version]) -> Vec<Version> {
    let mut seen = std::collections::HashSet::new();
    versions.iter().filter(|v| seen.insert((v.numbers().into_iter().take(2).collect::<Vec<_>>(), v.preview))).cloned().collect()
}

/// The version a user asked for: "latest", "latest-preview", an exact version ("1.21.114.1", leading zeros allowed:
/// "1.21.114.01"), or a prefix ("1.21.114", "1.19"), which picks the newest release that starts with it.
pub fn find<'a>(versions: &'a [Version], wanted: &str) -> Option<&'a Version> {
    let wanted = wanted.trim().trim_start_matches('v');
    match wanted {
        "latest" => return versions.iter().find(|v| !v.preview),
        "latest-preview" | "preview" => return versions.iter().find(|v| v.preview),
        _ => {}
    }
    let w = numbers(wanted);
    if w.is_empty() || wanted.split('.').any(|p| p.parse::<u64>().is_err()) {
        return None;
    }
    versions
        .iter()
        .find(|v| v.numbers() == w)
        .or_else(|| versions.iter().filter(|v| !v.preview).find(|v| v.numbers().starts_with(&w)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_data() {
        let v = all();
        assert!(v.len() > 100);
        for x in &v {
            assert_eq!(x.sha1.len(), 40, "{}", x.version);
            assert_eq!(x.update_id.len(), 36, "{}", x.version);
            assert!(x.size > 0 && x.date > 0, "{}", x.version);
        }
        let mut names: Vec<_> = v.iter().map(|x| x.version.clone()).collect();
        names.dedup();
        assert_eq!(names.len(), v.len());
    }

    #[test]
    fn latest_of_each_series() {
        let latest = latest_per_series(&all());
        let releases: Vec<&str> = latest.iter().filter(|v| !v.preview).map(|v| v.version.as_str()).collect();
        assert_eq!(releases[..3], ["1.21.114.1", "1.20.81.1", "1.19.83.1"]);
        assert_eq!(releases.last(), Some(&"0.14.2.1"));
        assert_eq!(latest.iter().filter(|v| v.preview).map(|v| v.version.as_str()).collect::<Vec<_>>(), ["1.21.120.20"]);
    }

    #[test]
    fn finding() {
        let v = all();
        assert!(!find(&v, "latest").unwrap().preview);
        assert!(find(&v, "latest-preview").unwrap().preview);
        assert_eq!(find(&v, "1.21.114.01").unwrap().version, "1.21.114.1");
        assert_eq!(find(&v, "1.16.221").unwrap().version, "1.16.221.1");
        assert_eq!(find(&v, "1.19").unwrap().version, "1.19.83.1");
        assert!(find(&v, "9.9").is_none());
        assert!(find(&v, "abc").is_none());
        assert_eq!(find(&v, "1.21.114.1").unwrap().file_name(), "Minecraft-UWP-1.21.114.1-x64.appx");
    }
}
