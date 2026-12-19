//! Real Hinge application state, KV persistence, auth flow, and event reducer.
//!
//! Zero fake profiles or demo fixtures: every action operates against real
//! `prod-api.hingeaws.net` and SendBird sessions via `crate::api::HingeClient`.

use crate::api::{ApiConfig, HingeClient, OtpSubmitOutcome};
use crate::model::{
    AuthFlowState, ChatMessage, DiscoverFilter, IncomingLike, LikeDraft, LikeLimit, LikeTargetKind,
    MatchChannel, Preferences, ProfileEditField, ProfileSubTab, PublicProfile, Screen,
    SessionCredentials, UserProfile, DATING_INTENTIONS,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const KV_STATE_KEY: &str = "hinge_state_v1";
pub const KV_SESSION_KEY: &str = "hinge_session_v1";
pub const KV_PROMPTS_KEY: &str = "hinge_prompts_v1";

pub const MAX_STATE_JSON_BYTES: usize = 180 * 1024;
pub const MAX_PROMPTS_JSON_BYTES: usize = 160 * 1024;
pub const MATCHES_PER_PAGE: usize = 5;
pub const CHAT_MESSAGES_PER_PAGE: usize = 6;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppState {
    #[serde(default)]
    pub screen: Screen,
    #[serde(default)]
    pub profile_sub_tab: ProfileSubTab,
    #[serde(default)]
    pub auth_flow: AuthFlowState,
    #[serde(default)]
    pub qr_handoff_open: bool,

    // Sign-in form drafts (phone / SMS OTP / Email 2FA)
    #[serde(default)]
    pub phone_draft: String,
    #[serde(default)]
    pub otp_draft: String,
    #[serde(default)]
    pub email_code_draft: String,

    // Discover feed
    #[serde(default)]
    pub discover_filter: DiscoverFilter,
    #[serde(default)]
    pub discover_profiles: Vec<PublicProfile>,
    #[serde(default)]
    pub discover_idx: usize,
    #[serde(default)]
    pub card_page: usize,
    #[serde(default)]
    pub discover_loaded: bool,

    // Standouts
    #[serde(default)]
    pub standouts: Vec<PublicProfile>,
    #[serde(default)]
    pub standout_idx: usize,
    #[serde(default)]
    pub standout_detail_open: bool,
    #[serde(default)]
    pub standout_card_page: usize,
    #[serde(default)]
    pub standouts_loaded: bool,

    // Likes You
    #[serde(default)]
    pub incoming_likes: Vec<IncomingLike>,
    #[serde(default)]
    pub likes_idx: usize,
    #[serde(default)]
    pub likes_detail_open: bool,
    #[serde(default)]
    pub likes_card_page: usize,
    #[serde(default)]
    pub likes_loaded: bool,

    // Matches & SendBird Chat
    #[serde(default)]
    pub matches: Vec<MatchChannel>,
    #[serde(default)]
    pub matches_page: usize,
    #[serde(default)]
    pub matches_loaded: bool,
    #[serde(default)]
    pub active_chat_messages: Vec<ChatMessage>,
    #[serde(default)]
    pub chat_page: usize,

    // Self profile & preferences
    #[serde(default)]
    pub user_profile: Option<UserProfile>,
    #[serde(default)]
    pub preferences: Preferences,
    #[serde(default)]
    pub prefs_dirty: bool,
    #[serde(default)]
    pub profile_loaded: bool,

    // Limits & overlays
    #[serde(default)]
    pub like_limit: LikeLimit,
    #[serde(default)]
    pub like_limit_loaded: bool,
    #[serde(default)]
    pub like_composer: Option<LikeDraft>,
    #[serde(default)]
    pub editing_field: Option<ProfileEditField>,

    // Calm user-facing status & errors (never contains secrets or jargon)
    #[serde(default)]
    pub status_message: String,
    #[serde(default)]
    pub last_error: String,
    #[serde(default)]
    pub last_http_status: u16,

    // Stored in separate KV keys so credentials and prompt catalog stay isolated
    #[serde(skip)]
    pub session: SessionCredentials,
    #[serde(skip)]
    loaded_session: Option<SessionCredentials>,
    #[serde(skip)]
    pub prompt_catalog: BTreeMap<String, String>,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new_signed_out()
    }
}

impl AppState {
    pub fn new_signed_out() -> Self {
        Self {
            screen: Screen::SignIn,
            profile_sub_tab: ProfileSubTab::MyProfile,
            auth_flow: AuthFlowState::SignedOutPhone,
            qr_handoff_open: false,
            phone_draft: String::new(),
            otp_draft: String::new(),
            email_code_draft: String::new(),
            discover_filter: DiscoverFilter::All,
            discover_profiles: Vec::new(),
            discover_idx: 0,
            card_page: 0,
            discover_loaded: false,
            standouts: Vec::new(),
            standout_idx: 0,
            standout_detail_open: false,
            standout_card_page: 0,
            standouts_loaded: false,
            incoming_likes: Vec::new(),
            likes_idx: 0,
            likes_detail_open: false,
            likes_card_page: 0,
            likes_loaded: false,
            matches: Vec::new(),
            matches_page: 0,
            matches_loaded: false,
            active_chat_messages: Vec::new(),
            chat_page: 0,
            user_profile: None,
            preferences: Preferences::default(),
            prefs_dirty: false,
            profile_loaded: false,
            like_limit: LikeLimit::default(),
            like_limit_loaded: false,
            like_composer: None,
            editing_field: None,
            status_message: "Sign in on your phone or with your mobile number.".into(),
            last_error: String::new(),
            last_http_status: 0,
            session: SessionCredentials::default(),
            loaded_session: None,
            prompt_catalog: BTreeMap::new(),
        }
    }

    pub fn load(cfg: &ApiConfig) -> Self {
        let mut st = crate::kv_get(KV_STATE_KEY)
            .and_then(|s| serde_json::from_str::<AppState>(&s).ok())
            .unwrap_or_else(Self::new_signed_out);

        let loaded_session = crate::kv_get(KV_SESSION_KEY)
            .and_then(|s| serde_json::from_str::<SessionCredentials>(&s).ok())
            .unwrap_or_default();
        st.session = loaded_session.clone();
        st.loaded_session = Some(loaded_session);

        st.absorb_config(cfg);
        st.normalize_cached_photo_urls();
        st
    }

    pub fn normalize_cached_photo_urls(&mut self) {
        fn normalize_profile_photos(prof: &mut PublicProfile) {
            for photo in &mut prof.photos {
                let next = crate::api::optimize_hinge_photo_url(&photo.url);
                if next != photo.url {
                    photo.url = next;
                }
            }
        }
        for prof in &mut self.discover_profiles {
            normalize_profile_photos(prof);
        }
        for prof in &mut self.standouts {
            normalize_profile_photos(prof);
        }
        for like in &mut self.incoming_likes {
            if let Some(ref mut prof) = like.profile {
                normalize_profile_photos(prof);
            }
        }
        for ch in &mut self.matches {
            let next = crate::api::optimize_hinge_photo_url(&ch.peer_photo_url);
            if next != ch.peer_photo_url {
                ch.peer_photo_url = next;
            }
        }
    }

    fn ensure_prompt_catalog_loaded(&mut self) {
        if self.prompt_catalog.is_empty() {
            self.prompt_catalog = crate::kv_get(KV_PROMPTS_KEY)
                .and_then(|s| serde_json::from_str::<BTreeMap<String, String>>(&s).ok())
                .unwrap_or_default();
        }
    }

