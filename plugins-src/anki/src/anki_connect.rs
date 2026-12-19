use crate::cloze::extract_cloze_ordinals;
use crate::model::{Card, CardState, Note, NoteType, OutboxOp, SECONDS_PER_DAY};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Stay safely below Calico sandbox `max_http_requests = 12` per dispatch.
pub const MAX_REQUESTS_PER_SYNC: usize = 10;
pub const CARDS_BATCH_SIZE: usize = 200;

#[derive(Debug, Clone, Serialize)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct HttpResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub status: u16,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcOutcome {
    pub result: Option<Value>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct SyncReport {
    pub ok: bool,
    pub message: String,
    pub error: Option<String>,
    pub requests_used: usize,
    pub pushed_ops: usize,
    pub pulled_decks: Vec<(String, i64)>,
    pub pulled_notes: Vec<Note>,
    pub pulled_cards: Vec<Card>,
    pub remaining_outbox: Vec<OutboxOp>,
    pub next_cursor_ids: Vec<i64>,
    pub next_cursor_offset: usize,
    pub completed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedNote {
    pub deck: String,
    pub note_type: NoteType,
    pub front: String,
    pub back: String,
    pub extra: String,
    pub tags: Vec<String>,
}

pub fn normalize_endpoint(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("AnkiConnect URL not configured (tap Config)".into());
    }
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err("AnkiConnect URL must start with http:// or https://".into());
    }
    Ok(trimmed.to_string())
}

pub fn build_rpc_payload(action: &str, params: Option<Value>, api_key: &str) -> String {
    let mut obj = serde_json::Map::new();
    obj.insert("action".into(), Value::String(action.to_string()));
    obj.insert("version".into(), Value::from(6));
    let k = api_key.trim();
    if !k.is_empty() {
        obj.insert("key".into(), Value::String(k.to_string()));
    }
    if let Some(p) = params {
        obj.insert("params".into(), p);
    }
    Value::Object(obj).to_string()
}

pub fn parse_rpc_response(resp: &HttpResponse) -> RpcOutcome {
    if !resp.ok && resp.status == 0 {
        let msg = resp
            .error
            .clone()
            .unwrap_or_else(|| "host unreachable".into());
        return RpcOutcome {
            result: None,
            error: Some(msg),
        };
    }
    if resp.status >= 400 {
        return RpcOutcome {
            result: None,
            error: Some(format!("HTTP {}", resp.status)),
        };
    }
    let Ok(val) = serde_json::from_str::<Value>(&resp.body) else {
        return RpcOutcome {
            result: None,
            error: Some("Invalid JSON from AnkiConnect".into()),
        };
    };
    if let Some(err_val) = val.get("error").filter(|v| !v.is_null()) {
        let msg = err_val
            .as_str()
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| err_val.to_string());
        return RpcOutcome {
            result: None,
            error: Some(msg),
        };
    }
    RpcOutcome {
        result: val.get("result").cloned(),
        error: None,
    }
}

pub fn post_rpc<FFetch>(
    endpoint: &str,
    api_key: &str,
    action: &str,
    params: Option<Value>,
    fetch: &mut FFetch,
) -> RpcOutcome
where
    FFetch: FnMut(&HttpRequest) -> HttpResponse,
{
    let mut headers = BTreeMap::new();
    headers.insert("Content-Type".into(), "application/json".into());
    headers.insert("Accept".into(), "application/json".into());
    let req = HttpRequest {
        method: "POST".into(),
        url: endpoint.to_string(),
        headers,
        body: Some(build_rpc_payload(action, params, api_key)),
        timeout_ms: Some(12_000),
    };
    let resp = fetch(&req);
    parse_rpc_response(&resp)
}

