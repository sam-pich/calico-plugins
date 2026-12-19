//! Real Hinge domain models, auth state, and SendBird chat types for `calico.hinge` v0.1.0.
//!
//! Zero fake profiles or demo fixtures: every struct maps directly to live
//! `prod-api.hingeaws.net` and SendBird responses.

use serde::{Deserialize, Serialize};

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

// ---------------- Navigation & Filters ----------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Screen {
    #[default]
    SignIn,
    Discover,
    Standouts,
    LikesYou,
    Matches,
    Chat(String), // channel_url (or peer_id fallback if channel not yet opened)
    Profile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProfileSubTab {
    #[default]
    MyProfile,
    Preferences,
    Account,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DiscoverFilter {
    #[default]
    All,
    NewHere,
    ActiveToday,
}

impl DiscoverFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::NewHere => "New Here",
            Self::ActiveToday => "Active Today",
        }
    }

    pub fn new_here(self) -> bool {
        matches!(self, Self::NewHere)
    }

    pub fn active_today(self) -> bool {
        matches!(self, Self::ActiveToday)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileEditField {
    Hometown,
    Prompt(usize),
}

impl ProfileEditField {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hometown => "Hometown",
            Self::Prompt(0) => "Prompt 1",
            Self::Prompt(1) => "Prompt 2",
            Self::Prompt(_) => "Prompt 3",
        }
    }
}

// ---------------- Auth Flow & Persisted Session ----------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AuthFlowState {
    #[default]
    SignedOutPhone,
    AwaitingSmsOtp,
    AwaitingEmail2Fa {
        case_id: String,
        email: String,
    },
    SignedIn,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionCredentials {
    #[serde(default)]
    pub phone_number: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub install_id: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub installed: bool,
    #[serde(default)]
    pub identity_id: String,
    #[serde(default)]
    pub hinge_token: String,
    #[serde(default)]
    pub hinge_expires: String,
    #[serde(default)]
    pub sendbird_token: String,
    #[serde(default)]
    pub sendbird_expires: String,
    #[serde(default)]
    pub config_fingerprint: String,
}

impl SessionCredentials {
    pub fn has_hinge_auth(&self) -> bool {
        !self.hinge_token.trim().is_empty() && !self.identity_id.trim().is_empty()
    }

    pub fn has_sendbird_auth(&self) -> bool {
        !self.sendbird_token.trim().is_empty() && !self.identity_id.trim().is_empty()
    }

    pub fn clear_auth_tokens(&mut self) {
        self.identity_id.clear();
        self.hinge_token.clear();
        self.hinge_expires.clear();
        self.sendbird_token.clear();
        self.sendbird_expires.clear();
    }
}

