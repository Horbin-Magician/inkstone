#!/usr/bin/env python3
"""Build and package the native host target (Python 3.10+)."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tarfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]


def run(*args):
    subprocess.run([str(arg) for arg in args], cwd=ROOT, check=True)


def metadata():
    data = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"], cwd=ROOT
    ))
    return next(p for p in data["packages"] if p["name"] == "inkstone-desktop")


def digest(path):
    result = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            result.update(block)
    return result.hexdigest()


def contents(stage, manifest):
    files, symlinks = {}, {}
    for path in sorted(stage.rglob("*")):
        if path == stage / manifest:
            continue
        name = path.relative_to(stage).as_posix()
        if path.is_symlink():
            symlinks[name] = os.readlink(path)
        elif path.is_file():
            files[name] = digest(path)
    return files, symlinks


def inventory(stage, version, target, manifest="resources.json"):
    files, symlinks = contents(stage, manifest)
    (stage / manifest).write_text(json.dumps({
        "version": version, "target": target, "files": files, "symlinks": symlinks,
    }, indent=2) + "\n", encoding="utf-8")


def verify(stage, manifest="resources.json"):
    data = json.loads((stage / manifest).read_text(encoding="utf-8"))
    files, symlinks = contents(stage, manifest)
    if files != data["files"] or symlinks != data.get("symlinks", {}):
        raise ValueError("Package inventory mismatch")
    binaries = {
        "x86_64-pc-windows-msvc": ("inkstone.exe", "inkstone-mcp.exe"),
        "aarch64-apple-darwin": ("墨砚.app/Contents/MacOS/inkstone", "墨砚.app/Contents/MacOS/inkstone-mcp"),
    }
    for binary in binaries.get(data["target"], ()):
        if binary not in files:
            raise ValueError(f"Missing packaged executable: {binary}")


def dmg_size_mb(directory):
    """Reserve filesystem overhead instead of relying on hdiutil's size estimate."""
    size = sum(p.stat().st_size for p in directory.rglob("*")
               if p.is_file() and not p.is_symlink())
    return (size * 12 + 10 * 1024 * 1024 - 1) // (10 * 1024 * 1024) + 64


def prepare_dmg(stage, image):
    """Show only the drag-to-install pair; keep attribution files hidden."""
    image.mkdir()
    shutil.copytree(stage / "墨砚.app", image / "墨砚.app")
    (image / "Applications").symlink_to("/Applications")
    support = image / ".support"
    support.mkdir()
    for path in stage.iterdir():
        if path.name in ("墨砚.app", "GUIDE.md"):
            continue
        if path.is_dir():
            shutil.copytree(path, support / path.name)
        else:
            shutil.copy2(path, support / path.name)
    # Paths changed, so the DMG gets its own inventory covering the whole payload.
    (support / "resources.json").unlink()
    data = json.loads((stage / "resources.json").read_text(encoding="utf-8"))
    # Keep the machine-readable inventory out of Finder's install view.
    inventory(image, data["version"], data["target"], manifest=".resources.json")
    verify(image, manifest=".resources.json")


def stage_windows_runtime(stage, uninstall_include):
    installer = Path(os.environ["ProgramFiles(x86)"]) / "Microsoft Visual Studio/Installer"
    paths = subprocess.check_output([
        str(installer / "vswhere.exe"), "-latest", "-products", "*",
        "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
        "-find", r"VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT\vcruntime140.dll", "-utf8",
    ], encoding="utf-8").splitlines()
    if not paths:
        raise ValueError("Install the x64 Visual C++ redistributable files in Visual Studio")
    runtimes = [Path(path).parent for path in paths]
    runtime = max(runtimes, key=lambda p: tuple(map(int, p.parents[1].name.split("."))))
    libraries = sorted(runtime.glob("*.dll"))
    for library in libraries:
        shutil.copy2(library, stage)
    uninstall_include.write_text(
        "".join(f'Delete "$INSTDIR\\{library.name}"\n' for library in libraries), encoding="utf-8"
    )


