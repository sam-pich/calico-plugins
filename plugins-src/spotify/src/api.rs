//! Spotify Web API, OAuth2 Token Endpoint, and LRCLIB HTTP client.
//!
//! Guarantees:
//! - Empty `PUT`/`POST`/`DELETE` requests always include `body: Some(String::new())`
//!   so `Content-Length: 0` is emitted on the wire.
//! - Automatic `401` token refresh & single retry when `refresh_token` + `client_id` exist.
//! - Graceful handling of `204 No Content`, `403`, `404`, `429`, and malformed JSON.
//! - Zero secret leakage in error messages or logs.

use crate::auth::{percent_encode, redact_text, TokenCache};
use crate::lyrics::{parse_lrclib_response, TrackLyrics};
use crate::state::{
    AlbumSummary, ArtistSummary, AudioFeatures, ConnectDevice, EpisodeSummary, PlaylistSummary,
    PodcastShow, QueueItem, RecentItem, RepeatMode, SearchFilter, SearchResults, TimeRange,
    TrackInfo, UserProfile,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize)]
pub struct HttpReq {
    pub method: String,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct HttpResp {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub status: u16,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ApiConfig {
    pub client_id: String,
    pub client_secret: String,
    pub redirect_uri: String,
    pub access_token_secret: String,
    pub refresh_token_secret: String,
    pub api_base_url: String,
    pub lyrics_base_url: String,
    pub market: String,
}

impl ApiConfig {
    pub fn api_root(&self) -> String {
        let base = self.api_base_url.trim().trim_end_matches('/');
        if base.is_empty() {
            "https://api.spotify.com".into()
        } else {
            base.to_string()
        }
    }

    pub fn accounts_root(&self) -> String {
        let base = self.api_base_url.trim().trim_end_matches('/');
        if base.is_empty() {
            "https://accounts.spotify.com".into()
        } else {
            // Custom bridge / local mock server handles /api/token alongside /v1/*
            base.to_string()
        }
    }

    pub fn lyrics_root(&self) -> String {
        let base = self.lyrics_base_url.trim().trim_end_matches('/');
        if base.is_empty() {
            "https://lrclib.net".into()
        } else {
            base.to_string()
        }
    }

    pub fn is_bridge(&self) -> bool {
        !self.api_base_url.trim().is_empty()
    }

    pub fn has_credentials(&self) -> bool {
        !self.access_token_secret.trim().is_empty()
            || (!self.refresh_token_secret.trim().is_empty() && !self.client_id.trim().is_empty())
    }

    pub fn market_code(&self) -> &str {
        let m = self.market.trim();
        if m.len() == 2 && m.bytes().all(|b| b.is_ascii_alphabetic()) {
            m
        } else {
            "US"
        }
    }

    fn secret_slice(&self, cache: &TokenCache) -> Vec<String> {
        vec![
            self.access_token_secret.clone(),
            self.refresh_token_secret.clone(),
            self.client_secret.clone(),
            cache.access_token.clone(),
            cache.refresh_token.clone(),
        ]
    }
}

pub struct PlayerSnapshot {
    pub is_playing: bool,
    pub progress_ms: u64,
    pub shuffle_state: bool,
    pub repeat_state: RepeatMode,
    pub device: Option<ConnectDevice>,
    pub track: Option<TrackInfo>,
}

pub struct SpotifyClient<'a> {
    pub cfg: &'a ApiConfig,
    pub cache: &'a mut TokenCache,
    pub cache_dirty: bool,
    pub now_ms: i64,
    pub last_status: u16,
}

impl<'a> SpotifyClient<'a> {
    pub fn new(cfg: &'a ApiConfig, cache: &'a mut TokenCache, now_ms: i64) -> Self {
        Self {
            cfg,
            cache,
            cache_dirty: false,
            now_ms,
            last_status: 0,
        }
    }

    fn sync_cache_fingerprint(&mut self) {
        let fp = TokenCache::fingerprint(
            self.cfg.client_id.trim(),
            self.cfg.access_token_secret.trim(),
            self.cfg.refresh_token_secret.trim(),
        );
        if !self.cache.config_fingerprint.is_empty() && self.cache.config_fingerprint != fp {
            self.cache.clear();
            self.cache.config_fingerprint = fp;
            self.cache_dirty = true;
        } else if self.cache.config_fingerprint.is_empty() {
            self.cache.config_fingerprint = fp;
        }
    }

    fn active_access_token(&self) -> String {
        if !self.cache.access_token.is_empty() {
            self.cache.access_token.clone()
        } else {
            self.cfg.access_token_secret.trim().to_string()
        }
    }

    fn active_refresh_token(&self) -> String {
        if !self.cache.refresh_token.is_empty() {
            self.cache.refresh_token.clone()
        } else {
            self.cfg.refresh_token_secret.trim().to_string()
        }
    }

    fn redact(&self, text: &str) -> String {
        let secs = self.cfg.secret_slice(self.cache);
        let refs: Vec<&str> = secs.iter().map(|s| s.as_str()).collect();
        redact_text(text, &refs)
    }

