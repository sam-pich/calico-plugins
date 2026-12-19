use std::collections::BTreeSet;

/// Parsed result of rendering an HTML/Anki field into crisp E-Ink text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RenderedField {
    pub text: String,
    pub audio_tags: Vec<String>,
    pub hints: Vec<String>,
}

/// Segment of a character-level monochrome type-in diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffOp {
    Equal(char),
    Wrong(char),
    Missing(char),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeDiff {
    pub exact_match: bool,
    pub typed_display: String,
    pub expected_display: String,
    pub ops: Vec<DiffOp>,
}

/// Find the matching `}}` closing an Anki `{{...}}` block, respecting nested `{ ... }` braces.
fn find_balanced_double_close(after_open: &str) -> Option<usize> {
    let bytes = after_open.as_bytes();
    let mut depth = 0i32;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            depth += 1;
            i += 1;
            continue;
        }
        if bytes[i] == b'}' {
            if depth == 0 && i + 1 < bytes.len() && bytes[i + 1] == b'}' {
                return Some(i);
            }
            if depth > 0 {
                depth -= 1;
            }
            i += 1;
            continue;
        }
        i += 1;
    }
    None
}

/// Extract sorted unique 1-based cloze ordinals from text like `{{c1::foo::hint}} ... {{c2::bar}}`.
pub fn extract_cloze_ordinals(text: &str) -> Vec<u16> {
    let mut set = BTreeSet::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 5 < bytes.len() {
        if bytes[i] == b'{' && bytes[i + 1] == b'{' && (bytes[i + 2] == b'c' || bytes[i + 2] == b'C')
        {
            let mut j = i + 3;
            let mut num: u32 = 0;
            let mut digits = 0;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                num = num * 10 + u32::from(bytes[j] - b'0');
                digits += 1;
                j += 1;
            }
            if digits > 0
                && (1..=999).contains(&num)
                && j + 1 < bytes.len()
                && bytes[j] == b':'
                && bytes[j + 1] == b':'
            {
                set.insert(num as u16);
                i = j + 2;
                continue;
            }
        }
        i += 1;
    }
    set.into_iter().collect()
}

