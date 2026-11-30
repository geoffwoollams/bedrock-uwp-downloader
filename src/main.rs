//! Bedrock UWP Downloader: downloads Minecraft Bedrock's UWP packages (.appx) from Microsoft's update service.
mod catalog;
mod desktop;
mod download;
mod fe3;
mod icon;
mod launcher;
mod net;
mod ui;
mod update;
mod util;

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

const HELP: &str = "\
Bedrock UWP Downloader: Minecraft Bedrock UWP packages, straight from Microsoft

Usage:
  bedrock-uwp-downloader                       open the window
  bedrock-uwp-downloader --list [--preview]    list the versions (--preview: previews only, --release: releases only)
  bedrock-uwp-downloader --download VERSION    download a version into the downloads folder
                         [--dir DIR]           ... or into DIR
  bedrock-uwp-downloader --update              update this program from GitHub
  bedrock-uwp-downloader --version | --help

VERSION is a version from --list (1.21.114.1), a prefix that picks the newest release starting with it (1.21.114,
1.19), or latest / latest-preview. Interrupted downloads carry on from where they stopped.
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        None => {
            desktop::ensure_entry();
            match ui::run() {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("couldn't open the window: {e}");
                    1
                }
            }
        }
        Some("--help" | "-h") => {
            print!("{HELP}");
            0
        }
        Some("--version" | "-V") => {
            println!("bedrock-uwp-downloader {}", update::VERSION);
            0
        }
        Some("--list" | "-l") => list(&args[1..]),
        Some("--download" | "-d") => download_cli(&args[1..]),
        Some("--update") => update_cli(),
        Some("--write-icon") => match args.get(1) {
            Some(p) => std::fs::write(p, icon::png()).map(|_| 0).unwrap_or_else(|e| {
                eprintln!("error: {p}: {e}");
                1
            }),
            None => 2,
        },
        Some(other) => {
            eprintln!("unknown option: {other}\n\n{HELP}");
            2
        }
    };
    std::process::exit(code);
}

fn list(args: &[String]) -> i32 {
    let (only_preview, only_release) = (args.iter().any(|a| a == "--preview"), args.iter().any(|a| a == "--release"));
    let dir = download::downloads_dir();
    println!("{:<14} {:<8} {:<11} {:>8}", "VERSION", "KIND", "RELEASED", "SIZE");
    for v in catalog::all() {
        if (only_preview && !v.preview) || (only_release && v.preview) {
            continue;
        }
        let mark = if download::is_downloaded(&v, &dir) { "  downloaded" } else { "" };
        println!("{:<14} {:<8} {:<11} {:>8}{mark}", v.version, v.kind(), util::date(v.date), util::size(v.size));
    }
    0
}

fn download_cli(args: &[String]) -> i32 {
    let mut wanted = None;
    let mut dir = download::downloads_dir();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--dir" => match it.next() {
                Some(d) => dir = PathBuf::from(d),
                None => {
                    eprintln!("error: --dir needs a folder");
                    return 2;
                }
            },
            v if wanted.is_none() => wanted = Some(v.to_string()),
            other => {
                eprintln!("error: unexpected argument {other}");
                return 2;
            }
        }
    }
    let Some(wanted) = wanted else {
        eprintln!("error: --download needs a version (see --list)");
        return 2;
    };
    let versions = catalog::all();
    let Some(v) = catalog::find(&versions, &wanted) else {
        eprintln!("error: no version {wanted} (see --list)");
        return 1;
    };
    eprintln!("Minecraft {} {} ({})", v.kind(), v.version, util::size(v.size));
    if download::is_downloaded(v, &dir) {
        println!("{}", download::target(v, &dir).display());
        eprintln!("already downloaded");
        return 0;
    }
    let tty = unsafe { libc::isatty(2) == 1 };
    let mut last = (download::Stage::Linking, 0u64);
    let start = std::time::Instant::now();
    let report = |stage: download::Stage, done: u64, total: u64| {
        let pct = done * 100 / total.max(1);
        let label = match stage {
            download::Stage::Linking => "Asking Microsoft for the link",
            download::Stage::Downloading => "Downloading",
            download::Stage::Checking => "Checking",
        };
        if tty {
            eprint!("\r\x1b[K{label} {pct}%  {} of {}", util::size(done), util::size(total));
            let _ = std::io::stderr().flush();
        } else if stage != last.0 || pct / 10 != last.1 / 10 {
            eprintln!("{label} {pct}%");
        }
        last = (stage, pct);
    };
    let r = download::download(v, &dir, &AtomicBool::new(false), report);
    if tty {
        eprintln!();
    }
    match r {
        Ok(p) => {
            eprintln!("done in {}", util::duration(start.elapsed().as_secs()));
            println!("{}", p.display());
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

fn update_cli() -> i32 {
    if update::dev_build() {
        eprintln!("this is a development build: it isn't updated");
        return 1;
    }
    match update::check() {
        Ok(None) => {
            println!("bedrock-uwp-downloader {} is the newest version", update::VERSION);
            0
        }
        Ok(Some(r)) => {
            eprintln!("updating to {}", r.tag_name);
            match update::apply(&r, |_| {}) {
                Ok(p) => {
                    println!("updated {}", p.display());
                    0
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    1
                }
            }
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}
