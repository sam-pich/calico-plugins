//! Real Hinge (`prod-api.hingeaws.net`) and SendBird REST API client for `calico.hinge`.
//!
//! Wire protocol guarantees:
//! - Exact iOS Hinge mobile headers (`x-app-version`, `x-build-number`, `x-os-version`,
//!   `x-device-id`, `x-install-id`, `x-session-id`) and SendBird SDK headers (`sb-user-id`,
//!   `sb-access-token`, `sendbird`, `sb-user-agent`, `sb-sdk-user-agent`, `request-sent-timestamp`).
//! - Handles SMS initiation (`/identity/install` + `/auth/sms/v2/initiate`), SMS OTP verification
//!   (`/auth/sms/v2`), HTTP 412 Email 2FA challenge (`caseId` + `email` -> `/auth/device/validate`),
//!   and SendBird token authentication (`/message/authenticate`).
//! - Single-event HTTP budgets stay well below Calico's 12-request sandbox cap.
//! - Defensive camelCase + snake_case JSON parsing and `VisibleValue` unwrapping.
//! - Never bypasses WAF/CAPTCHA challenges; returns calm, zero-jargon human errors with all
//!   secret tokens redacted.

use crate::model::{
    format_height_cm, BoundingBox, ChatMessage, Coordinate, DiscoverFilter, IncomingLike,
    LikeDraft, LikeLimit, LikeTargetKind, MatchChannel, PhotoAsset, Preferences, PromptAnswer,
    PublicProfile, SessionCredentials, UserProfile, VideoOrVoicePrompt,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const DEFAULT_HINGE_BASE_URL: &str = "https://prod-api.hingeaws.net";
pub const DEFAULT_SENDBIRD_BASE_URL: &str =
    "https://api-3cdad91c-1e0d-4a0d-bbee-9671988bf9e9.sendbird.com";
pub const SENDBIRD_APP_ID: &str = "3CDAD91C-1E0D-4A0D-BBEE-9671988BF9E9";

const HINGE_APP_VERSION: &str = "10.16.0";
const HINGE_BUILD_NUMBER: &str = "12400";
const HINGE_OS_VERSION: &str = "26.0";
const SENDBIRD_SDK_VERSION: &str = "4.26.0";
const DEFAULT_TIMEOUT_MS: u64 = 12_000;
const MAX_HYDRATE_BATCH: usize = 12;

// ---------------- Calico Sandbox HTTP Wire Types ----------------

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

// ---------------- Plugin Configuration ----------------

#[derive(Debug, Clone, Default)]
pub struct ApiConfig {
    pub hinge_phone: String,
    pub hinge_identity_id: String,
    pub hinge_device_id: String,
    pub hinge_install_id: String,
    pub hinge_session_id: String,
    pub hinge_auth_token_secret: String,
    pub sendbird_auth_token_secret: String,
    pub api_base_url: String,
    pub sendbird_base_url: String,
}

impl ApiConfig {
    pub fn hinge_root(&self) -> String {
        let base = self.api_base_url.trim().trim_end_matches('/');
        if base.is_empty() {
            DEFAULT_HINGE_BASE_URL.into()
        } else {
            base.to_string()
        }
    }

    pub fn sendbird_root(&self) -> String {
        let base = self.sendbird_base_url.trim().trim_end_matches('/');
        if base.is_empty() {
            DEFAULT_SENDBIRD_BASE_URL.into()
        } else {
            base.to_string()
        }
    }

    pub fn has_secret_session(&self) -> bool {
        !self.hinge_auth_token_secret.trim().is_empty()
            && !self.hinge_identity_id.trim().is_empty()
    }

    pub fn is_custom_server(&self) -> bool {
        !self.api_base_url.trim().is_empty() || !self.sendbird_base_url.trim().is_empty()
    }

    pub fn fingerprint(&self) -> String {
        // FNV-1a 64-bit fingerprint over config & secret values (never exposes secrets).
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let fields = [
            self.hinge_phone.trim(),
            self.hinge_identity_id.trim(),
            self.hinge_device_id.trim(),
            self.hinge_install_id.trim(),
            self.hinge_session_id.trim(),
            self.hinge_auth_token_secret.trim(),
            self.sendbird_auth_token_secret.trim(),
            self.api_base_url.trim(),
            self.sendbird_base_url.trim(),
        ];
        for field in fields {
            for b in field.as_bytes() {
                hash ^= *b as u64;
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
            hash ^= 0xff;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        format!("{hash:016x}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OtpSubmitOutcome {
    SignedIn,
    Email2FaRequired { case_id: String, email: String },
}

// ---------------- Internal Subject Stub ----------------

struct SubjectStub {
    subject_id: String,
    rating_token: String,
    origin: String,
    standout_reason: String,
}

type PublicMaps = (BTreeMap<String, Value>, BTreeMap<String, Value>);

// ---------------- Hinge + SendBird Client ----------------

pub struct HingeClient<'a> {
    pub cfg: &'a ApiConfig,
    pub session: &'a mut SessionCredentials,
    pub session_dirty: bool,
    pub now_ms: i64,
    pub last_status: u16,
}

impl<'a> HingeClient<'a> {
    pub fn new(cfg: &'a ApiConfig, session: &'a mut SessionCredentials, now_ms: i64) -> Self {
        Self {
            cfg,
            session,
            session_dirty: false,
            now_ms,
            last_status: 0,
        }
    }

    pub fn ensure_device_ids(&mut self) {
        if self.session.device_id.trim().is_empty() {
            let cfg_val = self.cfg.hinge_device_id.trim();
            self.session.device_id = if !cfg_val.is_empty() {
                cfg_val.to_string()
            } else {
                random_uuid()
            };
            self.session_dirty = true;
        }
        if self.session.install_id.trim().is_empty() {
            let cfg_val = self.cfg.hinge_install_id.trim();
            self.session.install_id = if !cfg_val.is_empty() {
                cfg_val.to_string()
            } else {
                random_uuid()
            };
            self.session_dirty = true;
        }
        if self.session.session_id.trim().is_empty() {
            let cfg_val = self.cfg.hinge_session_id.trim();
            self.session.session_id = if !cfg_val.is_empty() {
                cfg_val.to_string()
            } else {
                random_uuid()
            };
            self.session_dirty = true;
        }
        if self.session.phone_number.trim().is_empty() && !self.cfg.hinge_phone.trim().is_empty() {
            self.session.phone_number = self.cfg.hinge_phone.trim().to_string();
            self.session_dirty = true;
        }
    }

    fn active_identity_id(&self) -> String {
        if !self.session.identity_id.trim().is_empty() {
            self.session.identity_id.trim().to_string()
        } else {
            self.cfg.hinge_identity_id.trim().to_string()
        }
    }

    fn active_hinge_token(&self) -> String {
        if !self.session.hinge_token.trim().is_empty() {
            self.session.hinge_token.trim().to_string()
        } else {
            self.cfg.hinge_auth_token_secret.trim().to_string()
        }
    }

    fn active_sendbird_token(&self) -> String {
        if !self.session.sendbird_token.trim().is_empty() {
            self.session.sendbird_token.trim().to_string()
        } else {
            self.cfg.sendbird_auth_token_secret.trim().to_string()
        }
    }

    fn require_hinge_auth(&self) -> Result<String, String> {
        let id = self.active_identity_id();
        let token = self.active_hinge_token();
        if id.is_empty() || token.is_empty() {
            Err("Sign in to your Hinge account to continue.".into())
        } else {
            Ok(id)
        }
    }

    fn redact(&self, text: &str) -> String {
        let mut out = text.to_string();
        for secret in [
            self.session.hinge_token.as_str(),
            self.session.sendbird_token.as_str(),
            self.cfg.hinge_auth_token_secret.as_str(),
            self.cfg.sendbird_auth_token_secret.as_str(),
        ] {
            let trimmed = secret.trim();
            if trimmed.len() >= 4 {
                out = out.replace(trimmed, "[redacted]");
            }
        }
        out
    }

    fn hinge_url(&self, path: &str) -> String {
        if path.starts_with("http://") || path.starts_with("https://") {
            path.to_string()
        } else {
            format!(
                "{}/{}",
                self.cfg.hinge_root(),
                path.trim_start_matches('/')
            )
        }
    }

    fn sendbird_url(&self, path: &str) -> String {
        if path.starts_with("http://") || path.starts_with("https://") {
            path.to_string()
        } else if path.starts_with("/v3/") {
            format!("{}{}", self.cfg.sendbird_root(), path)
        } else {
            format!(
                "{}/v3/{}",
                self.cfg.sendbird_root(),
                path.trim_start_matches('/')
            )
        }
    }

    fn hinge_headers(&self, include_auth: bool) -> BTreeMap<String, String> {
        let mut headers = BTreeMap::new();
        headers.insert("content-type".into(), "application/json".into());
        headers.insert("accept".into(), "*/*".into());
        headers.insert("accept-language".into(), "en-US".into());
        headers.insert("x-device-model-code".into(), "iPhone15,2".into());
        headers.insert("x-device-model".into(), "unknown".into());
        headers.insert("x-device-region".into(), "US".into());
        headers.insert("x-device-platform".into(), "iOS".into());
        headers.insert("x-app-version".into(), HINGE_APP_VERSION.into());
        headers.insert("x-build-number".into(), HINGE_BUILD_NUMBER.into());
        headers.insert("x-os-version".into(), HINGE_OS_VERSION.into());
        headers.insert("x-session-id".into(), self.session.session_id.clone());
        headers.insert("x-device-id".into(), self.session.device_id.clone());
        headers.insert("x-install-id".into(), self.session.install_id.clone());
        headers.insert(
            "user-agent".into(),
            format!("Hinge/{HINGE_BUILD_NUMBER} CFNetwork/3859.100.1 Darwin/25.0.0"),
        );
        if include_auth {
            let token = self.active_hinge_token();
            if !token.is_empty() {
                headers.insert("authorization".into(), format!("Bearer {token}"));
            }
        }
        headers
    }

    fn sendbird_headers(&self, has_body: bool) -> BTreeMap<String, String> {
        let mut headers = BTreeMap::new();
        headers.insert("accept".into(), "*/*".into());
        headers.insert("accept-language".into(), "en-US".into());
        headers.insert("sb-user-id".into(), self.active_identity_id());
        headers.insert("x-session-key".into(), self.session.session_id.clone());
        headers.insert("x-device-id".into(), self.session.device_id.clone());
        headers.insert("x-install-id".into(), self.session.install_id.clone());
        headers.insert(
            "request-sent-timestamp".into(),
            self.now_ms.max(0).to_string(),
        );
        headers.insert(
            "sendbird".into(),
            format!("iOS,{HINGE_OS_VERSION},{SENDBIRD_SDK_VERSION},{SENDBIRD_APP_ID}"),
        );
        headers.insert(
            "sb-user-agent".into(),
            format!("iOS/c{SENDBIRD_SDK_VERSION}///"),
        );
        headers.insert(
            "sb-sdk-user-agent".into(),
            format!(
                "main_sdk_info=chat/ios/{SENDBIRD_SDK_VERSION}&device_os_platform=ios&os_version={HINGE_OS_VERSION}"
            ),
        );
        headers.insert(
            "user-agent".into(),
            format!("Jios/{SENDBIRD_SDK_VERSION}"),
        );
        let sb_token = self.active_sendbird_token();
        if !sb_token.is_empty() {
            headers.insert("sb-access-token".into(), sb_token);
        }
        if has_body {
            headers.insert("content-type".into(), "application/json".into());
        }
        headers
    }

    fn send_raw(&mut self, req: &HttpReq) -> HttpResp {
        let resp = crate::host_http(req);
        self.last_status = resp.status;
        resp
    }

    fn hinge_request_raw(
        &mut self,
        method: &str,
        path: &str,
        body: Option<Value>,
        include_auth: bool,
    ) -> HttpResp {
        self.ensure_device_ids();
        let body_str = match body {
            Some(v) => Some(v.to_string()),
            None if matches!(method, "POST" | "PUT" | "PATCH" | "DELETE") => Some(String::new()),
            None => None,
        };
        let req = HttpReq {
            method: method.into(),
            url: self.hinge_url(path),
            headers: self.hinge_headers(include_auth),
            body: body_str,
            timeout_ms: Some(DEFAULT_TIMEOUT_MS),
        };
        self.send_raw(&req)
    }

    fn hinge_request_json(
        &mut self,
        method: &str,
        path: &str,
        body: Option<Value>,
        include_auth: bool,
    ) -> Result<Value, String> {
        let resp = self.hinge_request_raw(method, path, body, include_auth);
        self.parse_json_response(&resp)
    }

    fn sendbird_request_raw(
        &mut self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> HttpResp {
        self.ensure_device_ids();
        let has_body = body.is_some();
        let body_str = match body {
            Some(v) => Some(v.to_string()),
            None if matches!(method, "POST" | "PUT" | "PATCH" | "DELETE") => Some(String::new()),
            None => None,
        };
        let req = HttpReq {
            method: method.into(),
            url: self.sendbird_url(path),
            headers: self.sendbird_headers(has_body),
            body: body_str,
            timeout_ms: Some(DEFAULT_TIMEOUT_MS),
        };
        self.send_raw(&req)
    }

    fn sendbird_request_json(
        &mut self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, String> {
        let resp = self.sendbird_request_raw(method, path, body.clone());
        if (resp.status == 401 || resp.status == 403) && self.require_hinge_auth().is_ok() {
            // Attempt one silent SendBird token refresh and retry once.
            if self.authenticate_sendbird().is_ok() {
                let retry = self.sendbird_request_raw(method, path, body);
                return self.parse_json_response(&retry);
            }
        }
        self.parse_json_response(&resp)
    }

    fn parse_json_response(&self, resp: &HttpResp) -> Result<Value, String> {
        if looks_like_challenge(&resp.body) {
            return Err(
                "Hinge requested verification on your phone. Open Hinge on your phone or try again shortly."
                    .into(),
            );
        }
        if !(200..300).contains(&resp.status) && resp.status != 204 {
            return Err(self.map_http_error(resp));
        }
        if resp.status == 204 || resp.body.trim().is_empty() {
            return Ok(Value::Object(Map::new()));
        }
        serde_json::from_str::<Value>(&resp.body)
            .map_err(|_| "Could not read Hinge's reply right now. Please try again.".to_string())
    }

    fn map_http_error(&self, resp: &HttpResp) -> String {
        if looks_like_challenge(&resp.body) {
            return "Hinge requested verification on your phone. Open Hinge on your phone or try again shortly."
                .into();
        }
        let msg = match resp.status {
            0 => {
                let raw = resp.error.as_deref().unwrap_or("").to_ascii_lowercase();
                if raw.contains("allowlist")
                    || raw.contains("permission")
                    || raw.contains("blocked")
                {
                    "That server address is not allowed. Check your Hinge settings."
                } else {
                    "Could not reach Hinge. Check your Wi-Fi connection and try again."
                }
            }
            400 => "Hinge could not accept that request. Please check your entry and try again.",
            401 => "Your Hinge session expired. Sign in again to continue.",
            403 => "Hinge asked to verify your sign-in on your phone. Open Hinge on your phone or sign in again.",
            404 => "That profile or conversation is no longer available.",
            409 => "That action is already completed. Refresh and try again.",
            426 => "Hinge requested a newer app version. Update Hinge in Apps -> Repos.",
            429 => "Hinge asked to slow down for a moment. Please wait a minute and try again.",
            500..=599 => "Hinge is temporarily unavailable. Please try again shortly.",
            _ => "Hinge could not respond right now. Please try again.",
        };
        self.redact(msg)
    }

    // ---------------- 1. Authentication ----------------

    pub fn initiate_sms(&mut self, phone: &str) -> Result<(), String> {
        let normalized = normalize_phone_number(phone);
        if normalized.is_empty() {
            return Err(
                "Enter your phone number with country code (for example +15551234567).".into(),
            );
        }
        self.ensure_device_ids();
        self.session.phone_number = normalized.clone();
        self.session_dirty = true;

        if !self.session.installed {
            let install_body = json!({ "installId": &self.session.install_id });
            let inst_resp =
                self.hinge_request_raw("POST", "/identity/install", Some(install_body), false);
            if inst_resp.status != 409 {
                let _ = self.parse_json_response(&inst_resp)?;
            }
            self.session.installed = true;
            self.session_dirty = true;
        }

        let body = json!({
            "deviceId": &self.session.device_id,
            "phoneNumber": &normalized,
        });
        let _ = self.hinge_request_json("POST", "/auth/sms/v2/initiate", Some(body), false)?;
        Ok(())
    }

    pub fn submit_sms_otp(&mut self, otp: &str) -> Result<OtpSubmitOutcome, String> {
        let code: String = otp.chars().filter(|c| !c.is_whitespace()).collect();
        if code.is_empty() {
            return Err("Enter the verification code sent to your phone.".into());
        }
        self.ensure_device_ids();
        let phone = if !self.session.phone_number.trim().is_empty() {
            self.session.phone_number.trim().to_string()
        } else {
            normalize_phone_number(&self.cfg.hinge_phone)
        };
        if phone.is_empty() {
            return Err("Enter your phone number first to request a verification code.".into());
        }

        let body = json!({
            "installId": &self.session.install_id,
            "deviceId": &self.session.device_id,
            "phoneNumber": &phone,
            "otp": &code,
        });
        let resp = self.hinge_request_raw("POST", "/auth/sms/v2", Some(body), false);

        if resp.status == 412 {
            let parsed = serde_json::from_str::<Value>(&resp.body).unwrap_or(Value::Null);
            let case_id = extract_nested_str(&parsed, &["caseId", "case_id"]).unwrap_or_default();
            let email = extract_nested_str(&parsed, &["email", "maskedEmail", "emailAddress"])
                .unwrap_or_default();
            if case_id.is_empty() {
                return Err(
                    "Hinge requested email verification. Check your email or use Phone QR sign-in."
                        .into(),
                );
            }
            return Ok(OtpSubmitOutcome::Email2FaRequired { case_id, email });
        }

        if resp.status == 400 || resp.status == 401 {
            return Err(
                "That code was not accepted. Check your text messages or request a new code."
                    .into(),
            );
        }

        let val = self.parse_json_response(&resp)?;
        self.apply_login_tokens(&val)?;
        if !self.session.has_sendbird_auth() {
            let _ = self.authenticate_sendbird();
        }
        Ok(OtpSubmitOutcome::SignedIn)
    }

    pub fn submit_email_code(&mut self, case_id: &str, code: &str) -> Result<(), String> {
        let clean_code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
        if clean_code.is_empty() {
            return Err("Enter the verification code sent to your email.".into());
        }
        if case_id.trim().is_empty() {
            return Err("Email verification expired. Start sign-in again.".into());
        }
        self.ensure_device_ids();

        let body = json!({
            "installId": &self.session.install_id,
            "code": &clean_code,
            "caseId": case_id.trim(),
            "deviceId": &self.session.device_id,
        });
        let resp = self.hinge_request_raw("POST", "/auth/device/validate", Some(body), false);
        if resp.status == 400 || resp.status == 401 {
            return Err(
                "That email verification code was not accepted. Please check and try again.".into(),
            );
        }
        let val = self.parse_json_response(&resp)?;
        self.apply_login_tokens(&val)?;
        if !self.session.has_sendbird_auth() {
            let _ = self.authenticate_sendbird();
        }
        Ok(())
    }

    pub fn authenticate_sendbird(&mut self) -> Result<(), String> {
        let _ = self.require_hinge_auth()?;
        let val = self.hinge_request_json(
            "POST",
            "/message/authenticate",
            Some(json!({ "refresh": false })),
            true,
        )?;
        let sb_obj = get_val_any(&val, &["sendbirdAuthToken", "sendbird_auth_token"]).unwrap_or(&val);
        let token = get_str_any(sb_obj, &["token"]).unwrap_or_default();
        if token.is_empty() {
            return Err("Could not connect Hinge messaging right now. Please try again.".into());
        }
        self.session.sendbird_token = token;
        self.session.sendbird_expires = get_str_any(sb_obj, &["expires"]).unwrap_or_default();
        self.session_dirty = true;
        Ok(())
    }

    fn apply_login_tokens(&mut self, val: &Value) -> Result<(), String> {
        let hinge_obj =
            get_val_any(val, &["hingeAuthToken", "hinge_auth_token"]).unwrap_or(val);
        let identity_id =
            get_str_any(hinge_obj, &["identityId", "identity_id", "userId", "user_id"])
                .unwrap_or_default();
        let token = get_str_any(hinge_obj, &["token"]).unwrap_or_default();
        let expires = get_str_any(hinge_obj, &["expires"]).unwrap_or_default();

        if identity_id.is_empty() || token.is_empty() {
            return Err("Hinge did not finish signing you in. Please try again.".into());
        }
        self.session.identity_id = identity_id;
        self.session.hinge_token = token;
        self.session.hinge_expires = expires;

        if let Some(sb_obj) = get_val_any(val, &["sendbirdAuthToken", "sendbird_auth_token"]) {
            if let Some(sb_token) = get_str_any(sb_obj, &["token"]).filter(|s| !s.is_empty()) {
                self.session.sendbird_token = sb_token;
                self.session.sendbird_expires =
                    get_str_any(sb_obj, &["expires"]).unwrap_or_default();
            }
        }
        self.session_dirty = true;
        Ok(())
    }

    // ---------------- 2. Prompts, Limits, Discover & Standouts ----------------

    pub fn fetch_prompts(&mut self) -> Result<BTreeMap<String, String>, String> {
        #[derive(Deserialize)]
        struct PromptItem {
            #[serde(default, alias = "promptId", alias = "prompt_id")]
            id: String,
            #[serde(default, alias = "question", alias = "text")]
            prompt: String,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum PromptsEnvelope {
            Wrapped { prompts: Vec<PromptItem> },
            Bare(Vec<PromptItem>),
        }

        let _ = self.require_hinge_auth()?;
        let resp = self.hinge_request_raw("POST", "/prompts", Some(json!({})), true);
        if looks_like_challenge(&resp.body) {
            return Err(
                "Hinge requested verification on your phone. Open Hinge on your phone or try again shortly."
                    .into(),
            );
        }
        if !(200..300).contains(&resp.status) {
            return Err(self.map_http_error(&resp));
        }
        if resp.body.trim().is_empty() {
            return Ok(BTreeMap::new());
        }
        let parsed = serde_json::from_str::<PromptsEnvelope>(&resp.body)
            .map_err(|_| "Could not read Hinge's reply right now. Please try again.".to_string())?;
        let items = match parsed {
            PromptsEnvelope::Wrapped { prompts } => prompts,
            PromptsEnvelope::Bare(prompts) => prompts,
        };
        let mut catalog = BTreeMap::new();
        for item in items {
            let id = item.id.trim();
            let text = item.prompt.trim();
            if !id.is_empty() && !text.is_empty() {
                catalog.insert(id.to_string(), text.to_string());
            }
        }
        Ok(catalog)
    }

    pub fn fetch_like_limit(&mut self) -> Result<LikeLimit, String> {
        let _ = self.require_hinge_auth()?;
        let val = self.hinge_request_json("GET", "/likelimit", None, true)?;
        let likes = get_i64_any(
            &val,
            &["likesLeft", "likes", "remainingLikes", "remaining_likes"],
        )
        .unwrap_or(0) as i32;
        let paid_roses = get_i64_any(
            &val,
            &["superlikesLeft", "superlikes", "roses", "remainingSuperlikes"],
        )
        .unwrap_or(0);
        let free_roses = get_i64_any(&val, &["freeSuperlikesLeft", "free_superlikes_left"])
            .unwrap_or(0);
        let superlikes = (paid_roses + free_roses).max(0) as i32;
        Ok(LikeLimit { likes, superlikes })
    }

    pub fn fetch_recommendations(
        &mut self,
        filter: DiscoverFilter,
        prompts: &BTreeMap<String, String>,
    ) -> Result<Vec<PublicProfile>, String> {
        let identity_id = self.require_hinge_auth()?;
        let body = json!({
            "playerId": identity_id,
            "newHere": filter.new_here(),
            "activeToday": filter.active_today(),
        });
        let val = self.hinge_request_json("POST", "/rec/v2", Some(body), true)?;
        let top_view_token = get_str_any(&val, &["viewToken", "view_token"]).unwrap_or_default();

        let mut feed_batches: Vec<(String, Vec<SubjectStub>)> = Vec::new();
        let mut seen = BTreeSet::new();
        let mut total = 0usize;
        if let Some(feeds) = get_val_any(&val, &["feeds"]).and_then(Value::as_array) {
            for feed in feeds {
                if total >= MAX_HYDRATE_BATCH {
                    break;
                }
                let feed_origin = get_str_any(feed, &["origin"])
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "compatibles".into());
                let feed_vt = get_str_any(feed, &["viewToken", "view_token"])
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| top_view_token.clone());
                let mut stubs = Vec::new();
                if let Some(subjects) = get_val_any(feed, &["subjects"]).and_then(Value::as_array) {
                    for subj in subjects {
                        if total >= MAX_HYDRATE_BATCH {
                            break;
                        }
                        let subject_id =
                            get_str_any(subj, &["subjectId", "subject_id", "userId", "id"])
                                .unwrap_or_default();
                        if subject_id.is_empty() || !seen.insert(subject_id.clone()) {
                            continue;
                        }
                        let rating_token =
                            get_str_any(subj, &["ratingToken", "rating_token"]).unwrap_or_default();
                        let origin = get_str_any(subj, &["origin"])
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| feed_origin.clone());
                        stubs.push(SubjectStub {
                            subject_id,
                            rating_token,
                            origin,
                            standout_reason: String::new(),
                        });
                        total += 1;
                    }
                }
                if !stubs.is_empty() {
                    if let Some((_, existing)) =
                        feed_batches.iter_mut().find(|(vt, _)| vt == &feed_vt)
                    {
                        existing.extend(stubs);
                    } else {
                        feed_batches.push((feed_vt, stubs));
                    }
                }
            }
        }
        let mut out = Vec::with_capacity(total);
        for (vt, stubs) in feed_batches {
            let vt_opt = (!vt.is_empty()).then_some(vt.as_str());
            let mut batch = self.hydrate_profiles(stubs, prompts, false, vt_opt)?;
            out.append(&mut batch);
        }
        Ok(out)
    }

    pub fn repeat_skipped(&mut self) -> Result<(), String> {
        let _ = self.require_hinge_auth()?;
        let _ = self.hinge_request_json("GET", "/user/repeat", None, true)?;
        Ok(())
    }

    pub fn fetch_standouts(
        &mut self,
        prompts: &BTreeMap<String, String>,
    ) -> Result<Vec<PublicProfile>, String> {
        let _ = self.require_hinge_auth()?;
        let val = self.hinge_request_json("GET", "/standouts/v3", None, true)?;

        let mut stubs = Vec::new();
        let mut seen = BTreeSet::new();
        let mut push_list = |items: &[Value]| {
            for item in items {
                let subject_id =
                    get_str_any(item, &["subjectId", "subject_id", "userId", "user_id", "id"])
                        .unwrap_or_default();
                if subject_id.is_empty() || !seen.insert(subject_id.clone()) {
                    continue;
                }
                let rating_token =
                    get_str_any(item, &["ratingToken", "rating_token"]).unwrap_or_default();
                let origin = get_str_any(item, &["origin"])
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "standouts".into());
                let reason = get_str_any(
                    item,
                    &["reason", "highlight", "standoutReason", "standout_reason"],
                )
                .unwrap_or_default();
                stubs.push(SubjectStub {
                    subject_id,
                    rating_token,
                    origin,
                    standout_reason: reason,
                });
            }
        };

        if let Some(arr) = get_val_any(&val, &["standouts"]).and_then(Value::as_array) {
            push_list(arr);
        }
        if let Some(arr) = get_val_any(&val, &["free"]).and_then(Value::as_array) {
            push_list(arr);
        }
        if let Some(arr) = get_val_any(&val, &["paid"]).and_then(Value::as_array) {
            push_list(arr);
        }
        if let Some(feeds) = get_val_any(&val, &["feeds"]).and_then(Value::as_array) {
            for feed in feeds {
                if let Some(subjects) = get_val_any(feed, &["subjects"]).and_then(Value::as_array) {
                    push_list(subjects);
                }
            }
        }
        if let Some(arr) = val.as_array() {
            push_list(arr);
        }

        let view_token = get_str_any(&val, &["viewToken", "view_token"]).unwrap_or_default();
        let vt_opt = (!view_token.is_empty()).then_some(view_token.as_str());
        self.hydrate_profiles(stubs, prompts, true, vt_opt)
    }

    fn hydrate_profiles(
        &mut self,
        stubs: Vec<SubjectStub>,
        prompts: &BTreeMap<String, String>,
        is_standout: bool,
        view_token: Option<&str>,
    ) -> Result<Vec<PublicProfile>, String> {
        if stubs.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<String> = stubs
            .iter()
            .take(MAX_HYDRATE_BATCH)
            .map(|s| s.subject_id.clone())
            .collect();
        let (users_map, contents_map) = self.fetch_public_maps(&ids, view_token)?;

        let mut out = Vec::with_capacity(ids.len());
        for stub in stubs.into_iter().take(MAX_HYDRATE_BATCH) {
            let user_val = users_map.get(&stub.subject_id);
            let content_val = contents_map.get(&stub.subject_id);
            let mut profile = build_public_profile(
                &stub.subject_id,
                &stub.rating_token,
                &stub.origin,
                user_val,
                content_val,
                prompts,
            );
            profile.is_standout = is_standout;
            profile.standout_reason = stub.standout_reason;
            out.push(profile);
        }
        Ok(out)
    }

    fn fetch_public_maps(
        &mut self,
        ids: &[String],
        view_token: Option<&str>,
    ) -> Result<PublicMaps, String> {
        let cleaned = clean_user_ids(ids);
        if cleaned.is_empty() {
            return Ok((BTreeMap::new(), BTreeMap::new()));
        }
        let vt = view_token.map(str::trim).filter(|s| !s.is_empty());
        let (users_val, content_val) = if let Some(token) = vt {
            let payload = json!({
                "ids": &cleaned,
                "viewToken": token,
            });
            let u_resp = self.hinge_request_raw("POST", "/user/v3/public", Some(payload.clone()), true);
            if u_resp.status == 404 || u_resp.status == 405 {
                let csv = cleaned.join(",");
                let u = self.hinge_request_json("GET", &format!("/user/v3/public?ids={csv}"), None, true)?;
                let c = self.hinge_request_json("GET", &format!("/content/v2/public?ids={csv}"), None, true)?;
                (u, c)
            } else {
                let u = self.parse_json_response(&u_resp)?;
                let c = self.hinge_request_json("POST", "/content/v2/public", Some(payload), true)?;
                (u, c)
            }
        } else {
            let csv = cleaned.join(",");
            let u = self.hinge_request_json(
                "GET",
                &format!("/user/v3/public?ids={csv}"),
                None,
                true,
            )?;
            let c = self.hinge_request_json(
                "GET",
                &format!("/content/v2/public?ids={csv}"),
                None,
                true,
            )?;
            (u, c)
        };

        let users_map = index_by_user_id(&users_val, &cleaned);
        let contents_map = index_by_user_id(&content_val, &cleaned);
        Ok((users_map, contents_map))
    }

    // ---------------- 3. Skip, Like, Comment & Rose ----------------

    pub fn skip_profile(
        &mut self,
        subject_id: &str,
        rating_token: &str,
        origin: &str,
    ) -> Result<(), String> {
        let _ = self.require_hinge_auth()?;
        self.ensure_device_ids();
        let effective_origin = if origin.trim().is_empty() {
            "compatibles"
        } else {
            origin.trim()
        };
        let payload = json!({
            "ratingId": random_uuid(),
            "hcmRunId": Value::Null,
            "sessionId": &self.session.session_id,
            "content": Value::Null,
            "created": iso_no_millis(self.now_ms),
            "ratingToken": rating_token,
            "initiatedWith": Value::Null,
            "rating": "skip",
            "hasPairing": false,
            "origin": effective_origin,
            "subjectId": subject_id,
        });
        let _ = self.hinge_request_json("POST", "/rate/v2/initiate", Some(payload), true)?;
        Ok(())
    }

    pub fn send_like(&mut self, draft: &LikeDraft) -> Result<bool, String> {
        let _ = self.require_hinge_auth()?;
        self.ensure_device_ids();
        let comment = draft.comment.trim();
        let hcm_run_id: Option<String> = if !comment.is_empty() {
            self.run_text_review(comment, &draft.subject_id)?
        } else {
            None
        };

        let mut content_obj = Map::new();
        if !comment.is_empty() {
            content_obj.insert("comment".into(), Value::String(comment.to_string()));
        }
        match draft.target_kind {
            LikeTargetKind::Photo => {
                if let Some(photo) = &draft.photo {
                    let mut p = Map::new();
                    p.insert("url".into(), Value::String(unoptimize_hinge_photo_url(&photo.url)));
                    if !photo.content_id.is_empty() {
                        p.insert("contentId".into(), Value::String(photo.content_id.clone()));
                    }
                    if !photo.cdn_id.is_empty() {
                        p.insert("cdnId".into(), Value::String(photo.cdn_id.clone()));
                    }
                    if let Some(bb) = &photo.bounding_box {
                        if let Ok(v) = serde_json::to_value(bb) {
                            p.insert("boundingBox".into(), v);
                        }
                    }
                    p.insert("selfieVerified".into(), Value::Bool(photo.selfie_verified));
                    content_obj.insert("photo".into(), Value::Object(p));
                }
            }
            LikeTargetKind::Prompt => {
                let mut pr = Map::new();
                if let Some(prompt) = &draft.prompt {
                    pr.insert("answer".into(), Value::String(prompt.answer.clone()));
                    if !prompt.content_id.is_empty() {
                        pr.insert("contentId".into(), Value::String(prompt.content_id.clone()));
                    }
                    pr.insert("question".into(), Value::String(prompt.question.clone()));
                } else {
                    pr.insert("answer".into(), Value::String(draft.target_excerpt.clone()));
                    pr.insert(
                        "question".into(),
                        Value::String(draft.target_heading.clone()),
                    );
                }
                content_obj.insert("prompt".into(), Value::Object(pr));
            }
        }

        let effective_origin = if draft.origin.trim().is_empty() {
            if draft.from_standouts {
                "standouts"
            } else {
                "compatibles"
            }
        } else {
            draft.origin.trim()
        };

        let payload = json!({
            "ratingId": random_uuid(),
            "hcmRunId": &hcm_run_id,
            "sessionId": &self.session.session_id,
            "content": Value::Object(content_obj),
            "created": iso_no_millis(self.now_ms),
            "ratingToken": &draft.rating_token,
            "initiatedWith": if draft.use_rose { "superlike" } else { "standard" },
            "rating": if !comment.is_empty() { "note" } else { "like" },
            "hasPairing": false,
            "origin": effective_origin,
            "subjectId": &draft.subject_id,
        });

        let val = self.hinge_request_json("POST", "/rate/v2/initiate", Some(payload), true)?;
        Ok(response_indicates_match(&val))
    }

    fn run_text_review(&mut self, text: &str, receiver_id: &str) -> Result<Option<String>, String> {
        let body = json!({
            "text": text,
            "receiverId": receiver_id,
        });
        let resp = self.hinge_request_raw("POST", "/flag/textreview", Some(body), true);
        if resp.status == 401 || resp.status == 403 || resp.status == 429 {
            return Err(self.map_http_error(&resp));
        }
        if !(200..300).contains(&resp.status) {
            return Ok(None);
        }
        let val = serde_json::from_str::<Value>(&resp.body).unwrap_or(Value::Null);
        Ok(get_str_any(&val, &["hcmRunId", "hcm_run_id"]).filter(|s| !s.is_empty()))
    }

    // ---------------- 4. Likes You ----------------

    pub fn fetch_incoming_likes(
        &mut self,
        prompts: &BTreeMap<String, String>,
    ) -> Result<Vec<IncomingLike>, String> {
        let _ = self.require_hinge_auth()?;
        let val = self.hinge_request_json("GET", "/like/v2", None, true)?;

        let items = get_val_any(&val, &["likes"])
            .and_then(Value::as_array)
            .or_else(|| val.as_array())
            .cloned()
            .unwrap_or_default();

        let mut likes = Vec::new();
        let mut ids = Vec::new();
        let mut seen = BTreeSet::new();

        for item in &items {
            let rating = get_val_any(item, &["rating"]).unwrap_or(item);
            let subject_id = get_str_any(item, &["subjectId", "subject_id", "userId"])
                .or_else(|| get_str_any(rating, &["subjectId", "subject_id", "userId"]))
                .unwrap_or_default();
            if subject_id.is_empty() || !seen.insert(subject_id.clone()) {
                continue;
            }
            let rating_id = get_str_any(rating, &["ratingId", "rating_id", "id"])
                .or_else(|| get_str_any(item, &["ratingId", "rating_id", "id"]))
                .unwrap_or_default();
            let rating_token = get_str_any(rating, &["ratingToken", "rating_token"])
                .or_else(|| get_str_any(item, &["ratingToken", "rating_token"]))
                .unwrap_or_default();
            let origin = get_str_any(rating, &["origin"])
                .or_else(|| get_str_any(item, &["origin"]))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "likes".into());
            let created = get_str_any(rating, &["created", "timestamp"])
                .or_else(|| get_str_any(item, &["created", "timestamp"]))
                .unwrap_or_default();
            let initiated_with =
                get_str_any(rating, &["initiatedWith", "initiated_with"]).unwrap_or_default();
            let is_rose = initiated_with.eq_ignore_ascii_case("superlike")
                || get_bool_any(rating, &["isRose", "is_rose", "superlike"]).unwrap_or(false)
                || get_bool_any(item, &["isRose", "is_rose", "superlike"]).unwrap_or(false);

            let content = get_val_any(rating, &["content"])
                .or_else(|| get_val_any(item, &["content"]))
                .unwrap_or(&Value::Null);
            let comment = get_str_any(content, &["comment", "note"])
                .or_else(|| get_str_any(rating, &["comment", "note"]))
                .unwrap_or_default();

            let (liked_item_label, liked_item_excerpt) =
                describe_liked_content(content, prompts);

            ids.push(subject_id.clone());
            likes.push(IncomingLike {
                subject_id,
                rating_id,
                rating_token,
                origin,
                comment,
                liked_item_label,
                liked_item_excerpt,
                is_rose,
                created,
                profile: None,
            });
        }

        if !ids.is_empty() {
            let like_vt = get_str_any(&val, &["viewToken", "view_token"]).unwrap_or_default();
            let vt_opt = (!like_vt.is_empty()).then_some(like_vt.as_str());
            let hydrate_ids: Vec<String> = ids.into_iter().take(MAX_HYDRATE_BATCH).collect();
            let (users_map, contents_map) = self.fetch_public_maps(&hydrate_ids, vt_opt)?;
            for like in &mut likes {
                let u = users_map.get(&like.subject_id);
                let c = contents_map.get(&like.subject_id);
                if u.is_some() || c.is_some() {
                    like.profile = Some(build_public_profile(
                        &like.subject_id,
                        &like.rating_token,
                        &like.origin,
                        u,
                        c,
                        prompts,
                    ));
                }
            }
        }

        Ok(likes)
    }

    pub fn fetch_single_public_profile(
        &mut self,
        subject_id: &str,
        rating_token: &str,
        origin: &str,
        prompts: &BTreeMap<String, String>,
    ) -> Result<Option<PublicProfile>, String> {
        let _ = self.require_hinge_auth()?;
        let id = subject_id.trim();
        if id.is_empty() {
            return Ok(None);
        }
        let ids = vec![id.to_string()];
        let (users_map, contents_map) = self.fetch_public_maps(&ids, None)?;
        let u = users_map.get(id);
        let c = contents_map.get(id);
        if u.is_some() || c.is_some() {
            Ok(Some(build_public_profile(
                id,
                rating_token,
                origin,
                u,
                c,
                prompts,
            )))
        } else {
            Ok(None)
        }
    }

    pub fn respond_like(&mut self, like: &IncomingLike, accept: bool) -> Result<bool, String> {
        let _ = self.require_hinge_auth()?;
        self.ensure_device_ids();
        let rating_id = if !like.rating_id.trim().is_empty() {
            like.rating_id.trim().to_string()
        } else {
            random_uuid()
        };
        let origin = if like.origin.trim().is_empty() {
            "likes"
        } else {
            like.origin.trim()
        };
        let payload = json!({
            "ratingId": &rating_id,
            "sessionId": &self.session.session_id,
            "created": iso_no_millis(self.now_ms),
            "subjectId": &like.subject_id,
            "ratingToken": &like.rating_token,
            "origin": origin,
            "rating": if accept { "like" } else { "skip" },
            "hasPairing": false,
        });
        let val = self.hinge_request_json("POST", "/rate/v2/respond", Some(payload), true)?;
        Ok(accept || response_indicates_match(&val))
    }

    // ---------------- 5. Matches & SendBird Chat ----------------

    pub fn fetch_matches(
        &mut self,
        prompts: &BTreeMap<String, String>,
    ) -> Result<Vec<MatchChannel>, String> {
        let self_id = self.require_hinge_auth()?;
        self.ensure_device_ids();

        if !self.session.has_sendbird_auth() {
            let _ = self.authenticate_sendbird();
        }

        let conn_val = self.hinge_request_json("GET", "/connection/v2", None, true)?;
        let mut by_peer: BTreeMap<String, MatchChannel> = BTreeMap::new();

        if let Some(conns) = get_val_any(&conn_val, &["connections"])
            .and_then(Value::as_array)
            .or_else(|| conn_val.as_array())
        {
            for item in conns {
                let peer_id = get_str_any(item, &["subjectId", "subject_id", "userId", "id"])
                    .unwrap_or_default();
                if peer_id.is_empty() || peer_id == self_id {
                    continue;
                }
                let initiator_id =
                    get_str_any(item, &["initiatorId", "initiator_id"]).unwrap_or_default();
                let channel_url =
                    get_str_any(item, &["channelUrl", "channel_url"]).unwrap_or_default();
                let match_note = get_str_any(item, &["matchNote", "match_note", "comment"])
                    .unwrap_or_default();
                let created_ms =
                    parse_ts_ms(get_val_any(item, &["created", "createdAt", "created_at"]))
                        .unwrap_or(0);
                let your_turn = initiator_id.is_empty() || initiator_id != self_id;

                by_peer.insert(
                    peer_id.clone(),
                    MatchChannel {
                        channel_url,
                        peer_id,
                        peer_name: String::new(),
                        peer_age: 0,
                        peer_photo_url: String::new(),
                        peer_location: String::new(),
                        initiator_id,
                        match_note,
                        last_message: String::new(),
                        last_sender_id: String::new(),
                        last_message_at_ms: created_ms,
                        your_turn,
                        unread_count: 0,
                    },
                );
            }
        }

        // Merge SendBird group channels (best-effort if SendBird token is available).
        if !self.active_sendbird_token().is_empty() {
            let path = sendbird_channels_path(&self_id, 50);
            if let Ok(sb_val) = self.sendbird_request_json("GET", &path, None) {
                if let Some(channels) = get_val_any(&sb_val, &["channels"]).and_then(Value::as_array)
                {
                    for ch in channels {
                        let channel_url =
                            get_str_any(ch, &["channelUrl", "channel_url"]).unwrap_or_default();
                        if channel_url.is_empty() {
                            continue;
                        }
                        let mut peer_id = String::new();
                        let mut peer_name = String::new();
                        let mut peer_photo = String::new();
                        if let Some(members) =
                            get_val_any(ch, &["members"]).and_then(Value::as_array)
                        {
                            for m in members {
                                let uid =
                                    get_str_any(m, &["userId", "user_id"]).unwrap_or_default();
                                if !uid.is_empty() && uid != self_id {
                                    peer_id = uid;
                                    peer_name = get_str_any(m, &["nickname", "name"])
                                        .unwrap_or_default();
                                    peer_photo = get_str_any(m, &["profileUrl", "profile_url"])
                                        .map(|u| optimize_hinge_photo_url(&u))
                                        .unwrap_or_default();
                                    break;
                                }
                            }
                        }
                        if peer_id.is_empty() {
                            continue;
                        }
                        let last_msg_val = get_val_any(ch, &["lastMessage", "last_message"]);
                        let (last_message, last_sender_id, last_ts) =
                            if let Some(lm) = last_msg_val.filter(|v| v.is_object()) {
                                let text = get_str_any(lm, &["message", "data"])
                                    .unwrap_or_default();
                                let sender = get_val_any(lm, &["user"])
                                    .and_then(|u| get_str_any(u, &["userId", "user_id"]))
                                    .unwrap_or_default();
                                let ts = parse_ts_ms(get_val_any(lm, &["createdAt", "created_at"]))
                                    .unwrap_or(0);
                                (text, sender, ts)
                            } else {
                                (
                                    String::new(),
                                    String::new(),
                                    parse_ts_ms(get_val_any(
                                        ch,
                                        &["updatedAt", "updated_at", "createdAt", "created_at"],
                                    ))
                                    .unwrap_or(0),
                                )
                            };
                        let unread = get_i64_any(
                            ch,
                            &["unreadMessageCount", "unread_message_count", "unreadCount"],
                        )
                        .unwrap_or(0)
                        .max(0) as u32;

                        let entry = by_peer.entry(peer_id.clone()).or_insert_with(|| MatchChannel {
                            channel_url: channel_url.clone(),
                            peer_id: peer_id.clone(),
                            peer_name: String::new(),
                            peer_age: 0,
                            peer_photo_url: String::new(),
                            peer_location: String::new(),
                            initiator_id: String::new(),
                            match_note: String::new(),
                            last_message: String::new(),
                            last_sender_id: String::new(),
                            last_message_at_ms: 0,
                            your_turn: true,
                            unread_count: 0,
                        });
                        entry.channel_url = channel_url;
                        if entry.peer_name.is_empty() && !peer_name.is_empty() {
                            entry.peer_name = peer_name;
                        }
                        if entry.peer_photo_url.is_empty() && !peer_photo.is_empty() {
                            entry.peer_photo_url = peer_photo;
                        }
                        if !last_message.is_empty() {
                            entry.last_message = last_message;
                        }
                        if !last_sender_id.is_empty() {
                            entry.last_sender_id = last_sender_id.clone();
                            entry.your_turn = last_sender_id != self_id;
                        }
                        if last_ts > entry.last_message_at_ms {
                            entry.last_message_at_ms = last_ts;
                        }
                        entry.unread_count = unread;
                    }
                }
            }
        }

        // Hydrate peer profiles & photos in one batched pair of requests (<= 2 calls).
        let peer_ids: Vec<String> = by_peer.keys().take(MAX_HYDRATE_BATCH).cloned().collect();
        if !peer_ids.is_empty() {
            let conn_vt = get_str_any(&conn_val, &["viewToken", "view_token"]).unwrap_or_default();
            let vt_opt = (!conn_vt.is_empty()).then_some(conn_vt.as_str());
            if let Ok((users_map, contents_map)) = self.fetch_public_maps(&peer_ids, vt_opt) {
                for (pid, ch) in &mut by_peer {
                    let u = users_map.get(pid);
                    let c = contents_map.get(pid);
                    if u.is_some() || c.is_some() {
                        let prof = build_public_profile(pid, "", "connection", u, c, prompts);
                        if !prof.first_name.is_empty() {
                            ch.peer_name = prof.first_name.clone();
                        }
                        if prof.age > 0 {
                            ch.peer_age = prof.age;
                        }
                        if !prof.location.is_empty() {
                            ch.peer_location = prof.location.clone();
                        }
                        if let Some(url) = prof.primary_photo_url() {
                            ch.peer_photo_url = url.to_string();
                        }
                    }
                }
            }
        }

        let mut list: Vec<MatchChannel> = by_peer.into_values().collect();
        list.sort_by(|a, b| {
            b.last_message_at_ms
                .cmp(&a.last_message_at_ms)
                .then_with(|| a.peer_name.cmp(&b.peer_name))
        });
        Ok(list)
    }

    pub fn fetch_messages(&mut self, channel_url: &str) -> Result<Vec<ChatMessage>, String> {
        let self_id = self.require_hinge_auth()?;
        if channel_url.trim().is_empty() {
            return Ok(Vec::new());
        }
        if !self.session.has_sendbird_auth() {
            self.authenticate_sendbird()?;
        }

        let ts = if self.now_ms > 0 {
            self.now_ms
        } else {
            1_900_000_000_000
        };
        let path = format!(
            "/group_channels/{}/messages?&include_reply_type=all&sdk_source=external_legacy&with_sorted_meta_array=true&message_ts={ts}&is_sdk=true&include_reactions_summary=true&include_parent_message_info=false&reverse=true&prev_limit=50&custom_types=%2A&include=false&next_limit=0&include_poll_details=true&show_subchannel_messages_only=false&include_thread_info=false",
            percent_encode(channel_url.trim())
        );
        let val = self.sendbird_request_json("GET", &path, None)?;

        let mut out = Vec::new();
        if let Some(arr) = get_val_any(&val, &["messages"]).and_then(Value::as_array) {
            for item in arr {
                let message_id = get_str_or_num_any(item, &["messageId", "message_id"])
                    .unwrap_or_else(random_uuid);
                let user = get_val_any(item, &["user"]).unwrap_or(&Value::Null);
                let sender_id = get_str_any(user, &["userId", "user_id"]).unwrap_or_default();
                let sender_name = get_str_any(user, &["nickname", "name"]).unwrap_or_default();
                let text = get_str_any(item, &["message"])
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| get_str_any(item, &["data"]).filter(|s| !s.trim().is_empty()))
                    .unwrap_or_else(|| "[Non-text message]".into());
                let created_at_ms =
                    parse_ts_ms(get_val_any(item, &["createdAt", "created_at"])).unwrap_or(0);
                let from_me = !sender_id.is_empty() && sender_id == self_id;
                out.push(ChatMessage {
                    message_id,
                    sender_id,
                    sender_name,
                    text,
                    created_at_ms,
                    from_me,
                });
            }
        }
        out.sort_by_key(|m| m.created_at_ms);
        Ok(out)
    }

    pub fn send_message(
        &mut self,
        peer_id: &str,
        channel_url: &str,
        text: &str,
    ) -> Result<ChatMessage, String> {
        let self_id = self.require_hinge_auth()?;
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err("Write a message before sending.".into());
        }
        self.ensure_device_ids();
        let dedup_id = random_uuid();

        let payload = json!({
            "dedupId": &dedup_id,
            "ays": false,
            "matchMessage": true,
            "messageType": "text",
            "messageData": { "message": trimmed },
            "subjectId": peer_id,
            "origin": "connection",
        });

        let resp = self.hinge_request_raw("POST", "/message/send", Some(payload), true);
        if (200..300).contains(&resp.status) || resp.status == 204 {
            let val = serde_json::from_str::<Value>(&resp.body).unwrap_or(Value::Null);
            let message_id = get_str_or_num_any(&val, &["messageId", "message_id", "id"])
                .unwrap_or(dedup_id);
            return Ok(ChatMessage {
                message_id,
                sender_id: self_id,
                sender_name: "You".into(),
                text: trimmed.to_string(),
                created_at_ms: self.now_ms,
                from_me: true,
            });
        }

        // Exact fallback from Hinge client: on 400 or 404, retry via SendBird channel POST.
        if resp.status == 400 || resp.status == 404 {
            let mut target_channel = channel_url.trim().to_string();
            if target_channel.is_empty() && !peer_id.trim().is_empty() {
                if !self.session.has_sendbird_auth() {
                    let _ = self.authenticate_sendbird();
                }
                if !self.active_sendbird_token().is_empty() {
                    target_channel = self
                        .get_or_create_dm_channel(&self_id, peer_id)
                        .unwrap_or_default();
                }
            }
            if !target_channel.is_empty() && !self.active_sendbird_token().is_empty() {
                let sb_path = format!(
                    "/group_channels/{}/messages",
                    percent_encode(&target_channel)
                );
                let sb_body = json!({
                    "message_type": "MESG",
                    "user_id": &self_id,
                    "message": trimmed,
                    "data": "",
                    "custom_type": "",
                    "dedup_id": &dedup_id,
                });
                let sb_val = self.sendbird_request_json("POST", &sb_path, Some(sb_body))?;
                let message_id = get_str_or_num_any(&sb_val, &["messageId", "message_id"])
                    .unwrap_or(dedup_id);
                let created_at_ms =
                    parse_ts_ms(get_val_any(&sb_val, &["createdAt", "created_at"]))
                        .unwrap_or(self.now_ms);
                return Ok(ChatMessage {
                    message_id,
                    sender_id: self_id,
                    sender_name: "You".into(),
                    text: trimmed.to_string(),
                    created_at_ms,
                    from_me: true,
                });
            }
        }

        Err(self.map_http_error(&resp))
    }

    fn get_or_create_dm_channel(
        &mut self,
        self_id: &str,
        peer_id: &str,
    ) -> Result<String, String> {
        let q = format!(
            "/users/{}/my_group_channels?&members_exactly_in={}&show_latest_message=false&distinct_mode=all&hidden_mode=unhidden_only&show_pinned_messages=false&show_metadata=true&member_state_filter=all&user_id={}&is_explicit_request=true&public_mode=all&include_left_channel=false&show_conversation=false&show_frozen=true&is_feed_channel=false&show_delivery_receipt=true&unread_filter=all&super_mode=all&show_member=true&show_read_receipt=true&order=chronological&show_empty=true&include_chat_notification=false&limit=1",
            percent_encode(self_id),
            percent_encode(peer_id),
            percent_encode(self_id)
        );
        let existing = self.sendbird_request_json("GET", &q, None)?;
        if let Some(url) = get_val_any(&existing, &["channels"])
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|ch| get_str_any(ch, &["channelUrl", "channel_url"]))
            .filter(|s| !s.is_empty())
        {
            return Ok(url);
        }
        let created = self.sendbird_request_json(
            "POST",
            "/group_channels?",
            Some(json!({
                "is_ephemeral": false,
                "is_exclusive": false,
                "data": "{\n  \"mm\" : 1\n}",
                "user_ids": [peer_id, self_id],
                "is_super": false,
                "is_distinct": true,
                "strict": false,
                "is_broadcast": false,
                "message_survival_seconds": -1,
                "is_public": false
            })),
        )?;
        get_str_any(&created, &["channelUrl", "channel_url"])
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Could not open chat channel right now.".into())
    }

    // ---------------- 6. Self Profile & Preferences ----------------

    pub fn fetch_self_profile(
        &mut self,
        prompts: &BTreeMap<String, String>,
    ) -> Result<(UserProfile, Preferences), String> {
        let self_id = self.require_hinge_auth()?;

        let user_val = self.hinge_request_json("GET", "/user/v3", None, true)?;
        let content_val = self.hinge_request_json("GET", "/content/v2", None, true)?;
        let pref_val = self
            .hinge_request_json("GET", "/preference/v2/selected", None, true)
            .unwrap_or(Value::Null);
        let settings_val = self
            .hinge_request_json("GET", "/content/v1/settings", None, true)
            .unwrap_or(Value::Null);

        let prof_obj = get_val_any(&user_val, &["profile", "content"]).unwrap_or(&user_val);
        let content_obj = get_val_any(&content_val, &["content"]).unwrap_or(&content_val);

        let first_name = get_str_any(prof_obj, &["firstName", "first_name"])
            .or_else(|| {
                get_val_any(prof_obj, &["name"])
                    .and_then(|n| get_str_any(n, &["firstName", "first_name"]))
            })
            .unwrap_or_default();
        let last_name = get_str_any(prof_obj, &["lastName", "last_name"])
            .or_else(|| {
                get_val_any(prof_obj, &["name"])
                    .and_then(|n| get_str_any(n, &["lastName", "last_name"]))
            })
            .unwrap_or_default();
        let age = get_i64_any(prof_obj, &["age"]).unwrap_or(0).clamp(0, 120) as u8;
        let (height_cm, height_display) = extract_height(prof_obj, false);
        let location = extract_location(prof_obj);
        let hometown = extract_visible_string(prof_obj, &["hometown"], false);
        let job_title = {
            let j = extract_visible_string(prof_obj, &["jobTitle", "job_title"], false);
            if j.is_empty() {
                extract_visible_string(prof_obj, &["works", "work"], false)
            } else {
                j
            }
        };
        let school = extract_visible_string(prof_obj, &["schools", "school"], false);
        let dating_intention = humanize_label(&extract_visible_string(
            prof_obj,
            &["datingIntention", "datingIntentions", "dating_intention"],
            false,
        ));
        let drinking = humanize_label(&extract_visible_string(prof_obj, &["drinking"], false));
        let smoking = humanize_label(&extract_visible_string(prof_obj, &["smoking"], false));

        let paused = get_bool_any(
            &settings_val,
            &["paused", "isPaused", "is_paused", "pause", "accountPaused"],
        )
        .unwrap_or(false);

        let photos = parse_photos(content_obj, prompts);
        let answers = parse_answers(content_obj, prompts);

        let user_profile = UserProfile {
            user_id: get_str_any(&user_val, &["userId", "user_id"]).unwrap_or(self_id),
            first_name,
            last_name,
            age,
            height_cm,
            height_display,
            location,
            hometown,
            job_title,
            school,
            dating_intention,
            drinking,
            smoking,
            paused,
            photos,
            answers,
        };

        let preferences = parse_preferences(&pref_val);
        Ok((user_profile, preferences))
    }

    pub fn update_answers(&mut self, answers: &[PromptAnswer]) -> Result<(), String> {
        let _ = self.require_hinge_auth()?;
        let arr: Vec<Value> = answers
            .iter()
            .map(|a| {
                let mut obj = Map::new();
                if !a.content_id.is_empty() {
                    obj.insert("contentId".into(), Value::String(a.content_id.clone()));
                }
                if !a.prompt_id.is_empty() {
                    obj.insert("promptId".into(), Value::String(a.prompt_id.clone()));
                }
                if !a.question.is_empty() {
                    obj.insert("question".into(), Value::String(a.question.clone()));
                }
                obj.insert("answer".into(), Value::String(a.answer.clone()));
                Value::Object(obj)
            })
            .collect();
        let _ = self.hinge_request_json("PUT", "/content/v1/answers", Some(Value::Array(arr)), true)?;
        Ok(())
    }

    pub fn update_profile_fields(
        &mut self,
        hometown: Option<&str>,
        dating_intention: Option<&str>,
    ) -> Result<(), String> {
        let _ = self.require_hinge_auth()?;
        let mut profile = Map::new();
        if let Some(h) = hometown {
            let trimmed = h.trim();
            profile.insert(
                "hometown".into(),
                json!({ "value": trimmed, "visible": !trimmed.is_empty() }),
            );
        }
        if let Some(di) = dating_intention {
            let trimmed = di.trim();
            profile.insert(
                "datingIntention".into(),
                json!({ "value": trimmed, "visible": !trimmed.is_empty() }),
            );
        }
        let _ = self.hinge_request_json(
            "PATCH",
            "/user/v3",
            Some(json!({ "profile": Value::Object(profile) })),
            true,
        )?;
        Ok(())
    }

    pub fn update_preferences(&mut self, prefs: &Preferences) -> Result<(), String> {
        let _ = self.require_hinge_auth()?;
        let mut obj: Map<String, Value> = prefs
            .raw_json
            .as_deref()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();

        obj.insert(
            "maxDistance".into(),
            Value::Number((prefs.max_distance_miles as u64).into()),
        );
        if !prefs.gender_preferences.is_empty() {
            obj.insert(
                "genderPreferences".into(),
                json!(prefs.gender_preferences),
            );
        }

        // Preserve existing genderedAgeRanges keys (e.g. "woman", "man", "all") or create defaults.
        let mut age_ranges = obj
            .get("genderedAgeRanges")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if age_ranges.is_empty() {
            if prefs.gender_preferences.is_empty() {
                age_ranges.insert(
                    "all".into(),
                    json!({ "min": prefs.age_min, "max": prefs.age_max }),
                );
            } else {
                for g in &prefs.gender_preferences {
                    age_ranges.insert(
                        g.clone(),
                        json!({ "min": prefs.age_min, "max": prefs.age_max }),
                    );
                }
            }
        } else {
            for val in age_ranges.values_mut() {
                *val = json!({ "min": prefs.age_min, "max": prefs.age_max });
            }
        }
        obj.insert("genderedAgeRanges".into(), Value::Object(age_ranges));

        let mut dealbreakers = obj
            .get("dealbreakers")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        dealbreakers.insert("age".into(), Value::Bool(prefs.age_dealbreaker));
        dealbreakers.insert("distance".into(), Value::Bool(prefs.distance_dealbreaker));
        dealbreakers.insert(
            "maxDistance".into(),
            Value::Bool(prefs.distance_dealbreaker),
        );
        if let Some(gar_db) = dealbreakers
            .get_mut("genderedAgeRanges")
            .and_then(Value::as_object_mut)
        {
            for val in gar_db.values_mut() {
                *val = Value::Bool(prefs.age_dealbreaker);
            }
        }
        obj.insert("dealbreakers".into(), Value::Object(dealbreakers));

        let _ = self.hinge_request_json(
            "PATCH",
            "/preference/v2/selected",
            Some(Value::Array(vec![Value::Object(obj)])),
            true,
        )?;
        Ok(())
    }

    pub fn update_paused(&mut self, paused: bool) -> Result<(), String> {
        let _ = self.require_hinge_auth()?;
        let _ = self.hinge_request_json(
            "PATCH",
            "/content/v1/settings",
            Some(json!({ "paused": paused })),
            true,
        )?;
        Ok(())
    }
}

