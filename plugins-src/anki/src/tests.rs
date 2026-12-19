use crate::anki_connect::{
    build_rpc_payload, parse_json_deck_import, parse_rpc_response, parse_tsv_import,
    run_sync_batch, HttpResponse, MAX_REQUESTS_PER_SYNC,
};
use crate::canvas::{render_screen, CanvasCmd, ScreenView, CANVAS_H, CANVAS_W};
use crate::cloze::{
    diff_type_answer, extract_cloze_ordinals, extract_type_in, render_cloze, strip_anki_markup,
    DiffOp,
};
use crate::model::{
    AppMeta, Card, CardState, DeckOptions, InputTarget, Note, NoteType, OutboxOp, Rating,
    SchedulerKind, Screen, StudyOverlay, SECONDS_PER_DAY,
};
use crate::query::matches_query;
use crate::scheduler::{
    format_interval_secs, fsrs5_initial_difficulty, fsrs5_initial_stability,
    fsrs5_next_difficulty, fsrs5_next_interval_days, fsrs5_next_recall_stability,
    fsrs5_retrievability, fsrs5_short_term_stability, parse_steps, preview_all,
    FSRS5_DEFAULT_WEIGHTS,
};
use crate::state::AnkiRuntime;
use crate::storage::{
    load_collection, save_all, CHUNK_MAX_BYTES, KV_CARDS_PREFIX, KV_META_KEY, KV_OUTBOX_KEY,
};
use crate::{calico_alloc, calico_reset_scratch, dispatch_event, PluginEvent, SCRATCH};
use std::collections::BTreeMap;

const NOW_MS: i64 = 1_766_000_000_000;
const NOW_S: i64 = NOW_MS / 1000;

fn new_seeded_rt() -> AnkiRuntime {
    AnkiRuntime::from_loaded(AppMeta::default(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), NOW_MS)
}

#[derive(Clone, Copy, Debug)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Rect {
    fn overlaps(&self, o: &Rect) -> bool {
        self.x < o.x + o.w && self.x + self.w > o.x && self.y < o.y + o.h && self.y + self.h > o.y
    }
}

fn audit_view_invariants(name: &str, view: &ScreenView) {
    let json = serde_json::to_string(view).expect("serialize view");
    assert!(
        json.len() <= 1024 * 1024,
        "{name}: JSON {} exceeds 1 MiB cap",
        json.len()
    );
    if !view.full_canvas {
        return;
    }
    let canvas = view.canvas.as_ref().expect("full_canvas must carry canvas");
    assert_eq!(canvas.width, CANVAS_W, "{name}: bad width");
    assert_eq!(canvas.height, CANVAS_H, "{name}: bad height");
    assert!(
        canvas.commands.len() <= 2048,
        "{name}: {} cmds exceeds 2048 cap",
        canvas.commands.len()
    );

    let mut hits: Vec<(String, Rect)> = Vec::new();
    for (idx, cmd) in canvas.commands.iter().enumerate() {
        match cmd {
            CanvasCmd::FillRect { x, y, w, h, .. }
            | CanvasCmd::StrokeRect { x, y, w, h, .. }
            | CanvasCmd::DitherRect { x, y, w, h, .. }
            | CanvasCmd::Text { x, y, w, h, .. }
            | CanvasCmd::TextWrap { x, y, w, h, .. } => {
                assert!(
                    *x >= 0 && *y >= 0 && (*x as i32 + *w as i32) <= CANVAS_W as i32 && (*y as i32 + *h as i32) <= CANVAS_H as i32,
                    "{name}: cmd #{idx} out of bounds: ({x},{y},{w},{h})"
                );
            }
            CanvasCmd::Line { x0, y0, x1, y1, .. } => {
                assert!(
                    *x0 >= 0 && *y0 >= 0 && *x1 >= 0 && *y1 >= 0
                        && *x0 <= CANVAS_W as i16 && *x1 <= CANVAS_W as i16
                        && *y0 <= CANVAS_H as i16 && *y1 <= CANVAS_H as i16,
                    "{name}: line #{idx} out of bounds"
                );
            }
            CanvasCmd::Circle { cx, cy, r, .. } => {
                assert!(
                    *cx - *r as i16 >= 0 && *cy - *r as i16 >= 0
                        && *cx as i32 + *r as i32 <= CANVAS_W as i32
                        && *cy as i32 + *r as i32 <= CANVAS_H as i32,
                    "{name}: circle #{idx} out of bounds"
                );
            }
            CanvasCmd::Polygon { points, .. } => {
                for [px, py] in points {
                    assert!(
                        *px >= 0 && *py >= 0 && *px <= CANVAS_W as i16 && *py <= CANVAS_H as i16,
                        "{name}: poly #{idx} point out of bounds ({px},{py})"
                    );
                }
            }
            CanvasCmd::BlitAsset { dst_x, dst_y, dst_w, dst_h, .. } => {
                assert!(
                    *dst_x >= 0 && *dst_y >= 0
                        && (*dst_x as i32 + *dst_w as i32) <= CANVAS_W as i32
                        && (*dst_y as i32 + *dst_h as i32) <= CANVAS_H as i32,
                    "{name}: blit #{idx} out of bounds ({dst_x},{dst_y},{dst_w},{dst_h})"
                );
            }
            CanvasCmd::HitRegion { id, x, y, w, h, .. } => {
                assert!(
                    *x >= 0 && *y >= 0 && (*x as i32 + *w as i32) <= CANVAS_W as i32 && (*y as i32 + *h as i32) <= CANVAS_H as i32,
                    "{name}: HitRegion '{id}' out of bounds ({x},{y},{w},{h})"
                );
                assert!(
                    *w >= 48 && *h >= 48,
                    "{name}: HitRegion '{id}' too small for E-Ink touch ({w}x{h})"
                );
                hits.push((
                    id.clone(),
                    Rect {
                        x: *x as i32,
                        y: *y as i32,
                        w: *w as i32,
                        h: *h as i32,
                    },
                ));
            }
        }
    }

    for i in 0..hits.len() {
        for j in (i + 1)..hits.len() {
            assert!(
                !hits[i].1.overlaps(&hits[j].1),
                "{name}: overlapping HitRegions '{}' {:?} and '{}' {:?}",
                hits[i].0,
                hits[i].1,
                hits[j].0,
                hits[j].1
            );
        }
    }
}

#[test]
fn fsrs5_math_monotonicity_and_bounds() {
    let w = &FSRS5_DEFAULT_WEIGHTS;
    assert_eq!(w.len(), 19);

    // Initial stability strictly increases with rating
    let s1 = fsrs5_initial_stability(Rating::Again, w);
    let s2 = fsrs5_initial_stability(Rating::Hard, w);
    let s3 = fsrs5_initial_stability(Rating::Good, w);
    let s4 = fsrs5_initial_stability(Rating::Easy, w);
    assert!(s1 < s2 && s2 < s3 && s3 < s4);

    // Initial difficulty strictly decreases with rating and stays in [1, 10]
    let d1 = fsrs5_initial_difficulty(Rating::Again, w);
    let d4 = fsrs5_initial_difficulty(Rating::Easy, w);
    assert!(d1 > d4 && d1 <= 10.0 && d4 >= 1.0);

    // Retrievability drops strictly over time and equals 0.90 at t = S
    let r0 = fsrs5_retrievability(0.0, 10.0);
    let r10 = fsrs5_retrievability(10.0, 10.0);
    let r30 = fsrs5_retrievability(30.0, 10.0);
    assert!((r0 - 1.0).abs() < 1e-6);
    assert!((r10 - 0.90).abs() < 1e-4, "expected 0.90 at t=S, got {r10}");
    assert!(r30 < r10);

    // Higher desired retention produces shorter intervals
    let i_hi = fsrs5_next_interval_days(20.0, 0.95, 36_500);
    let i_mid = fsrs5_next_interval_days(20.0, 0.90, 36_500);
    let i_lo = fsrs5_next_interval_days(20.0, 0.80, 36_500);
    assert!(i_hi < i_mid && i_mid < i_lo);

    // Short-term same-day stability increases on Good/Easy and shrinks on Again
    let st_a = fsrs5_short_term_stability(5.0, Rating::Again, w);
    let st_g = fsrs5_short_term_stability(5.0, Rating::Good, w);
    let st_e = fsrs5_short_term_stability(5.0, Rating::Easy, w);
    assert!(st_a < st_g && st_g < st_e);

    // Recall stability respects Hard < Good < Easy
    let rs_h = fsrs5_next_recall_stability(5.0, 10.0, 0.9, Rating::Hard, w);
    let rs_g = fsrs5_next_recall_stability(5.0, 10.0, 0.9, Rating::Good, w);
    let rs_e = fsrs5_next_recall_stability(5.0, 10.0, 0.9, Rating::Easy, w);
    assert!(rs_h < rs_g && rs_g < rs_e);

    // Difficulty damping never escapes [1, 10]
    let mut d = 1.0;
    for _ in 0..20 {
        d = fsrs5_next_difficulty(d, Rating::Easy, w);
        assert!((1.0..=10.0).contains(&d));
    }

    // Preview on Review card maintains Again < Hard < Good < Easy ordering
    let mut card = Card::new(1, 1, "Test", 0, NOW_S);
    card.state = CardState::Review;
    card.interval_days = 10;
    card.stability = 10.0;
    card.difficulty = 5.0;
    card.last_review_epoch = Some(NOW_S - 10 * SECONDS_PER_DAY);
    let prev = preview_all(&card, &DeckOptions::default(), NOW_S);
    assert!(prev.again.is_lapse);
    assert!(prev.again.interval_secs < prev.hard.interval_secs);
    assert!(prev.hard.interval_secs < prev.good.interval_secs);
    assert!(prev.good.interval_secs < prev.easy.interval_secs);
}