/// Split cloze body into `(answer, Option<hint>)`, avoiding false splits on Rust/C++ `::` paths
/// like `{{c1::std::vec::Vec}}` while supporting `{{c1::Rust::language}}` and `{{c1::std::vec::Vec::heap list}}`.
fn split_cloze_answer_hint(body: &str) -> (&str, Option<&str>) {
    let parts: Vec<&str> = body.split("::").collect();
    if parts.len() <= 1 {
        return (body, None);
    }
    if parts.len() == 2 {
        return (parts[0], Some(parts[1].trim()));
    }
    // 3+ segments: likely a qualified path (std::vec::Vec). Only treat last segment as hint
    // if it contains whitespace or isn't a pure identifier token.
    let is_path_prefix = matches!(
        parts[0],
        "std" | "core" | "alloc" | "crate" | "self" | "super"
    );
    let last = parts[parts.len() - 1].trim();
    let looks_like_hint = last.contains(char::is_whitespace)
        || (!is_path_prefix && !last.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
    if looks_like_hint {
        if let Some((ans, h)) = body.rsplit_once("::") {
            return (ans, Some(h.trim()));
        }
    }
    (body, None)
}

/// Render cloze text for card `target_ord` (`reveal = false` for front, `true` for back).
pub fn render_cloze(text: &str, target_ord: u16, reveal: bool) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = find_balanced_double_close(after) else {
            out.push_str("{{");
            rest = after;
            continue;
        };
        let inner = &after[..end];
        if let Some((ord, body)) = parse_cloze_header(inner) {
            let (answer, hint) = split_cloze_answer_hint(body);
            if ord == target_ord {
                if reveal {
                    out.push('[');
                    out.push_str(answer);
                    out.push(']');
                } else if let Some(h) = hint.filter(|s| !s.is_empty()) {
                    out.push('[');
                    out.push_str(h);
                    out.push(']');
                } else {
                    out.push_str("[...]");
                }
            } else {
                // Non-active cloze shows its answer plainly.
                out.push_str(answer);
            }
        } else {
            out.push_str("{{");
            out.push_str(inner);
            out.push_str("}}");
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

fn parse_cloze_header(inner: &str) -> Option<(u16, &str)> {
    let b = inner.as_bytes();
    if b.len() < 4 || (b[0] != b'c' && b[0] != b'C') {
        return None;
    }
    let mut j = 1;
    let mut num: u32 = 0;
    while j < b.len() && b[j].is_ascii_digit() {
        num = num * 10 + u32::from(b[j] - b'0');
        j += 1;
    }
    if j == 1 || num == 0 || num > 999 || j + 1 >= b.len() || b[j] != b':' || b[j + 1] != b':' {
        return None;
    }
    Some((num as u16, &inner[j + 2..]))
}

/// Extract `{{type:Answer}}` target string and clean display front text.
pub fn extract_type_in(front: &str, back: &str) -> (String, Option<String>) {
    let mut clean = String::with_capacity(front.len());
    let mut target: Option<String> = None;
    let mut rest = front;
    while let Some(start) = rest.find("{{type:") {
        clean.push_str(&rest[..start]);
        let after = &rest[start + 7..];
        if let Some(end) = find_balanced_double_close(after) {
            let val = after[..end].trim();
            if target.is_none() && !val.is_empty() {
                target = Some(val.to_string());
            }
            rest = &after[end + 2..];
        } else {
            clean.push_str("{{type:");
            rest = after;
        }
    }
    clean.push_str(rest);
    if target.is_none() {
        let plain = strip_anki_markup(back, false).text;
        if !plain.trim().is_empty() {
            target = Some(plain.trim().lines().next().unwrap_or("").trim().to_string());
        }
    }
    (clean.trim().to_string(), target)
}

/// Character-level monochrome diff between user-typed answer and expected answer.
/// Uses bounded LCS alignment and coalesces runs directly from `ops` so literal `][` / `}{`
/// inside code answers are never corrupted.
pub fn diff_type_answer(typed: &str, expected: &str) -> TypeDiff {
    let t = typed.trim();
    let e = expected.trim();
    if t == e {
        return TypeDiff {
            exact_match: true,
            typed_display: t.to_string(),
            expected_display: e.to_string(),
            ops: e.chars().take(128).map(DiffOp::Equal).collect(),
        };
    }

    let t_full: Vec<char> = t.chars().collect();
    let e_full: Vec<char> = e.chars().collect();
    let truncated = t_full.len() > 128 || e_full.len() > 128;
    let tc = &t_full[..t_full.len().min(128)];
    let ec = &e_full[..e_full.len().min(128)];
    let m = tc.len();
    let n = ec.len();

    let cols = n + 1;
    let mut dp = vec![0u16; (m + 1) * cols];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i * cols + j] = if tc[i] == ec[j] {
                dp[(i + 1) * cols + (j + 1)] + 1
            } else {
                dp[(i + 1) * cols + j].max(dp[i * cols + (j + 1)])
            };
        }
    }

    let mut ops = Vec::with_capacity(m + n);
    let mut i = 0;
    let mut j = 0;
    while i < m && j < n {
        if tc[i] == ec[j] {
            ops.push(DiffOp::Equal(tc[i]));
            i += 1;
            j += 1;
        } else if dp[(i + 1) * cols + j] >= dp[i * cols + (j + 1)] {
            ops.push(DiffOp::Wrong(tc[i]));
            i += 1;
        } else {
            ops.push(DiffOp::Missing(ec[j]));
            j += 1;
        }
    }
    while i < m {
        ops.push(DiffOp::Wrong(tc[i]));
        i += 1;
    }
    while j < n {
        ops.push(DiffOp::Missing(ec[j]));
        j += 1;
    }

    // Coalesce runs directly from `ops` without destructive string `.replace("][", "")`.
    let mut typed_display = String::new();
    let mut expected_display = String::new();
    let mut in_wrong = false;
    let mut in_missing = false;
    for op in &ops {
        match *op {
            DiffOp::Equal(c) => {
                if in_wrong {
                    typed_display.push(']');
                    in_wrong = false;
                }
                if in_missing {
                    expected_display.push('}');
                    in_missing = false;
                }
                typed_display.push(c);
                expected_display.push(c);
            }
            DiffOp::Wrong(c) => {
                if !in_wrong {
                    typed_display.push('[');
                    in_wrong = true;
                }
                typed_display.push(c);
            }
            DiffOp::Missing(c) => {
                if !in_missing {
                    expected_display.push('{');
                    in_missing = true;
                }
                expected_display.push(c);
            }
        }
    }
    if in_wrong {
        typed_display.push(']');
    }
    if in_missing {
        expected_display.push('}');
    }
    if truncated {
        typed_display.push_str(" [...]");
        expected_display.push_str(" [...]");
    }

    TypeDiff {
        exact_match: false,
        typed_display,
        expected_display,
        ops,
    }
}

