Modified UltraVNC Viewer core for VNC Desktop Suite 0.4.26

Managed sessions set SuiteCaptureKeyboard=1 and nohotkeys=1. Keyboard capture
is scoped to the foreground remote main/canvas, excluding dialogs and view-only
sessions. Win, print/pause/scroll, IME, browser, media and application keys use
their X11/XF86 keysyms. HID WM_APPCOMMAND input also maps the 18 standard media
and browser commands. Third-party Servers decide which extension keysyms to act on.
Scan/extended/repeat/release information is retained. The existing key mapper
tracks releases on focus loss and view-only transitions. Hook callbacks post
events without waiting for network I/O; hook startup/shutdown joins and releases
its thread, event and hook handles. Standalone sessions retain their legacy mode
unless this private option is enabled.

The fullscreen keyboard button and Ctrl+Alt+End send the existing remote
Ctrl+Alt+Del sequence. Physical Ctrl+Alt+Del belongs to local Windows Winlogon;
firmware-only Fn keys have no Windows event to transmit.

Base: UltraVNC 1.8.3.1, upstream commit
92bb19b9eb01b043bf84172dfa493cd7b9341076, GPL-3.0-or-later.
This is a modified, locally compiled build, not an official UltraVNC binary.
The Server executable and supplied DLL/DSM components remain official binaries.
The new winvnclang_zhtw.dll is a resource-only Traditional Chinese language DLL.

Original violet monitor/VNC/cursor icons replace the Viewer IDR_TRAY and disabled
icon resources. The eight-size ICOs are included in this complete modified source
archive. Their editable SVG and deterministic renderer live in Suite/assets/icons
and Suite/tools/generate_icons.py. No upstream logo artwork was copied into them.
Hextile receives each complete tile before acquiring the framebuffer mutex.
Slow or paused network reads leave the decoded desktop available for fullscreen
repaint and snapshots; raw, background, foreground and coloured subrect tiles
retain their wire order and carry-over colours.

SuiteSessionFile is an opt-in one-session authenticated desktop receipt for the
Rust controller. It must be precreated with an owner-only ACL. The native core
opens it with OPEN_EXISTING, preserving that ACL, and never logs its credential.
VNCAuth captures the effective eight-byte password; RSA-AES password-only auth
captures its supplied password; no-auth records an empty password. Other account
authentication is marked unsupported rather than exporting an incorrect secret.
The receipt is published once, only after a real framebuffer update completes.
Failed/cancelled authentication and missing initial pixels cannot publish it.
The managed direct-IP controller creates the Home profile only after reading a
complete receipt and then consumes it. Normal saved/standalone sessions do not
set this private option and retain their previous behavior.

The fullscreen toolbar is a flat rectangle with a 56-logical-pixel height and
40-pixel button targets. GDI vector icons scale with DPI; native owner-drawn
buttons keep accessible Chinese names, hover/pressed/focus states and tooltips.
Pinning, auto-hide, scale, snapshot, monitor, chat, file transfer and window
commands keep the original parent message routes. The normal window toolbar
is separate. Narrow monitors cap toolbar scaling to retain usable controls.
SuiteToolbarPaint.h shares layout/rendering with NativeCore/ToolbarTests.cpp;
tools/test_toolbar.py checks six layouts and actual controls without capturing
the desktop or interacting with user applications.

Managed sessions set SuiteStableRendering=1. The decoder writes into its own GDI
DIB and publishes an immutable complete-frame copy after a pixel update finishes.
UI painting loads a shared reference and uses StretchDIBits without acquiring the
decoder bitmap mutex. UI snapshots clone that same immutable frame. The previous
frame remains available while a rectangle is incomplete or resolution changes.
The decoder reuses a retired buffer only after all readers release it; publication
keeps only the latest completed frame rather than queueing stale frames. This
adds normally two complete-frame buffers besides the decoder DIB, with temporary
extra storage if a previous paint still owns an older frame. Legacy standalone
rendering remains selectable when the private option is absent.

