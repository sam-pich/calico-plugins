//! Core application state, KV persistence, sleep timer, and event reducer.

use crate::api::{ApiConfig, SpotifyClient};
use crate::auth::{extract_oauth_code, redact_text, PkceSession, TokenCache};
use crate::demo;
use crate::lyrics::{active_line_index, LyricsCache, TrackLyrics};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const KV_STATE_KEY: &str = "spotify_state_v1";
pub const KV_LYRICS_KEY: &str = "spotify_lyrics_v1";
pub const KV_TOKEN_KEY: &str = "spotify_token_v1";

pub const MAX_RECENT_SEARCHES: usize = 8;
pub const MAX_AUDIO_FEAT_CACHE: usize = 64;
pub const MAX_STATE_JSON_BYTES: usize = 180 * 1024;

pub const LIST_PER_PAGE: usize = 4;
pub const DEVICES_PER_PAGE: usize = 3;
pub const MODAL_PER_PAGE: usize = 5;

pub const LIVE_POLL_INTERVAL_MS: u32 = 4_000;
pub const LIVE_POLL_ACTION: &str = "__live_poll__";

pub const DEFAULT_REDIRECT_URI: &str = "https://sampich.com/calico-spotify/callback/";

// Shared CanvasTap geometry constants (used by both state.rs and canvas.rs).
pub const PROGRESS_BAR_X: u16 = 64;
pub const PROGRESS_BAR_Y: u16 = 848;
pub const PROGRESS_BAR_W: u16 = 1136;
pub const PROGRESS_TAP_X0: u16 = 48;
pub const PROGRESS_TAP_X1: u16 = 1216;
pub const PROGRESS_TAP_Y0: u16 = 812;
pub const PROGRESS_TAP_Y1: u16 = 916;

pub const VOLUME_BAR_X: u16 = 268;
pub const VOLUME_BAR_Y: u16 = 1188;
pub const VOLUME_BAR_W: u16 = 652;
pub const VOLUME_TAP_X0: u16 = 248;
pub const VOLUME_TAP_X1: u16 = 940;
pub const VOLUME_TAP_Y0: u16 = 1148;
pub const VOLUME_TAP_Y1: u16 = 1232;

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero_u64(n: &u64) -> bool {
    *n == 0
}

fn is_zero_usize(n: &usize) -> bool {
    *n == 0
}

