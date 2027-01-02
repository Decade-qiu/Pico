#!/usr/bin/env python3
"""Negative verification tests for core-assets verification.

Copies trusted assets into a temporary directory and verifies that wrong
architecture, corrupted Geo, digest mismatch, and symlinks are all rejected.
Never modifies trusted source files.
"""

import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent
FETCH = REPO_ROOT / "scripts" / "fetch-mihomo.py"
CORE = REPO_ROOT / "core"


def run_verify(core_dir: pathlib.Path, target: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, str(FETCH), target, "--verify", "--core-dir", str(core_dir)],
        capture_output=True,
        text=True,
    )


def make_copy(tmp: pathlib.Path) -> pathlib.Path:
    dst = tmp / "core"
    (dst / ".core-cache").mkdir(parents=True)
    (dst / "binaries").mkdir(parents=True)
    (dst / "resources" / "geo").mkdir(parents=True)
    shutil.copy2(CORE / "core-assets.json", dst / "core-assets.json")
    for name in os.listdir(CORE / ".core-cache"):
        shutil.copy2(CORE / ".core-cache" / name, dst / ".core-cache" / name)
    for name in os.listdir(CORE / "binaries"):
        shutil.copy2(CORE / "binaries" / name, dst / "binaries" / name)
    for name in os.listdir(CORE / "resources" / "geo"):
        shutil.copy2(CORE / "resources" / "geo" / name, dst / "resources" / "geo" / name)
    return dst


def main() -> int:
    # 1. Wrong architecture binary installed under arm64 path -> must fail
    with tempfile.TemporaryDirectory() as td:
        c = make_copy(pathlib.Path(td))
        assert run_verify(c, "aarch64-apple-darwin").returncode == 0
        shutil.copy2(
            c / "binaries" / "pico-mihomo-x86_64-apple-darwin",
            c / "binaries" / "pico-mihomo-aarch64-apple-darwin",
        )
        res = run_verify(c, "aarch64-apple-darwin")
        assert res.returncode != 0, "wrong arch binary should have failed verification"

    # 2. Corrupted Geo file -> must fail
    with tempfile.TemporaryDirectory() as td:
        c = make_copy(pathlib.Path(td))
        geo = c / "resources" / "geo" / "Country.mmdb"
        geo.write_bytes(b"corrupted-geo-bytes")
        res = run_verify(c, "aarch64-apple-darwin")
        assert res.returncode != 0, "corrupted geo file should have failed verification"

    # 3. Symlink substituted for binary -> must fail
    with tempfile.TemporaryDirectory() as td:
        c = make_copy(pathlib.Path(td))
        arm_bin = c / "binaries" / "pico-mihomo-aarch64-apple-darwin"
        backup = c / "binaries" / "real-bin"
        arm_bin.rename(backup)
        arm_bin.symlink_to(backup)
        res = run_verify(c, "aarch64-apple-darwin")
        assert res.returncode != 0, "symlink binary should have failed verification"

    # 4. Digest mismatch in cached archive -> must fail
    with tempfile.TemporaryDirectory() as td:
        c = make_copy(pathlib.Path(td))
        gz = c / ".core-cache" / "mihomo-darwin-arm64-v1.19.36.gz"
        gz.write_bytes(b"not-a-valid-gz")
        res = run_verify(c, "aarch64-apple-darwin")
        assert res.returncode != 0, "corrupted cache digest should have failed verification"

    # 5. Non-macOS target rejected
    with tempfile.TemporaryDirectory() as td:
        c = make_copy(pathlib.Path(td))
        res = run_verify(c, "x86_64-unknown-linux-gnu")
        assert res.returncode != 0, "non-macOS target must be rejected"

    print("All 5 negative asset verification cases passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
