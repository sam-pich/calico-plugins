# Calico Official Plugin Repository

Signed WebAssembly plugin catalog and source monorepo for the official plugins scanned by Calico OS over Wi-Fi.

## Feed URL

- Catalog JSON: `https://raw.githubusercontent.com/sam-pich/calico-plugins/main/repo.json`
- Ed25519 Signature: `https://raw.githubusercontent.com/sam-pich/calico-plugins/main/repo.json.sig`

## Layout

- `plugins-src/` - Unified Rust/WASM Cargo workspace for official plugins (`anki`, `hinge`, `krillion`, `open-books`, `oregon-trail`, `spotify`).
- `plugins/` - Built `*.calico-plugin` archives referenced by `repo.json`.
- `SIGN_IN_GUIDE.md` - Step-by-step non-technical sign-in tutorials for Substack, Anki, and Spotify.
- `scripts/build_and_sign.py` - Single build, stage, sign, and verify command.
- `scripts/sign_catalog.py` - Ed25519 catalog and bundle signer (uses `~/.config/calico/official-plugin-repo.key`, never committed).

## Building & Publishing

```sh
# Rebuild one plugin (offline Cargo), update plugins/, sign repo.json, and verify all signatures:
python3 scripts/build_and_sign.py krillion

# Rebuild all plugins in a single parallel workspace build and re-sign:
python3 scripts/build_and_sign.py

# Rebuild only plugins changed in git (working tree / HEAD) and re-sign:
python3 scripts/build_and_sign.py --changed

# Run all workspace unit tests and verify packaging without signing:
python3 scripts/build_and_sign.py --test --no-sign

# Verify existing repo.json, repo.json.sig, and bundle hashes/signatures:
python3 scripts/build_and_sign.py --verify-only
```

Commit the updated source, `plugins/*.calico-plugin`, `repo.json`, and `repo.json.sig`, then push to `main` (when ready to publish). Calico OS devices automatically detect updates on their next Wi-Fi check in `Apps -> Repos`.
