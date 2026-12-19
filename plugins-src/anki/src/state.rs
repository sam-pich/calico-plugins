use crate::anki_connect::{
    parse_json_deck_import, parse_tsv_import, run_sync_batch, HttpRequest, HttpResponse,
};
use crate::cloze::{extract_cloze_ordinals, strip_anki_markup};
use crate::model::{
    flag_name, AppMeta, BrowserFilter, BrowserSort, Card, CardState, DeckMeta, DeckOptions,
    InputTarget, Note, NoteDraft, NoteType, OutboxOp, Rating, RevLogEntry, SchedulerKind, Screen,
    SessionStats, StudyOverlay, UndoEntry, DEFAULT_LEARN_AHEAD_SECS, MAX_ANSWER_TIME_MS,
    MAX_UNDO_STACK, SECONDS_PER_DAY,
};
use crate::query::matches_query;
use crate::scheduler::{card_retrievability, preview_all, AllPreviews};
use crate::starter::seed_starter_collection;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeckTreeNode {
    pub full_name: String,
    pub display_name: String,
    pub depth: usize,
    pub has_children: bool,
    pub collapsed: bool,
    pub is_real_deck: bool,
    pub new_due: usize,
    pub learn_due: usize,
    pub rev_due: usize,
    pub total_cards: usize,
    pub mature_cards: usize,
    pub scheduler_label: String,
}

#[derive(Debug, Clone)]
pub struct AnalyticsSummary {
    pub scope_label: String,
    pub streak_days: u32,
    pub total_reviews: usize,
    pub true_retention_pct: f64,
    pub avg_retrievability_pct: f64,
    pub avg_secs_per_card: f64,
    pub today_minutes: f64,
    pub today_reviewed: u32,
    /// 84 entries (12 weeks x 7 days), oldest first, ending today.
    pub heatmap: Vec<u32>,
    /// 14 entries (today..today+13).
    pub forecast_14d: Vec<u32>,
    /// [new, learning, young, mature, suspended]
    pub maturity: [usize; 5],
    /// [again, hard, good, easy]
    pub ratings: [usize; 4],
}

pub struct AnkiRuntime {
    pub meta: AppMeta,
    pub notes: Vec<Note>,
    pub cards: Vec<Card>,
    pub revlog: Vec<RevLogEntry>,
    pub outbox: Vec<OutboxOp>,

    // Transient UI state (preserved in warm session cache across events)
    pub screen: Screen,
    pub deck_page: usize,
    pub browser_page: usize,
    pub selected_browser_card_id: Option<u64>,
    pub browser_show_inspector: bool,
    pub options_deck_name: String,
    pub pending_delete_deck: bool,
    pub active_study_deck: String,
    pub study_queue: Vec<u64>,
    pub current_card_id: Option<u64>,
    pub answer_revealed: bool,
    pub hints_revealed: bool,
    pub typed_answer: String,
    pub card_shown_epoch_ms: i64,
    pub study_overlay: StudyOverlay,
    pub study_leech_msg: Option<String>,
    pub session: SessionStats,
    pub undo_stack: Vec<UndoEntry>,
    pub note_draft: NoteDraft,
    pub new_deck_modal: bool,
    pub new_deck_draft: String,
    pub input_target: InputTarget,
    pub banner: Option<String>,
    pub collapsed_virtual: BTreeSet<String>,
}

impl AnkiRuntime {
    pub fn from_loaded(
        meta: AppMeta,
        notes: Vec<Note>,
        cards: Vec<Card>,
        revlog: Vec<RevLogEntry>,
        outbox: Vec<OutboxOp>,
        now_epoch_ms: i64,
    ) -> Self {
        let mut rt = Self {
            meta,
            notes,
            cards,
            revlog,
            outbox,
            screen: Screen::Decks,
            deck_page: 0,
            browser_page: 0,
            selected_browser_card_id: None,
            browser_show_inspector: false,
            options_deck_name: String::new(),
            pending_delete_deck: false,
            active_study_deck: String::new(),
            study_queue: Vec::new(),
            current_card_id: None,
            answer_revealed: false,
            hints_revealed: false,
            typed_answer: String::new(),
            card_shown_epoch_ms: now_epoch_ms,
            study_overlay: StudyOverlay::None,
            study_leech_msg: None,
            session: SessionStats::default(),
            undo_stack: Vec::new(),
            note_draft: NoteDraft::default(),
            new_deck_modal: false,
            new_deck_draft: String::new(),
            input_target: InputTarget::None,
            banner: None,
            collapsed_virtual: BTreeSet::new(),
        };
        rt.ensure_daily_rollover(now_epoch_ms / 1000);
        if !rt.meta.seeded && rt.cards.is_empty() && rt.meta.decks.is_empty() {
            seed_starter_collection(
                &mut rt.meta,
                &mut rt.notes,
                &mut rt.cards,
                &mut rt.revlog,
                now_epoch_ms / 1000,
            );
        }
        rt
    }

    pub fn apply_host_config(&mut self, scheduler_cfg: &str, retention_cfg: &str) {
        if !scheduler_cfg.trim().is_empty() {
            self.meta.default_scheduler = SchedulerKind::from_config(scheduler_cfg);
        }
        if let Ok(r) = retention_cfg.trim().parse::<f64>() {
            if r.is_finite() {
                self.meta.default_retention = r.clamp(0.70, 0.97);
            }
        }
    }

    /// Apply updated host config/secrets (e.g. after `/anki-signin` portal saves them),
    /// clear stale sync errors, and automatically run a handshake sync when `ankiconnect_url`
    /// is newly added or changed. Returns `true` so updated state persists to KV.
    #[allow(clippy::too_many_arguments)]
    pub fn handle_config_changed<FFetch>(
        &mut self,
        scheduler_cfg: &str,
        retention_cfg: &str,
        ankiconnect_url: &str,
        ankiconnect_key: &str,
        deck_filter: &str,
        now_epoch_ms: i64,
        fetch: FFetch,
    ) -> bool
    where
        FFetch: FnMut(&HttpRequest) -> HttpResponse,
    {
        self.apply_host_config(scheduler_cfg, retention_cfg);
        self.meta.sync.last_error = None;

        let new_url = ankiconnect_url.trim();
        let url_changed = new_url != self.meta.sync.last_configured_url.trim();
        self.meta.sync.last_configured_url = new_url.to_string();

        if !new_url.is_empty() && url_changed {
            self.sync_with_ankiconnect(
                new_url,
                ankiconnect_key,
                deck_filter,
                now_epoch_ms / 1000,
                fetch,
            );
            if self.meta.sync.last_error.is_none() {
                let msg = format!(
                    "Desktop Sync connected — synced! ({} pulled / {} pushed)",
                    self.meta.sync.last_pulled_cards, self.meta.sync.last_pushed_ops
                );
                self.meta.sync.last_status = msg.clone();
                self.banner = Some(msg);
            }
        } else if new_url.is_empty() && url_changed {
            let msg = "Desktop Sync turned off — using offline Kindle decks.".to_string();
            self.meta.sync.last_status = msg.clone();
            self.banner = Some(msg);
        } else {
            let msg = format!(
                "Defaults updated: {} · {:.0}% target retention.",
                self.meta.default_scheduler.label(),
                self.meta.default_retention * 100.0
            );
            self.banner = Some(msg);
        }
        true
    }

    pub fn ensure_daily_rollover(&mut self, now_epoch: i64) {
        let today = now_epoch / SECONDS_PER_DAY;
        if today > self.meta.daily.day {
            self.meta.daily.day = today;
            self.meta.daily.reviewed = 0;
            self.meta.daily.passed = 0;
            self.meta.daily.new_by_deck.clear();
            self.meta.daily.rev_by_deck.clear();
            self.meta.forgotten_today_ids.clear();
        }
    }

    pub fn find_note(&self, note_id: u64) -> Option<&Note> {
        self.notes.iter().find(|n| n.id == note_id)
    }

    pub fn find_note_mut(&mut self, note_id: u64) -> Option<&mut Note> {
        self.notes.iter_mut().find(|n| n.id == note_id)
    }

    pub fn find_card(&self, card_id: u64) -> Option<&Card> {
        self.cards.iter().find(|c| c.id == card_id)
    }

    pub fn find_card_mut(&mut self, card_id: u64) -> Option<&mut Card> {
        self.cards.iter_mut().find(|c| c.id == card_id)
    }

    pub fn deck_options(&self, deck_name: &str) -> DeckOptions {
        if let Some(dm) = self.meta.decks.iter().find(|d| d.name == deck_name) {
            return dm.options.clone();
        }
        // Check nearest ancestor
        let mut best: Option<&DeckMeta> = None;
        for dm in &self.meta.decks {
            if deck_name.starts_with(&format!("{}::", dm.name))
                && best.is_none_or(|b| dm.name.len() > b.name.len())
            {
                best = Some(dm);
            }
        }
        if let Some(dm) = best {
            return dm.options.clone();
        }
        DeckOptions {
            scheduler: self.meta.default_scheduler,
            desired_retention: self.meta.default_retention,
            ..DeckOptions::default()
        }
    }

    pub fn ensure_deck(&mut self, name: &str) {
        let clean = name.trim();
        if clean.is_empty() {
            return;
        }
        if !self.meta.decks.iter().any(|d| d.name == clean) {
            let opts = DeckOptions {
                scheduler: self.meta.default_scheduler,
                desired_retention: self.meta.default_retention,
                ..DeckOptions::default()
            };
            self.meta.decks.push(DeckMeta::new(clean, opts));
            self.meta.decks.sort_by(|a, b| a.name.cmp(&b.name));
        }
    }

    pub fn is_deck_collapsed(&self, full_name: &str) -> bool {
        if let Some(d) = self.meta.decks.iter().find(|d| d.name == full_name) {
            d.collapsed
        } else {
            self.collapsed_virtual.contains(full_name)
        }
    }

    pub fn toggle_deck_collapsed(&mut self, full_name: &str) {
        if let Some(d) = self.meta.decks.iter_mut().find(|d| d.name == full_name) {
            d.collapsed = !d.collapsed;
        } else if !self.collapsed_virtual.remove(full_name) {
            self.collapsed_virtual.insert(full_name.to_string());
        }
    }

    pub fn all_deck_names(&self) -> Vec<String> {
        let mut set = BTreeSet::new();
        for d in &self.meta.decks {
            set.insert(d.name.clone());
        }
        for c in &self.cards {
            set.insert(c.deck.clone());
        }
        set.into_iter().collect()
    }