def package(output, signed=False):
    system = platform.system()
    host = subprocess.check_output(["rustc", "-vV"], text=True).split("host: ")[1].splitlines()[0]
    if system not in ("Windows", "Darwin") or host not in (
        "x86_64-pc-windows-msvc", "aarch64-apple-darwin"
    ):
        raise ValueError(f"Unsupported native host: {host}")
    signing = None
    if system == "Darwin":
        # Fail before building if the DMG metadata dependencies are unavailable.
        from macos.dmg import build_dmg
        from macos.signing import Signing
        signing = Signing.from_env(required=signed)
    elif signed:
        raise ValueError("--signed requires macOS")
    version = metadata()["version"]
    compiler = None
    if system == "Windows":
        compiler = os.environ.get("NSIS_MAKENSIS") or shutil.which("makensis")
        if not compiler:
            candidate = Path(os.environ.get("ProgramFiles(x86)", "C:/Program Files (x86)")) / "NSIS/makensis.exe"
            compiler = str(candidate) if candidate.is_file() else None
        if not compiler:
            raise ValueError("NSIS 3 required; set NSIS_MAKENSIS to makensis.exe")
    output = output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    stage = output / "stage"
    stage.mkdir()
    if system == "Windows":
        # ONNX Runtime's prebuilt Windows library requires the dynamic MSVC runtime.
        run("cargo", "build", "--release", "--locked", "-p", "inkstone-desktop", "-p", "inkstone-mcp",
            "--bin", "inkstone", "--bin", "inkstone-mcp", "--target", host, "--target-dir", ROOT / "target")
        uninstall_include = output / "windows-runtime-uninstall.nsh"
        stage_windows_runtime(stage, uninstall_include)
        run(sys.executable, ROOT / "packaging/pdfium.py", "win-x64", stage)
        for binary in ("inkstone.exe", "inkstone-mcp.exe"):
            shutil.copy2(ROOT / "target" / host / "release" / binary, stage)
    else:
        subprocess.run(["bash", str(ROOT / "packaging/macos/bundle.sh"), "--release"],
                       cwd=ROOT, check=True,
                       env={**os.environ, "INKSTONE_BUNDLE_PATH": str(stage / "墨砚.app")})
        run("codesign", "--verify", "--deep", "--strict", stage / "墨砚.app")
        if signing:
            signing.app(stage / "墨砚.app")
    shutil.copy2(ROOT / "LICENSE", stage)
    shutil.copytree(ROOT / "licenses", stage / "licenses")
    for guide in ("GUIDE.md", "MCP.md"):
        shutil.copy2(ROOT / "docs" / guide, stage / guide)
    inventory(stage, version, host)
    verify(stage)
    stem = f"inkstone-{version}-{host}"
    if system == "Windows":
        with zipfile.ZipFile(output / f"{stem}.zip", "w", zipfile.ZIP_DEFLATED) as archive:
            for path in sorted(stage.rglob("*")):
                if path.is_file():
                    archive.write(path, path.relative_to(stage))
        run(compiler, "/INPUTCHARSET", "UTF8", f"/DVERSION={version}", f"/DSTAGE={stage}",
            f"/DRUNTIME_UNINSTALL={uninstall_include}", f"/DOUTPUT={output / (stem + '-setup.exe')}", ROOT / "packaging/windows/installer.nsi")
        uninstall_include.unlink()
    else:
        with tarfile.open(output / f"{stem}.app.tar.gz", "w:gz") as archive:
            for path in sorted(stage.iterdir()):
                archive.add(path, arcname=path.name)
        image = output / "dmg-root"
        prepare_dmg(stage, image)
        build_dmg(image, output / f"{stem}.dmg", dmg_size_mb(image))
        if signing:
            signing.dmg(output / f"{stem}.dmg")
    assets = sorted(p for p in output.iterdir() if p.is_file())
    (output / f"{stem}.sha256").write_text(
        "".join(f"{digest(p)}  {p.name}\n" for p in assets), encoding="utf-8")
    print(f"Packaged {version}: {output}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="New output directory; existing paths are rejected")
    parser.add_argument("--signed", action="store_true", help="Require Developer ID signing and notarization")
    args = parser.parse_args()
    package(args.output, signed=args.signed)