#[test]
fn sm2_math_ease_bounds_and_lapse_new_interval() {
    let opts = DeckOptions {
        scheduler: SchedulerKind::Sm2,
        hard_multiplier: 1.2,
        easy_bonus: 1.3,
        lapse_new_interval: 0.25,
        ..DeckOptions::default()
    };
    let mut card = Card::new(1, 1, "Test", 0, NOW_S);
    card.state = CardState::Review;
    card.interval_days = 20;
    card.ease = 1.35;

    let prev = preview_all(&card, &opts, NOW_S);
    // Ease clamps at 1.30 minimum!
    assert!((prev.again.card.ease - 1.30).abs() < 1e-6);
    assert!((prev.hard.card.ease - 1.30).abs() < 1e-6);
    assert!((prev.good.card.ease - 1.35).abs() < 1e-6);
    assert!((prev.easy.card.ease - 1.50).abs() < 1e-6);

    // Lapse preserves 25% of prior interval (5 days)
    assert_eq!(prev.again.card.interval_days, 5);
    assert_eq!(prev.again.card.state, CardState::Relearning);
    assert_eq!(prev.again.card.lapses, 1);
    assert!(prev.hard.card.interval_days < prev.good.card.interval_days);
    assert!(prev.good.card.interval_days < prev.easy.card.interval_days);
}

#[test]
fn learning_steps_and_interval_formatting() {
    assert_eq!(parse_steps("1m 10m 1d"), vec![60, 600, 86_400]);
    assert_eq!(parse_steps("5, 30m, 2h"), vec![300, 1_800, 7_200]);
    assert_eq!(parse_steps("bad"), vec![600]);
    assert_eq!(format_interval_secs(30), "<1m");
    assert_eq!(format_interval_secs(600), "10m");
    assert_eq!(format_interval_secs(7_200), "2h");
    assert_eq!(format_interval_secs(4 * 86_400), "4d");
    assert_eq!(format_interval_secs(90 * 86_400), "3.0mo");
    assert_eq!(format_interval_secs(400 * 86_400), "1.1y");

    let opts = DeckOptions {
        learning_steps: "1m 10m".into(),
        ..DeckOptions::default()
    };
    let card = Card::new(1, 1, "Test", 0, NOW_S);
    let p1 = preview_all(&card, &opts, NOW_S);
    assert_eq!(p1.again.label, "1m");
    assert_eq!(p1.good.label, "10m");
    assert_eq!(p1.good.card.state, CardState::Learning);
    assert_eq!(p1.good.card.step_index, 1);
    // Step 2 Good graduates to Review
    let p2 = preview_all(&p1.good.card, &opts, NOW_S + 600);
    assert_eq!(p2.good.card.state, CardState::Review);
    assert!(p2.good.card.interval_days >= 1);
}

#[test]
fn sibling_burying_leech_detection_and_multi_step_undo() {
    let mut rt = new_seeded_rt();
    // Create a BasicReversed note (produces 2 sibling cards)
    rt.note_draft.deck = "SibDeck".into();
    rt.note_draft.note_type = NoteType::BasicReversed;
    rt.note_draft.front = "Alpha".into();
    rt.note_draft.back = "One".into();
    assert!(rt.save_note_draft(NOW_S));

    let sibs: Vec<u64> = rt.cards.iter().filter(|c| c.deck == "SibDeck").map(|c| c.id).collect();
    assert_eq!(sibs.len(), 2);

    rt.start_study_deck("SibDeck", NOW_MS);
    let first = rt.current_card_id.unwrap();
    let other = sibs.iter().copied().find(|&id| id != first).unwrap();
    let outbox_before = rt.outbox.len();
    let revlog_before = rt.revlog.len();
    let daily_before = rt.meta.daily.reviewed;

    assert!(rt.answer_current(Rating::Easy, NOW_MS + 5_000));
    assert!(rt.find_card(other).unwrap().is_buried_today(NOW_S / SECONDS_PER_DAY));
    assert_eq!(rt.outbox.len(), outbox_before + 1);
    assert_eq!(rt.revlog.len(), revlog_before + 1);
    assert_eq!(rt.meta.daily.reviewed, daily_before + 1);

    // Undo restores card, unburies sibling, drops revlog & outbox & daily counter!
    assert!(rt.undo(NOW_MS + 6_000));
    assert!(!rt.find_card(other).unwrap().is_buried_today(NOW_S / SECONDS_PER_DAY));
    assert_eq!(rt.find_card(first).unwrap().state, CardState::New);
    assert_eq!(rt.outbox.len(), outbox_before);
    assert_eq!(rt.revlog.len(), revlog_before);
    assert_eq!(rt.meta.daily.reviewed, daily_before);

    // Test leech detection + auto-suspend + undo
    rt.ensure_deck("LeechDeck");
    if let Some(d) = rt.meta.decks.iter_mut().find(|d| d.name == "LeechDeck") {
        d.options.leech_threshold = 4;
        d.options.auto_suspend_leeches = true;
    }
    let nid = rt.meta.next_note_id;
    rt.meta.next_note_id += 1;
    rt.notes.push(Note {
        id: nid,
        note_type: NoteType::Basic,
        deck: "LeechDeck".into(),
        front: "Hard Fact".into(),
        back: "Answer".into(),
        extra: String::new(),
        tags: vec!["hard".into()],
        marked: false,
        remote_note_id: None,
        created_epoch: NOW_S,
    });
    let cid = rt.meta.next_card_id;
    rt.meta.next_card_id += 1;
    let mut lc = Card::new(cid, nid, "LeechDeck", 0, NOW_S);
    lc.state = CardState::Review;
    lc.interval_days = 10;
    lc.stability = 10.0;
    lc.difficulty = 7.0;
    lc.lapses = 3; // Next Again hits threshold 4!
    lc.due_epoch = NOW_S - 10;
    rt.cards.push(lc);

    rt.start_study_deck("LeechDeck", NOW_MS);
    assert!(rt.answer_current(Rating::Again, NOW_MS + 3_000));
    assert!(rt.find_note(nid).unwrap().has_tag("leech"));
    assert!(rt.find_card(cid).unwrap().suspended);

    // Undo clears leech tag & unsuspends
    assert!(rt.undo(NOW_MS + 4_000));
    assert!(!rt.find_note(nid).unwrap().has_tag("leech"));
    assert!(!rt.find_card(cid).unwrap().suspended);
    assert_eq!(rt.find_card(cid).unwrap().lapses, 3);
}