    pub fn build_deck_tree(&self, now_epoch: i64) -> Vec<DeckTreeNode> {
        let today = now_epoch / SECONDS_PER_DAY;
        let mut all_paths: BTreeSet<String> = BTreeSet::new();
        let mut real_decks: BTreeSet<String> = BTreeSet::new();

        for d in &self.meta.decks {
            real_decks.insert(d.name.clone());
            add_ancestors(&d.name, &mut all_paths);
        }
        for c in &self.cards {
            real_decks.insert(c.deck.clone());
            add_ancestors(&c.deck, &mut all_paths);
        }

        // Compute direct leaf counts respecting deck daily limits
        let mut direct_new: BTreeMap<String, usize> = BTreeMap::new();
        let mut direct_lrn: BTreeMap<String, usize> = BTreeMap::new();
        let mut direct_rev: BTreeMap<String, usize> = BTreeMap::new();
        let mut direct_tot: BTreeMap<String, usize> = BTreeMap::new();
        let mut direct_mat: BTreeMap<String, usize> = BTreeMap::new();

        for c in &self.cards {
            *direct_tot.entry(c.deck.clone()).or_insert(0) += 1;
            if c.is_mature() {
                *direct_mat.entry(c.deck.clone()).or_insert(0) += 1;
            }
            if c.suspended || c.is_buried_today(today) {
                continue;
            }
            match c.state {
                CardState::New => *direct_new.entry(c.deck.clone()).or_insert(0) += 1,
                CardState::Learning | CardState::Relearning => {
                    if c.due_epoch <= now_epoch + DEFAULT_LEARN_AHEAD_SECS {
                        *direct_lrn.entry(c.deck.clone()).or_insert(0) += 1;
                    }
                }
                CardState::Review => {
                    if c.due_epoch <= now_epoch {
                        *direct_rev.entry(c.deck.clone()).or_insert(0) += 1;
                    }
                }
            }
        }

        // Apply per-deck daily caps
        let mut capped_new: BTreeMap<String, usize> = BTreeMap::new();
        let mut capped_rev: BTreeMap<String, usize> = BTreeMap::new();
        for dname in &real_decks {
            let opts = self.deck_options(dname);
            let used_new = *self.meta.daily.new_by_deck.get(dname).unwrap_or(&0) as usize;
            let used_rev = *self.meta.daily.rev_by_deck.get(dname).unwrap_or(&0) as usize;
            let rem_new = (opts.new_per_day as usize).saturating_sub(used_new);
            let rem_rev = (opts.reviews_per_day as usize).saturating_sub(used_rev);
            capped_new.insert(dname.clone(), (*direct_new.get(dname).unwrap_or(&0)).min(rem_new));
            capped_rev.insert(dname.clone(), (*direct_rev.get(dname).unwrap_or(&0)).min(rem_rev));
        }

        // Build visible flat tree, hiding descendants of collapsed nodes
        let sorted_paths: Vec<String> = all_paths.into_iter().collect();
        let mut out = Vec::new();
        for path in &sorted_paths {
            if is_hidden_by_ancestor(path, |anc| self.is_deck_collapsed(anc)) {
                continue;
            }
            let prefix = format!("{path}::");
            let has_children = sorted_paths.iter().any(|p| p.starts_with(&prefix));
            let depth = path.matches("::").count();
            let display_name = path.rsplit("::").next().unwrap_or(path).to_string();

            let mut new_due = 0usize;
            let mut learn_due = 0usize;
            let mut rev_due = 0usize;
            let mut total_cards = 0usize;
            let mut mature_cards = 0usize;
            for d in &real_decks {
                if d == path || d.starts_with(&prefix) {
                    new_due += *capped_new.get(d).unwrap_or(&0);
                    learn_due += *direct_lrn.get(d).unwrap_or(&0);
                    rev_due += *capped_rev.get(d).unwrap_or(&0);
                    total_cards += *direct_tot.get(d).unwrap_or(&0);
                    mature_cards += *direct_mat.get(d).unwrap_or(&0);
                }
            }
            let scheduler_label = if real_decks.contains(path) {
                self.deck_options(path).scheduler.label().to_string()
            } else {
                let mut seen_fsrs = false;
                let mut seen_sm2 = false;
                for d in &real_decks {
                    if d.starts_with(&prefix) {
                        match self.deck_options(d).scheduler {
                            SchedulerKind::Fsrs5 => seen_fsrs = true,
                            SchedulerKind::Sm2 => seen_sm2 = true,
                        }
                    }
                }
                match (seen_fsrs, seen_sm2) {
                    (true, true) => "MIXED".to_string(),
                    (false, true) => "SM-2".to_string(),
                    _ => self.deck_options(path).scheduler.label().to_string(),
                }
            };
            out.push(DeckTreeNode {
                full_name: path.clone(),
                display_name,
                depth,
                has_children,
                collapsed: self.is_deck_collapsed(path),
                is_real_deck: real_decks.contains(path),
                new_due,
                learn_due,
                rev_due,
                total_cards,
                mature_cards,
                scheduler_label,
            });
        }
        out
    }

    pub fn deck_matches_prefix(card_deck: &str, deck_filter: &str) -> bool {
        if deck_filter.is_empty() || deck_filter == "*" {
            return true;
        }
        card_deck == deck_filter || card_deck.starts_with(&format!("{deck_filter}::"))
    }

    pub fn start_study_deck(&mut self, deck_name: &str, now_epoch_ms: i64) -> bool {
        let now = now_epoch_ms / 1000;
        let today = now / SECONDS_PER_DAY;
        self.ensure_daily_rollover(now);
        self.active_study_deck = deck_name.to_string();
        self.meta.last_study_deck = Some(deck_name.to_string());
        self.session = SessionStats {
            deck_label: deck_name.to_string(),
            is_cram: false,
            reschedule: true,
            ..SessionStats::default()
        };
        self.rebuild_study_queue(now, today);
        self.advance_to_next_card(now_epoch_ms);
        if self.current_card_id.is_some() {
            self.screen = Screen::Study;
            self.banner = None;
            true
        } else {
            self.screen = Screen::Finished;
            false
        }
    }

    pub fn rebuild_study_queue(&mut self, now_epoch: i64, today_day: i64) {
        if self.session.is_cram {
            return;
        }
        let mut lrn = Vec::new();
        let mut rev = Vec::new();
        let mut new_c = Vec::new();

        let mut per_deck_new_used: BTreeMap<String, usize> = BTreeMap::new();
        let mut per_deck_rev_used: BTreeMap<String, usize> = BTreeMap::new();
        for (d, &n) in &self.meta.daily.new_by_deck {
            per_deck_new_used.insert(d.clone(), n as usize);
        }
        for (d, &n) in &self.meta.daily.rev_by_deck {
            per_deck_rev_used.insert(d.clone(), n as usize);
        }

        let mut sorted: Vec<&Card> = self
            .cards
            .iter()
            .filter(|c| Self::deck_matches_prefix(&c.deck, &self.active_study_deck))
            .filter(|c| !c.suspended && !c.is_buried_today(today_day))
            .collect();
        sorted.sort_by_key(|c| (c.due_epoch, c.id));

        for c in sorted {
            let opts = self.deck_options(&c.deck);
            match c.state {
                CardState::Learning | CardState::Relearning => {
                    if c.due_epoch <= now_epoch + DEFAULT_LEARN_AHEAD_SECS {
                        lrn.push(c.id);
                    }
                }
                CardState::Review => {
                    let used = per_deck_rev_used.entry(c.deck.clone()).or_insert(0);
                    if c.due_epoch <= now_epoch && *used < opts.reviews_per_day as usize {
                        *used += 1;
                        rev.push(c.id);
                    }
                }
                CardState::New => {
                    let used = per_deck_new_used.entry(c.deck.clone()).or_insert(0);
                    if *used < opts.new_per_day as usize {
                        *used += 1;
                        new_c.push(c.id);
                    }
                }
            }
        }
        let mut queue = Vec::with_capacity(lrn.len() + rev.len() + new_c.len());
        queue.extend(lrn);
        queue.extend(rev);
        queue.extend(new_c);
        self.study_queue = queue;
    }

    pub fn study_counts(&self, now_epoch: i64) -> (usize, usize, usize) {
        let mut n = 0usize;
        let mut l = 0usize;
        let mut r = 0usize;
        for &cid in &self.study_queue {
            if let Some(c) = self.find_card(cid) {
                match c.state {
                    CardState::New => n += 1,
                    CardState::Learning | CardState::Relearning => l += 1,
                    CardState::Review => r += 1,
                }
            }
        }
        // Include current card
        if let Some(cid) = self.current_card_id {
            if !self.study_queue.contains(&cid) {
                if let Some(c) = self.find_card(cid) {
                    if c.due_epoch <= now_epoch + DEFAULT_LEARN_AHEAD_SECS
                        || c.state == CardState::New
                        || self.session.is_cram
                    {
                        match c.state {
                            CardState::New => n += 1,
                            CardState::Learning | CardState::Relearning => l += 1,
                            CardState::Review => r += 1,
                        }
                    }
                }
            }
        }
        (n, l, r)
    }

    pub fn advance_to_next_card(&mut self, now_epoch_ms: i64) {
        let now = now_epoch_ms / 1000;
        let today = now / SECONDS_PER_DAY;
        self.answer_revealed = false;
        self.hints_revealed = false;
        self.typed_answer.clear();
        self.study_overlay = StudyOverlay::None;
        self.study_leech_msg = None;

        while !self.study_queue.is_empty() {
            let cid = self.study_queue.remove(0);
            let valid = self.find_card(cid).is_some_and(|c| {
                !c.suspended && (self.session.is_cram || !c.is_buried_today(today))
            });
            if valid {
                self.current_card_id = Some(cid);
                self.card_shown_epoch_ms = now_epoch_ms;
                let is_type = self
                    .find_card(cid)
                    .and_then(|c| self.find_note(c.note_id))
                    .is_some_and(|n| n.note_type == NoteType::TypeIn);
                self.input_target = if is_type {
                    InputTarget::TypeAnswer
                } else {
                    InputTarget::None
                };
                return;
            }
        }

        // In normal mode, re-check if any learning cards entered the learn-ahead window
        if !self.session.is_cram {
            self.rebuild_study_queue(now, today);
            if !self.study_queue.is_empty() {
                let cid = self.study_queue.remove(0);
                self.current_card_id = Some(cid);
                self.card_shown_epoch_ms = now_epoch_ms;
                self.input_target = InputTarget::None;
                return;
            }
        }

        self.current_card_id = None;
        self.input_target = InputTarget::None;
        self.screen = Screen::Finished;
    }

    pub fn current_previews(&self, now_epoch: i64) -> Option<AllPreviews> {
        let cid = self.current_card_id?;
        let card = self.find_card(cid)?;
        let opts = self.deck_options(&card.deck);
        Some(preview_all(card, &opts, now_epoch))
    }

    pub fn start_custom_study(
        &mut self,
        label: &str,
        ids: Vec<u64>,
        reschedule: bool,
        now_epoch_ms: i64,
    ) -> bool {
        if ids.is_empty() {
            self.banner = Some(format!("No cards matched: {label}"));
            return false;
        }
        self.active_study_deck = label.to_string();
        self.study_queue = ids;
        self.session = SessionStats {
            deck_label: label.to_string(),
            is_cram: true,
            reschedule,
            ..SessionStats::default()
        };
        self.advance_to_next_card(now_epoch_ms);
        self.screen = if self.current_card_id.is_some() {
            Screen::Study
        } else {
            Screen::Finished
        };
        self.banner = None;
        true
    }

