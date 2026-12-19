//! Pure-Rust SHA-256, base64url, PKCE, URL encoding, and OAuth2 helpers.
//! Never logs or exposes any secret tokens.

use serde::{Deserialize, Serialize};

const K: [u32; 64] = [
    0x428a_2f98, 0x7137_4491, 0xb5c0_fbcf, 0xe9b5_dba5, 0x3956_c25b, 0x59f1_11f1, 0x923f_82a4,
    0xab1c_5ed5, 0xd807_aa98, 0x1283_5b01, 0x2431_85be, 0x550c_7dc3, 0x72be_5d74, 0x80de_b1fe,
    0x9bdc_06a7, 0xc19b_f174, 0xe49b_69c1, 0xefbe_4786, 0x0fc1_9dc6, 0x240c_a1cc, 0x2de9_2c6f,
    0x4a74_84aa, 0x5cb0_a9dc, 0x76f9_88da, 0x983e_5152, 0xa831_c66d, 0xb003_27c8, 0xbf59_7fc7,
    0xc6e0_0bf3, 0xd5a7_9147, 0x06ca_6351, 0x1429_2967, 0x27b7_0a85, 0x2e1b_2138, 0x4d2c_6dfc,
    0x5338_0d13, 0x650a_7354, 0x766a_0abb, 0x81c2_c92e, 0x9272_2c85, 0xa2bf_e8a1, 0xa81a_664b,
    0xc24b_8b70, 0xc76c_51a3, 0xd192_e819, 0xd699_0624, 0xf40e_3585, 0x106a_a070, 0x19a4_c116,
    0x1e37_6c08, 0x2748_774c, 0x34b0_bcb5, 0x391c_0cb3, 0x4ed8_aa4a, 0x5b9c_ca4f, 0x682e_6ff3,
    0x748f_82ee, 0x78a5_636f, 0x84c8_7814, 0x8cc7_0208, 0x90be_fffa, 0xa450_6ceb, 0xbef9_a3f7,
    0xc671_78f2,
];

/// Compute SHA-256 digest (FIPS 180-4 / RFC 6234).
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [
        0x6a09_e667, 0xbb67_ae85, 0x3c6e_f372, 0xa54f_f53a, 0x510e_527f, 0x9b05_688c, 0x1f83_d9ab,
        0x5be0_cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 64];
    for chunk in padded.chunks_exact(64) {
        for (i, slot) in w.iter_mut().take(16).enumerate() {
            let off = i * 4;
            *slot = u32::from_be_bytes([
                chunk[off],
                chunk[off + 1],
                chunk[off + 2],
                chunk[off + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub fn sha256_hex(data: &[u8]) -> String {
    let digest = sha256(data);
    let mut s = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

/// RFC 4648 base64url encoding without padding.
pub fn base64url_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i];
        let b1 = if i + 1 < input.len() { input[i + 1] } else { 0 };
        let b2 = if i + 2 < input.len() { input[i + 2] } else { 0 };
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        if i + 1 < input.len() {
            out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
        }
        if i + 2 < input.len() {
            out.push(TABLE[(n & 0x3F) as usize] as char);
        }
        i += 3;
    }
    out
}

/// Standard base64 encoding with '=' padding (for HTTP Basic auth headers if ever needed).
#[allow(dead_code)]
pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i];
        let b1 = if i + 1 < input.len() { input[i + 1] } else { 0 };
        let b2 = if i + 2 < input.len() { input[i + 2] } else { 0 };
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if i + 1 < input.len() {
            TABLE[((n >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if i + 2 < input.len() {
            TABLE[(n & 0x3F) as usize] as char
        } else {
            '='
        });
        i += 3;
    }
    out
}

/// RFC 7636 S256 code challenge from a verifier string.
pub fn pkce_challenge_s256(verifier: &str) -> String {
    base64url_encode(&sha256(verifier.as_bytes()))
}

pub const SPOTIFY_SCOPES: &str = "user-read-playback-state user-modify-playback-state user-read-currently-playing user-library-read user-library-modify playlist-read-private playlist-modify-public playlist-modify-private user-read-recently-played user-top-read user-read-private";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PkceSession {
    pub verifier: String,
    pub challenge: String,
    pub state: String,
    pub redirect_uri: String,
    pub authorize_url: String,
}

impl PkceSession {
    /// Generates a fresh PKCE verifier (64 url-safe chars), S256 challenge, and CSRF state.
    pub fn generate(client_id: &str, redirect_uri: &str, rng: &mut impl FnMut() -> u64) -> Self {
        let mut raw = [0u8; 48];
        for chunk in raw.chunks_exact_mut(8) {
            chunk.copy_from_slice(&rng().to_le_bytes());
        }
        let verifier = base64url_encode(&raw); // 64 RFC 7636 unreserved chars
        let challenge = pkce_challenge_s256(&verifier);
        let state_raw = rng().to_le_bytes();
        let state = base64url_encode(&state_raw);
        let authorize_url = build_authorize_url(client_id, redirect_uri, &challenge, &state);
        Self {
            verifier,
            challenge,
            state,
            redirect_uri: redirect_uri.to_string(),
            authorize_url,
        }
    }
}

pub fn build_authorize_url(
    client_id: &str,
    redirect_uri: &str,
    code_challenge: &str,
    state: &str,
) -> String {
    format!(
        "https://accounts.spotify.com/authorize?client_id={}&response_type=code&redirect_uri={}&code_challenge_method=S256&code_challenge={}&state={}&scope={}",
        percent_encode(client_id.trim()),
        percent_encode(redirect_uri.trim()),
        percent_encode(code_challenge),
        percent_encode(state),
        percent_encode(SPOTIFY_SCOPES),
    )
}

/// Extract `(code, optional_state)` from either a full redirect URL (`http://...?code=abc&state=xyz`),
/// a query snippet (`code=abc`), or a raw authorization code pasted by the user.
pub fn extract_oauth_code(input: &str) -> Result<(String, Option<String>), String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Paste your Spotify sign-in link first.".into());
    }
    if let Some(err) = find_query_param(trimmed, "error") {
        if !err.is_empty() {
            return Err("Spotify sign-in was cancelled — please try again.".into());
        }
    }
    if let Some(code) = find_query_param(trimmed, "code") {
        if code.is_empty() {
            return Err("That sign-in link is incomplete — please try again.".into());
        }
        let state = find_query_param(trimmed, "state");
        return Ok((code, state));
    }
    // Reject obvious URLs missing `code=`
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Err("That link didn't finish signing in — please copy the full page address.".into());
    }
    if trimmed.contains(char::is_whitespace) || trimmed.len() < 8 {
        return Err("Please paste a valid Spotify sign-in link or code.".into());
    }
    Ok((trimmed.to_string(), None))
}