    fn send(&mut self, req: &HttpReq) -> HttpResp {
        let resp = crate::host_http(req);
        self.last_status = resp.status;
        resp
    }

    fn map_http_error(&self, status: u16, body: &str, err: Option<&str>) -> String {
        let msg = match status {
            0 => err.unwrap_or("Could not reach Spotify — check your Wi-Fi connection.").to_string(),
            401 => "Please sign in to Spotify again in Account.".into(),
            403 => {
                if body.to_ascii_lowercase().contains("premium") {
                    "Spotify Premium required for playback control.".into()
                } else {
                    "Spotify couldn't complete that action — check your plan or sign in again.".into()
                }
            }
            404 => "No active Spotify device found — open Spotify on your phone or speaker.".into(),
            429 => "Rate limited by Spotify — please wait a moment and retry.".into(),
            500..=599 => "Spotify is temporarily unavailable — try again shortly.".into(),
            _ => format!("Spotify couldn't respond right now ({status}) — please try again."),
        };
        self.redact(&msg)
    }

    /// Exchange PKCE authorization code for access + refresh tokens via `POST /api/token`.
    pub fn exchange_pkce_code(
        &mut self,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> Result<(), String> {
        if self.cfg.client_id.trim().is_empty() {
            return Err("Connect your Spotify App ID in Account first.".into());
        }
        let mut form = format!(
            "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}",
            percent_encode(code),
            percent_encode(redirect_uri),
            percent_encode(self.cfg.client_id.trim()),
            percent_encode(verifier),
        );
        if !self.cfg.client_secret.trim().is_empty() {
            form.push_str("&client_secret=");
            form.push_str(&percent_encode(self.cfg.client_secret.trim()));
        }
        self.post_token_form(&form)
    }

    /// Refresh OAuth access token via `POST /api/token`.
    pub fn refresh_access_token(&mut self) -> Result<(), String> {
        self.sync_cache_fingerprint();
        let refresh = self.active_refresh_token();
        if refresh.is_empty() {
            return Err("Your Spotify sign-in expired — please sign in again.".into());
        }
        if self.cfg.client_id.trim().is_empty() {
            return Err("Your Spotify App ID is missing — open Account to reconnect.".into());
        }
        let mut form = format!(
            "grant_type=refresh_token&refresh_token={}&client_id={}",
            percent_encode(&refresh),
            percent_encode(self.cfg.client_id.trim()),
        );
        if !self.cfg.client_secret.trim().is_empty() {
            form.push_str("&client_secret=");
            form.push_str(&percent_encode(self.cfg.client_secret.trim()));
        }
        self.post_token_form(&form)
    }

    fn post_token_form(&mut self, form: &str) -> Result<(), String> {
        let mut headers = BTreeMap::new();
        headers.insert(
            "Content-Type".into(),
            "application/x-www-form-urlencoded".into(),
        );
        headers.insert("Accept".into(), "application/json".into());
        let req = HttpReq {
            method: "POST".into(),
            url: format!("{}/api/token", self.cfg.accounts_root()),
            headers,
            body: Some(form.to_string()),
            timeout_ms: Some(12_000),
        };
        let resp = self.send(&req);
        if !(200..300).contains(&resp.status) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&resp.body) {
                let err_code = val.get("error").and_then(|v| v.as_str()).unwrap_or("");
                let err_desc = val
                    .get("error_description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if !err_code.is_empty() || !err_desc.is_empty() {
                    let detail = if err_code == "invalid_grant" {
                        "Your Spotify sign-in expired — please sign in again.".into()
                    } else if !err_desc.is_empty() {
                        format!("Could not complete sign-in: {err_desc}")
                    } else {
                        "Could not complete sign-in — please try again.".into()
                    };
                    return Err(self.redact(&detail));
                }
            }
            return Err(self.map_http_error(resp.status, &resp.body, resp.error.as_deref()));
        }
        let val: serde_json::Value = serde_json::from_str(&resp.body)
            .map_err(|_| "Could not read Spotify's sign-in response — please try again.".to_string())?;
        let access = val
            .get("access_token")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Spotify didn't finish signing you in — please try again.".to_string())?;
        let expires_in = val
            .get("expires_in")
            .and_then(|v| v.as_i64())
            .unwrap_or(3600)
            .clamp(60, 86_400);
        self.cache.access_token = access.to_string();
        if let Some(new_ref) = val
            .get("refresh_token")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            self.cache.refresh_token = new_ref.to_string();
        }
        self.cache.expires_at_ms = self.now_ms.saturating_add(expires_in * 1000);
        self.cache.config_fingerprint = TokenCache::fingerprint(
            self.cfg.client_id.trim(),
            self.cfg.access_token_secret.trim(),
            self.cfg.refresh_token_secret.trim(),
        );
        self.cache_dirty = true;
        Ok(())
    }

    fn request(&mut self, method: &str, path: &str, body: Option<String>) -> Result<HttpResp, String> {
        self.sync_cache_fingerprint();
        let mut token = self.active_access_token();
        let can_refresh = !self.active_refresh_token().is_empty() && !self.cfg.client_id.trim().is_empty();

        // Proactively refresh if missing or expired (within 30s buffer).
        let mut refreshed = false;
        let needs_proactive_refresh = token.is_empty()
            || (self.cache.expires_at_ms > 0
                && !self.cache.access_token.is_empty()
                && self.now_ms + 30_000 >= self.cache.expires_at_ms);
        if needs_proactive_refresh && can_refresh {
            refreshed = true;
            if self.refresh_access_token().is_ok() {
                token = self.active_access_token();
            }
        }
        if token.is_empty() {
            return Err("Sign in to Spotify in Account to control playback.".into());
        }

        // Always send Content-Length: 0 on empty PUT/POST/DELETE requests.
        let effective_body = match method {
            "PUT" | "POST" | "DELETE" => Some(body.unwrap_or_default()),
            _ => body,
        };

        let url = format!("{}{}", self.cfg.api_root(), path);
        let resp = self.send_authed(method, &url, &token, effective_body.clone());
        if resp.status == 401 && can_refresh && !refreshed {
            // Auto-refresh token and retry ONCE.
            self.refresh_access_token()?;
            let fresh = self.active_access_token();
            let retry = self.send_authed(method, &url, &fresh, effective_body);
            if (200..300).contains(&retry.status) || retry.status == 204 {
                return Ok(retry);
            }
            return Err(self.map_http_error(retry.status, &retry.body, retry.error.as_deref()));
        }
        if (200..300).contains(&resp.status) || resp.status == 204 {
            return Ok(resp);
        }
        Err(self.map_http_error(resp.status, &resp.body, resp.error.as_deref()))
    }

    fn send_authed(
        &mut self,
        method: &str,
        url: &str,
        token: &str,
        body: Option<String>,
    ) -> HttpResp {
        let mut headers = BTreeMap::new();
        headers.insert("Authorization".into(), format!("Bearer {token}"));
        headers.insert("Accept".into(), "application/json".into());
        if let Some(ref b) = body {
            if !b.is_empty() {
                headers.insert("Content-Type".into(), "application/json".into());
            }
        }
        let req = HttpReq {
            method: method.into(),
            url: url.into(),
            headers,
            body,
            timeout_ms: Some(12_000),
        };
        self.send(&req)
    }

    pub fn get_me(&mut self) -> Result<UserProfile, String> {
        let resp = self.request("GET", "/v1/me", None)?;
        let val: serde_json::Value =
            serde_json::from_str(&resp.body).map_err(|_| "Could not read Spotify's response — please try again.".to_string())?;
        Ok(UserProfile {
            id: val.get("id").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
            display_name: val
                .get("display_name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .or_else(|| val.get("id").and_then(|v| v.as_str()))
                .unwrap_or("Spotify User")
                .to_string(),
            product: val
                .get("product")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string(),
            country: val
                .get("country")
                .and_then(|v| v.as_str())
                .unwrap_or("US")
                .to_string(),
        })
    }

    pub fn get_player(&mut self) -> Result<Option<PlayerSnapshot>, String> {
        let resp = self.request("GET", "/v1/me/player?additional_types=track,episode", None)?;
        if resp.status == 204 || resp.body.trim().is_empty() {
            return Ok(None);
        }
        let val: serde_json::Value = serde_json::from_str(&resp.body)
            .map_err(|_| "Could not read Spotify's response — please try again.".to_string())?;
        let is_playing = val
            .get("is_playing")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let progress_ms = val
            .get("progress_ms")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let shuffle_state = val
            .get("shuffle_state")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let repeat_state = match val.get("repeat_state").and_then(|v| v.as_str()).unwrap_or("off") {
            "track" => RepeatMode::Track,
            "context" => RepeatMode::Context,
            _ => RepeatMode::Off,
        };
        let device = val.get("device").and_then(parse_device);
        let track = val.get("item").and_then(parse_item_as_track);
        Ok(Some(PlayerSnapshot {
            is_playing,
            progress_ms,
            shuffle_state,
            repeat_state,
            device,
            track,
        }))
    }

    pub fn get_audio_features(&mut self, track_id: &str) -> Result<AudioFeatures, String> {
        let resp = self.request(
            "GET",
            &format!("/v1/audio-features/{}", percent_encode(track_id)),
            None,
        )?;
        let val: serde_json::Value = serde_json::from_str(&resp.body)
            .map_err(|_| "Could not read track details.".to_string())?;
        Ok(AudioFeatures {
            tempo: val.get("tempo").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
            key: val.get("key").and_then(|v| v.as_i64()).unwrap_or(-1) as i8,
            mode: val.get("mode").and_then(|v| v.as_i64()).unwrap_or(1) as i8,
            energy: val.get("energy").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
            acousticness: val.get("acousticness").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
        })
    }

    pub fn play_resume(&mut self) -> Result<(), String> {
        self.request("PUT", "/v1/me/player/play", None).map(|_| ())
    }

    pub fn play_uris(&mut self, uris: &[String], position_ms: Option<u64>) -> Result<(), String> {
        let mut obj = serde_json::Map::new();
        obj.insert("uris".into(), serde_json::json!(uris));
        if let Some(pos) = position_ms {
            obj.insert("position_ms".into(), serde_json::json!(pos));
        }
        let body = serde_json::Value::Object(obj).to_string();
        self.request("PUT", "/v1/me/player/play", Some(body)).map(|_| ())
    }

    pub fn play_context(
        &mut self,
        context_uri: &str,
        offset_position: Option<usize>,
    ) -> Result<(), String> {
        let mut obj = serde_json::Map::new();
        obj.insert("context_uri".into(), serde_json::json!(context_uri));
        if let Some(pos) = offset_position {
            obj.insert("offset".into(), serde_json::json!({ "position": pos }));
        }
        let body = serde_json::Value::Object(obj).to_string();
        self.request("PUT", "/v1/me/player/play", Some(body)).map(|_| ())
    }

    pub fn pause(&mut self) -> Result<(), String> {
        self.request("PUT", "/v1/me/player/pause", None).map(|_| ())
    }

    pub fn next_track(&mut self) -> Result<(), String> {
        self.request("POST", "/v1/me/player/next", None).map(|_| ())
    }

    pub fn prev_track(&mut self) -> Result<(), String> {
        self.request("POST", "/v1/me/player/previous", None)
            .map(|_| ())
    }

    pub fn seek(&mut self, position_ms: u64) -> Result<(), String> {
        self.request(
            "PUT",
            &format!("/v1/me/player/seek?position_ms={position_ms}"),
            None,
        )
        .map(|_| ())
    }

    pub fn set_volume(&mut self, volume_percent: u8, device_id: Option<&str>) -> Result<(), String> {
        let vol = volume_percent.min(100);
        let path = match device_id.filter(|s| !s.is_empty()) {
            Some(id) => format!(
                "/v1/me/player/volume?volume_percent={vol}&device_id={}",
                percent_encode(id)
            ),
            None => format!("/v1/me/player/volume?volume_percent={vol}"),
        };
        self.request("PUT", &path, None).map(|_| ())
    }

    pub fn set_shuffle(&mut self, enabled: bool) -> Result<(), String> {
        self.request(
            "PUT",
            &format!("/v1/me/player/shuffle?state={enabled}"),
            None,
        )
        .map(|_| ())
    }

    pub fn set_repeat(&mut self, mode: RepeatMode) -> Result<(), String> {
        self.request(
            "PUT",
            &format!("/v1/me/player/repeat?state={}", mode.api_value()),
            None,
        )
        .map(|_| ())
    }

    pub fn get_devices(&mut self) -> Result<Vec<ConnectDevice>, String> {
        let resp = self.request("GET", "/v1/me/player/devices", None)?;
        let val: serde_json::Value =
            serde_json::from_str(&resp.body).map_err(|_| "Could not read devices list.".to_string())?;
        let devices = val
            .get("devices")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(parse_device).collect())
            .unwrap_or_default();
        Ok(devices)
    }

    pub fn transfer_playback(&mut self, device_id: &str) -> Result<(), String> {
        let body = serde_json::json!({ "device_ids": [device_id], "play": true }).to_string();
        self.request("PUT", "/v1/me/player", Some(body)).map(|_| ())
    }

    pub fn get_queue(&mut self) -> Result<(Option<TrackInfo>, Vec<QueueItem>), String> {
        let resp = self.request("GET", "/v1/me/player/queue", None)?;
        if resp.status == 204 || resp.body.trim().is_empty() {
            return Ok((None, Vec::new()));
        }
        let val: serde_json::Value =
            serde_json::from_str(&resp.body).map_err(|_| "Could not read queue.".to_string())?;
        let current = val.get("currently_playing").and_then(parse_item_as_track);
        let items = val
            .get("queue")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(parse_item_as_track)
                    .map(|track| QueueItem { track })
                    .collect()
            })
            .unwrap_or_default();
        Ok((current, items))
    }

    pub fn add_to_queue(&mut self, uri: &str) -> Result<(), String> {
        self.request(
            "POST",
            &format!("/v1/me/player/queue?uri={}", percent_encode(uri)),
            None,
        )
        .map(|_| ())
    }

    pub fn get_recently_played(&mut self) -> Result<Vec<RecentItem>, String> {
        let resp = self.request("GET", "/v1/me/player/recently-played?limit=25", None)?;
        let val: serde_json::Value = serde_json::from_str(&resp.body)
            .map_err(|_| "Could not read recent songs.".to_string())?;
        let items = val
            .get("items")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|entry| {
                        let track = entry.get("track").and_then(parse_item_as_track)?;
                        let played_raw = entry
                            .get("played_at")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        let played_at = extract_hhmm(played_raw);
                        Some(RecentItem { track, played_at })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(items)
    }

    pub fn check_saved_track(&mut self, track_id: &str) -> Result<bool, String> {
        let resp = self.request(
            "GET",
            &format!("/v1/me/tracks/contains?ids={}", percent_encode(track_id)),
            None,
        )?;
        let val: serde_json::Value = serde_json::from_str(&resp.body)
            .map_err(|_| "Could not check saved status.".to_string())?;
        Ok(val
            .as_array()
            .and_then(|a| a.first())
            .and_then(|v| v.as_bool())
            .unwrap_or(false))
    }

    pub fn save_track(&mut self, track_id: &str) -> Result<(), String> {
        self.request(
            "PUT",
            &format!("/v1/me/tracks?ids={}", percent_encode(track_id)),
            None,
        )
        .map(|_| ())
    }

    pub fn remove_track(&mut self, track_id: &str) -> Result<(), String> {
        self.request(
            "DELETE",
            &format!("/v1/me/tracks?ids={}", percent_encode(track_id)),
            None,
        )
        .map(|_| ())
    }

    pub fn get_liked_tracks(&mut self, offset: usize) -> Result<(Vec<TrackInfo>, usize), String> {
        let resp = self.request("GET", &format!("/v1/me/tracks?limit=20&offset={offset}"), None)?;
        let val: serde_json::Value = serde_json::from_str(&resp.body)
            .map_err(|_| "Could not read liked songs.".to_string())?;
        let total = val.get("total").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let tracks = val
            .get("items")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| e.get("track").and_then(parse_item_as_track))
                    .collect()
            })
            .unwrap_or_default();
        Ok((tracks, total))
    }

    pub fn get_playlists(&mut self, offset: usize) -> Result<(Vec<PlaylistSummary>, usize), String> {
        let resp = self.request(
            "GET",
            &format!("/v1/me/playlists?limit=20&offset={offset}"),
            None,
        )?;
        let val: serde_json::Value =
            serde_json::from_str(&resp.body).map_err(|_| "Could not read playlists.".to_string())?;
        let total = val.get("total").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let items = val
            .get("items")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(parse_playlist).collect())
            .unwrap_or_default();
        Ok((items, total))
    }

    pub fn get_playlist_tracks(&mut self, playlist_id: &str) -> Result<Vec<TrackInfo>, String> {
        let resp = self.request(
            "GET",
            &format!(
                "/v1/playlists/{}/tracks?limit=30&additional_types=track,episode",
                percent_encode(playlist_id)
            ),
            None,
        )?;
        let val: serde_json::Value = serde_json::from_str(&resp.body)
            .map_err(|_| "Could not read playlist tracks.".to_string())?;
        Ok(val
            .get("items")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| e.get("track").and_then(parse_item_as_track))
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn create_playlist(&mut self, user_id: &str, name: &str) -> Result<PlaylistSummary, String> {
        let body = serde_json::json!({
            "name": name,
            "public": false,
            "description": "Created from Calico OS Spotify"
        })
        .to_string();
        let resp = self.request(
            "POST",
            &format!("/v1/users/{}/playlists", percent_encode(user_id)),
            Some(body),
        )?;
        let val: serde_json::Value = serde_json::from_str(&resp.body)
            .map_err(|_| "Could not create playlist.".to_string())?;
        parse_playlist(&val).ok_or_else(|| "Playlist response missing id.".into())
    }

    pub fn add_track_to_playlist(&mut self, playlist_id: &str, uri: &str) -> Result<(), String> {
        let body = serde_json::json!({ "uris": [uri] }).to_string();
        self.request(
            "POST",
            &format!(
                "/v1/playlists/{}/tracks",
                percent_encode(playlist_id)
            ),
            Some(body),
        )
        .map(|_| ())
    }

    pub fn get_saved_albums(&mut self) -> Result<Vec<AlbumSummary>, String> {
        let resp = self.request("GET", "/v1/me/albums?limit=20", None)?;
        let val: serde_json::Value =
            serde_json::from_str(&resp.body).map_err(|_| "Could not read albums.".to_string())?;
        Ok(val
            .get("items")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| e.get("album").and_then(parse_album))
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn get_album_tracks(
        &mut self,
        album_id: &str,
        album_name: &str,
        album_image_url: &str,
    ) -> Result<Vec<TrackInfo>, String> {
        let resp = self.request(
            "GET",
            &format!("/v1/albums/{}/tracks?limit=30", percent_encode(album_id)),
            None,
        )?;
        let val: serde_json::Value = serde_json::from_str(&resp.body)
            .map_err(|_| "Could not read album tracks.".to_string())?;
        Ok(val
            .get("items")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|t| {
                        let mut tr = parse_item_as_track(t)?;
                        if tr.album.is_empty() {
                            tr.album = album_name.to_string();
                        }
                        if tr.image_url.is_empty() && !album_image_url.is_empty() {
                            tr.image_url = album_image_url.to_string();
                        }
                        Some(tr)
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn get_saved_shows(&mut self) -> Result<Vec<PodcastShow>, String> {
        let resp = self.request("GET", "/v1/me/shows?limit=20", None)?;
        let val: serde_json::Value =
            serde_json::from_str(&resp.body).map_err(|_| "Could not read shows.".to_string())?;
        Ok(val
            .get("items")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| e.get("show").and_then(parse_show))
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn get_show_episodes(
        &mut self,
        show_id: &str,
        show_name: &str,
        show_image_url: &str,
    ) -> Result<Vec<EpisodeSummary>, String> {
        let resp = self.request(
            "GET",
            &format!("/v1/shows/{}/episodes?limit=20", percent_encode(show_id)),
            None,
        )?;
        let val: serde_json::Value =
            serde_json::from_str(&resp.body).map_err(|_| "Could not read episodes.".to_string())?;
        Ok(val
            .get("items")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| parse_episode(e, show_name, show_image_url))
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn get_top_tracks(&mut self, range: TimeRange) -> Result<Vec<TrackInfo>, String> {
        let resp = self.request(
            "GET",
            &format!("/v1/me/top/tracks?time_range={}&limit=20", range.api_value()),
            None,
        )?;
        let val: serde_json::Value = serde_json::from_str(&resp.body)
            .map_err(|_| "Could not read top tracks.".to_string())?;
        Ok(val
            .get("items")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(parse_item_as_track).collect())
            .unwrap_or_default())
    }

    pub fn get_top_artists(&mut self, range: TimeRange) -> Result<Vec<ArtistSummary>, String> {
        let resp = self.request(
            "GET",
            &format!("/v1/me/top/artists?time_range={}&limit=20", range.api_value()),
            None,
        )?;
        let val: serde_json::Value = serde_json::from_str(&resp.body)
            .map_err(|_| "Could not read top artists.".to_string())?;
        Ok(val
            .get("items")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(parse_artist).collect())
            .unwrap_or_default())
    }

    pub fn get_artist_top_tracks(&mut self, artist_id: &str) -> Result<Vec<TrackInfo>, String> {
        let path = format!(
            "/v1/artists/{}/top-tracks?market={}",
            percent_encode(artist_id),
            self.cfg.market_code(),
        );
        let resp = self.request("GET", &path, None)?;
        let val: serde_json::Value = serde_json::from_str(&resp.body)
            .map_err(|_| "Could not read artist top tracks.".to_string())?;
        Ok(val
            .get("tracks")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(parse_item_as_track).collect())
            .unwrap_or_default())
    }

    pub fn get_recommendations(
        &mut self,
        seed_track: Option<&str>,
        seed_artist: Option<&str>,
    ) -> Result<Vec<TrackInfo>, String> {
        let mut params = vec!["limit=15".to_string()];
        if let Some(t) = seed_track.filter(|s| !s.is_empty()) {
            params.push(format!("seed_tracks={}", percent_encode(t)));
        }
        if let Some(a) = seed_artist.filter(|s| !s.is_empty()) {
            params.push(format!("seed_artists={}", percent_encode(a)));
        }
        let resp = self.request(
            "GET",
            &format!("/v1/recommendations?{}", params.join("&")),
            None,
        )?;
        let val: serde_json::Value = serde_json::from_str(&resp.body)
            .map_err(|_| "Could not read recommendations.".to_string())?;
        Ok(val
            .get("tracks")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(parse_item_as_track).collect())
            .unwrap_or_default())
    }

    pub fn search(&mut self, query: &str, filter: SearchFilter) -> Result<SearchResults, String> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(SearchResults::default());
        }
        let path = format!(
            "/v1/search?q={}&type={}&limit=12&market={}",
            percent_encode(q),
            filter.api_type(),
            self.cfg.market_code(),
        );
        let resp = self.request("GET", &path, None)?;
        let val: serde_json::Value =
            serde_json::from_str(&resp.body).map_err(|_| "Could not read search results.".to_string())?;
        let mut res = SearchResults::default();
        if let Some(arr) = val.pointer("/tracks/items").and_then(|v| v.as_array()) {
            res.tracks = arr.iter().filter_map(parse_item_as_track).collect();
        }
        if let Some(arr) = val.pointer("/albums/items").and_then(|v| v.as_array()) {
            res.albums = arr.iter().filter_map(parse_album).collect();
        }
        if let Some(arr) = val.pointer("/artists/items").and_then(|v| v.as_array()) {
            res.artists = arr.iter().filter_map(parse_artist).collect();
        }
        if let Some(arr) = val.pointer("/playlists/items").and_then(|v| v.as_array()) {
            res.playlists = arr.iter().filter_map(parse_playlist).collect();
        }
        if let Some(arr) = val.pointer("/shows/items").and_then(|v| v.as_array()) {
            res.shows = arr.iter().filter_map(parse_show).collect();
        }
        Ok(res)
    }

    /// Fetch synced or plain lyrics from LRCLIB (or custom `lyrics_base_url`).
    pub fn fetch_lyrics(&mut self, track: &TrackInfo) -> Result<Option<TrackLyrics>, String> {
        let dur_sec = (track.duration_ms / 1000).max(1);
        let url = format!(
            "{}/api/get?artist_name={}&track_name={}&album_name={}&duration={dur_sec}",
            self.cfg.lyrics_root(),
            percent_encode(&track.artists),
            percent_encode(&track.name),
            percent_encode(&track.album),
        );
        let mut headers = BTreeMap::new();
        headers.insert("Accept".into(), "application/json".into());
        headers.insert("User-Agent".into(), "CalicoOS-Spotify/0.3.0".into());
        let req = HttpReq {
            method: "GET".into(),
            url,
            headers,
            body: None,
            timeout_ms: Some(10_000),
        };
        let resp = self.send(&req);
        if resp.status == 404 {
            return Ok(None);
        }
        if !(200..300).contains(&resp.status) {
            return Err("Lyrics service is temporarily unavailable.".into());
        }
        Ok(parse_lrclib_response(
            &track.id,
            &track.name,
            &track.artists,
            &resp.body,
        ))
    }
}