// ---------------- Wire Helpers (UUID, ISO-8601, Encoding, Parsing) ----------------

pub fn random_uuid() -> String {
    let hi = crate::host_rand_u64();
    let lo = crate::host_rand_u64();
    let mut b = [0u8; 16];
    b[..8].copy_from_slice(&hi.to_be_bytes());
    b[8..].copy_from_slice(&lo.to_be_bytes());
    // RFC 4122 version 4 & variant 1
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

pub fn iso_no_millis(epoch_ms: i64) -> String {
    let secs = (epoch_ms.max(0)) / 1000;
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;

    // Howard Hinnant's civil-from-days algorithm (UTC proleptic Gregorian calendar).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };

    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z")
}

pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            let hi = (byte >> 4) & 0x0f;
            let lo = byte & 0x0f;
            out.push(hex_upper(hi));
            out.push(hex_upper(lo));
        }
    }
    out
}

fn hex_upper(nibble: u8) -> char {
    match nibble {
        0..=9 => (b'0' + nibble) as char,
        _ => (b'A' + (nibble - 10)) as char,
    }
}

fn normalize_phone_number(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let has_plus = trimmed.starts_with('+');
    let digits: String = trimmed.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() < 7 {
        return String::new();
    }
    if has_plus {
        format!("+{digits}")
    } else if digits.len() == 10 {
        format!("+1{digits}")
    } else {
        format!("+{digits}")
    }
}

