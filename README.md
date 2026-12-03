<div align="right">
<details>
<summary>Language · 繁體中文</summary>
<a href="README.md">繁體中文</a> · <a href="README.en.md">English</a>
</details>
</div>

# VNC123-Viewer

Windows x64 的 VNC 連線管理器。可整理主機、快速搜尋 IP，並在同一個介面預覽和開啟連線。

**[下載 Windows x64](https://github.com/s46991555/VNC123-Viewer/releases/latest/download/VNC123-Viewer-win-x64.zip)** · [Releases 與 SHA-256](https://github.com/s46991555/VNC123-Viewer/releases) · [建置狀態](https://github.com/s46991555/VNC123-Viewer/actions/workflows/release.yml)

![Viewer 連線管理器顯示群組樹、搜尋列與三筆示範連線](docs/screenshots/main-window.jpg)

*畫面使用三筆示範連線，卡片是尚未連線的預設縮圖。*

表單右上角可選擇 **繁體中文** 或 **English**。預設為繁體中文，切換後會自動儲存並在下次開啟時套用。升級時可保留 `Data/ui-language.txt` 以沿用設定。 語言選單會套用到 Viewer 管理介面，遠端連線視窗的 UltraVNC 核心使用自己的語言資源。

## 功能

- 儲存連線並以群組整理，可依 IP 即時搜尋，從縮圖清單開啟主機。
- 支援 `.vncx` 連線檔匯入與匯出。
- 與 VNC123-Server 配對時，驗證後可自動接收系統音訊。
- 隨附可選用的 `VncMcp.exe`。每次遠端連線由操作者在 Viewer 視窗手動授權 MCP 控制。

## 快速使用

1. 解壓縮 ZIP 並執行 `VNC123-Viewer.exe`，首次開啟會自動建立 `config.json`。
2. 執行 `VNC123-Viewer.exe`，按「新增」，填入已獲授權的 VNC Server IP 或主機名稱，以及連線埠。直接連線時常用埠為 `5900`。
3. 在清單選擇連線，再按「連線」。經由 Gateway 或 Repeater 連線時，可在連線設定填入對應的中繼位址與埠。

使用 MCP 時，將 `VncMcp.exe` 設為同一 Windows 登入工作階段中的本機 stdio MCP 命令，連線後在 Viewer 視窗的標題列選單選擇「允許 Agent 控制（MCP）」。控制方式、審核與撤銷操作見 [README.txt](README.txt)。

升級前先關閉 Viewer。更新時保留 `config.json` 和 `Data`，以沿用既有群組與連線。

## 本機建置與發佈

需要 Rust stable MSVC、Visual Studio 2022 C++ 工具、Windows SDK、Python 3.11 以上。

~~~powershell
python scripts/build_release.py
~~~

完成後，Windows x64 ZIP、SHA-256 清單和原生核心來源封存會寫入 `Release/packages/`。推送 `v*` 版本標籤會觸發 GitHub Actions，測試和建置成功後發佈對應的 Release。手動建置的產物可從該次 Actions 的 Artifacts 下載。

桌面程式位於 [Source/Suite](Source/Suite)，UltraVNC 原生核心的來源和授權位於 [Source/ThirdParty](Source/ThirdParty)。

## 相關專案

[VNC123-Server](https://github.com/s46991555/VNC123-Server) · [VNC123-Gateway](https://github.com/s46991555/VNC123-Gateway) · [VNC123-Agent](https://github.com/s46991555/VNC123-Agent)
