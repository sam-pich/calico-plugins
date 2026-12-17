# Calico Official Plugin Repository

Signed WebAssembly plugin catalog automatically scanned by Calico OS over Wi-Fi.

## Feed URL

- Catalog JSON: `https://raw.githubusercontent.com/sam-pich/calico-plugins/main/repo.json`
- Ed25519 Signature: `https://raw.githubusercontent.com/sam-pich/calico-plugins/main/repo.json.sig`

## Publishing a New Plugin

1. Drop the built `*.calico-plugin` archive into `plugins/`.
2. Run `python3 scripts/sign_catalog.py` (uses `~/.config/calico/official-plugin-repo.key`, never committed).
3. Commit and push to `main`. Calico OS devices automatically detect the new app on their next Wi-Fi check in `Apps -> Repos`.
