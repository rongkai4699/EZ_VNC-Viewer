Original VNC Desktop Suite icons

Viewer: violet monitor, geometric VNC lettering and a pointer.
Server: copper-gold monitor, geometric VNC lettering and a host rack.
The disabled Viewer uses a subdued violet-grey variant.
No third-party icon/logo artwork is reused.

Editable SVG and PNG previews accompany each ICO. The deterministic geometric
source is tools/generate_icons.py (Pillow required only for regeneration).
ICO sizes: 16, 20, 24, 32, 48, 64, 128 and 256 pixels, 32-bit RGBA.

build.rs embeds per-product icons into VncViewer.exe and VncServer.exe using
the Windows SDK resource compiler. Public EXEs need no external icon files.
The native Viewer additionally embeds viewer.ico and viewer-disabled.ico as
its window/notification icon resources. Server backend binaries stay official.

Verify embedding and Windows icon loading with tools/validate_icons.py.