fn escape_anki_query_value(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

pub fn map_outbox_to_rpc(op: &OutboxOp) -> (&'static str, Option<Value>) {
    match op {
        OutboxOp::AddNote {
            deck,
            note_type,
            front,
            back,
            extra,
            tags,
            ..
        } => {
            let combined_back = if extra.is_empty() {
                back.clone()
            } else {
                format!("{back}<br>{extra}")
            };
            let (model_name, fields) = match note_type {
                NoteType::Basic => ("Basic", json!({ "Front": front, "Back": combined_back })),
                NoteType::BasicReversed => (
                    "Basic (and reversed card)",
                    json!({ "Front": front, "Back": combined_back }),
                ),
                NoteType::Cloze => (
                    "Cloze",
                    json!({ "Text": front, "Back Extra": if extra.is_empty() { back.clone() } else { extra.clone() } }),
                ),
                NoteType::TypeIn => (
                    "Basic (type in the answer)",
                    json!({ "Front": front, "Back": combined_back }),
                ),
            };
            (
                "addNote",
                Some(json!({
                    "note": {
                        "deckName": deck,
                        "modelName": model_name,
                        "fields": fields,
                        "tags": tags,
                        "options": { "allowDuplicate": true }
                    }
                })),
            )
        }
        OutboxOp::UpdateNoteFields {
            note_id,
            remote_note_id,
            note_type,
            front,
            back,
            extra,
            ..
        } => {
            let id = remote_note_id.unwrap_or(*note_id as i64);
            let combined_back = if extra.is_empty() {
                back.clone()
            } else {
                format!("{back}<br>{extra}")
            };
            let fields = match note_type {
                NoteType::Cloze => json!({
                    "Text": front,
                    "Back Extra": if extra.is_empty() { back.clone() } else { extra.clone() }
                }),
                NoteType::Basic | NoteType::BasicReversed | NoteType::TypeIn => {
                    json!({ "Front": front, "Back": combined_back })
                }
            };
            (
                "updateNoteFields",
                Some(json!({
                    "note": {
                        "id": id,
                        "fields": fields
                    }
                })),
            )
        }
        OutboxOp::SuspendCard {
            card_id,
            remote_card_id,
            suspended,
            ..
        } => {
            let id = remote_card_id.unwrap_or(*card_id as i64);
            let action = if *suspended { "suspend" } else { "unsuspend" };
            (action, Some(json!({ "cards": [id] })))
        }
        OutboxOp::AddTags {
            note_id,
            remote_note_id,
            tags,
            ..
        } => {
            let id = remote_note_id.unwrap_or(*note_id as i64);
            ("addTags", Some(json!({ "notes": [id], "tags": tags })))
        }
        OutboxOp::RemoveTags {
            note_id,
            remote_note_id,
            tags,
            ..
        } => {
            let id = remote_note_id.unwrap_or(*note_id as i64);
            ("removeTags", Some(json!({ "notes": [id], "tags": tags })))
        }
        OutboxOp::ReviewSync {
            card_id,
            remote_card_id,
            state,
            due_epoch,
            interval_days,
            ease,
            reps,
            lapses,
            flag,
            ..
        } => {
            let id = remote_card_id.unwrap_or(*card_id as i64);
            let (anki_type, anki_queue) = match state {
                CardState::New => (0, 0),
                CardState::Learning => (1, 1),
                CardState::Review => (2, 2),
                CardState::Relearning => (3, 1),
            };
            // On live Desktop Anki, `cards.due` is Unix epoch seconds ONLY for intraday
            // learning/relearning (queue 1/3). For Review (queue 2), `cards.due` is days since
            // `col.crt`, so NEVER push a Unix epoch into `due` — pair with `setDueDate` instead!
            if anki_queue == 1 {
                (
                    "setSpecificValueOfCard",
                    Some(json!({
                        "card": id,
                        "keys": ["type", "queue", "due", "ivl", "factor", "reps", "lapses", "flags"],
                        "newValues": [anki_type, anki_queue, *due_epoch, *interval_days, *ease, *reps, *lapses, *flag],
                        "warning_check": true
                    })),
                )
            } else {
                (
                    "setSpecificValueOfCard",
                    Some(json!({
                        "card": id,
                        "keys": ["type", "queue", "ivl", "factor", "reps", "lapses", "flags"],
                        "newValues": [anki_type, anki_queue, *interval_days, *ease, *reps, *lapses, *flag],
                        "warning_check": true
                    })),
                )
            }
        }
        OutboxOp::TriggerSync { .. } => ("sync", None),
    }
}

/// Companion AnkiConnect v6 `setDueDate` call for Review (`queue == 2`) cards, converting
/// `due_epoch` into relative `days` without requiring Desktop Anki's private `col.crt`.
pub fn map_review_due_rpc(op: &OutboxOp, now_epoch: i64) -> Option<(&'static str, Value)> {
    match op {
        OutboxOp::ReviewSync {
            card_id,
            remote_card_id,
            state: CardState::Review,
            due_epoch,
            ..
        } => {
            let id = remote_card_id.unwrap_or(*card_id as i64);
            let delta_days = (due_epoch.saturating_sub(now_epoch) / SECONDS_PER_DAY).max(0);
            Some((
                "setDueDate",
                json!({
                    "cards": [id],
                    "days": delta_days.to_string()
                }),
            ))
        }
        _ => None,
    }
}

/// Run a bounded AnkiConnect v6 two-way sync batch (strictly <= `MAX_REQUESTS_PER_SYNC` requests).
#[allow(clippy::too_many_arguments)]
pub fn run_sync_batch<FFetch>(
    endpoint_raw: &str,
    api_key: &str,
    deck_filter: &str,
    outbox: &[OutboxOp],
    cursor_ids: &[i64],
    cursor_offset: usize,
    next_note_id: &mut u64,
    next_card_id: &mut u64,
    now_epoch: i64,
    mut fetch: FFetch,
) -> SyncReport
where
    FFetch: FnMut(&HttpRequest) -> HttpResponse,
{
    let mut report = SyncReport {
        remaining_outbox: outbox.to_vec(),
        next_cursor_ids: cursor_ids.to_vec(),
        next_cursor_offset: cursor_offset,
        ..SyncReport::default()
    };

    let endpoint = match normalize_endpoint(endpoint_raw) {
        Ok(u) => u,
        Err(e) => {
            report.error = Some(e.clone());
            report.message = e;
            return report;
        }
    };

    // 1. Handshake / version check
    report.requests_used += 1;
    let ver = post_rpc(&endpoint, api_key, "version", None, &mut fetch);
    if let Some(err) = ver.error {
        report.error = Some(format!("AnkiConnect unreachable: {err}"));
        report.message = report.error.clone().unwrap();
        return report;
    }
    let version_num = ver.result.and_then(|v| v.as_u64()).unwrap_or(0);
    if version_num < 6 {
        let msg = format!("AnkiConnect v6 required (got v{version_num})");
        report.error = Some(msg.clone());
        report.message = msg;
        return report;
    }

    // 2. Push pending outbox ops (higher budget for large offline queues; keeps failed ops!)
    let mut failed_ops: Vec<OutboxOp> = Vec::new();
    let mut first_push_err: Option<String> = None;
    let mut notes_warn: Option<String> = None;
    let push_budget = if cursor_ids.is_empty() && outbox.len() > 7 {
        MAX_REQUESTS_PER_SYNC.saturating_sub(1) // Drain backlog aggressively (9 ops)
    } else if cursor_ids.is_empty() {
        7usize
    } else {
        4usize
    };
    if !outbox.is_empty() {
        let mut left = push_budget;
        for op in outbox {
            let follow_up_due = map_review_due_rpc(op, now_epoch);
            let calls_needed = 1 + usize::from(follow_up_due.is_some());
            if left == 0 || report.requests_used + calls_needed > MAX_REQUESTS_PER_SYNC {
                failed_ops.push(op.clone());
                continue;
            }
            left -= 1;
            report.requests_used += 1;
            let (action, params) = map_outbox_to_rpc(op);
            let res = post_rpc(&endpoint, api_key, action, params, &mut fetch);
            if let Some(err) = res.error {
                if first_push_err.is_none() {
                    first_push_err = Some(format!("{action}: {err}"));
                }
                failed_ops.push(op.clone());
                continue;
            }
            if let Some((due_action, due_params)) = follow_up_due {
                report.requests_used += 1;
                let due_res =
                    post_rpc(&endpoint, api_key, due_action, Some(due_params), &mut fetch);
                if let Some(err) = due_res.error {
                    if first_push_err.is_none() {
                        first_push_err = Some(format!("{due_action}: {err}"));
                    }
                    failed_ops.push(op.clone());
                    continue;
                }
            }
            report.pushed_ops += 1;
        }
        report.remaining_outbox = failed_ops;
    }

    // 3. Initial discovery if no active cursor and budget remains
    if report.next_cursor_ids.is_empty() && report.requests_used < MAX_REQUESTS_PER_SYNC {
        report.requests_used += 1;
        let decks = post_rpc(&endpoint, api_key, "deckNamesAndIds", None, &mut fetch);
        if let Some(Value::Object(map)) = decks.result {
            for (name, id_val) in map {
                if let Some(id) = id_val.as_i64() {
                    let filter = deck_filter.trim();
                    if filter.is_empty()
                        || name == filter
                        || name.starts_with(&format!("{filter}::"))
                    {
                        report.pulled_decks.push((name, id));
                    }
                }
            }
        } else if let Some(err) = decks.error {
            report.error = Some(format!("deckNamesAndIds: {err}"));
            report.message = report.error.clone().unwrap();
            return report;
        }
    }

    if report.next_cursor_ids.is_empty() && report.requests_used < MAX_REQUESTS_PER_SYNC {
        let query = if deck_filter.trim().is_empty() {
            "deck:*".to_string()
        } else {
            format!("deck:\"{}\"", escape_anki_query_value(deck_filter.trim()))
        };
        report.requests_used += 1;
        let found = post_rpc(
            &endpoint,
            api_key,
            "findCards",
            Some(json!({ "query": query })),
            &mut fetch,
        );
        if let Some(Value::Array(arr)) = found.result {
            report.next_cursor_ids = arr.iter().filter_map(Value::as_i64).collect();
            report.next_cursor_offset = 0;
        } else if let Some(err) = found.error {
            report.error = Some(format!("findCards: {err}"));
            report.message = report.error.clone().unwrap();
            return report;
        }
    }

    // 4. Pull cardsInfo + notesInfo batches respecting request budget
    let mut remote_note_to_local: BTreeMap<i64, u64> = BTreeMap::new();
    while report.next_cursor_offset < report.next_cursor_ids.len()
        && report.requests_used + 1 < MAX_REQUESTS_PER_SYNC
    {
        let end = (report.next_cursor_offset + CARDS_BATCH_SIZE).min(report.next_cursor_ids.len());
        let batch_ids = &report.next_cursor_ids[report.next_cursor_offset..end];
        report.requests_used += 1;
        let cinfo = post_rpc(
            &endpoint,
            api_key,
            "cardsInfo",
            Some(json!({ "cards": batch_ids })),
            &mut fetch,
        );
        let Some(Value::Array(card_vals)) = cinfo.result else {
            if let Some(err) = cinfo.error {
                report.error = Some(format!("cardsInfo: {err}"));
            }
            break;
        };

        let mut note_ids: Vec<i64> = card_vals
            .iter()
            .filter_map(|cv| cv.get("note").and_then(Value::as_i64))
            .collect();
        note_ids.sort_unstable();
        note_ids.dedup();

        let mut note_tags_map: BTreeMap<i64, Vec<String>> = BTreeMap::new();
        if !note_ids.is_empty() && report.requests_used < MAX_REQUESTS_PER_SYNC {
            report.requests_used += 1;
            let ninfo = post_rpc(
                &endpoint,
                api_key,
                "notesInfo",
                Some(json!({ "notes": note_ids })),
                &mut fetch,
            );
            if let Some(Value::Array(nvals)) = ninfo.result {
                for nv in nvals {
                    let Some(nid) = nv.get("noteId").and_then(Value::as_i64) else {
                        continue;
                    };
                    let tags: Vec<String> = nv
                        .get("tags")
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .map(ToOwned::to_owned)
                                .collect()
                        })
                        .unwrap_or_default();
                    note_tags_map.insert(nid, tags);
                }
            } else if let Some(err) = ninfo.error {
                notes_warn = Some(format!("notesInfo: {err}"));
            }
        }

        for cv in card_vals {
            let remote_cid = cv.get("cardId").and_then(Value::as_i64);
            let remote_nid = cv.get("note").and_then(Value::as_i64).unwrap_or(0);
            let deck = cv
                .get("deckName")
                .and_then(Value::as_str)
                .unwrap_or("Default")
                .to_string();
            let model_name = cv
                .get("modelName")
                .and_then(Value::as_str)
                .unwrap_or("Basic")
                .to_ascii_lowercase();
            let ord = cv.get("ord").and_then(Value::as_u64).unwrap_or(0) as u16;
            let note_type = if model_name.contains("cloze") {
                NoteType::Cloze
            } else if model_name.contains("type") {
                NoteType::TypeIn
            } else if model_name.contains("reversed") {
                NoteType::BasicReversed
            } else {
                NoteType::Basic
            };

            let (front, back, extra) = extract_fields(&cv);
            let local_nid = if let Some(&id) = remote_note_to_local.get(&remote_nid) {
                id
            } else {
                let id = *next_note_id;
                *next_note_id += 1;
                if remote_nid != 0 {
                    remote_note_to_local.insert(remote_nid, id);
                }
                let tags = note_tags_map.remove(&remote_nid).unwrap_or_default();
                let marked = tags.iter().any(|t| t.eq_ignore_ascii_case("marked"));
                report.pulled_notes.push(Note {
                    id,
                    note_type,
                    deck: deck.clone(),
                    front,
                    back,
                    extra,
                    tags,
                    marked,
                    remote_note_id: (remote_nid != 0).then_some(remote_nid),
                    created_epoch: now_epoch,
                });
                id
            };

            let local_cid = *next_card_id;
            *next_card_id += 1;
            let card_ord = if note_type == NoteType::Cloze {
                ord.saturating_add(1)
            } else {
                ord
            };
            let ivl_raw = cv.get("interval").and_then(Value::as_i64).unwrap_or(0);
            let card_type = cv.get("type").and_then(Value::as_u64).unwrap_or(0);
            let state = match card_type {
                0 => CardState::New,
                1 => CardState::Learning,
                3 => CardState::Relearning,
                _ => CardState::Review,
            };
            let factor = cv.get("factor").and_then(Value::as_f64).unwrap_or(2500.0);
            let ease = (factor / 1000.0).clamp(1.3, 5.0);
            let reps = cv.get("reps").and_then(Value::as_u64).unwrap_or(0) as u32;
            let lapses = cv.get("lapses").and_then(Value::as_u64).unwrap_or(0) as u32;
            let queue = cv.get("queue").and_then(Value::as_i64).unwrap_or(0);
            let flags = cv.get("flags").and_then(Value::as_u64).unwrap_or(0).min(7) as u8;
            let due_raw = cv.get("due").and_then(Value::as_i64).unwrap_or(0);
            let mod_ts = cv.get("mod").and_then(Value::as_i64).unwrap_or(0);
            let interval_days = if ivl_raw > 0 { ivl_raw as u32 } else { 0 };
            let stability = if state == CardState::Review {
                f64::from(interval_days.max(1))
            } else {
                0.0
            };

            // Derive accurate due_epoch from AnkiConnect `due` / `mod` / `interval` instead of
            // forcing every Review card to be due immediately.
            let due_epoch = match state {
                CardState::New => now_epoch,
                CardState::Learning | CardState::Relearning => {
                    if due_raw > 1_000_000_000 {
                        due_raw
                    } else {
                        now_epoch
                    }
                }
                CardState::Review => {
                    if due_raw > 1_000_000_000 {
                        due_raw
                    } else if mod_ts > 1_000_000_000 && interval_days > 0 {
                        mod_ts.saturating_add(i64::from(interval_days) * SECONDS_PER_DAY)
                    } else if interval_days > 0 {
                        now_epoch.saturating_add(i64::from(interval_days) * SECONDS_PER_DAY)
                    } else {
                        now_epoch
                    }
                }
            };

            let mut card = Card::new(local_cid, local_nid, deck, card_ord, now_epoch);
            card.remote_card_id = remote_cid;
            card.state = state;
            card.interval_days = interval_days;
            card.ease = ease;
            card.stability = stability;
            card.difficulty = if state == CardState::Review { 5.0 } else { 0.0 };
            card.reps = reps;
            card.lapses = lapses;
            card.suspended = queue == -1;
            card.flag = flags;
            card.due_epoch = due_epoch;
            if mod_ts > 1_000_000_000 {
                card.last_review_epoch = Some(mod_ts);
            }
            report.pulled_cards.push(card);
        }

        report.next_cursor_offset = end;
    }

    report.completed = report.next_cursor_offset >= report.next_cursor_ids.len();
    if report.completed {
        report.next_cursor_ids.clear();
        report.next_cursor_offset = 0;
    }
    report.ok = report.error.is_none() && first_push_err.is_none() && notes_warn.is_none();
    if let Some(pe) = first_push_err {
        report.error = Some(pe.clone());
        report.message = format!(
            "Pushed {} ({} kept), pulled {} cards. Error: {}",
            report.pushed_ops,
            report.remaining_outbox.len(),
            report.pulled_cards.len(),
            pe
        );
    } else if let Some(nw) = notes_warn {
        report.error = Some(nw.clone());
        report.message = format!(
            "Pulled {} cards (tag fetch warning: {nw})",
            report.pulled_cards.len()
        );
    } else if report.completed && report.remaining_outbox.is_empty() {
        report.message = format!(
            "Synced: pushed {} ops, pulled {} cards ({} reqs)",
            report.pushed_ops,
            report.pulled_cards.len(),
            report.requests_used
        );
    } else if !report.remaining_outbox.is_empty() && report.next_cursor_ids.is_empty() {
        report.message = format!(
            "Pushed {} ops ({} remaining in outbox) — tap Sync to continue",
            report.pushed_ops,
            report.remaining_outbox.len()
        );
    } else {
        report.message = format!(
            "Batch pulled {} cards ({}/{}) — tap Sync for next batch",
            report.pulled_cards.len(),
            report.next_cursor_offset,
            report.next_cursor_ids.len()
        );
    }
    report
}