    pub fn start_custom_preset(&mut self, preset: &str, now_epoch_ms: i64) -> bool {
        let now = now_epoch_ms / 1000;
        let today = now / SECONDS_PER_DAY;
        let resched = self.meta.custom_reschedule;
        match preset {
            "ahead_1d" => {
                let ids: Vec<u64> = self
                    .cards
                    .iter()
                    .filter(|c| !c.suspended && !c.is_buried_today(today))
                    .filter(|c| c.state != CardState::New && c.due_epoch <= now + SECONDS_PER_DAY)
                    .map(|c| c.id)
                    .collect();
                self.start_custom_study("Ahead (+1 Day)", ids, resched, now_epoch_ms)
            }
            "ahead_3d" => {
                let ids: Vec<u64> = self
                    .cards
                    .iter()
                    .filter(|c| !c.suspended && !c.is_buried_today(today))
                    .filter(|c| c.state != CardState::New && c.due_epoch <= now + 3 * SECONDS_PER_DAY)
                    .map(|c| c.id)
                    .collect();
                self.start_custom_study("Ahead (+3 Days)", ids, resched, now_epoch_ms)
            }
            "forgotten" => {
                let ids: Vec<u64> = self
                    .cards
                    .iter()
                    .filter(|c| !c.suspended)
                    .filter(|c| {
                        self.meta.forgotten_today_ids.contains(&c.id)
                            || self.session.forgotten_ids.contains(&c.id)
                            || c.state == CardState::Relearning
                    })
                    .map(|c| c.id)
                    .collect();
                self.start_custom_study("Today's Forgotten", ids, resched, now_epoch_ms)
            }
            "flagged" => {
                let ids: Vec<u64> = self
                    .cards
                    .iter()
                    .filter(|c| !c.suspended && c.flag > 0)
                    .map(|c| c.id)
                    .collect();
                self.start_custom_study("Flagged Cards", ids, resched, now_epoch_ms)
            }
            "leeches" => {
                let ids: Vec<u64> = self
                    .cards
                    .iter()
                    .filter(|c| !c.suspended)
                    .filter(|c| {
                        let th = self.deck_options(&c.deck).leech_threshold;
                        c.lapses >= th
                            || self.find_note(c.note_id).is_some_and(|n| n.has_tag("leech"))
                    })
                    .map(|c| c.id)
                    .collect();
                self.start_custom_study("Practice Leeches", ids, resched, now_epoch_ms)
            }
            "query" => {
                let q = self.meta.custom_query.clone();
                let ids = self.query_card_ids(&q, now);
                let lbl = if q.trim().is_empty() {
                    "Custom Query".into()
                } else {
                    format!("Query: {}", truncate_chars(q.trim(), 24))
                };
                self.start_custom_study(&lbl, ids, resched, now_epoch_ms)
            }
            _ => false,
        }
    }

    pub fn query_card_ids(&self, query: &str, now_epoch: i64) -> Vec<u64> {
        let today = now_epoch / SECONDS_PER_DAY;
        self.cards
            .iter()
            .filter(|c| {
                let Some(n) = self.find_note(c.note_id) else {
                    return false;
                };
                let th = self.deck_options(&c.deck).leech_threshold;
                matches_query(query, c, n, now_epoch, today, th)
            })
            .map(|c| c.id)
            .collect()
    }

    pub fn answer_current(&mut self, rating: Rating, now_epoch_ms: i64) -> bool {
        let Some(cid) = self.current_card_id else {
            return false;
        };
        let now = now_epoch_ms / 1000;
        let today = now / SECONDS_PER_DAY;
        self.ensure_daily_rollover(now);

        let elapsed_ms = now_epoch_ms
            .saturating_sub(self.card_shown_epoch_ms)
            .clamp(500, i64::from(MAX_ANSWER_TIME_MS)) as u32;

        let Some(card_before) = self.find_card(cid).cloned() else {
            return false;
        };
        let opts = self.deck_options(&card_before.deck);
        let note_before = self
            .find_note(card_before.note_id)
            .map(|n| (n.id, n.tags.clone(), n.marked));

        let is_cram_no_resched = self.session.is_cram && !self.session.reschedule;
        let mut siblings_buried = Vec::new();
        let mut outbox_ids_added = Vec::new();
        let revlog_id_added;
        let mut daily_new_delta = 0i32;
        let mut daily_rev_delta = 0i32;
        let mut leech_triggered = false;
        let mut leech_auto_susp = false;
        let mut added_forgotten_today = false;
        let mut added_session_forgotten = false;

        if is_cram_no_resched {
            // Pure cram preview: do not alter due date or SRS parameters!
            if rating == Rating::Again {
                self.study_queue.push(cid);
                if !self.session.forgotten_ids.contains(&cid) {
                    self.session.forgotten_ids.push(cid);
                    added_session_forgotten = true;
                }
            }
            self.session.studied = self.session.studied.saturating_add(1);
            if rating != Rating::Again {
                self.session.passed = self.session.passed.saturating_add(1);
            }
            self.session.total_ms = self.session.total_ms.saturating_add(u64::from(elapsed_ms));

            // Still log review as cram so user sees time studied
            let rid = self.meta.next_revlog_id;
            self.meta.next_revlog_id += 1;
            revlog_id_added = Some(rid);
            self.revlog.push(RevLogEntry {
                id: rid,
                card_id: cid,
                deck: card_before.deck.clone(),
                ts_epoch: now,
                day: today,
                rating: rating.as_u8(),
                state_before: card_before.state,
                interval_days: card_before.interval_days,
                duration_ms: elapsed_ms,
                ease_or_stability: if opts.scheduler == SchedulerKind::Fsrs5 {
                    card_before.stability
                } else {
                    card_before.ease
                },
                was_cram: true,
            });
        } else {
            let outcome = preview_all(&card_before, &opts, now).get(rating).clone();
            let mut updated = outcome.card;

            // Leech detection (deduplicated: only tag & queue AddTags if not already tagged `leech`)
            if outcome.is_lapse && updated.lapses >= opts.leech_threshold.max(1) {
                leech_triggered = true;
                let leech_note_info = self.find_note_mut(updated.note_id).and_then(|n| {
                    if n.has_tag("leech") {
                        None
                    } else {
                        n.add_tag("leech");
                        Some((n.id, n.remote_note_id))
                    }
                });
                if let Some((nid, remote_nid)) = leech_note_info {
                    let op_id = self.meta.next_op_id;
                    self.meta.next_op_id += 1;
                    outbox_ids_added.push(op_id);
                    self.outbox.push(OutboxOp::AddTags {
                        op_id,
                        note_id: nid,
                        remote_note_id: remote_nid,
                        tags: "leech".into(),
                    });
                }
                if opts.auto_suspend_leeches && !updated.suspended {
                    updated.suspended = true;
                    leech_auto_susp = true;
                    let op_id = self.meta.next_op_id;
                    self.meta.next_op_id += 1;
                    outbox_ids_added.push(op_id);
                    self.outbox.push(OutboxOp::SuspendCard {
                        op_id,
                        card_id: updated.id,
                        remote_card_id: updated.remote_card_id,
                        suspended: true,
                    });
                }
            }

            // Write updated card
            if let Some(slot) = self.find_card_mut(cid) {
                *slot = updated.clone();
            }

            // Track daily counters
            self.meta.daily.reviewed = self.meta.daily.reviewed.saturating_add(1);
            if rating != Rating::Again {
                self.meta.daily.passed = self.meta.daily.passed.saturating_add(1);
            } else {
                added_forgotten_today = self.meta.forgotten_today_ids.insert(cid);
                if !self.session.forgotten_ids.contains(&cid) {
                    self.session.forgotten_ids.push(cid);
                    added_session_forgotten = true;
                }
            }
            if card_before.state == CardState::New {
                *self
                    .meta
                    .daily
                    .new_by_deck
                    .entry(card_before.deck.clone())
                    .or_insert(0) += 1;
                daily_new_delta = 1;
            } else if card_before.state == CardState::Review {
                *self
                    .meta
                    .daily
                    .rev_by_deck
                    .entry(card_before.deck.clone())
                    .or_insert(0) += 1;
                daily_rev_delta = 1;
            }

            self.session.studied = self.session.studied.saturating_add(1);
            if rating != Rating::Again {
                self.session.passed = self.session.passed.saturating_add(1);
            }
            self.session.total_ms = self.session.total_ms.saturating_add(u64::from(elapsed_ms));

            // Sibling burying (same note_id, different card_id)
            if opts.bury_siblings && !self.session.is_cram {
                let target_note = updated.note_id;
                for other in &mut self.cards {
                    if other.note_id == target_note
                        && other.id != cid
                        && !other.suspended
                        && !other.is_buried_today(today)
                    {
                        siblings_buried.push((other.id, other.buried_day));
                        other.buried_day = Some(today);
                    }
                }
            }

            // Re-queue intraday learning/relearning cards inside the same session
            if matches!(updated.state, CardState::Learning | CardState::Relearning)
                && !updated.suspended
                && updated.due_epoch <= now + DEFAULT_LEARN_AHEAD_SECS
            {
                let pos = if rating == Rating::Again {
                    1.min(self.study_queue.len())
                } else {
                    3.min(self.study_queue.len())
                };
                self.study_queue.insert(pos, cid);
            }

            // Log review entry
            let rid = self.meta.next_revlog_id;
            self.meta.next_revlog_id += 1;
            revlog_id_added = Some(rid);
            self.revlog.push(RevLogEntry {
                id: rid,
                card_id: cid,
                deck: updated.deck.clone(),
                ts_epoch: now,
                day: today,
                rating: rating.as_u8(),
                state_before: card_before.state,
                interval_days: updated.interval_days,
                duration_ms: elapsed_ms,
                ease_or_stability: if opts.scheduler == SchedulerKind::Fsrs5 {
                    updated.stability
                } else {
                    updated.ease
                },
                was_cram: self.session.is_cram,
            });

            // Queue AnkiConnect review sync outbox op
            let op_id = self.meta.next_op_id;
            self.meta.next_op_id += 1;
            outbox_ids_added.push(op_id);
            self.outbox.push(OutboxOp::ReviewSync {
                op_id,
                card_id: updated.id,
                remote_card_id: updated.remote_card_id,
                state: updated.state,
                rating: rating.as_u8(),
                due_epoch: updated.due_epoch,
                interval_days: updated.interval_days,
                ease: (updated.ease * 1000.0).round() as u32,
                reps: updated.reps,
                lapses: updated.lapses,
                flag: updated.flag,
            });
        }

        self.push_undo(UndoEntry {
            kind: format!("Rate {}", rating.label()),
            card_before,
            note_tags_before: note_before,
            siblings_buried,
            revlog_id_added,
            outbox_ids_added,
            daily_new_delta,
            daily_rev_delta,
            session_studied_delta: 1,
            session_passed_delta: i32::from(rating != Rating::Again),
            prev_deck_name: self.active_study_deck.clone(),
            prev_card_id: Some(cid),
            was_cram_no_resched: is_cram_no_resched,
            added_forgotten_today,
            added_session_forgotten,
        });

        self.advance_to_next_card(now_epoch_ms);
        if leech_triggered {
            let msg = if leech_auto_susp {
                "Leech detected — tagged 'leech' & auto-suspended!"
            } else {
                "Leech detected — tagged 'leech' (consider rewriting or suspending)."
            };
            self.study_leech_msg = Some(msg.into());
            self.banner = Some(msg.into());
        }
        true
    }