fn find_query_param(raw: &str, key: &str) -> Option<String> {
    let query = match raw.split_once('?') {
        Some((_, q)) => q,
        None => raw,
    };
    let query = query.split('#').next().unwrap_or(query);
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(percent_decode(v));
            }
        }
    }
    None
}

/// Percent-encode a string for URL query parameters and `application/x-www-form-urlencoded` bodies.
pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(hex_upper(b >> 4));
            out.push(hex_upper(b & 0x0F));
        }
    }
    out
}

fn hex_upper(nibble: u8) -> char {
    match nibble & 0x0F {
        0..=9 => (b'0' + (nibble & 0x0F)) as char,
        n => (b'A' + (n - 10)) as char,
    }
}

pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (from_hex(bytes[i + 1]), from_hex(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
            out.push(bytes[i]);
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn from_hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Short-lived auto-refreshed OAuth token cache stored separately in KV (never logged or rendered).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TokenCache {
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: String,
    #[serde(default)]
    pub expires_at_ms: i64,
    #[serde(default)]
    pub config_fingerprint: String,
}

impl TokenCache {
    pub fn is_empty(&self) -> bool {
        self.access_token.is_empty() && self.refresh_token.is_empty()
    }

    pub fn fingerprint(client_id: &str, access_secret: &str, refresh_secret: &str) -> String {
        let joined = format!("{client_id}\0{access_secret}\0{refresh_secret}");
        sha256_hex(joined.as_bytes())[..16].to_string()
    }

    pub fn clear(&mut self) {
        self.access_token.clear();
        self.refresh_token.clear();
        self.expires_at_ms = 0;
        self.config_fingerprint.clear();
    }
}

/// Scrub any known secret values from a display/log message.
pub fn redact_text(msg: &str, secrets: &[&str]) -> String {
    let mut out = msg.to_string();
    for sec in secrets {
        if sec.len() >= 4 && out.contains(*sec) {
            out = out.replace(*sec, "[REDACTED]");
        }
    }
    out
}

/// Format remaining token lifetime without ever exposing the token itself.
pub fn format_expiry_countdown(expires_at_ms: i64, now_ms: i64) -> String {
    if expires_at_ms <= 0 {
        return "Unknown expiry".into();
    }
    let rem_ms = expires_at_ms.saturating_sub(now_ms);
    if rem_ms <= 0 {
        return "Expired (will auto-refresh)".into();
    }
    let mins = rem_ms / 60_000;
    let secs = (rem_ms % 60_000) / 1_000;
    if mins >= 60 {
        format!("Expires in {}h {:02}m", mins / 60, mins % 60)
    } else if mins > 0 {
        format!("Expires in {mins}m {secs:02}s")
    } else {
        format!("Expires in {secs}s")
    }
}
