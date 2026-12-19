#!/usr/bin/env python3
import hashlib
import subprocess
import sys
import tomllib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "dist"
ASSETS = ROOT / "assets"


def validate_manifests() -> None:
    cargo = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    manifest = tomllib.loads((ROOT / "plugin.toml").read_text(encoding="utf-8"))
    cv = cargo["package"]["version"]
    mv = manifest["version"]
    if cv != mv:
        raise ValueError(f"Version mismatch: Cargo.toml={cv} vs plugin.toml={mv}")
    desc_bytes = len(manifest.get("description", "").encode("utf-8"))
    if desc_bytes > 280:
        raise ValueError(f"plugin.toml description is {desc_bytes} bytes (max 280)")
    if manifest.get("min_calico_api") != 1:
        raise ValueError(f"Expected min_calico_api = 1, got {manifest.get('min_calico_api')}")


def ensure_assets() -> list[Path]:
    asset_files = sorted(ASSETS.glob("*.png"))
    if not asset_files:
        subprocess.run([sys.executable, str(ROOT / "scripts" / "build_assets.py")], cwd=ROOT, check=True)
        asset_files = sorted(ASSETS.glob("*.png"))
    if not asset_files:
        raise FileNotFoundError(f"No PNG assets found in {ASSETS}")
    return asset_files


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
        / "calico_plugin_anki.wasm"
    )
    if not wasm.is_file():
        raise FileNotFoundError(f"Missing compiled wasm at {wasm}")
    return wasm


def package_bundle(wasm_path: Path, asset_files: list[Path]) -> Path:
    DIST.mkdir(parents=True, exist_ok=True)
    bundle = DIST / "anki.calico-plugin"
    manifest = ROOT / "plugin.toml"
    with zipfile.ZipFile(bundle, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        zf.write(manifest, "plugin.toml")
        zf.write(wasm_path, "plugin.wasm")
        for png in asset_files:
            zf.write(png, f"assets/{png.name}")
    return bundle


def main() -> None:
    offline = "--offline" in sys.argv[1:]
    validate_manifests()
    asset_files = ensure_assets()
    wasm = build_wasm(offline=offline)
    bundle = package_bundle(wasm, asset_files)
    data = bundle.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    print(f"Built {wasm.name} ({wasm.stat().st_size} bytes)")
    print(f"Packaged {bundle} ({len(data)} bytes, sha256={digest})")


if __name__ == "__main__":
    main()