/// Pick the best cover image URL (~300px, width in `240..=640`, closest to `300`,
/// falling back to the first valid `https://` URL) for fast Kindle downloads.
pub fn pick_spotify_image(images: Option<&serde_json::Value>) -> String {
    let Some(arr) = images.and_then(|v| v.as_array()) else {
        return String::new();
    };
    let mut best_in_range: Option<(u64, &str)> = None;
    let mut fallback: Option<&str> = None;
    for img in arr {
        let Some(url) = img.get("url").and_then(|u| u.as_str()).map(str::trim) else {
            continue;
        };
        if !url.starts_with("https://") || url.bytes().any(|b| b <= b' ' || b == b'"') {
            continue;
        }
        if fallback.is_none() {
            fallback = Some(url);
        }
        if let Some(w) = img.get("width").and_then(|w| w.as_u64()) {
            if (240..=640).contains(&w) {
                let dist = w.abs_diff(300);
                if best_in_range.is_none_or(|(best_d, _)| dist < best_d) {
                    best_in_range = Some((dist, url));
                }
            }
        }
    }
    best_in_range
        .map(|(_, u)| u)
        .or(fallback)
        .unwrap_or("")
        .to_string()
}

// ---------------- Safe JSON Parsers ----------------

fn parse_device(v: &serde_json::Value) -> Option<ConnectDevice> {
    let name = v.get("name").and_then(|x| x.as_str()).unwrap_or("Device");
    let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("");
    Some(ConnectDevice {
        id: id.to_string(),
        name: name.to_string(),
        device_type: v
            .get("type")
            .and_then(|x| x.as_str())
            .unwrap_or("Speaker")
            .to_string(),
        is_active: v.get("is_active").and_then(|x| x.as_bool()).unwrap_or(false),
        is_restricted: v
            .get("is_restricted")
            .and_then(|x| x.as_bool())
            .unwrap_or(false),
        volume_percent: v
            .get("volume_percent")
            .and_then(|x| x.as_u64())
            .unwrap_or(50)
            .min(100) as u8,
    })
}

