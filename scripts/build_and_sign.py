#!/usr/bin/env python3
"""Build one or more plugins from plugins-src/, update plugins/, sign repo.json,
and cryptographically verify the catalog and every published bundle.

Usage:
  python3 scripts/build_and_sign.py                 # build all plugins-src/* (--offline) in parallel and sign
  python3 scripts/build_and_sign.py krillion        # build only krillion (--offline), keep other bundles, and sign
  python3 scripts/build_and_sign.py --changed       # build only plugins changed vs git HEAD (or --changed-since REF)
  python3 scripts/build_and_sign.py --test          # also run unit tests across selected plugins
  python3 scripts/build_and_sign.py --no-sign       # build and package into dist/ without modifying plugins/ or signing
  python3 scripts/build_and_sign.py --online        # allow cargo to fetch crates if needed
  python3 scripts/build_and_sign.py --verify-only   # verify existing repo.json + repo.json.sig + bundles
"""
from __future__ import annotations

import argparse
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor, as_completed
import hashlib
import json
import os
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


def check_manifest_versions(plugin_dir: Path) -> tuple[str, str, str]:
    cargo_data = tomllib.loads((plugin_dir / "Cargo.toml").read_text(encoding="utf-8"))
    plugin_data = tomllib.loads((plugin_dir / "plugin.toml").read_text(encoding="utf-8"))
    pkg_name = cargo_data["package"]["name"]
    cargo_ver = cargo_data["package"]["version"]
    plugin_ver = plugin_data["version"]
    if cargo_ver != plugin_ver:
        raise ValueError(
            f"{plugin_dir.name}: Cargo.toml version ({cargo_ver}) != plugin.toml version ({plugin_ver})"
        )
    profile = (
        cargo_data.get("package", {})
        .get("metadata", {})
        .get("calico", {})
        .get("release_profile", "release")
    )
    return pkg_name, plugin_ver, profile


def detect_changed_plugins(available: dict[str, Path], ref: str | None) -> list[str]:
    changed_paths: set[str] = set()
    if ref:
        proc = subprocess.run(
            ["git", "diff", "--name-only", f"{ref}...HEAD"],
            cwd=REPO_ROOT,
            capture_output=True,
            text=True,
        )
        if proc.returncode != 0:
            return sorted(available.keys())
        changed_paths.update(line.strip() for line in proc.stdout.splitlines() if line.strip())

    status_out = subprocess.check_output(
        ["git", "status", "--porcelain"],
        cwd=REPO_ROOT,
        text=True,
    )
    for line in status_out.splitlines():
        if len(line) >= 4:
            path_part = line[3:].strip()
            if " -> " in path_part:
                path_part = path_part.split(" -> ", 1)[1].strip()
            changed_paths.add(path_part)

    if not changed_paths and not ref:
        proc = subprocess.run(
            ["git", "diff", "--name-only", "HEAD~1..HEAD"],
            cwd=REPO_ROOT,
            capture_output=True,
            text=True,
        )
        if proc.returncode != 0:
            return sorted(available.keys())
        changed_paths.update(line.strip() for line in proc.stdout.splitlines() if line.strip())

    if any(p in {"plugins-src/Cargo.toml", "plugins-src/Cargo.lock"} for p in changed_paths):
        return sorted(available.keys())

    affected: set[str] = set()
    for p in changed_paths:
        parts = Path(p).parts
        if len(parts) >= 2 and parts[0] == "plugins-src" and parts[1] in available:
            affected.add(parts[1])
    return sorted(affected)


def base_target_dir() -> Path:
    env_target = os.environ.get("CARGO_TARGET_DIR")
    if env_target:
        return Path(env_target)
    return SRC_ROOT / "target"


def target_dir_for_profile(profile: str) -> Path:
    base = base_target_dir()
    if profile == "release":
        return base
    return base / f"profile-{profile}"


def run_workspace_build_group(
    profile: str,
    packages: list[str],
    offline: bool,
) -> Path:
    target_dir = target_dir_for_profile(profile)
    cmd = [
        "cargo",
        "build",
        "--profile",
        profile,
        "--target",
        "wasm32-unknown-unknown",
    ]
    if offline:
        cmd.append("--offline")
    for pkg in packages:
        cmd.extend(["-p", pkg])
    env = dict(os.environ)
    env["CARGO_TARGET_DIR"] = str(target_dir)
    subprocess.run(cmd, cwd=SRC_ROOT, env=env, check=True)
    return target_dir / "wasm32-unknown-unknown" / profile


