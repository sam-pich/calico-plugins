# Hinge for Kindle (`calico.hinge`)

A real, calm monochrome E-Ink Hinge client for **Calico OS** (1264×1680, 300 PPI Kindle Paperwhite 6).

No demo cast and no fake profiles — `calico.hinge` connects directly to your real Hinge account (`prod-api.hingeaws.net`) and Hinge's SendBird messaging backend, rendering real profile photography through Calico OS's live 16-level E-Ink dithering pipeline.

---

## Features

- **Real Hinge Sign-In (Two Paths)**
  - **Phone QR Sign-In (Recommended):** Tap **Sign in on Phone (QR)** on Kindle to open Calico's local Wi-Fi `/hinge-signin` pairing page on your phone. Complete SMS verification (plus Email 2FA if Hinge requests it) or paste your authorized session tokens; Calico OS writes the credentials directly to your Kindle's encrypted plugin secret store and refreshes Hinge automatically.
  - **On-Kindle SMS Sign-In:** Enter your phone number directly on Kindle, submit the 6-digit SMS code, and complete Email 2FA if Hinge prompts for device verification (HTTP `412`).
- **Real E-Ink Profile Photography**
  - Remote Hinge CDN photos are fetched by Calico OS (`remote_assets`), validated against the plugin's declared domain allowlist, decoded, center-cropped, contrast-tuned, and Floyd-Steinberg dithered to exact 16-level E-Ink grayscale (`0, 17, ..., 255`).
- **Discover**
  - Live recommendations (`POST /rec/v2`) with **All**, **New Here**, and **Active Today** filters.
  - Profile hydration across `/user/v3/public`, `/content/v2/public`, and `/prompts` (prompt catalog cached locally in plugin KV storage).
  - Clean paginated reading across a person's real photos, prompts, and vitals — no drag-scrolling on E-Ink.
  - Signature **Like / Comment / Rose Composer** on any individual photo or prompt (runs `/flag/textreview` before `/rate/v2/initiate` when a comment is included), Skip, **Repeat Skipped** (`/user/repeat`), and live daily Like / Rose counts (`/likelimit`).
- **Standouts**
  - Browse real daily Standouts (`/standouts/v3`) and send a Rose with an optional note.
- **Likes You**
  - Inspect incoming likes (`/like/v2`) and Match or Skip via `/rate/v2/respond`.
- **Matches & Chat**
  - Unified match list combining Hinge connections (`/connection/v2`) and SendBird group channels (`/v3/users/{identityId}/my_group_channels`), grouped cleanly into **Your Turn** and **Their Turn**.
  - Full message history (`/v3/group_channels/{channelUrl}/messages`) and message sending via `POST /message/send` with automatic SendBird message fallback.
- **My Profile, Preferences & Account**
  - View and edit your real Hinge prompt answers (`PUT /content/v1/answers`), adjust age and distance preferences (`PATCH /preference/v2/selected`), toggle account pause (`PATCH /content/v1/settings`), reconnect via Phone QR, or Sign Out cleanly.

---

## Architecture & Source Layout

```text
plugins-src/hinge/
├── Cargo.toml                  # cdylib + rlib, serde + serde_json only (offline-ready)
├── plugin.toml                 # Calico plugin manifest, domain allowlist, secrets & config
├── README.md                   # This document
├── assets/                     # Minimal E-Ink UI marks (no fake portraits)
├── scripts/
│   ├── build_assets.py         # Generates minimal UI brand/placeholder PNG assets
│   ├── package_plugin.py       # Builds WASM & packages dist/hinge.calico-plugin
│   └── verify_sim.py           # End-to-end calico-sim visual & wire-protocol verifier
└── src/
    ├── lib.rs                  # WASM ABI exports, Calico host imports, mock_host
    ├── model.rs                # Real Hinge & SendBird domain models + ScreenView types
    ├── api.rs                  # Real prod-api.hingeaws.net + SendBird REST client
    ├── state.rs                # Auth, Discover, Standouts, Likes, Chat & Profile state machine
    ├── canvas.rs               # 1264×1680 editorial monochrome E-Ink renderer (anim_frames=0)
    └── tests.rs                # Wire-protocol, layout invariant & zero-jargon test suite
```

---

## Permissions & Configuration (`plugin.toml`)

### Allowed Network Domains
- `prod-api.hingeaws.net` (Hinge REST API)
- `api-3cdad91c-1e0d-4a0d-bbee-9671988bf9e9.sendbird.com` & `*.sendbird.com` (Hinge Chat via SendBird)
- `*.hingenexus.com`, `*.hinge.co`, `*.hingeaws.net`, `*.cloudinary.com`, `*.cloudfront.net` (Hinge profile photo CDNs)
- `allow_custom_bridge = true` (allows optional custom `api_base_url` / `sendbird_base_url` overrides for local testing or self-hosted proxies)

### Secrets (stored encrypted by Calico OS, redacted from logs)
| Key | Purpose |
| --- | --- |
| `hinge_auth_token` | Hinge bearer session token (filled automatically by Phone QR Sign-In) |
| `sendbird_auth_token` | SendBird chat access token (filled automatically on sign-in or via `/message/authenticate`) |

### Configuration Fields
| Key | Purpose |
| --- | --- |
| `hinge_phone` | Phone number in E.164 format (e.g. `+15551234567`) |
| `hinge_identity_id` | Your Hinge account identity ID |
| `hinge_device_id` | Stable UUID v4 identifying this Kindle session |
| `hinge_install_id` | Stable UUID v4 registered with `/identity/install` |
| `hinge_session_id` | Session UUID sent in Hinge and SendBird headers |
| `api_base_url` | Optional Hinge server override (blank = `https://prod-api.hingeaws.net`) |
| `sendbird_base_url` | Optional Chat server override (blank = Hinge's SendBird host) |

---

## Important Caveats (Unofficial API Notice)

- **Unofficial Client:** `calico.hinge` speaks Hinge's private mobile HTTP endpoints and SendBird chat API. Hinge may change endpoints, headers, or verification requirements at any time without notice.
- **No Bypass / No Automation Abuse:** This plugin never attempts to bypass CAPTCHAs, WAF challenges, device integrity checks, or rate limits, and never scrapes credentials. If Hinge returns an authorization error (`401`/`403`), rate limit (`429`), or verification challenge, the plugin stops cleanly and shows a calm message asking you to verify in the official Hinge phone app or sign in again.
- **Account Responsibility:** Use only with your own authorized Hinge account and in accordance with Hinge's Terms of Service.
- **No Real-Time WebSocket Push on E-Ink:** To preserve Kindle battery and avoid background radio wakeups, chat messages load on demand when opening a thread or tapping **Refresh**.

---

## Building, Testing & Signing

All Rust builds run fully offline using the vendored workspace lockfile.

### 1. Run Unit, Wire-Protocol & Layout Invariant Tests
```bash
cd /home/sampi/calico-workspace/calico-plugins/plugins-src/hinge
cargo test --offline
```

### 2. Check WASM Target Compilation
```bash
cargo check --target wasm32-unknown-unknown --offline
```

### 3. Build & Package `.calico-plugin`
```bash
python3 scripts/package_plugin.py --offline
```

### 4. Build, Sign & Verify Official Calico Catalog
```bash
cd /home/sampi/calico-workspace/calico-plugins
python3 scripts/build_and_sign.py hinge
python3 scripts/build_and_sign.py --verify-only
```

### 5. Run End-to-End `calico-sim` Visual & Wire Verification
```bash
cd /home/sampi/calico-workspace/calico-plugins/plugins-src/hinge
python3 scripts/verify_sim.py
```
