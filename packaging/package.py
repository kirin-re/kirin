#!/usr/bin/env python3
"""Builds Kirin's release packages from release builds of Kirin and its engine, or the source.

    python3 packaging/package.py notices  --out DIR
    python3 packaging/package.py appimage --kirin BIN --engine BIN --notices FILE --out DIR
    python3 packaging/package.py flatpak  --notices FILE --out DIR
    python3 packaging/package.py dmg      --kirin BIN... --engine BIN... --notices FILE --out DIR
    python3 packaging/package.py msi      --kirin BIN --engine BIN --notices FILE --out DIR
    python3 packaging/package.py zip      --kirin BIN --engine BIN --notices FILE --out DIR

The engine is `kirin-engine`, built from engine/ with
`cargo build --release --locked --manifest-path engine/Cargo.toml`.

`notices` writes THIRD-PARTY-NOTICES.html with cargo-about, for the crates of Kirin and of the
engine. Each package then holds Kirin, the engine beside it, and the licenses: Kirin's, the
license and notice of Kuna (from the source of the Kuna fork the engine pins), the JetBrains Mono
font license and the third-party notices.

`flatpak` builds Kirin and the engine from this source tree inside the Flatpak SDK, so that both
link against the glibc of the runtime they run on. The crates of both workspaces are vendored
first, since the build runs offline.

`dmg` takes one Kirin executable and one engine executable per architecture, and joins them into
universal binaries. Every other format takes one of each, for the architecture this runs on or
the one `--arch` names.

The tools each format needs:

- appimage: appimagetool on the search path, or in the APPIMAGETOOL environment variable.
- every format: cargo, which reads where the pinned Kuna source and its license are.
- flatpak: flatpak, flatpak-builder, git and cargo. The Freedesktop runtime, SDK and Rust SDK
  extension are installed from Flathub.
- dmg: lipo, codesign, sips, iconutil and hdiutil, which come with macOS.
- msi: the WiX 5 command-line tool (`dotnet tool install --global wix --version 5.0.2`).
"""
import argparse
import datetime
import html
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
ENGINE_MANIFEST = ROOT / "engine" / "Cargo.toml"
PACKAGING = ROOT / "packaging"
APP_ID = "re.kirin.Kirin"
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
        [tool("cargo"), "metadata", "--format-version", "1", "--locked", "--manifest-path", ENGINE_MANIFEST],
        check=True, stdout=subprocess.PIPE, text=True,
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
    """Writes THIRD-PARTY-NOTICES.html, with one section for Kirin's crates and one for the engine's.

    cargo-about reads one workspace per run, and the engine is a workspace of its own. Each run
    renders the section template, and its anchors take a prefix so the two sections do not
    collide.
    """
    out = pathlib.Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    sections = []
    with tempfile.TemporaryDirectory() as work:
        for prefix, title, manifest in [
            ("kirin-", "Kirin", ROOT / "Cargo.toml"),
            ("engine-", "kirin-engine", ENGINE_MANIFEST),
        ]:
            fragment = pathlib.Path(work) / f"{prefix}html"
            run(
                tool("cargo-about", "CARGO_ABOUT"), "generate", "--locked",
                "--manifest-path", manifest,
                "--config", PACKAGING / "about.toml",
                "--output-file", fragment,
                PACKAGING / "about.hbs",
                cwd=ROOT,
            )
            body = fragment.read_text(encoding="utf-8")
            body = body.replace('id="', f'id="{prefix}').replace('href="#', f'href="#{prefix}')
            sections.append(f"<h2>{html.escape(title)}</h2>\n{body}")
    page = (PACKAGING / "about.html").read_text(encoding="utf-8")
    (out / "THIRD-PARTY-NOTICES.html").write_text(page.replace("@SECTIONS@", "\n".join(sections)),
                                                  encoding="utf-8")


#
# MARK: Linux
#

