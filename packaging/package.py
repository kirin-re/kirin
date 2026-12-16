#!/usr/bin/env python3
"""Builds Kirin's release packages from release builds of Kirin, its engine, and its extension host.

    python3 packaging/package.py notices  --out DIR
    python3 packaging/package.py appimage --kirin BIN --engine BIN --extension-host BIN --notices FILE --out DIR
    python3 packaging/package.py flatpak  --kirin BIN --engine BIN --extension-host BIN --notices FILE --out DIR
    python3 packaging/package.py dmg      --kirin BIN --engine BIN --extension-host BIN --notices FILE --out DIR
    python3 packaging/package.py msi      --kirin BIN --engine BIN --extension-host BIN --notices FILE --out DIR
    python3 packaging/package.py zip      --kirin BIN --engine BIN --extension-host BIN --notices FILE --out DIR

The engine is `kirin-engine`, built with `cargo build --release --locked -p kirin-engine`.
The extension host is `kirin-extension-host`, built with `cargo build --release --locked -p kirin-extension-host`.

`notices` writes THIRD-PARTY-NOTICES.html with cargo-about, for the crates of the workspace. Each
package then holds Kirin, the engine and extension host beside it, and the licenses: Kirin's, the
license and notice of Kuna (from the source of the Kuna fork the engine pins), the JetBrains Mono
font license and the third-party notices.

Every format takes one Kirin executable, one engine executable, and one extension host executable,
for the architecture this runs on or the one `--arch` names. The macOS package is for Apple
silicon only.

The tools each format needs:

- appimage: appimagetool on the search path, or in the APPIMAGETOOL environment variable.
- every format: cargo, which reads where the pinned Kuna source and its license are.
- flatpak: flatpak and flatpak-builder. The Freedesktop runtime and SDK are installed from
  Flathub.
- dmg: codesign, sips, iconutil and hdiutil, which come with macOS.
- msi: the WiX 5 command-line tool (`dotnet tool install --global wix --version 5.0.2`).
"""
import argparse
import datetime
import json
import os
import pathlib
import platform
import shutil
import subprocess
import sys
import tempfile
import tomllib
import zipfile

ROOT = pathlib.Path(__file__).resolve().parents[1]
PACKAGING = ROOT / "packaging"
APP_ID = "sh.tropical.kirin"
REPOSITORY = ("kirin-re", "kirin")


def version():
    manifest = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    return manifest["workspace"]["package"]["version"]


def host_arch():
    machine = platform.machine().lower()
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "arm64": "arm64", "aarch64": "arm64"}.get(machine)
    if arch is None:
        sys.exit(f"unknown architecture {machine}; pass --arch")
    return arch


def run(*command, **options):
    print("+", " ".join(str(part) for part in command), flush=True)
    subprocess.run([str(part) for part in command], check=True, **options)


def tool(name, variable=None):
    found = (variable and os.environ.get(variable)) or shutil.which(name)
    if not found:
        sys.exit(f"{name} was not found" + (f"; set {variable} or put it on the search path" if variable else ""))
    return found


def executable(path):
    path = pathlib.Path(path)
    if not path.is_file():
        sys.exit(f"{path} does not exist")
    return path


def kuna_source():
    """Returns the directory of the pinned Kuna fork source that holds its LICENSE and NOTICE."""
    metadata = subprocess.run(
        [tool("cargo"), "metadata", "--format-version", "1", "--locked"],
        cwd=ROOT, check=True, stdout=subprocess.PIPE, encoding="utf-8",
    ).stdout
    manifest = next(p["manifest_path"] for p in json.loads(metadata)["packages"] if p["name"] == "kuna-cli")
    for directory in pathlib.Path(manifest).parents:
        if (directory / "LICENSE").is_file() and (directory / "NOTICE").is_file():
            return directory
    sys.exit(f"no LICENSE and NOTICE above {manifest}")


def licenses(destination, notices):
    """Copies every license a package ships into `destination`."""
    destination.mkdir(parents=True, exist_ok=True)
    kuna = kuna_source()
    for source, name in [
        (ROOT / "LICENSE", "LICENSE"),
        (kuna / "LICENSE", "LICENSE-kuna"),
        (kuna / "NOTICE", "NOTICE-kuna"),
        (ROOT / "packages" / "kirin" / "fonts" / "jetbrains-mono" / "OFL.txt", "LICENSE-JetBrainsMono"),
        (pathlib.Path(notices), "THIRD-PARTY-NOTICES.html"),
    ]:
        if not source.is_file():
            sys.exit(f"{source} does not exist")
        shutil.copyfile(source, destination / name)


def metainfo(destination):
    """Writes the AppStream metadata with a release entry for this version."""
    text = (PACKAGING / "linux" / f"{APP_ID}.metainfo.xml").read_text(encoding="utf-8")
    release = (
        f'  <releases>\n    <release version="{version()}" date="{datetime.date.today().isoformat()}"/>\n'
        "  </releases>\n</component>"
    )
    destination.write_text(text.replace("</component>", release), encoding="utf-8")


