#!/usr/bin/env python3
"""Build one or more plugins from plugins-src/, update plugins/, sign repo.json,
and cryptographically verify the catalog and every published bundle.

Usage:
  python3 scripts/build_and_sign.py                 # build all plugins-src/* (--offline) and sign
  python3 scripts/build_and_sign.py krillion        # build only krillion (--offline), keep other bundles, and sign
  python3 scripts/build_and_sign.py --online        # allow cargo to fetch crates if needed
  python3 scripts/build_and_sign.py --verify-only   # verify existing repo.json + repo.json.sig + bundles
"""
from __future__ import annotations

import argparse
import hashlib
import json
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey

REPO_ROOT = Path(__file__).resolve().parent.parent
SRC_ROOT = REPO_ROOT / "plugins-src"
PLUGINS_DIR = REPO_ROOT / "plugins"
SIGN_SCRIPT = Path(__file__).resolve().parent / "sign_catalog.py"


def check_manifest_versions(plugin_dir: Path) -> str:
    cargo_data = tomllib.loads((plugin_dir / "Cargo.toml").read_text(encoding="utf-8"))
    plugin_data = tomllib.loads((plugin_dir / "plugin.toml").read_text(encoding="utf-8"))
    cargo_ver = cargo_data["package"]["version"]
    plugin_ver = plugin_data["version"]
    if cargo_ver != plugin_ver:
        raise ValueError(
            f"{plugin_dir.name}: Cargo.toml version ({cargo_ver}) != plugin.toml version ({plugin_ver})"
        )
    return plugin_ver


def build_plugin(plugin_dir: Path, offline: bool) -> Path:
    ver = check_manifest_versions(plugin_dir)
    script = plugin_dir / "scripts" / "package_plugin.py"
    if not script.is_file():
        raise FileNotFoundError(f"Missing packager: {script}")
    cmd = [sys.executable, str(script)]
    if offline:
        cmd.append("--offline")
    print(f"==> Building {plugin_dir.name} v{ver} ({'offline' if offline else 'online'})")
    subprocess.run(cmd, cwd=plugin_dir, check=True)
    bundles = sorted((plugin_dir / "dist").glob("*.calico-plugin"))
    if len(bundles) != 1:
        raise RuntimeError(f"{plugin_dir.name}: expected 1 bundle in dist/, found {bundles}")
    return bundles[0]


def verify_catalog() -> None:
    repo_json_path = REPO_ROOT / "repo.json"
    repo_sig_path = REPO_ROOT / "repo.json.sig"
    raw = repo_json_path.read_bytes()
    sig_hex = repo_sig_path.read_text(encoding="ascii").strip()
    feed = json.loads(raw.decode("utf-8"))
    pub = Ed25519PublicKey.from_public_bytes(bytes.fromhex(feed["public_key_hex"]))
    pub.verify(bytes.fromhex(sig_hex), raw)

    entries = feed.get("plugins", [])
    if not entries:
        raise RuntimeError("repo.json contains no plugins")

    for entry in entries:
        bundle_name = Path(entry["download_url"]).name
        bundle_path = PLUGINS_DIR / bundle_name
        if not bundle_path.is_file():
            raise FileNotFoundError(f"Missing bundle listed in repo.json: {bundle_path}")
        data = bundle_path.read_bytes()
        digest = hashlib.sha256(data).hexdigest()
        if len(data) != entry["size_bytes"]:
            raise RuntimeError(f"{bundle_name}: size mismatch ({len(data)} != {entry['size_bytes']})")
        if digest != entry["sha256"]:
            raise RuntimeError(f"{bundle_name}: sha256 mismatch ({digest} != {entry['sha256']})")
        pub.verify(bytes.fromhex(entry["signature_hex"]), data)
        print(f"  [OK] {entry['id']} v{entry['version']} ({len(data):,} B, sha256={digest[:12]}...)")

    print(f"Verified repo.json.sig and {len(entries)} bundle(s) against pubkey {feed['public_key_hex'][:12]}...")


def main() -> int:
    parser = argparse.ArgumentParser(description="Build, copy, sign, and verify Calico official plugins.")
    parser.add_argument("plugins", nargs="*", help="Plugin directory names under plugins-src/ (default: all).")
    parser.add_argument("--online", action="store_true", help="Do not pass --offline to package_plugin.py.")
    parser.add_argument("--verify-only", action="store_true", help="Skip building/signing and verify existing catalog.")
    args = parser.parse_args()

    if args.verify_only:
        verify_catalog()
        return 0

    available = {
        p.name: p
        for p in sorted(SRC_ROOT.iterdir())
        if p.is_dir() and (p / "plugin.toml").is_file()
    }
    if not available:
        raise SystemExit(f"No plugins found in {SRC_ROOT}")

    selected = args.plugins if args.plugins else list(available.keys())
    unknown = [name for name in selected if name not in available]
    if unknown:
        raise SystemExit(f"Unknown plugin(s): {', '.join(unknown)} (available: {', '.join(available)})")

    PLUGINS_DIR.mkdir(parents=True, exist_ok=True)
    offline = not args.online
    for name in selected:
        bundle = build_plugin(available[name], offline=offline)
        dest = PLUGINS_DIR / bundle.name
        shutil.copy2(bundle, dest)
        print(f"    -> copied {bundle.name} to plugins/")

    subprocess.run([sys.executable, str(SIGN_SCRIPT)], cwd=REPO_ROOT, check=True)
    verify_catalog()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
