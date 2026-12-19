#!/usr/bin/env python3
"""Package calico.spotify WASM plugin into dist/spotify.calico-plugin."""
import hashlib
import re
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "dist"
ASSETS = ROOT / "assets"


def check_manifest_parity() -> None:
    cargo_text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    plugin_text = (ROOT / "plugin.toml").read_text(encoding="utf-8")

    cargo_ver = re.search(r'^version\s*=\s*"([^"]+)"', cargo_text, re.MULTILINE)
    plugin_ver = re.search(r'^version\s*=\s*"([^"]+)"', plugin_text, re.MULTILINE)
    plugin_desc = re.search(r'^description\s*=\s*"([^"]*)"', plugin_text, re.MULTILINE)
    if not cargo_ver or not plugin_ver:
        raise ValueError("Missing version in Cargo.toml or plugin.toml")
    if cargo_ver.group(1) != plugin_ver.group(1):
        raise ValueError(
            f"Version mismatch: Cargo.toml={cargo_ver.group(1)} plugin.toml={plugin_ver.group(1)}"
        )
    if plugin_desc and len(plugin_desc.group(1).encode("utf-8")) > 280:
        raise ValueError(
            f"plugin.toml description exceeds 280 bytes ({len(plugin_desc.group(1).encode('utf-8'))})"
        )


def build_wasm(offline: bool = False) -> Path:
    cmd = ["cargo", "build", "--release", "--target", "wasm32-unknown-unknown"]
    if offline:
        cmd.append("--offline")
    subprocess.run(cmd, cwd=ROOT, check=True)
    wasm = (
        ROOT
        / "target"
        / "wasm32-unknown-unknown"
        / "release"
        / "calico_plugin_spotify.wasm"
    )
    if not wasm.is_file():
        raise FileNotFoundError(f"Missing compiled wasm at {wasm}")
    return wasm


def package_bundle(wasm_path: Path) -> Path:
    DIST.mkdir(parents=True, exist_ok=True)
    bundle = DIST / "spotify.calico-plugin"
    manifest = ROOT / "plugin.toml"
    asset_files = sorted(ASSETS.glob("*.png"))
    if not asset_files:
        raise FileNotFoundError(f"No PNG assets found in {ASSETS}; run scripts/build_assets.py first")
    with zipfile.ZipFile(bundle, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        zf.write(manifest, "plugin.toml")
        zf.write(wasm_path, "plugin.wasm")
        for png in asset_files:
            zf.write(png, f"assets/{png.name}")
    return bundle


def main() -> None:
    offline = "--offline" in sys.argv[1:]
    check_manifest_parity()
    wasm = build_wasm(offline=offline)
    bundle = package_bundle(wasm)
    data = bundle.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    print(f"Built {wasm.name} ({wasm.stat().st_size} bytes)")
    print(f"Packaged {bundle} ({len(data)} bytes, sha256={digest})")


if __name__ == "__main__":
    main()
