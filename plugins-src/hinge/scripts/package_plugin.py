#!/usr/bin/env python3
"""Package calico.hinge WASM plugin into dist/hinge.calico-plugin."""
from __future__ import annotations

import hashlib
import os
import struct
import subprocess
import sys
import tomllib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "dist"
ASSETS = ROOT / "assets"

MAX_ARCHIVE_ENTRIES = 64
MAX_MANIFEST_BYTES = 64 * 1024
MAX_WASM_BYTES = 4 * 1024 * 1024
MAX_ASSET_BYTES = 512 * 1024
MAX_PLUGIN_ARCHIVE_BYTES = 8 * 1024 * 1024
MAX_DESCRIPTION_BYTES = 280

EXPECTED_ASSETS: dict[str, tuple[int, int]] = {
    "hinge_mark.png": (160, 160),
    "photo_placeholder.png": (520, 520),
}



def resolve_wasm_path(wasm_filename: str) -> Path:
    env_target = os.environ.get("CARGO_TARGET_DIR")
    if env_target:
        target_dir = Path(env_target)
    elif (ROOT.parent / "Cargo.toml").is_file():
        target_dir = ROOT.parent / "target"
    else:
        target_dir = ROOT / "target"
    return target_dir / "wasm32-unknown-unknown" / "release" / wasm_filename

def check_manifest_parity() -> dict:
    cargo_path = ROOT / "Cargo.toml"
    plugin_path = ROOT / "plugin.toml"
    if not cargo_path.is_file():
        raise FileNotFoundError(f"Missing {cargo_path}")
    if not plugin_path.is_file():
        raise FileNotFoundError(f"Missing {plugin_path}")

    cargo_data = tomllib.loads(cargo_path.read_text(encoding="utf-8"))
    plugin_raw = plugin_path.read_bytes()
    if len(plugin_raw) > MAX_MANIFEST_BYTES:
        raise ValueError(
            f"plugin.toml exceeds {MAX_MANIFEST_BYTES} bytes ({len(plugin_raw)})"
        )
    plugin_data = tomllib.loads(plugin_raw.decode("utf-8"))

    cargo_ver = cargo_data.get("package", {}).get("version")
    plugin_ver = plugin_data.get("version")
    if not cargo_ver or not plugin_ver:
        raise ValueError("Missing version in Cargo.toml or plugin.toml")
    if cargo_ver != plugin_ver:
        raise ValueError(
            f"Version mismatch: Cargo.toml={cargo_ver} plugin.toml={plugin_ver}"
        )

    desc = plugin_data.get("description", "")
    desc_bytes = len(desc.encode("utf-8"))
    if desc_bytes > MAX_DESCRIPTION_BYTES:
        raise ValueError(
            f"plugin.toml description exceeds {MAX_DESCRIPTION_BYTES} bytes ({desc_bytes})"
        )

    plugin_id = plugin_data.get("id", "")
    if plugin_id != "calico.hinge":
        raise ValueError(f"Unexpected plugin id in plugin.toml: {plugin_id!r}")

    entry_wasm = plugin_data.get("entry_wasm", "")
    if entry_wasm != "plugin.wasm":
        raise ValueError(f"Unexpected entry_wasm in plugin.toml: {entry_wasm!r}")

    return plugin_data


def build_wasm(offline: bool = False, skip_build: bool = False, wasm_override: Path | None = None) -> Path:
    if not skip_build:
        cmd = ["cargo", "build", "--release", "--target", "wasm32-unknown-unknown"]
        if offline:
            cmd.append("--offline")
        subprocess.run(cmd, cwd=ROOT, check=True)
    wasm = wasm_override if wasm_override is not None else resolve_wasm_path("calico_plugin_hinge.wasm")
    if not wasm.is_file():
        raise FileNotFoundError(f"Missing compiled wasm at {wasm}")
    wasm_bytes = wasm.read_bytes()
    if len(wasm_bytes) < 8 or wasm_bytes[:4] != b"\x00asm":
        raise ValueError(f"{wasm} is not a valid WebAssembly binary")
    if len(wasm_bytes) > MAX_WASM_BYTES:
        raise ValueError(
            f"Compiled wasm exceeds {MAX_WASM_BYTES} bytes ({len(wasm_bytes)})"
        )
    return wasm


def read_png_dimensions(png_path: Path) -> tuple[int, int]:
    data = png_path.read_bytes()
    if len(data) < 24 or data[:8] != b"\x89PNG\r\n\x1a\n" or data[12:16] != b"IHDR":
        raise ValueError(f"{png_path} is not a valid PNG file")
    width, height = struct.unpack(">II", data[16:24])
    return width, height


