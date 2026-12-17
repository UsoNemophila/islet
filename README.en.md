# islet

[中文](README.md) | English

A "Dynamic Island" style pill at the top of the Windows screen, written in Rust.

## Features

- Now playing (Spotify and more) with synced lyrics
- Clock and calendar
- Hardware: CPU, GPU, memory, disk, network
- Todo list and meeting alarms
- Claude Code usage and notifications

Hover the pill to expand it, scroll to switch pages, and use the gear page for settings. The interface is available in Chinese and English.

## Install

Download `islet.exe` from [Releases](../../releases) and run:

```powershell
islet.exe --install
```

It installs to `%LOCALAPPDATA%\Programs\islet` and starts with Windows. No administrator rights needed. Uninstall it from Installed apps.

## Privacy

- No network access by default. Online lyrics (LRCLIB) and online Claude usage are only turned on after you agree.
- Writes only settings, todos and alarms under `%APPDATA%\islet\`. No listening history is kept.

## Build

Requires Windows 10 1809 or later and Rust (`stable-x86_64-pc-windows-gnu`).

```powershell
cargo build --release
```

## License

[MIT](LICENSE). `assets/opencc/` comes from [OpenCC](https://github.com/BYVoid/OpenCC) (Apache-2.0). The Claude symbol is from Wikimedia Commons (CC0); islet is not affiliated with Anthropic.