fn looks_like_challenge(body: &str) -> bool {
    let sample_end = body.len().min(1024);
    let mut end = sample_end;
    while end > 0 && !body.is_char_boundary(end) {
        end -= 1;
    }
    let sample = body[..end].to_ascii_lowercase();
    sample.contains("<!doctype")
        || sample.contains("<html")
        || sample.contains("captcha")
        || sample.contains("cloudflare")
        || sample.contains("verify you are human")
        || sample.contains("access denied")
}

fn sendbird_channels_path(user_id: &str, limit: usize) -> String {
    let uid = percent_encode(user_id);
    let lim = limit.clamp(1, 200);
    format!(
        "/users/{uid}/my_group_channels?&include_left_channel=false&member_state_filter=all&super_mode=all&show_latest_message=false&show_pinned_messages=false&unread_filter=all&show_delivery_receipt=true&show_conversation=false&show_member=true&show_empty=true&limit={lim}&user_id={uid}&is_feed_channel=false&order=latest_last_message&hidden_mode=unhidden_only&distinct_mode=all&show_read_receipt=true&show_metadata=true&is_explicit_request=true&show_frozen=true&public_mode=all&include_chat_notification=false"
    )
}

fn clean_user_ids(ids: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in ids {
        let id = raw.trim();
        let safe = !id.is_empty()
            && !id
                .chars()
                .any(|c| c.is_whitespace() || matches!(c, ',' | '&' | '?' | '/' | '#' | '%'));
        if safe && seen.insert(id.to_string()) {
            out.push(id.to_string());
        }
    }
    out
}