#[test]
fn cloze_type_in_diff_and_furigana_html_sanitizer() {
    let text = "In {{c1::Rust::language}}, {{c2::borrow checking}} prevents {{c1::data races}}.";
    assert_eq!(extract_cloze_ordinals(text), vec![1, 2]);
    assert_eq!(
        render_cloze(text, 1, false),
        "In [language], borrow checking prevents [...]."
    );
    assert_eq!(
        render_cloze(text, 1, true),
        "In [Rust], borrow checking prevents [data races]."
    );
    assert_eq!(
        render_cloze(text, 2, false),
        "In Rust, [...] prevents data races."
    );

    let (clean_f, target) = extract_type_in("Spell trait:\n{{type:Send}}", "Send");
    assert_eq!(clean_f, "Spell trait:");
    assert_eq!(target.as_deref(), Some("Send"));

    let exact = diff_type_answer("  Send  ", "Send");
    assert!(exact.exact_match);

    let wrong = diff_type_answer("SndX", "Send");
    assert!(!wrong.exact_match);
    assert!(wrong.typed_display.contains("[X]"));
    assert!(wrong.expected_display.contains("{e}"));
    assert!(wrong.ops.iter().any(|op| matches!(op, DiffOp::Wrong('X'))));
    assert!(wrong.ops.iter().any(|op| matches!(op, DiffOp::Missing('e'))));

    let html = "<ruby>図書館<rt>としょかん</rt></ruby> &amp; 新聞[しんぶん]<br><b>Read</b> [sound:lib.mp3] {{hint:book place}}";
    let with_furi = strip_anki_markup(html, true);
    assert!(with_furi.text.contains("図書館 (としょかん)"));
    assert!(with_furi.text.contains("新聞 (しんぶん)"));
    assert!(with_furi.text.contains("&"));
    assert!(!with_furi.text.contains("<b>"));
    assert!(!with_furi.text.contains("[sound:"));
    assert_eq!(with_furi.audio_tags, vec!["lib.mp3"]);
    assert_eq!(with_furi.hints, vec!["book place"]);

    let no_furi = strip_anki_markup(html, false);
    assert!(!no_furi.text.contains("としょかん"));
    assert!(!no_furi.text.contains("しんぶん"));
    assert!(no_furi.text.contains("図書館"));
    assert!(no_furi.text.contains("新聞"));
}

#[test]
fn anki_query_parser_supports_all_predicates_and_negation() {
    let note = Note {
        id: 10,
        note_type: NoteType::Basic,
        deck: "CS::Rust & Systems".into(),
        front: "What is ownership?".into(),
        back: "Memory model".into(),
        extra: "Zero GC".into(),
        tags: vec!["rust".into(), "leech".into()],
        marked: true,
        remote_note_id: None,
        created_epoch: NOW_S,
    };
    let mut card = Card::new(20, 10, "CS::Rust & Systems", 0, NOW_S);
    card.state = CardState::Review;
    card.due_epoch = NOW_S - 10;
    card.interval_days = 24;
    card.lapses = 9;
    card.flag = 2;

    let td = NOW_S / SECONDS_PER_DAY;
    assert!(matches_query("deck:CS tag:rust is:review is:due is:leech is:marked flag:2 prop:lapses>=8 prop:ivl>=20 ownership", &card, &note, NOW_S, td, 8));
    assert!(matches_query("deck:\"CS::Rust & Systems\"", &card, &note, NOW_S, td, 8));
    assert!(!matches_query("-tag:rust", &card, &note, NOW_S, td, 8));
    assert!(!matches_query("-is:leech", &card, &note, NOW_S, td, 8));
    assert!(!matches_query("flag:3", &card, &note, NOW_S, td, 8));
    assert!(matches_query("-is:suspended -flag:1 \"zero gc\"", &card, &note, NOW_S, td, 8));
}

#[test]
fn chunked_kv_storage_splits_500_plus_cards_and_cleans_stale_chunks() {
    let mut meta = AppMeta::default();
    let mut notes = Vec::new();
    let mut cards = Vec::new();
    let mut revlog = Vec::new();
    let mut outbox = Vec::new();

    // 600 rich cards with long text so total serialized size exceeds 160 KiB and spans multiple chunks!
    for i in 0..600u64 {
        let deck = format!("Deck::Sub{}", i % 10);
        let pad = "x".repeat(420);
        notes.push(Note {
            id: i + 1,
            note_type: NoteType::Basic,
            deck: deck.clone(),
            front: format!("Question #{i}: {pad}"),
            back: format!("Answer #{i}: {pad}"),
            extra: String::new(),
            tags: vec!["bulk".into()],
            marked: false,
            remote_note_id: None,
            created_epoch: NOW_S,
        });
        cards.push(Card::new(i + 1, i + 1, deck, 0, NOW_S));
    }
    for i in 0..600u64 {
        outbox.push(OutboxOp::AddNote {
            op_id: i + 1,
            note_id: i + 1,
            deck: "Bulk".into(),
            note_type: NoteType::Basic,
            front: format!("F{i}: {}", "y".repeat(260)),
            back: "B".into(),
            extra: String::new(),
            tags: vec![],
        });
    }

    let mut store: BTreeMap<String, String> = BTreeMap::new();
    save_all(&mut meta, &notes, &cards, &revlog, &outbox, |k, v| {
        if v.is_empty() {
            store.remove(k);
        } else {
            store.insert(k.to_string(), v.to_string());
        }
        0
    })
    .expect("save 600 cards");

    assert!(store.contains_key(KV_META_KEY));
    assert!(store.contains_key(KV_OUTBOX_KEY));
    assert!(meta.notes_chunks >= 3, "expected multiple note chunks, got {}", meta.notes_chunks);
    assert!(meta.outbox_chunks >= 2, "expected chunked outbox, got {}", meta.outbox_chunks);
    for (k, v) in &store {
        assert!(
            v.len() <= CHUNK_MAX_BYTES && v.len() < 256 * 1024,
            "KV key '{k}' value len {} exceeds chunk budget!",
            v.len()
        );
    }

    let loaded = load_collection(|k| store.get(k).cloned());
    assert_eq!(loaded.notes.len(), 600);
    assert_eq!(loaded.cards.len(), 600);
    assert_eq!(loaded.outbox.len(), 600);
    assert_eq!(loaded.notes[599].front, notes[599].front);

    // Shrink back to 5 cards and verify stale higher-numbered chunks are deleted!
    cards.truncate(5);
    notes.truncate(5);
    outbox.clear();
    revlog.clear();
    save_all(&mut meta, &notes, &cards, &revlog, &outbox, |k, v| {
        if v.is_empty() {
            store.remove(k);
        } else {
            store.insert(k.to_string(), v.to_string());
        }
        0
    })
    .expect("shrink save");
    assert_eq!(meta.cards_chunks, 1);
    assert!(!store.contains_key(&format!("{KV_CARDS_PREFIX}1")));
    assert!(!store.contains_key(KV_OUTBOX_KEY));
}