    /// Synchronizes host-supplied config/secrets (e.g. from `/hinge-signin` QR or Settings)
    /// into `self.session`. Returns `true` if authentication became newly active.
    fn absorb_config(&mut self, cfg: &ApiConfig) -> bool {
        let mut newly_signed_in = false;
        let fp = cfg.fingerprint();

        if !cfg.hinge_phone.trim().is_empty() && self.phone_draft.trim().is_empty() {
            self.phone_draft = cfg.hinge_phone.trim().to_string();
        }
        if !cfg.hinge_phone.trim().is_empty() && self.session.phone_number.trim().is_empty() {
            self.session.phone_number = cfg.hinge_phone.trim().to_string();
        }
        if !cfg.hinge_device_id.trim().is_empty() && self.session.device_id.trim().is_empty() {
            self.session.device_id = cfg.hinge_device_id.trim().to_string();
        }
        if !cfg.hinge_install_id.trim().is_empty() && self.session.install_id.trim().is_empty() {
            self.session.install_id = cfg.hinge_install_id.trim().to_string();
        }
        if !cfg.hinge_session_id.trim().is_empty() && self.session.session_id.trim().is_empty() {
            self.session.session_id = cfg.hinge_session_id.trim().to_string();
        }

        if cfg.has_secret_session() {
            let changed = self.session.config_fingerprint != fp || !self.session.has_hinge_auth();
            if changed {
                let was_signed_in = self.session.has_hinge_auth();
                self.session.identity_id = cfg.hinge_identity_id.trim().to_string();
                self.session.hinge_token = cfg.hinge_auth_token_secret.trim().to_string();
                if !cfg.sendbird_auth_token_secret.trim().is_empty() {
                    self.session.sendbird_token = cfg.sendbird_auth_token_secret.trim().to_string();
                }
                if !cfg.hinge_phone.trim().is_empty() {
                    self.session.phone_number = cfg.hinge_phone.trim().to_string();
                }
                if !cfg.hinge_device_id.trim().is_empty() {
                    self.session.device_id = cfg.hinge_device_id.trim().to_string();
                }
                if !cfg.hinge_install_id.trim().is_empty() {
                    self.session.install_id = cfg.hinge_install_id.trim().to_string();
                }
                if !cfg.hinge_session_id.trim().is_empty() {
                    self.session.session_id = cfg.hinge_session_id.trim().to_string();
                }
                self.session.installed = true;
                self.session.config_fingerprint = fp;
                self.auth_flow = AuthFlowState::SignedIn;
                self.qr_handoff_open = false;
                if self.screen == Screen::SignIn {
                    self.screen = Screen::Discover;
                }
                if !was_signed_in {
                    newly_signed_in = true;
                }
            }
        } else if !self.session.config_fingerprint.is_empty() && self.session.config_fingerprint != fp {
            // Host secrets that previously provided this session were cleared.
            self.session.clear_auth_tokens();
            self.session.config_fingerprint.clear();
            self.reset_signed_out_views();
        }

        if self.session.has_hinge_auth() {
            self.auth_flow = AuthFlowState::SignedIn;
            if self.screen == Screen::SignIn {
                self.screen = Screen::Discover;
            }
        } else {
            if matches!(self.auth_flow, AuthFlowState::SignedIn) {
                self.auth_flow = AuthFlowState::SignedOutPhone;
            }
            self.screen = Screen::SignIn;
        }

        newly_signed_in
    }

    fn reset_signed_out_views(&mut self) {
        self.screen = Screen::SignIn;
        self.auth_flow = AuthFlowState::SignedOutPhone;
        self.qr_handoff_open = false;
        self.otp_draft.clear();
        self.email_code_draft.clear();
        self.discover_profiles.clear();
        self.discover_idx = 0;
        self.card_page = 0;
        self.discover_loaded = false;
        self.standouts.clear();
        self.standout_idx = 0;
        self.standout_detail_open = false;
        self.standout_card_page = 0;
        self.standouts_loaded = false;
        self.incoming_likes.clear();
        self.likes_idx = 0;
        self.likes_detail_open = false;
        self.likes_card_page = 0;
        self.likes_loaded = false;
        self.matches.clear();
        self.matches_page = 0;
        self.matches_loaded = false;
        self.active_chat_messages.clear();
        self.chat_page = 0;
        self.user_profile = None;
        self.preferences = Preferences::default();
        self.prefs_dirty = false;
        self.profile_loaded = false;
        self.like_limit = LikeLimit::default();
        self.like_limit_loaded = false;
        self.like_composer = None;
        self.editing_field = None;
    }

    pub fn save_state(&mut self) {
        self.enforce_state_bounds();
        if let Ok(json) = serde_json::to_string(self) {
            if json.len() <= MAX_STATE_JSON_BYTES {
                crate::kv_set(KV_STATE_KEY, &json);
            }
        }
    }

    pub fn save_session(&self) {
        if let Ok(json) = serde_json::to_string(&self.session) {
            crate::kv_set(KV_SESSION_KEY, &json);
        }
    }

    fn save_session_if_changed(&mut self) {
        if self.loaded_session.as_ref() != Some(&self.session) {
            self.save_session();
            self.loaded_session = Some(self.session.clone());
        }
    }

    pub fn save_prompts(&self) {
        if self.prompt_catalog.is_empty() {
            return;
        }
        if let Ok(json) = serde_json::to_string(&self.prompt_catalog) {
            if json.len() <= MAX_PROMPTS_JSON_BYTES {
                crate::kv_set(KV_PROMPTS_KEY, &json);
            }
        }
    }

    fn enforce_state_bounds(&mut self) {
        fn clamp_chars(s: &mut String, max_chars: usize) {
            if s.chars().count() > max_chars {
                *s = s.chars().take(max_chars).collect();
            }
        }
        self.discover_profiles.truncate(12);
        self.standouts.truncate(20);
        self.incoming_likes.truncate(25);
        self.matches.truncate(40);
        if self.active_chat_messages.len() > 80 {
            let drop_n = self.active_chat_messages.len() - 80;
            self.active_chat_messages.drain(0..drop_n);
        }
        clamp_chars(&mut self.status_message, 220);
        clamp_chars(&mut self.last_error, 220);
        clamp_chars(&mut self.phone_draft, 32);
        clamp_chars(&mut self.otp_draft, 16);
        clamp_chars(&mut self.email_code_draft, 16);
    }

    // ---------------- Query Helpers for Canvas & Tests ----------------

    pub fn is_signed_in(&self) -> bool {
        self.session.has_hinge_auth() && matches!(self.auth_flow, AuthFlowState::SignedIn)
    }

    pub fn current_discover_profile(&self) -> Option<&PublicProfile> {
        if self.discover_profiles.is_empty() {
            return None;
        }
        let idx = self.discover_idx.min(self.discover_profiles.len() - 1);
        self.discover_profiles.get(idx)
    }

    pub fn current_standout_profile(&self) -> Option<&PublicProfile> {
        if self.standouts.is_empty() {
            return None;
        }
        let idx = self.standout_idx.min(self.standouts.len() - 1);
        self.standouts.get(idx)
    }

    pub fn current_incoming_like(&self) -> Option<&IncomingLike> {
        if self.incoming_likes.is_empty() {
            return None;
        }
        let idx = self.likes_idx.min(self.incoming_likes.len() - 1);
        self.incoming_likes.get(idx)
    }

    pub fn active_match(&self) -> Option<&MatchChannel> {
        let Screen::Chat(key) = &self.screen else {
            return None;
        };
        self.matches
            .iter()
            .find(|m| m.channel_url == *key || m.peer_id == *key)
    }

    pub fn ordered_matches(&self) -> Vec<&MatchChannel> {
        let mut your_turn: Vec<&MatchChannel> =
            self.matches.iter().filter(|m| m.your_turn).collect();
        let mut their_turn: Vec<&MatchChannel> =
            self.matches.iter().filter(|m| !m.your_turn).collect();
        your_turn.sort_by_key(|a| std::cmp::Reverse(a.last_message_at_ms));
        their_turn.sort_by_key(|a| std::cmp::Reverse(a.last_message_at_ms));
        your_turn.extend(their_turn);
        your_turn
    }

    pub fn your_turn_count(&self) -> usize {
        self.matches.iter().filter(|m| m.your_turn).count()
    }

    pub fn editing_field_value(&self) -> String {
        let Some(field) = self.editing_field else {
            return String::new();
        };
        let Some(ref prof) = self.user_profile else {
            return String::new();
        };
        match field {
            ProfileEditField::Hometown => prof.hometown.clone(),
            ProfileEditField::Prompt(idx) => prof
                .answers
                .get(idx)
                .map(|a| a.answer.clone())
                .unwrap_or_default(),
        }
    }