fn index_by_user_id(val: &Value, fallback_ids: &[String]) -> BTreeMap<String, Value> {
    let mut map = BTreeMap::new();
    let items: Option<&Vec<Value>> = val
        .as_array()
        .or_else(|| get_val_any(val, &["users", "profiles", "items"]).and_then(Value::as_array));
    if let Some(arr) = items {
        for (idx, item) in arr.iter().enumerate() {
            let id = get_str_any(item, &["userId", "user_id", "subjectId", "subject_id", "id"])
                .or_else(|| {
                    get_val_any(item, &["profile"])
                        .and_then(|p| get_str_any(p, &["userId", "user_id", "id"]))
                })
                .or_else(|| fallback_ids.get(idx).cloned());
            if let Some(uid) = id.filter(|s| !s.is_empty()) {
                map.insert(uid, item.clone());
            }
        }
    } else if let Some(obj) = val.as_object() {
        for (k, v) in obj {
            if v.is_object() {
                map.insert(k.clone(), v.clone());
            }
        }
    }
    map
}

fn build_public_profile(
    subject_id: &str,
    rating_token: &str,
    origin: &str,
    user_val: Option<&Value>,
    content_val: Option<&Value>,
    prompts: &BTreeMap<String, String>,
) -> PublicProfile {
    let prof_obj = user_val
        .and_then(|v| get_val_any(v, &["profile"]).or(Some(v)))
        .unwrap_or(&Value::Null);
    let content_obj = content_val
        .and_then(|v| get_val_any(v, &["content"]).or(Some(v)))
        .unwrap_or(&Value::Null);

    let first_name = get_str_any(prof_obj, &["firstName", "first_name"])
        .or_else(|| {
            get_val_any(prof_obj, &["name"])
                .and_then(|n| get_str_any(n, &["firstName", "first_name"]))
        })
        .unwrap_or_default();
    let age = get_i64_any(prof_obj, &["age"]).unwrap_or(0).clamp(0, 120) as u8;
    let (height_cm, height_display) = extract_height(prof_obj, true);
    let location = extract_location(prof_obj);
    let hometown = extract_visible_string(prof_obj, &["hometown"], true);
    let job_title = extract_visible_string(prof_obj, &["jobTitle", "job_title"], true);
    let work = extract_visible_string(prof_obj, &["works", "work", "company"], true);
    let school = extract_visible_string(prof_obj, &["schools", "school"], true);
    let dating_intention = humanize_label(&extract_visible_string(
        prof_obj,
        &["datingIntention", "datingIntentions", "dating_intention"],
        true,
    ));
    let drinking = humanize_label(&extract_visible_string(prof_obj, &["drinking"], true));
    let smoking = humanize_label(&extract_visible_string(prof_obj, &["smoking"], true));
    let religion = humanize_label(&extract_visible_string(
        prof_obj,
        &["religions", "religion"],
        true,
    ));
    let politics = humanize_label(&extract_visible_string(prof_obj, &["politics"], true));

    let photos = parse_photos(content_obj, prompts);
    let answers = parse_answers(content_obj, prompts);
    let extras = parse_extras(content_obj, prompts);

    let selfie_verified = get_bool_any(prof_obj, &["selfieVerified", "selfie_verified"])
        .unwrap_or(false)
        || photos.iter().any(|p| p.selfie_verified);

    PublicProfile {
        subject_id: subject_id.to_string(),
        rating_token: rating_token.to_string(),
        origin: origin.to_string(),
        first_name,
        age,
        height_cm,
        height_display,
        location,
        hometown,
        job_title,
        work,
        school,
        dating_intention,
        drinking,
        smoking,
        religion,
        politics,
        selfie_verified,
        photos,
        answers,
        extras,
        is_standout: false,
        standout_reason: String::new(),
    }
}

