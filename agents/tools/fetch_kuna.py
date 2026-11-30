#!/usr/bin/env python3
"""Fetch the pinned Linux x86-64 Kuna engine and verify its release checksum.

Usage: python3 agents/tools/fetch_kuna.py --destination runtime/kuna
Set KIRIN_KUNA to the resulting executable, or ship it beside Kirin.
"""
import argparse
import hashlib
import io
from pathlib import Path
import tarfile
import urllib.request

VERSION = '1.1007'
SHA256 = '45d99f4c2f7289c739cf14654d1266d9ce775bd109425531a3b418a1526fc0b0'
ARCHIVE = f'kuna-v{VERSION}-linux-x86_64'
URL = f'https://github.com/Noelo-Lab/kuna/releases/download/v{VERSION}/{ARCHIVE}.tar.gz'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--destination', type=Path, default=Path('runtime/kuna'))
    args = parser.parse_args()
    with urllib.request.urlopen(URL, timeout=120) as response:
        data = response.read(64 * 1024 * 1024 + 1)
    if hashlib.sha256(data).hexdigest() != SHA256:
        raise RuntimeError('Kuna release checksum mismatch')
    args.destination.mkdir(parents=True, exist_ok=True)
    with tarfile.open(fileobj=io.BytesIO(data), mode='r:gz') as archive:
        # Extract only these regular files, without trusting archive paths.
        for name in ['kuna', 'LICENSE', 'NOTICE']:
            member = archive.getmember(f'{ARCHIVE}/{name}')
            if not member.isfile():
                raise RuntimeError(f'{name} is not a regular file')
            target = args.destination / name
            temporary = target.with_suffix('.download')
            temporary.write_bytes(archive.extractfile(member).read())
            temporary.chmod(0o755 if name == 'kuna' else 0o644)
            temporary.replace(target)
    print((args.destination / 'kuna').resolve())


if __name__ == '__main__':
    main()