def linux_stage(args, directory):
    """Fills `directory` with what both Linux formats install beside Kirin, flat."""
    directory.mkdir(parents=True)
    shutil.copyfile(PACKAGING / "linux" / f"{APP_ID}.desktop", directory / f"{APP_ID}.desktop")
    shutil.copyfile(PACKAGING / "icons" / f"{APP_ID}.png", directory / f"{APP_ID}.png")
    metainfo(directory / f"{APP_ID}.metainfo.xml")
    licenses(directory / "licenses", args.notices)


def appimage(args):
    arch = args.arch or host_arch()
    name = f"Kirin-{version()}-linux-{arch}.AppImage"
    out = pathlib.Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as work:
        stage = pathlib.Path(work) / "stage"
        linux_stage(args, stage)
        shutil.copy2(executable(args.kirin[0]), stage / "kirin")
        shutil.copy2(executable(args.engine[0]), stage / "kirin-engine")
        app = pathlib.Path(work) / "Kirin.AppDir"
        for source, target, mode in [
            ("kirin", "usr/bin/kirin", 0o755),
            ("kirin-engine", "usr/bin/kirin-engine", 0o755),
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
        update = f"gh-releases-zsync|{owner}|{repository}|latest|Kirin-*-linux-{arch}.AppImage.zsync"
        environment = dict(os.environ, ARCH={"x86_64": "x86_64", "arm64": "aarch64"}[arch])
        # appimagetool is itself an AppImage, and CI runners have no FUSE to mount it.
        environment.setdefault("APPIMAGE_EXTRACT_AND_RUN", "1")
        run(tool("appimagetool", "APPIMAGETOOL"), "--no-appstream", "--updateinformation", update,
            app, out / name, env=environment, cwd=out)
    print(out / name)


def source_tree(directory):
    """Copies the source tree into `directory` with its crates vendored, for an offline build."""
    listed = subprocess.run(["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
                            cwd=ROOT, check=True, capture_output=True).stdout
    for name in listed.decode().split("\0"):
        path = ROOT / name
        # The index still lists a tracked file that was deleted but not yet committed.
        if name and path.is_file():
            target = directory / name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(path, target)
    # One vendor directory serves the crates.io crates of both workspaces.
    print("+ cargo vendor", flush=True)
    config = subprocess.run([tool("cargo"), "vendor", "--locked", "--sync", "engine/Cargo.toml", "vendor"],
                            cwd=directory, check=True, stdout=subprocess.PIPE, text=True).stdout
    # Git dependencies are built from whole checkouts instead: their build scripts read files
    # elsewhere in their repository, which a vendored crate leaves behind. Cargo vendors them, and
    # its configuration replaces their sources, so both are undone here.
    for crate in (directory / "vendor").iterdir():
        checksum = json.loads((crate / ".cargo-checksum.json").read_text(encoding="utf-8"))
        if checksum["package"] is None:
            shutil.rmtree(crate)
    sections = config.split("\n[")
    config = "\n[".join(part for part in sections if not part.startswith('source."git+'))
    (directory / ".cargo").mkdir()
    (directory / ".cargo" / "config.toml").write_text(config, encoding="utf-8")
    git_mirrors(directory)


def git_mirrors(directory):
    """Stages a repository for each git dependency, and a git configuration that redirects to it.

    Each repository holds only the locked commit, under the ref its dependency names. The Flatpak
    build points `GIT_CONFIG_GLOBAL` at `gitconfig`, and cargo fetches with git from these copies.
    """
    mirrors = directory.parent / "git"
    redirects = []
    sources = set()
    for lock in [directory / "Cargo.lock", directory / "engine" / "Cargo.lock"]:
        for package in tomllib.loads(lock.read_text(encoding="utf-8"))["package"]:
            if package.get("source", "").startswith("git+"):
                sources.add(package["source"].removeprefix("git+"))
    for index, source in enumerate(sorted(sources)):
        location, commit = source.split("#")
        url, _, reference = location.partition("?")
        mirror = mirrors / str(index)
        run("git", "init", "-q", "--bare", mirror)
        run("git", "-C", mirror, "fetch", "-q", "--depth", "1", url, commit)
        # Cargo fetches the ref the dependency names: its tag or branch, or else HEAD.
        run("git", "-C", mirror, "update-ref", "refs/heads/main", commit)
        run("git", "-C", mirror, "symbolic-ref", "HEAD", "refs/heads/main")
        kind, _, name = reference.partition("=")
        if kind in ("tag", "branch"):
            run("git", "-C", mirror, "update-ref", f"refs/{kind}s/{name}", commit)
        redirects.append(f'[url "file:///run/build/kirin/git/{index}"]\n\tinsteadOf = {url}\n')
    (directory.parent / "gitconfig").write_text("".join(redirects), encoding="utf-8")


def flatpak(args):
    arch = args.arch or host_arch()
    flatpak_arch = {"x86_64": "x86_64", "arm64": "aarch64"}[arch]
    name = f"Kirin-{version()}-linux-{arch}.flatpak"
    out = pathlib.Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    builder = tool("flatpak-builder")
    with tempfile.TemporaryDirectory() as work:
        work = pathlib.Path(work)
        linux_stage(args, work / "stage")
        source_tree(work / "stage" / "source")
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
    if len(args.kirin) != len(args.engine):
        sys.exit("pass one --engine for each --kirin")
    universal = len(args.kirin) > 1
    label = "universal" if universal else (args.arch or host_arch())
    name = f"Kirin-{version()}-macos-{label}.dmg"
    out = pathlib.Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as work:
        work = pathlib.Path(work)
        volume = work / "Kirin"
        contents = volume / "Kirin.app" / "Contents"
        (contents / "MacOS").mkdir(parents=True)
        (contents / "Resources").mkdir()

        # Several architectures join into universal binaries.
        kirins = [executable(path) for path in args.kirin]
        engines = [executable(path) for path in args.engine]
        for binaries, target in [(kirins, "kirin"), (engines, "kirin-engine")]:
            if universal:
                run(tool("lipo"), "-create", "-output", contents / "MacOS" / target, *binaries)
            else:
                shutil.copy2(binaries[0], contents / "MacOS" / target)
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

        # Without a Developer ID, the app is signed ad hoc: Apple silicon runs only signed code,
        # and joining binaries with lipo leaves them unsigned. The engine is signed before the app
        # that seals it.
        run(tool("codesign"), "--force", "--sign", "-", contents / "MacOS" / "kirin-engine")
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
    shutil.copy2(executable(args.kirin[0]), directory / "kirin.exe")
    shutil.copy2(executable(args.engine[0]), directory / "kirin-engine.exe")
    licenses(directory / "licenses", args.notices)


def msi(args):
    arch = args.arch or host_arch()
    name = f"Kirin-{version()}-windows-{arch}.msi"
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
    name = f"Kirin-{version()}-windows-{arch}.zip"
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
    parser.add_argument("--kirin", action="append", default=[], help="the release build of Kirin")
    parser.add_argument("--engine", action="append", default=[], help="the release build of kirin-engine")
    parser.add_argument("--notices", help="THIRD-PARTY-NOTICES.html, written by the notices format")
    parser.add_argument("--arch", choices=["x86_64", "arm64"], help="the architecture of the build (default: this machine's)")
    parser.add_argument("--out", required=True, help="the directory the package is written to")
    args = parser.parse_args()

    if args.format == "flatpak":
        if args.kirin or args.engine or not args.notices:
            parser.error("flatpak builds Kirin and the engine itself, and needs --notices")
    elif args.format != "notices":
        if not args.kirin or not args.engine or not args.notices:
            parser.error(f"{args.format} needs --kirin, --engine and --notices")
        if args.format != "dmg" and (len(args.kirin) > 1 or len(args.engine) > 1):
            parser.error(f"{args.format} takes one --kirin and one --engine")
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