const HINGE_MEDIA_UPLOAD_PREFIX: &str = "https://media.hingenexus.com/image/upload/";
pub const HINGE_IMG_TRANSFORM: &str = "w_520,q_70";
const LEGACY_HINGE_IMG_TRANSFORM: &str = "c_fill,w_520,h_520,g_face,e_grayscale,f_jpg,q_75";

pub fn optimize_hinge_photo_url(url: &str) -> String {
    let trimmed = url.trim();
    let Some(rest) = trimmed.strip_prefix(HINGE_MEDIA_UPLOAD_PREFIX) else {
        return url.to_string();
    };
    if rest.is_empty() {
        return url.to_string();
    }
    let legacy_prefix = format!("{LEGACY_HINGE_IMG_TRANSFORM}/");
    if let Some(after_legacy) = rest.strip_prefix(&legacy_prefix) {
        if after_legacy.is_empty() {
            return trimmed.to_string();
        }
        return format!("{HINGE_MEDIA_UPLOAD_PREFIX}{HINGE_IMG_TRANSFORM}/{after_legacy}");
    }
    let current_prefix = format!("{HINGE_IMG_TRANSFORM}/");
    if rest.starts_with(&current_prefix) {
        return trimmed.to_string();
    }
    let first_seg = rest.split('/').next().unwrap_or("");
    let has_transform = first_seg.contains(',')
        || first_seg.starts_with("c_")
        || first_seg.starts_with("w_")
        || first_seg.starts_with("h_")
        || first_seg.starts_with("f_")
        || first_seg.starts_with("q_")
        || first_seg.starts_with("e_");
    if has_transform {
        return trimmed.to_string();
    }
    format!("{HINGE_MEDIA_UPLOAD_PREFIX}{HINGE_IMG_TRANSFORM}/{rest}")
}