Framebuffer allocation increments a generation. Only a completed real pixel
update for that generation marks it ready; cursor/empty updates do not. Before
the first published frame, the Viewer paints a Traditional Chinese waiting
message. Later reallocations retain the last complete display frame and cache.
A UI timer requests a full update at most three times at
3-second intervals while awaiting pixels. Once ready, a single delayed full
refresh handles a capture backend that initially returns a not-yet-settled image.
No decision is based on black pixel content and no connection is restarted.
The existing 30-second upstream full-refresh timer remains unchanged.

The Rust suite bridge preserves the actual target's UltraVNC pseudo-auth
capability continuation before VNCAuth. This keeps the native file-transfer/chat
UI enabled through TLS/audio sessions without claiming support for generic RFB
targets. The Server also negotiates the backend's UltraVNC identity. The native
Viewer logs the capability at the same point it enables its file-transfer UI.

Viewer resources and Unicode UI literals use Traditional Chinese. The native
Viewer uses embedded resources even if an older preference names another language.
Error display translation does not alter filenames, saved profiles or protocols.
ServerZhTW.rc is generated from the original English Server resource layout and
reviewed translations; the Server controller writes Language=zhtw on service start.
The language DLL also carries 56 original web resources, copied byte for byte
from the official Server to preserve HTTP resource behavior. Their payload and
SHA256 manifest are in ServerWebResources.zip. The original noVNC assets retain
their copyright/license headers; see ThirdParty/NoVNC-MPL-2.0.txt.
Catalogs preserve resource IDs and printf placeholders. Validate compiled zh-TW
strings/captions and unchanged web payloads with tools/validate_localization.py.
OpenCC was used only to seed the reviewed catalogs; normal builds do not need it.

The optional Direct3D snapshots read the decoder's SYSTEMMEM surface, respect its row pitch,
and convert supported 32-bit RGB / RGB565 / RGB555 data into an independent
bottom-up BGRA bitmap. Read-only snapshots never unlock an active decoder.
An opt-in SuitePreview INI option exports after complete framebuffer updates
on the decoder thread, at most once every 5 seconds. This avoids depending on
window visibility or WM_PAINT for new preview frames. Stored surface mappings
are cleared on unlock/destruction to avoid using stale device pointers.
Original GDI/manual snapshot paths remain available. Unavailable snapshots
retain the last valid thumbnail. The Rust collector bounds its last-frame
memory to a 240x135 BMP and reuses it while the desktop is static.

Windows.Graphics.Capture has been removed from the Rust application. There
is no local window/screen capture and no capture-indicator border from this
preview feature. No additional VNC connection is opened for thumbnails.

The existing UltraVNC file-transfer UI and extension remain in the compiled
Viewer. The custom Server now enables FileTransferEnabled=1 while retaining
FTUserImpersonation=1, so its interactive user's file permissions still apply.
File transfer uses the existing authenticated RFB stream, including the
suite's TLS and A/B tunnel paths. RealVNC proprietary FT is not implemented.
The custom Server writes RemoveWallpaper=0 to preserve the desktop background.

SuiteTrustAllCertificates=1 explicitly enables automatic acceptance of native
VeNCrypt X509 certificates and RSA-AES server identities for managed sessions.
The Rust desktop/audio TLS client also accepts all certificate identities,
validity periods and issuers. Existing fingerprints are informational only.
TLS handshake signatures and the negotiated VNC password authentication still
run. The native standalone default is unchanged unless the Suite option is set.

Build with tools/build_native.py; see BUILD.txt. Build outputs and static
dependencies stay outside the source tree in ../NativeBuild. Run
tools/bundle_native.py after building and before packaging to refresh hashes.
The complete modified source archive is in ThirdParty; ultravnc-suite.patch
records changes against upstream. Native dependency source archives and
license notices accompany it. NativeCore/provenance.json records SHA256s.
