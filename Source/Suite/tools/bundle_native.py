"""Bundle the modified core's complete source, patch and dependency notices."""
from pathlib import Path
import difflib
import hashlib
import json
import shutil
import zipfile

SUITE = Path(__file__).resolve().parents[1]
SOURCE = SUITE.parent
FORK = SOURCE / 'UltraVNC'
THIRD = SOURCE / 'ThirdParty'
BUILD = SOURCE / 'NativeBuild'


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


archive = THIRD / 'UltraVNC-1.8.3.1-Suite-0.4.26-source.zip'
files = []
with zipfile.ZipFile(archive, 'w', zipfile.ZIP_DEFLATED) as output:
    for path in sorted(FORK.rglob('*')):
        rel = path.relative_to(FORK)
        if not path.is_file() or any(part in {'x64', 'Debug', 'Release', '.vs'} for part in rel.parts):
            continue
        files.append(rel.as_posix())
        output.write(path, rel.as_posix())
patch = []
with zipfile.ZipFile(THIRD / 'UltraVNC-1.8.3.1-source.zip') as upstream:
    prefix = upstream.namelist()[0].split('/')[0] + '/'
    for name in files:
        current = (FORK / name).read_bytes()
        original = upstream.read(prefix + name) if prefix + name in upstream.namelist() else b''
        if current == original:
            continue
        try:
            before = original.decode('utf-8').replace('\r\n', '\n').splitlines(True)
            after = current.decode('utf-8').replace('\r\n', '\n').splitlines(True)
        except UnicodeDecodeError:
            patch.append(f'Binary files a/{name} and b/{name} differ; see complete source archive.\n')
            continue
        patch.extend(difflib.unified_diff(before, after, 'a/' + name, 'b/' + name))
patch_file = SUITE / 'NativeCore/ultravnc-suite.patch'
patch_file.write_text(''.join(patch), encoding='utf-8')
dependencies = ['bzip2', 'zlib', 'zstd', 'libjpeg-turbo', 'liblzma', 'minizip-ng', 'libsodium']
sources = ['bzip2-1.0.8.tar.gz', 'madler-zlib-v1.3.1.tar.gz', 'facebook-zstd-v1.5.7.tar.gz',
           'libjpeg-turbo-libjpeg-turbo-3.1.4.1.tar.gz', 'tukaani-project-xz-v5.8.3.tar.gz',
           'zlib-ng-minizip-ng-4.1.0.tar.gz', 'jedisct1-libsodium-1.0.22-RELEASE.tar.gz']
folder = THIRD / 'NativeDependencies'
folder.mkdir(exist_ok=True)
for name in sources:
    shutil.copy2(BUILD / 'vcpkg/downloads' / name, folder / name)
notices = ['VNC Suite modified UltraVNC Viewer - statically linked dependency notices', '']
for name in dependencies:
    notices += ['=' * 72, name, (BUILD / 'installed/x64-windows-static/share' / name / 'copyright').read_text(encoding='utf-8'), '']
(THIRD / 'NATIVE-DEPENDENCIES.txt').write_text('\n'.join(notices), encoding='utf-8')
info = {
    'suite_version': '0.4.26',
    'base_version': 'UltraVNC 1.8.3.1',
    'upstream_commit': '92bb19b9eb01b043bf84172dfa493cd7b9341076',
    'modified_source_archive': archive.name,
    'modified_source_sha256': sha(archive),
    'modified_viewer_sha256': sha(FORK / 'vncviewer/x64/Release/vncviewer.exe'),
    'server_language_dll_sha256': sha(BUILD / 'winvnclang_zhtw.dll'),
    'server_web_resources_sha256': sha(SUITE / 'NativeCore/ServerWebResources.zip'),
    'patch_sha256': sha(patch_file),
    'changes': ['Opt-in per-connection MCP control, clipboard-free PNG and input, plus operator-approved remote CMD and file upload',
                'Receive clipboard change notifications through the Windows message queue for each Viewer',
                'Persist opted-in direct VNC passwords after authentication under their actual endpoint identity',
                'Track left and right Shift independently and suppress duplicate Shift down events while held',
                'Focus-scoped managed keyboard capture, complete special-key press/release mappings, HID application commands and fullscreen remote Ctrl-Alt-Del button',
                'Join and unhook the dedicated keyboard thread without leaking its handles',
                'Publish immutable completed frames for UI paint and manual snapshots without acquiring the decoder bitmap mutex',
                'Read complete Hextile tiles before acquiring the framebuffer mutex to keep fullscreen repaint responsive on slow links',
                'Export unscaled Direct3D decoded framebuffer snapshots',
                'Opt-in authenticated desktop credential receipt for successful direct-IP auto-save',
                'Original violet VNC Viewer active/disabled executable and window icon resources',
                'Managed stable GDI framebuffer with synchronized paint and snapshots',
                'Initial framebuffer waiting UI, bounded full-refresh retries and one settling refresh',
                'Rectangular fullscreen toolbar with larger DPI-scaled vector buttons and hover/pin states',
                'Log the native UltraVNC file-transfer UI capability for regression verification',
                'Traditional Chinese Viewer resources and Unicode interface text',
                'Traditional Chinese Server resource-only language DLL with unchanged official web resources',
                'Opt-in automatic certificate and RSA-AES identity acceptance for managed sessions',
                'Opt-in snapshots after complete framebuffer updates',
                'Preserve existing manual GDI/Direct3D snapshot commands',
                'MSVC v143 toolset and Windows SDK resource headers',
                'Mark the modified binary in version resources'],
    'build': 'Windows x64 MSVC v143 Release, static CRT and static dependencies; baseline SSE2',
    'vcpkg_ports_commit': '2f8d9f7d3f041e70643c18954cee799459e7eb75',
    'dependency_sources': {name: sha(folder / name) for name in sources},
}
(SUITE / 'NativeCore/provenance.json').write_text(json.dumps(info, indent=2), encoding='utf-8')
print('Bundled modified core source, patch, dependency sources, notices and provenance.')