#[test]
fn ankiconnect_rpc_batching_and_partial_outbox_preservation() {
    let payload = build_rpc_payload("version", None, "secret123");
    assert!(payload.contains("\"version\":6"));
    assert!(payload.contains("\"key\":\"secret123\""));

    let bad_resp = parse_rpc_response(&HttpResponse {
        ok: true,
        status: 200,
        body: r#"{"result":null,"error":"valid api key must be provided"}"#.into(),
        error: None,
    });
    assert!(bad_resp.error.is_some());

    let outbox = vec![
        OutboxOp::AddNote {
            op_id: 1,
            note_id: 10,
            deck: "Test".into(),
            note_type: NoteType::Basic,
            front: "Q1".into(),
            back: "A1".into(),
            extra: String::new(),
            tags: vec![],
        },
        OutboxOp::SuspendCard {
            op_id: 2,
            card_id: 20,
            remote_card_id: Some(200),
            suspended: true,
        },
    ];

    let mut next_n = 100u64;
    let mut next_c = 100u64;
    let mut calls = 0usize;
    let report = run_sync_batch(
        "http://192.168.1.50:8765/",
        "secret-never-shown",
        "",
        &outbox,
        &[],
        0,
        &mut next_n,
        &mut next_c,
        NOW_S,
        |req| {
            calls += 1;
            let body = req.body.as_deref().unwrap_or("");
            let resp_body = if body.contains("\"version\"") && body.contains("\"action\":\"version\"") {
                r#"{"result":6,"error":null}"#
            } else if body.contains("\"addNote\"") {
                r#"{"result":999,"error":null}"#
            } else if body.contains("\"suspend\"") {
                // Simulate failure -> MUST preserve op_id=2 in remaining_outbox!
                r#"{"result":null,"error":"card locked"}"#
            } else if body.contains("\"deckNamesAndIds\"") {
                r#"{"result":{"Desktop::Lang":111},"error":null}"#
            } else if body.contains("\"findCards\"") {
                r#"{"result":[501],"error":null}"#
            } else if body.contains("\"cardsInfo\"") {
                r#"{"result":[{"cardId":501,"note":601,"deckName":"Desktop::Lang","modelName":"Basic","ord":0,"type":2,"queue":2,"interval":12,"factor":2500,"reps":4,"lapses":0,"flags":1,"fields":{"Front":{"value":"Hola"},"Back":{"value":"Hello"}}}],"error":null}"#
            } else if body.contains("\"notesInfo\"") {
                r#"{"result":[{"noteId":601,"tags":["synced"]}],"error":null}"#
            } else {
                r#"{"result":null,"error":"unexpected"}"#
            };
            HttpResponse {
                ok: true,
                status: 200,
                body: resp_body.into(),
                error: None,
            }
        },
    );

    assert!(calls <= MAX_REQUESTS_PER_SYNC);
    assert_eq!(report.pushed_ops, 1);
    assert_eq!(report.remaining_outbox.len(), 1);
    assert_eq!(report.remaining_outbox[0].op_id(), 2);
    assert_eq!(report.pulled_cards.len(), 1);
    assert_eq!(report.pulled_cards[0].remote_card_id, Some(501));
    assert_eq!(report.pulled_notes[0].tags, vec!["synced"]);
    // Secret must NEVER leak into report message or error
    assert!(!report.message.contains("secret-never-shown"));
    assert!(!report.error.as_deref().unwrap_or("").contains("secret-never-shown"));

    // TSV & JSON deck importers
    let tsv = parse_tsv_import("Q1\\tA1\\tExtra\\tt1 t2\\n{{c1::Cloze}}\\t\\tHint\\tcs", "Inbox");
    assert_eq!(tsv.len(), 2);
    assert_eq!(tsv[1].note_type, NoteType::Cloze);

    let json_notes = parse_json_deck_import(
        r#"{"deck":"Science","notes":[{"front":"H2O","back":"Water","type":"reversed","tags":["chem"]}]}"#,
        "Fallback",
    )
    .expect("json import");
    assert_eq!(json_notes[0].deck, "Science");
    assert_eq!(json_notes[0].note_type, NoteType::BasicReversed);
}

#[test]
fn audit_every_screen_and_overlay_layout_invariants() {
    let mut rt = new_seeded_rt();

    // 1. Deck Tree Browser
    let decks_view = render_screen(&rt, NOW_MS, "", "", false, "");
    assert!(
        serde_json::to_string(&decks_view)
            .unwrap()
            .contains(&format!("Anki v{}", env!("CARGO_PKG_VERSION")))
    );
    audit_view_invariants("01_decks", &decks_view);

    // 1b. Deck Tree with New Deck modal
    rt.new_deck_modal = true;
    rt.input_target = InputTarget::NewDeckName;
    audit_view_invariants("01b_decks_new_modal", &render_screen(&rt, NOW_MS, "", "", false, ""));
    rt.new_deck_modal = false;

    // 2. Study (Basic front & back)
    rt.start_study_deck("Japanese::JLPT N5::Vocab", NOW_MS);
    audit_view_invariants("02a_study_front_jp", &render_screen(&rt, NOW_MS + 4_000, "", "", false, ""));
    rt.hints_revealed = true;
    rt.answer_revealed = true;
    audit_view_invariants("02b_study_back_jp", &render_screen(&rt, NOW_MS + 6_000, "", "", false, ""));

    // 2c. Study Flag Picker overlay
    rt.study_overlay = StudyOverlay::FlagPicker;
    audit_view_invariants("02c_study_flags", &render_screen(&rt, NOW_MS, "", "", false, ""));

    // 2d. Study Card Info overlay
    rt.study_overlay = StudyOverlay::CardInfo;
    audit_view_invariants("02d_study_info", &render_screen(&rt, NOW_MS, "", "", false, ""));
    rt.study_overlay = StudyOverlay::None;

    // 2e. Study Type-In front & diff back
    let type_cid = rt
        .cards
        .iter()
        .find(|c| rt.find_note(c.note_id).is_some_and(|n| n.note_type == NoteType::TypeIn))
        .unwrap()
        .id;
    rt.start_custom_study("Type Test", vec![type_cid], false, NOW_MS);
    audit_view_invariants("02e_study_typein_front", &render_screen(&rt, NOW_MS, "", "", false, ""));
    rt.typed_answer = "SndX".into();
    rt.answer_revealed = true;
    audit_view_invariants("02f_study_typein_diff", &render_screen(&rt, NOW_MS, "", "", false, ""));

    // 3. Finished screen
    rt.screen = Screen::Finished;
    rt.session.studied = 12;
    rt.session.passed = 10;
    audit_view_invariants("03_finished", &render_screen(&rt, NOW_MS, "", "", false, ""));

    // 4. Custom Study
    rt.screen = Screen::CustomStudy;
    rt.banner = Some("Test banner".into());
    audit_view_invariants("04_custom", &render_screen(&rt, NOW_MS, "", "", false, ""));

    // 5. Browser & Inspector
    rt.screen = Screen::Browser;
    audit_view_invariants("05a_browser", &render_screen(&rt, NOW_MS, "", "", false, ""));
    rt.selected_browser_card_id = Some(rt.cards[0].id);
    rt.browser_show_inspector = true;
    audit_view_invariants("05b_browser_inspector", &render_screen(&rt, NOW_MS, "", "", false, ""));
    rt.browser_show_inspector = false;

    // 6. Note Editor (New & Edit)
    rt.open_new_note(Some("CS::Rust & Systems"));
    rt.note_draft.front = "Sample {{c1::cloze}}".into();
    audit_view_invariants("06a_editor_new", &render_screen(&rt, NOW_MS, "", "", false, ""));
    rt.note_draft.editing_note_id = Some(rt.notes[0].id);
    rt.note_draft.focused_field = 2;
    audit_view_invariants("06b_editor_edit", &render_screen(&rt, NOW_MS, "", "", false, ""));

    // 7. Deck Options & Delete Confirm
    rt.screen = Screen::DeckOptions;
    rt.options_deck_name = "World::Capitals".into();
    audit_view_invariants("07a_deck_options", &render_screen(&rt, NOW_MS, "", "", false, ""));
    rt.pending_delete_deck = true;
    audit_view_invariants("07b_deck_options_del", &render_screen(&rt, NOW_MS, "", "", false, ""));
    rt.pending_delete_deck = false;

    // 8. Statistics Dashboard
    rt.screen = Screen::Stats;
    audit_view_invariants("08_stats", &render_screen(&rt, NOW_MS, "", "", false, ""));

    // 9. Import
    rt.screen = Screen::Import;
    audit_view_invariants("09_import", &render_screen(&rt, NOW_MS, "", "", false, ""));

    // 10. Setup (MUST be full_canvas: false + native qr_handoff!)
    rt.screen = Screen::Setup;
    rt.meta.sync.qr_visible = true;
    let setup_view = render_screen(
        &rt,
        NOW_MS,
        "alice@example.com",
        "http://192.168.1.50:8765",
        true,
        "",
    );
    assert!(!setup_view.full_canvas, "Setup MUST be full_canvas: false!");
    let qr = setup_view.qr_handoff.as_ref().unwrap();
    assert_eq!(qr.url, "calico://anki-signin");
    assert_eq!(qr.title, "Connect Anki on Phone");
    assert!(!serde_json::to_string(&setup_view).unwrap().contains("secret"));
    assert!(setup_view.items[0].subtitle.contains("alice@example.com"));
    audit_view_invariants("10_setup", &setup_view);
}