    /// Returns `(placeholder, current_query, submit_action)` for the single active
    /// text-input target on screen, ensuring `SearchSubmit` always routes unambiguously.
    pub fn active_search_bar(&self) -> Option<(String, String, String)> {
        if self.qr_handoff_open {
            return None;
        }
        if let Some(ref draft) = self.like_composer {
            return Some((
                "Add a thoughtful comment (optional)".into(),
                draft.comment.clone(),
                "like_comment".into(),
            ));
        }
        if let Some(field) = self.editing_field {
            let placeholder = match field {
                ProfileEditField::Hometown => "Enter your hometown".into(),
                ProfileEditField::Prompt(idx) => self
                    .user_profile
                    .as_ref()
                    .and_then(|u| u.answers.get(idx))
                    .map(|a| {
                        if a.question.is_empty() {
                            "Write your prompt answer".into()
                        } else {
                            format!("Answer: {}", a.question)
                        }
                    })
                    .unwrap_or_else(|| "Write your prompt answer".into()),
            };
            return Some((
                placeholder,
                self.editing_field_value(),
                "profile_save".into(),
            ));
        }
        match &self.screen {
            Screen::SignIn => match &self.auth_flow {
                AuthFlowState::SignedOutPhone => Some((
                    "Mobile number with country code (e.g. +15551234567)".into(),
                    self.phone_draft.clone(),
                    "auth_phone".into(),
                )),
                AuthFlowState::AwaitingSmsOtp => Some((
                    "Enter 6-digit verification code".into(),
                    self.otp_draft.clone(),
                    "auth_otp".into(),
                )),
                AuthFlowState::AwaitingEmail2Fa { email, .. } => Some((
                    if email.is_empty() {
                        "Enter email verification code".into()
                    } else {
                        format!("Code sent to {email}")
                    },
                    self.email_code_draft.clone(),
                    "auth_email".into(),
                )),
                AuthFlowState::SignedIn => None,
            },
            Screen::Chat(_) => Some((
                "Write a message...".into(),
                String::new(),
                "chat_send".into(),
            )),
            _ => None,
        }
    }

    // ---------------- Event Handlers ----------------

    pub fn handle_init(&mut self, cfg: &ApiConfig, now_ms: i64) {
        self.last_error.clear();
        let newly_signed_in = self.absorb_config(cfg);
        if self.is_signed_in() {
            if newly_signed_in || !self.discover_loaded {
                self.load_discover(cfg, now_ms);
            }
        } else {
            self.screen = Screen::SignIn;
            if self.status_message.is_empty() {
                self.status_message = "Sign in on your phone or with your mobile number.".into();
            }
        }
        self.save_session_if_changed();
        self.save_state();
    }

    pub fn handle_config_changed(&mut self, cfg: &ApiConfig, now_ms: i64) {
        self.last_error.clear();
        let newly_signed_in = self.absorb_config(cfg);
        if self.is_signed_in() {
            self.qr_handoff_open = false;
            if !self.session.has_sendbird_auth() {
                let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
                let _ = client.authenticate_sendbird();
                self.last_http_status = client.last_status;
            }
            if newly_signed_in || !self.discover_loaded {
                self.screen = Screen::Discover;
                self.load_discover(cfg, now_ms);
                if self.last_error.is_empty() {
                    self.status_message = "Connected to your Hinge account.".into();
                }
            }
        } else {
            self.status_message = "Sign in on your phone or with your mobile number.".into();
        }
        self.save_session_if_changed();
        self.save_state();
    }

    pub fn handle_page_change(&mut self, page: usize, _cfg: &ApiConfig, _now_ms: i64) {
        let mut changed = false;
        match &self.screen {
            Screen::Discover => {
                if let Some(prof) = self.current_discover_profile() {
                    let max_p = prof.total_pages().saturating_sub(1);
                    let next = page.min(max_p);
                    if self.card_page != next {
                        self.card_page = next;
                        changed = true;
                    }
                }
            }
            Screen::Standouts => {
                if self.standout_detail_open {
                    if let Some(prof) = self.current_standout_profile() {
                        let max_p = prof.total_pages().saturating_sub(1);
                        let next = page.min(max_p);
                        if self.standout_card_page != next {
                            self.standout_card_page = next;
                            changed = true;
                        }
                    }
                } else if !self.standouts.is_empty() {
                    let max_idx = self.standouts.len().saturating_sub(1);
                    let next = page.min(max_idx);
                    if self.standout_idx != next || self.standout_card_page != 0 {
                        self.standout_idx = next;
                        self.standout_card_page = 0;
                        changed = true;
                    }
                }
            }
            Screen::LikesYou => {
                if self.likes_detail_open {
                    if let Some(prof) = self.current_incoming_like().and_then(|l| l.profile.as_ref()) {
                        let max_p = prof.total_pages().saturating_sub(1);
                        let next = page.min(max_p);
                        if self.likes_card_page != next {
                            self.likes_card_page = next;
                            changed = true;
                        }
                    }
                } else if !self.incoming_likes.is_empty() {
                    let max_idx = self.incoming_likes.len().saturating_sub(1);
                    let next = page.min(max_idx);
                    if self.likes_idx != next || self.likes_card_page != 0 {
                        self.likes_idx = next;
                        self.likes_card_page = 0;
                        changed = true;
                    }
                }
            }
            Screen::Matches => {
                let total = self.matches_total_pages();
                let next = page.min(total.saturating_sub(1));
                if self.matches_page != next {
                    self.matches_page = next;
                    changed = true;
                }
            }
            Screen::Chat(_) => {
                let total = self.chat_total_pages();
                let next = page.min(total.saturating_sub(1));
                if self.chat_page != next {
                    self.chat_page = next;
                    changed = true;
                }
            }
            _ => {}
        }
        if changed {
            self.save_state();
        }
    }

    pub fn handle_canvas_tap(&mut self, _x: u16, _y: u16, _cfg: &ApiConfig, _now_ms: i64) {
        // All interactive controls use explicit HitRegions.
    }

