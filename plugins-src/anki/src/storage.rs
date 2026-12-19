use crate::model::{AppMeta, Card, Note, OutboxOp, RevLogEntry};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

pub const KV_META_KEY: &str = "anki_meta_v1";
pub const KV_OUTBOX_KEY: &str = "anki_outbox_v1";
pub const KV_CURSOR_KEY: &str = "anki_cursor_v1";
pub const KV_CARDS_PREFIX: &str = "anki_cards_chunk_";
pub const KV_NOTES_PREFIX: &str = "anki_notes_chunk_";
pub const KV_REVLOG_PREFIX: &str = "anki_revlog_chunk_";
pub const KV_OUTBOX_CHUNK_PREFIX: &str = "anki_outbox_chunk_";

/// Strict per-key budget well below the 256 KiB sandbox cap (and below 180 KiB).
pub const CHUNK_MAX_BYTES: usize = 160 * 1024;
/// Maximum cursor IDs persisted for resumable AnkiConnect pull (keeps KV lean even for huge collections).
pub const MAX_STORED_CURSOR_IDS: usize = 12_000;

#[derive(Serialize, Deserialize)]
struct OutboxIndex {
    chunked: bool,
    count: u32,
}

#[derive(Debug, Default)]
pub struct LoadedCollection {
    pub meta: AppMeta,
    pub notes: Vec<Note>,
    pub cards: Vec<Card>,
    pub revlog: Vec<RevLogEntry>,
    pub outbox: Vec<OutboxOp>,
    pub warnings: Vec<String>,
}

/// Split a slice of serializable items into JSON array chunks, each strictly <= `max_bytes`.
pub fn split_into_json_chunks_checked<T: Serialize>(
    items: &[T],
    max_bytes: usize,
) -> (Vec<String>, usize) {
    if items.is_empty() {
        return (Vec::new(), 0);
    }
    let limit = max_bytes.max(1024);
    let mut chunks = Vec::new();
    let mut skipped = 0usize;
    let mut cur = String::from("[");
    let mut count_in_cur = 0usize;

    for item in items {
        let Ok(encoded) = serde_json::to_string(item) else {
            skipped += 1;
            continue;
        };
        if encoded.len() + 2 > limit {
            skipped += 1;
            continue;
        }
        let sep = usize::from(count_in_cur > 0);
        if count_in_cur > 0 && cur.len() + sep + encoded.len() + 1 > limit {
            cur.push(']');
            chunks.push(cur);
            cur = String::from("[");
            count_in_cur = 0;
        }
        if count_in_cur > 0 {
            cur.push(',');
        }
        cur.push_str(&encoded);
        count_in_cur += 1;
    }

    if count_in_cur > 0 {
        cur.push(']');
        chunks.push(cur);
    }
    (chunks, skipped)
}

pub fn load_collection<FGet>(kv_get: FGet) -> LoadedCollection
where
    FGet: Fn(&str) -> Option<String>,
{
    let mut warnings = Vec::new();
    let mut meta: AppMeta = match kv_get(KV_META_KEY) {
        None => AppMeta::default(),
        Some(raw) => match serde_json::from_str(&raw) {
            Ok(m) => m,
            Err(_) => {
                warnings.push("Recovered from corrupt metadata store.".into());
                AppMeta::default()
            }
        },
    };

    if let Some(raw_cursor) = kv_get(KV_CURSOR_KEY) {
        if let Ok(ids) = serde_json::from_str::<Vec<i64>>(&raw_cursor) {
            meta.sync.cursor_card_ids = ids;
        } else {
            warnings.push("Sync cursor was corrupt and reset.".into());
        }
    }

    let notes = load_chunks::<Note, _>(KV_NOTES_PREFIX, meta.notes_chunks, &kv_get, &mut warnings);
    let cards = load_chunks::<Card, _>(KV_CARDS_PREFIX, meta.cards_chunks, &kv_get, &mut warnings);
    let revlog =
        load_chunks::<RevLogEntry, _>(KV_REVLOG_PREFIX, meta.revlog_chunks, &kv_get, &mut warnings);

    let outbox = match kv_get(KV_OUTBOX_KEY) {
        None => Vec::new(),
        Some(raw) => {
            if let Ok(idx) = serde_json::from_str::<OutboxIndex>(&raw) {
                if idx.chunked {
                    load_chunks::<OutboxOp, _>(
                        KV_OUTBOX_CHUNK_PREFIX,
                        idx.count,
                        &kv_get,
                        &mut warnings,
                    )
                } else {
                    Vec::new()
                }
            } else {
                match serde_json::from_str::<Vec<OutboxOp>>(&raw) {
                    Ok(v) => v,
                    Err(_) => {
                        warnings.push("Outbox KV entry was corrupt and skipped.".into());
                        Vec::new()
                    }
                }
            }
        }
    };

    LoadedCollection {
        meta,
        notes,
        cards,
        revlog,
        outbox,
        warnings,
    }
}

fn load_chunks<T: DeserializeOwned, FGet>(
    prefix: &str,
    count: u32,
    kv_get: &FGet,
    warnings: &mut Vec<String>,
) -> Vec<T>
where
    FGet: Fn(&str) -> Option<String>,
{
    let mut out = Vec::new();
    for idx in 0..count {
        let key = format!("{prefix}{idx}");
        if let Some(raw) = kv_get(&key) {
            match serde_json::from_str::<Vec<T>>(&raw) {
                Ok(mut part) => out.append(&mut part),
                Err(_) => {
                    warnings.push(format!("Storage chunk {key} was corrupt and skipped."));
                }
            }
        }
    }
    out
}