pub fn unoptimize_hinge_photo_url(url: &str) -> String {
    let trimmed = url.trim();
    for transform in [HINGE_IMG_TRANSFORM, LEGACY_HINGE_IMG_TRANSFORM] {
        let prefix = format!("{HINGE_MEDIA_UPLOAD_PREFIX}{transform}/");
        if let Some(rest) = trimmed.strip_prefix(&prefix) {
            return format!("{HINGE_MEDIA_UPLOAD_PREFIX}{rest}");
        }
    }
    url.to_string()
}

fn parse_photos(content_obj: &Value, prompts: &BTreeMap<String, String>) -> Vec<PhotoAsset> {
    let mut out = Vec::new();
    let Some(arr) = get_val_any(content_obj, &["photos"]).and_then(Value::as_array) else {
        return out;
    };
    for item in arr {
        let raw_url = get_str_any(item, &["url"]).unwrap_or_default();
        if raw_url.trim().is_empty() {
            continue;
        }
        let url = optimize_hinge_photo_url(&raw_url);
        let prompt_id =
            get_str_any(item, &["questionId", "question_id", "promptId", "prompt_id"])
                .unwrap_or_default();
        let prompt_text = get_str_any(item, &["promptText", "prompt_text", "question"])
            .filter(|s| !s.is_empty())
            .or_else(|| {
                if !prompt_id.is_empty() {
                    prompts.get(&prompt_id).cloned()
                } else {
                    None
                }
            })
            .unwrap_or_default();
        let bounding_box = get_val_any(item, &["boundingBox", "bounding_box"])
            .and_then(parse_bounding_box);

        out.push(PhotoAsset {
            url,
            content_id: get_str_any(item, &["contentId", "content_id", "id"]).unwrap_or_default(),
            cdn_id: get_str_any(item, &["cdnId", "cdn_id"]).unwrap_or_default(),
            caption: get_str_any(item, &["caption"]).unwrap_or_default(),
            prompt_id,
            prompt_text,
            selfie_verified: get_bool_any(item, &["selfieVerified", "selfie_verified"])
                .unwrap_or(false),
            bounding_box,
            location: get_str_any(item, &["location"]).unwrap_or_default(),
        });
    }
    out
}