fn parse_item_as_track(v: &serde_json::Value) -> Option<TrackInfo> {
    if v.is_null() {
        return None;
    }
    let name = v.get("name").and_then(|x| x.as_str())?;
    let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let uri = v
        .get("uri")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let item_type = v.get("type").and_then(|x| x.as_str()).unwrap_or("track");
    let is_episode = item_type == "episode" || v.get("show").is_some_and(|s| s.is_object());
    let duration_ms = v.get("duration_ms").and_then(|x| x.as_u64()).unwrap_or(0);
    let explicit = v.get("explicit").and_then(|x| x.as_bool()).unwrap_or(false);

    if is_episode {
        let show_name = v
            .pointer("/show/name")
            .and_then(|x| x.as_str())
            .unwrap_or("Podcast")
            .to_string();
        let publisher = v
            .pointer("/show/publisher")
            .and_then(|x| x.as_str())
            .unwrap_or(&show_name)
            .to_string();
        let release = v
            .get("release_date")
            .and_then(|x| x.as_str())
            .unwrap_or("");
        let year = release.get(..4).unwrap_or("").to_string();
        let mut image_url = pick_spotify_image(v.get("images"));
        if image_url.is_empty() {
            image_url = pick_spotify_image(v.pointer("/show/images"));
        }
        return Some(TrackInfo {
            id,
            uri,
            name: name.to_string(),
            artists: publisher,
            album: show_name.clone(),
            year,
            duration_ms,
            explicit,
            is_episode: true,
            show_name,
            artist_id: String::new(),
            image_url,
            features: None,
        });
    }

    let artists = v
        .get("artists")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|a| a.get("name").and_then(|n| n.as_str()))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let artist_id = v
        .pointer("/artists/0/id")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let album = v
        .pointer("/album/name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let year = v
        .pointer("/album/release_date")
        .and_then(|x| x.as_str())
        .and_then(|s| s.get(..4))
        .unwrap_or("")
        .to_string();
    let mut image_url = pick_spotify_image(v.pointer("/album/images"));
    if image_url.is_empty() {
        image_url = pick_spotify_image(v.get("images"));
    }
    if image_url.is_empty() {
        image_url = pick_spotify_image(v.pointer("/show/images"));
    }

    Some(TrackInfo {
        id,
        uri,
        name: name.to_string(),
        artists,
        album,
        year,
        duration_ms,
        explicit,
        is_episode: false,
        show_name: String::new(),
        artist_id,
        image_url,
        features: None,
    })
}