/// Quick check whether a field contains furigana markup (`<ruby` or CJK bracket `[reading]`).
pub fn has_furigana_markup(input: &str) -> bool {
    if find_open_tag_ci(input, "ruby").is_some() {
        return true;
    }
    let chars: Vec<char> = input.chars().collect();
    for i in 1..chars.len() {
        if chars[i] == '[' && is_cjk_or_kana(chars[i - 1]) {
            if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == ']') {
                let inner: String = chars[i + 1..i + 1 + rel_end].iter().collect();
                if !inner.is_empty() && !inner.starts_with("sound:") {
                    return true;
                }
            }
        }
    }
    false
}

/// Extract `{{hint:...}}` blocks, `[sound:...]` audio tags, `<ruby ...>` & `漢字[かんじ]` furigana,
/// strip `<script>`/`<style>` bodies completely, and sanitize HTML into crisp E-Ink plain text.
pub fn strip_anki_markup(input: &str, show_furigana: bool) -> RenderedField {
    let mut hints = Vec::new();
    let mut audio_tags = Vec::new();

    // 1. Extract {{hint:...}}
    let mut no_hints = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("{{hint:") {
        no_hints.push_str(&rest[..start]);
        let after = &rest[start + 7..];
        if let Some(end) = find_balanced_double_close(after) {
            let h = after[..end].trim();
            if !h.is_empty() {
                hints.push(clean_html_and_entities(h, show_furigana));
            }
            rest = &after[end + 2..];
        } else {
            no_hints.push_str("{{hint:");
            rest = after;
        }
    }
    no_hints.push_str(rest);

    // 2. Extract [sound:foo.mp3]
    let mut no_sound = String::with_capacity(no_hints.len());
    let mut srest = no_hints.as_str();
    while let Some(start) = srest.find("[sound:") {
        no_sound.push_str(&srest[..start]);
        let after = &srest[start + 7..];
        if let Some(end) = after.find(']') {
            let fname = after[..end].trim();
            if !fname.is_empty() {
                audio_tags.push(fname.to_string());
            }
            srest = &after[end + 1..];
        } else {
            no_sound.push_str("[sound:");
            srest = after;
        }
    }
    no_sound.push_str(srest);

    // 3. Remove <script>...</script> and <style>...</style> blocks completely, then HTML/ruby/entities
    let no_scripts = strip_tag_block_ci(&no_sound, "script");
    let no_styles = strip_tag_block_ci(&no_scripts, "style");
    let cleaned = clean_html_and_entities(&no_styles, show_furigana);
    RenderedField {
        text: cleaned,
        audio_tags,
        hints,
    }
}

