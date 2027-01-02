#!/usr/bin/env python3
"""Strict verification of an assembled Pico.app bundle (layout, arch parity, embedded pico-tun
identity/CDHash/SHA-256/bytes, Geo SHA-256, plist, codesign).
Also supports --run-negative to execute all 6 negative bundle integrity cases on a temporary copy."""
from __future__ import annotations

import argparse
import hashlib
import json
import plistlib
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
ASSETS_JSON = REPO_ROOT / "core" / "core-assets.json"
IDENTITY_RE = re.compile(
    rb"PICO_BUILD_IDENTITY_V1\|core=([0-9a-f]{64})\|helper_cdhash=([0-9a-f]{40})\|helper_sha256=([0-9a-f]{64})\|END"
)


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def macho_executable_digest(path: Path) -> str:
    """Matches core/pico-core/src/core_manager/digest.rs::executable (ignores only Mach-O code signature)."""
    raw = path.read_bytes()
    if len(raw) < 64 * 1024:
        raise RuntimeError(f"Mach-O executable unexpectedly small: {path}")
    buf = bytearray(raw[: 64 * 1024])
    length = len(raw)

    def u32_at(b: bytearray, i: int) -> int:
        return int.from_bytes(b[i : i + 4], "little")

    if u32_at(buf, 0) == 0xFEEDFACF:
        pos = 32
        commands = u32_at(buf, 16)
        command_bytes = u32_at(buf, 20)
        for i in range(commands):
            if pos + 72 > len(buf):
                raise RuntimeError(f"Invalid Mach-O load commands in {path}")
            size = u32_at(buf, pos + 4)
            if size < 8 or pos + size > len(buf):
                raise RuntimeError(f"Invalid Mach-O load command size in {path}")
            cmd = u32_at(buf, pos)
            if cmd == 0x19 and bytes(buf[pos + 8 : pos + 19]) == b"__LINKEDIT\x00":
                buf[pos + 32 : pos + 40] = b"\x00" * 8
                buf[pos + 48 : pos + 56] = b"\x00" * 8
            elif cmd == 0x1D:
                start = u32_at(buf, pos + 8)
                sig_len = u32_at(buf, pos + 12)
                if start + sig_len != length or start < len(buf):
                    raise RuntimeError(f"Invalid LC_CODE_SIGNATURE bounds in {path}")
                length = start
                if size != 16 or i + 1 != commands or pos + size != 32 + command_bytes:
                    raise RuntimeError(f"Unexpected LC_CODE_SIGNATURE layout in {path}")
                buf[16:20] = i.to_bytes(4, "little")
                buf[20:24] = (command_bytes - size).to_bytes(4, "little")
                buf[pos : pos + size] = b"\x00" * size
            pos += size

    h = hashlib.sha256()
    h.update(buf)
    h.update(raw[len(buf) : length])
    return h.hexdigest()


def macho_arch(path: Path) -> str:
    out = subprocess.check_output(["lipo", "-info", str(path)], text=True).strip()
    return out


def extract_embedded_identity(pico_bytes: bytes) -> tuple[str, str, str]:
    matches = IDENTITY_RE.findall(pico_bytes)
    if not matches:
        raise RuntimeError("Missing PICO_BUILD_IDENTITY_V1 banner inside Contents/MacOS/Pico")
    unique = set(matches)
    if len(unique) != 1:
        raise RuntimeError(f"Conflicting PICO_BUILD_IDENTITY_V1 banners in Pico binary: {len(unique)}")
    core_hash, helper_cdhash, helper_sha256 = next(iter(unique))
    return (
        core_hash.decode("ascii"),
        helper_cdhash.decode("ascii"),
        helper_sha256.decode("ascii"),
    )


def resolve_helper_in_build_dir(build_dir: Path, expected_sha256: str) -> Path:
    if not build_dir.is_dir():
        raise RuntimeError(f"Helper build directory does not exist: {build_dir}")
    candidates = [p for p in build_dir.rglob("pico-tun") if p.is_file() and not p.is_symlink()]
    matched = [p for p in candidates if sha256_file(p) == expected_sha256]
    if not matched:
        raise RuntimeError(
            f"No pico-tun matching embedded helper_sha256={expected_sha256} found under {build_dir} "
            f"(checked {len(candidates)} candidate(s))"
        )
    # All matching paths have identical bytes; pick the most recently modified copy.
    matched.sort(key=lambda p: p.stat().st_mtime, reverse=True)
    return matched[0]