fn is_zero_u8(n: &u8) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Screen {
    #[default]
    NowPlaying,
    Lyrics,
    Library,
    Search,
    Queue,
    Devices,
    Setup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LibraryTab {
    #[default]
    Playlists,
    Liked,
    Albums,
    Podcasts,
    Top,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DrillKind {
    #[default]
    None,
    Playlist,
    Album,
    Show,
    Radio,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SearchFilter {
    #[default]
    Track,
    Album,
    Artist,
    Playlist,
    Show,
}

impl SearchFilter {
    pub fn api_type(self) -> &'static str {
        match self {
            Self::Track => "track",
            Self::Album => "album",
            Self::Artist => "artist",
            Self::Playlist => "playlist",
            Self::Show => "show",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Track => "Tracks",
            Self::Album => "Albums",
            Self::Artist => "Artists",
            Self::Playlist => "Playlists",
            Self::Show => "Shows",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TimeRange {
    ShortTerm,
    #[default]
    MediumTerm,
    LongTerm,
}

impl TimeRange {
    pub fn api_value(self) -> &'static str {
        match self {
            Self::ShortTerm => "short_term",
            Self::MediumTerm => "medium_term",
            Self::LongTerm => "long_term",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ShortTerm => "4 Weeks",
            Self::MediumTerm => "6 Months",
            Self::LongTerm => "All Time",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum QueueTab {
    #[default]
    UpNext,
    Recent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RepeatMode {
    #[default]
    Off,
    Context,
    Track,
}

impl RepeatMode {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Context,
            Self::Context => Self::Track,
            Self::Track => Self::Off,
        }
    }

    pub fn api_value(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Context => "context",
            Self::Track => "track",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::Context => "CTX",
            Self::Track => "1",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SleepTimer {
    #[default]
    Off,
    Min15,
    Min30,
    Min45,
    Min60,
    TrackEnd,
}

impl SleepTimer {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Min15,
            Self::Min15 => Self::Min30,
            Self::Min30 => Self::Min45,
            Self::Min45 => Self::Min60,
            Self::Min60 => Self::TrackEnd,
            Self::TrackEnd => Self::Off,
        }
    }

    pub fn duration_ms(self) -> Option<i64> {
        match self {
            Self::Min15 => Some(15 * 60_000),
            Self::Min30 => Some(30 * 60_000),
            Self::Min45 => Some(45 * 60_000),
            Self::Min60 => Some(60 * 60_000),
            Self::Off | Self::TrackEnd => None,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::Min15 => "15M",
            Self::Min30 => "30M",
            Self::Min45 => "45M",
            Self::Min60 => "60M",
            Self::TrackEnd => "END",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LyricSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl LyricSize {
    pub fn font_px(self) -> u8 {
        match self {
            Self::Small => 32,
            Self::Medium => 40,
            Self::Large => 48,
        }
    }

    pub fn row_h(self) -> u16 {
        match self {
            Self::Small => 112,
            Self::Medium => 148,
            Self::Large => 178,
        }
    }

    pub fn lines_per_page(self) -> usize {
        match self {
            Self::Small => 8,
            Self::Medium => 6,
            Self::Large => 5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum InputTarget {
    #[default]
    Search,
    CreatePlaylist,
    OAuthCode,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AudioFeatures {
    #[serde(default)]
    pub tempo: f32,
    #[serde(default)]
    pub key: i8,
    #[serde(default)]
    pub mode: i8,
    #[serde(default)]
    pub energy: f32,
    #[serde(default)]
    pub acousticness: f32,
}

impl AudioFeatures {
    pub fn key_label(&self) -> String {
        const KEYS: [&str; 12] = [
            "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
        ];
        if (0..12).contains(&self.key) {
            let suffix = if self.mode == 0 { "m" } else { "M" };
            format!("{}{suffix}", KEYS[self.key as usize])
        } else {
            "—".into()
        }
    }

    pub fn bpm_label(&self) -> String {
        if self.tempo > 1.0 {
            format!("{}", self.tempo.round() as u16)
        } else {
            "—".into()
        }
    }

    pub fn energy_pct(&self) -> String {
        if self.energy > 0.0 || self.tempo > 0.0 {
            format!("{}%", (self.energy.clamp(0.0, 1.0) * 100.0).round() as u8)
        } else {
            "—".into()
        }
    }

    pub fn acoustic_pct(&self) -> String {
        if self.acousticness > 0.0 || self.tempo > 0.0 {
            format!(
                "{}%",
                (self.acousticness.clamp(0.0, 1.0) * 100.0).round() as u8
            )
        } else {
            "—".into()
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UserProfile {
    pub id: String,
    pub display_name: String,
    pub product: String,
    pub country: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TrackInfo {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub uri: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub artists: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub album: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub year: String,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub explicit: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_episode: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub show_name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub artist_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub image_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub features: Option<AudioFeatures>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlaylistSummary {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub uri: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub owner: String,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub track_count: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub image_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AlbumSummary {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub uri: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub artist: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub year: String,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub track_count: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub image_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ArtistSummary {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub uri: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub genres: String,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub followers: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub image_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PodcastShow {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub uri: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub publisher: String,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub episode_count: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub image_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EpisodeSummary {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub uri: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub show_name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub release_date: String,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub resume_position_ms: u64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub fully_played: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub image_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConnectDevice {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device_type: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_active: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_restricted: bool,
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub volume_percent: u8,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QueueItem {
    pub track: TrackInfo,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RecentItem {
    pub track: TrackInfo,
    pub played_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReadingMood {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub query: String,
    pub tag: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SearchResults {
    #[serde(default)]
    pub tracks: Vec<TrackInfo>,
    #[serde(default)]
    pub albums: Vec<AlbumSummary>,
    #[serde(default)]
    pub artists: Vec<ArtistSummary>,
    #[serde(default)]
    pub playlists: Vec<PlaylistSummary>,
    #[serde(default)]
    pub shows: Vec<PodcastShow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppState {
    #[serde(default)]
    pub screen: Screen,
    #[serde(default)]
    pub demo_mode: bool,
    #[serde(default)]
    pub input_target: InputTarget,
    #[serde(default)]
    pub add_to_playlist_open: bool,
    #[serde(default)]
    pub add_to_playlist_page: usize,

    // Playback state
    #[serde(default)]
    pub is_playing: bool,
    #[serde(default)]
    pub current_track: Option<TrackInfo>,
    #[serde(default)]
    pub progress_ms: u64,
    #[serde(default)]
    pub progress_anchor_ms: i64,
    #[serde(default)]
    pub shuffle: bool,
    #[serde(default)]
    pub repeat: RepeatMode,
    #[serde(default)]
    pub volume_percent: u8,
    #[serde(default)]
    pub pre_mute_volume: u8,
    #[serde(default)]
    pub current_liked: bool,
    #[serde(default)]
    pub sleep_timer: SleepTimer,
    #[serde(default)]
    pub sleep_deadline_ms: i64,
    #[serde(default)]
    pub sleep_track_id: String,

    // Profile & diagnostics (never contains secrets!)
    #[serde(default)]
    pub profile: Option<UserProfile>,
    #[serde(default)]
    pub last_http_status: u16,
    #[serde(default)]
    pub status_message: String,
    #[serde(default)]
    pub last_error: String,
    #[serde(default)]
    pub setup_page: usize,

    // Phone QR & legacy sign-in handoff state
    #[serde(default)]
    pub phone_qr_open: bool,
    #[serde(default)]
    pub qr_handoff_open: bool,
    #[serde(default)]
    pub pkce: Option<PkceSession>,

    // Audio features cache
    #[serde(default)]
    pub features_cache: BTreeMap<String, AudioFeatures>,

    // Lyrics
    #[serde(default)]
    pub lyric_size: LyricSize,
    #[serde(default)]
    pub lyrics_page: usize,
    #[serde(default)]
    pub current_lyrics: Option<TrackLyrics>,

    // Library & drill-down
    #[serde(default)]
    pub library_tab: LibraryTab,
    #[serde(default)]
    pub library_page: usize,
    #[serde(default)]
    pub drill_kind: DrillKind,
    #[serde(default)]
    pub drill_id: String,
    #[serde(default)]
    pub drill_uri: String,
    #[serde(default)]
    pub drill_title: String,
    #[serde(default)]
    pub drill_tracks: Vec<TrackInfo>,
    #[serde(default)]
    pub drill_episodes: Vec<EpisodeSummary>,
    #[serde(default)]
    pub playlists: Vec<PlaylistSummary>,
    #[serde(default)]
    pub playlists_total: usize,
    #[serde(default)]
    pub playlists_offset: usize,
    #[serde(default)]
    pub liked_tracks: Vec<TrackInfo>,
    #[serde(default)]
    pub liked_total: usize,
    #[serde(default)]
    pub liked_offset: usize,
    #[serde(default)]
    pub albums: Vec<AlbumSummary>,
    #[serde(default)]
    pub shows: Vec<PodcastShow>,
    #[serde(default)]
    pub top_show_artists: bool,
    #[serde(default)]
    pub top_range: TimeRange,
    #[serde(default)]
    pub top_tracks: Vec<TrackInfo>,
    #[serde(default)]
    pub top_artists: Vec<ArtistSummary>,

    // Queue & history
    #[serde(default)]
    pub queue_tab: QueueTab,
    #[serde(default)]
    pub queue_page: usize,
    #[serde(default)]
    pub queue_items: Vec<QueueItem>,
    #[serde(default)]
    pub recent_items: Vec<RecentItem>,

    // Devices
    #[serde(default)]
    pub devices: Vec<ConnectDevice>,
    #[serde(default)]
    pub devices_page: usize,

    // Search
    #[serde(default)]
    pub search_query: String,
    #[serde(default)]
    pub search_filter: SearchFilter,
    #[serde(default)]
    pub search_page: usize,
    #[serde(default)]
    pub search_results: SearchResults,
    #[serde(default)]
    pub recent_searches: Vec<String>,
    #[serde(default)]
    pub show_moods: bool,

    // Runtime-only transient state (not saved inside state JSON)
    #[serde(skip)]
    pub token_cache: TokenCache,
    #[serde(skip)]
    pub lyrics_cache: LyricsCache,
    #[serde(skip)]
    pub last_manual_seek_ms: i64,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new_demo(0)
    }
}

impl AppState {
    pub fn new_signed_out() -> Self {
        Self {
            screen: Screen::Setup,
            demo_mode: false,
            input_target: InputTarget::Search,
            add_to_playlist_open: false,
            add_to_playlist_page: 0,
            is_playing: false,
            current_track: None,
            progress_ms: 0,
            progress_anchor_ms: 0,
            shuffle: false,
            repeat: RepeatMode::Off,
            volume_percent: 50,
            pre_mute_volume: 50,
            current_liked: false,
            sleep_timer: SleepTimer::Off,
            sleep_deadline_ms: 0,
            sleep_track_id: String::new(),
            profile: None,
            last_http_status: 0,
            status_message: String::new(),
            last_error: String::new(),
            setup_page: 0,
            phone_qr_open: false,
            qr_handoff_open: false,
            pkce: None,
            features_cache: BTreeMap::new(),
            lyric_size: LyricSize::Medium,
            lyrics_page: 0,
            current_lyrics: None,
            library_tab: LibraryTab::Playlists,
            library_page: 0,
            drill_kind: DrillKind::None,
            drill_id: String::new(),
            drill_uri: String::new(),
            drill_title: String::new(),
            drill_tracks: Vec::new(),
            drill_episodes: Vec::new(),
            playlists: Vec::new(),
            playlists_total: 0,
            playlists_offset: 0,
            liked_tracks: Vec::new(),
            liked_total: 0,
            liked_offset: 0,
            albums: Vec::new(),
            shows: Vec::new(),
            top_show_artists: false,
            top_range: TimeRange::MediumTerm,
            top_tracks: Vec::new(),
            top_artists: Vec::new(),
            queue_tab: QueueTab::UpNext,
            queue_page: 0,
            queue_items: Vec::new(),
            recent_items: Vec::new(),
            devices: Vec::new(),
            devices_page: 0,
            search_query: String::new(),
            search_filter: SearchFilter::Track,
            search_page: 0,
            search_results: SearchResults::default(),
            recent_searches: Vec::new(),
            show_moods: true,
            token_cache: TokenCache::default(),
            lyrics_cache: LyricsCache::default(),
            last_manual_seek_ms: 0,
        }
    }

    pub fn new_demo(now_ms: i64) -> Self {
        let (track, is_playing, progress_ms, shuffle, repeat, volume) = demo::demo_initial_playback();
        let lyrics = demo::demo_lyrics(&track.id, &track.name, &track.artists);
        let mut lyrics_cache = LyricsCache::default();
        lyrics_cache.insert(lyrics.clone());
        let mut st = Self {
            screen: Screen::NowPlaying,
            demo_mode: true,
            input_target: InputTarget::Search,
            add_to_playlist_open: false,
            add_to_playlist_page: 0,
            is_playing,
            current_track: Some(track.clone()),
            progress_ms,
            progress_anchor_ms: now_ms,
            shuffle,
            repeat,
            volume_percent: volume,
            pre_mute_volume: volume,
            current_liked: true,
            sleep_timer: SleepTimer::Off,
            sleep_deadline_ms: 0,
            sleep_track_id: String::new(),
            profile: Some(demo::demo_profile()),
            last_http_status: 0,
            status_message: "Demo Preview — sign in under Account to control your Spotify.".into(),
            last_error: String::new(),
            setup_page: 0,
            phone_qr_open: false,
            qr_handoff_open: false,
            pkce: None,
            features_cache: BTreeMap::new(),
            lyric_size: LyricSize::Medium,
            lyrics_page: 0,
            current_lyrics: Some(lyrics),
            library_tab: LibraryTab::Playlists,
            library_page: 0,
            drill_kind: DrillKind::None,
            drill_id: String::new(),
            drill_uri: String::new(),
            drill_title: String::new(),
            drill_tracks: Vec::new(),
            drill_episodes: Vec::new(),
            playlists: demo::demo_playlists(),
            playlists_total: 4,
            playlists_offset: 0,
            liked_tracks: demo::demo_tracks().into_iter().take(5).collect(),
            liked_total: 5,
            liked_offset: 0,
            albums: demo::demo_albums(),
            shows: demo::demo_shows(),
            top_show_artists: false,
            top_range: TimeRange::MediumTerm,
            top_tracks: demo::demo_tracks().into_iter().take(6).collect(),
            top_artists: demo::demo_top_artists(),
            queue_tab: QueueTab::UpNext,
            queue_page: 0,
            queue_items: demo::demo_queue(),
            recent_items: demo::demo_recent(),
            devices: demo::demo_devices(),
            devices_page: 0,
            search_query: String::new(),
            search_filter: SearchFilter::Track,
            search_page: 0,
            search_results: SearchResults::default(),
            recent_searches: vec![
                "classical piano".into(),
                "midnight jazz".into(),
                "lofi focus".into(),
            ],
            show_moods: true,
            token_cache: TokenCache::default(),
            lyrics_cache,
            last_manual_seek_ms: 0,
        };
        if let Some(f) = track.features {
            st.features_cache.insert(track.id, f);
        }
        st
    }

    pub fn load(now_ms: i64, cfg: &ApiConfig) -> Self {
        let saved_raw = crate::kv_get(KV_STATE_KEY);
        let had_saved_state = saved_raw.is_some();
        let mut st = saved_raw
            .and_then(|s| serde_json::from_str::<AppState>(&s).ok())
            .unwrap_or_else(Self::new_signed_out);
        let _ = now_ms;

        st.token_cache = crate::kv_get(KV_TOKEN_KEY)
            .and_then(|s| serde_json::from_str::<TokenCache>(&s).ok())
            .unwrap_or_default();
        st.lyrics_cache = crate::kv_get(KV_LYRICS_KEY)
            .and_then(|s| serde_json::from_str::<LyricsCache>(&s).ok())
            .unwrap_or_default();

        let has_auth = cfg.has_credentials()
            || !st.token_cache.access_token.is_empty()
            || !st.token_cache.refresh_token.is_empty();
        if !has_auth {
            let legacy_auto_demo = st.demo_mode
                && (st.status_message.starts_with("Demo Preview")
                    || st.status_message.starts_with("Demo Studio ready"));
            if legacy_auto_demo {
                let token_cache = st.token_cache;
                let lyrics_cache = st.lyrics_cache;
                st = Self::new_signed_out();
                st.token_cache = token_cache;
                st.lyrics_cache = lyrics_cache;
            } else if !st.demo_mode {
                st.screen = Screen::Setup;
            }
        } else if !had_saved_state {
            st.screen = Screen::NowPlaying;
        } else if st.demo_mode
            && st.profile.as_ref().is_some_and(|p| p.id == "demo_reader")
            && (st.status_message.starts_with("Demo Preview")
                || st.status_message.starts_with("Demo Studio ready")
                || st.status_message.starts_with("Sample preview"))
        {
            st.clear_catalog_state();
            st.demo_mode = false;
            st.screen = Screen::NowPlaying;
            st.status_message = "Account found — connecting to Spotify.".into();
        }
        st
    }

    fn clear_catalog_state(&mut self) {
        self.is_playing = false;
        self.current_track = None;
        self.progress_ms = 0;
        self.progress_anchor_ms = 0;
        self.current_liked = false;
        self.sleep_timer = SleepTimer::Off;
        self.sleep_deadline_ms = 0;
        self.sleep_track_id.clear();
        self.profile = None;
        self.current_lyrics = None;
        self.lyrics_page = 0;
        self.add_to_playlist_open = false;
        self.add_to_playlist_page = 0;
        self.drill_kind = DrillKind::None;
        self.drill_id.clear();
        self.drill_uri.clear();
        self.drill_title.clear();
        self.drill_tracks.clear();
        self.drill_episodes.clear();
        self.playlists.clear();
        self.playlists_total = 0;
        self.playlists_offset = 0;
        self.liked_tracks.clear();
        self.liked_total = 0;
        self.liked_offset = 0;
        self.albums.clear();
        self.shows.clear();
        self.top_tracks.clear();
        self.top_artists.clear();
        self.queue_items.clear();
        self.recent_items.clear();
        self.devices.clear();
        self.search_results = SearchResults::default();
        self.search_query.clear();
        self.show_moods = true;
        self.library_page = 0;
        self.queue_page = 0;
        self.devices_page = 0;
        self.search_page = 0;
        self.setup_page = 0;
    }

    pub fn save_state(&mut self) {
        self.enforce_state_bounds();
        if let Ok(json) = serde_json::to_string(self) {
            if json.len() <= MAX_STATE_JSON_BYTES {
                crate::kv_set(KV_STATE_KEY, &json);
            }
        }
    }

    pub fn save_token_cache(&self) {
        if self.token_cache.is_empty() {
            crate::kv_set(KV_TOKEN_KEY, "");
        } else if let Ok(json) = serde_json::to_string(&self.token_cache) {
            crate::kv_set(KV_TOKEN_KEY, &json);
        }
    }

    pub fn save_lyrics_cache(&self) {
        if self.lyrics_cache.entries.is_empty() {
            crate::kv_set(KV_LYRICS_KEY, "");
        } else if let Ok(json) = serde_json::to_string(&self.lyrics_cache) {
            if json.len() <= 240 * 1024 {
                crate::kv_set(KV_LYRICS_KEY, &json);
            }
        }
    }

    fn enforce_state_bounds(&mut self) {
        fn clamp_chars(s: &mut String, max_chars: usize) {
            if s.chars().count() > max_chars {
                *s = s.chars().take(max_chars).collect();
            }
        }
        self.recent_searches.truncate(MAX_RECENT_SEARCHES);
        while self.features_cache.len() > MAX_AUDIO_FEAT_CACHE {
            if let Some(k) = self.features_cache.keys().next().cloned() {
                self.features_cache.remove(&k);
            } else {
                break;
            }
        }
        self.playlists.truncate(30);
        for pl in &mut self.playlists {
            clamp_chars(&mut pl.name, 96);
            clamp_chars(&mut pl.description, 160);
        }
        self.liked_tracks.truncate(30);
        self.albums.truncate(30);
        self.shows.truncate(30);
        self.top_tracks.truncate(30);
        self.top_artists.truncate(30);
        self.devices.truncate(20);
        self.queue_items.truncate(40);
        self.recent_items.truncate(30);
        self.drill_tracks.truncate(40);
        self.drill_episodes.truncate(30);
        self.search_results.tracks.truncate(15);
        self.search_results.albums.truncate(15);
        self.search_results.artists.truncate(15);
        self.search_results.playlists.truncate(15);
        self.search_results.shows.truncate(15);
        for pl in &mut self.search_results.playlists {
            clamp_chars(&mut pl.description, 160);
        }
        clamp_chars(&mut self.status_message, 200);
        clamp_chars(&mut self.last_error, 200);
    }

    pub fn has_live_auth(&self, cfg: &ApiConfig) -> bool {
        cfg.has_credentials()
            || !self.token_cache.access_token.is_empty()
            || !self.token_cache.refresh_token.is_empty()
    }

    pub fn is_live(&self, cfg: &ApiConfig) -> bool {
        !self.demo_mode && self.has_live_auth(cfg)
    }

    pub fn connection_mode_label(&self, cfg: &ApiConfig) -> &'static str {
        if self.demo_mode {
            "DEMO"
        } else if !self.has_live_auth(cfg) {
            "SIGNED OUT"
        } else if cfg.is_bridge() {
            "BRIDGE"
        } else {
            "LIVE"
        }
    }

    pub fn active_device(&self) -> Option<&ConnectDevice> {
        self.devices
            .iter()
            .find(|d| d.is_active)
            .or_else(|| self.devices.first())
    }

    pub fn estimated_progress_ms(&self, now_ms: i64) -> u64 {
        let dur = self
            .current_track
            .as_ref()
            .map(|t| t.duration_ms)
            .unwrap_or(0);
        let raw = if self.is_playing && self.progress_anchor_ms > 0 && now_ms > self.progress_anchor_ms {
            let elapsed = (now_ms - self.progress_anchor_ms) as u64;
            // Cap drift to 5 minutes between syncs so idle wakes don't overshoot wildly.
            self.progress_ms.saturating_add(elapsed.min(300_000))
        } else {
            self.progress_ms
        };
        if dur > 0 {
            raw.min(dur)
        } else {
            raw
        }
    }

    pub fn live_poll_interval_ms(&self, cfg: &ApiConfig) -> Option<u32> {
        if self.is_live(cfg)
            && !self.add_to_playlist_open
            && !self.phone_qr_open
            && !self.qr_handoff_open
            && matches!(
                self.screen,
                Screen::NowPlaying | Screen::Lyrics | Screen::Queue | Screen::Devices
            )
        {
            Some(LIVE_POLL_INTERVAL_MS)
        } else {
            None
        }
    }

    pub fn display_progress_ms(&self, now_ms: i64) -> u64 {
        let dur = self
            .current_track
            .as_ref()
            .map(|t| t.duration_ms)
            .unwrap_or(0);
        let raw = self.estimated_progress_ms(now_ms);
        let not_recently_seeked =
            self.last_manual_seek_ms == 0 || now_ms.saturating_sub(self.last_manual_seek_ms) > 5_000;
        let displayed = if self.is_playing && self.screen == Screen::NowPlaying && not_recently_seeked {
            (raw / 15_000) * 15_000
        } else {
            raw
        };
        if dur > 0 {
            displayed.min(dur)
        } else {
            displayed
        }
    }

    pub fn set_progress(&mut self, pos_ms: u64, now_ms: i64) {
        let dur = self
            .current_track
            .as_ref()
            .map(|t| t.duration_ms)
            .unwrap_or(u64::MAX);
        self.progress_ms = pos_ms.min(dur);
        self.progress_anchor_ms = now_ms;
    }

    pub fn set_error(&mut self, msg: String, cfg: &ApiConfig) {
        let secs = [
            cfg.access_token_secret.as_str(),
            cfg.refresh_token_secret.as_str(),
            cfg.client_secret.as_str(),
            self.token_cache.access_token.as_str(),
            self.token_cache.refresh_token.as_str(),
        ];
        self.last_error = redact_text(&msg, &secs);
    }

    pub fn clear_error(&mut self) {
        self.last_error.clear();
    }

    pub fn set_status(&mut self, msg: impl Into<String>, cfg: &ApiConfig) {
        let raw = msg.into();
        let secs = [
            cfg.access_token_secret.as_str(),
            cfg.refresh_token_secret.as_str(),
            cfg.client_secret.as_str(),
            self.token_cache.access_token.as_str(),
            self.token_cache.refresh_token.as_str(),
        ];
        self.status_message = redact_text(&raw, &secs);
    }

    pub fn sleep_remaining_label(&self, now_ms: i64) -> String {
        match self.sleep_timer {
            SleepTimer::Off => "OFF".into(),
            SleepTimer::TrackEnd => "END".into(),
            _ => {
                if self.sleep_deadline_ms <= 0 {
                    self.sleep_timer.short_label().into()
                } else {
                    let raw_rem = self.sleep_deadline_ms.saturating_sub(now_ms);
                    let rem = match self.sleep_timer.duration_ms() {
                        Some(max_d) => raw_rem.min(max_d),
                        None => raw_rem,
                    };
                    if rem <= 0 {
                        "00:00".into()
                    } else {
                        let mins = rem / 60_000;
                        let secs = (rem % 60_000) / 1_000;
                        format!("{mins}:{secs:02}")
                    }
                }
            }
        }
    }

    pub fn seed_demo_if_empty(&mut self) {
        if self.playlists.is_empty() {
            self.playlists = demo::demo_playlists();
        }
        if self.albums.is_empty() {
            self.albums = demo::demo_albums();
        }
        if self.shows.is_empty() {
            self.shows = demo::demo_shows();
        }
        if self.devices.is_empty() {
            self.devices = demo::demo_devices();
        }
        if self.queue_items.is_empty() {
            self.queue_items = demo::demo_queue();
        }
        if self.recent_items.is_empty() {
            self.recent_items = demo::demo_recent();
        }
        if self.top_tracks.is_empty() {
            self.top_tracks = demo::demo_tracks().into_iter().take(6).collect();
        }
        if self.top_artists.is_empty() {
            self.top_artists = demo::demo_top_artists();
        }
        if self.current_track.is_none() {
            let (t, playing, prog, shuf, rep, vol) = demo::demo_initial_playback();
            self.current_lyrics = Some(demo::demo_lyrics(&t.id, &t.name, &t.artists));
            self.current_track = Some(t);
            self.is_playing = playing;
            self.progress_ms = prog;
            self.shuffle = shuf;
            self.repeat = rep;
            self.volume_percent = vol;
        }
        if self.profile.is_none() {
            self.profile = Some(demo::demo_profile());
        }
    }

    // ---------------- Sleep Timer Enforcement ----------------

    pub fn check_sleep_timer(&mut self, cfg: &ApiConfig, now_ms: i64) -> bool {
        if !self.is_playing || self.sleep_timer == SleepTimer::Off {
            return false;
        }
        let expired = match self.sleep_timer {
            SleepTimer::Off => false,
            SleepTimer::TrackEnd => {
                let cur_id = self
                    .current_track
                    .as_ref()
                    .map(|t| t.id.as_str())
                    .unwrap_or("");
                let changed = !self.sleep_track_id.is_empty() && !cur_id.is_empty() && cur_id != self.sleep_track_id;
                let finished = self.current_track.as_ref().is_some_and(|t| {
                    t.duration_ms > 0 && self.estimated_progress_ms(now_ms) >= t.duration_ms
                });
                changed || finished
            }
            _ => self.sleep_deadline_ms > 0 && now_ms >= self.sleep_deadline_ms,
        };
        if expired {
            self.sleep_timer = SleepTimer::Off;
            self.sleep_deadline_ms = 0;
            self.sleep_track_id.clear();
            if self.is_live(cfg) {
                let mut client = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
                let res = client.pause();
                self.last_http_status = client.last_status;
                if client.cache_dirty {
                    self.save_token_cache();
                }
                if let Err(e) = res {
                    self.set_error(format!("Sleep timer pause failed: {e}"), cfg);
                    return true;
                }
            }
            self.is_playing = false;
            self.set_status("Sleep timer ended — playback paused.", cfg);
            return true;
        }
        false
    }

    // ---------------- Event Handlers ----------------

    pub fn handle_init(&mut self, cfg: &ApiConfig, now_ms: i64) {
        self.clear_error();
        let _ = self.check_sleep_timer(cfg, now_ms);
        if self.is_live(cfg) {
            self.phone_qr_open = false;
            self.qr_handoff_open = false;
            if self.screen == Screen::Setup {
                self.screen = Screen::NowPlaying;
            }
            self.sync_live_dashboard(cfg, now_ms);
            if self.last_error.is_empty() {
                let player_status = self.last_http_status;
                self.sync_queue_and_devices_best_effort(cfg, now_ms, player_status == 204);
                self.last_http_status = player_status;
            }
        } else if self.demo_mode {
            self.seed_demo_if_empty();
            self.ensure_demo_lyrics();
        } else {
            self.screen = Screen::Setup;
        }
        self.sync_input_target();
        self.save_state();
    }

    pub fn handle_config_changed(&mut self, cfg: &ApiConfig, now_ms: i64) {
        self.clear_error();
        // Clear any pending PKCE verifier/QR session if OAuth client_id or redirect_uri changed.
        let cur_redirect = if cfg.redirect_uri.trim().is_empty() {
            DEFAULT_REDIRECT_URI
        } else {
            cfg.redirect_uri.trim()
        };
        if let Some(ref pkce) = self.pkce {
            let enc_cid = format!("client_id={}", crate::auth::percent_encode(cfg.client_id.trim()));
            let cid_matches = pkce
                .authorize_url
                .split('&')
                .any(|p| p == enc_cid || p.ends_with(&format!("?{enc_cid}")));
            if pkce.redirect_uri != cur_redirect || !cid_matches {
                self.pkce = None;
                self.qr_handoff_open = false;
            }
        }
        // If access_token or refresh_token is now present (e.g. after /spotify-signin handshake
        // or Config edit), clear stale PKCE, exit Demo Mode, and sync live immediately.
        let has_secret_token = !cfg.access_token_secret.trim().is_empty()
            || !cfg.refresh_token_secret.trim().is_empty();
        if has_secret_token {
            let was_demo = self.demo_mode || self.profile.as_ref().is_some_and(|p| p.id == "demo_reader");
            self.pkce = None;
            self.qr_handoff_open = false;
            self.phone_qr_open = false;
            self.demo_mode = false;
            if was_demo {
                self.clear_catalog_state();
            }
            self.screen = Screen::NowPlaying;
            let fp = TokenCache::fingerprint(
                cfg.client_id.trim(),
                cfg.access_token_secret.trim(),
                cfg.refresh_token_secret.trim(),
            );
            if self.token_cache.config_fingerprint != fp {
                self.token_cache.clear();
                self.token_cache.config_fingerprint = fp;
                self.save_token_cache();
            }
            self.sync_live_dashboard(cfg, now_ms);
            let player_status = self.last_http_status;
            if self.last_error.is_empty() {
                self.sync_queue_and_devices_best_effort(cfg, now_ms, player_status == 204);
                self.last_http_status = player_status;
                if player_status == 204 {
                    self.set_status("Connected to Spotify! No active playback device yet.", cfg);
                } else {
                    self.set_status("Connected to Spotify!", cfg);
                }
            }
        } else {
            // If secrets were cleared while token_cache belonged to old secrets, wipe stale cache.
            // Preserve in-plugin PKCE tokens whose fingerprint matches empty secrets.
            let empty_fp = TokenCache::fingerprint(cfg.client_id.trim(), "", "");
            if !self.token_cache.config_fingerprint.is_empty()
                && self.token_cache.config_fingerprint != empty_fp
            {
                self.token_cache.clear();
                self.save_token_cache();
            }
            if self.token_cache.access_token.is_empty() && self.token_cache.refresh_token.is_empty() {
                let was_live = self.profile.as_ref().is_some_and(|p| p.id != "demo_reader")
                    || !self.token_cache.config_fingerprint.is_empty();
                if !self.token_cache.config_fingerprint.is_empty() {
                    self.token_cache.clear();
                    self.save_token_cache();
                }
                self.phone_qr_open = false;
                if was_live {
                    self.clear_catalog_state();
                    self.demo_mode = false;
                    self.screen = Screen::Setup;
                    self.set_status("Signed out.", cfg);
                } else if !self.demo_mode {
                    self.screen = Screen::Setup;
                }
            }
        }
        self.sync_input_target();
        self.save_state();
    }

    pub fn handle_action(&mut self, action_id: &str, cfg: &ApiConfig, now_ms: i64) {
        if action_id == LIVE_POLL_ACTION {
            self.handle_live_poll(cfg, now_ms);
            return;
        }
        self.clear_error();
        let _ = self.check_sleep_timer(cfg, now_ms);

        // Close add-to-playlist picker on cancel or navigation
        if action_id == "modal:close" {
            self.add_to_playlist_open = false;
            self.add_to_playlist_page = 0;
            self.save_state();
            return;
        }
        if action_id == "modal:prev" {
            let next = self.add_to_playlist_page.saturating_sub(1);
            if next != self.add_to_playlist_page {
                self.add_to_playlist_page = next;
                self.save_state();
            }
            return;
        }
        if action_id == "modal:next" {
            let total = self.add_to_playlist_total_pages();
            if self.add_to_playlist_page + 1 < total {
                self.add_to_playlist_page += 1;
                self.save_state();
            }
            return;
        }
        if action_id == "open:add_to_playlist" {
            if self.current_track.is_none() {
                self.set_status("No track is currently playing.", cfg);
            } else if self.current_track.as_ref().is_some_and(|t| t.is_episode) {
                self.set_status("Podcast episodes cannot be added to music playlists.", cfg);
            } else {
                if self.playlists.is_empty() && self.is_live(cfg) {
                    self.fetch_playlists(cfg, now_ms);
                }
                self.add_to_playlist_page = 0;
                self.add_to_playlist_open = true;
            }
            self.save_state();
            return;
        }

        if let Some(target) = action_id.strip_prefix("nav:") {
            self.status_message.clear();
            self.add_to_playlist_open = false;
            self.qr_handoff_open = false;
            self.phone_qr_open = false;
            match target {
                "now_playing" => {
                    self.screen = Screen::NowPlaying;
                }
                "lyrics" => {
                    self.screen = Screen::Lyrics;
                    self.load_current_lyrics(cfg, now_ms, false);
                }
                "library" => {
                    self.screen = Screen::Library;
                    self.drill_kind = DrillKind::None;
                    self.library_page = 0;
                    self.load_active_library_tab(cfg, now_ms);
                }
                "search" => {
                    self.screen = Screen::Search;
                    if self.search_query.is_empty() {
                        self.show_moods = true;
                    }
                }
                "queue" => {
                    self.screen = Screen::Queue;
                    self.queue_page = 0;
                    self.load_active_queue_tab(cfg, now_ms);
                }
                "devices" => {
                    self.screen = Screen::Devices;
                    self.devices_page = 0;
                    self.fetch_devices(cfg, now_ms);
                }
                "setup" => {
                    self.screen = Screen::Setup;
                    self.setup_page = 0;
                }
                _ => {}
            }
            self.sync_input_target();
            self.save_state();
            return;
        }

        if action_id == "sync_now" {
            if self.is_live(cfg) {
                match self.screen {
                    Screen::Devices => self.fetch_devices(cfg, now_ms),
                    Screen::Queue => self.load_active_queue_tab(cfg, now_ms),
                    Screen::Library => self.load_active_library_tab(cfg, now_ms),
                    Screen::Lyrics => self.load_current_lyrics(cfg, now_ms, true),
                    _ => {
                        self.sync_live_dashboard(cfg, now_ms);
                        if self.last_error.is_empty() {
                            let player_status = self.last_http_status;
                            self.sync_queue_and_devices_best_effort(cfg, now_ms, player_status == 204);
                            self.last_http_status = player_status;
                        }
                    }
                }
            } else if self.demo_mode {
                self.set_status("Sample preview — open Account to sign in.", cfg);
            } else {
                self.set_status("Not signed in yet — tap Sign in with Phone (QR).", cfg);
            }
            self.save_state();
            return;
        }

        // Playback controls
        if let Some(ctl) = action_id.strip_prefix("ctl:") {
            self.handle_control(ctl, cfg, now_ms);
            self.save_state();
            return;
        }

        // Lyrics actions
        if let Some(sub) = action_id.strip_prefix("lyrics:") {
            if let Some(sz) = sub.strip_prefix("size:") {
                self.lyric_size = match sz {
                    "s" => LyricSize::Small,
                    "l" => LyricSize::Large,
                    _ => LyricSize::Medium,
                };
                self.auto_page_lyrics(now_ms);
            } else if let Some(ms_str) = sub.strip_prefix("seek:") {
                if let Ok(ms) = ms_str.parse::<u64>() {
                    self.seek_to(ms, cfg, now_ms);
                }
            } else if sub == "refresh" {
                self.load_current_lyrics(cfg, now_ms, true);
            } else if sub == "prev" {
                let next = self.lyrics_page.saturating_sub(1);
                if next != self.lyrics_page {
                    self.lyrics_page = next;
                } else {
                    return;
                }
            } else if sub == "next" {
                let total = self.lyrics_total_pages();
                if self.lyrics_page + 1 < total {
                    self.lyrics_page += 1;
                } else {
                    return;
                }
            } else if sub == "follow" {
                self.auto_page_lyrics(now_ms);
            }
            self.save_state();
            return;
        }

        // Library tabs & drill-down
        if let Some(sub) = action_id.strip_prefix("lib:") {
            if let Some(tab) = sub.strip_prefix("tab:") {
                self.drill_kind = DrillKind::None;
                self.library_page = 0;
                self.library_tab = match tab {
                    "playlists" => LibraryTab::Playlists,
                    "liked" => LibraryTab::Liked,
                    "albums" => LibraryTab::Albums,
                    "podcasts" => LibraryTab::Podcasts,
                    "top" => LibraryTab::Top,
                    _ => LibraryTab::Playlists,
                };
                self.load_active_library_tab(cfg, now_ms);
            } else if sub == "back" {
                self.drill_kind = DrillKind::None;
                self.library_page = 0;
            } else if sub == "prev" {
                let next = self.library_page.saturating_sub(1);
                if next != self.library_page {
                    self.library_page = next;
                    self.ensure_library_window(cfg, now_ms);
                } else {
                    return;
                }
            } else if sub == "next" {
                let total_pages = self.current_library_total_pages();
                if self.library_page + 1 < total_pages {
                    self.library_page += 1;
                    self.ensure_library_window(cfg, now_ms);
                } else {
                    return;
                }
            } else if sub == "top_tracks" {
                self.top_show_artists = false;
                self.library_page = 0;
                self.fetch_top(cfg, now_ms);
            } else if sub == "top_artists" {
                self.top_show_artists = true;
                self.library_page = 0;
                self.fetch_top(cfg, now_ms);
            } else if let Some(r) = sub.strip_prefix("range:") {
                self.top_range = match r {
                    "short" => TimeRange::ShortTerm,
                    "long" => TimeRange::LongTerm,
                    _ => TimeRange::MediumTerm,
                };
                self.library_page = 0;
                self.fetch_top(cfg, now_ms);
            } else if sub == "play_drill_all" {
                if !self.drill_uri.is_empty() && matches!(self.drill_kind, DrillKind::Playlist | DrillKind::Album) {
                    self.play_context_uri(&self.drill_uri.clone(), None, &self.drill_title.clone(), cfg, now_ms);
                } else if let Some(first) = self.drill_tracks.first().cloned() {
                    let uris: Vec<String> = self.drill_tracks.iter().map(|t| t.uri.clone()).collect();
                    self.play_track_list(first, uris, cfg, now_ms);
                }
            }
            self.sync_input_target();
            self.save_state();
            return;
        }

        // Playlist actions
        if let Some(sub) = action_id.strip_prefix("pl:") {
            if let Some(idx_s) = sub.strip_prefix("open:") {
                if let Ok(idx) = idx_s.parse::<usize>() {
                    if let Some(pl) = self.playlists.get(idx).cloned() {
                        self.open_playlist(pl, cfg, now_ms);
                    }
                }
            } else if let Some(idx_s) = sub.strip_prefix("play:") {
                if let Ok(idx) = idx_s.parse::<usize>() {
                    if let Some(pl) = self.playlists.get(idx).cloned() {
                        self.play_context_uri(&pl.uri, Some(0), &pl.name, cfg, now_ms);
                    }
                }
            } else if let Some(idx_s) = sub.strip_prefix("add_cur:") {
                if let Ok(idx) = idx_s.parse::<usize>() {
                    if let (Some(pl), Some(cur)) = (self.playlists.get(idx).cloned(), self.current_track.clone()) {
                        self.add_current_to_playlist(&pl, &cur, cfg, now_ms);
                        self.add_to_playlist_open = false;
                    }
                }
            }
            self.save_state();
            return;
        }

        // Album / Show / Episode / Track actions
        if let Some(idx_s) = action_id.strip_prefix("alb:open:") {
            if let Ok(idx) = idx_s.parse::<usize>() {
                if let Some(alb) = self.albums.get(idx).cloned() {
                    self.open_album(alb, cfg, now_ms);
                }
            }
            self.save_state();
            return;
        }
        if let Some(idx_s) = action_id.strip_prefix("alb:play:") {
            if let Ok(idx) = idx_s.parse::<usize>() {
                if let Some(alb) = self.albums.get(idx).cloned() {
                    self.play_context_uri(&alb.uri, Some(0), &alb.name, cfg, now_ms);
                }
            }
            self.save_state();
            return;
        }
        if let Some(idx_s) = action_id.strip_prefix("show:open:") {
            if let Ok(idx) = idx_s.parse::<usize>() {
                if let Some(show) = self.shows.get(idx).cloned() {
                    self.open_show(show, cfg, now_ms);
                }
            }
            self.save_state();
            return;
        }
        if let Some(idx_s) = action_id.strip_prefix("ep:play:") {
            if let Ok(idx) = idx_s.parse::<usize>() {
                if let Some(ep) = self.drill_episodes.get(idx).cloned() {
                    let tr = TrackInfo {
                        id: ep.id,
                        uri: ep.uri.clone(),
                        name: ep.name,
                        artists: ep.show_name.clone(),
                        album: ep.show_name.clone(),
                        year: ep.release_date.get(..4).unwrap_or("").to_string(),
                        duration_ms: ep.duration_ms,
                        explicit: false,
                        is_episode: true,
                        show_name: ep.show_name,
                        artist_id: String::new(),
                        image_url: ep.image_url,
                        features: None,
                    };
                    let start_pos = if ep.fully_played { 0 } else { ep.resume_position_ms };
                    self.play_single_track(tr, Some(start_pos), cfg, now_ms);
                }
            }
            self.save_state();
            return;
        }
        if let Some(idx_s) = action_id.strip_prefix("drill:play:") {
            if let Ok(idx) = idx_s.parse::<usize>() {
                if let Some(tr) = self.drill_tracks.get(idx).cloned() {
                    if matches!(self.drill_kind, DrillKind::Playlist | DrillKind::Album) && !self.drill_uri.is_empty() {
                        self.play_context_uri(&self.drill_uri.clone(), Some(idx), &tr.name, cfg, now_ms);
                        if !self.is_live(cfg) {
                            self.current_track = Some(tr.clone());
                            self.set_progress(0, now_ms);
                            self.is_playing = true;
                            self.ensure_demo_lyrics();
                        }
                    } else {
                        self.play_single_track(tr, None, cfg, now_ms);
                    }
                }
            }
            self.save_state();
            return;
        }
        if let Some(idx_s) = action_id.strip_prefix("drill:q:") {
            if let Ok(idx) = idx_s.parse::<usize>() {
                if let Some(tr) = self.drill_tracks.get(idx).cloned() {
                    self.enqueue_track(tr, cfg, now_ms);
                }
            }
            self.save_state();
            return;
        }
        if let Some(idx_s) = action_id.strip_prefix("liked:play:") {
            if let Ok(idx) = idx_s.parse::<usize>() {
                if let Some(tr) = self.liked_tracks.get(idx).cloned() {
                    self.play_single_track(tr, None, cfg, now_ms);
                }
            }
            self.save_state();
            return;
        }
        if let Some(idx_s) = action_id.strip_prefix("liked:unlike:") {
            if let Ok(idx) = idx_s.parse::<usize>() {
                if let Some(tr) = self.liked_tracks.get(idx).cloned() {
                    self.unlike_track_by_id(&tr.id, &tr.name, cfg, now_ms);
                }
            }
            self.save_state();
            return;
        }
        if let Some(idx_s) = action_id.strip_prefix("top_tr:play:") {
            if let Ok(idx) = idx_s.parse::<usize>() {
                if let Some(tr) = self.top_tracks.get(idx).cloned() {
                    self.play_single_track(tr, None, cfg, now_ms);
                }
            }
            self.save_state();
            return;
        }
        if let Some(idx_s) = action_id.strip_prefix("top_tr:radio:") {
            if let Ok(idx) = idx_s.parse::<usize>() {
                if let Some(tr) = self.top_tracks.get(idx).cloned() {
                    let artist_id = (!tr.artist_id.is_empty()).then_some(tr.artist_id.as_str());
                    let fallback_q = first_artist_name(&tr.artists);
                    self.start_radio(
                        Some(&tr.id),
                        None,
                        artist_id,
                        Some(fallback_q),
                        &tr.name,
                        cfg,
                        now_ms,
                    );
                }
            }
            self.save_state();
            return;
        }
        if let Some(idx_s) = action_id.strip_prefix("top_art:radio:") {
            if let Ok(idx) = idx_s.parse::<usize>() {
                if let Some(art) = self.top_artists.get(idx).cloned() {
                    self.start_radio(
                        None,
                        Some(&art.id),
                        Some(&art.id),
                        Some(&art.name),
                        &art.name,
                        cfg,
                        now_ms,
                    );
                }
            }
            self.save_state();
            return;
        }
        if action_id == "radio:current" {
            if let Some(cur) = self.current_track.clone() {
                if !cur.is_episode {
                    let artist_id = (!cur.artist_id.is_empty()).then_some(cur.artist_id.as_str());
                    let fallback_q = first_artist_name(&cur.artists);
                    self.start_radio(
                        Some(&cur.id),
                        None,
                        artist_id,
                        Some(fallback_q),
                        &cur.name,
                        cfg,
                        now_ms,
                    );
                }
            }
            self.save_state();
            return;
        }

        // Queue & Recently Played
        if let Some(sub) = action_id.strip_prefix("q:") {
            match sub {
                "tab:up_next" => {
                    self.queue_tab = QueueTab::UpNext;
                    self.queue_page = 0;
                    self.load_active_queue_tab(cfg, now_ms);
                }
                "tab:recent" => {
                    self.queue_tab = QueueTab::Recent;
                    self.queue_page = 0;
                    self.load_active_queue_tab(cfg, now_ms);
                }
                "prev" => {
                    let next = self.queue_page.saturating_sub(1);
                    if next != self.queue_page {
                        self.queue_page = next;
                    } else {
                        return;
                    }
                }
                "next" => {
                    let total_pages = self.queue_total_pages();
                    if self.queue_page + 1 < total_pages {
                        self.queue_page += 1;
                    } else {
                        return;
                    }
                }
                "refresh" => self.load_active_queue_tab(cfg, now_ms),
                _ => {
                    if let Some(i_s) = sub.strip_prefix("play:") {
                        if let Ok(i) = i_s.parse::<usize>() {
                            if let Some(item) = self.queue_items.get(i).cloned() {
                                self.play_single_track(item.track, None, cfg, now_ms);
                            }
                        }
                    } else if let Some(i_s) = sub.strip_prefix("rec_play:") {
                        if let Ok(i) = i_s.parse::<usize>() {
                            if let Some(item) = self.recent_items.get(i).cloned() {
                                self.play_single_track(item.track, None, cfg, now_ms);
                            }
                        }
                    } else if let Some(i_s) = sub.strip_prefix("rec_q:") {
                        if let Ok(i) = i_s.parse::<usize>() {
                            if let Some(item) = self.recent_items.get(i).cloned() {
                                self.enqueue_track(item.track, cfg, now_ms);
                            }
                        }
                    }
                }
            }
            self.save_state();
            return;
        }

        // Devices
        if let Some(sub) = action_id.strip_prefix("dev:") {
            if sub == "refresh" {
                self.fetch_devices(cfg, now_ms);
            } else if sub == "prev" {
                let next = self.devices_page.saturating_sub(1);
                if next != self.devices_page {
                    self.devices_page = next;
                } else {
                    return;
                }
            } else if sub == "next" {
                let total_pages = self.devices_total_pages();
                if self.devices_page + 1 < total_pages {
                    self.devices_page += 1;
                } else {
                    return;
                }
            } else if let Some(i_s) = sub.strip_prefix("transfer:") {
                if let Ok(i) = i_s.parse::<usize>() {
                    if let Some(dev) = self.devices.get(i).cloned() {
                        self.transfer_to_device(&dev, cfg, now_ms);
                    }
                }
            } else if let Some(i_s) = sub.strip_prefix("vdown:") {
                if let Ok(i) = i_s.parse::<usize>() {
                    self.adjust_device_volume(i, -10, cfg, now_ms);
                }
            } else if let Some(i_s) = sub.strip_prefix("vup:") {
                if let Ok(i) = i_s.parse::<usize>() {
                    self.adjust_device_volume(i, 10, cfg, now_ms);
                }
            }
            self.save_state();
            return;
        }

        // Search
        if let Some(sub) = action_id.strip_prefix("search:") {
            if let Some(f) = sub.strip_prefix("filter:") {
                self.search_filter = match f {
                    "album" => SearchFilter::Album,
                    "artist" => SearchFilter::Artist,
                    "playlist" => SearchFilter::Playlist,
                    "show" => SearchFilter::Show,
                    _ => SearchFilter::Track,
                };
                self.search_page = 0;
                if !self.search_query.is_empty() {
                    self.show_moods = false;
                    self.run_search(&self.search_query.clone(), cfg, now_ms);
                } else {
                    self.show_moods = false;
                    self.set_status(format!("Filter set to {} — enter a search query above.", self.search_filter.label()), cfg);
                }
            } else if let Some(mood_id) = sub.strip_prefix("mood:") {
                if let Some(mood) = demo::reading_moods().into_iter().find(|m| m.id == mood_id) {
                    self.search_query = mood.query.clone();
                    self.search_filter = SearchFilter::Track;
                    self.show_moods = false;
                    self.run_search(&mood.query, cfg, now_ms);
                }
            } else if let Some(i_s) = sub.strip_prefix("recent:") {
                if let Ok(i) = i_s.parse::<usize>() {
                    if let Some(q) = self.recent_searches.get(i).cloned() {
                        self.search_query = q.clone();
                        self.show_moods = false;
                        self.run_search(&q, cfg, now_ms);
                    }
                }
            } else if sub == "moods" {
                self.show_moods = true;
                self.search_query.clear();
            } else if sub == "prev" {
                let next = self.search_page.saturating_sub(1);
                if next != self.search_page {
                    self.search_page = next;
                } else {
                    return;
                }
            } else if sub == "next" {
                let total_pages = self.search_total_pages();
                if self.search_page + 1 < total_pages {
                    self.search_page += 1;
                } else {
                    return;
                }
            } else if let Some(i_s) = sub.strip_prefix("play_tr:") {
                if let Ok(i) = i_s.parse::<usize>() {
                    if let Some(tr) = self.search_results.tracks.get(i).cloned() {
                        self.play_single_track(tr, None, cfg, now_ms);
                    }
                }
            } else if let Some(i_s) = sub.strip_prefix("q_tr:") {
                if let Ok(i) = i_s.parse::<usize>() {
                    if let Some(tr) = self.search_results.tracks.get(i).cloned() {
                        self.enqueue_track(tr, cfg, now_ms);
                    }
                }
            } else if let Some(i_s) = sub.strip_prefix("open_alb:") {
                if let Ok(i) = i_s.parse::<usize>() {
                    if let Some(alb) = self.search_results.albums.get(i).cloned() {
                        self.screen = Screen::Library;
                        self.open_album(alb, cfg, now_ms);
                    }
                }
            } else if let Some(i_s) = sub.strip_prefix("radio_art:") {
                if let Ok(i) = i_s.parse::<usize>() {
                    if let Some(art) = self.search_results.artists.get(i).cloned() {
                        self.start_radio(
                            None,
                            Some(&art.id),
                            Some(&art.id),
                            Some(&art.name),
                            &art.name,
                            cfg,
                            now_ms,
                        );
                    }
                }
            } else if let Some(i_s) = sub.strip_prefix("open_pl:") {
                if let Ok(i) = i_s.parse::<usize>() {
                    if let Some(pl) = self.search_results.playlists.get(i).cloned() {
                        self.screen = Screen::Library;
                        self.open_playlist(pl, cfg, now_ms);
                    }
                }
            } else if let Some(i_s) = sub.strip_prefix("open_show:") {
                if let Ok(i) = i_s.parse::<usize>() {
                    if let Some(show) = self.search_results.shows.get(i).cloned() {
                        self.screen = Screen::Library;
                        self.open_show(show, cfg, now_ms);
                    }
                }
            }
            self.save_state();
            return;
        }

        // Auth & Setup actions
        if let Some(sub) = action_id.strip_prefix("auth:") {
            match sub {
                "phone_qr" => {
                    self.phone_qr_open = true;
                    self.qr_handoff_open = false;
                    self.pkce = None;
                    self.set_status("Scan this code with your phone camera to connect Spotify.", cfg);
                }
                "start_pkce" => {
                    if cfg.client_id.trim().is_empty() {
                        self.set_error(
                            "Enter your Spotify App ID in Config first.".into(),
                            cfg,
                        );
                    } else {
                        let redirect = if cfg.redirect_uri.trim().is_empty() {
                            DEFAULT_REDIRECT_URI
                        } else {
                            cfg.redirect_uri.trim()
                        };
                        let pkce = PkceSession::generate(
                            cfg.client_id.trim(),
                            redirect,
                            &mut crate::host_rand_u64,
                        );
                        self.pkce = Some(pkce);
                        self.phone_qr_open = false;
                        self.qr_handoff_open = true;
                        self.input_target = InputTarget::OAuthCode;
                        self.set_status("Scan code on phone, approve, then paste the page link above.", cfg);
                    }
                }
                "dismiss_qr" => {
                    self.phone_qr_open = false;
                    self.qr_handoff_open = false;
                    self.pkce = None;
                    self.sync_input_target();
                }
                "test" => {
                    if self.has_live_auth(cfg) {
                        self.demo_mode = false;
                        self.sync_live_dashboard(cfg, now_ms);
                    } else {
                        self.set_error("Not signed in yet — tap Sign in on Phone (QR).".into(), cfg);
                    }
                }
                "enter_demo" => {
                    self.demo_mode = true;
                    self.phone_qr_open = false;
                    self.qr_handoff_open = false;
                    self.seed_demo_if_empty();
                    self.ensure_demo_lyrics();
                    self.screen = Screen::NowPlaying;
                    self.set_status("Sample preview — open Account to sign in.", cfg);
                }
                "toggle_demo" => {
                    self.demo_mode = !self.demo_mode;
                    if self.demo_mode {
                        self.seed_demo_if_empty();
                        self.ensure_demo_lyrics();
                        self.set_status("Sample preview — open Account to sign in.", cfg);
                    } else if self.has_live_auth(cfg) {
                        self.clear_catalog_state();
                        self.sync_live_dashboard(cfg, now_ms);
                        if self.last_error.is_empty() {
                            let player_status = self.last_http_status;
                            self.sync_queue_and_devices_best_effort(cfg, now_ms, player_status == 204);
                            self.last_http_status = player_status;
                        }
                    } else {
                        self.clear_catalog_state();
                        self.screen = Screen::Setup;
                        self.set_status("Exited sample preview.", cfg);
                    }
                }
                "clear_cache" => {
                    self.lyrics_cache.clear();
                    self.features_cache.clear();
                    self.save_lyrics_cache();
                    self.set_status("Cleared saved lyrics and track notes.", cfg);
                }
                "disconnect" => {
                    self.token_cache.clear();
                    self.save_token_cache();
                    self.pkce = None;
                    self.phone_qr_open = false;
                    self.qr_handoff_open = false;
                    self.clear_catalog_state();
                    self.demo_mode = false;
                    self.screen = Screen::Setup;
                    self.set_status("Signed out.", cfg);
                }
                _ => {}
            }
            self.sync_input_target();
            self.save_state();
        }
    }

    pub fn handle_search_submit(&mut self, query: &str, cfg: &ApiConfig, now_ms: i64) {
        self.clear_error();
        let trimmed: String = query.trim().chars().take(1024).collect();
        match self.input_target {
            InputTarget::OAuthCode if self.qr_handoff_open => {
                self.complete_pkce_exchange(&trimmed, cfg, now_ms);
            }
            InputTarget::CreatePlaylist if self.screen == Screen::Library && self.library_tab == LibraryTab::Playlists => {
                let name: String = trimmed.chars().take(100).collect();
                if name.is_empty() {
                    self.set_status("Playlist name cannot be empty.", cfg);
                } else {
                    self.create_playlist(&name, cfg, now_ms);
                }
            }
            _ => {
                let q: String = trimmed.chars().take(200).collect();
                self.screen = Screen::Search;
                if q.is_empty() {
                    self.show_moods = true;
                    self.search_query.clear();
                } else {
                    self.search_query = q.clone();
                    self.show_moods = false;
                    self.recent_searches.retain(|x| !x.eq_ignore_ascii_case(&q));
                    self.recent_searches.insert(0, q.clone());
                    self.recent_searches.truncate(MAX_RECENT_SEARCHES);
                    self.run_search(&q, cfg, now_ms);
                }
            }
        }
        self.save_state();
    }

    pub fn search_total_pages(&self) -> usize {
        let count = match self.search_filter {
            SearchFilter::Track => self.search_results.tracks.len(),
            SearchFilter::Album => self.search_results.albums.len(),
            SearchFilter::Artist => self.search_results.artists.len(),
            SearchFilter::Playlist => self.search_results.playlists.len(),
            SearchFilter::Show => self.search_results.shows.len(),
        };
        count.div_ceil(LIST_PER_PAGE).max(1)
    }

    pub fn queue_total_pages(&self) -> usize {
        let count = match self.queue_tab {
            QueueTab::UpNext => self.queue_items.len(),
            QueueTab::Recent => self.recent_items.len(),
        };
        count.div_ceil(LIST_PER_PAGE).max(1)
    }

    pub fn devices_total_pages(&self) -> usize {
        self.devices.len().div_ceil(DEVICES_PER_PAGE).max(1)
    }

    pub fn add_to_playlist_total_pages(&self) -> usize {
        self.playlists.len().div_ceil(MODAL_PER_PAGE).max(1)
    }

    pub fn active_page_and_total(&self) -> (usize, usize) {
        if self.add_to_playlist_open {
            let tp = self.add_to_playlist_total_pages();
            return (self.add_to_playlist_page.min(tp - 1), tp);
        }
        match self.screen {
            Screen::NowPlaying => {
                if self.current_track.is_some() {
                    (1, 3)
                } else {
                    (0, 1)
                }
            }
            Screen::Lyrics => {
                let tp = self.lyrics_total_pages();
                (self.lyrics_page.min(tp - 1), tp)
            }
            Screen::Library => {
                let tp = self.current_library_total_pages();
                (self.library_page.min(tp - 1), tp)
            }
            Screen::Search => {
                if self.show_moods || self.search_query.is_empty() {
                    (0, 1)
                } else {
                    let tp = self.search_total_pages();
                    (self.search_page.min(tp - 1), tp)
                }
            }
            Screen::Queue => {
                let tp = self.queue_total_pages();
                (self.queue_page.min(tp - 1), tp)
            }
            Screen::Devices => {
                let tp = self.devices_total_pages();
                (self.devices_page.min(tp - 1), tp)
            }
            Screen::Setup => (0, 1),
        }
    }

    pub fn handle_page_change(&mut self, page: usize, cfg: &ApiConfig, now_ms: i64) {
        let slept = self.check_sleep_timer(cfg, now_ms);
        if self.add_to_playlist_open {
            let tp = self.add_to_playlist_total_pages();
            let next = page.min(tp - 1);
            let changed = next != self.add_to_playlist_page;
            self.add_to_playlist_page = next;
            if changed || slept {
                self.save_state();
            }
            return;
        }
        let mut dirty = slept;
        match self.screen {
            Screen::NowPlaying => {
                if self.current_track.is_some() {
                    if page > 1 {
                        self.skip_next(cfg, now_ms);
                        dirty = true;
                    } else if page < 1 {
                        self.skip_prev(cfg, now_ms);
                        dirty = true;
                    }
                }
            }
            Screen::Lyrics => {
                let tp = self.lyrics_total_pages();
                let next = page.min(tp - 1);
                if next != self.lyrics_page {
                    self.lyrics_page = next;
                    dirty = true;
                }
            }
            Screen::Library => {
                let tp = self.current_library_total_pages();
                let next = page.min(tp - 1);
                if next != self.library_page {
                    self.library_page = next;
                    self.ensure_library_window(cfg, now_ms);
                    dirty = true;
                }
            }
            Screen::Search => {
                if !self.show_moods && !self.search_query.is_empty() {
                    let tp = self.search_total_pages();
                    let next = page.min(tp - 1);
                    if next != self.search_page {
                        self.search_page = next;
                        dirty = true;
                    }
                }
            }
            Screen::Queue => {
                let tp = self.queue_total_pages();
                let next = page.min(tp - 1);
                if next != self.queue_page {
                    self.queue_page = next;
                    dirty = true;
                }
            }
            Screen::Devices => {
                let tp = self.devices_total_pages();
                let next = page.min(tp - 1);
                if next != self.devices_page {
                    self.devices_page = next;
                    dirty = true;
                }
            }
            Screen::Setup => {
                if self.setup_page != 0 {
                    self.setup_page = 0;
                    dirty = true;
                }
            }
        }
        if dirty {
            self.save_state();
        }
    }

    pub fn handle_canvas_tap(&mut self, x: u16, y: u16, cfg: &ApiConfig, now_ms: i64) {
        self.clear_error();
        if self.screen != Screen::NowPlaying || self.add_to_playlist_open {
            return;
        }
        // Tap-to-seek progress bar
        if (PROGRESS_TAP_X0..=PROGRESS_TAP_X1).contains(&x)
            && (PROGRESS_TAP_Y0..=PROGRESS_TAP_Y1).contains(&y)
        {
            if let Some(track) = &self.current_track {
                if track.duration_ms > 0 {
                    let clamped = x.clamp(PROGRESS_BAR_X, PROGRESS_BAR_X + PROGRESS_BAR_W);
                    let ratio = u64::from(clamped - PROGRESS_BAR_X);
                    let target_ms = (ratio * track.duration_ms) / u64::from(PROGRESS_BAR_W);
                    self.seek_to(target_ms, cfg, now_ms);
                    self.save_state();
                }
            }
            return;
        }
        // Tap-to-set volume bar
        if (VOLUME_TAP_X0..=VOLUME_TAP_X1).contains(&x)
            && (VOLUME_TAP_Y0..=VOLUME_TAP_Y1).contains(&y)
        {
            let clamped = x.clamp(VOLUME_BAR_X, VOLUME_BAR_X + VOLUME_BAR_W);
            let vol = ((u32::from(clamped - VOLUME_BAR_X) * 100) / u32::from(VOLUME_BAR_W)).min(100) as u8;
            self.set_volume(vol, None, cfg, now_ms);
            self.save_state();
        }
    }

    fn sync_input_target(&mut self) {
        if self.qr_handoff_open && self.screen == Screen::Setup {
            self.input_target = InputTarget::OAuthCode;
        } else if self.screen == Screen::Library
            && self.library_tab == LibraryTab::Playlists
            && self.drill_kind == DrillKind::None
        {
            self.input_target = InputTarget::CreatePlaylist;
        } else {
            self.input_target = InputTarget::Search;
        }
    }

    // ---------------- Playback Control Logic ----------------

    fn handle_control(&mut self, ctl: &str, cfg: &ApiConfig, now_ms: i64) {
        match ctl {
            "toggle" => {
                if self.is_playing {
                    self.pause_playback(cfg, now_ms);
                } else {
                    self.resume_playback(cfg, now_ms);
                }
            }
            "prev" => self.skip_prev(cfg, now_ms),
            "next" => self.skip_next(cfg, now_ms),
            "back15" => {
                let pos = self.estimated_progress_ms(now_ms).saturating_sub(15_000);
                self.seek_to(pos, cfg, now_ms);
            }
            "fwd15" => {
                let step = if self.current_track.as_ref().is_some_and(|t| t.is_episode) {
                    30_000
                } else {
                    15_000
                };
                let pos = self.estimated_progress_ms(now_ms).saturating_add(step);
                self.seek_to(pos, cfg, now_ms);
            }
            "shuffle" => {
                let next = !self.shuffle;
                if self.is_live(cfg) {
                    let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
                    let res = c.set_shuffle(next);
                    self.last_http_status = c.last_status;
                    if c.cache_dirty {
                        self.save_token_cache();
                    }
                    match res {
                        Ok(()) => self.shuffle = next,
                        Err(e) => {
                            self.set_error(e, cfg);
                            return;
                        }
                    }
                } else {
                    self.shuffle = next;
                }
                self.set_status(if next { "Shuffle ON." } else { "Shuffle OFF." }, cfg);
            }
            "repeat" => {
                let next = self.repeat.next();
                if self.is_live(cfg) {
                    let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
                    let res = c.set_repeat(next);
                    self.last_http_status = c.last_status;
                    if c.cache_dirty {
                        self.save_token_cache();
                    }
                    match res {
                        Ok(()) => self.repeat = next,
                        Err(e) => {
                            self.set_error(e, cfg);
                            return;
                        }
                    }
                } else {
                    self.repeat = next;
                }
                self.set_status(format!("Repeat: {}.", next.short_label()), cfg);
            }
            "like" => {
                let Some(cur) = self.current_track.clone() else {
                    return;
                };
                if cur.is_episode {
                    self.set_status("Podcast episodes cannot be saved to Liked Songs.", cfg);
                    return;
                }
                let want = !self.current_liked;
                if self.is_live(cfg) {
                    let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
                    let res = if want {
                        c.save_track(&cur.id)
                    } else {
                        c.remove_track(&cur.id)
                    };
                    self.last_http_status = c.last_status;
                    if c.cache_dirty {
                        self.save_token_cache();
                    }
                    match res {
                        Ok(()) => self.current_liked = want,
                        Err(e) => {
                            self.set_error(e, cfg);
                            return;
                        }
                    }
                } else {
                    self.current_liked = want;
                    if want {
                        if !self.liked_tracks.iter().any(|t| t.id == cur.id) {
                            self.liked_tracks.insert(0, cur.clone());
                        }
                    } else {
                        self.liked_tracks.retain(|t| t.id != cur.id);
                    }
                    self.liked_total = self.liked_tracks.len();
                }
                self.set_status(
                    if want { "Saved to Liked Songs." } else { "Removed from Liked Songs." },
                    cfg,
                );
            }
            "sleep" => {
                let next = self.sleep_timer.next();
                self.sleep_timer = next;
                self.sleep_deadline_ms = next.duration_ms().map(|d| now_ms.saturating_add(d)).unwrap_or(0);
                self.sleep_track_id = if next == SleepTimer::TrackEnd {
                    self.current_track
                        .as_ref()
                        .map(|t| t.id.clone())
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                self.set_status(format!("Sleep timer: {}.", next.short_label()), cfg);
            }
            "vol_down" => {
                let target = self.volume_percent.saturating_sub(10);
                self.set_volume(target, None, cfg, now_ms);
            }
            "vol_up" => {
                let target = self.volume_percent.saturating_add(10).min(100);
                self.set_volume(target, None, cfg, now_ms);
            }
            "mute" => {
                if self.volume_percent > 0 {
                    self.pre_mute_volume = self.volume_percent;
                    self.set_volume(0, None, cfg, now_ms);
                } else {
                    let restore = if self.pre_mute_volume > 0 {
                        self.pre_mute_volume
                    } else {
                        20
                    };
                    self.set_volume(restore, None, cfg, now_ms);
                }
            }
            _ => {}
        }
    }

    fn pause_playback(&mut self, cfg: &ApiConfig, now_ms: i64) {
        let cur_pos = self.estimated_progress_ms(now_ms);
        if self.is_live(cfg) {
            let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
            let res = c.pause();
            self.last_http_status = c.last_status;
            if c.cache_dirty {
                self.save_token_cache();
            }
            if let Err(e) = res {
                self.set_error(e, cfg);
                return;
            }
        }
        self.set_progress(cur_pos, now_ms);
        self.is_playing = false;
        self.set_status("Paused.", cfg);
    }

    fn resume_playback(&mut self, cfg: &ApiConfig, now_ms: i64) {
        let cur_pos = self.estimated_progress_ms(now_ms);
        if self.is_live(cfg) {
            let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
            let res = c.play_resume();
            self.last_http_status = c.last_status;
            if c.cache_dirty {
                self.save_token_cache();
            }
            if let Err(e) = res {
                self.set_error(e, cfg);
                return;
            }
        }
        self.set_progress(cur_pos, now_ms);
        self.is_playing = true;
        self.set_status("Playing.", cfg);
    }

    fn skip_next(&mut self, cfg: &ApiConfig, now_ms: i64) {
        if self.is_live(cfg) {
            let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
            let res = c.next_track();
            self.last_http_status = c.last_status;
            if c.cache_dirty {
                self.save_token_cache();
            }
            if let Err(e) = res {
                self.set_error(e, cfg);
                return;
            }
            self.refresh_player_only(cfg, now_ms);
            self.set_status("Skipped to next track.", cfg);
        } else {
            let all = demo::demo_tracks();
            let prev = self.current_track.clone();
            let next = if !self.queue_items.is_empty() {
                self.queue_items.remove(0).track
            } else {
                let idx = prev
                    .as_ref()
                    .and_then(|t| all.iter().position(|x| x.id == t.id))
                    .unwrap_or(0);
                all[(idx + 1) % all.len()].clone()
            };
            if let Some(p) = prev {
                self.recent_items.insert(0, RecentItem { track: p, played_at: "Now".into() });
                self.recent_items.truncate(25);
            }
            if let Some(f) = next.features.clone() {
                self.features_cache.insert(next.id.clone(), f);
            }
            self.current_liked = self.liked_tracks.iter().any(|t| t.id == next.id);
            self.current_track = Some(next);
            self.set_progress(0, now_ms);
            self.is_playing = true;
            self.ensure_demo_lyrics();
            self.lyrics_page = 0;
            self.set_status("Skipped to next track.", cfg);
        }
    }

    fn skip_prev(&mut self, cfg: &ApiConfig, now_ms: i64) {
        if self.is_live(cfg) {
            let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
            let res = c.prev_track();
            self.last_http_status = c.last_status;
            if c.cache_dirty {
                self.save_token_cache();
            }
            if let Err(e) = res {
                self.set_error(e, cfg);
                return;
            }
            self.refresh_player_only(cfg, now_ms);
            self.set_status("Previous track.", cfg);
        } else {
            let all = demo::demo_tracks();
            let idx = self
                .current_track
                .as_ref()
                .and_then(|t| all.iter().position(|x| x.id == t.id))
                .unwrap_or(0);
            let prev = all[(idx + all.len() - 1) % all.len()].clone();
            if let Some(f) = prev.features.clone() {
                self.features_cache.insert(prev.id.clone(), f);
            }
            self.current_liked = self.liked_tracks.iter().any(|t| t.id == prev.id);
            self.current_track = Some(prev);
            self.set_progress(0, now_ms);
            self.is_playing = true;
            self.ensure_demo_lyrics();
            self.lyrics_page = 0;
            self.set_status("Previous track.", cfg);
        }
    }

    fn seek_to(&mut self, target_ms: u64, cfg: &ApiConfig, now_ms: i64) {
        let dur = self
            .current_track
            .as_ref()
            .map(|t| t.duration_ms)
            .unwrap_or(target_ms);
        let clamped = if dur > 0 { target_ms.min(dur) } else { target_ms };
        if self.is_live(cfg) {
            let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
            let res = c.seek(clamped);
            self.last_http_status = c.last_status;
            if c.cache_dirty {
                self.save_token_cache();
            }
            if let Err(e) = res {
                self.set_error(e, cfg);
                return;
            }
        }
        self.set_progress(clamped, now_ms);
        self.last_manual_seek_ms = now_ms;
        self.auto_page_lyrics(now_ms);
        self.set_status(format!("Seeked to {}.", format_ms(clamped)), cfg);
    }

    fn set_volume(&mut self, vol: u8, device_id: Option<&str>, cfg: &ApiConfig, now_ms: i64) {
        let clamped = vol.min(100);
        if self.is_live(cfg) {
            let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
            let res = c.set_volume(clamped, device_id);
            self.last_http_status = c.last_status;
            if c.cache_dirty {
                self.save_token_cache();
            }
            if let Err(e) = res {
                self.set_error(e, cfg);
                return;
            }
        }
        if device_id.is_none() || self.active_device().is_some_and(|d| Some(d.id.as_str()) == device_id) {
            self.volume_percent = clamped;
        }
        if let Some(id) = device_id {
            if let Some(d) = self.devices.iter_mut().find(|d| d.id == id) {
                d.volume_percent = clamped;
            }
        } else if let Some(d) = self.devices.iter_mut().find(|d| d.is_active) {
            d.volume_percent = clamped;
        }
        self.set_status(format!("Volume: {clamped}%"), cfg);
    }

    // ---------------- Live Sync Helpers ----------------

    fn sync_live_dashboard(&mut self, cfg: &ApiConfig, now_ms: i64) {
        let need_profile = self.profile.is_none() || self.profile.as_ref().is_some_and(|p| p.id == "demo_reader");
        let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
        if need_profile {
            if let Ok(p) = c.get_me() {
                self.profile = Some(p);
            }
        }
        let player_res = c.get_player();
        self.last_http_status = c.last_status;
        let mut pending_status: Option<&str> = None;
        let mut pending_err: Option<String> = None;
        match player_res {
            Ok(Some(snap)) => {
                self.is_playing = snap.is_playing;
                self.progress_ms = snap.progress_ms;
                self.progress_anchor_ms = now_ms;
                self.shuffle = snap.shuffle_state;
                self.repeat = snap.repeat_state;
                if let Some(dev) = snap.device {
                    self.volume_percent = dev.volume_percent;
                    if dev.is_active {
                        for d in &mut self.devices {
                            d.is_active = false;
                        }
                    }
                    if let Some(existing) = self.devices.iter_mut().find(|d| d.id == dev.id) {
                        *existing = dev;
                    } else {
                        self.devices.insert(0, dev);
                    }
                }
                if let Some(tr) = snap.track {
                    let changed = self.current_track.as_ref().map(|x| x.id.as_str()) != Some(&tr.id);
                    if tr.is_episode {
                        self.current_liked = false;
                    } else if !tr.id.is_empty() {
                        if let Ok(liked) = c.check_saved_track(&tr.id) {
                            self.current_liked = liked;
                        }
                    }
                    if changed {
                        self.current_lyrics = self.lyrics_cache.get(&tr.id).cloned();
                        self.lyrics_page = 0;
                    }
                    self.current_track = Some(tr);
                }
                pending_status = Some("Synced with Spotify.");
            }
            Ok(None) => {
                self.is_playing = false;
                pending_status = Some("Nothing playing right now — pick a device or song to start.");
            }
            Err(e) => {
                pending_err = Some(e);
            }
        }
        self.last_http_status = c.last_status;
        if c.cache_dirty {
            self.save_token_cache();
        }
        if let Some(msg) = pending_status {
            self.set_status(msg, cfg);
        }
        if let Some(err) = pending_err {
            self.set_error(err, cfg);
        }
    }

    fn handle_live_poll(&mut self, cfg: &ApiConfig, now_ms: i64) {
        if !self.is_live(cfg) {
            return;
        }
        let prev_track_id = self
            .current_track
            .as_ref()
            .map(|t| t.id.clone())
            .unwrap_or_default();
        let prev_playing = self.is_playing;
        let prev_shuffle = self.shuffle;
        let prev_repeat = self.repeat;
        let prev_vol = self.volume_percent;
        let prev_dev_id = self
            .active_device()
            .map(|d| d.id.clone())
            .unwrap_or_default();
        let prev_dev_sig: Vec<(String, bool, u8)> = self
            .devices
            .iter()
            .map(|d| (d.id.clone(), d.is_active, d.volume_percent))
            .collect();
        let prev_est_ms = self.estimated_progress_ms(now_ms);
        let prev_lyrics_page = self.lyrics_page;
        let prev_active_line = self
            .current_lyrics
            .as_ref()
            .and_then(|l| active_line_index(&l.lines, prev_est_ms));
        let prev_liked = self.current_liked;
        let prev_queue_top = self
            .queue_items
            .first()
            .map(|q| q.track.id.clone())
            .unwrap_or_default();
        let prev_queue_len = self.queue_items.len();

        let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
        let player_res = c.get_player();
        self.last_http_status = c.last_status;
        let mut cache_dirty = c.cache_dirty;
        let mut changed = false;
        let mut fetched_lyrics: Option<TrackLyrics> = None;

        match player_res {
            Ok(Some(snap)) => {
                self.is_playing = snap.is_playing;
                self.progress_ms = snap.progress_ms;
                self.progress_anchor_ms = now_ms;
                self.shuffle = snap.shuffle_state;
                self.repeat = snap.repeat_state;

                if let Some(dev) = snap.device {
                    self.volume_percent = dev.volume_percent;
                    if dev.is_active {
                        for d in &mut self.devices {
                            d.is_active = false;
                        }
                    }
                    if let Some(existing) = self.devices.iter_mut().find(|d| d.id == dev.id) {
                        *existing = dev;
                    } else {
                        self.devices.insert(0, dev);
                    }
                }

                let mut track_changed = false;
                if let Some(tr) = snap.track {
                    track_changed = tr.id != prev_track_id;
                    if track_changed {
                        self.status_message.clear();
                        self.last_error.clear();
                        if tr.is_episode {
                            self.current_liked = false;
                        } else if !tr.id.is_empty() {
                            if let Ok(liked) = c.check_saved_track(&tr.id) {
                                self.current_liked = liked;
                            }
                        }
                        if let Some(cached) = self.lyrics_cache.get(&tr.id).cloned() {
                            self.current_lyrics = Some(cached);
                            self.lyrics_page = 0;
                        } else {
                            self.current_lyrics = None;
                            self.lyrics_page = 0;
                            if self.screen == Screen::Lyrics && !tr.is_episode {
                                if let Ok(Some(lyr)) = c.fetch_lyrics(&tr) {
                                    fetched_lyrics = Some(lyr);
                                }
                            }
                        }
                        if let Ok((_cur, items)) = c.get_queue() {
                            self.queue_items = items;
                        }
                    }
                    self.current_track = Some(tr);
                }

                if self.screen == Screen::Devices {
                    if let Ok(list) = c.get_devices() {
                        if let Some(active) = list.iter().find(|d| d.is_active) {
                            self.volume_percent = active.volume_percent;
                        }
                        self.devices = list;
                    }
                }

                cache_dirty |= c.cache_dirty;
                self.last_http_status = c.last_status;
                drop(c);

                if let Some(lyr) = fetched_lyrics {
                    self.lyrics_cache.insert(lyr.clone());
                    self.current_lyrics = Some(lyr);
                    self.save_lyrics_cache();
                }

                if track_changed || self.screen == Screen::Lyrics {
                    self.auto_page_lyrics(now_ms);
                }

                let new_active_dev_id = self
                    .active_device()
                    .map(|d| d.id.clone())
                    .unwrap_or_default();
                let new_dev_sig: Vec<(String, bool, u8)> = self
                    .devices
                    .iter()
                    .map(|d| (d.id.clone(), d.is_active, d.volume_percent))
                    .collect();
                let new_active_line = self
                    .current_lyrics
                    .as_ref()
                    .and_then(|l| active_line_index(&l.lines, self.estimated_progress_ms(now_ms)));
                let new_queue_top = self
                    .queue_items
                    .first()
                    .map(|q| q.track.id.clone())
                    .unwrap_or_default();
                let seek_changed = snap.progress_ms.abs_diff(prev_est_ms) > 12_000;

                changed = track_changed
                    || self.is_playing != prev_playing
                    || self.shuffle != prev_shuffle
                    || self.repeat != prev_repeat
                    || self.volume_percent != prev_vol
                    || new_active_dev_id != prev_dev_id
                    || new_dev_sig != prev_dev_sig
                    || self.current_liked != prev_liked
                    || seek_changed
                    || self.lyrics_page != prev_lyrics_page
                    || (self.screen == Screen::Lyrics && new_active_line != prev_active_line)
                    || new_queue_top != prev_queue_top
                    || self.queue_items.len() != prev_queue_len;
            }
            Ok(None) => {
                drop(c);
                if self.is_playing {
                    self.is_playing = false;
                    changed = true;
                }
            }
            Err(_) => {
                drop(c);
            }
        }

        if cache_dirty {
            self.save_token_cache();
        }
        let slept = self.check_sleep_timer(cfg, now_ms);
        if changed || slept {
            self.save_state();
        }
    }

    fn sync_queue_and_devices_best_effort(
        &mut self,
        cfg: &ApiConfig,
        now_ms: i64,
        update_volume_from_device: bool,
    ) {
        let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
        if let Ok((cur, items)) = c.get_queue() {
            self.queue_items = items;
            if self.current_track.is_none() {
                if let Some(tr) = cur {
                    self.current_track = Some(tr);
                }
            }
        }
        if let Ok(list) = c.get_devices() {
            if update_volume_from_device {
                if let Some(active) = list.iter().find(|d| d.is_active) {
                    self.volume_percent = active.volume_percent;
                }
            }
            self.devices = list;
        }
        if c.cache_dirty {
            self.save_token_cache();
        }
    }

    fn refresh_player_only(&mut self, cfg: &ApiConfig, now_ms: i64) {
        let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
        if let Ok(Some(snap)) = c.get_player() {
            self.is_playing = snap.is_playing;
            self.progress_ms = snap.progress_ms;
            self.progress_anchor_ms = now_ms;
            self.shuffle = snap.shuffle_state;
            self.repeat = snap.repeat_state;
            if let Some(tr) = snap.track {
                let changed = self.current_track.as_ref().map(|x| x.id.as_str()) != Some(&tr.id);
                if tr.is_episode {
                    self.current_liked = false;
                }
                if changed {
                    self.lyrics_page = 0;
                    if !tr.is_episode {
                        self.current_liked = false;
                    }
                }
                self.current_lyrics = self.lyrics_cache.get(&tr.id).cloned();
                self.current_track = Some(tr);
            }
        }
        self.last_http_status = c.last_status;
        if c.cache_dirty {
            self.save_token_cache();
        }
    }

    fn load_current_lyrics(&mut self, cfg: &ApiConfig, now_ms: i64, force: bool) {
        let Some(track) = self.current_track.clone() else {
            self.current_lyrics = None;
            return;
        };
        if !force {
            if let Some(cached) = self.lyrics_cache.get(&track.id).cloned() {
                self.current_lyrics = Some(cached);
                self.auto_page_lyrics(now_ms);
                return;
            }
        }
        if !self.is_live(cfg) {
            self.ensure_demo_lyrics();
            self.auto_page_lyrics(now_ms);
            return;
        }
        if track.is_episode {
            self.current_lyrics = None;
            self.set_status("Synced lyrics unavailable for podcast episodes.", cfg);
            return;
        }
        let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
        let res = c.fetch_lyrics(&track);
        self.last_http_status = c.last_status;
        match res {
            Ok(Some(lyr)) => {
                self.lyrics_cache.insert(lyr.clone());
                self.current_lyrics = Some(lyr);
                self.save_lyrics_cache();
                self.auto_page_lyrics(now_ms);
                self.set_status("Lyrics loaded.", cfg);
            }
            Ok(None) => {
                self.current_lyrics = None;
                self.set_status("No lyrics found for this song.", cfg);
            }
            Err(e) => {
                self.set_error(e, cfg);
            }
        }
    }

    fn ensure_demo_lyrics(&mut self) {
        if let Some(tr) = &self.current_track {
            let lyr = demo::demo_lyrics(&tr.id, &tr.name, &tr.artists);
            self.lyrics_cache.insert(lyr.clone());
            self.current_lyrics = Some(lyr);
        }
    }

    pub fn lyrics_total_pages(&self) -> usize {
        let count = self
            .current_lyrics
            .as_ref()
            .map(|l| l.lines.len())
            .unwrap_or(0);
        count.div_ceil(self.lyric_size.lines_per_page()).max(1)
    }

    fn auto_page_lyrics(&mut self, now_ms: i64) {
        let per = self.lyric_size.lines_per_page();
        if let Some(lyr) = &self.current_lyrics {
            if let Some(idx) = active_line_index(&lyr.lines, self.estimated_progress_ms(now_ms)) {
                self.lyrics_page = idx / per;
            }
        }
    }

    // ---------------- Library / Queue / Devices / Search Ops ----------------

    fn load_active_library_tab(&mut self, cfg: &ApiConfig, now_ms: i64) {
        match self.library_tab {
            LibraryTab::Playlists => self.fetch_playlists(cfg, now_ms),
            LibraryTab::Liked => self.fetch_liked(cfg, now_ms),
            LibraryTab::Albums => self.fetch_albums(cfg, now_ms),
            LibraryTab::Podcasts => self.fetch_shows(cfg, now_ms),
            LibraryTab::Top => self.fetch_top(cfg, now_ms),
        }
    }

    pub fn current_library_total_pages(&self) -> usize {
        let count = match self.drill_kind {
            DrillKind::Playlist | DrillKind::Album | DrillKind::Radio => self.drill_tracks.len(),
            DrillKind::Show => self.drill_episodes.len(),
            DrillKind::None => match self.library_tab {
                LibraryTab::Playlists => self.playlists_total.max(self.playlists.len()),
                LibraryTab::Liked => self.liked_total.max(self.liked_tracks.len()),
                LibraryTab::Albums => self.albums.len(),
                LibraryTab::Podcasts => self.shows.len(),
                LibraryTab::Top => {
                    if self.top_show_artists {
                        self.top_artists.len()
                    } else {
                        self.top_tracks.len()
                    }
                }
            },
        };
        count.div_ceil(LIST_PER_PAGE).max(1)
    }

    fn ensure_library_window(&mut self, cfg: &ApiConfig, now_ms: i64) {
        if !self.is_live(cfg) || self.drill_kind != DrillKind::None {
            return;
        }
        let need_start = self.library_page * LIST_PER_PAGE;
        let need_end = need_start + LIST_PER_PAGE;
        match self.library_tab {
            LibraryTab::Playlists => {
                let total = self.playlists_total.max(self.playlists.len());
                let have_end = self.playlists_offset + self.playlists.len();
                let out_of_window = need_start < self.playlists_offset
                    || (need_end > have_end && have_end < total);
                if out_of_window {
                    self.fetch_playlists_at(need_start, cfg, now_ms);
                }
            }
            LibraryTab::Liked => {
                let total = self.liked_total.max(self.liked_tracks.len());
                let have_end = self.liked_offset + self.liked_tracks.len();
                let out_of_window = need_start < self.liked_offset
                    || (need_end > have_end && have_end < total);
                if out_of_window {
                    self.fetch_liked_at(need_start, cfg, now_ms);
                }
            }
            _ => {}
        }
    }

    fn fetch_playlists(&mut self, cfg: &ApiConfig, now_ms: i64) {
        self.fetch_playlists_at(0, cfg, now_ms);
    }

    fn fetch_playlists_at(&mut self, offset: usize, cfg: &ApiConfig, now_ms: i64) {
        if !self.is_live(cfg) {
            if self.playlists.is_empty() {
                self.playlists = demo::demo_playlists();
                self.playlists_total = self.playlists.len();
                self.playlists_offset = 0;
            }
            return;
        }
        let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
        let res = c.get_playlists(offset);
        self.last_http_status = c.last_status;
        if c.cache_dirty {
            self.save_token_cache();
        }
        match res {
            Ok((list, total)) => {
                self.playlists_offset = offset;
                self.playlists_total = total.max(offset + list.len());
                self.playlists = list;
            }
            Err(e) => self.set_error(e, cfg),
        }
    }

    fn fetch_liked(&mut self, cfg: &ApiConfig, now_ms: i64) {
        self.fetch_liked_at(0, cfg, now_ms);
    }

    fn fetch_liked_at(&mut self, offset: usize, cfg: &ApiConfig, now_ms: i64) {
        if !self.is_live(cfg) {
            return;
        }
        let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
        let res = c.get_liked_tracks(offset);
        self.last_http_status = c.last_status;
        if c.cache_dirty {
            self.save_token_cache();
        }
        match res {
            Ok((tracks, total)) => {
                self.liked_offset = offset;
                self.liked_tracks = tracks;
                self.liked_total = total.max(offset + self.liked_tracks.len());
            }
            Err(e) => self.set_error(e, cfg),
        }
    }

    fn fetch_albums(&mut self, cfg: &ApiConfig, now_ms: i64) {
        if !self.is_live(cfg) {
            if self.albums.is_empty() {
                self.albums = demo::demo_albums();
            }
            return;
        }
        let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
        let res = c.get_saved_albums();
        self.last_http_status = c.last_status;
        if c.cache_dirty {
            self.save_token_cache();
        }
        match res {
            Ok(list) => self.albums = list,
            Err(e) => self.set_error(e, cfg),
        }
    }

    fn fetch_shows(&mut self, cfg: &ApiConfig, now_ms: i64) {
        if !self.is_live(cfg) {
            if self.shows.is_empty() {
                self.shows = demo::demo_shows();
            }
            return;
        }
        let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
        let res = c.get_saved_shows();
        self.last_http_status = c.last_status;
        if c.cache_dirty {
            self.save_token_cache();
        }
        match res {
            Ok(list) => self.shows = list,
            Err(e) => self.set_error(e, cfg),
        }
    }

    fn fetch_top(&mut self, cfg: &ApiConfig, now_ms: i64) {
        if !self.is_live(cfg) {
            return;
        }
        let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
        let mut pending_err: Option<String> = None;
        if self.top_show_artists {
            let res = c.get_top_artists(self.top_range);
            self.last_http_status = c.last_status;
            match res {
                Ok(list) => self.top_artists = list,
                Err(e) => pending_err = Some(e),
            }
        } else {
            let res = c.get_top_tracks(self.top_range);
            self.last_http_status = c.last_status;
            match res {
                Ok(list) => self.top_tracks = list,
                Err(e) => pending_err = Some(e),
            }
        }
        if c.cache_dirty {
            self.save_token_cache();
        }
        if let Some(err) = pending_err {
            self.set_error(err, cfg);
        }
    }

    fn open_playlist(&mut self, pl: PlaylistSummary, cfg: &ApiConfig, now_ms: i64) {
        self.drill_kind = DrillKind::Playlist;
        self.drill_id = pl.id.clone();
        self.drill_uri = pl.uri.clone();
        self.drill_title = pl.name.clone();
        self.library_page = 0;
        if self.is_live(cfg) {
            let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
            let res = c.get_playlist_tracks(&pl.id);
            self.last_http_status = c.last_status;
            if c.cache_dirty {
                self.save_token_cache();
            }
            match res {
                Ok(tracks) => self.drill_tracks = tracks,
                Err(e) => self.set_error(e, cfg),
            }
        } else {
            self.drill_tracks = demo::demo_playlist_tracks(&pl.id);
        }
    }

    fn open_album(&mut self, alb: AlbumSummary, cfg: &ApiConfig, now_ms: i64) {
        self.drill_kind = DrillKind::Album;
        self.drill_id = alb.id.clone();
        self.drill_uri = alb.uri.clone();
        self.drill_title = alb.name.clone();
        self.library_page = 0;
        if self.is_live(cfg) {
            let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
            let res = c.get_album_tracks(&alb.id, &alb.name, &alb.image_url);
            self.last_http_status = c.last_status;
            if c.cache_dirty {
                self.save_token_cache();
            }
            match res {
                Ok(tracks) => self.drill_tracks = tracks,
                Err(e) => self.set_error(e, cfg),
            }
        } else {
            self.drill_tracks = demo::demo_album_tracks(&alb.id);
        }
    }

    fn open_show(&mut self, show: PodcastShow, cfg: &ApiConfig, now_ms: i64) {
        self.drill_kind = DrillKind::Show;
        self.drill_id = show.id.clone();
        self.drill_uri = show.uri.clone();
        self.drill_title = show.name.clone();
        self.library_page = 0;
        if self.is_live(cfg) {
            let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
            let res = c.get_show_episodes(&show.id, &show.name, &show.image_url);
            self.last_http_status = c.last_status;
            if c.cache_dirty {
                self.save_token_cache();
            }
            match res {
                Ok(eps) => self.drill_episodes = eps,
                Err(e) => self.set_error(e, cfg),
            }
        } else {
            self.drill_episodes = demo::demo_episodes(&show.id);
        }
    }

    fn create_playlist(&mut self, name: &str, cfg: &ApiConfig, now_ms: i64) {
        if self.is_live(cfg) {
            let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
            let uid = match self.profile.as_ref().filter(|p| !p.id.is_empty() && p.id != "demo_reader") {
                Some(p) => p.id.clone(),
                None => match c.get_me() {
                    Ok(p) => {
                        let id = p.id.clone();
                        self.profile = Some(p);
                        id
                    }
                    Err(e) => {
                        self.set_error(e, cfg);
                        return;
                    }
                },
            };
            let res = c.create_playlist(&uid, name);
            self.last_http_status = c.last_status;
            if c.cache_dirty {
                self.save_token_cache();
            }
            match res {
                Ok(pl) => {
                    self.playlists.insert(0, pl);
                    self.set_status(format!("Created playlist \"{name}\"."), cfg);
                }
                Err(e) => self.set_error(e, cfg),
            }
        } else {
            let id = format!("demo_pl_custom_{}", self.playlists.len() + 1);
            self.playlists.insert(
                0,
                PlaylistSummary {
                    id: id.clone(),
                    uri: format!("spotify:playlist:{id}"),
                    name: name.to_string(),
                    owner: "Calico Reader".into(),
                    track_count: 0,
                    description: "Created offline in Demo Studio.".into(),
                    image_url: String::new(),
                },
            );
            self.set_status(format!("Created demo playlist \"{name}\"."), cfg);
        }
    }

    fn add_current_to_playlist(
        &mut self,
        pl: &PlaylistSummary,
        cur: &TrackInfo,
        cfg: &ApiConfig,
        now_ms: i64,
    ) {
        if self.is_live(cfg) {
            let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
            let res = c.add_track_to_playlist(&pl.id, &cur.uri);
            self.last_http_status = c.last_status;
            if c.cache_dirty {
                self.save_token_cache();
            }
            if let Err(e) = res {
                self.set_error(e, cfg);
                return;
            }
        }
        if let Some(p) = self.playlists.iter_mut().find(|p| p.id == pl.id) {
            p.track_count = p.track_count.saturating_add(1);
        }
        self.set_status(format!("Added \"{}\" to \"{}\".", cur.name, pl.name), cfg);
    }

    fn unlike_track_by_id(&mut self, id: &str, name: &str, cfg: &ApiConfig, now_ms: i64) {
        if self.is_live(cfg) {
            let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
            let res = c.remove_track(id);
            self.last_http_status = c.last_status;
            if c.cache_dirty {
                self.save_token_cache();
            }
            if let Err(e) = res {
                self.set_error(e, cfg);
                return;
            }
        }
        self.liked_tracks.retain(|t| t.id != id);
        self.liked_total = self.liked_total.saturating_sub(1);
        if self.current_track.as_ref().is_some_and(|t| t.id == id) {
            self.current_liked = false;
        }
        self.set_status(format!("Removed \"{name}\" from Liked Songs."), cfg);
    }

    fn start_radio(
        &mut self,
        seed_track: Option<&str>,
        seed_artist: Option<&str>,
        fallback_artist_id: Option<&str>,
        fallback_query: Option<&str>,
        label: &str,
        cfg: &ApiConfig,
        now_ms: i64,
    ) {
        if self.is_live(cfg) {
            let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
            let mut final_res = c.get_recommendations(seed_track, seed_artist);
            let rec_status = c.last_status;
            let should_fallback = match &final_res {
                Ok(tracks) => tracks.is_empty(),
                Err(_) => matches!(rec_status, 400 | 403 | 404 | 410),
            };
            if should_fallback {
                let mut got_fallback = false;
                if let Some(aid) = seed_artist.or(fallback_artist_id).filter(|s| !s.is_empty()) {
                    match c.get_artist_top_tracks(aid) {
                        Ok(tracks) if !tracks.is_empty() => {
                            final_res = Ok(tracks);
                            got_fallback = true;
                        }
                        Ok(_) => {}
                        Err(e) => final_res = Err(e),
                    }
                }
                if !got_fallback {
                    if let Some(q) = fallback_query.map(str::trim).filter(|s| !s.is_empty()) {
                        match c.search(q, SearchFilter::Track) {
                            Ok(found) if !found.tracks.is_empty() => {
                                final_res = Ok(found.tracks);
                            }
                            Ok(_) => {}
                            Err(e) => final_res = Err(e),
                        }
                    }
                }
            }
            self.last_http_status = c.last_status;
            if c.cache_dirty {
                self.save_token_cache();
            }
            match final_res {
                Ok(tracks) if !tracks.is_empty() => {
                    self.drill_kind = DrillKind::Radio;
                    self.drill_uri.clear();
                    self.drill_title = format!("{label} Radio");
                    self.drill_tracks = tracks;
                    self.screen = Screen::Library;
                    self.library_page = 0;
                    self.set_status(format!("Generated radio from \"{label}\"."), cfg);
                }
                Ok(_) => self.set_status("No radio tracks found for this selection.", cfg),
                Err(e) => self.set_error(e, cfg),
            }
        } else {
            let mut tracks = demo::demo_tracks();
            tracks.rotate_left(1);
            self.drill_kind = DrillKind::Radio;
            self.drill_uri.clear();
            self.drill_title = format!("{label} Radio");
            self.drill_tracks = tracks;
            self.screen = Screen::Library;
            self.library_page = 0;
            self.set_status(format!("Demo radio seeded from \"{label}\"."), cfg);
        }
    }

    fn load_active_queue_tab(&mut self, cfg: &ApiConfig, now_ms: i64) {
        if !self.is_live(cfg) {
            return;
        }
        let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
        let mut pending_err: Option<String> = None;
        match self.queue_tab {
            QueueTab::UpNext => {
                let res = c.get_queue();
                self.last_http_status = c.last_status;
                match res {
                    Ok((cur, items)) => {
                        if let Some(tr) = cur {
                            self.current_track = Some(tr);
                        }
                        self.queue_items = items;
                    }
                    Err(e) => pending_err = Some(e),
                }
            }
            QueueTab::Recent => {
                let res = c.get_recently_played();
                self.last_http_status = c.last_status;
                match res {
                    Ok(items) => self.recent_items = items,
                    Err(e) => pending_err = Some(e),
                }
            }
        }
        if c.cache_dirty {
            self.save_token_cache();
        }
        if let Some(err) = pending_err {
            self.set_error(err, cfg);
        }
    }

    fn fetch_devices(&mut self, cfg: &ApiConfig, now_ms: i64) {
        if !self.is_live(cfg) {
            if self.devices.is_empty() {
                self.devices = demo::demo_devices();
            }
            return;
        }
        let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
        let res = c.get_devices();
        self.last_http_status = c.last_status;
        if c.cache_dirty {
            self.save_token_cache();
        }
        match res {
            Ok(list) => {
                if let Some(active) = list.iter().find(|d| d.is_active) {
                    self.volume_percent = active.volume_percent;
                }
                self.devices = list;
            }
            Err(e) => self.set_error(e, cfg),
        }
    }

    fn transfer_to_device(&mut self, dev: &ConnectDevice, cfg: &ApiConfig, now_ms: i64) {
        if dev.is_restricted {
            self.set_status(format!("{} is restricted by Spotify Connect.", dev.name), cfg);
            return;
        }
        if dev.id.trim().is_empty() {
            self.set_status(format!("{} has no addressable Spotify speaker address.", dev.name), cfg);
            return;
        }
        if self.is_live(cfg) {
            let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
            let res = c.transfer_playback(&dev.id);
            self.last_http_status = c.last_status;
            if c.cache_dirty {
                self.save_token_cache();
            }
            if let Err(e) = res {
                self.set_error(e, cfg);
                return;
            }
        }
        for d in &mut self.devices {
            d.is_active = d.id == dev.id;
        }
        self.volume_percent = dev.volume_percent;
        self.is_playing = true;
        self.set_status(format!("Playback transferred to {}.", dev.name), cfg);
    }

    fn adjust_device_volume(&mut self, idx: usize, delta: i16, cfg: &ApiConfig, now_ms: i64) {
        let Some(dev) = self.devices.get(idx).cloned() else {
            return;
        };
        if dev.is_restricted || dev.id.trim().is_empty() {
            self.set_status(format!("{} volume is restricted by device.", dev.name), cfg);
            return;
        }
        let next = (i16::from(dev.volume_percent) + delta).clamp(0, 100) as u8;
        self.set_volume(next, Some(&dev.id), cfg, now_ms);
    }

    fn play_single_track(
        &mut self,
        tr: TrackInfo,
        position_ms: Option<u64>,
        cfg: &ApiConfig,
        now_ms: i64,
    ) {
        if tr.uri.trim().is_empty() {
            self.set_status("This song cannot be played remotely (local file?).", cfg);
            return;
        }
        if self.is_live(cfg) {
            let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
            let res = c.play_uris(&[tr.uri.clone()], position_ms);
            self.last_http_status = c.last_status;
            if c.cache_dirty {
                self.save_token_cache();
            }
            if let Err(e) = res {
                self.set_error(e, cfg);
                return;
            }
        }
        if let Some(f) = tr.features.clone() {
            self.features_cache.insert(tr.id.clone(), f);
        }
        let changed = self.current_track.as_ref().map(|x| x.id.as_str()) != Some(&tr.id);
        self.current_liked = if tr.is_episode {
            false
        } else if self.is_live(cfg) {
            if changed { false } else { self.current_liked }
        } else {
            self.liked_tracks.iter().any(|x| x.id == tr.id)
        };
        if changed {
            self.current_lyrics = self.lyrics_cache.get(&tr.id).cloned();
        }
        let name = tr.name.clone();
        self.current_track = Some(tr);
        self.set_progress(position_ms.unwrap_or(0), now_ms);
        self.is_playing = true;
        self.lyrics_page = 0;
        if !self.is_live(cfg) {
            self.ensure_demo_lyrics();
        }
        self.set_status(format!("Now playing: {name}"), cfg);
    }

    fn play_track_list(
        &mut self,
        first: TrackInfo,
        uris: Vec<String>,
        cfg: &ApiConfig,
        now_ms: i64,
    ) {
        let valid_uris: Vec<String> = uris.into_iter().filter(|u| !u.trim().is_empty()).collect();
        if valid_uris.is_empty() {
            self.set_status("No playable songs in this list.", cfg);
            return;
        }
        if self.is_live(cfg) {
            let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
            let res = c.play_uris(&valid_uris, Some(0));
            self.last_http_status = c.last_status;
            if c.cache_dirty {
                self.save_token_cache();
            }
            if let Err(e) = res {
                self.set_error(e, cfg);
                return;
            }
        }
        let changed = self.current_track.as_ref().map(|x| x.id.as_str()) != Some(&first.id);
        if changed {
            self.current_liked = if self.is_live(cfg) || first.is_episode {
                false
            } else {
                self.liked_tracks.iter().any(|x| x.id == first.id)
            };
            self.current_lyrics = self.lyrics_cache.get(&first.id).cloned();
            self.lyrics_page = 0;
        }
        let name = first.name.clone();
        self.current_track = Some(first);
        self.set_progress(0, now_ms);
        self.is_playing = true;
        if !self.is_live(cfg) {
            self.ensure_demo_lyrics();
        }
        self.set_status(format!("Playing radio: {name}"), cfg);
    }

    fn play_context_uri(
        &mut self,
        uri: &str,
        offset: Option<usize>,
        label: &str,
        cfg: &ApiConfig,
        now_ms: i64,
    ) {
        if uri.trim().is_empty() {
            self.set_status("This item cannot be played remotely.", cfg);
            return;
        }
        if self.is_live(cfg) {
            let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
            let res = c.play_context(uri, offset);
            self.last_http_status = c.last_status;
            if c.cache_dirty {
                self.save_token_cache();
            }
            if let Err(e) = res {
                self.set_error(e, cfg);
                return;
            }
            self.refresh_player_only(cfg, now_ms);
        } else {
            self.is_playing = true;
        }
        self.set_status(format!("Playing: {label}"), cfg);
    }

    fn enqueue_track(&mut self, tr: TrackInfo, cfg: &ApiConfig, now_ms: i64) {
        if tr.uri.trim().is_empty() {
            self.set_status("This song cannot be added to the queue.", cfg);
            return;
        }
        if self.is_live(cfg) {
            let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
            let res = c.add_to_queue(&tr.uri);
            self.last_http_status = c.last_status;
            if c.cache_dirty {
                self.save_token_cache();
            }
            if let Err(e) = res {
                self.set_error(e, cfg);
                return;
            }
        }
        let name = tr.name.clone();
        self.queue_items.push(QueueItem { track: tr });
        self.set_status(format!("Queued: {name}"), cfg);
    }

    fn run_search(&mut self, query: &str, cfg: &ApiConfig, now_ms: i64) {
        self.search_page = 0;
        if self.is_live(cfg) {
            let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
            let res = c.search(query, self.search_filter);
            self.last_http_status = c.last_status;
            if c.cache_dirty {
                self.save_token_cache();
            }
            match res {
                Ok(found) => self.search_results = found,
                Err(e) => self.set_error(e, cfg),
            }
        } else {
            let q = query.to_ascii_lowercase();
            let mut res = SearchResults::default();
            res.tracks = demo::demo_tracks()
                .into_iter()
                .filter(|t| {
                    t.name.to_ascii_lowercase().contains(&q)
                        || t.artists.to_ascii_lowercase().contains(&q)
                        || t.album.to_ascii_lowercase().contains(&q)
                        || q.split_whitespace().any(|w| {
                            t.name.to_ascii_lowercase().contains(w)
                                || t.album.to_ascii_lowercase().contains(w)
                                || t.artists.to_ascii_lowercase().contains(w)
                        })
                })
                .collect();
            res.albums = demo::demo_albums()
                .into_iter()
                .filter(|a| a.name.to_ascii_lowercase().contains(&q) || a.artist.to_ascii_lowercase().contains(&q))
                .collect();
            res.artists = demo::demo_top_artists()
                .into_iter()
                .filter(|a| a.name.to_ascii_lowercase().contains(&q) || a.genres.to_ascii_lowercase().contains(&q))
                .collect();
            res.playlists = demo::demo_playlists()
                .into_iter()
                .filter(|p| p.name.to_ascii_lowercase().contains(&q) || p.description.to_ascii_lowercase().contains(&q))
                .collect();
            res.shows = demo::demo_shows()
                .into_iter()
                .filter(|s| s.name.to_ascii_lowercase().contains(&q) || s.publisher.to_ascii_lowercase().contains(&q))
                .collect();
            self.search_results = res;
        }
    }

    fn complete_pkce_exchange(&mut self, pasted: &str, cfg: &ApiConfig, now_ms: i64) {
        let Some(pkce) = self.pkce.clone() else {
            self.set_error("Sign-in session expired — tap Sign in on Phone again.".into(), cfg);
            return;
        };
        let (code, maybe_state) = match extract_oauth_code(pasted) {
            Ok(pair) => pair,
            Err(e) => {
                self.set_error(e, cfg);
                return;
            }
        };
        if let Some(st) = maybe_state {
            if !pkce.state.is_empty() && st != pkce.state {
                self.set_error("Sign-in link mismatch — please start sign-in again.".into(), cfg);
                return;
            }
        }
        let mut c = SpotifyClient::new(cfg, &mut self.token_cache, now_ms);
        let res = c.exchange_pkce_code(&code, &pkce.verifier, &pkce.redirect_uri);
        self.last_http_status = c.last_status;
        if c.cache_dirty {
            self.save_token_cache();
        }
        match res {
            Ok(()) => {
                let was_demo = self.demo_mode || self.profile.as_ref().is_some_and(|p| p.id == "demo_reader");
                self.qr_handoff_open = false;
                self.phone_qr_open = false;
                self.pkce = None;
                self.demo_mode = false;
                if was_demo {
                    self.clear_catalog_state();
                }
                self.screen = Screen::NowPlaying;
                self.sync_live_dashboard(cfg, now_ms);
                if self.last_error.is_empty() {
                    let player_status = self.last_http_status;
                    self.sync_queue_and_devices_best_effort(cfg, now_ms, player_status == 204);
                    self.last_http_status = player_status;
                    self.set_status("Connected to Spotify!", cfg);
                }
                self.sync_input_target();
            }
            Err(e) => {
                self.set_error(e, cfg);
            }
        }
    }
}

pub fn first_artist_name(artists: &str) -> &str {
    artists.split(',').next().unwrap_or(artists).trim()
}

pub fn format_ms(ms: u64) -> String {
    let total_s = ms / 1000;
    let h = total_s / 3600;
    let m = (total_s % 3600) / 60;
    let s = total_s % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn format_followers(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M followers", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K followers", n as f64 / 1_000.0)
    } else {
        format!("{n} followers")
    }
}