fn parse_bounding_box(val: &Value) -> Option<BoundingBox> {
    if !val.is_object() {
        return None;
    }
    let parse_coord = |v: &Value| -> Option<Coordinate> {
        let obj = v.as_object()?;
        let x = obj.get("x").and_then(Value::as_f64).unwrap_or(0.0);
        let y = obj.get("y").and_then(Value::as_f64).unwrap_or(0.0);
        Some(Coordinate { x, y })
    };
    let top_left = get_val_any(val, &["topLeft", "top_left"]).and_then(parse_coord);
    let bottom_right = get_val_any(val, &["bottomRight", "bottom_right"]).and_then(parse_coord);
    if top_left.is_none() && bottom_right.is_none() {
        None
    } else {
        Some(BoundingBox {
            top_left,
            bottom_right,
        })
    }
}

fn parse_answers(content_obj: &Value, prompts: &BTreeMap<String, String>) -> Vec<PromptAnswer> {
    let mut out = Vec::new();
    let Some(arr) = get_val_any(content_obj, &["answers"]).and_then(Value::as_array) else {
        return out;
    };
    for item in arr {
        let answer = get_str_any(item, &["answer", "response"]).unwrap_or_default();
        let prompt_id =
            get_str_any(item, &["questionId", "question_id", "promptId", "prompt_id"])
                .unwrap_or_default();
        let question = get_str_any(item, &["question"])
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                if !prompt_id.is_empty() {
                    prompts.get(&prompt_id).cloned()
                } else {
                    None
                }
            })
            .unwrap_or_else(|| "Prompt".into());
        if answer.trim().is_empty() && question == "Prompt" {
            continue;
        }
        out.push(PromptAnswer {
            content_id: get_str_any(item, &["contentId", "content_id", "id"]).unwrap_or_default(),
            prompt_id,
            question,
            answer,
        });
    }
    out
}

fn parse_extras(
    content_obj: &Value,
    prompts: &BTreeMap<String, String>,
) -> Vec<VideoOrVoicePrompt> {
    let mut out = Vec::new();
    if let Some(polls) =
        get_val_any(content_obj, &["promptPolls", "prompt_polls"]).and_then(Value::as_array)
    {
        for poll in polls {
            let prompt_id = get_str_any(poll, &["promptId", "prompt_id"]).unwrap_or_default();
            let question = get_str_any(poll, &["question"])
                .filter(|s| !s.trim().is_empty())
                .or_else(|| prompts.get(&prompt_id).cloned())
                .unwrap_or_else(|| "Prompt Poll".into());
            let poll_options = get_val_any(poll, &["options"])
                .and_then(Value::as_array)
                .map(|opts| {
                    opts.iter()
                        .filter_map(|o| {
                            o.as_str()
                                .map(str::to_string)
                                .or_else(|| get_str_any(o, &["text", "option", "answer"]))
                        })
                        .filter(|s| !s.trim().is_empty())
                        .collect()
                })
                .unwrap_or_default();
            out.push(VideoOrVoicePrompt {
                id: get_str_any(poll, &["id", "contentId", "content_id"]).unwrap_or_default(),
                prompt_id,
                question,
                url: String::new(),
                transcript: String::new(),
                is_poll: true,
                poll_options,
            });
        }
    }
    for key in ["videoPrompts", "video_prompts", "voicePrompts", "voice_prompts"] {
        if let Some(items) = content_obj.get(key).and_then(Value::as_array) {
            for item in items {
                let prompt_id =
                    get_str_any(item, &["promptId", "prompt_id"]).unwrap_or_default();
                let question = get_str_any(item, &["question"])
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| prompts.get(&prompt_id).cloned())
                    .unwrap_or_else(|| "Voice & Video Prompt".into());
                out.push(VideoOrVoicePrompt {
                    id: get_str_any(item, &["id", "contentId", "content_id"]).unwrap_or_default(),
                    prompt_id,
                    question,
                    url: get_str_any(item, &["url", "audioUrl", "videoUrl"]).unwrap_or_default(),
                    transcript: get_str_any(item, &["transcript", "transcription", "text"])
                        .unwrap_or_default(),
                    is_poll: false,
                    poll_options: Vec::new(),
                });
            }
        }
    }
    out
}

