"""Build the modified UltraVNC Viewer with pinned, static dependencies.

Requires Python 3.9+, Visual Studio 2022 C++ tools and a Windows SDK.
Run without arguments to build only; --deploy also updates the workspace Core.
"""
from pathlib import Path
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import urllib.request
import zipfile

SUITE = Path(__file__).resolve().parents[1]
SOURCE = SUITE.parent
BUILD = SOURCE / 'NativeBuild'
PORTS = '2f8d9f7d3f041e70643c18954cee799459e7eb75'
PORTS_SHA = '123a9dee1dc9b55166e93609dfa139c6f3477f05469e3377726ba67543b5b6aa'
TOOL_SHA = 'f1edbf3a39de350e2bb065214fdc057111aa87a2e2ed9a7dcb8ddc86e17751b9'


def download(url, target, expected):
    if not target.exists():
        urllib.request.urlretrieve(url, target)
    if hashlib.sha256(target.read_bytes()).hexdigest() != expected:
        raise ValueError('SHA256 mismatch: ' + str(target))


def extract(archive, destination, strip_root=False):
    destination.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(archive) as bundle:
        for name in bundle.namelist():
            if name.endswith('/'):
                continue
            relative = name.split('/', 1)[1] if strip_root else name
            target = destination / relative
            if not target.resolve().is_relative_to(destination.resolve()):
                raise ValueError('Invalid archive path')
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(bundle.read(name))


BUILD.mkdir(exist_ok=True)
fork = SOURCE / 'UltraVNC'
if not fork.exists():
    info = json.loads((SUITE / 'NativeCore/provenance.json').read_text())
    archive = SOURCE / 'ThirdParty' / info['modified_source_archive']
    if hashlib.sha256(archive.read_bytes()).hexdigest() != info['modified_source_sha256']:
        raise ValueError('Modified core source SHA256 mismatch')
    extract(archive, fork)
archive = BUILD / 'vcpkg-source.zip'
download('https://codeload.github.com/microsoft/vcpkg/zip/' + PORTS, archive, PORTS_SHA)
vcpkg = BUILD / 'vcpkg'
if not vcpkg.exists():
    extract(archive, vcpkg, strip_root=True)
download('https://github.com/microsoft/vcpkg-tool/releases/download/2026-04-08/vcpkg.exe',
         vcpkg / 'vcpkg.exe', TOOL_SHA)
vswhere = Path(os.environ['ProgramFiles(x86)']) / 'Microsoft Visual Studio/Installer/vswhere.exe'
visual_studio = subprocess.check_output(
    [str(vswhere), '-latest', '-products', '*', '-requires',
     'Microsoft.VisualStudio.Component.VC.Tools.x86.x64', '-property', 'installationPath'],
    encoding='utf-8').strip()
if not visual_studio:
    raise RuntimeError('Visual Studio C++ tools were not found')
environment = os.environ.copy()
environment['VCPKG_DISABLE_METRICS'] = '1'
environment['VCPKG_VISUAL_STUDIO_PATH'] = visual_studio
adapter = subprocess.list2cmdline([sys.executable, str(SUITE / 'tools/download_asset.py')])
environment['X_VCPKG_ASSET_SOURCES'] = 'clear;x-script,' + adapter + ' {url} {sha512} {dst};x-block-origin'
installed = BUILD / 'installed'
packages = ['zlib', 'zstd', 'libjpeg-turbo', 'liblzma', 'minizip-ng', 'libsodium']
subprocess.run([str(vcpkg / 'vcpkg.exe'), 'install',
                *[package + ':x64-windows-static' for package in packages],
                '--classic', '--x-install-root=' + str(installed), '--disable-metrics'],
               cwd=vcpkg, env=environment, check=True)
msbuild = Path(visual_studio) / 'MSBuild/Current/Bin/MSBuild.exe'
for tool in ['localize_resources.py', 'localize_server_resources.py']:
    subprocess.run([sys.executable, str(SUITE / 'tools' / tool)], check=True)
subprocess.run([str(msbuild), str(fork / 'vncviewer/vncviewer.sln'), '/t:Build', '/m:4',
                '/p:Configuration=Release', '/p:Platform=x64', '/p:PlatformToolset=v143',
                '/p:SuiteNativeDependencies=' + str(installed / 'x64-windows-static'),
                '/p:ForceImportBeforeCppTargets=' + str(SUITE / 'NativeCore/SuiteNative.targets'),
                '/v:minimal', '/nologo'], cwd=fork, check=True)
binary = fork / 'vncviewer/x64/Release/vncviewer.exe'
print('Modified core:', binary, 'SHA256:', hashlib.sha256(binary.read_bytes()).hexdigest())
# The official Server loads a language resource DLL; no Server executable or
# service is replaced by this build step.
sdk = Path(os.environ['ProgramFiles(x86)']) / 'Windows Kits/10'
versions = sorted((p for p in (sdk / 'bin').iterdir() if (p / 'x64/rc.exe').exists()),
                  key=lambda p: tuple(int(n) for n in p.name.split('.')))
sdk_version = versions[-1].name
resource = BUILD / 'winvnclang_zhtw.res'
subprocess.run([str(versions[-1] / 'x64/rc.exe'), '/nologo', '/c65001',
                '/I', str(fork / 'winvnc/winvnc'),
                '/I', str(sdk / 'Include' / sdk_version / 'um'),
                '/I', str(sdk / 'Include' / sdk_version / 'shared'),
                '/fo', str(resource), str(SUITE / 'NativeCore/ServerZhTW.rc')],
               cwd=fork / 'winvnc/winvnc', check=True)
compilers = sorted((Path(visual_studio) / 'VC/Tools/MSVC').iterdir(),
                   key=lambda p: tuple(int(n) for n in p.name.split('.')))
language_dll = BUILD / 'winvnclang_zhtw.dll'
subprocess.run([str(compilers[-1] / 'bin/Hostx64/x64/link.exe'), '/nologo',
                '/dll', '/noentry', '/machine:x64', '/out:' + str(language_dll), str(resource)], check=True)
from server_web_resources import preserve_web_payload
preserve_web_payload(language_dll)
print('Server language resources:', language_dll)
if '--deploy' in sys.argv:
    if SOURCE.name != 'Source' or SOURCE.parent.name != 'VncServer':
        raise RuntimeError('--deploy is only available in the original VncServer/Source workspace; copy the built core into your runtime manually')
    destination = SOURCE.parent.parent / 'VncViewer/Core/vncviewer.exe'
    shutil.copy2(binary, destination)
    shutil.copy2(language_dll, SOURCE.parent.parent / 'VncServer/Core/winvnclang_zhtw.dll')
    print('Copied to', destination)
