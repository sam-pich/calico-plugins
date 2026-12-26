#!/usr/bin/env python3
import hashlib
import os
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "dist"



def resolve_wasm_path(wasm_filename: str) -> Path:
    env_target = os.environ.get("CARGO_TARGET_DIR")
    if env_target:
        target_dir = Path(env_target)
    elif (ROOT.parent / "Cargo.toml").is_file():
        target_dir = ROOT.parent / "target"
    else:
        target_dir = ROOT / "target"
    return target_dir / "wasm32-unknown-unknown" / "release-small" / wasm_filename

def build_wasm(offline: bool = False, skip_build: bool = False, wasm_override: Path | None = None) -> Path:
    if not skip_build:
        cmd = ["cargo", "build", "--profile", "release-small", "--target", "wasm32-unknown-unknown"]
        if offline:
            cmd.append("--offline")
        subprocess.run(cmd, cwd=ROOT, check=True)
    wasm = wasm_override if wasm_override is not None else resolve_wasm_path("calico_plugin_open_books.wasm")
    if not wasm.is_file():
        raise FileNotFoundError(f"Missing compiled wasm at {wasm}")
    return wasm


def package_bundle(wasm_path: Path) -> Path:
    DIST.mkdir(parents=True, exist_ok=True)
    bundle = DIST / "open-books.calico-plugin"
    manifest = ROOT / "plugin.toml"
    with zipfile.ZipFile(bundle, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        zf.write(manifest, "plugin.toml")
        zf.write(wasm_path, "plugin.wasm")
    return bundle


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
    wasm = build_wasm(offline=offline, skip_build=skip_build, wasm_override=wasm_override)
    bundle = package_bundle(wasm)
    data = bundle.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    print(f"Built {wasm.name} ({wasm.stat().st_size} bytes)")
    print(f"Packaged {bundle} ({len(data)} bytes, sha256={digest})")


if __name__ == "__main__":
    main()
