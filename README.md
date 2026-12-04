<p align="center"><img src="docs/icon.png" width="128" alt=""></p>

<h1 align="center">Bedrock UWP Downloader</h1>

A small **Linux-native** app that downloads the **UWP packages (`.appx`) of Minecraft: Bedrock Edition for Windows**,
straight from Microsoft's servers. It is written in Rust and inspired by
[Riyoway/BedrockDownloader](https://github.com/Riyoway/BedrockDownloader), a Windows app; this one does the same
download for Linux, for the UWP builds only.

<p align="center"><img src="docs/screenshot.png" alt="Bedrock UWP Downloader listing Minecraft versions, each with its release date, size and a Download button"></p>

Use the packages with [UWP Launcher](https://github.com/geoffwoollams/wine-uwp-gui) and
[wine-uwp](https://github.com/geoffwoollams/wine-uwp) to play them on Linux.

- **One file, no installer.** Download `bedrock-uwp-downloader-x86_64` from the
  [releases](https://github.com/geoffwoollams/bedrock-uwp-downloader/releases), make it executable and run it. It runs on
  any x86-64 distribution with glibc 2.29 or later.
- **Every UWP build**: 144 releases from 0.14.0.1 (2016) to 1.21.114.1 (2025), and the 1.21.120.20 preview, each with
  its release date and size. Search them: each is marked Release or Preview (P or R in a narrow window). Beta builds
  aren't included: Microsoft only hands those to a signed-in Microsoft account.
- **Latest per series**: ticked at the start, it lists only the newest release and the newest preview of each series
  (1.21, 1.20, 1.19 … 0.14). Untick it to see every build.
- **Downloads into your Downloads folder** (`~/Downloads`, or wherever your desktop's `XDG_DOWNLOAD_DIR` points), as
  `Minecraft-UWP-1.21.114.1-x64.appx`. Each download is checked against Microsoft's SHA-1 for the package before it gets
  its name, and shows its speed and the time left. An interrupted or cancelled download carries on from where it stopped.
  Versions already in the folder are marked **Downloaded**: click it to see the file in its folder.
- **Queue downloads**: click Download on more versions while one is downloading and they wait their turn (click a
  **Queued** button to take it out again). **Skip** moves on to the next one, **Cancel all** stops and empties the queue.
- **Open in UWP Launcher**: when [UWP Launcher](https://github.com/geoffwoollams/wine-uwp-gui) is installed, a finished
  download can be handed straight to it to install.
- **Updates itself**: when a newer release is on GitHub, the window offers to update and restart.
- **Light and dark**: it follows the desktop.
- **Nothing in your menu.** So that Wayland desktops show its icon on the window, it keeps a hidden entry
  (`~/.local/share/applications/bedrock-uwp-downloader.desktop`, which isn't listed in the applications menu) and its
  icon (`~/.local/share/icons/hicolor/256x256/apps/bedrock-uwp-downloader.png`). Delete both to remove every trace.

## How it works

The version list is built in (`data/versions.json`): Minecraft for Windows moved from UWP to GDK packages in late 2025, so
the list of UWP builds won't change and the app needs no list from the internet. Each entry has the build's Windows Update **update
ID**, and its file name, size, SHA-1 and date as Microsoft's servers gave them when the list was made
(`scripts/gather-versions.py`).

UWP packages have no fixed download links. To download one, the app asks Microsoft's Windows Update delivery service
(`fe3.delivery.mp.microsoft.com`) the same question the Microsoft Store asks, a `GetExtendedUpdateInfo2` SOAP request
for the update ID. Release and preview builds need no Microsoft account. The answer lists short-lived links to the
package and its block map, each with a SHA-1. The app takes the link whose SHA-1 is the package's, downloads it, and
checks the file against that SHA-1. That service's certificate comes from Microsoft's own root (Microsoft Root
Certificate Authority 2011), which Linux trust stores don't include, so the app carries that root and trusts it for
that one connection only.

## Command line

```
bedrock-uwp-downloader                       open the window
bedrock-uwp-downloader --list [--preview]    list the versions (--release: releases only)
bedrock-uwp-downloader --download VERSION    download a version into the downloads folder
                       [--dir DIR]           ... or into DIR
bedrock-uwp-downloader --update              update this program from GitHub
bedrock-uwp-downloader --version | --help
```

`VERSION` is one from `--list` (`1.21.114.1`), a prefix that picks the newest release starting with it (`1.21.114`,
`1.19`), or `latest` / `latest-preview`. The saved file's path is printed on standard output, progress on standard error.

## Licence

GPL 3.0 or later ([LICENSE](LICENSE)).

The request sent to Microsoft's update service (`src/fe3.rs`, `scripts/gather-versions.py`) is taken from
[Riyoway/BedrockDownloader](https://github.com/Riyoway/BedrockDownloader), Copyright (c) 2026 Riyoway, under the MIT
licence; its notice is in `src/fe3.rs`.

The Delta Block font in `fonts/` is public domain (CC0 1.0, [fonts/License.txt](fonts/License.txt)).

Bedrock UWP Downloader isn't affiliated with or endorsed by Mojang or Microsoft. Minecraft is a trademark of Mojang
Synergies AB. The app contains no Microsoft or Mojang software or artwork: it downloads packages from Microsoft's own
servers, and it doesn't bypass licensing. You need to own Minecraft for Windows to play what you download.