    fn push_undo(&mut self, entry: UndoEntry) {
        self.undo_stack.push(entry);
        if self.undo_stack.len() > MAX_UNDO_STACK {
            self.undo_stack.remove(0);
        }
    }

    pub fn undo(&mut self, now_epoch_ms: i64) -> bool {
        let Some(entry) = self.undo_stack.pop() else {
            self.banner = Some("Nothing to undo.".into());
            return false;
        };

        // Restore card
        let cid = entry.card_before.id;
        if let Some(slot) = self.find_card_mut(cid) {
            *slot = entry.card_before.clone();
        } else {
            self.cards.push(entry.card_before.clone());
        }

        // Restore note tags / marked
        if let Some((nid, tags, marked)) = entry.note_tags_before {
            if let Some(n) = self.find_note_mut(nid) {
                n.tags = tags;
                n.marked = marked;
            }
        }

        // Restore buried siblings
        for (sid, prev_buried) in entry.siblings_buried {
            if let Some(s) = self.find_card_mut(sid) {
                s.buried_day = prev_buried;
            }
        }

        // Remove revlog entry (only revert daily counters if NOT pure cram preview!)
        if let Some(rid) = entry.revlog_id_added {
            self.revlog.retain(|r| r.id != rid);
            if !entry.was_cram_no_resched {
                self.meta.daily.reviewed = self.meta.daily.reviewed.saturating_sub(1);
                if entry.session_passed_delta > 0 {
                    self.meta.daily.passed = self.meta.daily.passed.saturating_sub(1);
                }
            }
        }
        if entry.added_forgotten_today {
            self.meta.forgotten_today_ids.remove(&cid);
        }
        if entry.added_session_forgotten {
            self.session.forgotten_ids.retain(|&id| id != cid);
        }
        if !entry.prev_deck_name.is_empty() {
            self.active_study_deck = entry.prev_deck_name.clone();
        }

        // Remove outbox ops
        if !entry.outbox_ids_added.is_empty() {
            self.outbox
                .retain(|o| !entry.outbox_ids_added.contains(&o.op_id()));
        }

        // Revert daily per-deck counters
        if entry.daily_new_delta > 0 {
            if let Some(v) = self.meta.daily.new_by_deck.get_mut(&entry.card_before.deck) {
                *v = v.saturating_sub(entry.daily_new_delta as u32);
            }
        }
        if entry.daily_rev_delta > 0 {
            if let Some(v) = self.meta.daily.rev_by_deck.get_mut(&entry.card_before.deck) {
                *v = v.saturating_sub(entry.daily_rev_delta as u32);
            }
        }
        self.session.studied = self
            .session
            .studied
            .saturating_sub(entry.session_studied_delta.max(0) as u32);
        self.session.passed = self
            .session
            .passed
            .saturating_sub(entry.session_passed_delta.max(0) as u32);

        // Remove duplicate queue entries of undone card & bring it right back to front
        if let Some(cur) = self.current_card_id {
            if cur != cid && !self.study_queue.contains(&cur) {
                self.study_queue.insert(0, cur);
            }
        }
        self.study_queue.retain(|&id| id != cid);
        self.current_card_id = Some(cid);
        self.answer_revealed = false;
        self.hints_revealed = false;
        self.typed_answer.clear();
        self.study_overlay = StudyOverlay::None;
        self.card_shown_epoch_ms = now_epoch_ms;
        if self.screen == Screen::Finished || self.screen == Screen::Decks {
            self.screen = Screen::Study;
        }
        self.banner = Some(format!("Undid: {}", entry.kind));
        true
    }

    pub fn set_card_flag(&mut self, card_id: u64, flag: u8, from_study: bool) -> bool {
        let Some(before) = self.find_card(card_id).cloned() else {
            return false;
        };
        let clamped = flag.min(7);
        if let Some(c) = self.find_card_mut(card_id) {
            c.flag = clamped;
        }
        let op_id = self.meta.next_op_id;
        self.meta.next_op_id += 1;
        let outbox_ids_added = vec![op_id];
        self.outbox.push(OutboxOp::ReviewSync {
            op_id,
            card_id: before.id,
            remote_card_id: before.remote_card_id,
            state: before.state,
            rating: 0,
            due_epoch: before.due_epoch,
            interval_days: before.interval_days,
            ease: (before.ease * 1000.0).round() as u32,
            reps: before.reps,
            lapses: before.lapses,
            flag: clamped,
        });
        if from_study {
            self.push_undo(UndoEntry {
                kind: format!("Flag {}", flag_name(clamped)),
                card_before: before,
                note_tags_before: None,
                siblings_buried: Vec::new(),
                revlog_id_added: None,
                outbox_ids_added,
                daily_new_delta: 0,
                daily_rev_delta: 0,
                session_studied_delta: 0,
                session_passed_delta: 0,
                prev_deck_name: self.active_study_deck.clone(),
                prev_card_id: Some(card_id),
                was_cram_no_resched: false,
                added_forgotten_today: false,
                added_session_forgotten: false,
            });
        }
        self.study_overlay = StudyOverlay::None;
        self.banner = Some(if clamped == 0 {
            "Flag cleared.".into()
        } else {
            format!("Flag set: {}", flag_name(clamped))
        });
        true
    }

    pub fn toggle_mark_card(&mut self, card_id: u64, from_study: bool) -> bool {
        let Some(before) = self.find_card(card_id).cloned() else {
            return false;
        };
        let note_before = self
            .find_note(before.note_id)
            .map(|n| (n.id, n.tags.clone(), n.marked));
        let (now_marked, remote_nid, nid) = match self.find_note_mut(before.note_id) {
            Some(n) => {
                n.marked = !n.marked;
                if n.marked {
                    n.add_tag("marked");
                } else {
                    n.remove_tag("marked");
                }
                (n.marked, n.remote_note_id, n.id)
            }
            None => return false,
        };
        let op_id = self.meta.next_op_id;
        self.meta.next_op_id += 1;
        let outbox_ids_added = vec![op_id];
        self.outbox.push(if now_marked {
            OutboxOp::AddTags {
                op_id,
                note_id: nid,
                remote_note_id: remote_nid,
                tags: "marked".into(),
            }
        } else {
            OutboxOp::RemoveTags {
                op_id,
                note_id: nid,
                remote_note_id: remote_nid,
                tags: "marked".into(),
            }
        });
        if from_study {
            self.push_undo(UndoEntry {
                kind: if now_marked { "Mark" } else { "Unmark" }.into(),
                card_before: before,
                note_tags_before: note_before,
                siblings_buried: Vec::new(),
                revlog_id_added: None,
                outbox_ids_added,
                daily_new_delta: 0,
                daily_rev_delta: 0,
                session_studied_delta: 0,
                session_passed_delta: 0,
                prev_deck_name: self.active_study_deck.clone(),
                prev_card_id: Some(card_id),
                was_cram_no_resched: false,
                added_forgotten_today: false,
                added_session_forgotten: false,
            });
        }
        self.banner = Some(if now_marked {
            "Note marked ★".into()
        } else {
            "Mark removed.".into()
        });
        true
    }

    pub fn bury_current_card(&mut self, now_epoch_ms: i64) -> bool {
        let Some(cid) = self.current_card_id else {
            return false;
        };
        let today = (now_epoch_ms / 1000) / SECONDS_PER_DAY;
        let Some(before) = self.find_card(cid).cloned() else {
            return false;
        };
        if let Some(c) = self.find_card_mut(cid) {
            c.buried_day = Some(today);
        }
        self.push_undo(UndoEntry {
            kind: "Bury Card".into(),
            card_before: before,
            note_tags_before: None,
            siblings_buried: Vec::new(),
            revlog_id_added: None,
            outbox_ids_added: Vec::new(),
            daily_new_delta: 0,
            daily_rev_delta: 0,
            session_studied_delta: 0,
            session_passed_delta: 0,
            prev_deck_name: self.active_study_deck.clone(),
            prev_card_id: Some(cid),
            was_cram_no_resched: false,
            added_forgotten_today: false,
            added_session_forgotten: false,
        });
        self.advance_to_next_card(now_epoch_ms);
        self.banner = Some("Card buried until tomorrow.".into());
        true
    }

    pub fn toggle_suspend_card(
        &mut self,
        card_id: u64,
        from_study: bool,
        now_epoch_ms: i64,
    ) -> bool {
        let Some(before) = self.find_card(card_id).cloned() else {
            return false;
        };
        let now_susp = !before.suspended;
        if let Some(c) = self.find_card_mut(card_id) {
            c.suspended = now_susp;
        }
        let op_id = self.meta.next_op_id;
        self.meta.next_op_id += 1;
        let outbox_ids_added = vec![op_id];
        self.outbox.push(OutboxOp::SuspendCard {
            op_id,
            card_id: before.id,
            remote_card_id: before.remote_card_id,
            suspended: now_susp,
        });
        if from_study {
            self.push_undo(UndoEntry {
                kind: if now_susp { "Suspend" } else { "Unsuspend" }.into(),
                card_before: before,
                note_tags_before: None,
                siblings_buried: Vec::new(),
                revlog_id_added: None,
                outbox_ids_added,
                daily_new_delta: 0,
                daily_rev_delta: 0,
                session_studied_delta: 0,
                session_passed_delta: 0,
                prev_deck_name: self.active_study_deck.clone(),
                prev_card_id: Some(card_id),
                was_cram_no_resched: false,
                added_forgotten_today: false,
                added_session_forgotten: false,
            });
            if now_susp && self.current_card_id == Some(card_id) {
                self.advance_to_next_card(now_epoch_ms);
            }
        }
        self.banner = Some(if now_susp {
            "Card suspended.".into()
        } else {
            "Card unsuspended.".into()
        });
        true
    }

    pub fn reset_card_to_new(&mut self, card_id: u64, now_epoch: i64) -> bool {
        let Some(c) = self.find_card_mut(card_id) else {
            return false;
        };
        c.state = CardState::New;
        c.step_index = 0;
        c.interval_days = 0;
        c.stability = 0.0;
        c.difficulty = 0.0;
        c.ease = 2.5;
        c.reps = 0;
        c.lapses = 0;
        c.last_review_epoch = None;
        c.due_epoch = now_epoch;
        c.suspended = false;
        c.buried_day = None;
        self.banner = Some("Card reset to New.".into());
        true
    }

    pub fn delete_card(&mut self, card_id: u64) -> bool {
        let Some(pos) = self.cards.iter().position(|c| c.id == card_id) else {
            return false;
        };
        let removed = self.cards.remove(pos);
        self.study_queue.retain(|&id| id != card_id);
        self.undo_stack.retain(|u| u.card_before.id != card_id);
        self.meta.forgotten_today_ids.remove(&card_id);
        self.session.forgotten_ids.retain(|&id| id != card_id);
        if self.current_card_id == Some(card_id) {
            self.current_card_id = None;
            self.answer_revealed = false;
        }
        if self.selected_browser_card_id == Some(card_id) {
            self.selected_browser_card_id = None;
            self.browser_show_inspector = false;
        }
        // Clean orphaned note if no cards remain
        if !self.cards.iter().any(|c| c.note_id == removed.note_id) {
            self.notes.retain(|n| n.id != removed.note_id);
        }
        self.clamp_pages();
        self.banner = Some("Card deleted.".into());
        true
    }