def verify_embedded_helper(
    helper: Path,
    expected_arch: str,
    expected_cdhash: str,
    expected_sha256: str,
    pico_bytes: bytes,
) -> None:
    if not helper.is_file() or helper.is_symlink():
        raise RuntimeError(f"Invalid helper binary path: {helper}")
    helper_arch = macho_arch(helper)
    if "Non-fat file" not in helper_arch or not helper_arch.endswith(f"architecture: {expected_arch}"):
        raise RuntimeError(f"pico-tun architecture mismatch: {helper_arch} (expected single-arch {expected_arch})")

    rc_verify = subprocess.run(
        ["codesign", "--verify", "--strict", str(helper)],
        capture_output=True,
        text=True,
    )
    if rc_verify.returncode != 0:
        raise RuntimeError(f"pico-tun codesign verify failed: {rc_verify.stderr.strip()}")

    rc_info = subprocess.run(
        ["codesign", "-dv", "--verbose=3", str(helper)],
        capture_output=True,
        text=True,
    )
    if rc_info.returncode != 0:
        raise RuntimeError(f"pico-tun codesign inspect failed: {rc_info.stderr.strip()}")
    info = rc_info.stderr

    ident = next((line.split("=", 1)[1].strip() for line in info.splitlines() if line.startswith("Identifier=")), None)
    if ident != "com.qzj.pico.tun":
        raise RuntimeError(f"pico-tun Identifier mismatch: got {ident!r}, expected 'com.qzj.pico.tun'")

    cdhash = next((line.split("=", 1)[1].strip() for line in info.splitlines() if line.startswith("CDHash=")), None)
    if cdhash != expected_cdhash:
        raise RuntimeError(f"pico-tun CDHash mismatch: got {cdhash!r}, expected {expected_cdhash!r}")

    helper_bytes = helper.read_bytes()
    actual_sha = hashlib.sha256(helper_bytes).hexdigest()
    if actual_sha != expected_sha256:
        raise RuntimeError(f"pico-tun SHA-256 mismatch: got {actual_sha}, expected {expected_sha256}")

    if helper_bytes not in pico_bytes:
        raise RuntimeError("Signed pico-tun helper bytes are NOT embedded verbatim inside Contents/MacOS/Pico")


def verify_bundle(
    app: Path,
    target: str,
    helper: Path | None,
    helper_build_dir: Path | None,
    expected_bundle_id: str | None,
) -> Path | None:
    expected_arch = "arm64" if target == "aarch64-apple-darwin" else "x86_64"
    manifest = json.loads(ASSETS_JSON.read_text(encoding="utf-8"))

    contents = app / "Contents"
    macos_dir = contents / "MacOS"
    res_dir = contents / "Resources"
    geo_dir = res_dir / "geo"
    pico_bin = macos_dir / "Pico"
    mihomo_bin = macos_dir / "pico-mihomo"
    info_plist = contents / "Info.plist"
    launch_plist = contents / "Library" / "LaunchAgents" / "com.qzj.pico.launcher.plist"

    for p in [app, contents, macos_dir, res_dir, geo_dir, pico_bin, mihomo_bin, info_plist, launch_plist]:
        if not p.exists():
            raise RuntimeError(f"Missing required bundle item: {p}")
        if p.is_symlink():
            raise RuntimeError(f"Symlink disallowed in bundle: {p}")

    # Single-layer geo check (no nested geo/geo)
    if (geo_dir / "geo").exists():
        raise RuntimeError("Invalid nested Resources/geo/geo directory detected")

    # Verify Info.plist fields
    info = plistlib.loads(info_plist.read_bytes())
    if info.get("LSMinimumSystemVersion") != "14.4":
        raise RuntimeError(f"Unexpected LSMinimumSystemVersion: {info.get('LSMinimumSystemVersion')}")
    if expected_bundle_id and info.get("CFBundleIdentifier") != expected_bundle_id:
        raise RuntimeError(
            f"Bundle ID mismatch: got {info.get('CFBundleIdentifier')}, expected {expected_bundle_id}"
        )

    # Verify LaunchAgent plist
    agent = plistlib.loads(launch_plist.read_bytes())
    if agent.get("BundleProgram") != "Contents/MacOS/Pico":
        raise RuntimeError(f"Unexpected LaunchAgent BundleProgram: {agent.get('BundleProgram')}")
    prog_args = agent.get("ProgramArguments") or []
    if "--silent" not in prog_args:
        raise RuntimeError("LaunchAgent plist must include --silent")
    if agent.get("RunAtLoad") is not True or agent.get("KeepAlive") is not False:
        raise RuntimeError("LaunchAgent must set RunAtLoad=true and KeepAlive=false")

    # Verify LICENSE and THIRD_PARTY_NOTICES.md
    for notice in ["LICENSE", "THIRD_PARTY_NOTICES.md", "icon.icns"]:
        if not (res_dir / notice).is_file():
            raise RuntimeError(f"Missing resource file: {notice}")

    # Verify Mach-O architecture parity (strictly single-arch non-fat!)
    for label, binary in [("Pico", pico_bin), ("pico-mihomo", mihomo_bin)]:
        arch_info = macho_arch(binary)
        if "Non-fat file" not in arch_info or not arch_info.endswith(f"architecture: {expected_arch}"):
            raise RuntimeError(f"{label} architecture mismatch: {arch_info} (expected single-arch {expected_arch})")

    # Verify build-time embedded identity banner & exact embedded pico-tun helper
    pico_bytes = pico_bin.read_bytes()
    embedded_core_hash, embedded_helper_cdhash, embedded_helper_sha256 = extract_embedded_identity(pico_bytes)

    actual_core_hash = macho_executable_digest(mihomo_bin)
    if embedded_core_hash != actual_core_hash:
        raise RuntimeError(
            f"Embedded core hash mismatch: Pico has {embedded_core_hash}, "
            f"bundled pico-mihomo has {actual_core_hash}"
        )

    resolved_helper = helper
    if resolved_helper is None and helper_build_dir is not None:
        resolved_helper = resolve_helper_in_build_dir(helper_build_dir, embedded_helper_sha256)
    if resolved_helper is not None:
        verify_embedded_helper(
            resolved_helper,
            expected_arch=expected_arch,
            expected_cdhash=embedded_helper_cdhash,
            expected_sha256=embedded_helper_sha256,
            pico_bytes=pico_bytes,
        )

    # Verify Geo SHA-256 hashes (single layer)
    for gname, gmeta in manifest["geo"].items():
        gpath = geo_dir / gname
        if not gpath.is_file() or gpath.is_symlink():
            raise RuntimeError(f"Missing or symlinked Geo file: {gpath}")
        actual_hash = sha256_file(gpath)
        if actual_hash != gmeta["sha256"]:
            raise RuntimeError(f"Geo hash mismatch for {gname}: got {actual_hash}, expected {gmeta['sha256']}")

    if not (mihomo_bin.stat().st_mode & 0o111):
        raise RuntimeError("pico-mihomo is not executable")

    # Verify deep strict codesign
    rc = subprocess.run(
        ["codesign", "--verify", "--deep", "--strict", str(app)],
        capture_output=True,
        text=True,
    )
    if rc.returncode != 0:
        raise RuntimeError(f"codesign verification failed: {rc.stderr.strip()}")

    return resolved_helper