fn parse_playlist(v: &serde_json::Value) -> Option<PlaylistSummary> {
    if v.is_null() {
        return None;
    }
    let id = v.get("id").and_then(|x| x.as_str())?;
    let name = v.get("name").and_then(|x| x.as_str()).unwrap_or("Playlist");
    Some(PlaylistSummary {
        id: id.to_string(),
        uri: v
            .get("uri")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        name: name.to_string(),
        owner: v
            .pointer("/owner/display_name")
            .and_then(|x| x.as_str())
            .or_else(|| v.pointer("/owner/id").and_then(|x| x.as_str()))
            .unwrap_or("")
            .to_string(),
        track_count: v
            .pointer("/tracks/total")
            .and_then(|x| x.as_u64())
            .unwrap_or(0) as usize,
        description: decode_html_clean(
            v.get("description")
                .and_then(|x| x.as_str())
                .unwrap_or(""),
        ),
        image_url: pick_spotify_image(v.get("images")),
    })
}

fn parse_album(v: &serde_json::Value) -> Option<AlbumSummary> {
    if v.is_null() {
        return None;
    }
    let id = v.get("id").and_then(|x| x.as_str())?;
    let name = v.get("name").and_then(|x| x.as_str()).unwrap_or("Album");
    let artist = v
        .get("artists")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|a| a.get("name").and_then(|n| n.as_str()))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let year = v
        .get("release_date")
        .and_then(|x| x.as_str())
        .and_then(|s| s.get(..4))
        .unwrap_or("")
        .to_string();
    Some(AlbumSummary {
        id: id.to_string(),
        uri: v
            .get("uri")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        name: name.to_string(),
        artist,
        year,
        track_count: v
            .get("total_tracks")
            .and_then(|x| x.as_u64())
            .unwrap_or(0) as usize,
        image_url: pick_spotify_image(v.get("images")),
    })
}