#[test]
fn scratch_allocator_zero_leak_and_adversarial_fuzzing() {
    calico_reset_scratch();
    let p1 = calico_alloc(40);
    assert!(p1 != 0);
    for _ in 0..100 {
        let p = calico_alloc(1024);
        assert!(p != 0);
        calico_reset_scratch();
    }
    SCRATCH.with(|cell| {
        let a = cell.borrow();
        assert_eq!(a.len(), 0);
        assert!(a.capacity() <= 65_536);
    });

    // Adversarial inputs through dispatch_event & parsers
    let _ = dispatch_event(PluginEvent::Init);
    let huge = "漢字🚀<script>alert(1)</script>{{c999::unclosed".repeat(20);
    let _ = strip_anki_markup(&huge, true);
    let _ = extract_cloze_ordinals(&huge);
    let _ = diff_type_answer(&huge, "expected");
    let _ = parse_tsv_import(&huge, "Deck");
    let _ = parse_json_deck_import("{bad json", "Deck");
    let _ = dispatch_event(PluginEvent::SearchSubmit { query: huge });
    let _ = dispatch_event(PluginEvent::Action { id: "nonexistent:action".into() });
    let _ = dispatch_event(PluginEvent::CanvasTap { x: u16::MAX, y: u16::MAX });
    let _ = dispatch_event(PluginEvent::PageChange { page: usize::MAX });
}

#[test]
fn deck_tree_hierarchy_collapse_expand_and_rollup_counts() {
    let mut rt = new_seeded_rt();
    let tree_expanded = rt.build_deck_tree(NOW_S);
    let jp_root = tree_expanded.iter().find(|n| n.full_name == "Japanese").expect("Japanese parent");
    let jp_mid = tree_expanded.iter().find(|n| n.full_name == "Japanese::JLPT N5").expect("JLPT N5 parent");
    let jp_leaf = tree_expanded.iter().find(|n| n.full_name == "Japanese::JLPT N5::Vocab").expect("Vocab leaf");
    assert_eq!(jp_root.depth, 0);
    assert_eq!(jp_mid.depth, 1);
    assert_eq!(jp_leaf.depth, 2);
    assert!(jp_root.has_children);
    assert_eq!(jp_root.total_cards, jp_leaf.total_cards);
    assert_eq!(jp_root.new_due, jp_leaf.new_due);
    assert_eq!(jp_root.learn_due, jp_leaf.learn_due);
    assert_eq!(jp_root.rev_due, jp_leaf.rev_due);

    // Collapse Japanese -> descendants hidden, parent rollup stays intact!
    assert!(rt.handle_action("deck:toggle:Japanese", NOW_MS, "", "", "", |_| HttpResponse::default()));
    let tree_collapsed = rt.build_deck_tree(NOW_S);
    assert!(tree_collapsed.iter().any(|n| n.full_name == "Japanese"));
    assert!(!tree_collapsed.iter().any(|n| n.full_name == "Japanese::JLPT N5"));
    assert!(!tree_collapsed.iter().any(|n| n.full_name == "Japanese::JLPT N5::Vocab"));
    let jp_after = tree_collapsed.iter().find(|n| n.full_name == "Japanese").unwrap();
    assert!(jp_after.collapsed);
    assert_eq!(jp_after.total_cards, jp_leaf.total_cards);

    // Expand back -> visible again
    rt.handle_action("deck:toggle:Japanese", NOW_MS, "", "", "", |_| HttpResponse::default());
    assert!(rt.build_deck_tree(NOW_S).iter().any(|n| n.full_name == "Japanese::JLPT N5::Vocab"));
}

#[test]
fn ankiconnect_multi_batch_cursor_sync_respects_request_cap() {
    let mut rt = new_seeded_rt();
    let total_remote = 450usize;
    let all_ids: Vec<i64> = (1..=total_remote as i64).collect();
    let mut calls_batch1 = 0usize;

    rt.sync_with_ankiconnect("http://127.0.0.1:8765", "", "", NOW_S, |req| {
        calls_batch1 += 1;
        let body: serde_json::Value = serde_json::from_str(req.body.as_deref().unwrap_or("{}")).unwrap();
        let act = body["action"].as_str().unwrap_or("");
        let resp = match act {
            "version" => serde_json::json!({"result": 6, "error": null}),
            "deckNamesAndIds" => serde_json::json!({"result": {"Remote": 1}, "error": null}),
            "findCards" => serde_json::json!({"result": all_ids, "error": null}),
            "cardsInfo" => {
                let ids: Vec<i64> = body["params"]["cards"].as_array().unwrap().iter().filter_map(|v| v.as_i64()).collect();
                let cards: Vec<_> = ids.iter().map(|&cid| serde_json::json!({
                    "cardId": cid, "note": cid, "deckName": "Remote", "modelName": "Basic",
                    "ord": 0, "type": 0, "queue": 0, "interval": 0, "factor": 2500, "reps": 0, "lapses": 0, "flags": 0,
                    "fields": {"Front": {"value": format!("Q{cid}")}, "Back": {"value": format!("A{cid}")}}
                })).collect();
                serde_json::json!({"result": cards, "error": null})
            }
            "notesInfo" => {
                let ids: Vec<i64> = body["params"]["notes"].as_array().unwrap().iter().filter_map(|v| v.as_i64()).collect();
                let notes: Vec<_> = ids.iter().map(|&nid| serde_json::json!({"noteId": nid, "tags": []})).collect();
                serde_json::json!({"result": notes, "error": null})
            }
            _ => serde_json::json!({"result": null, "error": "unexpected"}),
        };
        HttpResponse { ok: true, status: 200, body: resp.to_string(), error: None }
    });
    assert!(calls_batch1 <= MAX_REQUESTS_PER_SYNC);
    assert!(rt.cards.iter().filter(|c| c.deck == "Remote").count() == total_remote);
    assert!(rt.meta.sync.cursor_card_ids.is_empty());
    assert_eq!(rt.meta.sync.cursor_offset, 0);
}

#[test]
fn cloze_edit_adds_new_sibling_and_input_target_routing_is_exact() {
    let mut rt = new_seeded_rt();
    rt.open_new_note(Some("EditDeck"));
    rt.handle_action("composer:type:cloze", NOW_MS, "", "", "", |_| HttpResponse::default());
    rt.handle_search_submit("{{c1::One}} only".into(), NOW_MS);
    rt.handle_action("composer:focus:tags", NOW_MS, "", "", "", |_| HttpResponse::default());
    rt.handle_search_submit("alpha beta".into(), NOW_MS);
    assert!(rt.save_note_draft(NOW_S));

    let nid = rt.notes.iter().find(|n| n.deck == "EditDeck").unwrap().id;
    assert_eq!(rt.cards.iter().filter(|c| c.note_id == nid).count(), 1);
    assert_eq!(rt.find_note(nid).unwrap().tags, vec!["alpha", "beta"]);

    // Edit note to add c2 -> generates second cloze card AND queues Cloze Text field op!
    assert!(rt.open_edit_note(nid));
    rt.handle_search_submit("{{c1::One}} and {{c2::Two}}".into(), NOW_MS);
    assert!(rt.save_note_draft(NOW_S));
    assert_eq!(rt.cards.iter().filter(|c| c.note_id == nid).count(), 2);
    let last_op = rt.outbox.last().expect("update op");
    let (action, params) = crate::anki_connect::map_outbox_to_rpc(last_op);
    assert_eq!(action, "updateNoteFields");
    assert!(params.unwrap()["note"]["fields"].get("Text").is_some());

    // Confirm input_target isolates BrowserSearch, CustomQuery, NewDeckName, ImportData
    rt.handle_action("nav:browse", NOW_MS, "", "", "", |_| HttpResponse::default());
    rt.handle_search_submit("deck:CS".into(), NOW_MS);
    assert_eq!(rt.meta.browser_query, "deck:CS");

    rt.handle_action("nav:custom", NOW_MS, "", "", "", |_| HttpResponse::default());
    rt.handle_search_submit("is:leech".into(), NOW_MS);
    assert_eq!(rt.meta.custom_query, "is:leech");

    rt.handle_action("nav:import", NOW_MS, "", "", "", |_| HttpResponse::default());
    rt.handle_search_submit("Front\\tBack".into(), NOW_MS);
    assert_eq!(rt.meta.import_input, "Front\\tBack");
}