def collect_and_verify_assets() -> list[Path]:
    asset_files = sorted(ASSETS.glob("*.png"))
    if not asset_files:
        raise FileNotFoundError(
            f"No PNG assets found in {ASSETS}; run scripts/build_assets.py first"
        )

    found_names = {p.name for p in asset_files}
    missing = sorted(set(EXPECTED_ASSETS) - found_names)
    if missing:
        raise FileNotFoundError(
            f"Missing required assets in {ASSETS}: {', '.join(missing)}; run scripts/build_assets.py"
        )

    for png in asset_files:
        size = png.stat().st_size
        if size == 0 or size > MAX_ASSET_BYTES:
            raise ValueError(
                f"Asset {png.name} size {size} bytes outside 1..={MAX_ASSET_BYTES}"
            )
        w, h = read_png_dimensions(png)
        if png.name in EXPECTED_ASSETS:
            exp_w, exp_h = EXPECTED_ASSETS[png.name]
            if (w, h) != (exp_w, exp_h):
                raise ValueError(
                    f"Asset {png.name} dimensions {w}x{h} != expected {exp_w}x{exp_h}"
                )

    return asset_files


def package_bundle(wasm_path: Path, asset_files: list[Path]) -> Path:
    DIST.mkdir(parents=True, exist_ok=True)
    for stale in DIST.glob("*.calico-plugin"):
        if stale.name != "hinge.calico-plugin":
            stale.unlink()

    bundle = DIST / "hinge.calico-plugin"
    manifest = ROOT / "plugin.toml"

    with zipfile.ZipFile(
        bundle, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9
    ) as zf:
        zf.write(manifest, "plugin.toml")
        zf.write(wasm_path, "plugin.wasm")
        for png in asset_files:
            zf.write(png, f"assets/{png.name}")

    verify_bundle(bundle)
    return bundle


def verify_bundle(bundle: Path) -> None:
    bundle_size = bundle.stat().st_size
    if bundle_size == 0 or bundle_size > MAX_PLUGIN_ARCHIVE_BYTES:
        raise ValueError(
            f"Archive size {bundle_size} bytes outside 1..={MAX_PLUGIN_ARCHIVE_BYTES}"
        )

    with zipfile.ZipFile(bundle, "r") as zf:
        infos = zf.infolist()
        if not infos or len(infos) > MAX_ARCHIVE_ENTRIES:
            raise ValueError(
                f"Archive entry count {len(infos)} outside 1..={MAX_ARCHIVE_ENTRIES}"
            )
        names = [info.filename for info in infos]
        if "plugin.toml" not in names or "plugin.wasm" not in names:
            raise ValueError("Archive missing plugin.toml or plugin.wasm")

        for info in infos:
            name = info.filename
            if name.startswith("assets_raw/") or ".." in name or name.startswith("/"):
                raise ValueError(f"Disallowed archive entry: {name}")
            if name == "plugin.toml" and info.file_size > MAX_MANIFEST_BYTES:
                raise ValueError(f"plugin.toml exceeds {MAX_MANIFEST_BYTES} bytes")
            elif name == "plugin.wasm" and info.file_size > MAX_WASM_BYTES:
                raise ValueError(f"plugin.wasm exceeds {MAX_WASM_BYTES} bytes")
            elif name.startswith("assets/") and info.file_size > MAX_ASSET_BYTES:
                raise ValueError(f"{name} exceeds {MAX_ASSET_BYTES} bytes")


def main() -> None:
    argv = sys.argv[1:]
    offline = "--offline" in argv
    skip_build = "--skip-build" in argv
    wasm_override = None
    if "--wasm" in argv:
        idx = argv.index("--wasm")
        if idx + 1 >= len(argv):
            raise SystemExit("Missing path after --wasm")
        wasm_override = Path(argv[idx + 1])
    manifest = check_manifest_parity()
    asset_files = collect_and_verify_assets()
    wasm = build_wasm(offline=offline, skip_build=skip_build, wasm_override=wasm_override)
    bundle = package_bundle(wasm, asset_files)

    data = bundle.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    asset_total = sum(p.stat().st_size for p in asset_files)
    print(f"Manifest {manifest['id']} v{manifest['version']} verified")
    print(f"Built {wasm.name} ({wasm.stat().st_size:,} bytes)")
    print(f"Bundled {len(asset_files)} PNG assets ({asset_total:,} bytes raw)")
    print(f"Packaged {bundle} ({len(data):,} bytes, sha256={digest})")


if __name__ == "__main__":
    main()
