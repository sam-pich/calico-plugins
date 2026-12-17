#!/usr/bin/env python3
import hashlib
import json
import os
import stat
import time
import tomllib
import zipfile
from pathlib import Path

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

REPO_ROOT = Path(__file__).resolve().parent.parent
PLUGINS_DIR = REPO_ROOT / "plugins"
KEY_PATH = Path.home() / ".config" / "calico" / "official-plugin-repo.key"

REPO_NAME = "Calico Official (GitHub)"
RAW_BASE = "https://raw.githubusercontent.com/sam-pich/calico-plugins/main"
REPO_URL = f"{RAW_BASE}/repo.json"


def load_or_create_key() -> Ed25519PrivateKey:
    if KEY_PATH.is_file():
        seed_hex = KEY_PATH.read_text(encoding="utf-8").strip()
        seed = bytes.fromhex(seed_hex)
        if len(seed) != 32:
            raise ValueError(f"Expected 32-byte hex Ed25519 seed in {KEY_PATH}")
        return Ed25519PrivateKey.from_private_bytes(seed)

    KEY_PATH.parent.mkdir(parents=True, exist_ok=True)
    priv = Ed25519PrivateKey.generate()
    raw_seed = priv.private_bytes(
        encoding=serialization.Encoding.Raw,
        format=serialization.PrivateFormat.Raw,
        encryption_algorithm=serialization.NoEncryption(),
    )
    fd = os.open(KEY_PATH, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    try:
        os.write(fd, (raw_seed.hex() + "\n").encode("ascii"))
    finally:
        os.close(fd)
    os.chmod(KEY_PATH, stat.S_IRUSR | stat.S_IWUSR)
    return priv


def public_key_hex(priv: Ed25519PrivateKey) -> str:
    pub = priv.public_key().public_bytes(
        encoding=serialization.Encoding.Raw,
        format=serialization.PublicFormat.Raw,
    )
    return pub.hex()


def inspect_bundle(bundle_path: Path, priv: Ed25519PrivateKey) -> dict:
    raw = bundle_path.read_bytes()
    with zipfile.ZipFile(bundle_path, "r") as zf:
        manifest_bytes = zf.read("plugin.toml")
    manifest = tomllib.loads(manifest_bytes.decode("utf-8"))
    perms = manifest.get("permissions", {})
    normalized_perms = {
        "network_domains": perms.get("network_domains", []),
        "allow_custom_bridge": bool(perms.get("allow_custom_bridge", False)),
        "books_import": bool(perms.get("books_import", False)),
        "storage_kv": bool(perms.get("storage_kv", False)),
        "ui_screen": bool(perms.get("ui_screen", False)),
        "desk_widget": bool(perms.get("desk_widget", False)),
        "secrets": perms.get("secrets", []),
        "config_fields": perms.get("config_fields", []),
    }
    sig_hex = priv.sign(raw).hex()
    return {
        "id": manifest["id"],
        "name": manifest["name"],
        "version": manifest["version"],
        "description": manifest.get("description", ""),
        "kind": manifest["kind"],
        "download_url": f"{RAW_BASE}/plugins/{bundle_path.name}",
        "sha256": hashlib.sha256(raw).hexdigest(),
        "size_bytes": len(raw),
        "permissions": normalized_perms,
        "signature_hex": sig_hex,
    }


def main() -> None:
    priv = load_or_create_key()
    pubkey = public_key_hex(priv)
    bundles = sorted(PLUGINS_DIR.glob("*.calico-plugin"))
    if not bundles:
        raise SystemExit(f"No .calico-plugin files found in {PLUGINS_DIR}")

    entries = [inspect_bundle(b, priv) for b in bundles]
    entries.sort(key=lambda e: (e["kind"], e["name"].lower()))

    feed = {
        "schema_version": 1,
        "repo_name": REPO_NAME,
        "repo_url": REPO_URL,
        "public_key_hex": pubkey,
        "updated_epoch": int(time.time()),
        "plugins": entries,
    }
    raw_json = (json.dumps(feed, indent=2) + "\n").encode("utf-8")
    feed_sig = priv.sign(raw_json).hex()

    (REPO_ROOT / "repo.json").write_bytes(raw_json)
    (REPO_ROOT / "repo.json.sig").write_text(feed_sig + "\n", encoding="ascii")

    print(f"Signed {len(entries)} plugin(s) into repo.json + repo.json.sig")
    print(f"Public key hex: {pubkey}")
    for e in entries:
        print(f"  - {e['id']} ({e['name']} v{e['version']}, {e['size_bytes']} B, sha256={e['sha256'][:12]}...)")


if __name__ == "__main__":
    main()
