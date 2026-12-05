<div align="right">
<details>
<summary>Language · English</summary>
<a href="README.md">繁體中文</a> · <a href="README.en.md">English</a>
</details>
</div>

# EZ_VNC-Viewer

A Windows x64 VNC connection manager with a modified UltraVNC 1.8.3.1 Viewer engine. It connects to VNC servers with compatible RFB and authentication settings and can play remote Windows system audio when paired with EZ_VNC-Server.

**[Download Windows setup](https://github.com/rongkai4699/EZ_VNC-Viewer/releases/latest/download/EZ_VNC-Viewer-Setup-win-x64.exe)** · [Portable ZIP](https://github.com/rongkai4699/EZ_VNC-Viewer/releases/latest/download/EZ_VNC-Viewer-win-x64.zip) · [Releases and SHA-256](https://github.com/rongkai4699/EZ_VNC-Viewer/releases) · [Build status](https://github.com/rongkai4699/EZ_VNC-Viewer/actions/workflows/release.yml)

Setup installs Viewer for the current Windows user and adds a Start menu shortcut. Reinstalling or uninstalling preserves connection data and language preferences.

![EZ_VNC-Viewer window with the English language option selected](docs/screenshots/main-window.en.jpg)

Choose **繁體中文** or **English** from the top-right menu. Traditional Chinese is the default. Your choice applies immediately and is restored the next time you open the application. Keep `Data/ui-language.txt` when upgrading to retain the setting. The Viewer manager follows this setting. The UltraVNC connection window uses its own language resources.

## Features

- Save and group connections, search by IP, and open hosts from thumbnail cards. A complete IPv4 address matches that address exactly. Partial input filters addresses as you type. The group tree shows matching connections’ groups and their ancestors during search. Starting a search selects Home. The gallery shows matches in the selected group and includes its descendants when Show all is enabled. Click × at the right end of the search box to clear it and restore the full tree.
- Opening a connection shows the launch steps. The progress window closes when Viewer starts connecting.
- Import and export `.vncx` connection profiles.
- Receive system audio after authenticating with EZ_VNC-Server.
- Optionally use the included `VncMcp.exe`. The operator grants MCP control in the Viewer window for each remote connection.

## VNC server compatibility

EZ_VNC-Viewer uses **UltraVNC 1.8.3.1** as its remote desktop engine. The table lists the conditions for basic screen sharing and keyboard and mouse control with common VNC servers. Third-party compatibility depends on version and deployment settings. [UltraVNC upstream source](https://github.com/ultravnc/UltraVNC/commit/92bb19b9eb01b043bf84172dfa493cd7b9341076) · [RFB protocol](https://datatracker.ietf.org/doc/html/rfc6143)

| Target VNC server | Connection requirements | EZ_VNC system audio |
| --- | --- | --- |
| EZ_VNC-Server | Use the Server's VNC port and password. Connect directly or through Gateway and Agent. | Plays automatically when Server audio is enabled. |
| UltraVNC Server | Offer VNC authentication that the viewer can negotiate. Integration tests cover basic UltraVNC desktop and control. | — |
| TightVNC Server | Offer standard RFB and compatible password authentication. [TightVNC interoperability](https://www.tightvnc.com/intro.php) | — |
| TigerVNC Server (Xvnc) | Offer standard RFB and `VncAuth`. A deployment that requires another security type depends on what both endpoints can negotiate. [TigerVNC Xvnc manual](https://tigervnc.org/doc/Xvnc.html) | — |
| RealVNC Server | Requires direct TCP and compatible `VncAuth`. Availability depends on version, licensing, and encryption policy. RealVNC cloud connections require its own client. [RealVNC Server parameters](https://help.realvnc.com/hc/en-us/articles/360002251297-RealVNC-Server-Parameter-Reference) | — |

Extensions such as clipboard and file transfer depend on what both endpoints negotiate. Conditions for TightVNC, TigerVNC, and RealVNC come from their upstream documentation. Verify the particular version and configuration used in your deployment.

## System audio

Connect **EZ_VNC-Viewer to [EZ_VNC-Server](https://github.com/rongkai4699/EZ_VNC-Server) with audio enabled**. After successful VNC authentication, Viewer automatically plays the remote Windows system sound. The connection profile needs the desktop port.

- On a direct connection, use the desktop TCP port (default `5900`). Viewer also needs access to the Server's audio TCP port (default `5910`), which Server advertises automatically.
- Through Gateway, Agent, and UltraVNC Mode I Repeater, Viewer opens the audio connection through the same Gateway entry point. The Repeater needs access to both target ports.

## Quick start

1. Extract the ZIP and open `EZ_VNC-Viewer.exe`. The first launch creates `config.json` automatically.
2. Open `EZ_VNC-Viewer.exe` and choose **Add**. Enter the authorized VNC Server address and port, usually `5900` for a direct connection.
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

[EZ_VNC-Agent](https://github.com/rongkai4699/EZ_VNC-Agent) · [EZ_VNC-Gateway](https://github.com/rongkai4699/EZ_VNC-Gateway) · [EZ_VNC-Server](https://github.com/rongkai4699/EZ_VNC-Server)

## License and attribution

EZ_VNC's own code is licensed under the **GNU General Public License, version 3 only (GPL-3.0-only)**. Commercial use, modification, and redistribution are allowed. Preserve the copyright and license notices when redistributing and provide Corresponding Source as required by GPLv3. The original project author is **rongkai** (`rongkai4699`). Third-party components retain their applicable licenses. [License](LICENSE) · [Attribution and third-party notices](NOTICE)

The Windows ZIP includes `LICENSE`, `NOTICE`, and `SOURCE-CODE.txt`. GitHub Releases provide source downloads for the matching version and source archives for the bundled native components. UltraVNC and its derivative components retain their upstream GPLv3 terms. Other dependency notices are included in the ZIP under `Licenses/`.