    pub fn handle_search_submit(&mut self, query: &str, cfg: &ApiConfig, now_ms: i64) {
        let trimmed = query.trim();
        self.last_error.clear();

        if let Some(ref mut draft) = self.like_composer {
            draft.comment = trimmed.to_string();
            self.status_message = if trimmed.is_empty() {
                "Comment cleared.".into()
            } else {
                "Comment added — tap Send to deliver.".into()
            };
            self.save_state();
            return;
        }

        if let Some(field) = self.editing_field {
            self.commit_profile_edit(field, trimmed, cfg, now_ms);
            self.save_state();
            return;
        }

        match self.screen.clone() {
            Screen::SignIn => match self.auth_flow.clone() {
                AuthFlowState::SignedOutPhone => {
                    self.phone_draft = normalize_phone_input(trimmed);
                    self.status_message = if self.phone_draft.is_empty() {
                        "Enter your mobile number to receive a code.".into()
                    } else {
                        "Number ready — tap Send Verification Code.".into()
                    };
                }
                AuthFlowState::AwaitingSmsOtp => {
                    self.otp_draft = trimmed
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric())
                        .collect();
                    self.status_message = if self.otp_draft.is_empty() {
                        "Enter the verification code sent to your phone.".into()
                    } else {
                        "Code entered — tap Verify Code.".into()
                    };
                }
                AuthFlowState::AwaitingEmail2Fa { .. } => {
                    self.email_code_draft = trimmed
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric())
                        .collect();
                    self.status_message = if self.email_code_draft.is_empty() {
                        "Enter the verification code sent to your email.".into()
                    } else {
                        "Email code entered — tap Verify Email Code.".into()
                    };
                }
                AuthFlowState::SignedIn => {}
            },
            Screen::Chat(key) => {
                if trimmed.is_empty() {
                    self.status_message = "Write a message before sending.".into();
                } else {
                    self.send_chat_message(&key, trimmed, cfg, now_ms);
                }
            }
            _ => {}
        }

        self.save_session_if_changed();
        self.save_state();
    }

    pub fn handle_action(&mut self, id: &str, cfg: &ApiConfig, now_ms: i64) {
        self.last_error.clear();

        match id {
            "banner:dismiss" => {
                self.status_message.clear();
                self.last_error.clear();
            }

            // -------- Auth & Phone QR --------
            "auth:open_qr" => {
                self.qr_handoff_open = true;
                self.status_message = "Scan this code with your phone to sign in to Hinge.".into();
            }
            "auth:dismiss_qr" => {
                self.qr_handoff_open = false;
            }
            "auth:send_sms" | "auth:resend_sms" => {
                self.action_send_sms(cfg, now_ms);
            }
            "auth:verify_otp" => {
                self.action_verify_otp(cfg, now_ms);
            }
            "auth:verify_email" => {
                self.action_verify_email(cfg, now_ms);
            }
            "auth:back_phone" => {
                self.auth_flow = AuthFlowState::SignedOutPhone;
                self.otp_draft.clear();
                self.email_code_draft.clear();
                self.status_message = "Enter your mobile number to sign in.".into();
            }
            "auth:sign_out" => {
                self.session.clear_auth_tokens();
                self.session.config_fingerprint.clear();
                self.reset_signed_out_views();
                self.status_message = "Signed out of Hinge.".into();
            }

            // -------- Primary Tabs (require signed-in session) --------
            "tab:discover" if self.is_signed_in() => {
                self.like_composer = None;
                self.editing_field = None;
                self.standout_detail_open = false;
                self.standout_card_page = 0;
                self.likes_detail_open = false;
                self.likes_card_page = 0;
                self.screen = Screen::Discover;
                if !self.discover_loaded {
                    self.load_discover(cfg, now_ms);
                }
            }
            "tab:standouts" if self.is_signed_in() => {
                self.like_composer = None;
                self.editing_field = None;
                self.standout_detail_open = false;
                self.standout_card_page = 0;
                self.likes_detail_open = false;
                self.likes_card_page = 0;
                self.screen = Screen::Standouts;
                if !self.standouts_loaded {
                    self.load_standouts(cfg, now_ms);
                }
            }
            "tab:likes" if self.is_signed_in() => {
                self.like_composer = None;
                self.editing_field = None;
                self.standout_detail_open = false;
                self.standout_card_page = 0;
                self.likes_detail_open = false;
                self.likes_card_page = 0;
                self.screen = Screen::LikesYou;
                if !self.likes_loaded {
                    self.load_incoming_likes(cfg, now_ms);
                }
            }
            "tab:matches" if self.is_signed_in() => {
                self.like_composer = None;
                self.editing_field = None;
                self.standout_detail_open = false;
                self.standout_card_page = 0;
                self.likes_detail_open = false;
                self.likes_card_page = 0;
                self.screen = Screen::Matches;
                if !self.matches_loaded {
                    self.load_matches(cfg, now_ms);
                }
            }
            "tab:profile" if self.is_signed_in() => {
                self.like_composer = None;
                self.editing_field = None;
                self.standout_detail_open = false;
                self.standout_card_page = 0;
                self.likes_detail_open = false;
                self.likes_card_page = 0;
                self.screen = Screen::Profile;
                if !self.profile_loaded {
                    self.load_self_profile(cfg, now_ms);
                }
            }

            // -------- Discover --------
            "discover:filter:all" if self.is_signed_in() => {
                self.discover_filter = DiscoverFilter::All;
                self.discover_idx = 0;
                self.card_page = 0;
                self.load_discover(cfg, now_ms);
            }
            "discover:filter:new_here" if self.is_signed_in() => {
                self.discover_filter = DiscoverFilter::NewHere;
                self.discover_idx = 0;
                self.card_page = 0;
                self.load_discover(cfg, now_ms);
            }
            "discover:filter:active_today" if self.is_signed_in() => {
                self.discover_filter = DiscoverFilter::ActiveToday;
                self.discover_idx = 0;
                self.card_page = 0;
                self.load_discover(cfg, now_ms);
            }
            "discover:refresh" if self.is_signed_in() => {
                self.discover_idx = 0;
                self.card_page = 0;
                self.load_discover_inner(cfg, now_ms, true);
            }
            "discover:repeat_skipped" if self.is_signed_in() => {
                self.action_repeat_skipped(cfg, now_ms);
            }
            "discover:page:prev" if self.is_signed_in() => {
                self.card_page = self.card_page.saturating_sub(1);
            }
            "discover:page:next" if self.is_signed_in() => {
                if let Some(p) = self.current_discover_profile() {
                    let max_p = p.total_pages().saturating_sub(1);
                    if self.card_page < max_p {
                        self.card_page += 1;
                    }
                }
            }
            "discover:skip" if self.is_signed_in() => {
                self.action_skip_discover(cfg, now_ms);
            }
            "discover:rose" if self.is_signed_in() => {
                self.open_discover_composer_for_current_page(true);
            }
            "discover:like:photo" if self.is_signed_in() => {
                let idx = self
                    .current_discover_profile()
                    .map(|p| {
                        if self.card_page < p.photos.len() {
                            self.card_page
                        } else {
                            0
                        }
                    })
                    .unwrap_or(0);
                self.open_discover_photo_composer(idx, false);
            }
            "discover:like:prompt" if self.is_signed_in() => {
                let idx = self
                    .current_discover_profile()
                    .map(|p| {
                        if self.card_page < p.answers.len() {
                            self.card_page
                        } else {
                            0
                        }
                    })
                    .unwrap_or(0);
                self.open_discover_prompt_composer(idx, false);
            }

            // -------- Like / Comment / Rose Composer --------
            "composer:clear_comment" => {
                if let Some(ref mut d) = self.like_composer {
                    d.comment.clear();
                }
            }
            "composer:toggle_rose" => {
                if let Some(ref mut d) = self.like_composer {
                    if !d.use_rose && self.like_limit_loaded && self.like_limit.superlikes <= 0 {
                        self.status_message = "You have no roses remaining right now.".into();
                    } else {
                        d.use_rose = !d.use_rose;
                    }
                }
            }
            "composer:cancel" => {
                self.like_composer = None;
            }
            "composer:send" if self.is_signed_in() => {
                self.action_send_like(cfg, now_ms);
            }

            // -------- Standouts --------
            "standouts:refresh" if self.is_signed_in() => {
                self.standout_idx = 0;
                self.standout_detail_open = false;
                self.standout_card_page = 0;
                self.load_standouts(cfg, now_ms);
            }
            "standouts:prev" if self.is_signed_in() => {
                if !self.standouts.is_empty() {
                    self.standout_idx = if self.standout_idx == 0 {
                        self.standouts.len() - 1
                    } else {
                        self.standout_idx - 1
                    };
                    self.standout_detail_open = false;
                    self.standout_card_page = 0;
                }
            }
            "standouts:next" if self.is_signed_in() => {
                if !self.standouts.is_empty() {
                    self.standout_idx = (self.standout_idx + 1) % self.standouts.len();
                    self.standout_detail_open = false;
                    self.standout_card_page = 0;
                }
            }
            "standouts:open_profile" if self.is_signed_in() => {
                if !self.standouts.is_empty() {
                    self.standout_detail_open = true;
                    self.standout_card_page = 0;
                }
            }
            "standouts:close_profile" if self.is_signed_in() => {
                self.standout_detail_open = false;
                self.standout_card_page = 0;
            }
            "standouts:page_prev" if self.is_signed_in() => {
                self.standout_card_page = self.standout_card_page.saturating_sub(1);
            }
            "standouts:page_next" if self.is_signed_in() => {
                if let Some(p) = self.current_standout_profile() {
                    let max_p = p.total_pages().saturating_sub(1);
                    if self.standout_card_page < max_p {
                        self.standout_card_page += 1;
                    }
                }
            }
            "standouts:send_rose" | "standouts:rose" if self.is_signed_in() => {
                self.open_standout_composer(true);
            }
            "standouts:like_prompt" if self.is_signed_in() => {
                self.open_standout_composer(false);
            }

            // -------- Likes You --------
            "likes:refresh" if self.is_signed_in() => {
                self.likes_idx = 0;
                self.likes_detail_open = false;
                self.likes_card_page = 0;
                self.load_incoming_likes(cfg, now_ms);
            }
            "likes:prev" if self.is_signed_in() => {
                if !self.incoming_likes.is_empty() {
                    self.likes_idx = if self.likes_idx == 0 {
                        self.incoming_likes.len() - 1
                    } else {
                        self.likes_idx - 1
                    };
                    self.likes_detail_open = false;
                    self.likes_card_page = 0;
                }
            }
            "likes:next" if self.is_signed_in() => {
                if !self.incoming_likes.is_empty() {
                    self.likes_idx = (self.likes_idx + 1) % self.incoming_likes.len();
                    self.likes_detail_open = false;
                    self.likes_card_page = 0;
                }
            }
            "likes:open_profile" if self.is_signed_in() => {
                if !self.incoming_likes.is_empty() {
                    let idx = self.likes_idx.min(self.incoming_likes.len() - 1);
                    if self.incoming_likes[idx].profile.is_none() {
                        self.ensure_prompt_catalog_loaded();
                        let subject_id = self.incoming_likes[idx].subject_id.clone();
                        let rating_token = self.incoming_likes[idx].rating_token.clone();
                        let origin = self.incoming_likes[idx].origin.clone();
                        let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
                        if let Ok(Some(prof)) = client.fetch_single_public_profile(
                            &subject_id,
                            &rating_token,
                            &origin,
                            &self.prompt_catalog,
                        ) {
                            self.incoming_likes[idx].profile = Some(prof);
                        }
                        self.last_http_status = client.last_status;
                    }
                    self.likes_detail_open = true;
                    self.likes_card_page = 0;
                }
            }
            "likes:close_profile" if self.is_signed_in() => {
                self.likes_detail_open = false;
                self.likes_card_page = 0;
            }
            "likes:page_prev" if self.is_signed_in() => {
                self.likes_card_page = self.likes_card_page.saturating_sub(1);
            }
            "likes:page_next" if self.is_signed_in() => {
                if let Some(p) = self.current_incoming_like().and_then(|l| l.profile.as_ref()) {
                    let max_p = p.total_pages().saturating_sub(1);
                    if self.likes_card_page < max_p {
                        self.likes_card_page += 1;
                    }
                }
            }
            "likes:skip" | "likes:pass" if self.is_signed_in() => {
                self.action_respond_like(false, cfg, now_ms);
            }
            "likes:match" if self.is_signed_in() => {
                self.action_respond_like(true, cfg, now_ms);
            }

            // -------- Matches & Chat --------
            "matches:refresh" if self.is_signed_in() => {
                self.matches_page = 0;
                self.load_matches(cfg, now_ms);
            }
            "matches:page:prev" if self.is_signed_in() => {
                self.matches_page = self.matches_page.saturating_sub(1);
            }
            "matches:page:next" if self.is_signed_in() => {
                let total = self.matches_total_pages();
                if self.matches_page + 1 < total {
                    self.matches_page += 1;
                }
            }
            "chat:back" if self.is_signed_in() => {
                self.screen = Screen::Matches;
                self.chat_page = 0;
            }
            "chat:refresh" if self.is_signed_in() => {
                if let Screen::Chat(key) = self.screen.clone() {
                    self.load_chat_for_key(&key, cfg, now_ms);
                }
            }
            "chat:page:prev" if self.is_signed_in() => {
                // Page 0 = newest, higher page = older messages
                let total = self.chat_total_pages();
                if self.chat_page + 1 < total {
                    self.chat_page += 1;
                }
            }
            "chat:page:next" if self.is_signed_in() => {
                self.chat_page = self.chat_page.saturating_sub(1);
            }

            // -------- Profile / Preferences / Account --------
            "profile:sub:my" if self.is_signed_in() => {
                self.editing_field = None;
                self.profile_sub_tab = ProfileSubTab::MyProfile;
            }
            "profile:sub:prefs" if self.is_signed_in() => {
                self.editing_field = None;
                self.profile_sub_tab = ProfileSubTab::Preferences;
            }
            "profile:sub:account" if self.is_signed_in() => {
                self.editing_field = None;
                self.profile_sub_tab = ProfileSubTab::Account;
            }
            "profile:refresh" if self.is_signed_in() => {
                self.load_self_profile(cfg, now_ms);
            }
            "profile:toggle_pause" if self.is_signed_in() => {
                self.action_toggle_pause(cfg, now_ms);
            }
            "profile:cycle_intention" if self.is_signed_in() => {
                self.action_cycle_intention(cfg, now_ms);
            }
            "profile:edit:hometown" if self.is_signed_in() => {
                self.editing_field = Some(ProfileEditField::Hometown);
            }
            "profile:edit:cancel" => {
                self.editing_field = None;
            }
            "prefs:age_min:dec" if self.is_signed_in() => {
                if self.preferences.age_min > 18 {
                    self.preferences.age_min -= 1;
                    self.prefs_dirty = true;
                }
            }
            "prefs:age_min:inc" if self.is_signed_in() => {
                if self.preferences.age_min < self.preferences.age_max {
                    self.preferences.age_min += 1;
                    self.prefs_dirty = true;
                }
            }
            "prefs:age_max:dec" if self.is_signed_in() => {
                if self.preferences.age_max > self.preferences.age_min {
                    self.preferences.age_max -= 1;
                    self.prefs_dirty = true;
                }
            }
            "prefs:age_max:inc" if self.is_signed_in() => {
                if self.preferences.age_max < 80 {
                    self.preferences.age_max += 1;
                    self.prefs_dirty = true;
                }
            }
            "prefs:dist:dec" if self.is_signed_in() => {
                self.preferences.max_distance_miles =
                    self.preferences.max_distance_miles.saturating_sub(5).max(5);
                self.prefs_dirty = true;
            }
            "prefs:dist:inc" if self.is_signed_in() => {
                self.preferences.max_distance_miles =
                    (self.preferences.max_distance_miles + 5).min(100);
                self.prefs_dirty = true;
            }
            "prefs:gender:cycle" if self.is_signed_in() => {
                self.preferences.cycle_gender_preferences();
                self.prefs_dirty = true;
            }
            "prefs:toggle:age_dealbreaker" if self.is_signed_in() => {
                self.preferences.age_dealbreaker = !self.preferences.age_dealbreaker;
                self.prefs_dirty = true;
            }
            "prefs:toggle:distance_dealbreaker" if self.is_signed_in() => {
                self.preferences.distance_dealbreaker = !self.preferences.distance_dealbreaker;
                self.prefs_dirty = true;
            }
            "prefs:save" if self.is_signed_in() => {
                self.action_save_preferences(cfg, now_ms);
            }

            // -------- Parameterized Actions --------
            _ => {
                if !self.is_signed_in() {
                    // Ignore authenticated actions when signed out
                } else if let Some(rest) = id.strip_prefix("discover:page:") {
                    if let Ok(p) = rest.parse::<usize>() {
                        if let Some(prof) = self.current_discover_profile() {
                            self.card_page = p.min(prof.total_pages().saturating_sub(1));
                        }
                    }
                } else if let Some(rest) = id.strip_prefix("discover:like:photo:") {
                    if let Ok(idx) = rest.parse::<usize>() {
                        self.open_discover_photo_composer(idx, false);
                    }
                } else if let Some(rest) = id.strip_prefix("discover:like:prompt:") {
                    if let Ok(idx) = rest.parse::<usize>() {
                        self.open_discover_prompt_composer(idx, false);
                    }
                } else if let Some(rest) = id.strip_prefix("standouts:page:") {
                    if let Ok(p) = rest.parse::<usize>() {
                        if let Some(prof) = self.current_standout_profile() {
                            self.standout_card_page = p.min(prof.total_pages().saturating_sub(1));
                        }
                    }
                } else if let Some(rest) = id.strip_prefix("standouts:like:photo:") {
                    if let Ok(idx) = rest.parse::<usize>() {
                        if let Some(prof) = self.current_standout_profile().cloned() {
                            self.open_profile_photo_composer(&prof, idx, false, true);
                        }
                    }
                } else if let Some(rest) = id.strip_prefix("standouts:like:prompt:") {
                    if let Ok(idx) = rest.parse::<usize>() {
                        if let Some(prof) = self.current_standout_profile().cloned() {
                            self.open_profile_prompt_composer(&prof, idx, false, true);
                        }
                    }
                } else if let Some(rest) = id.strip_prefix("likes:page:") {
                    if let Ok(p) = rest.parse::<usize>() {
                        if let Some(prof) = self
                            .current_incoming_like()
                            .and_then(|l| l.profile.as_ref())
                        {
                            self.likes_card_page = p.min(prof.total_pages().saturating_sub(1));
                        }
                    }
                } else if let Some(key) = id.strip_prefix("matches:open:") {
                    self.open_match_chat(key, cfg, now_ms);
                } else if let Some(rest) = id.strip_prefix("profile:edit:prompt:") {
                    if let Ok(idx) = rest.parse::<usize>() {
                        let count = self
                            .user_profile
                            .as_ref()
                            .map(|u| u.answers.len())
                            .unwrap_or(0);
                        if idx < count {
                            self.editing_field = Some(ProfileEditField::Prompt(idx));
                        }
                    }
                }
            }
        }

        self.save_session_if_changed();
        self.save_state();
    }

    // ---------------- Auth Actions ----------------

    fn action_send_sms(&mut self, cfg: &ApiConfig, now_ms: i64) {
        let phone = normalize_phone_input(&self.phone_draft);
        if phone.len() < 8 {
            self.last_error = "Enter a valid mobile number including country code (for example +15551234567).".into();
            return;
        }
        self.phone_draft = phone.clone();
        let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
        let res = client.initiate_sms(&phone);
        self.last_http_status = client.last_status;
        match res {
            Ok(()) => {
                self.auth_flow = AuthFlowState::AwaitingSmsOtp;
                self.otp_draft.clear();
                self.status_message = format!("Verification code sent to {phone}.");
            }
            Err(e) => {
                self.last_error = e;
            }
        }
    }

    fn action_verify_otp(&mut self, cfg: &ApiConfig, now_ms: i64) {
        let code = self.otp_draft.trim().to_string();
        if code.len() < 4 {
            self.last_error = "Enter the verification code from your text message first.".into();
            return;
        }
        let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
        let res = client.submit_sms_otp(&code);
        self.last_http_status = client.last_status;
        match res {
            Ok(OtpSubmitOutcome::SignedIn) => {
                self.auth_flow = AuthFlowState::SignedIn;
                self.otp_draft.clear();
                self.qr_handoff_open = false;
                self.screen = Screen::Discover;
                self.status_message = "Signed in to Hinge.".into();
                self.load_discover(cfg, now_ms);
            }
            Ok(OtpSubmitOutcome::Email2FaRequired { case_id, email }) => {
                self.auth_flow = AuthFlowState::AwaitingEmail2Fa {
                    case_id,
                    email: email.clone(),
                };
                self.email_code_draft.clear();
                self.status_message = if email.is_empty() {
                    "Hinge sent a second verification code to your email.".into()
                } else {
                    format!("Hinge sent a verification code to {email}.")
                };
            }
            Err(e) => {
                self.last_error = e;
            }
        }
    }

    fn action_verify_email(&mut self, cfg: &ApiConfig, now_ms: i64) {
        let AuthFlowState::AwaitingEmail2Fa { case_id, .. } = self.auth_flow.clone() else {
            return;
        };
        let code = self.email_code_draft.trim().to_string();
        if code.len() < 4 {
            self.last_error = "Enter the verification code sent to your email first.".into();
            return;
        }
        let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
        let res = client.submit_email_code(&case_id, &code);
        self.last_http_status = client.last_status;
        match res {
            Ok(()) => {
                self.auth_flow = AuthFlowState::SignedIn;
                self.email_code_draft.clear();
                self.otp_draft.clear();
                self.qr_handoff_open = false;
                self.screen = Screen::Discover;
                self.status_message = "Device verified — welcome to Hinge.".into();
                self.load_discover(cfg, now_ms);
            }
            Err(e) => {
                self.last_error = e;
            }
        }
    }

    // ---------------- Live Data Loaders (Budget-Safe <= 5 calls each) ----------------

    pub fn load_discover(&mut self, cfg: &ApiConfig, now_ms: i64) {
        self.load_discover_inner(cfg, now_ms, false);
    }

    fn load_discover_inner(&mut self, cfg: &ApiConfig, now_ms: i64, force_refresh_limit: bool) {
        self.ensure_prompt_catalog_loaded();
        let mut prompts_updated = false;
        {
            let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
            if self.prompt_catalog.is_empty() {
                if let Ok(map) = client.fetch_prompts() {
                    if !map.is_empty() {
                        self.prompt_catalog = map;
                        prompts_updated = true;
                    }
                }
            }
            if force_refresh_limit || !self.like_limit_loaded {
                if let Ok(limit) = client.fetch_like_limit() {
                    self.like_limit = limit;
                    self.like_limit_loaded = true;
                }
            }
            let res = client.fetch_recommendations(self.discover_filter, &self.prompt_catalog);
            self.last_http_status = client.last_status;
            match res {
                Ok(profiles) => {
                    let count = profiles.len();
                    self.discover_profiles = profiles;
                    self.discover_idx = 0;
                    self.card_page = 0;
                    self.discover_loaded = true;
                    self.status_message = if count == 0 {
                        "No new profiles right now — try Refresh or Review Skipped.".into()
                    } else {
                        format!("Loaded {count} profiles.")
                    };
                }
                Err(e) => {
                    self.last_error = e;
                }
            }
        }
        if prompts_updated {
            self.save_prompts();
        }
    }

    fn action_repeat_skipped(&mut self, cfg: &ApiConfig, now_ms: i64) {
        let res = {
            let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
            let r = client.repeat_skipped();
            self.last_http_status = client.last_status;
            r
        };
        match res {
            Ok(()) => {
                self.load_discover(cfg, now_ms);
                if self.last_error.is_empty() {
                    self.status_message = "Previously skipped profiles restored.".into();
                }
            }
            Err(e) => self.last_error = e,
        }
    }

    fn action_skip_discover(&mut self, cfg: &ApiConfig, now_ms: i64) {
        let Some(profile) = self.current_discover_profile().cloned() else {
            return;
        };
        let res = {
            let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
            let r = client.skip_profile(&profile.subject_id, &profile.rating_token, &profile.origin);
            self.last_http_status = client.last_status;
            r
        };
        match res {
            Ok(()) => {
                self.remove_discover_subject(&profile.subject_id);
                self.status_message = format!("Skipped {}.", profile.display_name());
            }
            Err(e) => self.last_error = e,
        }
    }

    fn open_profile_photo_composer(
        &mut self,
        prof: &PublicProfile,
        photo_idx: usize,
        use_rose: bool,
        from_standouts: bool,
    ) {
        let Some(photo) = prof.photos.get(photo_idx).cloned() else {
            return;
        };
        let heading = if !photo.prompt_text.is_empty() {
            photo.prompt_text.clone()
        } else {
            format!("Photo {}", photo_idx + 1)
        };
        let excerpt = if !photo.caption.is_empty() {
            photo.caption.clone()
        } else if !photo.location.is_empty() {
            photo.location.clone()
        } else {
            format!("{}'s photo", prof.display_name())
        };
        let origin = if from_standouts && prof.origin.is_empty() {
            "standouts".into()
        } else {
            prof.origin.clone()
        };
        self.like_composer = Some(LikeDraft {
            subject_id: prof.subject_id.clone(),
            rating_token: prof.rating_token.clone(),
            origin,
            profile_name: prof.display_name().to_string(),
            profile_age: prof.age,
            target_kind: LikeTargetKind::Photo,
            target_index: photo_idx,
            target_heading: heading,
            target_excerpt: excerpt,
            photo: Some(photo),
            prompt: None,
            comment: String::new(),
            use_rose,
            from_standouts,
        });
    }

    fn open_profile_prompt_composer(
        &mut self,
        prof: &PublicProfile,
        prompt_idx: usize,
        use_rose: bool,
        from_standouts: bool,
    ) {
        let Some(ans) = prof.answers.get(prompt_idx).cloned() else {
            return;
        };
        let heading = if ans.question.is_empty() {
            format!("Prompt {}", prompt_idx + 1)
        } else {
            ans.question.clone()
        };
        let origin = if from_standouts && prof.origin.is_empty() {
            "standouts".into()
        } else {
            prof.origin.clone()
        };
        self.like_composer = Some(LikeDraft {
            subject_id: prof.subject_id.clone(),
            rating_token: prof.rating_token.clone(),
            origin,
            profile_name: prof.display_name().to_string(),
            profile_age: prof.age,
            target_kind: LikeTargetKind::Prompt,
            target_index: prompt_idx,
            target_heading: heading,
            target_excerpt: ans.answer.clone(),
            photo: None,
            prompt: Some(ans),
            comment: String::new(),
            use_rose,
            from_standouts,
        });
    }

    fn open_profile_composer_for_page(
        &mut self,
        prof: &PublicProfile,
        page: usize,
        use_rose: bool,
        from_standouts: bool,
    ) {
        if prof.answers.get(page).is_some() {
            self.open_profile_prompt_composer(prof, page, use_rose, from_standouts);
        } else if prof.photos.get(page).is_some() {
            self.open_profile_photo_composer(prof, page, use_rose, from_standouts);
        } else if !prof.photos.is_empty() {
            self.open_profile_photo_composer(prof, 0, use_rose, from_standouts);
        } else if !prof.answers.is_empty() {
            self.open_profile_prompt_composer(prof, 0, use_rose, from_standouts);
        }
    }

    fn open_discover_photo_composer(&mut self, photo_idx: usize, use_rose: bool) {
        let Some(prof) = self.current_discover_profile().cloned() else {
            return;
        };
        self.open_profile_photo_composer(&prof, photo_idx, use_rose, false);
    }

    fn open_discover_prompt_composer(&mut self, prompt_idx: usize, use_rose: bool) {
        let Some(prof) = self.current_discover_profile().cloned() else {
            return;
        };
        self.open_profile_prompt_composer(&prof, prompt_idx, use_rose, false);
    }

    fn open_discover_composer_for_current_page(&mut self, use_rose: bool) {
        if use_rose && self.like_limit_loaded && self.like_limit.superlikes <= 0 {
            self.status_message = "You have no roses remaining right now.".into();
            return;
        }
        let Some(prof) = self.current_discover_profile().cloned() else {
            return;
        };
        self.open_profile_composer_for_page(&prof, self.card_page, use_rose, false);
    }

    fn open_standout_composer(&mut self, use_rose: bool) {
        if use_rose && self.like_limit_loaded && self.like_limit.superlikes <= 0 {
            self.status_message = "You have no roses remaining right now.".into();
            return;
        }
        let Some(prof) = self.current_standout_profile().cloned() else {
            return;
        };
        if self.standout_detail_open {
            self.open_profile_composer_for_page(&prof, self.standout_card_page, use_rose, true);
            return;
        }
        if let Some(ans) = prof.answers.first().cloned() {
            let heading = if ans.question.is_empty() {
                "Standout Prompt".into()
            } else {
                ans.question.clone()
            };
            self.like_composer = Some(LikeDraft {
                subject_id: prof.subject_id.clone(),
                rating_token: prof.rating_token.clone(),
                origin: if prof.origin.is_empty() {
                    "standouts".into()
                } else {
                    prof.origin.clone()
                },
                profile_name: prof.display_name().to_string(),
                profile_age: prof.age,
                target_kind: LikeTargetKind::Prompt,
                target_index: 0,
                target_heading: heading,
                target_excerpt: ans.answer.clone(),
                photo: None,
                prompt: Some(ans),
                comment: String::new(),
                use_rose,
                from_standouts: true,
            });
        } else if let Some(photo) = prof.photos.first().cloned() {
            self.like_composer = Some(LikeDraft {
                subject_id: prof.subject_id.clone(),
                rating_token: prof.rating_token.clone(),
                origin: if prof.origin.is_empty() {
                    "standouts".into()
                } else {
                    prof.origin.clone()
                },
                profile_name: prof.display_name().to_string(),
                profile_age: prof.age,
                target_kind: LikeTargetKind::Photo,
                target_index: 0,
                target_heading: "Standout Photo".into(),
                target_excerpt: photo.caption.clone(),
                photo: Some(photo),
                prompt: None,
                comment: String::new(),
                use_rose,
                from_standouts: true,
            });
        }
    }

    fn action_send_like(&mut self, cfg: &ApiConfig, now_ms: i64) {
        let Some(draft) = self.like_composer.clone() else {
            return;
        };
        let (res, refreshed_limit) = {
            let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
            let r = client.send_like(&draft);
            let send_status = client.last_status;
            let refreshed = if r.is_ok() {
                client.fetch_like_limit().ok()
            } else {
                None
            };
            self.last_http_status = send_status;
            (r, refreshed)
        };
        match res {
            Ok(is_match) => {
                self.like_composer = None;
                if let Some(limit) = refreshed_limit {
                    self.like_limit = limit;
                    self.like_limit_loaded = true;
                } else if draft.use_rose {
                    if self.like_limit.superlikes > 0 {
                        self.like_limit.superlikes -= 1;
                    }
                } else if self.like_limit.likes > 0 {
                    self.like_limit.likes -= 1;
                }
                if draft.from_standouts {
                    self.standouts.retain(|p| p.subject_id != draft.subject_id);
                    if !self.standouts.is_empty() {
                        self.standout_idx = self.standout_idx.min(self.standouts.len() - 1);
                    } else {
                        self.standout_idx = 0;
                    }
                    self.standout_detail_open = false;
                    self.standout_card_page = 0;
                }
                self.remove_discover_subject(&draft.subject_id);
                if is_match {
                    self.matches_loaded = false;
                    self.status_message = format!("It's a match with {}!", draft.profile_name);
                } else if draft.use_rose {
                    self.status_message = format!("Rose sent to {}.", draft.profile_name);
                } else {
                    self.status_message = format!("Like sent to {}.", draft.profile_name);
                }
            }
            Err(e) => self.last_error = e,
        }
    }

    fn remove_discover_subject(&mut self, subject_id: &str) {
        self.discover_profiles.retain(|p| p.subject_id != subject_id);
        if self.discover_profiles.is_empty() {
            self.discover_idx = 0;
        } else {
            self.discover_idx = self.discover_idx.min(self.discover_profiles.len() - 1);
        }
        self.card_page = 0;
    }

    pub fn load_standouts(&mut self, cfg: &ApiConfig, now_ms: i64) {
        self.ensure_prompt_catalog_loaded();
        let res = {
            let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
            let r = client.fetch_standouts(&self.prompt_catalog);
            self.last_http_status = client.last_status;
            r
        };
        match res {
            Ok(items) => {
                self.standouts = items;
                self.standout_idx = 0;
                self.standout_detail_open = false;
                self.standout_card_page = 0;
                self.standouts_loaded = true;
                if self.standouts.is_empty() {
                    self.status_message = "No standouts available right now.".into();
                }
            }
            Err(e) => self.last_error = e,
        }
    }

    pub fn load_incoming_likes(&mut self, cfg: &ApiConfig, now_ms: i64) {
        self.ensure_prompt_catalog_loaded();
        let res = {
            let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
            let r = client.fetch_incoming_likes(&self.prompt_catalog);
            self.last_http_status = client.last_status;
            r
        };
        match res {
            Ok(items) => {
                self.incoming_likes = items;
                self.likes_idx = 0;
                self.likes_detail_open = false;
                self.likes_card_page = 0;
                self.likes_loaded = true;
                if self.incoming_likes.is_empty() {
                    self.status_message = "You're all caught up on Likes You.".into();
                }
            }
            Err(e) => self.last_error = e,
        }
    }

    fn action_respond_like(&mut self, accept: bool, cfg: &ApiConfig, now_ms: i64) {
        let Some(like) = self.current_incoming_like().cloned() else {
            return;
        };
        let display_name = like
            .profile
            .as_ref()
            .map(|p| p.display_name().to_string())
            .unwrap_or_else(|| "this member".into());
        let res = {
            let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
            let r = client.respond_like(&like, accept);
            self.last_http_status = client.last_status;
            r
        };
        match res {
            Ok(_) => {
                self.incoming_likes.retain(|l| l.subject_id != like.subject_id);
                if self.incoming_likes.is_empty() {
                    self.likes_idx = 0;
                } else {
                    self.likes_idx = self.likes_idx.min(self.incoming_likes.len() - 1);
                }
                self.likes_detail_open = false;
                self.likes_card_page = 0;
                if accept {
                    self.matches_loaded = false;
                    self.load_matches(cfg, now_ms);
                    if let Some(ch) = self.matches.iter().find(|m| m.peer_id == like.subject_id) {
                        let key = ch.key().to_string();
                        let has_channel = !ch.channel_url.is_empty();
                        self.screen = Screen::Chat(key.clone());
                        self.active_chat_messages.clear();
                        self.chat_page = 0;
                        if has_channel {
                            self.load_chat_for_key(&key, cfg, now_ms);
                        }
                    } else {
                        self.screen = Screen::Matches;
                    }
                    self.status_message = format!("Matched with {display_name}!");
                } else {
                    self.status_message = format!("Passed on {display_name}.");
                }
            }
            Err(e) => self.last_error = e,
        }
    }

    pub fn load_matches(&mut self, cfg: &ApiConfig, now_ms: i64) {
        self.ensure_prompt_catalog_loaded();
        let res = {
            let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
            let r = client.fetch_matches(&self.prompt_catalog);
            self.last_http_status = client.last_status;
            r
        };
        match res {
            Ok(list) => {
                self.matches = list;
                self.matches_loaded = true;
                let total = self.matches_total_pages();
                if self.matches_page >= total {
                    self.matches_page = total.saturating_sub(1);
                }
            }
            Err(e) => self.last_error = e,
        }
    }

    fn open_match_chat(&mut self, key: &str, cfg: &ApiConfig, now_ms: i64) {
        let Some(pos) = self
            .matches
            .iter()
            .position(|m| m.channel_url == key || m.peer_id == key)
        else {
            return;
        };
        self.matches[pos].unread_count = 0;
        let canonical = self.matches[pos].key().to_string();
        self.screen = Screen::Chat(canonical.clone());
        self.chat_page = 0;
        self.active_chat_messages.clear();
        self.load_chat_for_key(&canonical, cfg, now_ms);
    }

    fn load_chat_for_key(&mut self, key: &str, cfg: &ApiConfig, now_ms: i64) {
        let channel_url = self
            .matches
            .iter()
            .find(|m| m.channel_url == key || m.peer_id == key)
            .map(|m| m.channel_url.clone())
            .unwrap_or_default();
        if channel_url.is_empty() {
            self.active_chat_messages.clear();
            return;
        }
        let res = {
            let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
            let r = client.fetch_messages(&channel_url);
            self.last_http_status = client.last_status;
            r
        };
        match res {
            Ok(msgs) => {
                self.active_chat_messages = msgs;
                self.chat_page = 0;
            }
            Err(e) => self.last_error = e,
        }
    }

    fn send_chat_message(&mut self, key: &str, text: &str, cfg: &ApiConfig, now_ms: i64) {
        let Some((peer_id, channel_url)) = self
            .matches
            .iter()
            .find(|m| m.channel_url == key || m.peer_id == key)
            .map(|m| (m.peer_id.clone(), m.channel_url.clone()))
        else {
            self.last_error = "Could not find this conversation.".into();
            return;
        };
        let res = {
            let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
            let r = client.send_message(&peer_id, &channel_url, text);
            self.last_http_status = client.last_status;
            r
        };
        match res {
            Ok(msg) => {
                self.active_chat_messages.push(msg.clone());
                if let Some(ch) = self
                    .matches
                    .iter_mut()
                    .find(|m| m.channel_url == key || m.peer_id == key)
                {
                    ch.last_message = msg.text;
                    ch.last_sender_id = self.session.identity_id.clone();
                    ch.last_message_at_ms = now_ms;
                    ch.your_turn = false;
                    ch.unread_count = 0;
                }
                self.chat_page = 0;
                self.status_message = "Message sent.".into();
            }
            Err(e) => self.last_error = e,
        }
    }

    // ---------------- Self Profile & Preferences ----------------

    pub fn load_self_profile(&mut self, cfg: &ApiConfig, now_ms: i64) {
        self.ensure_prompt_catalog_loaded();
        let res = {
            let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
            let r = client.fetch_self_profile(&self.prompt_catalog);
            self.last_http_status = client.last_status;
            r
        };
        match res {
            Ok((profile, prefs)) => {
                self.user_profile = Some(profile);
                self.preferences = prefs;
                self.prefs_dirty = false;
                self.profile_loaded = true;
            }
            Err(e) => self.last_error = e,
        }
    }

    fn commit_profile_edit(
        &mut self,
        field: ProfileEditField,
        new_text: &str,
        cfg: &ApiConfig,
        now_ms: i64,
    ) {
        if new_text.is_empty() {
            self.last_error = "Please enter text before saving.".into();
            return;
        }
        match field {
            ProfileEditField::Hometown => {
                let res = {
                    let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
                    let r = client.update_profile_fields(Some(new_text), None);
                    self.last_http_status = client.last_status;
                    r
                };
                match res {
                    Ok(()) => {
                        if let Some(ref mut u) = self.user_profile {
                            u.hometown = new_text.to_string();
                        }
                        self.editing_field = None;
                        self.status_message = "Hometown updated.".into();
                    }
                    Err(e) => self.last_error = e,
                }
            }
            ProfileEditField::Prompt(idx) => {
                let Some(mut answers) = self.user_profile.as_ref().map(|u| u.answers.clone()) else {
                    self.editing_field = None;
                    return;
                };
                if idx >= answers.len() {
                    self.editing_field = None;
                    return;
                }
                answers[idx].answer = new_text.to_string();
                let res = {
                    let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
                    let r = client.update_answers(&answers);
                    self.last_http_status = client.last_status;
                    r
                };
                match res {
                    Ok(()) => {
                        if let Some(ref mut u) = self.user_profile {
                            u.answers = answers;
                        }
                        self.editing_field = None;
                        self.status_message = "Prompt answer saved.".into();
                    }
                    Err(e) => self.last_error = e,
                }
            }
        }
    }

    fn action_toggle_pause(&mut self, cfg: &ApiConfig, now_ms: i64) {
        let next_paused = !self
            .user_profile
            .as_ref()
            .map(|u| u.paused)
            .unwrap_or(false);
        let res = {
            let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
            let r = client.update_paused(next_paused);
            self.last_http_status = client.last_status;
            r
        };
        match res {
            Ok(()) => {
                if let Some(ref mut u) = self.user_profile {
                    u.paused = next_paused;
                }
                self.status_message = if next_paused {
                    "Profile paused — you won't be shown to new people.".into()
                } else {
                    "Profile active again.".into()
                };
            }
            Err(e) => self.last_error = e,
        }
    }

    fn action_cycle_intention(&mut self, cfg: &ApiConfig, now_ms: i64) {
        let cur = self
            .user_profile
            .as_ref()
            .map(|u| u.dating_intention.as_str())
            .unwrap_or("");
        let next_idx = DATING_INTENTIONS
            .iter()
            .position(|&s| s.eq_ignore_ascii_case(cur))
            .map(|i| (i + 1) % DATING_INTENTIONS.len())
            .unwrap_or(0);
        let next = DATING_INTENTIONS[next_idx];
        let res = {
            let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
            let r = client.update_profile_fields(None, Some(next));
            self.last_http_status = client.last_status;
            r
        };
        match res {
            Ok(()) => {
                if let Some(ref mut u) = self.user_profile {
                    u.dating_intention = next.to_string();
                }
                self.status_message = format!("Dating intention set to {next}.");
            }
            Err(e) => self.last_error = e,
        }
    }

    fn action_save_preferences(&mut self, cfg: &ApiConfig, now_ms: i64) {
        let prefs = self.preferences.clone();
        let res = {
            let mut client = HingeClient::new(cfg, &mut self.session, now_ms);
            let r = client.update_preferences(&prefs);
            self.last_http_status = client.last_status;
            r
        };
        match res {
            Ok(()) => {
                self.prefs_dirty = false;
                self.discover_loaded = false;
                self.status_message = "Dating preferences saved.".into();
            }
            Err(e) => self.last_error = e,
        }
    }

    pub fn matches_total_pages(&self) -> usize {
        self.matches.len().div_ceil(MATCHES_PER_PAGE).max(1)
    }

    pub fn chat_total_pages(&self) -> usize {
        self.active_chat_messages
            .len()
            .div_ceil(CHAT_MESSAGES_PER_PAGE)
            .max(1)
    }
}

pub fn normalize_phone_input(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let has_plus = trimmed.starts_with('+');
    let digits: String = trimmed.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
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
