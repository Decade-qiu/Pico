#!/usr/bin/env python3
"""Prepare and verify pinned macOS Mihomo binaries and Geo assets.

Zero npm/Node dependency; runs purely on macOS system Python 3 + curl.
Usage:
    scripts/fetch-mihomo.py [TARGET] [--verify] [--core-dir PATH]
"""

import gzip
import hashlib
import json
import os
import pathlib
import platform
import stat
import struct
import subprocess
import sys

ALLOWED_TARGETS = {
    "aarch64-apple-darwin": 0x0100000C,  # CPU_TYPE_ARM64
    "x86_64-apple-darwin": 0x01000007,   # CPU_TYPE_X86_64
}


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def checked_file(path: pathlib.Path, expected_sha: str) -> bytes:
    st = os.lstat(path)
    if not stat.S_ISREG(st.st_mode):
        raise RuntimeError(f"Not a regular file: {path}")
    data = path.read_bytes()
    actual = sha256_bytes(data)
    if actual != expected_sha:
        raise RuntimeError(f"SHA-256 mismatch for {path}: expected {expected_sha}, got {actual}")
    return data


def fetch_asset(cache_dir: pathlib.Path, file_name: str, expected_sha: str, url: str, verify_only: bool) -> bytes:
    path = cache_dir / file_name
    if not path.exists() and not verify_only:
        tmp = cache_dir / f"{file_name}.{os.getpid()}.tmp"
        try:
            print(f"Fetching {file_name}")
            cmd = [
                "/usr/bin/curl",
                "-fLsS",
                "--proto", "=https",
                "--proto-redir", "=https",
                "--retry", "3",
                "--connect-timeout", "30",
                "-o", str(tmp),
                url,
            ]
            subprocess.run(cmd, check=True)
            checked_file(tmp, expected_sha)
            os.replace(tmp, path)
        finally:
            if tmp.exists() or tmp.is_symlink():
                try:
                    tmp.unlink()
                except OSError:
                    pass
    if not path.exists():
        raise RuntimeError(f"Missing cached asset: {path}. Run `make fetch-core` first.")
    return checked_file(path, expected_sha)


def install_atomic(path: pathlib.Path, data: bytes, mode: int, verify_only: bool) -> None:
    expected = sha256_bytes(data)
    if verify_only:
        checked_file(path, expected)
        st = os.lstat(path)
        if mode == 0o755 and not (st.st_mode & 0o100):
            raise RuntimeError(f"Missing executable permission: {path}")
        return

    if path.exists() and not path.is_symlink():
        try:
            checked_file(path, expected)
            st = os.lstat(path)
            if mode == 0o755 and not (st.st_mode & 0o100):
                os.chmod(path, mode)
            return
        except Exception:
            pass
    if path.is_symlink():
        raise RuntimeError(f"Refusing to overwrite symlink: {path}")

    tmp = path.parent / f".{path.name}.{os.getpid()}.tmp"
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL, mode)
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(data)
            f.flush()
            os.fsync(f.fileno())
        os.chmod(tmp, mode)
        os.replace(tmp, path)
    except Exception:
        if tmp.exists():
            try:
                tmp.unlink()
            except OSError:
                pass
        raise


def verify_macho(exe: bytes, target: str) -> None:
    if len(exe) < 8:
        raise RuntimeError(f"Mihomo binary too small for {target}")
    magic, cputype = struct.unpack_from("<II", exe, 0)
    expected_cpu = ALLOWED_TARGETS[target]
    if magic != 0xFEEDFACF or cputype != expected_cpu:
        raise RuntimeError(
            f"Mihomo Mach-O architecture mismatch for {target}: magic=0x{magic:08x} cpu=0x{cputype:08x}"
        )


def detect_host_target() -> str:
    if sys.platform != "darwin":
        raise RuntimeError("Pico native build targets macOS only")
    machine = platform.machine()
    if machine == "arm64":
        return "aarch64-apple-darwin"
    if machine == "x86_64":
        return "x86_64-apple-darwin"
    raise RuntimeError(f"Unsupported macOS host architecture: {machine}")


def main() -> int:
    args = sys.argv[1:]
    verify_only = False
    core_dir = pathlib.Path(__file__).resolve().parent.parent / "core"
    target = None

    i = 0
    while i < len(args):
        arg = args[i]
        if arg == "--verify":
            verify_only = True
        elif arg == "--core-dir":
            i += 1
            if i >= len(args):
                raise RuntimeError("--core-dir requires a path")
            core_dir = pathlib.Path(args[i]).resolve()
        elif arg.startswith("-"):
            raise RuntimeError(f"Unknown argument: {arg}")
        elif target is None:
            target = arg
        else:
            raise RuntimeError(f"Unexpected extra argument: {arg}")
        i += 1

    if not target:
        target = detect_host_target()
    if target not in ALLOWED_TARGETS:
        raise RuntimeError(
            f"Unsupported target '{target}'. Allowed macOS targets: {', '.join(sorted(ALLOWED_TARGETS))}"
        )

    manifest_path = core_dir / "core-assets.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    core_asset = manifest["targets"].get(target)
    if not core_asset:
        raise RuntimeError(f"No pinned Mihomo entry for {target} in {manifest_path}")

    cache_dir = core_dir / ".core-cache"
    binaries_dir = core_dir / "binaries"
    geo_dir = core_dir / "resources" / "geo"
    if not verify_only:
        for d in (cache_dir, binaries_dir, geo_dir):
            d.mkdir(parents=True, exist_ok=True)

    gz_bytes = fetch_asset(
        cache_dir,
        core_asset["file"],
        core_asset["sha256"],
        f"https://github.com/MetaCubeX/mihomo/releases/download/{manifest['version']}/{core_asset['file']}",
        verify_only,
    )
    exe_bytes = gzip.decompress(gz_bytes)
    verify_macho(exe_bytes, target)
    bin_path = binaries_dir / f"pico-mihomo-{target}"
    install_atomic(bin_path, exe_bytes, 0o755, verify_only)
    if verify_only:
        verify_macho(bin_path.read_bytes(), target)

    for name, asset in sorted(manifest["geo"].items()):
        geo_bytes = fetch_asset(
            cache_dir,
            asset["file"],
            asset["sha256"],
            f"https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/{manifest['geoCommit']}/{asset['file']}",
            verify_only,
        )
        install_atomic(geo_dir / name, geo_bytes, 0o644, verify_only)

    print(f"Verified Mihomo {manifest['version']} ({target}), Geo {manifest['geoDate']}")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception as exc:
        print(f"error: {exc}", file=sys.stderr)
        sys.exit(1)
