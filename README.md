# VNC123-Viewer

Windows x64 的 VNC 連線管理器，隨附 VncMcp。

## 編譯 Windows x64 Release

需要 Rust stable MSVC、Visual Studio 2022 C++ 工具、Windows SDK、Python 3.11 以上。

~~~powershell
python scripts/build_release.py
~~~

程式會執行測試，將 VncViewer-win-x64.zip、SHA256SUMS.txt 及適用的原生來源封存寫入 Release/packages/。Windows x64 壓縮檔和校驗清單可從 [GitHub Releases](https://github.com/s46991555/VNC123-Viewer/releases/latest) 下載。推送 v* 標籤時，GitHub Actions 會測試、建置並發佈 Release。手動建置的產物可從該次 Actions 的 Artifacts 下載。

共用桌面核心的程式碼位於 Source/Suite，原生核心授權及來源位於 Source/ThirdParty。

## 部署

解壓縮後，將 config.example.json 複製成 config.json。執行 VncViewer.exe 並新增已獲授權的遠端連線。使用 VncMcp.exe 的方式見隨包附上的 README.txt。

升級前先停止既有服務或關閉 Viewer，並保留部署電腦上的 config.json、憑證與資料。