fn parse_artist(v: &serde_json::Value) -> Option<ArtistSummary> {
    if v.is_null() {
        return None;
    }
    let id = v.get("id").and_then(|x| x.as_str())?;
    let name = v.get("name").and_then(|x| x.as_str()).unwrap_or("Artist");
    let genres = v
        .get("genres")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|g| g.as_str())
                .take(3)
                .collect::<Vec<_>>()
                .join(" · ")
        })
        .unwrap_or_default();
    Some(ArtistSummary {
        id: id.to_string(),
        uri: v
            .get("uri")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        name: name.to_string(),
        genres,
        followers: v
            .pointer("/followers/total")
            .and_then(|x| x.as_u64())
            .unwrap_or(0),
        image_url: pick_spotify_image(v.get("images")),
    })
}

fn parse_show(v: &serde_json::Value) -> Option<PodcastShow> {
    if v.is_null() {
        return None;
    }
    let id = v.get("id").and_then(|x| x.as_str())?;
    let name = v.get("name").and_then(|x| x.as_str()).unwrap_or("Show");
    Some(PodcastShow {
        id: id.to_string(),
        uri: v
            .get("uri")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        name: name.to_string(),
        publisher: v
            .get("publisher")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        episode_count: v
            .get("total_episodes")
            .and_then(|x| x.as_u64())
            .unwrap_or(0) as usize,
        image_url: pick_spotify_image(v.get("images")),
    })
}

