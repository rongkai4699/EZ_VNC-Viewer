"""Build and package VncViewer on Windows x64 without reading deployment settings."""

import argparse
from contextlib import nullcontext
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
from urllib.request import urlopen
from zipfile import ZIP_DEFLATED, ZipFile

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "Release"
PACKAGES = OUTPUT / "packages"
PRODUCT = "VncViewer"
LAUNCHER = ROOT / "Source/Launcher"
SUITE = ROOT / "Source/Suite"
THIRD_PARTY = SUITE.parent / "ThirdParty"
TARGET = "x86_64-pc-windows-msvc"
SUITE_BINS = ('VncViewer', 'VncMcp')
DOTNET_VERSION = "9.0.23"
CORE_DLLS = (
    "authadmin.dll", "authSSP.dll", "ddengine64.dll", "ldapauth.dll",
    "ldapauth9x.dll", "ldapauthnt4.dll", "logging.dll", "logmessages.dll",
    "vnchooks.dll", "workgrpdomnt4.dll",
)
NATIVE_NOTICES = ("UltraVNC-GPL-3.0.txt", "NoVNC-MPL-2.0.txt",
                  "NATIVE-DEPENDENCIES.txt", "SOURCE-LINKS.txt")
NATIVE_BUILD_INPUTS = (
    "README.txt", "ServerWebResources.zip", "ServerZhTW.rc", "SuiteNative.targets",
    "localization-inventory.json", "provenance.json", "ultravnc-suite.patch",
    "zh-TW-overrides.json", "zh-TW-resources.json", "zh-TW-server-resources.json",
)