// ---------------- Real Hinge Photos, Prompts, Profiles ----------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Coordinate {
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BoundingBox {
    #[serde(default, rename = "topLeft")]
    pub top_left: Option<Coordinate>,
    #[serde(default, rename = "bottomRight")]
    pub bottom_right: Option<Coordinate>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PhotoAsset {
    pub url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub content_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cdn_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub caption: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prompt_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prompt_text: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub selfie_verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounding_box: Option<BoundingBox>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub location: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptAnswer {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub content_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prompt_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub question: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub answer: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoOrVoicePrompt {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prompt_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub question: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub transcript: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_poll: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub poll_options: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PublicProfile {
    pub subject_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rating_token: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub origin: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub first_name: String,
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub age: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_cm: Option<u16>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub height_display: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub location: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hometown: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub job_title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub work: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub school: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dating_intention: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub drinking: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub smoking: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub religion: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub politics: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub selfie_verified: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub photos: Vec<PhotoAsset>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<PromptAnswer>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extras: Vec<VideoOrVoicePrompt>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_standout: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub standout_reason: String,
}

impl PublicProfile {
    pub fn display_name(&self) -> &str {
        if self.first_name.trim().is_empty() {
            "Member"
        } else {
            self.first_name.trim()
        }
    }

    pub fn primary_photo_url(&self) -> Option<&str> {
        self.photos
            .iter()
            .find(|p| !p.url.trim().is_empty())
            .map(|p| p.url.as_str())
    }

    /// Number of discrete E-Ink pages needed to view all photos, prompts, and extras cleanly.
    pub fn total_pages(&self) -> usize {
        let base = self.photos.len().max(self.answers.len()).max(1);
        let with_extras = if !self.extras.is_empty() && base <= 1 {
            2
        } else {
            base
        };
        with_extras.clamp(1, 6)
    }

    pub fn vitals_summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.height_display.is_empty() {
            parts.push(self.height_display.clone());
        } else if let Some(cm) = self.height_cm {
            parts.push(format_height_cm(cm));
        }
        if !self.job_title.is_empty() {
            parts.push(self.job_title.clone());
        } else if !self.work.is_empty() {
            parts.push(self.work.clone());
        }
        if !self.school.is_empty() {
            parts.push(self.school.clone());
        }
        if !self.dating_intention.is_empty() {
            parts.push(self.dating_intention.clone());
        }
        parts.join(" · ")
    }
}

pub fn format_height_cm(cm: u16) -> String {
    if cm == 0 {
        return String::new();
    }
    let total_inches = ((cm as f64) / 2.54).round() as u16;
    let feet = total_inches / 12;
    let inches = total_inches % 12;
    format!("{feet}'{inches}\"")
}

// ---------------- Likes, Limits & Composer ----------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LikeLimit {
    #[serde(default)]
    pub likes: i32,
    #[serde(default)]
    pub superlikes: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LikeTargetKind {
    Photo,
    Prompt,
}

impl LikeTargetKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Photo => "Photo",
            Self::Prompt => "Prompt",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LikeDraft {
    pub subject_id: String,
    #[serde(default)]
    pub rating_token: String,
    #[serde(default)]
    pub origin: String,
    pub profile_name: String,
    #[serde(default)]
    pub profile_age: u8,
    pub target_kind: LikeTargetKind,
    pub target_index: usize,
    pub target_heading: String,
    pub target_excerpt: String,
    #[serde(default)]
    pub photo: Option<PhotoAsset>,
    #[serde(default)]
    pub prompt: Option<PromptAnswer>,
    #[serde(default)]
    pub comment: String,
    #[serde(default)]
    pub use_rose: bool,
    #[serde(default)]
    pub from_standouts: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IncomingLike {
    pub subject_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rating_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rating_token: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub origin: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub liked_item_label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub liked_item_excerpt: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_rose: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub created: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<PublicProfile>,
}

// ---------------- Matches & SendBird Chat ----------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchChannel {
    pub channel_url: String,
    pub peer_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub peer_name: String,
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub peer_age: u8,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub peer_photo_url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub peer_location: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub initiator_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub match_note: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub last_message: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub last_sender_id: String,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub last_message_at_ms: i64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub your_turn: bool,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub unread_count: u32,
}

impl MatchChannel {
    pub fn key(&self) -> &str {
        if !self.channel_url.is_empty() {
            &self.channel_url
        } else {
            &self.peer_id
        }
    }

    pub fn display_name(&self) -> &str {
        if self.peer_name.trim().is_empty() {
            "Match"
        } else {
            self.peer_name.trim()
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub message_id: String,
    pub sender_id: String,
    #[serde(default)]
    pub sender_name: String,
    pub text: String,
    #[serde(default)]
    pub created_at_ms: i64,
    #[serde(default)]
    pub from_me: bool,
}

// ---------------- Self Profile & Preferences ----------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UserProfile {
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub first_name: String,
    #[serde(default)]
    pub last_name: String,
    #[serde(default)]
    pub age: u8,
    #[serde(default)]
    pub height_cm: Option<u16>,
    #[serde(default)]
    pub height_display: String,
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub hometown: String,
    #[serde(default)]
    pub job_title: String,
    #[serde(default)]
    pub school: String,
    #[serde(default)]
    pub dating_intention: String,
    #[serde(default)]
    pub drinking: String,
    #[serde(default)]
    pub smoking: String,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub photos: Vec<PhotoAsset>,
    #[serde(default)]
    pub answers: Vec<PromptAnswer>,
}

impl UserProfile {
    pub fn display_name(&self) -> &str {
        if self.first_name.trim().is_empty() {
            "Your Profile"
        } else {
            self.first_name.trim()
        }
    }

    pub fn primary_photo_url(&self) -> Option<&str> {
        self.photos
            .iter()
            .find(|p| !p.url.trim().is_empty())
            .map(|p| p.url.as_str())
    }
}

pub const DATING_INTENTIONS: &[&str] = &[
    "Life partner",
    "Long-term relationship",
    "Long-term, open to short",
    "Short-term, open to long",
    "Figuring out my dating goals",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preferences {
    pub age_min: u8,
    pub age_max: u8,
    pub max_distance_miles: u16,
    pub age_dealbreaker: bool,
    pub distance_dealbreaker: bool,
    #[serde(default)]
    pub gender_preferences: Vec<String>,
    /// Preserved raw JSON object from GET /preference/v2/selected for lossless PATCH updates.
    #[serde(default)]
    pub raw_json: Option<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            age_min: 22,
            age_max: 35,
            max_distance_miles: 25,
            age_dealbreaker: false,
            distance_dealbreaker: false,
            gender_preferences: Vec::new(),
            raw_json: None,
        }
    }
}

impl Preferences {
    pub fn gender_label(&self) -> String {
        if self.gender_preferences.is_empty() {
            return "Everyone".into();
        }
        let has_w = self.gender_preferences.iter().any(|g| {
            let l = g.to_ascii_lowercase();
            l.contains("woman") || l == "female" || l == "f" || l == "women"
        });
        let has_m = self.gender_preferences.iter().any(|g| {
            let l = g.to_ascii_lowercase();
            (l.contains("man") && !l.contains("woman")) || l == "male" || l == "m" || l == "men"
        });
        match (has_w, has_m) {
            (true, true) => "Everyone".into(),
            (true, false) => "Women".into(),
            (false, true) => "Men".into(),
            (false, false) => self.gender_preferences.join(", "),
        }
    }

    pub fn cycle_gender_preferences(&mut self) {
        match self.gender_label().as_str() {
            "Everyone" => self.gender_preferences = vec!["woman".into()],
            "Women" => self.gender_preferences = vec!["man".into()],
            _ => self.gender_preferences = vec!["woman".into(), "man".into()],
        }
    }
}
