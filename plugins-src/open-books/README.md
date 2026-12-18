# Open Books & Bridge Plugin for Calico OS

Direct-from-Kindle EPUB/PDF search and download plugin built for the Calico OS WASM Plugin SDK v1.

## Built-in Zero-CAPTCHA Sources
- **Gutendex (Project Gutenberg JSON API)** — clean JSON search and direct EPUB3 downloads.
- **Open Library / Internet Archive Public Domain** — direct EPUB downloads for public-domain scans.

## Self-Hosted Custom JSON Bridge
Configure `Custom JSON Catalog URL` (and optional `Custom Bridge Token`) in Calico **Apps -> Manage -> Config** (or via Calico Wi-Fi Upload `/plugins`).

Your server only needs one endpoint:
`GET <bridge_url>/search?q=<url-encoded-query>`

Returning JSON:
```json
{
  "items": [
    {
      "id": "book-1",
      "title": "Frankenstein",
      "author": "Mary Shelley",
      "format": "epub",
      "download_url": "http://192.168.1.50:8787/files/frankenstein.epub",
      "info_url": "http://192.168.1.50:8787/book/book-1"
    }
  ]
}
```

## Build
```bash
python3 scripts/package_plugin.py
```
This outputs `dist/open-books.calico-plugin`. Copy it into `/mnt/us/calico-plugins/` or upload it via Calico Wi-Fi Upload.