    fn clamp_pages(&mut self) {
        let now = self.meta.daily.day.saturating_mul(SECONDS_PER_DAY);
        let deck_pages = self.build_deck_tree(now).len().max(1).div_ceil(8);
        self.deck_page = self.deck_page.min(deck_pages.saturating_sub(1));
        let browser_pages = self.filtered_browser_cards(now).len().max(1).div_ceil(7);
        self.browser_page = self.browser_page.min(browser_pages.saturating_sub(1));
    }

    pub fn preview_note_card_count(draft: &NoteDraft) -> usize {
        match draft.note_type {
            NoteType::Basic | NoteType::TypeIn => 1,
            NoteType::BasicReversed => 2,
            NoteType::Cloze => extract_cloze_ordinals(&draft.front).len().max(1),
        }
    }

    pub fn open_new_note(&mut self, preferred_deck: Option<&str>) {
        let deck = preferred_deck
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| self.meta.decks.first().map(|d| d.name.clone()))
            .unwrap_or_else(|| "Default".into());
        self.note_draft = NoteDraft {
            editing_note_id: None,
            deck,
            note_type: NoteType::Basic,
            front: String::new(),
            back: String::new(),
            extra: String::new(),
            tags: String::new(),
            focused_field: 0,
        };
        self.input_target = InputTarget::NoteFront;
        self.screen = Screen::NoteEditor;
        self.banner = None;
    }

    pub fn open_edit_note(&mut self, note_id: u64) -> bool {
        let Some(n) = self.find_note(note_id).cloned() else {
            return false;
        };
        self.note_draft = NoteDraft {
            editing_note_id: Some(n.id),
            deck: n.deck,
            note_type: n.note_type,
            front: n.front,
            back: n.back,
            extra: n.extra,
            tags: n.tags.join(" "),
            focused_field: 0,
        };
        self.input_target = InputTarget::NoteFront;
        self.screen = Screen::NoteEditor;
        self.browser_show_inspector = false;
        self.banner = None;
        true
    }

    pub fn save_note_draft(&mut self, now_epoch: i64) -> bool {
        let front = self.note_draft.front.trim().to_string();
        if front.is_empty() {
            self.banner = Some("Front / Text cannot be empty.".into());
            return false;
        }
        let deck = self.note_draft.deck.trim().to_string();
        let target_deck = if deck.is_empty() {
            "Default".to_string()
        } else {
            deck
        };
        self.ensure_deck(&target_deck);
        let back = self.note_draft.back.trim().to_string();
        let extra = self.note_draft.extra.trim().to_string();
        let tags: Vec<String> = self
            .note_draft
            .tags
            .split_whitespace()
            .map(ToOwned::to_owned)
            .collect();
        let nt = self.note_draft.note_type;

        if let Some(nid) = self.note_draft.editing_note_id {
            let remote_nid = if let Some(n) = self.find_note_mut(nid) {
                n.deck = target_deck.clone();
                n.note_type = nt;
                n.front = front.clone();
                n.back = back.clone();
                n.extra = extra.clone();
                n.tags = tags;
                n.remote_note_id
            } else {
                return false;
            };
            for c in &mut self.cards {
                if c.note_id == nid {
                    c.deck = target_deck.clone();
                }
            }
            // Sync Cloze sibling cards: add newly created cN, remove orphaned cN (keep >= 1 card!)
            if nt == NoteType::Cloze {
                let mut ords = extract_cloze_ordinals(&front);
                if ords.is_empty() {
                    ords.push(1);
                }
                for &ord in &ords {
                    if !self.cards.iter().any(|c| c.note_id == nid && c.ord == ord) {
                        let cid = self.meta.next_card_id;
                        self.meta.next_card_id += 1;
                        self.cards
                            .push(Card::new(cid, nid, target_deck.clone(), ord, now_epoch));
                    }
                }
                let removed_cids: BTreeSet<u64> = self
                    .cards
                    .iter()
                    .filter(|c| c.note_id == nid && !ords.contains(&c.ord))
                    .map(|c| c.id)
                    .collect();
                if !removed_cids.is_empty() {
                    self.cards.retain(|c| !removed_cids.contains(&c.id));
                    self.study_queue.retain(|id| !removed_cids.contains(id));
                    self.undo_stack
                        .retain(|u| !removed_cids.contains(&u.card_before.id));
                    if self
                        .current_card_id
                        .is_some_and(|cid| removed_cids.contains(&cid))
                    {
                        self.current_card_id = None;
                        self.answer_revealed = false;
                    }
                }
            }
            let op_id = self.meta.next_op_id;
            self.meta.next_op_id += 1;
            self.outbox.push(OutboxOp::UpdateNoteFields {
                op_id,
                note_id: nid,
                remote_note_id: remote_nid,
                note_type: nt,
                front,
                back,
                extra,
            });
            self.banner = Some("Note updated & queued for sync.".into());
            self.screen = if self.current_card_id.is_some() {
                Screen::Study
            } else {
                Screen::Browser
            };
            self.input_target = InputTarget::None;
            true
        } else {
            let nid = self.meta.next_note_id;
            self.meta.next_note_id += 1;
            self.notes.push(Note {
                id: nid,
                note_type: nt,
                deck: target_deck.clone(),
                front: front.clone(),
                back: back.clone(),
                extra: extra.clone(),
                tags: tags.clone(),
                marked: false,
                remote_note_id: None,
                created_epoch: now_epoch,
            });
            let ords: Vec<u16> = match nt {
                NoteType::Basic | NoteType::TypeIn => vec![0],
                NoteType::BasicReversed => vec![0, 1],
                NoteType::Cloze => {
                    let found = extract_cloze_ordinals(&front);
                    if found.is_empty() {
                        vec![1]
                    } else {
                        found
                    }
                }
            };
            let count = ords.len();
            for ord in ords {
                let cid = self.meta.next_card_id;
                self.meta.next_card_id += 1;
                self.cards
                    .push(Card::new(cid, nid, target_deck.clone(), ord, now_epoch));
            }
            let op_id = self.meta.next_op_id;
            self.meta.next_op_id += 1;
            self.outbox.push(OutboxOp::AddNote {
                op_id,
                note_id: nid,
                deck: target_deck.clone(),
                note_type: nt,
                front,
                back,
                extra,
                tags,
            });
            self.note_draft.front.clear();
            self.note_draft.back.clear();
            self.note_draft.extra.clear();
            self.banner = Some(format!(
                "Added {count} card{} to {target_deck}.",
                if count == 1 { "" } else { "s" }
            ));
            self.input_target = InputTarget::NoteFront;
            self.note_draft.focused_field = 0;
            true
        }
    }

    pub fn filtered_browser_cards(&self, now_epoch: i64) -> Vec<u64> {
        let today = now_epoch / SECONDS_PER_DAY;
        let mut matched: Vec<&Card> = self
            .cards
            .iter()
            .filter(|c| {
                let Some(n) = self.find_note(c.note_id) else {
                    return false;
                };
                let th = self.deck_options(&c.deck).leech_threshold;
                let pill_ok = match self.meta.browser_filter {
                    BrowserFilter::All => true,
                    BrowserFilter::Due => {
                        !c.suspended
                            && !c.is_buried_today(today)
                            && (c.state == CardState::New || c.due_epoch <= now_epoch)
                    }
                    BrowserFilter::New => c.state == CardState::New,
                    BrowserFilter::Learn => {
                        matches!(c.state, CardState::Learning | CardState::Relearning)
                    }
                    BrowserFilter::Review => c.state == CardState::Review,
                    BrowserFilter::Suspended => c.suspended,
                    BrowserFilter::Leech => c.lapses >= th || n.has_tag("leech"),
                    BrowserFilter::Flagged => c.flag > 0,
                };
                pill_ok && matches_query(&self.meta.browser_query, c, n, now_epoch, today, th)
            })
            .collect();

        match self.meta.browser_sort {
            BrowserSort::Due => matched.sort_by_key(|c| (c.due_epoch, c.id)),
            BrowserSort::Interval => matched.sort_by(|a, b| {
                b.interval_days
                    .cmp(&a.interval_days)
                    .then_with(|| a.id.cmp(&b.id))
            }),
            BrowserSort::Lapses => matched.sort_by(|a, b| {
                b.lapses.cmp(&a.lapses).then_with(|| a.id.cmp(&b.id))
            }),
            BrowserSort::Newest => matched.sort_by(|a, b| b.id.cmp(&a.id)),
        }
        matched.into_iter().map(|c| c.id).collect()
    }

    pub fn compute_analytics(&self, now_epoch: i64) -> AnalyticsSummary {
        let today = now_epoch / SECONDS_PER_DAY;
        let filter = self.meta.stats_deck_filter.as_deref().unwrap_or("");
        let scope_label = if filter.is_empty() {
            "All Decks".to_string()
        } else {
            filter.to_string()
        };

        let scoped_cards: Vec<&Card> = self
            .cards
            .iter()
            .filter(|c| Self::deck_matches_prefix(&c.deck, filter))
            .collect();
        let scoped_logs: Vec<&RevLogEntry> = self
            .revlog
            .iter()
            .filter(|r| Self::deck_matches_prefix(&r.deck, filter))
            .collect();

        let mut heatmap = vec![0u32; 84];
        let mut ratings = [0usize; 4];
        let mut total_ms: u64 = 0;
        let mut today_ms: u64 = 0;
        let mut today_reviewed = 0u32;
        let mut review_passed = 0usize;
        let mut review_total = 0usize;
        let mut active_days: BTreeSet<i64> = BTreeSet::new();

        for r in &scoped_logs {
            if r.day == today {
                today_ms = today_ms.saturating_add(u64::from(r.duration_ms));
            }
            total_ms = total_ms.saturating_add(u64::from(r.duration_ms));
            if r.was_cram {
                continue;
            }
            active_days.insert(r.day);
            let days_ago = today - r.day;
            if (0..84).contains(&days_ago) {
                let idx = 83 - days_ago as usize;
                heatmap[idx] = heatmap[idx].saturating_add(1);
            }
            if r.day == today {
                today_reviewed = today_reviewed.saturating_add(1);
            }
            if (1..=4).contains(&r.rating) {
                ratings[(r.rating - 1) as usize] += 1;
            }
            if r.state_before == CardState::Review {
                review_total += 1;
                if r.rating >= 2 {
                    review_passed += 1;
                }
            }
        }

        // Daily streak counting backwards from today (or yesterday if today not started)
        let mut streak = 0u32;
        let start_day = if active_days.contains(&today) {
            today
        } else {
            today - 1
        };
        let mut d = start_day;
        while active_days.contains(&d) {
            streak += 1;
            d -= 1;
        }
        streak = streak.saturating_add(self.meta.streak_days_bonus);

        // Maturity + 14-day forecast + average FSRS retrievability
        let mut maturity = [0usize; 5]; // [new, lrn, young, mature, susp]
        let mut forecast_14d = vec![0u32; 14];
        let mut ret_sum = 0.0f64;
        let mut ret_cnt = 0usize;
        for c in &scoped_cards {
            if c.suspended {
                maturity[4] += 1;
                continue;
            }
            match c.state {
                CardState::New => maturity[0] += 1,
                CardState::Learning | CardState::Relearning => {
                    maturity[1] += 1;
                    forecast_14d[0] += 1;
                }
                CardState::Review => {
                    if c.interval_days >= 21 {
                        maturity[3] += 1;
                    } else {
                        maturity[2] += 1;
                    }
                    let due_day = c.due_epoch / SECONDS_PER_DAY;
                    let delta = (due_day - today).max(0);
                    if delta < 14 {
                        forecast_14d[delta as usize] += 1;
                    }
                    let r = card_retrievability(c, now_epoch);
                    if r > 0.0 {
                        ret_sum += r;
                        ret_cnt += 1;
                    }
                }
            }
        }

        let true_retention_pct = if review_total > 0 {
            (review_passed as f64 / review_total as f64) * 100.0
        } else {
            0.0
        };
        let avg_retrievability_pct = if ret_cnt > 0 {
            (ret_sum / ret_cnt as f64) * 100.0
        } else {
            0.0
        };
        let avg_secs_per_card = if !scoped_logs.is_empty() {
            (total_ms as f64 / 1000.0) / scoped_logs.len() as f64
        } else {
            0.0
        };

        AnalyticsSummary {
            scope_label,
            streak_days: streak,
            total_reviews: scoped_logs.len(),
            true_retention_pct,
            avg_retrievability_pct,
            avg_secs_per_card,
            today_minutes: (today_ms as f64) / 60_000.0,
            today_reviewed,
            heatmap,
            forecast_14d,
            maturity,
            ratings,
        }
    }

    pub fn import_tsv_or_json<FFetch>(
        &mut self,
        now_epoch: i64,
        mut fetch: FFetch,
    ) -> bool
    where
        FFetch: FnMut(&HttpRequest) -> HttpResponse,
    {
        let default_deck = if self.meta.import_deck.trim().is_empty() {
            "Imported".to_string()
        } else {
            self.meta.import_deck.trim().to_string()
        };
        let imported = if self.meta.import_url_mode {
            let url = self.meta.import_input.trim();
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                self.banner = Some("Enter a valid http:// or https:// JSON deck URL.".into());
                return false;
            }
            let req = HttpRequest {
                method: "GET".into(),
                url: url.to_string(),
                headers: BTreeMap::new(),
                body: None,
                timeout_ms: Some(12_000),
            };
            let resp = fetch(&req);
            if !resp.ok {
                self.banner = Some(format!(
                    "Fetch failed: {}",
                    resp.error.unwrap_or_else(|| format!("HTTP {}", resp.status))
                ));
                return false;
            }
            match parse_json_deck_import(&resp.body, &default_deck) {
                Ok(v) => v,
                Err(e) => {
                    self.banner = Some(e);
                    return false;
                }
            }
        } else {
            parse_tsv_import(&self.meta.import_input, &default_deck)
        };

        if imported.is_empty() {
            self.banner = Some("No valid notes found (use front\\tback per line).".into());
            return false;
        }

        let mut added_cards = 0usize;
        let added_notes = imported.len();
        for item in imported {
            self.ensure_deck(&item.deck);
            let nid = self.meta.next_note_id;
            self.meta.next_note_id += 1;
            let ords: Vec<u16> = match item.note_type {
                NoteType::Basic | NoteType::TypeIn => vec![0],
                NoteType::BasicReversed => vec![0, 1],
                NoteType::Cloze => {
                    let o = extract_cloze_ordinals(&item.front);
                    if o.is_empty() {
                        vec![1]
                    } else {
                        o
                    }
                }
            };
            for ord in ords {
                let cid = self.meta.next_card_id;
                self.meta.next_card_id += 1;
                self.cards
                    .push(Card::new(cid, nid, item.deck.clone(), ord, now_epoch));
                added_cards += 1;
            }
            self.notes.push(Note {
                id: nid,
                note_type: item.note_type,
                deck: item.deck,
                front: item.front,
                back: item.back,
                extra: item.extra,
                tags: item.tags,
                marked: false,
                remote_note_id: None,
                created_epoch: now_epoch,
            });
        }
        self.meta.import_input.clear();
        self.banner = Some(format!(
            "Imported {added_notes} notes ({added_cards} cards) into {default_deck}."
        ));
        true
    }

    pub fn sync_with_ankiconnect<FFetch>(
        &mut self,
        endpoint: &str,
        api_key: &str,
        deck_filter: &str,
        now_epoch: i64,
        fetch: FFetch,
    ) -> bool
    where
        FFetch: FnMut(&HttpRequest) -> HttpResponse,
    {
        let mut next_nid = self.meta.next_note_id;
        let mut next_cid = self.meta.next_card_id;
        let report = run_sync_batch(
            endpoint,
            api_key,
            deck_filter,
            &self.outbox,
            &self.meta.sync.cursor_card_ids,
            self.meta.sync.cursor_offset,
            &mut next_nid,
            &mut next_cid,
            now_epoch,
            fetch,
        );
        self.meta.next_note_id = next_nid;
        self.meta.next_card_id = next_cid;

        // Merge pulled decks
        for (name, rid) in report.pulled_decks {
            self.ensure_deck(&name);
            if let Some(d) = self.meta.decks.iter_mut().find(|d| d.name == name) {
                d.remote_deck_id = Some(rid);
            }
        }

        // Protect any local card/note that still has unpushed outbox ops from being clobbered by remote pull!
        let mut dirty_local_cids: BTreeSet<u64> = BTreeSet::new();
        let mut dirty_remote_cids: BTreeSet<i64> = BTreeSet::new();
        let mut dirty_local_nids: BTreeSet<u64> = BTreeSet::new();
        let mut dirty_remote_nids: BTreeSet<i64> = BTreeSet::new();
        for op in &report.remaining_outbox {
            match op {
                OutboxOp::ReviewSync { card_id, remote_card_id, .. }
                | OutboxOp::SuspendCard { card_id, remote_card_id, .. } => {
                    dirty_local_cids.insert(*card_id);
                    if let Some(rc) = remote_card_id {
                        dirty_remote_cids.insert(*rc);
                    }
                }
                OutboxOp::UpdateNoteFields { note_id, remote_note_id, .. }
                | OutboxOp::AddTags { note_id, remote_note_id, .. }
                | OutboxOp::RemoveTags { note_id, remote_note_id, .. } => {
                    dirty_local_nids.insert(*note_id);
                    if let Some(rn) = remote_note_id {
                        dirty_remote_nids.insert(*rn);
                    }
                }
                OutboxOp::AddNote { .. } | OutboxOp::TriggerSync { .. } => {}
            }
        }

        // Merge pulled notes/cards deduplicating by remote_note_id / remote_card_id
        let mut remote_to_local_note: BTreeMap<i64, u64> = self
            .notes
            .iter()
            .filter_map(|n| n.remote_note_id.map(|r| (r, n.id)))
            .collect();
        let mut pulled_nid_remap: BTreeMap<u64, u64> = BTreeMap::new();
        for pn in report.pulled_notes {
            if let Some(rnid) = pn.remote_note_id {
                if let Some(&existing_id) = remote_to_local_note.get(&rnid) {
                    pulled_nid_remap.insert(pn.id, existing_id);
                    if dirty_local_nids.contains(&existing_id) || dirty_remote_nids.contains(&rnid) {
                        continue;
                    }
                    if let Some(en) = self.find_note_mut(existing_id) {
                        en.front = pn.front;
                        en.back = pn.back;
                        en.extra = pn.extra;
                        en.tags = pn.tags;
                        en.deck = pn.deck;
                        en.marked = pn.marked;
                    }
                    continue;
                }
                remote_to_local_note.insert(rnid, pn.id);
            }
            pulled_nid_remap.insert(pn.id, pn.id);
            self.ensure_deck(&pn.deck);
            self.notes.push(pn);
        }
        let pulled_count = report.pulled_cards.len();
        for mut pc in report.pulled_cards {
            if let Some(&mapped) = pulled_nid_remap.get(&pc.note_id) {
                pc.note_id = mapped;
            }
            self.ensure_deck(&pc.deck);
            if let Some(rcid) = pc.remote_card_id {
                if let Some(ec) = self.cards.iter_mut().find(|c| c.remote_card_id == Some(rcid)) {
                    if dirty_local_cids.contains(&ec.id) || dirty_remote_cids.contains(&rcid) {
                        continue;
                    }
                    ec.deck = pc.deck;
                    ec.state = pc.state;
                    ec.due_epoch = pc.due_epoch;
                    ec.interval_days = pc.interval_days;
                    ec.stability = pc.stability;
                    ec.difficulty = pc.difficulty;
                    ec.ease = pc.ease;
                    ec.reps = pc.reps;
                    ec.lapses = pc.lapses;
                    ec.suspended = pc.suspended;
                    ec.flag = pc.flag;
                    ec.last_review_epoch = pc.last_review_epoch;
                    continue;
                }
            }
            self.cards.push(pc);
        }

        self.outbox = report.remaining_outbox;
        self.meta.sync.cursor_card_ids = report.next_cursor_ids;
        self.meta.sync.cursor_offset = report.next_cursor_offset;
        self.meta.sync.last_pulled_cards = pulled_count;
        self.meta.sync.last_pushed_ops = report.pushed_ops;
        self.meta.sync.last_status = report.message.clone();
        self.meta.sync.last_error = report.error.clone();
        if report.ok {
            self.meta.sync.last_sync_epoch = Some(now_epoch);
        }
        self.banner = Some(report.message);
        true
    }

    pub fn active_search_query_for_ui(&self) -> String {
        match self.input_target {
            InputTarget::TypeAnswer => self.typed_answer.clone(),
            InputTarget::BrowserSearch => self.meta.browser_query.clone(),
            InputTarget::CustomQuery => self.meta.custom_query.clone(),
            InputTarget::NewDeckName => self.new_deck_draft.clone(),
            InputTarget::NoteFront => self.note_draft.front.clone(),
            InputTarget::NoteBack => self.note_draft.back.clone(),
            InputTarget::NoteExtra => self.note_draft.extra.clone(),
            InputTarget::NoteTags => self.note_draft.tags.clone(),
            InputTarget::ImportData => self.meta.import_input.clone(),
            InputTarget::None => String::new(),
        }
    }

    pub fn handle_search_submit(&mut self, query: String, now_epoch_ms: i64) -> bool {
        match self.input_target {
            InputTarget::TypeAnswer => {
                self.typed_answer = query;
                self.answer_revealed = true;
                true
            }
            InputTarget::BrowserSearch => {
                self.meta.browser_query = query;
                self.browser_page = 0;
                true
            }
            InputTarget::CustomQuery => {
                self.meta.custom_query = query;
                true
            }
            InputTarget::NewDeckName => {
                let clean = query.trim();
                if !clean.is_empty() {
                    self.ensure_deck(clean);
                    self.new_deck_modal = false;
                    self.new_deck_draft.clear();
                    self.input_target = InputTarget::None;
                    self.banner = Some(format!("Created deck: {clean}"));
                    true
                } else {
                    self.new_deck_modal = false;
                    self.input_target = InputTarget::None;
                    false
                }
            }
            InputTarget::NoteFront => {
                self.note_draft.front = query;
                true
            }
            InputTarget::NoteBack => {
                self.note_draft.back = query;
                true
            }
            InputTarget::NoteExtra => {
                self.note_draft.extra = query;
                true
            }
            InputTarget::NoteTags => {
                self.note_draft.tags = query;
                true
            }
            InputTarget::ImportData => {
                self.meta.import_input = query;
                true
            }
            InputTarget::None => {
                // Fallback based on active screen so unexpected SearchSubmit never panics
                match self.screen {
                    Screen::Browser => {
                        self.meta.browser_query = query;
                        self.browser_page = 0;
                        true
                    }
                    Screen::CustomStudy => {
                        self.meta.custom_query = query;
                        true
                    }
                    Screen::Study => {
                        self.typed_answer = query;
                        self.answer_revealed = true;
                        let _ = now_epoch_ms;
                        true
                    }
                    _ => false,
                }
            }
        }
    }

    /// Returns `true` if persistent KV data changed and must be saved.
    pub fn handle_action<FFetch>(
        &mut self,
        id: &str,
        now_epoch_ms: i64,
        ankiconnect_url: &str,
        ankiconnect_key: &str,
        deck_filter: &str,
        fetch: FFetch,
    ) -> bool
    where
        FFetch: FnMut(&HttpRequest) -> HttpResponse,
    {
        let now = now_epoch_ms / 1000;
        self.ensure_daily_rollover(now);

        // Navigation dock & global actions
        match id {
            "nav:decks" | "deck:back" => {
                self.screen = Screen::Decks;
                self.new_deck_modal = false;
                self.browser_show_inspector = false;
                self.study_overlay = StudyOverlay::None;
                self.input_target = InputTarget::None;
                self.pending_delete_deck = false;
                self.meta.sync.pending_reset_confirm = false;
                return false;
            }
            "nav:add" => {
                let last_deck = self.meta.last_study_deck.clone();
                self.open_new_note(last_deck.as_deref());
                return false;
            }
            "nav:browse" => {
                self.screen = Screen::Browser;
                self.browser_show_inspector = false;
                self.input_target = InputTarget::BrowserSearch;
                return false;
            }
            "nav:stats" => {
                self.screen = Screen::Stats;
                self.input_target = InputTarget::None;
                return false;
            }
            "nav:custom" => {
                self.screen = Screen::CustomStudy;
                self.input_target = InputTarget::CustomQuery;
                return false;
            }
            "nav:setup" => {
                self.screen = Screen::Setup;
                self.meta.sync.pending_reset_confirm = false;
                self.input_target = InputTarget::None;
                return false;
            }
            "nav:import" => {
                self.screen = Screen::Import;
                self.input_target = InputTarget::ImportData;
                return false;
            }
            "global:undo" => {
                return self.undo(now_epoch_ms);
            }
            "global:sync" | "setup:sync" => {
                return self.sync_with_ankiconnect(
                    ankiconnect_url,
                    ankiconnect_key,
                    deck_filter,
                    now,
                    fetch,
                );
            }
            "deck:new_open" => {
                self.new_deck_modal = true;
                self.new_deck_draft.clear();
                self.input_target = InputTarget::NewDeckName;
                return false;
            }
            "deck:new_cancel" => {
                self.new_deck_modal = false;
                self.input_target = InputTarget::None;
                return false;
            }
            "deck:prev_page" => {
                self.deck_page = self.deck_page.saturating_sub(1);
                return false;
            }
            "deck:next_page" => {
                let per_page = if self.banner.is_some() { 8 } else { 9 };
                let max_page = self.build_deck_tree(now).len().max(1).div_ceil(per_page).saturating_sub(1);
                self.deck_page = self.deck_page.saturating_add(1).min(max_page);
                return false;
            }
            "study:reveal" => {
                self.answer_revealed = true;
                return false;
            }
            "study:toggle_hint" => {
                self.hints_revealed = !self.hints_revealed;
                return false;
            }
            "study:overlay_flag" => {
                self.study_overlay = if self.study_overlay == StudyOverlay::FlagPicker {
                    StudyOverlay::None
                } else {
                    StudyOverlay::FlagPicker
                };
                return false;
            }
            "study:overlay_info" => {
                self.study_overlay = if self.study_overlay == StudyOverlay::CardInfo {
                    StudyOverlay::None
                } else {
                    StudyOverlay::CardInfo
                };
                return false;
            }
            "study:overlay_close" => {
                self.study_overlay = StudyOverlay::None;
                return false;
            }
            "study:mark" => {
                if let Some(cid) = self.current_card_id {
                    return self.toggle_mark_card(cid, true);
                }
                return false;
            }
            "study:bury" => {
                return self.bury_current_card(now_epoch_ms);
            }
            "study:suspend" => {
                if let Some(cid) = self.current_card_id {
                    return self.toggle_suspend_card(cid, true, now_epoch_ms);
                }
                return false;
            }
            "study:edit" => {
                if let Some(cid) = self.current_card_id {
                    if let Some(nid) = self.find_card(cid).map(|c| c.note_id) {
                        return self.open_edit_note(nid);
                    }
                }
                return false;
            }
            "study:toggle_furigana" => {
                let dname = self
                    .current_card_id
                    .and_then(|cid| self.find_card(cid).map(|c| c.deck.clone()))
                    .unwrap_or_default();
                self.ensure_deck(&dname);
                if let Some(dm) = self.meta.decks.iter_mut().find(|d| d.name == dname) {
                    dm.options.show_furigana = !dm.options.show_furigana;
                }
                return true;
            }
            "study:toggle_timer" => {
                let dname = self
                    .current_card_id
                    .and_then(|cid| self.find_card(cid).map(|c| c.deck.clone()))
                    .unwrap_or_default();
                self.ensure_deck(&dname);
                if let Some(dm) = self.meta.decks.iter_mut().find(|d| d.name == dname) {
                    dm.options.show_timer = !dm.options.show_timer;
                }
                return true;
            }
            "study:rate:1" => return self.answer_current(Rating::Again, now_epoch_ms),
            "study:rate:2" => return self.answer_current(Rating::Hard, now_epoch_ms),
            "study:rate:3" => return self.answer_current(Rating::Good, now_epoch_ms),
            "study:rate:4" => return self.answer_current(Rating::Easy, now_epoch_ms),
            "custom:toggle_resched" => {
                self.meta.custom_reschedule = !self.meta.custom_reschedule;
                return true;
            }
            "browser:prev_page" => {
                self.browser_page = self.browser_page.saturating_sub(1);
                return false;
            }
            "browser:next_page" => {
                let per_page = if self.banner.is_some() { 7 } else { 8 };
                let max_page = self.filtered_browser_cards(now).len().max(1).div_ceil(per_page).saturating_sub(1);
                self.browser_page = self.browser_page.saturating_add(1).min(max_page);
                return false;
            }
            "browser:sort_cycle" => {
                self.meta.browser_sort = self.meta.browser_sort.cycle();
                self.browser_page = 0;
                return true;
            }
            "browser:close_inspector" => {
                self.browser_show_inspector = false;
                return false;
            }
            "browser:insp_edit" => {
                if let Some(cid) = self.selected_browser_card_id {
                    if let Some(nid) = self.find_card(cid).map(|c| c.note_id) {
                        self.open_edit_note(nid);
                    }
                }
                return false;
            }
            "browser:insp_flag" => {
                if let Some(cid) = self.selected_browser_card_id {
                    let cur = self.find_card(cid).map(|c| c.flag).unwrap_or(0);
                    return self.set_card_flag(cid, (cur + 1) % 8, false);
                }
                return false;
            }
            "browser:insp_suspend" => {
                if let Some(cid) = self.selected_browser_card_id {
                    return self.toggle_suspend_card(cid, false, now_epoch_ms);
                }
                return false;
            }
            "browser:insp_reset" => {
                if let Some(cid) = self.selected_browser_card_id {
                    return self.reset_card_to_new(cid, now);
                }
                return false;
            }
            "browser:insp_delete" => {
                if let Some(cid) = self.selected_browser_card_id {
                    return self.delete_card(cid);
                }
                return false;
            }
            "browser:insp_mark" => {
                if let Some(cid) = self.selected_browser_card_id {
                    return self.toggle_mark_card(cid, false);
                }
                return false;
            }
            "composer:deck_prev" => {
                let decks = self.all_deck_names();
                if !decks.is_empty() {
                    let idx = decks
                        .iter()
                        .position(|d| d == &self.note_draft.deck)
                        .unwrap_or(0);
                    let prev = if idx == 0 { decks.len() - 1 } else { idx - 1 };
                    self.note_draft.deck = decks[prev].clone();
                }
                return false;
            }
            "composer:deck_next" => {
                let decks = self.all_deck_names();
                if !decks.is_empty() {
                    let idx = decks
                        .iter()
                        .position(|d| d == &self.note_draft.deck)
                        .unwrap_or(0);
                    self.note_draft.deck = decks[(idx + 1) % decks.len()].clone();
                }
                return false;
            }
            "composer:type_cycle" => {
                self.note_draft.note_type = self.note_draft.note_type.cycle();
                return false;
            }
            "composer:insert_c1" => {
                self.note_draft.note_type = NoteType::Cloze;
                self.note_draft.front.push_str(" {{c1::answer}}");
                self.note_draft.focused_field = 0;
                self.input_target = InputTarget::NoteFront;
                return false;
            }
            "composer:insert_c2" => {
                self.note_draft.note_type = NoteType::Cloze;
                self.note_draft.front.push_str(" {{c2::answer}}");
                self.note_draft.focused_field = 0;
                self.input_target = InputTarget::NoteFront;
                return false;
            }
            "composer:insert_hint" => {
                self.note_draft.front.push_str(" {{hint:clue}}");
                self.note_draft.focused_field = 0;
                self.input_target = InputTarget::NoteFront;
                return false;
            }
            "composer:insert_type" => {
                self.note_draft.note_type = NoteType::TypeIn;
                self.note_draft.front.push_str(" {{type:answer}}");
                self.note_draft.focused_field = 0;
                self.input_target = InputTarget::NoteFront;
                return false;
            }
            "composer:save" => {
                return self.save_note_draft(now);
            }
            "composer:cancel" => {
                self.input_target = InputTarget::None;
                self.screen = if self.current_card_id.is_some() {
                    Screen::Study
                } else {
                    Screen::Decks
                };
                return false;
            }
            "composer:delete_note" => {
                if let Some(nid) = self.note_draft.editing_note_id {
                    let del_cids: BTreeSet<u64> = self
                        .cards
                        .iter()
                        .filter(|c| c.note_id == nid)
                        .map(|c| c.id)
                        .collect();
                    self.notes.retain(|n| n.id != nid);
                    self.cards.retain(|c| c.note_id != nid);
                    self.study_queue.retain(|cid| !del_cids.contains(cid));
                    self.undo_stack.retain(|u| !del_cids.contains(&u.card_before.id));
                    if self.current_card_id.is_some_and(|cid| del_cids.contains(&cid)) {
                        self.current_card_id = None;
                        self.answer_revealed = false;
                    }
                    self.clamp_pages();
                    self.banner = Some("Note and sibling cards deleted.".into());
                    self.screen = Screen::Browser;
                    self.input_target = InputTarget::BrowserSearch;
                    return true;
                }
                return false;
            }
            "stats:toggle_scope" => {
                if self.meta.stats_deck_filter.is_some() {
                    self.meta.stats_deck_filter = None;
                } else {
                    self.meta.stats_deck_filter = self
                        .meta
                        .last_study_deck
                        .clone()
                        .or_else(|| self.meta.decks.first().map(|d| d.name.clone()));
                }
                return true;
            }
            "import:mode_tsv" => {
                self.meta.import_url_mode = false;
                self.input_target = InputTarget::ImportData;
                return true;
            }
            "import:mode_url" => {
                self.meta.import_url_mode = true;
                self.input_target = InputTarget::ImportData;
                return true;
            }
            "import:deck_next" => {
                let decks = self.all_deck_names();
                if !decks.is_empty() {
                    let idx = decks
                        .iter()
                        .position(|d| d == &self.meta.import_deck)
                        .unwrap_or(0);
                    self.meta.import_deck = decks[(idx + 1) % decks.len()].clone();
                }
                return true;
            }
            "import:run" => {
                return self.import_tsv_or_json(now, fetch);
            }
            "setup:phone_qr" | "setup:show_qr" => {
                self.meta.sync.qr_visible = true;
                return true;
            }
            "setup:dismiss_qr" => {
                self.meta.sync.qr_visible = false;
                return true;
            }
            "setup:reset_request" => {
                self.meta.sync.pending_reset_confirm = true;
                return false;
            }
            "setup:reset_cancel" => {
                self.meta.sync.pending_reset_confirm = false;
                return false;
            }
            "setup:reset_confirm" => {
                seed_starter_collection(
                    &mut self.meta,
                    &mut self.notes,
                    &mut self.cards,
                    &mut self.revlog,
                    now,
                );
                self.outbox.clear();
                self.undo_stack.clear();
                self.meta.sync.pending_reset_confirm = false;
                self.banner = Some("Starter decks restored.".into());
                return true;
            }
            "setup:clear_outbox" => {
                self.outbox.clear();
                self.meta.sync.last_status = "Outbox cleared.".into();
                return true;
            }
            _ => {}
        }

        // Prefixed dynamic actions
        if let Some(d) = id.strip_prefix("deck:toggle:") {
            self.toggle_deck_collapsed(d);
            return true;
        }
        if let Some(d) = id.strip_prefix("deck:study:") {
            self.start_study_deck(d, now_epoch_ms);
            return false;
        }
        if let Some(d) = id.strip_prefix("deck:opts:") {
            // Do NOT materialize a virtual parent deck until the user actually mutates an option.
            self.options_deck_name = d.to_string();
            self.pending_delete_deck = false;
            self.screen = Screen::DeckOptions;
            return false;
        }
        if let Some(fstr) = id.strip_prefix("study:flag:") {
            if let (Some(cid), Ok(f)) = (self.current_card_id, fstr.parse::<u8>()) {
                return self.set_card_flag(cid, f, true);
            }
            return false;
        }
        if let Some(preset) = id.strip_prefix("custom:preset:") {
            self.start_custom_preset(preset, now_epoch_ms);
            return false;
        }
        if let Some(f) = id.strip_prefix("browser:filter:") {
            self.meta.browser_filter = match f {
                "due" => BrowserFilter::Due,
                "new" => BrowserFilter::New,
                "learn" => BrowserFilter::Learn,
                "review" => BrowserFilter::Review,
                "suspended" => BrowserFilter::Suspended,
                "leech" => BrowserFilter::Leech,
                "flagged" => BrowserFilter::Flagged,
                _ => BrowserFilter::All,
            };
            self.browser_page = 0;
            return true;
        }
        if let Some(cid_str) = id.strip_prefix("browser:inspect:") {
            if let Ok(cid) = cid_str.parse::<u64>() {
                self.selected_browser_card_id = Some(cid);
                self.browser_show_inspector = true;
            }
            return false;
        }
        if let Some(cid_str) = id.strip_prefix("browser:edit:") {
            if let Ok(cid) = cid_str.parse::<u64>() {
                if let Some(nid) = self.find_card(cid).map(|c| c.note_id) {
                    self.open_edit_note(nid);
                }
            }
            return false;
        }
        if let Some(cid_str) = id.strip_prefix("browser:suspend:") {
            if let Ok(cid) = cid_str.parse::<u64>() {
                return self.toggle_suspend_card(cid, false, now_epoch_ms);
            }
            return false;
        }
        if let Some(field) = id.strip_prefix("composer:focus:") {
            match field {
                "front" => {
                    self.note_draft.focused_field = 0;
                    self.input_target = InputTarget::NoteFront;
                }
                "back" => {
                    self.note_draft.focused_field = 1;
                    self.input_target = InputTarget::NoteBack;
                }
                "extra" => {
                    self.note_draft.focused_field = 2;
                    self.input_target = InputTarget::NoteExtra;
                }
                "tags" => {
                    self.note_draft.focused_field = 3;
                    self.input_target = InputTarget::NoteTags;
                }
                _ => {}
            }
            return false;
        }
        if let Some(nt) = id.strip_prefix("composer:type:") {
            self.note_draft.note_type = match nt {
                "reversed" => NoteType::BasicReversed,
                "cloze" => NoteType::Cloze,
                "type_in" => NoteType::TypeIn,
                _ => NoteType::Basic,
            };
            return false;
        }
        if let Some(opt_cmd) = id.strip_prefix("opts:") {
            return self.handle_deck_option_cmd(opt_cmd);
        }
        false
    }

    fn handle_deck_option_cmd(&mut self, cmd: &str) -> bool {
        let name = self.options_deck_name.clone();
        self.ensure_deck(&name);
        if cmd == "delete_request" {
            self.pending_delete_deck = true;
            return false;
        }
        if cmd == "delete_cancel" {
            self.pending_delete_deck = false;
            return false;
        }
        if cmd == "delete_confirm" {
            if self.meta.decks.len() > 1 {
                let prefix = format!("{name}::");
                let del_cids: BTreeSet<u64> = self
                    .cards
                    .iter()
                    .filter(|c| c.deck == name || c.deck.starts_with(&prefix))
                    .map(|c| c.id)
                    .collect();
                self.cards.retain(|c| !del_cids.contains(&c.id));
                self.notes
                    .retain(|n| n.deck != name && !n.deck.starts_with(&prefix));
                self.meta
                    .decks
                    .retain(|d| d.name != name && !d.name.starts_with(&prefix));
                self.banner = Some(format!("Deleted deck: {name}"));
                self.screen = Screen::Decks;
                self.pending_delete_deck = false;
                return true;
            }
            self.banner = Some("Cannot delete the last remaining deck.".into());
            self.pending_delete_deck = false;
            return false;
        }
        if let Some(dm) = self.meta.decks.iter_mut().find(|d| d.name == name) {
            let o = &mut dm.options;
            match cmd {
                "new_dec" => o.new_per_day = o.new_per_day.saturating_sub(5).max(0),
                "new_inc" => o.new_per_day = (o.new_per_day + 5).min(500),
                "rev_dec" => o.reviews_per_day = o.reviews_per_day.saturating_sub(20).max(10),
                "rev_inc" => o.reviews_per_day = (o.reviews_per_day + 20).min(2000),
                "sched_toggle" => {
                    o.scheduler = if o.scheduler == SchedulerKind::Fsrs5 {
                        SchedulerKind::Sm2
                    } else {
                        SchedulerKind::Fsrs5
                    };
                }
                "ret_dec" => o.desired_retention = (o.desired_retention - 0.02).clamp(0.70, 0.97),
                "ret_inc" => o.desired_retention = (o.desired_retention + 0.02).clamp(0.70, 0.97),
                "steps_cycle" => {
                    o.learning_steps = match o.learning_steps.as_str() {
                        "1m 10m" => "1m 10m 1d".into(),
                        "1m 10m 1d" => "5m 30m".into(),
                        "5m 30m" => "10m 1h 1d".into(),
                        _ => "1m 10m".into(),
                    };
                }
                "leech_dec" => o.leech_threshold = o.leech_threshold.saturating_sub(1).max(3),
                "leech_inc" => o.leech_threshold = (o.leech_threshold + 1).min(20),
                "bury_toggle" => o.bury_siblings = !o.bury_siblings,
                "autosusp_toggle" => o.auto_suspend_leeches = !o.auto_suspend_leeches,
                "timer_toggle" => o.show_timer = !o.show_timer,
                "furi_toggle" => o.show_furigana = !o.show_furigana,
                _ => return false,
            }
            return true;
        }
        false
    }

    pub fn card_front_snippet(&self, card: &Card, max_chars: usize) -> String {
        let Some(n) = self.find_note(card.note_id) else {
            return format!("Card #{}", card.id);
        };
        let raw = if n.note_type == NoteType::BasicReversed && card.ord == 1 {
            n.back.as_str()
        } else {
            n.front.as_str()
        };
        let cleaned = strip_anki_markup(raw, true).text.replace('\n', " ");
        truncate_chars(&cleaned, max_chars)
    }
}