#
# MARK: Notices
#

def notices(args):
    """Writes THIRD-PARTY-NOTICES.html, which lists the crates of Kirin and the engine by license."""
    out = pathlib.Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as work:
        fragment = pathlib.Path(work) / "licenses.html"
        run(
            tool("cargo-about", "CARGO_ABOUT"), "generate", "--locked", "--workspace",
            "--config", PACKAGING / "about.toml",
            "--output-file", fragment,
            PACKAGING / "about.hbs",
            cwd=ROOT,
        )
        body = fragment.read_text(encoding="utf-8")
    page = (PACKAGING / "about.html").read_text(encoding="utf-8")
    (out / "THIRD-PARTY-NOTICES.html").write_text(page.replace("@LICENSES@", body), encoding="utf-8")


#
# MARK: Linux
#

def linux_stage(args, directory):
    """Fills `directory` with Kirin, the engine, the extension host and what both Linux formats install beside them."""
    directory.mkdir(parents=True)
    shutil.copy2(executable(args.kirin), directory / "kirin")
    shutil.copy2(executable(args.engine), directory / "kirin-engine")
    shutil.copy2(executable(args.extension_host), directory / "kirin-extension-host")
    shutil.copyfile(PACKAGING / "linux" / f"{APP_ID}.desktop", directory / f"{APP_ID}.desktop")
    shutil.copyfile(PACKAGING / "icons" / f"{APP_ID}.png", directory / f"{APP_ID}.png")
    metainfo(directory / f"{APP_ID}.metainfo.xml")
    licenses(directory / "licenses", args.notices)


def appimage(args):
    arch = args.arch or host_arch()
    name = f"kirin-linux-{arch}.AppImage"
    out = pathlib.Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as work:
        stage = pathlib.Path(work) / "stage"
        linux_stage(args, stage)
        app = pathlib.Path(work) / "Kirin.AppDir"
        for source, target, mode in [
            ("kirin", "usr/bin/kirin", 0o755),
            ("kirin-engine", "usr/bin/kirin-engine", 0o755),
            ("kirin-extension-host", "usr/bin/kirin-extension-host", 0o755),
            (f"{APP_ID}.desktop", f"usr/share/applications/{APP_ID}.desktop", 0o644),
            (f"{APP_ID}.metainfo.xml", f"usr/share/metainfo/{APP_ID}.appdata.xml", 0o644),
            (f"{APP_ID}.png", f"usr/share/icons/hicolor/256x256/apps/{APP_ID}.png", 0o644),
        ]:
            path = app / target
            path.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(stage / source, path)
            path.chmod(mode)
        shutil.copytree(stage / "licenses", app / "usr/share/doc/kirin")
        # appimagetool wants the desktop file and the icon at the top, and the entry point as AppRun.
        shutil.copyfile(stage / f"{APP_ID}.desktop", app / f"{APP_ID}.desktop")
        shutil.copyfile(stage / f"{APP_ID}.png", app / f"{APP_ID}.png")
        shutil.copyfile(stage / f"{APP_ID}.png", app / ".DirIcon")
        (app / "AppRun").symlink_to("usr/bin/kirin")
        owner, repository = REPOSITORY
        update = f"gh-releases-zsync|{owner}|{repository}|latest|kirin-linux-{arch}.AppImage.zsync"
        environment = dict(os.environ, ARCH={"x86_64": "x86_64", "arm64": "aarch64"}[arch])
        # appimagetool is itself an AppImage, and CI runners have no FUSE to mount it.
        environment.setdefault("APPIMAGE_EXTRACT_AND_RUN", "1")
        run(tool("appimagetool", "APPIMAGETOOL"), "--no-appstream", "--updateinformation", update,
            app, out / name, env=environment, cwd=out)
    print(out / name)


def flatpak(args):
    arch = args.arch or host_arch()
    flatpak_arch = {"x86_64": "x86_64", "arm64": "aarch64"}[arch]
    name = f"kirin-linux-{arch}.flatpak"
    out = pathlib.Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    builder = tool("flatpak-builder")
    with tempfile.TemporaryDirectory() as work:
        work = pathlib.Path(work)
        linux_stage(args, work / "stage")
        manifest = work / f"{APP_ID}.yml"
        shutil.copyfile(PACKAGING / "linux" / f"{APP_ID}.yml", manifest)
        run(tool("flatpak"), "remote-add", "--user", "--if-not-exists", "flathub",
            "https://dl.flathub.org/repo/flathub.flatpakrepo")
        run(builder, "--user", "--install-deps-from=flathub", "--force-clean", f"--arch={flatpak_arch}",
            f"--repo={work / 'repo'}", f"--state-dir={work / 'state'}", work / "build", manifest)
        run(tool("flatpak"), "build-bundle", f"--arch={flatpak_arch}",
            "--runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo",
            work / "repo", out / name, APP_ID)
    print(out / name)