#[test]
fn empty_collection_and_banner_states_render_cleanly() {
    let mut meta = AppMeta::default();
    meta.seeded = true; // Prevent auto-seed to verify true empty collection!
    let mut rt = AnkiRuntime::from_loaded(meta, Vec::new(), Vec::new(), Vec::new(), Vec::new(), NOW_MS);
    rt.banner = Some("Empty state banner check".into());

    audit_view_invariants("empty_decks", &render_screen(&rt, NOW_MS, "", "", false, ""));
    rt.screen = Screen::Browser;
    audit_view_invariants("empty_browser", &render_screen(&rt, NOW_MS, "", "", false, ""));
    rt.screen = Screen::Stats;
    let stats = rt.compute_analytics(NOW_S);
    assert!(!stats.true_retention_pct.is_nan());
    assert!(!stats.avg_retrievability_pct.is_nan());
    audit_view_invariants("empty_stats", &render_screen(&rt, NOW_MS, "", "", false, ""));
    rt.screen = Screen::Import;
    audit_view_invariants("empty_import", &render_screen(&rt, NOW_MS, "", "", false, ""));
    rt.screen = Screen::NoteEditor;
    audit_view_invariants("empty_editor_banner", &render_screen(&rt, NOW_MS, "", "", false, ""));
}

#[test]
fn audit_round2_utf8_query_cloze_paths_nested_braces_diff_and_html() {
    let note = Note {
        id: 1,
        note_type: NoteType::Basic,
        deck: "JP".into(),
        front: "日本語のテスト".into(),
        back: "test".into(),
        extra: String::new(),
        tags: vec![],
        marked: false,
        remote_note_id: None,
        created_epoch: NOW_S,
    };
    let card = Card::new(1, 1, "JP", 0, NOW_S);
    // Must NEVER panic on multi-byte UTF-8 >= 5 bytes!
    assert!(matches_query("日本語", &card, &note, NOW_S, NOW_S / SECONDS_PER_DAY, 8));
    let _ = matches_query("東京", &card, &note, NOW_S, NOW_S / SECONDS_PER_DAY, 8);
    let _ = matches_query("ééééé", &card, &note, NOW_S, NOW_S / SECONDS_PER_DAY, 8);

    // Balanced braces & Rust `::` paths
    assert_eq!(
        render_cloze("Code: {{c1::fn f() { { 1 } }}}", 1, true),
        "Code: [fn f() { { 1 } }]"
    );
    assert_eq!(
        render_cloze("Use {{c1::std::vec::Vec}} here.", 1, false),
        "Use [...] here."
    );
    assert_eq!(
        render_cloze("Use {{c1::std::vec::Vec}} here.", 1, true),
        "Use [std::vec::Vec] here."
    );
    assert_eq!(
        render_cloze("Use {{c1::std::vec::Vec::heap list}} here.", 1, false),
        "Use [heap list] here."
    );

    // Diff preserves literal `][` and marks >128 char mismatch clearly
    let code_diff = diff_type_answer("arr[0][1]X", "arr[0][1]Y");
    assert!(!code_diff.exact_match);
    assert!(code_diff.typed_display.contains("arr[0][1]"));
    let long_a = format!("{}A", "x".repeat(135));
    let long_b = format!("{}B", "x".repeat(135));
    let long_diff = diff_type_answer(&long_a, &long_b);
    assert!(!long_diff.exact_match);
    assert!(long_diff.typed_display.contains("[...]"));

    // Attribute-bearing <ruby>, <script>, and <style> body stripping
    let html = "<style>body{color:red;}</style><script>alert(1)</script><ruby class=\"jp\">漢<rt lang=\"ja\">かん</rt></ruby>";
    let off = strip_anki_markup(html, false);
    assert!(!off.text.contains("color:red"));
    assert!(!off.text.contains("alert(1)"));
    assert!(!off.text.contains("かん"));
    assert_eq!(off.text.trim(), "漢");
    let on = strip_anki_markup(html, true);
    assert_eq!(on.text.trim(), "漢 (かん)");
}

#[test]
fn audit_round2_sync_due_fields_outbox_protection_and_field_order() {
    // 1. ReviewSync (queue == 2) MUST NOT push Unix epoch into `due` — uses `setDueDate` instead!
    let op = OutboxOp::ReviewSync {
        op_id: 9,
        card_id: 5,
        remote_card_id: Some(500),
        state: CardState::Review,
        rating: 3,
        due_epoch: NOW_S + 10 * SECONDS_PER_DAY,
        interval_days: 10,
        ease: 2500,
        reps: 4,
        lapses: 0,
        flag: 1,
    };
    let (act, params) = crate::anki_connect::map_outbox_to_rpc(&op);
    assert_eq!(act, "setSpecificValueOfCard");
    let keys_str = params.unwrap()["keys"].to_string();
    assert!(keys_str.contains("\"type\"") && keys_str.contains("\"queue\"") && keys_str.contains("\"ivl\""));
    assert!(!keys_str.contains("\"due\""), "queue=2 MUST NOT push Unix epoch into cards.due!");
    let (due_act, due_params) = crate::anki_connect::map_review_due_rpc(&op, NOW_S).expect("setDueDate");
    assert_eq!(due_act, "setDueDate");
    assert_eq!(due_params["cards"][0], 500);
    assert_eq!(due_params["days"], "10");

    // Learning/Relearning (queue == 1) STILL includes Unix epoch `due` and omits `setDueDate`
    let lrn_op = OutboxOp::ReviewSync {
        op_id: 10,
        card_id: 6,
        remote_card_id: Some(501),
        state: CardState::Learning,
        rating: 1,
        due_epoch: NOW_S + 600,
        interval_days: 0,
        ease: 2500,
        reps: 1,
        lapses: 0,
        flag: 0,
    };
    let (_, lrn_params) = crate::anki_connect::map_outbox_to_rpc(&lrn_op);
    assert!(lrn_params.unwrap()["keys"].to_string().contains("\"due\""));
    assert!(crate::anki_connect::map_review_due_rpc(&lrn_op, NOW_S).is_none());

    // 2. Pulled Review card with interval=180 & mod=NOW_S is NOT due now,
    //    AND local dirty card with pending outbox op is NOT clobbered!
    let mut rt = new_seeded_rt();
    let local_nid = rt.meta.next_note_id;
    rt.meta.next_note_id += 1;
    rt.notes.push(Note {
        id: local_nid,
        note_type: NoteType::Basic,
        deck: "SyncDeck".into(),
        front: "LocalQ".into(),
        back: "LocalA".into(),
        extra: String::new(),
        tags: vec![],
        marked: false,
        remote_note_id: Some(901),
        created_epoch: NOW_S,
    });
    let local_cid = rt.meta.next_card_id;
    rt.meta.next_card_id += 1;
    let mut local_c = Card::new(local_cid, local_nid, "SyncDeck", 0, NOW_S);
    local_c.remote_card_id = Some(801);
    local_c.interval_days = 42; // offline review
    local_c.reps = 9;
    rt.cards.push(local_c);
    rt.outbox.push(OutboxOp::ReviewSync {
        op_id: 99,
        card_id: local_cid,
        remote_card_id: Some(801),
        state: CardState::Review,
        rating: 3,
        due_epoch: NOW_S + 42 * SECONDS_PER_DAY,
        interval_days: 42,
        ease: 2500,
        reps: 9,
        lapses: 0,
        flag: 0,
    });

    rt.sync_with_ankiconnect("http://127.0.0.1:8765", "", "", NOW_S, |req| {
        let body: serde_json::Value = serde_json::from_str(req.body.as_deref().unwrap_or("{}")).unwrap();
        let a = body["action"].as_str().unwrap_or("");
        let resp = match a {
            "version" => serde_json::json!({"result": 6, "error": null}),
            "setSpecificValueOfCard" => serde_json::json!({"result": null, "error": "offline lock"}),
            "deckNamesAndIds" => serde_json::json!({"result": {"SyncDeck": 1}, "error": null}),
            "findCards" => serde_json::json!({"result": [801, 802], "error": null}),
            "cardsInfo" => serde_json::json!({"result": [
                {"cardId": 801, "note": 901, "deckName": "SyncDeck", "modelName": "Basic", "ord": 0, "type": 2, "queue": 2, "interval": 1, "mod": NOW_S, "factor": 2500, "reps": 1, "lapses": 0, "flags": 0, "fields": {"Front": {"value": "Remote"}, "Back": {"value": "A"}}},
                {"cardId": 802, "note": 902, "deckName": "SyncDeck", "modelName": "CustomModel", "ord": 0, "type": 2, "queue": 2, "interval": 180, "mod": NOW_S, "factor": 2500, "reps": 7, "lapses": 0, "flags": 0, "fields": {"Audio": {"order": 2, "value": "audio.mp3"}, "Meaning": {"order": 1, "value": "Hello"}, "Kanji": {"order": 0, "value": "Term"}}}
            ], "error": null}),
            "notesInfo" => serde_json::json!({"result": [{"noteId": 901, "tags": []}, {"noteId": 902, "tags": []}], "error": null}),
            _ => serde_json::json!({"result": null, "error": "unexpected"}),
        };
        HttpResponse { ok: true, status: 200, body: resp.to_string(), error: None }
    });

    // Local dirty card MUST stay at ivl=42, reps=9 (not clobbered by remote ivl=1!)
    assert_eq!(rt.find_card(local_cid).unwrap().interval_days, 42);
    assert_eq!(rt.find_card(local_cid).unwrap().reps, 9);
    // Remote card 802 MUST have due_epoch ~ +180d, NOT due now!
    let c802 = rt.cards.iter().find(|c| c.remote_card_id == Some(802)).unwrap();
    assert!(c802.due_epoch >= NOW_S + 179 * SECONDS_PER_DAY);
    // CustomModel fields MUST follow numeric `order` (0=Term, 1=Hello, 2=audio.mp3)!
    let n802 = rt.find_note(c802.note_id).unwrap();
    assert_eq!(n802.front, "Term");
    assert_eq!(n802.back, "Hello");
    assert_eq!(n802.extra, "audio.mp3");

    // TSV preserves literal `\n` when real tabs exist, and detects `{{c2::...}}`
    let tsv = parse_tsv_import("println!(\"hi\\n\")\tMacro\t\tcode\nFoo {{c2::bar}}\t\t\tcloze", "Code");
    assert_eq!(tsv.len(), 2);
    assert!(tsv[0].front.contains("\\n"));
    assert_eq!(tsv[1].note_type, NoteType::Cloze);
}

