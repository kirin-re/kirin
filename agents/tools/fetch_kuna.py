#!/usr/bin/env python3
"""Downloads the Kuna engine that this checkout of Kirin is pinned to.

    python3 agents/tools/fetch_kuna.py [--destination DIR] [--platform NAME] [--force]

The version is `TESTED_VERSION` in packages/kirin-analysis/src/lib.rs. The
engine comes from the release of that version at github.com/kirin-re/kuna,
for the platform this runs on, and is checked against the SHA-256 digest
GitHub publishes for it. DIR defaults to runtime/kuna, where Kirin's tools
look for the engine.

An engine of the pinned version that is already in DIR is kept, since it may
be a local build. `--force` replaces it.

`--platform` fetches the engine of another platform, such as macos-x86_64 for
a universal macOS package built on an arm64 Mac. That engine cannot run here,
so only its digest is checked, and an engine already in DIR is replaced.
"""
import argparse
import hashlib
import io
import json
import pathlib
import platform
import re
import subprocess
import sys
import tarfile
import urllib.request
import zipfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
REPOSITORY = "kirin-re/kuna"
LIMIT = 256 * 1024 * 1024


def pinned_version():
    source = (ROOT / "packages" / "kirin-analysis" / "src" / "lib.rs").read_text(encoding="utf-8")
    match = re.search(r'TESTED_VERSION: &str = "([^"]+)"', source)
    if not match:
        sys.exit("TESTED_VERSION was not found in packages/kirin-analysis/src/lib.rs")
    return match.group(1)


PLATFORMS = {
    "linux-x86_64": "linux-x86_64.tar.gz",
    "linux-arm64": "linux-arm64.tar.gz",
    "macos-arm64": "macos-arm64.tar.gz",
    "macos-x86_64": "macos-x86_64.tar.gz",
    "windows-x86_64": "windows-x86_64.zip",
}


def host_platform():
    system = {"Linux": "linux", "Darwin": "macos", "Windows": "windows"}.get(platform.system())
    machine = platform.machine().lower()
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "arm64": "arm64", "aarch64": "arm64"}.get(machine)
    name = f"{system}-{arch}"
    if name not in PLATFORMS:
        sys.exit(f"no engine is published for {platform.system()} {machine}; build it from github.com/{REPOSITORY}")
    return name


def get(url):
    request = urllib.request.Request(url, headers={"User-Agent": "kirin-fetch-kuna"})
    with urllib.request.urlopen(request, timeout=120) as response:
        data = response.read(LIMIT + 1)
    if len(data) > LIMIT:
        sys.exit(f"{url} is larger than expected")
    return data


def installed_version(executable):
    try:
        output = subprocess.run([str(executable), "--version"], capture_output=True, text=True, timeout=30)
    except (OSError, subprocess.SubprocessError):
        return None
    return output.stdout.strip().removeprefix("kuna ") or None


def files(archive, name):
    """Yields (file name, bytes) for the regular files of the archive."""
    if name.endswith(".zip"):
        with zipfile.ZipFile(io.BytesIO(archive)) as bundle:
            for info in bundle.infolist():
                if not info.is_dir():
                    yield pathlib.PurePosixPath(info.filename).name, bundle.read(info)
    else:
        with tarfile.open(fileobj=io.BytesIO(archive), mode="r:gz") as bundle:
            for member in bundle.getmembers():
                if member.isfile():
                    yield pathlib.PurePosixPath(member.name).name, bundle.extractfile(member).read()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--destination", type=pathlib.Path, default=ROOT / "runtime" / "kuna")
    parser.add_argument("--platform", choices=sorted(PLATFORMS), help="fetch the engine of another platform")
    parser.add_argument("--force", action="store_true", help="replace an engine that is already there")
    args = parser.parse_args()

    version = pinned_version()
    host = host_platform()
    target = args.platform or host
    runnable = target == host
    executable = args.destination / ("kuna.exe" if target.startswith("windows") else "kuna")
    if executable.is_file() and runnable and not args.force:
        found = installed_version(executable)
        if found == version:
            print(f"{executable} is already Kuna {version}")
            return
        sys.exit(f"{executable} is Kuna {found}, and Kirin is pinned to {version}; pass --force to replace it")

    name = f"kuna-v{version}-{PLATFORMS[target]}"
    release = json.loads(get(f"https://api.github.com/repos/{REPOSITORY}/releases/tags/v{version}"))
    asset = next((asset for asset in release.get("assets", []) if asset["name"] == name), None)
    if asset is None:
        sys.exit(f"release v{version} of {REPOSITORY} has no asset named {name}")
    archive = get(asset["browser_download_url"])
    digest = "sha256:" + hashlib.sha256(archive).hexdigest()
    if asset.get("digest") and asset["digest"] != digest:
        sys.exit(f"{name} does not match its published digest")

    # Only these files are taken, by name, so a path inside the archive is
    # never used as a path on disk.
    wanted = {executable.name, "LICENSE", "NOTICE"}
    args.destination.mkdir(parents=True, exist_ok=True)
    written = set()
    for file_name, data in files(archive, name):
        if file_name not in wanted or file_name in written:
            continue
        target = args.destination / file_name
        temporary = target.with_name(target.name + ".download")
        temporary.write_bytes(data)
        temporary.chmod(0o755 if file_name == executable.name else 0o644)
        temporary.replace(target)
        written.add(file_name)
    if executable.name not in written:
        sys.exit(f"{name} holds no {executable.name}")

    if not runnable:
        print(f"{executable} is Kuna {version} for {target}")
        return
    found = installed_version(executable)
    if found != version:
        sys.exit(f"the downloaded engine reports version {found}, not {version}")
    print(f"{executable} is Kuna {version}")


if __name__ == "__main__":
    main()