fn add_ancestors(full: &str, set: &mut BTreeSet<String>) {
    let parts: Vec<&str> = full.split("::").filter(|s| !s.is_empty()).collect();
    let mut acc = String::new();
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            acc.push_str("::");
        }
        acc.push_str(part);
        set.insert(acc.clone());
    }
}

fn is_hidden_by_ancestor<F>(path: &str, is_collapsed: F) -> bool
where
    F: Fn(&str) -> bool,
{
    let mut idx = path.len();
    while let Some(pos) = path[..idx].rfind("::") {
        let anc = &path[..pos];
        if is_collapsed(anc) {
            return true;
        }
        idx = pos;
    }
    false
}

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut count = 0usize;
    for (i, _) in s.char_indices() {
        if count == max_chars {
            let mut out = s[..i].trim_end().to_string();
            out.push('…');
            return out;
        }
        count += 1;
    }
    s.to_string()
}

pub fn format_relative_due(due_epoch: i64, now_epoch: i64) -> String {
    let delta = due_epoch - now_epoch;
    if delta <= 0 {
        return "Now".into();
    }
    if delta < 3600 {
        return format!("{}m", (delta / 60).max(1));
    }
    if delta < SECONDS_PER_DAY {
        return format!("{}h", delta / 3600);
    }
    let days = delta / SECONDS_PER_DAY;
    if days < 30 {
        format!("{days}d")
    } else if days < 365 {
        format!("{:.1}mo", days as f64 / 30.4375)
    } else {
        format!("{:.1}y", days as f64 / 365.25)
    }
}