def sha256(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def verify_hash(path, expected):
    if sha256(path) != expected.lower():
        raise ValueError(f"SHA-256 mismatch: {path}")


def official_archive(override):
    provenance = json.loads((THIRD_PARTY / "ultravnc-provenance.json").read_text())
    if override is None:
        existing = ROOT / "Viewer/Official-UltraVNC_1831.zip"
        if existing.is_file():
            override = existing
    if override is not None:
        verify_hash(override, provenance["binary_sha256"])
        return override
    cached = OUTPUT / "obj/UltraVNC_1831.zip"
    if not cached.is_file():
        cached.parent.mkdir(parents=True, exist_ok=True)
        with TemporaryDirectory(dir=cached.parent) as temp:
            downloaded = Path(temp) / cached.name
            with urlopen(provenance["binary_url"], timeout=120) as source, downloaded.open("wb") as file:
                shutil.copyfileobj(source, file)
            verify_hash(downloaded, provenance["binary_sha256"])
            downloaded.replace(cached)
    verify_hash(cached, provenance["binary_sha256"])
    return cached


def cargo_command():
    cargo = shutil.which("cargo.exe")
    if cargo:
        return cargo, os.environ.copy()
    cache = Path(os.environ["LOCALAPPDATA"]) / "VncLauncherBuildTools"
    cargo = cache / "cargo/bin/cargo.exe"
    if not cargo.is_file():
        raise RuntimeError("Install Rust stable-x86_64-pc-windows-msvc and the Visual Studio C++ tools.")
    return str(cargo), dict(os.environ, CARGO_HOME=str(cache / "cargo"),
                            RUSTUP_HOME=str(cache / "rustup"))


def rust_notices(crate, cargo, env):
    metadata = json.loads(subprocess.check_output(
        [cargo, "metadata", "--locked", "--format-version", "1", "--filter-platform", TARGET],
        cwd=crate, env=env,
    ))
    lines = ["Rust dependencies", ""]
    for package in sorted(metadata["packages"], key=lambda item: (item["name"], item["version"])):
        if package["source"] is None:
            continue
        lines.extend([f'{package["name"]} {package["version"]}',
                      f'License: {package["license"] or "See package source"}',
                      package["repository"] or "", ""])
        for path in sorted(Path(package["manifest_path"]).parent.iterdir()):
            if path.is_file() and path.name.lower().startswith(("license", "copying", "notice", "copyright")):
                lines.extend([f"--- {path.name} ---", path.read_text(encoding="utf-8", errors="replace"), ""])
    return "\n".join(lines)


def build(cargo, env):
    for crate, bins in ((SUITE, SUITE_BINS),):
        options = [option for name in bins for option in ("--bin", name)]
        common = ["--locked", "--target", TARGET, *options]
        subprocess.run([cargo, "test", *common], cwd=crate, env=env, check=True)
        subprocess.run([cargo, "build", "--release", *common], cwd=crate, env=env, check=True)



def release_source(product):
    project = f"rongkai4699/{product}"
    url = f"https://github.com/{project}"
    revision = os.environ.get("GITHUB_SHA", "")
    if os.environ.get("GITHUB_REPOSITORY") == project and len(revision) == 40:
        native_sources = f"{url}/releases"
        if os.environ.get("GITHUB_REF_TYPE") == "tag":
            native_sources += f"/tag/{os.environ['GITHUB_REF_NAME']}"
        return (
            f"{product} is licensed under GPL-3.0-only. See LICENSE and NOTICE.\n"
            f"Corresponding EZ_VNC source: {url}/archive/{revision}.zip\n"
            f"Native component sources, when included: {native_sources}\n"
            "See the notices in Licenses/ for bundled components.\n"
        )
    return (
        f"{product} is licensed under GPL-3.0-only. See LICENSE and NOTICE.\n"
        "This local build corresponds to the checkout used to build this ZIP.\n"
        f"Project repository: {url}\n"
        "See the notices in Licenses/ for bundled components.\n"
    )


def package(destination, official_path, cargo, env):
    provenance = json.loads((SUITE / "NativeCore/provenance.json").read_text())
    viewer_core = ROOT / "Core/vncviewer.exe"
    language_dll = ROOT / "Core/winvnclang_zhtw.dll"
    verify_hash(viewer_core, provenance["modified_viewer_sha256"])
    verify_hash(THIRD_PARTY / provenance["modified_source_archive"], provenance["modified_source_sha256"])
    for name, expected in provenance["dependency_sources"].items():
        verify_hash(THIRD_PARTY / "NativeDependencies" / name, expected)

    suite_bins = SUITE / "target" / TARGET / "release"
    suite_notices = rust_notices(SUITE, cargo, env)

    with (ZipFile(official_path) if official_path else nullcontext()) as official:
        product = PRODUCT
        package_name = f"EZ_VNC-{product.removeprefix('Vnc')}"
        with ZipFile(destination / f"{package_name}-win-x64.zip", "w", ZIP_DEFLATED) as archive:
            prefix = package_name + "/"
            for file in ("LICENSE", "NOTICE"):
                archive.write(ROOT / file, prefix + file)
            archive.writestr(prefix + "SOURCE-CODE.txt", release_source(package_name))
            base = ROOT
            desktop = product in ("VncServer", "VncViewer")
            readme = "README.txt" if desktop else "USAGE.md"
            for path in (base / readme, base / "config.example.json"):
                archive.write(path, prefix + ("README.md" if path.name == "USAGE.md" else path.name))
            archive.write(ROOT / "README.md", prefix + "DEPLOYMENT.md")
            if desktop:
                archive.write(suite_bins / f"{product}.exe", prefix + f"{package_name}.exe")
                if product == "VncViewer":
                    archive.write(suite_bins / "VncMcp.exe", prefix + "VncMcp.exe")
                    archive.write(viewer_core, prefix + "Core/vncviewer.exe")
                else:
                    archive.write(language_dll, prefix + "Core/winvnclang_zhtw.dll")
                    archive.writestr(prefix + "Core/ultravnc.portable", b"")
                    archive.writestr(prefix + "Core/winvnc.exe", official.read("x64/winvnc.exe"))
                for name in CORE_DLLS:
                    archive.writestr(prefix + "Core/" + name, official.read("x64/" + name))
            archive.writestr(prefix + "Licenses/RUST-DEPENDENCIES.txt",
                             suite_notices)
            if product != "VncAgent":
                for name in NATIVE_NOTICES:
                    archive.write(THIRD_PARTY / name, prefix + "Licenses/" + name)

    with ZipFile(destination / "VNC-Suite-Native-Source.zip", "w", ZIP_DEFLATED) as archive:
        sources = (
            provenance["modified_source_archive"], "UltraVNC-1.8.3.1-source.zip",
            "ultravnc-provenance.json", *NATIVE_NOTICES,
            *(f"NativeDependencies/{name}" for name in sorted(provenance["dependency_sources"])),
        )
        for name in sources:
            archive.write(THIRD_PARTY / name, "ThirdParty/" + name)
        for name in NATIVE_BUILD_INPUTS:
            archive.write(SUITE / "NativeCore" / name, "Suite/NativeCore/" + name)

    manifest = [f"{sha256(path)}  {path.name}" for path in sorted(destination.glob("*.zip"))]
    (destination / "SHA256SUMS.txt").write_text("\n".join(manifest) + "\n", encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--official-archive", type=Path, help="Use a local copy of the pinned official ZIP")
    args = parser.parse_args()
    cargo, env = cargo_command()
    # Keep build output lookup independent of the caller's Cargo target directory.
    env.pop("CARGO_TARGET_DIR", None)
    official_path = official_archive(args.official_archive) if PRODUCT != "VncAgent" else None
    build(cargo, env)
    PACKAGES.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=OUTPUT) as temp:
        staging = Path(temp)
        package(staging, official_path, cargo, env)
        for archive in staging.glob("*.zip"):
            archive.replace(PACKAGES / archive.name)
        (staging / "SHA256SUMS.txt").replace(PACKAGES / "SHA256SUMS.txt")
    print(f"Release packages: {PACKAGES}", flush=True)


if __name__ == "__main__":
    main()