#
# MARK: macOS
#

def dmg(args):
    name = f"kirin-macos-{args.arch or host_arch()}.dmg"
    out = pathlib.Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as work:
        work = pathlib.Path(work)
        volume = work / "Kirin"
        contents = volume / "Kirin.app" / "Contents"
        (contents / "MacOS").mkdir(parents=True)
        (contents / "Resources").mkdir()

        for binary, target in [
            (args.kirin, "kirin"),
            (args.engine, "kirin-engine"),
            (args.extension_host, "kirin-extension-host"),
        ]:
            shutil.copy2(executable(binary), contents / "MacOS" / target)
            (contents / "MacOS" / target).chmod(0o755)

        plist = (PACKAGING / "macos" / "Info.plist").read_text(encoding="utf-8")
        (contents / "Info.plist").write_text(plist.replace("@VERSION@", version()), encoding="utf-8")
        iconset = work / "kirin.iconset"
        iconset.mkdir()
        master = PACKAGING / "icons" / f"{APP_ID}.png"
        for size in (16, 32, 128, 256, 512):
            for scale in (1, 2):
                suffix = "" if scale == 1 else "@2x"
                run(tool("sips"), "-z", size * scale, size * scale, master,
                    "--out", iconset / f"icon_{size}x{size}{suffix}.png", stdout=subprocess.DEVNULL)
        run(tool("iconutil"), "-c", "icns", iconset, "-o", contents / "Resources" / "kirin.icns")
        licenses(contents / "Resources" / "licenses", args.notices)

        # Without a Developer ID, the app is signed ad hoc, because Apple silicon runs only signed
        # code. Helper executables are signed before the app that seals them.
        run(tool("codesign"), "--force", "--sign", "-", contents / "MacOS" / "kirin-engine")
        run(tool("codesign"), "--force", "--sign", "-", contents / "MacOS" / "kirin-extension-host")
        run(tool("codesign"), "--force", "--sign", "-", volume / "Kirin.app")
        (volume / "Applications").symlink_to("/Applications")
        run(tool("hdiutil"), "create", "-volname", "Kirin", "-srcfolder", volume, "-format", "UDZO",
            "-ov", out / name)
    print(out / name)


#
# MARK: Windows
#

def windows_stage(args, directory):
    directory.mkdir(parents=True)
    shutil.copy2(executable(args.kirin), directory / "kirin.exe")
    shutil.copy2(executable(args.engine), directory / "kirin-engine.exe")
    shutil.copy2(executable(args.extension_host), directory / "kirin-extension-host.exe")
    licenses(directory / "licenses", args.notices)


def msi(args):
    arch = args.arch or host_arch()
    name = f"kirin-windows-{arch}.msi"
    out = pathlib.Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    # An MSI version is numbers only, so a pre-release suffix such as -beta.1 is dropped.
    numeric = version().split("-")[0].split("+")[0]
    with tempfile.TemporaryDirectory() as work:
        stage = pathlib.Path(work) / "stage"
        windows_stage(args, stage)
        run(tool("wix"), "build", PACKAGING / "windows" / "kirin.wxs",
            "-arch", {"x86_64": "x64", "arm64": "arm64"}[arch],
            "-d", f"Version={numeric}",
            "-d", f"Stage={stage}",
            "-d", f"Icon={PACKAGING / 'icons' / f'{APP_ID}.ico'}",
            "-o", out / name)
    print(out / name)


def portable_zip(args):
    arch = args.arch or host_arch()
    name = f"kirin-windows-{arch}.zip"
    out = pathlib.Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as work:
        stage = pathlib.Path(work) / "Kirin"
        windows_stage(args, stage)
        with zipfile.ZipFile(out / name, "w", zipfile.ZIP_DEFLATED) as bundle:
            for path in sorted(stage.rglob("*")):
                if path.is_file():
                    bundle.write(path, path.relative_to(stage.parent))
    print(out / name)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("format", choices=["notices", "appimage", "flatpak", "dmg", "msi", "zip"])
    parser.add_argument("--kirin", help="the release build of Kirin")
    parser.add_argument("--engine", help="the release build of kirin-engine")
    parser.add_argument("--extension-host", help="the release build of kirin-extension-host")
    parser.add_argument("--notices", help="THIRD-PARTY-NOTICES.html, written by the notices format")
    parser.add_argument("--arch", choices=["x86_64", "arm64"], help="the architecture of the build (default: this machine's)")
    parser.add_argument("--out", required=True, help="the directory the package is written to")
    args = parser.parse_args()

    if args.format != "notices":
        if not args.kirin or not args.engine or not args.extension_host or not args.notices:
            parser.error(f"{args.format} needs --kirin, --engine, --extension-host and --notices")
    {
        "notices": notices,
        "appimage": appimage,
        "flatpak": flatpak,
        "dmg": dmg,
        "msi": msi,
        "zip": portable_zip,
    }[args.format](args)


if __name__ == "__main__":
    main()