fn parse_episode(
    v: &serde_json::Value,
    show_name: &str,
    show_image_url: &str,
) -> Option<EpisodeSummary> {
    if v.is_null() {
        return None;
    }
    let id = v.get("id").and_then(|x| x.as_str())?;
    let name = v.get("name").and_then(|x| x.as_str()).unwrap_or("Episode");
    let resume_position_ms = v
        .pointer("/resume_point/resume_position_ms")
        .and_then(|x| x.as_u64())
        .unwrap_or(0);
    let fully_played = v
        .pointer("/resume_point/fully_played")
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    let mut image_url = pick_spotify_image(v.get("images"));
    if image_url.is_empty() && !show_image_url.is_empty() {
        image_url = show_image_url.to_string();
    }
    Some(EpisodeSummary {
        id: id.to_string(),
        uri: v
            .get("uri")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        name: name.to_string(),
        show_name: show_name.to_string(),
        release_date: v
            .get("release_date")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        duration_ms: v.get("duration_ms").and_then(|x| x.as_u64()).unwrap_or(0),
        resume_position_ms,
        fully_played,
        image_url,
    })
}

fn extract_hhmm(iso: &str) -> String {
    if let Some((_, time_part)) = iso.split_once('T') {
        if let Some(hhmm) = time_part.get(..5) {
            return hhmm.to_string();
        }
    }
    iso.get(..10).unwrap_or("").to_string()
}

fn decode_html_clean(input: &str) -> String {
    // Strip simple HTML tags (like <a href="...">text</a>)
    let mut no_tags = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => no_tags.push(ch),
            _ => {}
        }
    }
    no_tags
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .trim()
        .to_string()
}
