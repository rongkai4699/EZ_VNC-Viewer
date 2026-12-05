<div align="right">
<details>
<summary>Language · 繁體中文</summary>
<a href="README.md">繁體中文</a> · <a href="README.en.md">English</a>
</details>
</div>

# EZ_VNC-Viewer

Windows x64 的 VNC 連線管理器，遠端視窗採用修改版 UltraVNC 1.8.3.1 Viewer 核心，可連線到提供相容 RFB 和驗證方式的 VNC Server。搭配 EZ_VNC-Server 時可接收遠端 Windows 的系統播放聲音。

**[下載 Windows 安裝檔](https://github.com/rongkai4699/EZ_VNC-Viewer/releases/latest/download/EZ_VNC-Viewer-Setup-win-x64.exe)** · [便攜 ZIP](https://github.com/rongkai4699/EZ_VNC-Viewer/releases/latest/download/EZ_VNC-Viewer-win-x64.zip) · [Releases 與 SHA-256](https://github.com/rongkai4699/EZ_VNC-Viewer/releases) · [建置狀態](https://github.com/rongkai4699/EZ_VNC-Viewer/actions/workflows/release.yml)

安裝檔只為目前使用者安裝，並加入開始功能表捷徑。覆蓋安裝或解除安裝會保留連線資料與語言設定。

![Viewer 連線管理器顯示群組樹、搜尋列與三筆示範連線](docs/screenshots/main-window.jpg)

*畫面使用三筆示範連線，卡片是尚未連線的預設縮圖。*

表單右上角可選擇 **繁體中文** 或 **English**。預設為繁體中文，切換後會自動儲存並在下次開啟時套用。升級時可保留 `Data/ui-language.txt` 以沿用設定。 語言選單會套用到 Viewer 管理介面，遠端連線視窗的 UltraVNC 核心使用自己的語言資源。

## 功能

- 儲存連線並以群組整理，可依 IP 即時搜尋，從縮圖清單開啟主機。輸入完整 IPv4 位址時，只顯示使用該位址的連線。輸入部分位址可即時篩選。左側只顯示符合結果的群組與上層分支。開始搜尋時會自動選到首頁。右側搜尋結果會依左側選中的群組切換，開啟「顯示所有」時包含子群組。點擊搜尋框右側的「×」可清空搜尋並恢復完整群組樹。
- 開啟連線時會顯示啟動步驟。Viewer 開始連線後，進度視窗會自動關閉。
- 支援 `.vncx` 連線檔匯入與匯出。
- 與 EZ_VNC-Server 配對時，驗證後可自動接收系統音訊。
- 隨附可選用的 `VncMcp.exe`。每次遠端連線由操作者在 Viewer 視窗手動授權 MCP 控制。

## VNC Server 相容性

EZ_VNC-Viewer 以 **UltraVNC 1.8.3.1** 為遠端連線核心。下表列出常見 Server 的基本畫面及鍵盤滑鼠控制所需條件。第三方實際相容性依版本和部署設定而定。 [UltraVNC 上游原始碼](https://github.com/ultravnc/UltraVNC/commit/92bb19b9eb01b043bf84172dfa493cd7b9341076) · [RFB 協定](https://datatracker.ietf.org/doc/html/rfc6143)

| 目標 VNC Server | 連線條件 | EZ_VNC 系統音訊 |
| --- | --- | --- |
| EZ_VNC-Server | 使用 Server 的 VNC 埠與密碼。支援直接連線或經 Gateway／Agent 中轉。 | Server 啟用音訊時自動播放。 |
| UltraVNC Server | 提供 Viewer 可協商的 VNC 驗證。整合測試涵蓋 UltraVNC 桌面及控制。 | — |
| TightVNC Server | 提供標準 RFB 與相容的密碼驗證。 [TightVNC 相容性說明](https://www.tightvnc.com/intro.php) | — |
| TigerVNC Server（Xvnc） | 提供標準 RFB 與 `VncAuth`。僅允許特定 TLS 或其他驗證方式時，須以兩端實際可協商的功能為準。 [TigerVNC Xvnc 文件](https://tigervnc.org/doc/Xvnc.html) | — |
| RealVNC Server | 需開放直接 TCP 連線及相容的 `VncAuth`；可用性依版本、授權與加密政策而定。RealVNC 雲端連線需使用該產品的用戶端。 [RealVNC Server 設定參考](https://help.realvnc.com/hc/en-us/articles/360002251297-RealVNC-Server-Parameter-Reference) | — |

剪貼簿與檔案傳輸等延伸功能依連線兩端的協商結果提供。TightVNC、TigerVNC 與 RealVNC 的條件來自上游文件，各版本組合需以實際部署驗證。

## 系統音訊

用 **EZ_VNC-Viewer 連到啟用音訊的 [EZ_VNC-Server](https://github.com/rongkai4699/EZ_VNC-Server)**。VNC 驗證成功後，Viewer 自動接收並播放遠端 Windows 的系統聲音，連線設定只需填桌面埠。

- 直接連線使用桌面 TCP 埠（預設 `5900`）。Viewer 還須能連到 Server 的音訊 TCP 埠（預設 `5910`），埠號由 Server 自動告知。
- 經 Gateway／Agent／UltraVNC Mode I Repeater 時，Viewer 會經同一個 Gateway 入口另開音訊連線，Repeater 需能連到目標的桌面和音訊埠。

## 快速使用

1. 解壓縮 ZIP 並執行 `EZ_VNC-Viewer.exe`，首次開啟會自動建立 `config.json`。
2. 執行 `EZ_VNC-Viewer.exe`，按「新增」，填入已獲授權的 VNC Server IP 或主機名稱，以及連線埠。直接連線時常用埠為 `5900`。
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

[EZ_VNC-Server](https://github.com/rongkai4699/EZ_VNC-Server) · [EZ_VNC-Gateway](https://github.com/rongkai4699/EZ_VNC-Gateway) · [EZ_VNC-Agent](https://github.com/rongkai4699/EZ_VNC-Agent)

## 授權與作者

EZ_VNC 自有程式碼採用 **GNU General Public License v3.0（GPL-3.0-only）**，允許商業使用、修改與再散布。散布時須依 GPL v3 保留版權及授權聲明，並依條款提供對應原始碼。原始專案作者署名為 **rongkai** (`rongkai4699`)。第三方元件依各自的授權條款提供。 [授權全文](LICENSE) · [作者與第三方聲明](NOTICE)

Windows 下載套件包含 `LICENSE`、`NOTICE` 與 `SOURCE-CODE.txt`。GitHub Release 提供對應版本的原始碼下載與隨附原生元件的來源檔案。 UltraVNC 及其衍生核心保留上游 GPL v3 條款。其他相依套件的授權列在下載套件的 `Licenses/` 中。