/// Find opening `<tag` or `<tag attr="...">` returning `(tag_start, content_start_after_gt)`.
fn find_open_tag_ci(haystack: &str, tag_lower: &str) -> Option<(usize, usize)> {
    let bytes = haystack.as_bytes();
    let needle = tag_lower.as_bytes();
    let mut i = 0;
    while i + needle.len() + 1 < bytes.len() {
        if bytes[i] == b'<'
            && i + 1 + needle.len() <= bytes.len()
            && bytes[i + 1..i + 1 + needle.len()]
                .iter()
                .zip(needle.iter())
                .all(|(a, b)| a.to_ascii_lowercase() == *b)
        {
            let after_name = i + 1 + needle.len();
            if after_name < bytes.len()
                && matches!(bytes[after_name], b'>' | b' ' | b'\t' | b'\n' | b'\r' | b'/')
            {
                if let Some(rel_gt) = haystack[after_name..].find('>') {
                    return Some((i, after_name + rel_gt + 1));
                }
                return None;
            }
        }
        i += 1;
    }
    None
}

/// Find closing `</tag>` returning `(close_start, after_close_gt)`.
fn find_close_tag_ci(haystack: &str, tag_lower: &str) -> Option<(usize, usize)> {
    let bytes = haystack.as_bytes();
    let needle = tag_lower.as_bytes();
    let mut i = 0;
    while i + needle.len() + 2 < bytes.len() {
        if bytes[i] == b'<'
            && bytes[i + 1] == b'/'
            && i + 2 + needle.len() <= bytes.len()
            && bytes[i + 2..i + 2 + needle.len()]
                .iter()
                .zip(needle.iter())
                .all(|(a, b)| a.to_ascii_lowercase() == *b)
        {
            let after_name = i + 2 + needle.len();
            if after_name < bytes.len()
                && matches!(bytes[after_name], b'>' | b' ' | b'\t' | b'\n' | b'\r')
            {
                if let Some(rel_gt) = haystack[after_name..].find('>') {
                    return Some((i, after_name + rel_gt + 1));
                }
                return None;
            }
        }
        i += 1;
    }
    None
}