fn extract_fields(cv: &Value) -> (String, String, String) {
    let Some(fields) = cv.get("fields").and_then(Value::as_object) else {
        let q = cv
            .get("question")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let a = cv
            .get("answer")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        return (q, a, String::new());
    };
    let get = |name: &str| {
        fields
            .get(name)
            .and_then(|v| v.get("value"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };

    // Sort fallback entries by AnkiConnect's numeric `order` field instead of BTreeMap alphabetical key order!
    let mut ordered: Vec<(u64, &str)> = fields
        .values()
        .map(|v| {
            let ord = v.get("order").and_then(Value::as_u64).unwrap_or(u64::MAX);
            let val = v.get("value").and_then(Value::as_str).unwrap_or("");
            (ord, val)
        })
        .collect();
    ordered.sort_by_key(|(ord, _)| *ord);

    let front = if !get("Front").is_empty() {
        get("Front")
    } else if !get("Text").is_empty() {
        get("Text")
    } else {
        ordered
            .first()
            .map(|(_, v)| (*v).to_string())
            .unwrap_or_default()
    };
    let back = if !get("Back").is_empty() {
        get("Back")
    } else if !get("Extra").is_empty() {
        get("Extra")
    } else if !get("Back Extra").is_empty() {
        get("Back Extra")
    } else {
        ordered
            .get(1)
            .map(|(_, v)| (*v).to_string())
            .unwrap_or_default()
    };
    let extra = if !get("Back").is_empty() {
        let e = get("Extra");
        if e.is_empty() {
            get("Back Extra")
        } else {
            e
        }
    } else if ordered.len() > 2 && get("Extra").is_empty() && get("Back Extra").is_empty() {
        ordered[2].1.to_string()
    } else {
        String::new()
    };
    (front, back, extra)
}

/// Parse TSV quick-import lines: `front\tback[\textra][\ttags]`.
/// Only expands escaped `\n`/`\t` sequences when no real tab characters exist in the input
/// (single-line keyboard entry), preserving literal `\n`/`\t` inside code cards in real TSV files.
pub fn parse_tsv_import(input: &str, default_deck: &str) -> Vec<ImportedNote> {
    let normalized = if input.contains('\t') {
        input.to_string()
    } else {
        input.replace("\\n", "\n").replace("\\t", "\t")
    };
    let mut out = Vec::new();
    for line in normalized.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = trimmed.split('\t').collect();
        if cols.len() < 2 {
            continue;
        }
        let front = cols[0].trim();
        let back = cols[1].trim();
        if front.is_empty() {
            continue;
        }
        let extra = cols.get(2).map(|s| s.trim()).unwrap_or("").to_string();
        let tags: Vec<String> = cols
            .get(3)
            .map(|s| s.split_whitespace().map(ToOwned::to_owned).collect())
            .unwrap_or_default();
        let note_type = if !extract_cloze_ordinals(front).is_empty() {
            NoteType::Cloze
        } else if front.contains("{{type:") {
            NoteType::TypeIn
        } else {
            NoteType::Basic
        };
        out.push(ImportedNote {
            deck: default_deck.to_string(),
            note_type,
            front: front.to_string(),
            back: back.to_string(),
            extra,
            tags,
        });
    }
    out
}

/// Parse a JSON deck payload (`{"deck":"...", "notes":[...]}` or plain array of notes).
pub fn parse_json_deck_import(body: &str, default_deck: &str) -> Result<Vec<ImportedNote>, String> {
    let val: Value = serde_json::from_str(body).map_err(|e| format!("invalid JSON deck: {e}"))?;
    let (deck_override, arr) = match &val {
        Value::Object(obj) => {
            let d = obj
                .get("deck")
                .and_then(Value::as_str)
                .unwrap_or(default_deck);
            let notes = obj
                .get("notes")
                .and_then(Value::as_array)
                .ok_or_else(|| "JSON object missing 'notes' array".to_string())?;
            (d, notes)
        }
        Value::Array(notes) => (default_deck, notes),
        _ => return Err("Expected JSON object or array".into()),
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let front = obj
            .get("front")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if front.is_empty() {
            continue;
        }
        let back = obj
            .get("back")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let extra = obj
            .get("extra")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let deck = obj
            .get("deck")
            .and_then(Value::as_str)
            .unwrap_or(deck_override)
            .trim()
            .to_string();
        let tags: Vec<String> = obj
            .get("tags")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let nt_str = obj
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("basic")
            .to_ascii_lowercase();
        let note_type = match nt_str.as_str() {
            "reversed" | "basic_reversed" => NoteType::BasicReversed,
            "cloze" => NoteType::Cloze,
            "type_in" | "typein" => NoteType::TypeIn,
            _ if !extract_cloze_ordinals(&front).is_empty() => NoteType::Cloze,
            _ if front.contains("{{type:") => NoteType::TypeIn,
            _ => NoteType::Basic,
        };
        out.push(ImportedNote {
            deck: if deck.is_empty() {
                default_deck.to_string()
            } else {
                deck
            },
            note_type,
            front,
            back,
            extra,
            tags,
        });
    }
    Ok(out)
}