#[test]
fn audit_round2_fsrs_early_review_undo_cram_leech_dedup_and_virtual_opts() {
    let mut rt = new_seeded_rt();

    // 1. Virtual parent `Medicine` displays SM-2 matching sole child `Cell Biology`
    let tree = rt.build_deck_tree(NOW_S);
    let med = tree.iter().find(|n| n.full_name == "Medicine").unwrap();
    assert_eq!(med.scheduler_label, "SM-2");

    // 2. Opening Opts on virtual parent `CS` does NOT materialize an empty ghost deck
    let decks_before = rt.meta.decks.len();
    rt.handle_action("deck:opts:CS", NOW_MS, "", "", "", |_| HttpResponse::default());
    assert_eq!(rt.meta.decks.len(), decks_before);

    // 3. Early FSRS-5 review (1d elapsed on 30d card) produces much smaller stability boost than 30d elapsed
    let mut c_early = Card::new(900, 1, "World::Capitals", 0, NOW_S);
    c_early.state = CardState::Review;
    c_early.interval_days = 30;
    c_early.stability = 30.0;
    c_early.difficulty = 5.0;
    c_early.last_review_epoch = Some(NOW_S - SECONDS_PER_DAY);
    let p_early = preview_all(&c_early, &DeckOptions::default(), NOW_S);
    let mut c_due = c_early.clone();
    c_due.last_review_epoch = Some(NOW_S - 30 * SECONDS_PER_DAY);
    let p_due = preview_all(&c_due, &DeckOptions::default(), NOW_S);
    assert!(p_early.good.card.stability < p_due.good.card.stability);

    // 4. Backward clock skew never wipes daily counters
    let reviewed_before = rt.meta.daily.reviewed;
    rt.ensure_daily_rollover(NOW_S - 5 * SECONDS_PER_DAY);
    assert_eq!(rt.meta.daily.reviewed, reviewed_before);

    // 5. Pure cram answer + undo does NOT corrupt daily.reviewed, and cram excluded from SRS analytics!
    let cid = rt.cards[0].id;
    let total_before = rt.compute_analytics(NOW_S).today_reviewed;
    rt.start_custom_study("Pure Cram", vec![cid], false, NOW_MS);
    assert!(rt.answer_current(Rating::Good, NOW_MS + 3_000));
    assert_eq!(rt.meta.daily.reviewed, reviewed_before);
    assert_eq!(rt.compute_analytics(NOW_S).today_reviewed, total_before);
    assert!(rt.undo(NOW_MS + 4_000));
    assert_eq!(rt.meta.daily.reviewed, reviewed_before);

    // 6. Cloze edit removing c2 cleans up orphaned c2 sibling card
    rt.open_new_note(Some("ClozeTrim"));
    rt.handle_action("composer:type:cloze", NOW_MS, "", "", "", |_| HttpResponse::default());
    rt.handle_search_submit("{{c1::A}} and {{c2::B}}".into(), NOW_MS);
    assert!(rt.save_note_draft(NOW_S));
    let nid = rt.notes.iter().find(|n| n.deck == "ClozeTrim").unwrap().id;
    assert_eq!(rt.cards.iter().filter(|c| c.note_id == nid).count(), 2);
    assert!(rt.open_edit_note(nid));
    rt.handle_search_submit("Only {{c1::A}} now".into(), NOW_MS);
    assert!(rt.save_note_draft(NOW_S));
    assert_eq!(rt.cards.iter().filter(|c| c.note_id == nid).count(), 1);

    // 7. Leech lapse when already tagged `leech` does NOT push duplicate AddTags op
    let leech_cid = rt
        .cards
        .iter()
        .find(|c| rt.find_note(c.note_id).is_some_and(|n| n.has_tag("leech")))
        .unwrap()
        .id;
    rt.start_custom_study("Leech Check", vec![leech_cid], true, NOW_MS);
    let outbox_pre = rt.outbox.len();
    assert!(rt.answer_current(Rating::Again, NOW_MS + 2_000));
    let add_tag_ops = rt.outbox[outbox_pre..]
        .iter()
        .filter(|o| matches!(o, OutboxOp::AddTags { tags, .. } if tags == "leech"))
        .count();
    assert_eq!(add_tag_ops, 0, "duplicate leech AddTags should not be queued");
}

