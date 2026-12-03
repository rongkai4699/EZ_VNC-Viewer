"""Build a Windows installer from each clean EZ_VNC portable release ZIP."""
import argparse
import hashlib
import os
from pathlib import Path, PurePosixPath
import shutil
import subprocess
from tempfile import TemporaryDirectory
import tomllib
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]
PACKAGES = ROOT / "Release/packages"
PRODUCTS = ("EZ_VNC-Agent", "EZ_VNC-Gateway", "EZ_VNC-Server", "EZ_VNC-Viewer")


def compiler():
    if os.environ.get("INNO_SETUP_ISCC"):
        return Path(os.environ["INNO_SETUP_ISCC"])
    installed = shutil.which("ISCC.exe")
    if installed:
        return Path(installed)
    for key in ("ProgramFiles(x86)", "ProgramFiles"):
        if directory := os.environ.get(key):
            candidate = Path(directory) / "Inno Setup 6/ISCC.exe"
            if candidate.is_file():
                return candidate
    raise RuntimeError("Inno Setup 6.3 or newer is required. Set INNO_SETUP_ISCC to ISCC.exe.")


def app_build(product):
    launcher = product in ("EZ_VNC-Agent", "EZ_VNC-Gateway")
    role = product.removeprefix("EZ_VNC-").lower()
    source = Path("Source/Launcher" if launcher else "Source/Suite")
    project = "EZ_VNC-Gateway" if launcher else "EZ_VNC-Server"
    crate = next(path for path in (ROOT / source, ROOT / project / source)
                 if (path / "Cargo.toml").is_file())
    with (crate / "Cargo.toml").open("rb") as manifest:
        version = tomllib.load(manifest)["package"]["version"]
    if product == "EZ_VNC-Server":
        version += ".1"
    icon = f"assets/{role}.ico" if launcher else f"assets/icons/{role}.ico"
    return version, crate / icon


def unpack_portable(product, output):
    with ZipFile(PACKAGES / f"{product}-win-x64.zip") as archive:
        for member in archive.namelist():
            path = PurePosixPath(member)
            if (
                not path.parts or path.parts[0] != product or "\\" in member
                or ":" in member or ".." in path.parts
                or any(part.casefold() in {"config.json", "data", "logs", "repeater"}
                       for part in path.parts[1:])
            ):
                raise ValueError(f"Unexpected installer input: {member}")
        archive.extractall(output)
    payload = output / product
    if product != "EZ_VNC-Viewer":
        (payload / "ez-vnc-installed.ini").write_text("[Installation]\nScope=Machine\n", encoding="ascii")
    return payload


def build(product, iscc, staging):
    version, icon = app_build(product)
    payload = unpack_portable(product, staging)
    subprocess.run(
        [
            iscc, "/Qp", f"/O{staging}", f"/DProductName={product}",
            f"/DProductVersion={version}", f"/DPayload={payload}", f"/DProductIcon={icon}",
            ROOT / "scripts/installer.iss",
        ],
        check=True,
    )
    setup = staging / f"{product}-Setup-win-x64.exe"
    if not setup.is_file():
        raise FileNotFoundError(setup)
    return setup


def write_checksums():
    checksums = []
    for path in sorted(PACKAGES.iterdir()):
        if path.suffix.lower() not in (".exe", ".zip"):
            continue
        with path.open("rb") as asset:
            checksums.append(f"{hashlib.file_digest(asset, 'sha256').hexdigest()}  {path.name}")
    (PACKAGES / "SHA256SUMS.txt").write_text("\n".join(checksums) + "\n", encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("products", nargs="+", choices=PRODUCTS)
    args = parser.parse_args()
    with TemporaryDirectory(dir=PACKAGES.parent, prefix="installer-build-") as work:
        iscc = compiler()
        installers = [build(product, iscc, Path(work)) for product in args.products]
        for installer in installers:
            installer.replace(PACKAGES / installer.name)
    write_checksums()


if __name__ == "__main__":
    main()