def run_negative_suite(app: Path, target: str, helper: Path | None) -> None:
    other_target = "x86_64-apple-darwin" if target == "aarch64-apple-darwin" else "aarch64-apple-darwin"
    other_mihomo = REPO_ROOT / "core" / "binaries" / f"pico-mihomo-{other_target}"

    cases = [
        "misplaced_mihomo",
        "arch_mismatch_mihomo",
        "missing_geo",
        "corrupted_geo",
        "broken_signature",
        "same_arch_substituted_helper",
    ]
    for case in cases:
        with tempfile.TemporaryDirectory(prefix=f"pico-neg-{case}-") as tmp:
            copy_app = Path(tmp) / "Pico.app"
            shutil.copytree(app, copy_app, symlinks=True)
            case_helper = helper
            if case == "misplaced_mihomo":
                shutil.move(
                    copy_app / "Contents/MacOS/pico-mihomo",
                    copy_app / "Contents/Resources/pico-mihomo",
                )
            elif case == "arch_mismatch_mihomo":
                if not other_mihomo.exists():
                    raise RuntimeError(f"Missing opposite-arch binary for negative test: {other_mihomo}")
                shutil.copy2(other_mihomo, copy_app / "Contents/MacOS/pico-mihomo")
                subprocess.run(
                    ["codesign", "--force", "--sign", "-", "--timestamp=none", str(copy_app / "Contents/MacOS/pico-mihomo")],
                    check=True,
                    capture_output=True,
                )
                subprocess.run(
                    ["codesign", "--force", "--sign", "-", "--timestamp=none", str(copy_app)],
                    check=True,
                    capture_output=True,
                )
            elif case == "missing_geo":
                (copy_app / "Contents/Resources/geo/geoip.dat").unlink()
            elif case == "corrupted_geo":
                p = copy_app / "Contents/Resources/geo/geosite.dat"
                data = bytearray(p.read_bytes())
                data[0] ^= 0xFF
                p.write_bytes(bytes(data))
            elif case == "broken_signature":
                p = copy_app / "Contents/Info.plist"
                p.write_bytes(p.read_bytes() + b"\n<!-- tampered -->\n")
            elif case == "same_arch_substituted_helper":
                # Same-arch signed binary that is NOT the embedded com.qzj.pico.tun helper MUST fail!
                case_helper = copy_app / "Contents/MacOS/pico-mihomo"

            try:
                verify_bundle(copy_app, target, case_helper, None, None)
            except RuntimeError as exc:
                print(f"PASS negative [{case}]: rejected -> {exc}")
            else:
                raise SystemExit(f"FAIL negative [{case}]: bundle verifier unexpectedly succeeded!")


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--app", required=True, type=Path)
    parser.add_argument("--target", required=True)
    parser.add_argument("--helper", type=Path, default=None)
    parser.add_argument("--helper-build-dir", type=Path, default=None)
    parser.add_argument("--expected-bundle-id", default=None)
    parser.add_argument("--run-negative", action="store_true")
    args = parser.parse_args()

    resolved_helper = verify_bundle(
        args.app,
        args.target,
        args.helper,
        args.helper_build_dir,
        args.expected_bundle_id,
    )
    print(f"PASS bundle verify: {args.app} ({args.target})")

    if args.run_negative:
        run_negative_suite(args.app, args.target, resolved_helper)


if __name__ == "__main__":
    main()
