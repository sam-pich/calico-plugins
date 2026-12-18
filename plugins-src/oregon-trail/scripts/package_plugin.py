#!/usr/bin/env python3
import hashlib
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "dist"
ASSETS = ROOT / "assets"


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
        / "calico_plugin_oregon_trail.wasm"
    )
    if not wasm.is_file():
        raise FileNotFoundError(f"Missing compiled wasm at {wasm}")
    return wasm


def package_bundle(wasm_path: Path) -> Path:
    DIST.mkdir(parents=True, exist_ok=True)
    bundle = DIST / "oregon-trail.calico-plugin"
    manifest = ROOT / "plugin.toml"
    asset_files = sorted(ASSETS.glob("*.png"))
    if not asset_files:
        raise FileNotFoundError(f"No quantized PNG assets found in {ASSETS}")
    with zipfile.ZipFile(bundle, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        zf.write(manifest, "plugin.toml")
        zf.write(wasm_path, "plugin.wasm")
        for png in asset_files:
            zf.write(png, f"assets/{png.name}")
    return bundle


def main() -> None:
    offline = "--offline" in sys.argv[1:]
    wasm = build_wasm(offline=offline)
    bundle = package_bundle(wasm)
    data = bundle.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    print(f"Built {wasm.name} ({wasm.stat().st_size} bytes)")
    print(f"Packaged {bundle} ({len(data)} bytes, sha256={digest})")


if __name__ == "__main__":
    main()
