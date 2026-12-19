"""Create the signed update feed and a deterministic, allowlisted native ZIP."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import zipfile

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

TARGETS = ("x86_64-pc-windows-msvc", "aarch64-apple-darwin", "x86_64-apple-darwin")
ROOT = Path(__file__).resolve().parents[1]


def suffix(target):
    return ".exe" if target.endswith("msvc") else ""


def feed(out, target, version, binary, key):
    if target not in TARGETS or not re.fullmatch(r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)", version):
        raise ValueError("unsupported release target or version")
    data = binary.read_bytes()
    out.mkdir(parents=True, exist_ok=True)
    app = out / ("dev-" + target + suffix(target))
    app.write_bytes(data)
    manifest = out / f"manifest-{target}.json"
    manifest.write_bytes((json.dumps(dict(version=version, target=target, size=len(data),
                                          sha256=hashlib.sha256(data).hexdigest()),
                                     sort_keys=True, separators=(",", ":")) + "\n").encode())
    sig = manifest.with_suffix(".json.sig")
    sig.write_text(key.sign(manifest.read_bytes()).hex(), encoding="ascii")
    return [app, manifest, sig]


def package(out, target, version, binary, installer, key):
    paths = feed(out, target, version, binary, key)
    archive = out / f"dev-cli-{version}-{target}.zip"
    entries = {p.name: p for p in paths}
    entries.update({"dev-install" + suffix(target): installer, "INSTALL.md": ROOT / "release/INSTALL.md"})
    with zipfile.ZipFile(archive, "w") as dest:
        for name, path in sorted(entries.items()):
            info = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
            info.create_system = 3
            info.external_attr = (0o100755 if name.startswith("dev-") else 0o100644) << 16
            dest.writestr(info, path.read_bytes(), compress_type=zipfile.ZIP_STORED)
    return archive


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("version")
    parser.add_argument("artifacts", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    key = Ed25519PrivateKey.from_private_bytes(bytes.fromhex(os.environ.pop("DEV_RELEASE_SIGNING_SEED")))
    if key.public_key().public_bytes_raw().hex() != (ROOT / "release/public-key.hex").read_text().strip():
        raise ValueError("release key mismatch")
    args.out.mkdir(exist_ok=False)
    for target in TARGETS:
        binaries = args.artifacts / target
        ext = suffix(target)
        package(args.out, target, args.version, binaries / ("dev" + ext), binaries / ("dev-install" + ext), key)
    checksums = "".join(f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.name}\n" for p in sorted(args.out.iterdir()))
    (args.out / "SHA256SUMS").write_bytes(checksums.encode())
    (args.out / "SHA256SUMS.sig").write_text(key.sign(checksums.encode()).hex(), encoding="ascii")


if __name__ == "__main__":
    main()