fn parse_preferences(val: &Value) -> Preferences {
    let pref_obj = get_val_any(val, &["preferences"])
        .or_else(|| val.as_array().and_then(|a| a.first()))
        .unwrap_or(val);
    if !pref_obj.is_object() {
        return Preferences::default();
    }

    let mut prefs = Preferences::default();
    if let Some(gar) =
        get_val_any(pref_obj, &["genderedAgeRanges", "gendered_age_ranges"]).and_then(Value::as_object)
    {
        if let Some(first) = gar.values().find(|v| v.is_object()) {
            if let Some(min) = get_i64_any(first, &["min"]) {
                prefs.age_min = min.clamp(18, 99) as u8;
            }
            if let Some(max) = get_i64_any(first, &["max"]) {
                prefs.age_max = max.clamp(prefs.age_min as i64, 99) as u8;
            }
        }
    } else {
        if let Some(min) = get_i64_any(pref_obj, &["ageMin", "age_min"]) {
            prefs.age_min = min.clamp(18, 99) as u8;
        }
        if let Some(max) = get_i64_any(pref_obj, &["ageMax", "age_max"]) {
            prefs.age_max = max.clamp(prefs.age_min as i64, 99) as u8;
        }
    }

    if let Some(dist) =
        get_i64_any(pref_obj, &["maxDistance", "max_distance", "max_distance_miles"])
    {
        prefs.max_distance_miles = dist.clamp(1, 100) as u16;
    }

    if let Some(db) = get_val_any(pref_obj, &["dealbreakers"]).and_then(Value::as_object) {
        let age_db = db
            .get("age")
            .and_then(Value::as_bool)
            .or_else(|| db.get("ageRange").and_then(Value::as_bool))
            .or_else(|| {
                db.get("genderedAgeRanges")
                    .and_then(Value::as_object)
                    .map(|m| m.values().any(|v| v.as_bool() == Some(true)))
            })
            .unwrap_or(false);
        let dist_db = db
            .get("distance")
            .and_then(Value::as_bool)
            .or_else(|| db.get("maxDistance").and_then(Value::as_bool))
            .unwrap_or(false);
        prefs.age_dealbreaker = age_db;
        prefs.distance_dealbreaker = dist_db;
    }

    if let Some(genders) = get_val_any(pref_obj, &["genderPreferences", "gender_preferences"])
        .and_then(Value::as_array)
    {
        prefs.gender_preferences = genders
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .filter(|s| !s.trim().is_empty())
            .collect();
    }

    prefs.raw_json = Some(pref_obj.to_string());
    prefs
}

fn describe_liked_content(
    content: &Value,
    prompts: &BTreeMap<String, String>,
) -> (String, String) {
    if let Some(prompt) = get_val_any(content, &["prompt"]) {
        let pid = get_str_any(prompt, &["promptId", "prompt_id"]).unwrap_or_default();
        let q = get_str_any(prompt, &["question"])
            .filter(|s| !s.is_empty())
            .or_else(|| prompts.get(&pid).cloned())
            .unwrap_or_else(|| "Your prompt".into());
        let ans = get_str_any(prompt, &["answer", "response"]).unwrap_or_default();
        return (q, ans);
    }
    if let Some(photo) = get_val_any(content, &["photo"]) {
        let caption = get_str_any(photo, &["caption"])
            .filter(|s| !s.is_empty())
            .or_else(|| {
                get_str_any(photo, &["promptId", "prompt_id"])
                    .and_then(|pid| prompts.get(&pid).cloned())
            })
            .unwrap_or_default();
        return ("Liked your photo".into(), caption);
    }
    ("Liked your profile".into(), String::new())
}

fn response_indicates_match(val: &Value) -> bool {
    if get_bool_any(val, &["matched", "isMatch", "is_match", "match"]).unwrap_or(false) {
        return true;
    }
    if get_val_any(val, &["connection", "matchThread", "match_thread"])
        .is_some_and(|v| v.is_object())
    {
        return true;
    }
    get_str_any(val, &["channelUrl", "channel_url"]).is_some_and(|s| !s.is_empty())
}

fn extract_height(obj: &Value, respect_visibility: bool) -> (Option<u16>, String) {
    let Some(raw) = get_val_any(obj, &["height"]) else {
        return (None, String::new());
    };
    let unwrapped = unwrap_visible(raw, respect_visibility);
    match unwrapped {
        Some(Value::Number(n)) => {
            if let Some(v) = n.as_u64() {
                let cm = if (48..=96).contains(&v) {
                    ((v as f64) * 2.54).round() as u16
                } else if (100..=250).contains(&v) {
                    v as u16
                } else {
                    0
                };
                if cm > 0 {
                    return (Some(cm), format_height_cm(cm));
                }
            }
            (None, String::new())
        }
        Some(Value::String(s)) => (None, s.trim().to_string()),
        _ => (None, String::new()),
    }
}

fn extract_location(obj: &Value) -> String {
    let Some(loc) = get_val_any(obj, &["location"]) else {
        return String::new();
    };
    if let Some(s) = loc.as_str() {
        return s.trim().to_string();
    }
    get_str_any(loc, &["name", "metroArea", "metroAreaV2"]).unwrap_or_default()
}

fn extract_visible_string(obj: &Value, keys: &[&str], respect_visibility: bool) -> String {
    let Some(raw) = get_val_any(obj, keys) else {
        return String::new();
    };
    let Some(val) = unwrap_visible(raw, respect_visibility) else {
        return String::new();
    };
    match val {
        Value::String(s) => s.trim().to_string(),
        Value::Array(arr) => arr
            .iter()
            .filter_map(|item| {
                item.as_str()
                    .map(|s| s.trim().to_string())
                    .or_else(|| get_str_any(item, &["name", "title", "value"]))
            })
            .find(|s| !s.is_empty())
            .unwrap_or_default(),
        Value::Object(map) => map
            .get("name")
            .or_else(|| map.get("title"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn unwrap_visible(val: &Value, respect_visibility: bool) -> Option<&Value> {
    if let Some(map) = val.as_object() {
        if map.contains_key("value") && map.contains_key("visible") {
            if respect_visibility && map.get("visible").and_then(Value::as_bool) == Some(false) {
                return None;
            }
            return map.get("value").filter(|v| !v.is_null());
        }
    }
    if val.is_null() {
        None
    } else {
        Some(val)
    }
}

fn humanize_label(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if !trimmed.contains('_') && trimmed.chars().any(char::is_uppercase) {
        return trimmed.to_string();
    }
    let words: Vec<String> = trimmed
        .split('_')
        .filter(|w| !w.is_empty())
        .enumerate()
        .map(|(i, w)| {
            if i == 0 {
                let mut chars = w.chars();
                match chars.next() {
                    Some(first) => {
                        let mut s = first.to_uppercase().to_string();
                        s.push_str(&chars.as_str().to_lowercase());
                        s
                    }
                    None => String::new(),
                }
            } else {
                w.to_lowercase()
            }
        })
        .collect();
    words.join(" ")
}

fn get_val_any<'a>(val: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    let obj = val.as_object()?;
    for k in keys {
        if let Some(v) = obj.get(*k) {
            if !v.is_null() {
                return Some(v);
            }
        }
    }
    None
}

fn get_str_any(val: &Value, keys: &[&str]) -> Option<String> {
    get_val_any(val, keys)
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
}

fn get_str_or_num_any(val: &Value, keys: &[&str]) -> Option<String> {
    let v = get_val_any(val, keys)?;
    if let Some(s) = v.as_str() {
        let t = s.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    if let Some(n) = v.as_i64() {
        return Some(n.to_string());
    }
    v.as_u64().map(|n| n.to_string())
}

fn get_i64_any(val: &Value, keys: &[&str]) -> Option<i64> {
    let v = get_val_any(val, keys)?;
    v.as_i64()
        .or_else(|| v.as_u64().and_then(|u| i64::try_from(u).ok()))
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
}

fn get_bool_any(val: &Value, keys: &[&str]) -> Option<bool> {
    get_val_any(val, keys).and_then(Value::as_bool)
}

fn extract_nested_str(val: &Value, keys: &[&str]) -> Option<String> {
    if let Some(s) = get_str_any(val, keys).filter(|s| !s.is_empty()) {
        return Some(s);
    }
    for container in ["data", "error", "details", "challenge"] {
        if let Some(sub) = val.get(container) {
            if let Some(s) = get_str_any(sub, keys).filter(|s| !s.is_empty()) {
                return Some(s);
            }
        }
    }
    None
}

fn parse_ts_ms(val: Option<&Value>) -> Option<i64> {
    let v = val?;
    if let Some(n) = v.as_i64() {
        return Some(if n < 10_000_000_000 { n * 1000 } else { n });
    }
    if let Some(s) = v.as_str() {
        let t = s.trim();
        if let Ok(n) = t.parse::<i64>() {
            return Some(if n < 10_000_000_000 { n * 1000 } else { n });
        }
        if let Some(ms) = parse_iso8601_ms(t) {
            return Some(ms);
        }
    }
    None
}

fn parse_iso8601_ms(s: &str) -> Option<i64> {
    // Parses `YYYY-MM-DDTHH:MM:SS...Z` into UTC epoch milliseconds.
    let bytes = s.as_bytes();
    if bytes.len() < 19 || bytes[4] != b'-' || bytes[7] != b'-' || bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let year: i64 = s.get(0..4)?.parse().ok()?;
    let month: i64 = s.get(5..7)?.parse().ok()?;
    let day: i64 = s.get(8..10)?.parse().ok()?;
    let hour: i64 = s.get(11..13)?.parse().ok()?;
    let minute: i64 = s.get(14..16)?.parse().ok()?;
    let second: i64 = s.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    // Howard Hinnant's days-from-civil algorithm.
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + hour * 3_600 + minute * 60 + second;
    Some(secs.saturating_mul(1000))
}
