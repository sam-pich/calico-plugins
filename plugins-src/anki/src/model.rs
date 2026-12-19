use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const SECONDS_PER_DAY: i64 = 86_400;
pub const MAX_UNDO_STACK: usize = 32;
pub const DEFAULT_LEARN_AHEAD_SECS: i64 = 20 * 60;
pub const MAX_ANSWER_TIME_MS: u32 = 60_000;
pub const ANKI_CONNECT_SETUP_URL: &str = "https://ankiweb.net/shared/info/2055492159";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SchedulerKind {
    #[default]
    Fsrs5,
    Sm2,
}

impl SchedulerKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Fsrs5 => "FSRS-5",
            Self::Sm2 => "SM-2",
        }
    }

    pub fn from_config(s: &str) -> Self {
        let lower = s.trim().to_ascii_lowercase();
        if lower == "sm2" || lower == "sm-2" {
            Self::Sm2
        } else {
            Self::Fsrs5
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NoteType {
    #[default]
    Basic,
    BasicReversed,
    Cloze,
    TypeIn,
}

impl NoteType {
    pub fn label(self) -> &'static str {
        match self {
            Self::Basic => "Basic",
            Self::BasicReversed => "Reversed",
            Self::Cloze => "Cloze",
            Self::TypeIn => "Type-In",
        }
    }

    pub fn short_badge(self) -> &'static str {
        match self {
            Self::Basic => "BASIC",
            Self::BasicReversed => "REV",
            Self::Cloze => "CLOZE",
            Self::TypeIn => "TYPE-IN",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Basic => Self::BasicReversed,
            Self::BasicReversed => Self::Cloze,
            Self::Cloze => Self::TypeIn,
            Self::TypeIn => Self::Basic,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CardState {
    #[default]
    New,
    Learning,
    Review,
    Relearning,
}

impl CardState {
    pub fn label(self) -> &'static str {
        match self {
            Self::New => "New",
            Self::Learning => "Learning",
            Self::Review => "Review",
            Self::Relearning => "Relearning",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum Rating {
    Again = 1,
    Hard = 2,
    Good = 3,
    Easy = 4,
}

impl Rating {
    pub fn as_u8(self) -> u8 {
        self as u8
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Again => "Again",
            Self::Hard => "Hard",
            Self::Good => "Good",
            Self::Easy => "Easy",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeckOptions {
    pub new_per_day: u32,
    pub reviews_per_day: u32,
    pub scheduler: SchedulerKind,
    pub desired_retention: f64,
    pub max_interval_days: u32,
    pub learning_steps: String,
    pub relearning_steps: String,
    pub graduating_interval_days: u32,
    pub easy_interval_days: u32,
    pub interval_modifier: f64,
    pub hard_multiplier: f64,
    pub easy_bonus: f64,
    pub lapse_new_interval: f64,
    pub leech_threshold: u32,
    pub auto_suspend_leeches: bool,
    pub bury_siblings: bool,
    pub show_timer: bool,
    pub show_furigana: bool,
}

impl Default for DeckOptions {
    fn default() -> Self {
        Self {
            new_per_day: 20,
            reviews_per_day: 200,
            scheduler: SchedulerKind::Fsrs5,
            desired_retention: 0.90,
            max_interval_days: 36_500,
            learning_steps: "1m 10m".into(),
            relearning_steps: "10m".into(),
            graduating_interval_days: 1,
            easy_interval_days: 4,
            interval_modifier: 1.0,
            hard_multiplier: 1.2,
            easy_bonus: 1.3,
            lapse_new_interval: 0.25,
            leech_threshold: 8,
            auto_suspend_leeches: false,
            bury_siblings: true,
            show_timer: true,
            show_furigana: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeckMeta {
    pub name: String,
    pub options: DeckOptions,
    #[serde(default)]
    pub remote_deck_id: Option<i64>,
    #[serde(default)]
    pub collapsed: bool,
}

impl DeckMeta {
    pub fn new(name: impl Into<String>, options: DeckOptions) -> Self {
        Self {
            name: name.into(),
            options,
            remote_deck_id: None,
            collapsed: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: u64,
    pub note_type: NoteType,
    pub deck: String,
    pub front: String,
    pub back: String,
    #[serde(default)]
    pub extra: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub marked: bool,
    #[serde(default)]
    pub remote_note_id: Option<i64>,
    pub created_epoch: i64,
}

impl Note {
    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t.eq_ignore_ascii_case(tag))
    }

    pub fn add_tag(&mut self, tag: &str) {
        let clean = tag.trim();
        if !clean.is_empty() && !self.has_tag(clean) {
            self.tags.push(clean.to_string());
        }
    }

    pub fn remove_tag(&mut self, tag: &str) {
        self.tags.retain(|t| !t.eq_ignore_ascii_case(tag));
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub id: u64,
    pub note_id: u64,
    pub deck: String,
    /// 0 = forward (or basic/type-in), 1 = reverse (for BasicReversed); for Cloze: 1-based ordinal (c1=1, c2=2...)
    pub ord: u16,
    pub state: CardState,
    /// Current learning/relearning step index
    #[serde(default)]
    pub step_index: u8,
    /// Due unix epoch seconds (for all states; New cards sort by ord/id)
    pub due_epoch: i64,
    /// Scheduled interval in days (0 when New or intraday Learning)
    #[serde(default)]
    pub interval_days: u32,
    /// SM-2 ease factor (default 2.5, min 1.3)
    #[serde(default = "default_ease")]
    pub ease: f64,
    /// FSRS-5 memory stability in days
    #[serde(default)]
    pub stability: f64,
    /// FSRS-5 difficulty in [1.0, 10.0]
    #[serde(default)]
    pub difficulty: f64,
    #[serde(default)]
    pub reps: u32,
    #[serde(default)]
    pub lapses: u32,
    #[serde(default)]
    pub last_review_epoch: Option<i64>,
    #[serde(default)]
    pub suspended: bool,
    /// Buried until end of local day index (epoch_secs / 86400); None = not buried
    #[serde(default)]
    pub buried_day: Option<i64>,
    /// 0 = none, 1=Red, 2=Orange, 3=Green, 4=Blue, 5=Pink, 6=Cyan, 7=Purple
    #[serde(default)]
    pub flag: u8,
    #[serde(default)]
    pub remote_card_id: Option<i64>,
}

fn default_ease() -> f64 {
    2.5
}

impl Card {
    pub fn new(id: u64, note_id: u64, deck: impl Into<String>, ord: u16, now_epoch: i64) -> Self {
        Self {
            id,
            note_id,
            deck: deck.into(),
            ord,
            state: CardState::New,
            step_index: 0,
            due_epoch: now_epoch,
            interval_days: 0,
            ease: 2.5,
            stability: 0.0,
            difficulty: 0.0,
            reps: 0,
            lapses: 0,
            last_review_epoch: None,
            suspended: false,
            buried_day: None,
            flag: 0,
            remote_card_id: None,
        }
    }

    pub fn is_buried_today(&self, today_day: i64) -> bool {
        self.buried_day.is_some_and(|d| d >= today_day)
    }

    pub fn is_mature(&self) -> bool {
        self.state == CardState::Review && self.interval_days >= 21
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RevLogEntry {
    pub id: u64,
    pub card_id: u64,
    pub deck: String,
    pub ts_epoch: i64,
    /// UTC day number (ts_epoch / 86400)
    pub day: i64,
    /// 1=Again, 2=Hard, 3=Good, 4=Easy
    pub rating: u8,
    pub state_before: CardState,
    pub interval_days: u32,
    pub duration_ms: u32,
    pub ease_or_stability: f64,
    #[serde(default)]
    pub was_cram: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum OutboxOp {
    AddNote {
        op_id: u64,
        note_id: u64,
        deck: String,
        note_type: NoteType,
        front: String,
        back: String,
        extra: String,
        tags: Vec<String>,
    },
    UpdateNoteFields {
        op_id: u64,
        note_id: u64,
        remote_note_id: Option<i64>,
        #[serde(default)]
        note_type: NoteType,
        front: String,
        back: String,
        extra: String,
    },
    SuspendCard {
        op_id: u64,
        card_id: u64,
        remote_card_id: Option<i64>,
        suspended: bool,
    },
    AddTags {
        op_id: u64,
        note_id: u64,
        remote_note_id: Option<i64>,
        tags: String,
    },
    RemoveTags {
        op_id: u64,
        note_id: u64,
        remote_note_id: Option<i64>,
        tags: String,
    },
    ReviewSync {
        op_id: u64,
        card_id: u64,
        remote_card_id: Option<i64>,
        #[serde(default)]
        state: CardState,
        rating: u8,
        due_epoch: i64,
        interval_days: u32,
        ease: u32, // ease * 1000 for integer JSON-RPC safety
        reps: u32,
        lapses: u32,
        flag: u8,
    },
    TriggerSync {
        op_id: u64,
    },
}

impl OutboxOp {
    pub fn op_id(&self) -> u64 {
        match self {
            Self::AddNote { op_id, .. }
            | Self::UpdateNoteFields { op_id, .. }
            | Self::SuspendCard { op_id, .. }
            | Self::AddTags { op_id, .. }
            | Self::RemoveTags { op_id, .. }
            | Self::ReviewSync { op_id, .. }
            | Self::TriggerSync { op_id } => *op_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UndoEntry {
    pub kind: String,
    pub card_before: Card,
    pub note_tags_before: Option<(u64, Vec<String>, bool)>, // (note_id, tags, marked)
    pub siblings_buried: Vec<(u64, Option<i64>)>,
    pub revlog_id_added: Option<u64>,
    pub outbox_ids_added: Vec<u64>,
    pub daily_new_delta: i32,
    pub daily_rev_delta: i32,
    pub session_studied_delta: i32,
    pub session_passed_delta: i32,
    pub prev_deck_name: String,
    pub prev_card_id: Option<u64>,
    #[serde(default)]
    pub was_cram_no_resched: bool,
    #[serde(default)]
    pub added_forgotten_today: bool,
    #[serde(default)]
    pub added_session_forgotten: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BrowserFilter {
    #[default]
    All,
    Due,
    New,
    Learn,
    Review,
    Suspended,
    Leech,
    Flagged,
}

impl BrowserFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Due => "Due",
            Self::New => "New",
            Self::Learn => "Lrn",
            Self::Review => "Rev",
            Self::Suspended => "Susp",
            Self::Leech => "Leech",
            Self::Flagged => "Flag",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BrowserSort {
    #[default]
    Due,
    Interval,
    Lapses,
    Newest,
}

impl BrowserSort {
    pub fn label(self) -> &'static str {
        match self {
            Self::Due => "Due",
            Self::Interval => "Ivl",
            Self::Lapses => "Lapses",
            Self::Newest => "Newest",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Due => Self::Interval,
            Self::Interval => Self::Lapses,
            Self::Lapses => Self::Newest,
            Self::Newest => Self::Due,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum InputTarget {
    #[default]
    None,
    TypeAnswer,
    BrowserSearch,
    CustomQuery,
    NewDeckName,
    NoteFront,
    NoteBack,
    NoteExtra,
    NoteTags,
    ImportData,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StudyOverlay {
    #[default]
    None,
    FlagPicker,
    CardInfo,
    LeechNotice,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Screen {
    #[default]
    Decks,
    Study,
    Finished,
    CustomStudy,
    Browser,
    NoteEditor,
    DeckOptions,
    Stats,
    Import,
    Setup,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyCounter {
    pub day: i64,
    pub reviewed: u32,
    pub passed: u32,
    pub new_by_deck: BTreeMap<String, u32>,
    pub rev_by_deck: BTreeMap<String, u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionStats {
    pub deck_label: String,
    pub studied: u32,
    pub passed: u32,
    pub total_ms: u64,
    pub forgotten_ids: Vec<u64>,
    pub is_cram: bool,
    pub reschedule: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteDraft {
    pub editing_note_id: Option<u64>,
    pub deck: String,
    pub note_type: NoteType,
    pub front: String,
    pub back: String,
    pub extra: String,
    pub tags: String,
    pub focused_field: u8, // 0=front, 1=back, 2=extra, 3=tags
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncState {
    pub last_sync_epoch: Option<i64>,
    pub last_status: String,
    pub last_error: Option<String>,
    #[serde(skip)]
    pub cursor_card_ids: Vec<i64>,
    pub cursor_offset: usize,
    pub qr_visible: bool,
    pub pending_reset_confirm: bool,
    pub last_pulled_cards: usize,
    pub last_pushed_ops: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppMeta {
    pub schema_version: u32,
    pub seeded: bool,
    pub next_note_id: u64,
    pub next_card_id: u64,
    pub next_revlog_id: u64,
    pub next_op_id: u64,
    pub decks: Vec<DeckMeta>,
    pub daily: DailyCounter,
    pub default_scheduler: SchedulerKind,
    pub default_retention: f64,
    pub cards_chunks: u32,
    pub notes_chunks: u32,
    pub revlog_chunks: u32,
    pub outbox_chunks: u32,
    pub sync: SyncState,
    #[serde(default)]
    pub custom_query: String,
    #[serde(default = "default_true")]
    pub custom_reschedule: bool,
    #[serde(default)]
    pub browser_query: String,
    #[serde(default)]
    pub browser_filter: BrowserFilter,
    #[serde(default)]
    pub browser_sort: BrowserSort,
    #[serde(default)]
    pub stats_deck_filter: Option<String>,
    #[serde(default)]
    pub import_url_mode: bool,
    #[serde(default)]
    pub import_deck: String,
    #[serde(default)]
    pub import_input: String,
    #[serde(default)]
    pub last_study_deck: Option<String>,
    #[serde(default)]
    pub streak_days_bonus: u32,
    #[serde(default)]
    pub forgotten_today_ids: BTreeSet<u64>,
}

fn default_true() -> bool {
    true
}

impl Default for AppMeta {
    fn default() -> Self {
        Self {
            schema_version: 1,
            seeded: false,
            next_note_id: 1,
            next_card_id: 1,
            next_revlog_id: 1,
            next_op_id: 1,
            decks: Vec::new(),
            daily: DailyCounter::default(),
            default_scheduler: SchedulerKind::Fsrs5,
            default_retention: 0.90,
            cards_chunks: 0,
            notes_chunks: 0,
            revlog_chunks: 0,
            outbox_chunks: 0,
            sync: SyncState::default(),
            custom_query: String::new(),
            custom_reschedule: true,
            browser_query: String::new(),
            browser_filter: BrowserFilter::All,
            browser_sort: BrowserSort::Due,
            stats_deck_filter: None,
            import_url_mode: false,
            import_deck: String::new(),
            import_input: String::new(),
            last_study_deck: None,
            streak_days_bonus: 0,
            forgotten_today_ids: BTreeSet::new(),
        }
    }
}

pub const FLAG_META: [(u8, &str, &str); 8] = [
    (0, "None", " "),
    (1, "Red", "F1"),
    (2, "Orange", "F2"),
    (3, "Green", "F3"),
    (4, "Blue", "F4"),
    (5, "Pink", "F5"),
    (6, "Cyan", "F6"),
    (7, "Purple", "F7"),
];

pub fn flag_glyph(flag: u8) -> &'static str {
    FLAG_META
        .iter()
        .find(|(id, _, _)| *id == flag)
        .map(|(_, _, g)| *g)
        .unwrap_or(" ")
}

pub fn flag_name(flag: u8) -> &'static str {
    FLAG_META
        .iter()
        .find(|(id, _, _)| *id == flag)
        .map(|(_, n, _)| *n)
        .unwrap_or("None")
}
