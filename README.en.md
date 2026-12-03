<div align="right">
<details>
<summary>Language · English</summary>
<a href="README.md">繁體中文</a> · <a href="README.en.md">English</a>
</details>
</div>

# VNC123-Viewer

A Windows x64 VNC connection manager with device groups, IP search, thumbnails, and remote desktop connections.

**[Download Windows x64](https://github.com/s46991555/VNC123-Viewer/releases/latest/download/VNC123-Viewer-win-x64.zip)** · [Releases and SHA-256](https://github.com/s46991555/VNC123-Viewer/releases) · [Build status](https://github.com/s46991555/VNC123-Viewer/actions/workflows/release.yml)

![VNC123-Viewer window with the English language option selected](docs/screenshots/main-window.en.jpg)

Choose **繁體中文** or **English** from the top-right menu. Traditional Chinese is the default. Your choice applies immediately and is restored the next time you open the application. Keep `Data/ui-language.txt` when upgrading to retain the setting. The Viewer manager follows this setting. The UltraVNC connection window uses its own language resources.

## Features

- Save and group connections, search by IP, and open hosts from thumbnail cards.
- Import and export `.vncx` connection profiles.
- Receive system audio after authenticating with VNC123-Server.
- Optionally use the included `VncMcp.exe`. The operator grants MCP control in the Viewer window for each remote connection.

## Quick start

1. Extract the ZIP and open `VNC123-Viewer.exe`. The first launch creates `config.json` automatically.
2. Open `VNC123-Viewer.exe` and choose **Add**. Enter the authorized VNC Server address and port, usually `5900` for a direct connection.
3. Select a profile and choose **Connect**. For a Gateway or Repeater connection, enter the relevant proxy address and port in the profile.

For MCP, configure `VncMcp.exe` as a local stdio MCP command in the same Windows sign-in session. After connecting, use the Viewer window's title-bar menu to authorize MCP control. See [README.txt](README.txt) for approval and revocation controls in Traditional Chinese.

Close Viewer before upgrading and retain `config.json` and `Data` to keep your connection profiles and groups.

## Build and release

Requires the stable Rust MSVC toolchain, Visual Studio 2022 C++ tools, the Windows SDK, Python 3.11 or later.

~~~powershell
python scripts/build_release.py
~~~

The Windows x64 ZIP, SHA-256 manifest and applicable native source archives are written to `Release/packages/`. Pushing a `v*` tag triggers GitHub Actions to test, build, and publish a release. Manually started builds are available as Actions artifacts.

The desktop application is in [Source/Suite](Source/Suite), with the UltraVNC native sources and license notices in [Source/ThirdParty](Source/ThirdParty).

## Related projects

[VNC123-Agent](https://github.com/s46991555/VNC123-Agent) · [VNC123-Gateway](https://github.com/s46991555/VNC123-Gateway) · [VNC123-Server](https://github.com/s46991555/VNC123-Server)