pub fn save_meta<FSet>(meta: &AppMeta, kv_set: &mut FSet) -> Result<(), String>
where
    FSet: FnMut(&str, &str) -> i32,
{
    let json = serde_json::to_string(meta).map_err(|e| format!("meta serialize: {e}"))?;
    if json.len() > CHUNK_MAX_BYTES {
        return Err("meta exceeds per-key storage budget".into());
    }
    let rc = kv_set(KV_META_KEY, &json);
    if rc != 0 {
        return Err(format!("kv_set meta failed ({rc})"));
    }
    Ok(())
}

fn save_cursor<FSet>(cursor_ids: &[i64], kv_set: &mut FSet) -> Result<(), String>
where
    FSet: FnMut(&str, &str) -> i32,
{
    if cursor_ids.is_empty() {
        let _ = kv_set(KV_CURSOR_KEY, "");
        return Ok(());
    }
    let bounded = &cursor_ids[..cursor_ids.len().min(MAX_STORED_CURSOR_IDS)];
    let mut json = serde_json::to_string(bounded).map_err(|e| format!("cursor serialize: {e}"))?;
    if json.len() > CHUNK_MAX_BYTES {
        // Trim conservatively so cursor never breaches per-key cap.
        let half = bounded.len() / 2;
        json = serde_json::to_string(&bounded[..half]).unwrap_or_else(|_| "[]".into());
    }
    let rc = kv_set(KV_CURSOR_KEY, &json);
    if rc != 0 {
        return Err(format!("kv_set cursor failed ({rc})"));
    }
    Ok(())
}

pub fn save_chunks<T: Serialize, FSet>(
    prefix: &str,
    items: &[T],
    prev_count: u32,
    kv_set: &mut FSet,
) -> Result<(u32, usize), String>
where
    FSet: FnMut(&str, &str) -> i32,
{
    let (chunks, skipped) = split_into_json_chunks_checked(items, CHUNK_MAX_BYTES);
    let new_count = chunks.len() as u32;
    for (idx, chunk) in chunks.iter().enumerate() {
        let key = format!("{prefix}{idx}");
        let rc = kv_set(&key, chunk);
        if rc != 0 {
            return Err(format!("kv_set {key} failed ({rc})"));
        }
    }
    // Delete stale higher-numbered chunks (empty value removes key in Calico sandbox).
    for idx in new_count..prev_count {
        let key = format!("{prefix}{idx}");
        let _ = kv_set(&key, "");
    }
    Ok((new_count, skipped))
}

pub fn save_outbox<FSet>(
    outbox: &[OutboxOp],
    prev_chunks: u32,
    kv_set: &mut FSet,
) -> Result<(u32, usize), String>
where
    FSet: FnMut(&str, &str) -> i32,
{
    if outbox.is_empty() {
        let _ = kv_set(KV_OUTBOX_KEY, "");
        for idx in 0..prev_chunks {
            let _ = kv_set(&format!("{KV_OUTBOX_CHUNK_PREFIX}{idx}"), "");
        }
        return Ok((0, 0));
    }
    let compact = serde_json::to_string(outbox).map_err(|e| format!("outbox serialize: {e}"))?;
    if compact.len() <= CHUNK_MAX_BYTES {
        let rc = kv_set(KV_OUTBOX_KEY, &compact);
        if rc != 0 {
            return Err(format!("kv_set outbox failed ({rc})"));
        }
        for idx in 0..prev_chunks {
            let _ = kv_set(&format!("{KV_OUTBOX_CHUNK_PREFIX}{idx}"), "");
        }
        return Ok((0, 0));
    }
    let (count, skipped) = save_chunks(KV_OUTBOX_CHUNK_PREFIX, outbox, prev_chunks, kv_set)?;
    let index = serde_json::to_string(&OutboxIndex {
        chunked: true,
        count,
    })
    .unwrap_or_default();
    let rc = kv_set(KV_OUTBOX_KEY, &index);
    if rc != 0 {
        return Err(format!("kv_set outbox index failed ({rc})"));
    }
    Ok((count, skipped))
}

pub fn save_all<FSet>(
    meta: &mut AppMeta,
    notes: &[Note],
    cards: &[Card],
    revlog: &[RevLogEntry],
    outbox: &[OutboxOp],
    mut kv_set: FSet,
) -> Result<usize, String>
where
    FSet: FnMut(&str, &str) -> i32,
{
    let (nc, s1) = save_chunks(KV_NOTES_PREFIX, notes, meta.notes_chunks, &mut kv_set)?;
    meta.notes_chunks = nc;
    let (cc, s2) = save_chunks(KV_CARDS_PREFIX, cards, meta.cards_chunks, &mut kv_set)?;
    meta.cards_chunks = cc;
    let (rc, s3) = save_chunks(KV_REVLOG_PREFIX, revlog, meta.revlog_chunks, &mut kv_set)?;
    meta.revlog_chunks = rc;
    let (oc, s4) = save_outbox(outbox, meta.outbox_chunks, &mut kv_set)?;
    meta.outbox_chunks = oc;
    save_cursor(&meta.sync.cursor_card_ids, &mut kv_set)?;
    save_meta(meta, &mut kv_set)?;
    Ok(s1 + s2 + s3 + s4)
}