fn strip_tag_block_ci(input: &str, tag_lower: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some((open_start, content_start)) = find_open_tag_ci(rest, tag_lower) {
        out.push_str(&rest[..open_start]);
        let after = &rest[content_start..];
        if let Some((_, after_close)) = find_close_tag_ci(after, tag_lower) {
            rest = &after[after_close..];
        } else {
            // Unclosed <script>/<style> discards remainder cleanly.
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn clean_html_and_entities(input: &str, show_furigana: bool) -> String {
    // Handle <ruby ...>漢字<rt ...>かんじ</rt></ruby> (attribute-aware, strips <rp ...>...</rp>)
    let mut ruby_out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some((open_start, content_start)) = find_open_tag_ci(rest, "ruby") {
        ruby_out.push_str(&rest[..open_start]);
        let after = &rest[content_start..];
        if let Some((close_start, after_close)) = find_close_tag_ci(after, "ruby") {
            let body = &after[..close_start];
            ruby_out.push_str(&render_ruby_inner(body, show_furigana));
            rest = &after[after_close..];
        } else {
            ruby_out.push_str(after);
            rest = "";
        }
    }
    ruby_out.push_str(rest);

    // Strip/convert HTML tags (supports tags up to 2048 bytes!)
    let mut text = String::with_capacity(ruby_out.len());
    let mut chars = ruby_out.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '<' {
            let mut tag = String::new();
            let mut closed = false;
            for tc in chars.by_ref() {
                if tc == '>' {
                    closed = true;
                    break;
                }
                tag.push(tc);
                if tag.len() > 2048 {
                    break;
                }
            }
            if !closed {
                text.push('<');
                text.push_str(&tag);
                continue;
            }
            let t = tag.trim().to_ascii_lowercase();
            let tname = t
                .trim_start_matches('/')
                .split_whitespace()
                .next()
                .unwrap_or("");
            match tname {
                "br" | "br/" => text.push('\n'),
                "p" | "div" | "h1" | "h2" | "h3" | "h4" | "tr" => {
                    if !text.is_empty() && !text.ends_with('\n') {
                        text.push('\n');
                    }
                }
                "li" => {
                    if !t.starts_with('/') {
                        if !text.is_empty() && !text.ends_with('\n') {
                            text.push('\n');
                        }
                        text.push_str("- ");
                    }
                }
                "code" => text.push('`'),
                "hr" | "hr/" => text.push_str("\n---\n"),
                "img" => text.push_str("[image]"),
                _ => {}
            }
        } else {
            text.push(ch);
        }
    }

    let decoded = decode_entities(&text);
    let furi = apply_bracket_furigana(&decoded, show_furigana);

    let mut lines_out: Vec<String> = Vec::new();
    let mut empty_run = 0u8;
    for raw_line in furi.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let trimmed = raw_line.trim_end();
        if trimmed.trim().is_empty() {
            if !lines_out.is_empty() && empty_run == 0 {
                lines_out.push(String::new());
            }
            empty_run = empty_run.saturating_add(1);
        } else {
            empty_run = 0;
            lines_out.push(trimmed.to_string());
        }
    }
    while lines_out.last().is_some_and(|l| l.is_empty()) {
        lines_out.pop();
    }
    lines_out.join("\n")
}

fn render_ruby_inner(body: &str, show_furigana: bool) -> String {
    let mut base = String::new();
    let mut reading = String::new();
    let mut rest = body;
    while let Some((open_start, content_start)) = find_open_tag_ci(rest, "rt") {
        base.push_str(&strip_tag_block_ci(&rest[..open_start], "rp"));
        let after = &rest[content_start..];
        if let Some((close_start, after_close)) = find_close_tag_ci(after, "rt") {
            reading.push_str(after[..close_start].trim());
            rest = &after[after_close..];
        } else {
            reading.push_str(after.trim());
            rest = "";
        }
    }
    base.push_str(&strip_tag_block_ci(rest, "rp"));
    let b = base.trim();
    let r = reading.trim();
    if show_furigana && !r.is_empty() {
        format!("{b} ({r})")
    } else {
        b.to_string()
    }
}

fn is_cjk_or_kana(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF
    )
}

fn apply_bracket_furigana(s: &str, show_furigana: bool) -> String {
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '[' {
            let prev_is_cjk = out.chars().next_back().is_some_and(is_cjk_or_kana);
            if prev_is_cjk {
                if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == ']') {
                    let inner: String = chars[i + 1..i + 1 + rel_end].iter().collect();
                    let inner_ok = !inner.is_empty()
                        && inner.chars().all(|c| !c.is_ascii_control() && c != '\n')
                        && !inner.starts_with("AUDIO")
                        && !inner.starts_with("sound:")
                        && inner != "...";
                    if inner_ok {
                        if show_furigana {
                            out.push_str(" (");
                            out.push_str(inner.trim());
                            out.push(')');
                        }
                        i = i + 1 + rel_end + 1;
                        continue;
                    }
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn decode_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';').filter(|&p| p <= 12) {
            let ent = &after[..semi];
            let repl = match ent {
                "amp" => Some("&".to_string()),
                "lt" => Some("<".to_string()),
                "gt" => Some(">".to_string()),
                "quot" => Some("\"".to_string()),
                "apos" | "#39" => Some("'".to_string()),
                "nbsp" => Some(" ".to_string()),
                "mdash" => Some("—".to_string()),
                "ndash" => Some("–".to_string()),
                "hellip" => Some("…".to_string()),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                    u32::from_str_radix(&ent[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                        .map(|c| c.to_string())
                }
                _ if ent.starts_with('#') => ent[1..]
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| c.to_string()),
                _ => None,
            };
            if let Some(s) = repl {
                out.push_str(&s);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}