#[test]
fn v011_config_changed_updates_defaults_and_runs_handshake_sync() {
    use std::cell::RefCell;
    use std::rc::Rc;

    let mut rt = new_seeded_rt();
    // Seed a stale error to verify ConfigChanged clears it.
    rt.meta.sync.last_error = Some("Old timeout".into());

    // 1. Verify zero-jargon Setup UX: full_canvas: false, AnkiWeb Account FIRST, Phone QR primary, no jargon!
    rt.screen = Screen::Setup;
    let setup_view = render_screen(&rt, NOW_MS, "", "", false, "");
    audit_view_invariants("v020_setup_unconfigured", &setup_view);
    assert!(!setup_view.full_canvas);
    assert_eq!(setup_view.subtitle.as_deref(), Some("AnkiWeb sign-in & .apkg import"));
    assert_eq!(setup_view.items.len(), 4);
    assert_eq!(setup_view.items[0].id, "ankiweb_account");
    assert_eq!(setup_view.items[0].title, "AnkiWeb Account");
    assert!(setup_view.items[0].subtitle.contains("Not signed in"));
    assert_eq!(setup_view.actions[0].id, "setup:phone_qr");
    assert_eq!(setup_view.actions[0].label, "Sign in / Import on Phone (QR)");
    assert!(setup_view.actions[0].primary);
    let setup_json = serde_json::to_string(&setup_view).unwrap();
    for jargon in ["JSON-RPC", "AnkiConnect", "2055492159", "API key", "endpoint", "OAuth", "add-on"] {
        assert!(!setup_json.contains(jargon), "Setup UI leaked jargon {jargon}: {setup_json}");
    }

    // 2. Simulate /anki-signin saving sm2, out-of-range retention (0.99 -> clamped to 0.97), and new URL.
    let actions: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let act_c = actions.clone();
    let dirty = rt.handle_config_changed(
        "sm2",
        "0.99",
        "http://192.168.1.50:8765",
        "secret_key_123",
        "Japanese",
        NOW_MS,
        move |req| {
            let body: serde_json::Value =
                serde_json::from_str(req.body.as_deref().unwrap_or("{}")).unwrap();
            let act = body["action"].as_str().unwrap_or("").to_string();
            act_c.borrow_mut().push(act.clone());
            let resp_body = match act.as_str() {
                "version" => r#"{"result":6,"error":null}"#,
                "deckNamesAndIds" => r#"{"result":{"Japanese":10},"error":null}"#,
                "findCards" => r#"{"result":[],"error":null}"#,
                _ => r#"{"result":null,"error":null}"#,
            };
            HttpResponse {
                ok: true,
                status: 200,
                body: resp_body.into(),
                error: None,
            }
        },
    );
    assert!(dirty);
    assert_eq!(rt.meta.default_scheduler, SchedulerKind::Sm2);
    assert!((rt.meta.default_retention - 0.97).abs() < 1e-9);
    assert_eq!(rt.meta.sync.last_configured_url, "http://192.168.1.50:8765");
    assert!(rt.meta.sync.last_error.is_none());
    assert!(rt.meta.sync.last_sync_epoch.is_some());
    assert!(
        rt.banner
            .as_deref()
            .is_some_and(|b| b.starts_with("Desktop Sync connected — synced!")),
        "unexpected banner: {:?}",
        rt.banner
    );
    assert!(actions.borrow().contains(&"version".to_string()));
    assert!(actions.borrow().contains(&"deckNamesAndIds".to_string()));

    // 3. Changing only retention (same URL) updates clamped retention (0.50 -> 0.70) without redundant RPC.
    let calls_before = actions.borrow().len();
    let act_c2 = actions.clone();
    rt.handle_config_changed(
        "fsrs5",
        "0.50",
        "http://192.168.1.50:8765",
        "secret_key_123",
        "Japanese",
        NOW_MS + 10_000,
        move |_| {
            act_c2.borrow_mut().push("unexpected".into());
            HttpResponse::default()
        },
    );
    assert_eq!(rt.meta.default_scheduler, SchedulerKind::Fsrs5);
    assert!((rt.meta.default_retention - 0.70).abs() < 1e-9);
    assert_eq!(actions.borrow().len(), calls_before);

    // 4. Changing URL to unreachable endpoint sets actionable error without panicking.
    rt.handle_config_changed(
        "fsrs5",
        "0.90",
        "http://192.168.1.99:8765",
        "",
        "",
        NOW_MS + 20_000,
        |_| HttpResponse {
            ok: false,
            status: 0,
            body: String::new(),
            error: Some("connection refused".into()),
        },
    );
    assert!(rt.meta.sync.last_error.is_some());
    assert!(rt.banner.is_some());

    // 5. Clearing URL clears stale error and notes offline starter decks cleanly.
    rt.handle_config_changed("fsrs5", "0.90", "", "", "", NOW_MS + 30_000, |_| {
        panic!("must not fetch when URL is cleared");
    });
    assert!(rt.meta.sync.last_error.is_none());
    assert!(rt.banner.as_deref().is_some_and(|b| b.contains("offline")));

    // 6. Verify backward-compatible deserialization of v0.1.0 SyncState without last_configured_url.
    let old_json = r#"{"last_sync_epoch":null,"last_status":"","last_error":null,"cursor_offset":0,"qr_visible":false,"pending_reset_confirm":false,"last_pulled_cards":0,"last_pushed_ops":0}"#;
    let parsed: crate::model::SyncState = serde_json::from_str(old_json).unwrap();
    assert!(parsed.last_configured_url.is_empty());

    // 7. Verify ConfigChanged reloads KV immediately when host imports AnkiWeb decks & shows banner.
    crate::MOCK_KV.with(|m| m.borrow_mut().clear());
    crate::MOCK_CONFIG.with(|m| m.borrow_mut().clear());
    crate::CACHED_RT.with(|s| *s.borrow_mut() = None);
    let _ = dispatch_event(PluginEvent::Init);
    let _ = dispatch_event(PluginEvent::Action {
        id: "nav:setup".into(),
    });
    let _ = dispatch_event(PluginEvent::Action {
        id: "setup:phone_qr".into(),
    });
    // Simulate host writing an imported AnkiWeb collection directly into KV + setting ankiweb_email.
    let mut imported_meta = crate::model::AppMeta {
        seeded: true,
        next_note_id: 2,
        next_card_id: 2,
        notes_chunks: 1,
        cards_chunks: 1,
        decks: vec![crate::model::DeckMeta::new("Spanish::Core", DeckOptions::default())],
        ..crate::model::AppMeta::default()
    };
    imported_meta.sync.last_sync_epoch = Some((NOW_MS / 1000) + 50);
    imported_meta.sync.last_pulled_cards = 1;
    imported_meta.sync.last_status =
        "Synced 1 cards across 1 decks from AnkiWeb (alice@example.com).".into();
    let imported_note = Note {
        id: 1,
        note_type: NoteType::Basic,
        deck: "Spanish::Core".into(),
        front: "Gato".into(),
        back: "Cat".into(),
        extra: String::new(),
        tags: vec![],
        marked: false,
        remote_note_id: Some(777),
        created_epoch: NOW_MS / 1000,
    };
    let imported_card = Card {
        remote_card_id: Some(888),
        ..Card::new(1, 1, "Spanish::Core", 0, NOW_MS / 1000)
    };
    crate::MOCK_KV.with(|m| {
        let mut map = m.borrow_mut();
        map.insert(
            crate::storage::KV_META_KEY.into(),
            serde_json::to_string(&imported_meta).unwrap(),
        );
        map.insert(
            format!("{}0", crate::storage::KV_NOTES_PREFIX),
            serde_json::to_string(&vec![imported_note]).unwrap(),
        );
        map.insert(
            format!("{}0", crate::storage::KV_CARDS_PREFIX),
            serde_json::to_string(&vec![imported_card]).unwrap(),
        );
    });
    crate::MOCK_CONFIG.with(|m| {
        m.borrow_mut()
            .insert("ankiweb_email".into(), "alice@example.com".into());
    });
    let after_bytes = dispatch_event(PluginEvent::ConfigChanged);
    let after_view: serde_json::Value = serde_json::from_slice(&after_bytes).unwrap();
    assert!(after_view["qr_handoff"].is_null());
    assert_eq!(
        after_view["status_banner"].as_str(),
        Some("Synced 1 cards from AnkiWeb!")
    );
    crate::CACHED_RT.with(|s| {
        let cached = s.borrow();
        let cached_rt = cached.as_ref().unwrap();
        assert_eq!(cached_rt.cards.len(), 1);
        assert_eq!(cached_rt.meta.decks[0].name, "Spanish::Core");
    });
}
