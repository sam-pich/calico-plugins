use crate::model::{Card, CardState, Note};

#[derive(Debug, Clone, PartialEq, Eq)]
enum CmpOp {
    Ge,
    Gt,
    Le,
    Lt,
    Eq,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Predicate {
    Deck(String),
    Tag(String),
    Is(String),
    Flag(u8),
    Prop { field: String, op: CmpOp, value: i64 },
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Term {
    negated: bool,
    pred: Predicate,
}

/// Parse an Anki search query string into conjunctive predicates.
/// Supports: `deck:`, `tag:`, `is:` (due/new/learn/review/suspended/buried/leech/marked/flagged),
/// `flag:<0..7>`, `prop:lapses>=N`, `prop:ivl>=N`, `prop:reps>=N`, negation `-...`, quoted phrases,
/// and free-text substring search.
pub fn matches_query(
    query: &str,
    card: &Card,
    note: &Note,
    now_epoch: i64,
    today_day: i64,
    leech_threshold: u32,
) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return true;
    }
    let terms = parse_terms(trimmed);
    terms.iter().all(|term| {
        let hit = eval_predicate(&term.pred, card, note, now_epoch, today_day, leech_threshold);
        if term.negated {
            !hit
        } else {
            hit
        }
    })
}

fn tokenize(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    let chars = input.chars().peekable();
    for ch in chars {
        match ch {
            '"' => {
                in_quote = !in_quote;
            }
            c if c.is_whitespace() && !in_quote => {
                if !cur.is_empty() {
                    tokens.push(std::mem::take(&mut cur));
                }
            }
            other => cur.push(other),
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn parse_terms(input: &str) -> Vec<Term> {
    tokenize(input)
        .into_iter()
        .filter_map(|raw| {
            if raw.is_empty() {
                return None;
            }
            let (negated, body) = if let Some(rest) = raw.strip_prefix('-') {
                (true, rest)
            } else {
                (false, raw.as_str())
            };
            if body.is_empty() {
                return None;
            }
            let lower = body.to_ascii_lowercase();
            let pred = if let Some(val) = strip_prefix_ci(body, "deck:") {
                Predicate::Deck(val.to_string())
            } else if let Some(val) = strip_prefix_ci(body, "tag:") {
                Predicate::Tag(val.to_string())
            } else if let Some(val) = strip_prefix_ci(body, "is:") {
                Predicate::Is(val.to_ascii_lowercase())
            } else if let Some(val) = strip_prefix_ci(body, "flag:") {
                let f = val.trim().parse::<u8>().unwrap_or(255);
                Predicate::Flag(f)
            } else if let Some(val) = strip_prefix_ci(body, "prop:") {
                parse_prop(val).unwrap_or_else(|| Predicate::Text(lower))
            } else {
                Predicate::Text(body.to_lowercase())
            };
            Some(Term { negated, pred })
        })
        .collect()
}

fn strip_prefix_ci<'a>(s: &'a str, prefix_lower: &str) -> Option<&'a str> {
    let prefix = s.get(..prefix_lower.len())?;
    if prefix.eq_ignore_ascii_case(prefix_lower) {
        s.get(prefix_lower.len()..)
    } else {
        None
    }
}

fn parse_prop(spec: &str) -> Option<Predicate> {
    let ops: [(&str, CmpOp); 5] = [
        (">=", CmpOp::Ge),
        ("<=", CmpOp::Le),
        (">", CmpOp::Gt),
        ("<", CmpOp::Lt),
        ("=", CmpOp::Eq),
    ];
    for (sym, op) in ops {
        if let Some((field, rhs)) = spec.split_once(sym) {
            let val = rhs.trim().parse::<i64>().ok()?;
            return Some(Predicate::Prop {
                field: field.trim().to_ascii_lowercase(),
                op,
                value: val,
            });
        }
    }
    None
}

fn eval_cmp(actual: i64, op: &CmpOp, target: i64) -> bool {
    match op {
        CmpOp::Ge => actual >= target,
        CmpOp::Gt => actual > target,
        CmpOp::Le => actual <= target,
        CmpOp::Lt => actual < target,
        CmpOp::Eq => actual == target,
    }
}

fn eval_predicate(
    pred: &Predicate,
    card: &Card,
    note: &Note,
    now_epoch: i64,
    today_day: i64,
    leech_threshold: u32,
) -> bool {
    match pred {
        Predicate::Deck(target) => {
            let d = card.deck.to_lowercase();
            let t = target.to_lowercase();
            if t.is_empty() {
                true
            } else {
                d == t || d.starts_with(&format!("{t}::"))
            }
        }
        Predicate::Tag(tag) => {
            let t = tag.to_lowercase();
            note.tags.iter().any(|nt| {
                let ntl = nt.to_lowercase();
                ntl == t || ntl.starts_with(&format!("{t}::"))
            })
        }
        Predicate::Is(kind) => match kind.as_str() {
            "due" => {
                !card.suspended
                    && !card.is_buried_today(today_day)
                    && (card.state == CardState::New || card.due_epoch <= now_epoch)
            }
            "new" => card.state == CardState::New,
            "learn" | "learning" => {
                matches!(card.state, CardState::Learning | CardState::Relearning)
            }
            "review" => card.state == CardState::Review,
            "suspended" => card.suspended,
            "buried" => card.is_buried_today(today_day),
            "leech" => note.has_tag("leech") || card.lapses >= leech_threshold.max(1),
            "marked" => note.marked || note.has_tag("marked"),
            "flagged" => card.flag > 0,
            _ => false,
        },
        Predicate::Flag(f) => card.flag == *f,
        Predicate::Prop { field, op, value } => match field.as_str() {
            "lapses" => eval_cmp(i64::from(card.lapses), op, *value),
            "ivl" | "interval" => eval_cmp(i64::from(card.interval_days), op, *value),
            "reps" => eval_cmp(i64::from(card.reps), op, *value),
            "ease" => eval_cmp((card.ease * 100.0).round() as i64, op, *value),
            "due" => {
                let days_until = (card.due_epoch.saturating_sub(now_epoch)) / 86_400;
                eval_cmp(days_until, op, *value)
            }
            _ => false,
        },
        Predicate::Text(needle) => {
            if card.deck.to_lowercase().contains(needle)
                || note.front.to_lowercase().contains(needle)
                || note.back.to_lowercase().contains(needle)
                || note.extra.to_lowercase().contains(needle)
                || note.tags.iter().any(|t| t.to_lowercase().contains(needle))
            {
                true
            } else {
                false
            }
        }
    }
}
