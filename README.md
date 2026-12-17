# islet

中文 | [English](README.en.md)

Windows 螢幕頂端的「動態島」膠囊，用 Rust 寫成。

## 功能

- 正在播放的音樂（Spotify 等）與同步歌詞
- 時鐘與月曆
- 硬體：CPU、GPU、記憶體、硬碟、網路
- 待辦清單、會議鬧鐘
- Claude Code 用量與通知

滑鼠停在膠囊上會展開，滾輪切換分頁，齒輪頁可以調設定。

## 安裝

到 [Releases](../../releases) 下載 `islet.exe`，執行：

```powershell
islet.exe --install
```

會裝到 `%LOCALAPPDATA%\Programs\islet` 並開機自動啟動，不需要系統管理員權限。可在「已安裝的應用程式」解除安裝。

## 隱私

- 預設不連網。線上歌詞（LRCLIB）與線上查 Claude 用量都要你同意後才開。
- 只寫入 `%APPDATA%\islet\` 裡的設定、待辦與鬧鐘，不記錄聽歌紀錄。

## 建置

需要 Windows 10 1809 以上與 Rust（`stable-x86_64-pc-windows-gnu`）。

```powershell
cargo build --release
```

## 授權

[MIT](LICENSE)。`assets/opencc/` 來自 [OpenCC](https://github.com/BYVoid/OpenCC)（Apache-2.0）。Claude 符號取自 Wikimedia Commons（CC0）；islet 與 Anthropic 沒有隸屬關係。