def package_plugin(
    plugin_dir: Path,
    pkg_name: str,
    ver: str,
    wasm_path: Path,
    offline: bool,
) -> tuple[str, Path, str]:
    script = plugin_dir / "scripts" / "package_plugin.py"
    if not script.is_file():
        raise FileNotFoundError(f"Missing packager: {script}")
    cmd = [sys.executable, str(script), "--skip-build", "--wasm", str(wasm_path)]
    if offline:
        cmd.append("--offline")
    proc = subprocess.run(cmd, cwd=plugin_dir, check=True, capture_output=True, text=True)
    bundles = sorted((plugin_dir / "dist").glob("*.calico-plugin"))
    if len(bundles) != 1:
        raise RuntimeError(f"{plugin_dir.name}: expected 1 bundle in dist/, found {bundles}")
    header = f"==> Packaged {plugin_dir.name} v{ver} ({pkg_name})"
    output = "\n".join(part for part in (header, proc.stdout.strip(), proc.stderr.strip()) if part)
    return plugin_dir.name, bundles[0], output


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
    parser.add_argument("--changed", action="store_true", help="Build only plugins changed in git working tree / HEAD.")
    parser.add_argument("--changed-since", metavar="REF", help="Build only plugins changed since git REF (implies --changed).")
    parser.add_argument("--test", action="store_true", help="Run workspace unit tests for selected plugins before building.")
    parser.add_argument("--no-sign", action="store_true", help="Build and package into dist/ only (do not modify plugins/ or sign).")
    parser.add_argument("--online", action="store_true", help="Do not pass --offline to cargo / package_plugin.py.")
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

    if args.changed or args.changed_since:
        if args.plugins:
            raise SystemExit("Cannot combine explicit plugin names with --changed / --changed-since")
        selected = detect_changed_plugins(available, args.changed_since)
        if not selected:
            print("No changed plugins detected; nothing to build.")
            return 0
    else:
        selected = args.plugins if args.plugins else list(available.keys())

    unknown = [name for name in selected if name not in available]
    if unknown:
        raise SystemExit(f"Unknown plugin(s): {', '.join(unknown)} (available: {', '.join(available)})")

    metadata: dict[str, tuple[str, str, str]] = {}
    profile_groups: dict[str, list[str]] = defaultdict(list)
    for name in selected:
        pkg_name, ver, profile = check_manifest_versions(available[name])
        metadata[name] = (pkg_name, ver, profile)
        profile_groups[profile].append(pkg_name)

    offline = not args.online
    all_selected = set(selected) == set(available.keys())
    packages = [metadata[name][0] for name in selected]

    if args.test:
        print(f"==> Testing {len(selected)} plugin(s) ({'offline' if offline else 'online'})")
        cmd = ["cargo", "test"]
        if offline:
            cmd.append("--offline")
        if all_selected:
            cmd.append("--workspace")
        else:
            for pkg in packages:
                cmd.extend(["-p", pkg])
        subprocess.run(cmd, cwd=SRC_ROOT, check=True)

    print(
        f"==> Building {len(selected)} plugin(s) in unified workspace "
        f"({', '.join(selected)}; {'offline' if offline else 'online'})"
    )
    wasm_dirs: dict[str, Path] = {}
    if len(profile_groups) == 1:
        profile, group_pkgs = next(iter(profile_groups.items()))
        wasm_dirs[profile] = run_workspace_build_group(profile, group_pkgs, offline)
    else:
        with ThreadPoolExecutor(max_workers=len(profile_groups)) as pool:
            futures = {
                pool.submit(run_workspace_build_group, profile, group_pkgs, offline): profile
                for profile, group_pkgs in profile_groups.items()
            }
            for fut in as_completed(futures):
                profile = futures[fut]
                wasm_dirs[profile] = fut.result()

    results: dict[str, tuple[Path, str]] = {}
    max_workers = max(1, min(len(selected), os.cpu_count() or 4))
    with ThreadPoolExecutor(max_workers=max_workers) as pool:
        futures = {}
        for name in selected:
            pkg_name, ver, profile = metadata[name]
            wasm_path = wasm_dirs[profile] / f"{pkg_name.replace('-', '_')}.wasm"
            fut = pool.submit(package_plugin, available[name], pkg_name, ver, wasm_path, offline)
            futures[fut] = name
        for fut in as_completed(futures):
            name, bundle, output = fut.result()
            results[name] = (bundle, output)

    if not args.no_sign:
        PLUGINS_DIR.mkdir(parents=True, exist_ok=True)

    for name in selected:
        bundle, output = results[name]
        print(output)
        if not args.no_sign:
            dest = PLUGINS_DIR / bundle.name
            shutil.copy2(bundle, dest)
            print(f"    -> copied {bundle.name} to plugins/")

    if args.no_sign:
        print(f"Built and packaged {len(selected)} plugin(s) (--no-sign; plugins/ and repo.json untouched).")
        return 0

    subprocess.run([sys.executable, str(SIGN_SCRIPT)], cwd=REPO_ROOT, check=True)
    verify_catalog()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
