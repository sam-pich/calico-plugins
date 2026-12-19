//! LRCLIB synced lyrics client, full `.lrc` timestamp parser, and bounded KV cache.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_CACHED_LYRICS_ENTRIES: usize = 20;
pub const MAX_LYRICS_CACHE_BYTES: usize = 180 * 1024; // well under 256 KiB per-key KV cap

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricLine {
    /// Timestamp in milliseconds when synced; `None` for plain lyrics.
    #[serde(default)]
    pub time_ms: Option<u64>,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackLyrics {
    pub track_key: String,
    pub track_name: String,
    pub artist_name: String,
    pub synced: bool,
    pub instrumental: bool,
    pub source: String,
    pub lines: Vec<LyricLine>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LyricsCache {
    #[serde(default)]
    pub entries: BTreeMap<String, TrackLyrics>,
    #[serde(default)]
    pub order: Vec<String>,
}

impl LyricsCache {
    pub fn get(&self, track_key: &str) -> Option<&TrackLyrics> {
        self.entries.get(track_key)
    }

    pub fn insert(&mut self, lyrics: TrackLyrics) {
        let key = lyrics.track_key.clone();
        self.order.retain(|k| k != &key);
        self.order.push(key.clone());
        self.entries.insert(key, lyrics);
        self.enforce_bounds();
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }

    fn enforce_bounds(&mut self) {
        while self.entries.len() > MAX_CACHED_LYRICS_ENTRIES {
            if let Some(oldest) = self.order.first().cloned() {
                self.order.remove(0);
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
        // Also ensure serialized JSON fits well within 256 KiB KV value cap.
        while !self.entries.is_empty() {
            let size = serde_json::to_string(self).map(|s| s.len()).unwrap_or(usize::MAX);
            if size <= MAX_LYRICS_CACHE_BYTES {
                break;
            }
            if let Some(oldest) = self.order.first().cloned() {
                self.order.remove(0);
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
    }
}

/// Parse an `.lrc` document into sorted timestamped lines.
/// Supports `[mm:ss.xx]`, `[mm:ss.xxx]`, `[m:ss]`, multiple timestamps per line,
/// and `[offset:+-ms]`.
pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let mut offset_ms: i64 = 0;
    let mut raw_entries: Vec<(i64, String)> = Vec::new();

    for raw_line in lrc.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        // Parse `[offset:+/-N]` metadata tag if present.
        if let Some(rest) = line.strip_prefix("[offset:") {
            if let Some(end) = rest.find(']') {
                if let Ok(val) = rest[..end].trim().parse::<i64>() {
                    offset_ms = val.clamp(-60_000, 60_000);
                }
                continue;
            }
        }

        let mut cursor = line;
        let mut timestamps: Vec<i64> = Vec::new();
        while let Some(after_open) = cursor.strip_prefix('[') {
            let Some(close_idx) = after_open.find(']') else {
                break;
            };
            let tag = &after_open[..close_idx];
            if let Some(ms) = parse_lrc_timestamp(tag) {
                timestamps.push(ms);
                cursor = &after_open[close_idx + 1..];
            } else {
                // Skip non-timestamp metadata tags like [ar:...], [ti:...], [al:...], [by:...].
                if is_metadata_tag(tag) {
                    cursor = "";
                    break;
                }
                break;
            }
        }
        if timestamps.is_empty() {
            continue;
        }
        let text = cursor.trim();
        if text.is_empty() {
            continue;
        }
        for ts in timestamps {
            raw_entries.push((ts, text.to_string()));
        }
    }

    let mut shifted_entries: Vec<(u64, String)> = raw_entries
        .into_iter()
        .map(|(ts, text)| ((ts + offset_ms).max(0) as u64, text))
        .collect();
    shifted_entries.sort_by_key(|(t, _)| *t);
    shifted_entries
        .into_iter()
        .map(|(ms, text)| LyricLine {
            time_ms: Some(ms),
            text,
        })
        .collect()
}

fn is_metadata_tag(tag: &str) -> bool {
    let Some((prefix, _)) = tag.split_once(':') else {
        return false;
    };
    matches!(
        prefix.trim().to_ascii_lowercase().as_str(),
        "ar" | "ti" | "al" | "au" | "by" | "re" | "ve" | "length" | "offset" | "la"
    )
}

fn parse_lrc_timestamp(tag: &str) -> Option<i64> {
    let (min_s, sec_s) = tag.trim().split_once(':')?;
    let mins: i64 = min_s.trim().parse().ok()?;
    if mins < 0 || mins > 600 {
        return None;
    }
    let (whole_s, frac_ms) = match sec_s.trim().split_once('.').or_else(|| sec_s.trim().split_once(':')) {
        Some((w, f)) => {
            let whole: i64 = w.parse().ok()?;
            let frac_digits = f.trim();
            if frac_digits.is_empty() || !frac_digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let ms = match frac_digits.len() {
                1 => frac_digits.parse::<i64>().ok()? * 100,
                2 => frac_digits.parse::<i64>().ok()? * 10,
                _ => frac_digits[..3].parse::<i64>().ok()?,
            };
            (whole, ms)
        }
        None => (sec_s.trim().parse::<i64>().ok()?, 0),
    };
    if whole_s < 0 || whole_s >= 60 {
        return None;
    }
    Some(mins * 60_000 + whole_s * 1_000 + frac_ms)
}

/// Convert plain lyrics into untimed `LyricLine` items.
pub fn parse_plain_lyrics(plain: &str) -> Vec<LyricLine> {
    plain
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .take(400)
        .map(|l| LyricLine {
            time_ms: None,
            text: l.to_string(),
        })
        .collect()
}

/// Return index of the lyric line active at `progress_ms` (if synced).
pub fn active_line_index(lines: &[LyricLine], progress_ms: u64) -> Option<usize> {
    let mut best: Option<usize> = None;
    for (idx, line) in lines.iter().enumerate() {
        let Some(ts) = line.time_ms else {
            continue;
        };
        if ts <= progress_ms {
            best = Some(idx);
        } else {
            break;
        }
    }
    best
}

/// Parse an LRCLIB JSON response payload into `TrackLyrics`.
pub fn parse_lrclib_response(
    track_key: &str,
    track_name: &str,
    artist_name: &str,
    body: &str,
) -> Option<TrackLyrics> {
    let val: serde_json::Value = serde_json::from_str(body).ok()?;
    let instrumental = val
        .get("instrumental")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if instrumental {
        return Some(TrackLyrics {
            track_key: track_key.to_string(),
            track_name: track_name.to_string(),
            artist_name: artist_name.to_string(),
            synced: false,
            instrumental: true,
            source: "LRCLIB".into(),
            lines: vec![LyricLine {
                time_ms: None,
                text: "Instrumental track — no lyrics.".into(),
            }],
        });
    }
    if let Some(synced) = val.get("syncedLyrics").and_then(|v| v.as_str()) {
        let parsed = parse_lrc(synced);
        if !parsed.is_empty() {
            return Some(TrackLyrics {
                track_key: track_key.to_string(),
                track_name: track_name.to_string(),
                artist_name: artist_name.to_string(),
                synced: true,
                instrumental: false,
                source: "LRCLIB".into(),
                lines: parsed,
            });
        }
    }
    if let Some(plain) = val.get("plainLyrics").and_then(|v| v.as_str()) {
        let parsed = parse_plain_lyrics(plain);
        if !parsed.is_empty() {
            return Some(TrackLyrics {
                track_key: track_key.to_string(),
                track_name: track_name.to_string(),
                artist_name: artist_name.to_string(),
                synced: false,
                instrumental: false,
                source: "LRCLIB".into(),
                lines: parsed,
            });
        }
    }
    None
}
