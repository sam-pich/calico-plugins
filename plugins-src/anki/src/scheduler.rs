use crate::model::{
    Card, CardState, DeckOptions, Rating, SchedulerKind, SECONDS_PER_DAY,
};

/// Official FSRS-5 default parameters (19 weights).
pub const FSRS5_DEFAULT_WEIGHTS: [f64; 19] = [
    0.40255, 1.18385, 3.173, 15.69105, // w[0..4]: S0(G)
    7.1949, 0.5345, // w[4..6]: D0(G) = w4 - exp(w5*(G-1)) + 1
    1.4604, 0.0046, // w[6..8]: D' linear damping + mean reversion
    1.54575, 0.1192, 1.01925, // w[8..11]: recall stability
    1.9395, 0.11, 0.29605, 2.2698, // w[11..15]: forget stability
    0.2315, 2.9898, // w[15..17]: hard penalty, easy bonus
    0.51655, 0.6621, // w[17..19]: short-term (same-day) stability
];

const FSRS_DECAY: f64 = -0.5;
const FSRS_FACTOR: f64 = 19.0 / 81.0;
const MIN_STABILITY: f64 = 0.1;
const MIN_DIFFICULTY: f64 = 1.0;
const MAX_DIFFICULTY: f64 = 10.0;
const MIN_EASE: f64 = 1.3;

#[derive(Debug, Clone, PartialEq)]
pub struct SchedulePreview {
    pub card: Card,
    pub label: String,
    pub interval_secs: i64,
    pub retrievability: f64,
    pub is_lapse: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AllPreviews {
    pub again: SchedulePreview,
    pub hard: SchedulePreview,
    pub good: SchedulePreview,
    pub easy: SchedulePreview,
}

impl AllPreviews {
    pub fn get(&self, rating: Rating) -> &SchedulePreview {
        match rating {
            Rating::Again => &self.again,
            Rating::Hard => &self.hard,
            Rating::Good => &self.good,
            Rating::Easy => &self.easy,
        }
    }
}

/// Parse Anki step string like `"1m 10m"`, `"5m 30m 1d"`, `"10m 2h"` into seconds.
pub fn parse_steps(spec: &str) -> Vec<i64> {
    let mut out = Vec::new();
    for tok in spec.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        let t = tok.trim().to_ascii_lowercase();
        if t.is_empty() {
            continue;
        }
        let secs = if let Some(n) = t.strip_suffix('d') {
            n.parse::<f64>().ok().map(|v| (v * 86_400.0).round() as i64)
        } else if let Some(n) = t.strip_suffix('h') {
            n.parse::<f64>().ok().map(|v| (v * 3_600.0).round() as i64)
        } else if let Some(n) = t.strip_suffix('m') {
            n.parse::<f64>().ok().map(|v| (v * 60.0).round() as i64)
        } else if let Some(n) = t.strip_suffix('s') {
            n.parse::<f64>().ok().map(|v| v.round() as i64)
        } else {
            // Anki treats bare numbers as minutes.
            t.parse::<f64>().ok().map(|v| (v * 60.0).round() as i64)
        };
        if let Some(s) = secs {
            if s > 0 {
                out.push(s.clamp(30, 365 * SECONDS_PER_DAY));
            }
        }
    }
    if out.is_empty() {
        out.push(600);
    }
    out
}

pub fn format_interval_secs(secs: i64) -> String {
    if secs < 60 {
        return "<1m".into();
    }
    let mins = (secs as f64 / 60.0).round() as i64;
    if mins < 60 {
        return format!("{mins}m");
    }
    let hours = secs as f64 / 3_600.0;
    if hours < 24.0 {
        if (hours - hours.round()).abs() < 0.05 {
            return format!("{}h", hours.round() as i64);
        }
        return format!("{hours:.1}h");
    }
    let days = secs as f64 / 86_400.0;
    if days < 30.0 {
        let d = days.round().max(1.0) as i64;
        return format!("{d}d");
    }
    if days < 365.0 {
        let mo = days / 30.4375;
        return format!("{mo:.1}mo");
    }
    let yr = days / 365.25;
    format!("{yr:.1}y")
}

pub fn fsrs5_retrievability(elapsed_days: f64, stability: f64) -> f64 {
    if !stability.is_finite() || stability <= 0.0 {
        return 0.0;
    }
    if !elapsed_days.is_finite() || elapsed_days <= 0.0 {
        return 1.0;
    }
    (1.0 + FSRS_FACTOR * (elapsed_days / stability))
        .powf(FSRS_DECAY)
        .clamp(0.0, 1.0)
}

pub fn fsrs5_next_interval_days(stability: f64, desired_retention: f64, max_days: u32) -> u32 {
    let cap = max_days.max(1);
    let r = if desired_retention.is_finite() {
        desired_retention.clamp(0.70, 0.97)
    } else {
        0.90
    };
    let s = if stability.is_finite() {
        stability.max(MIN_STABILITY)
    } else {
        MIN_STABILITY
    };
    let raw = (s / FSRS_FACTOR) * (r.powf(1.0 / FSRS_DECAY) - 1.0);
    if !raw.is_finite() {
        return cap;
    }
    raw.round().clamp(1.0, f64::from(cap)) as u32
}

pub fn fsrs5_initial_stability(rating: Rating, w: &[f64; 19]) -> f64 {
    w[usize::from(rating.as_u8() - 1)].max(MIN_STABILITY)
}

pub fn fsrs5_initial_difficulty(rating: Rating, w: &[f64; 19]) -> f64 {
    let g = f64::from(rating.as_u8());
    (w[4] - (w[5] * (g - 1.0)).exp() + 1.0).clamp(MIN_DIFFICULTY, MAX_DIFFICULTY)
}

pub fn fsrs5_next_difficulty(d: f64, rating: Rating, w: &[f64; 19]) -> f64 {
    let cur = if d.is_finite() {
        d.clamp(MIN_DIFFICULTY, MAX_DIFFICULTY)
    } else {
        fsrs5_initial_difficulty(Rating::Good, w)
    };
    let g = f64::from(rating.as_u8());
    let d0_easy = fsrs5_initial_difficulty(Rating::Easy, w);
    let delta_d = -w[6] * (g - 3.0);
    let d_prime = cur + delta_d * (10.0 - cur) / 9.0;
    (w[7] * d0_easy + (1.0 - w[7]) * d_prime).clamp(MIN_DIFFICULTY, MAX_DIFFICULTY)
}

pub fn fsrs5_short_term_stability(s: f64, rating: Rating, w: &[f64; 19]) -> f64 {
    let cur = s.max(MIN_STABILITY);
    let g = f64::from(rating.as_u8());
    let next = cur * (w[17] * (g - 3.0 + w[18])).exp();
    next.clamp(MIN_STABILITY, 36_500.0)
}

pub fn fsrs5_next_recall_stability(d: f64, s: f64, r: f64, rating: Rating, w: &[f64; 19]) -> f64 {
    let cur_d = d.clamp(MIN_DIFFICULTY, MAX_DIFFICULTY);
    let cur_s = s.max(MIN_STABILITY);
    let cur_r = r.clamp(0.0, 1.0);
    let hard_penalty = if rating == Rating::Hard { w[15] } else { 1.0 };
    let easy_bonus = if rating == Rating::Easy { w[16] } else { 1.0 };
    let mult = w[8].exp()
        * (11.0 - cur_d)
        * cur_s.powf(-w[9])
        * ((w[10] * (1.0 - cur_r)).exp() - 1.0)
        * hard_penalty
        * easy_bonus
        + 1.0;
    (cur_s * mult).clamp(MIN_STABILITY, 36_500.0)
}

pub fn fsrs5_next_forget_stability(d: f64, s: f64, r: f64, w: &[f64; 19]) -> f64 {
    let cur_d = d.clamp(MIN_DIFFICULTY, MAX_DIFFICULTY);
    let cur_s = s.max(MIN_STABILITY);
    let cur_r = r.clamp(0.0, 1.0);
    let post = w[11]
        * cur_d.powf(-w[12])
        * ((cur_s + 1.0).powf(w[13]) - 1.0)
        * (w[14] * (1.0 - cur_r)).exp();
    post.min(cur_s).max(MIN_STABILITY)
}

fn elapsed_days(last_review: Option<i64>, now_epoch: i64) -> f64 {
    match last_review {
        Some(prev) if now_epoch > prev => (now_epoch.saturating_sub(prev) as f64) / 86_400.0,
        _ => 0.0,
    }
}

pub fn card_retrievability(card: &Card, now_epoch: i64) -> f64 {
    if card.state == CardState::New || card.stability <= 0.0 {
        return 0.0;
    }
    let e = elapsed_days(card.last_review_epoch, now_epoch);
    fsrs5_retrievability(e, card.stability)
}

pub fn preview_all(card: &Card, opts: &DeckOptions, now_epoch: i64) -> AllPreviews {
    match opts.scheduler {
        SchedulerKind::Fsrs5 => preview_all_fsrs5(card, opts, now_epoch),
        SchedulerKind::Sm2 => preview_all_sm2(card, opts, now_epoch),
    }
}

fn hard_step_secs(steps: &[i64], idx: usize) -> i64 {
    if idx == 0 {
        if steps.len() >= 2 {
            (steps[0] + steps[1]) / 2
        } else {
            ((steps[0] as f64 * 1.5).round() as i64).min(86_400)
        }
    } else {
        steps[idx.min(steps.len() - 1)]
    }
}

fn preview_all_fsrs5(card: &Card, opts: &DeckOptions, now_epoch: i64) -> AllPreviews {
    let w = &FSRS5_DEFAULT_WEIGHTS;
    let max_days = opts.max_interval_days.max(1);
    let learn_steps = parse_steps(&opts.learning_steps);
    let relearn_steps = parse_steps(&opts.relearning_steps);
    let retention = opts.desired_retention.clamp(0.70, 0.97);

    let make = |mut c: Card, ivl_secs: i64, r: f64, is_lapse: bool| {
        c.reps = c.reps.saturating_add(1);
        c.last_review_epoch = Some(now_epoch);
        c.due_epoch = now_epoch.saturating_add(ivl_secs.max(30));
        SchedulePreview {
            label: format_interval_secs(ivl_secs),
            interval_secs: ivl_secs,
            retrievability: r,
            is_lapse,
            card: c,
        }
    };

    match card.state {
        CardState::New => {
            let s_again = fsrs5_initial_stability(Rating::Again, w);
            let s_hard = fsrs5_initial_stability(Rating::Hard, w);
            let s_good = fsrs5_initial_stability(Rating::Good, w);
            let s_easy = fsrs5_initial_stability(Rating::Easy, w);

            let mut c_again = card.clone();
            c_again.state = CardState::Learning;
            c_again.step_index = 0;
            c_again.stability = s_again;
            c_again.difficulty = fsrs5_initial_difficulty(Rating::Again, w);
            c_again.interval_days = 0;

            let mut c_hard = card.clone();
            c_hard.state = CardState::Learning;
            c_hard.step_index = 0;
            c_hard.stability = s_hard;
            c_hard.difficulty = fsrs5_initial_difficulty(Rating::Hard, w);
            c_hard.interval_days = 0;

            let mut c_good = card.clone();
            c_good.stability = s_good;
            c_good.difficulty = fsrs5_initial_difficulty(Rating::Good, w);
            let good_ivl = if learn_steps.len() > 1 {
                c_good.state = CardState::Learning;
                c_good.step_index = 1;
                c_good.interval_days = 0;
                learn_steps[1]
            } else {
                let days = fsrs5_next_interval_days(s_good, retention, max_days);
                c_good.state = CardState::Review;
                c_good.step_index = 0;
                c_good.interval_days = days;
                i64::from(days) * SECONDS_PER_DAY
            };

            let mut c_easy = card.clone();
            let easy_days = fsrs5_next_interval_days(s_easy, retention, max_days)
                .max(c_good.interval_days.saturating_add(1).min(max_days));
            c_easy.state = CardState::Review;
            c_easy.step_index = 0;
            c_easy.stability = s_easy;
            c_easy.difficulty = fsrs5_initial_difficulty(Rating::Easy, w);
            c_easy.interval_days = easy_days;

            AllPreviews {
                again: make(c_again, learn_steps[0], 1.0, false),
                hard: make(c_hard, hard_step_secs(&learn_steps, 0), 1.0, false),
                good: make(c_good, good_ivl, 1.0, false),
                easy: make(c_easy, i64::from(easy_days) * SECONDS_PER_DAY, 1.0, false),
            }
        }
        CardState::Learning | CardState::Relearning => {
            let steps = if card.state == CardState::Learning {
                &learn_steps
            } else {
                &relearn_steps
            };
            let idx = (card.step_index as usize).min(steps.len() - 1);
            let e = elapsed_days(card.last_review_epoch, now_epoch);
            let base_s = card.stability.max(MIN_STABILITY);
            let base_d = if card.difficulty >= MIN_DIFFICULTY {
                card.difficulty.clamp(MIN_DIFFICULTY, MAX_DIFFICULTY)
            } else {
                fsrs5_initial_difficulty(Rating::Good, w)
            };
            let r = fsrs5_retrievability(e, base_s);

            let upd_s = |rating: Rating| {
                if e >= 1.0 {
                    match rating {
                        Rating::Again => fsrs5_next_forget_stability(base_d, base_s, r, w),
                        other => fsrs5_next_recall_stability(base_d, base_s, r, other, w),
                    }
                } else {
                    fsrs5_short_term_stability(base_s, rating, w)
                }
            };

            let mut c_again = card.clone();
            c_again.step_index = 0;
            c_again.stability = upd_s(Rating::Again);
            c_again.difficulty = fsrs5_next_difficulty(base_d, Rating::Again, w);
            c_again.interval_days = 0;

            let mut c_hard = card.clone();
            c_hard.step_index = idx as u8;
            c_hard.stability = upd_s(Rating::Hard);
            c_hard.difficulty = fsrs5_next_difficulty(base_d, Rating::Hard, w);
            c_hard.interval_days = 0;

            let mut c_good = card.clone();
            let s_good = upd_s(Rating::Good);
            c_good.stability = s_good;
            c_good.difficulty = fsrs5_next_difficulty(base_d, Rating::Good, w);
            let good_ivl = if idx + 1 < steps.len() {
                c_good.step_index = (idx + 1) as u8;
                c_good.interval_days = 0;
                steps[idx + 1]
            } else {
                let days = fsrs5_next_interval_days(s_good, retention, max_days);
                c_good.state = CardState::Review;
                c_good.step_index = 0;
                c_good.interval_days = days;
                i64::from(days) * SECONDS_PER_DAY
            };

            let mut c_easy = card.clone();
            let s_easy = upd_s(Rating::Easy);
            let good_days = fsrs5_next_interval_days(s_good, retention, max_days);
            let easy_days = fsrs5_next_interval_days(s_easy, retention, max_days)
                .max(good_days.saturating_add(1).min(max_days));
            c_easy.state = CardState::Review;
            c_easy.step_index = 0;
            c_easy.stability = s_easy;
            c_easy.difficulty = fsrs5_next_difficulty(base_d, Rating::Easy, w);
            c_easy.interval_days = easy_days;

            AllPreviews {
                again: make(c_again, steps[0], r, false),
                hard: make(c_hard, hard_step_secs(steps, idx), r, false),
                good: make(c_good, good_ivl, r, false),
                easy: make(c_easy, i64::from(easy_days) * SECONDS_PER_DAY, r, false),
            }
        }
        CardState::Review => {
            let e = match card.last_review_epoch {
                Some(_) => elapsed_days(card.last_review_epoch, now_epoch),
                None => f64::from(card.interval_days),
            };
            let base_s = if card.stability > 0.0 {
                card.stability.max(MIN_STABILITY)
            } else {
                f64::from(card.interval_days.max(1))
            };
            let base_d = if card.difficulty >= MIN_DIFFICULTY {
                card.difficulty.clamp(MIN_DIFFICULTY, MAX_DIFFICULTY)
            } else {
                fsrs5_initial_difficulty(Rating::Good, w)
            };
            let r = fsrs5_retrievability(e, base_s);

            let s_again = fsrs5_next_forget_stability(base_d, base_s, r, w);
            let s_hard = fsrs5_next_recall_stability(base_d, base_s, r, Rating::Hard, w);
            let s_good = fsrs5_next_recall_stability(base_d, base_s, r, Rating::Good, w);
            let s_easy = fsrs5_next_recall_stability(base_d, base_s, r, Rating::Easy, w);

            let hard_raw = fsrs5_next_interval_days(s_hard, retention, max_days);
            let good_raw = fsrs5_next_interval_days(s_good, retention, max_days);
            let easy_raw = fsrs5_next_interval_days(s_easy, retention, max_days);

            let hard_days = hard_raw.min(good_raw).max(1);
            let good_days = good_raw.max(hard_days.saturating_add(1).min(max_days));
            let easy_days = easy_raw.max(good_days.saturating_add(1).min(max_days));

            let mut c_again = card.clone();
            c_again.state = CardState::Relearning;
            c_again.step_index = 0;
            c_again.lapses = c_again.lapses.saturating_add(1);
            c_again.stability = s_again;
            c_again.difficulty = fsrs5_next_difficulty(base_d, Rating::Again, w);
            c_again.interval_days = 0;

            let mut c_hard = card.clone();
            c_hard.state = CardState::Review;
            c_hard.stability = s_hard;
            c_hard.difficulty = fsrs5_next_difficulty(base_d, Rating::Hard, w);
            c_hard.interval_days = hard_days;

            let mut c_good = card.clone();
            c_good.state = CardState::Review;
            c_good.stability = s_good;
            c_good.difficulty = fsrs5_next_difficulty(base_d, Rating::Good, w);
            c_good.interval_days = good_days;

            let mut c_easy = card.clone();
            c_easy.state = CardState::Review;
            c_easy.stability = s_easy;
            c_easy.difficulty = fsrs5_next_difficulty(base_d, Rating::Easy, w);
            c_easy.interval_days = easy_days;

            AllPreviews {
                again: make(c_again, relearn_steps[0], r, true),
                hard: make(c_hard, i64::from(hard_days) * SECONDS_PER_DAY, r, false),
                good: make(c_good, i64::from(good_days) * SECONDS_PER_DAY, r, false),
                easy: make(c_easy, i64::from(easy_days) * SECONDS_PER_DAY, r, false),
            }
        }
    }
}

fn preview_all_sm2(card: &Card, opts: &DeckOptions, now_epoch: i64) -> AllPreviews {
    let max_days = opts.max_interval_days.max(1);
    let learn_steps = parse_steps(&opts.learning_steps);
    let relearn_steps = parse_steps(&opts.relearning_steps);
    let grad = opts.graduating_interval_days.clamp(1, max_days);
    let easy_grad = opts.easy_interval_days.max(grad.saturating_add(1)).min(max_days);
    let ivl_mod = opts.interval_modifier.clamp(0.5, 2.5);
    let hard_mult = opts.hard_multiplier.clamp(1.0, 2.0);
    let easy_bonus = opts.easy_bonus.clamp(1.05, 2.5);
    let lapse_new = opts.lapse_new_interval.clamp(0.0, 1.0);
    let base_ease = if card.ease.is_finite() {
        card.ease.max(MIN_EASE)
    } else {
        2.5
    };

    let make = |mut c: Card, ivl_secs: i64, is_lapse: bool| {
        c.reps = c.reps.saturating_add(1);
        c.last_review_epoch = Some(now_epoch);
        c.due_epoch = now_epoch.saturating_add(ivl_secs.max(30));
        SchedulePreview {
            label: format_interval_secs(ivl_secs),
            interval_secs: ivl_secs,
            retrievability: card_retrievability(card, now_epoch),
            is_lapse,
            card: c,
        }
    };

    match card.state {
        CardState::New => {
            let mut c_again = card.clone();
            c_again.state = CardState::Learning;
            c_again.step_index = 0;
            c_again.ease = base_ease;
            c_again.interval_days = 0;

            let mut c_hard = card.clone();
            c_hard.state = CardState::Learning;
            c_hard.step_index = 0;
            c_hard.ease = base_ease;
            c_hard.interval_days = 0;

            let mut c_good = card.clone();
            c_good.ease = base_ease;
            let good_ivl = if learn_steps.len() > 1 {
                c_good.state = CardState::Learning;
                c_good.step_index = 1;
                c_good.interval_days = 0;
                learn_steps[1]
            } else {
                c_good.state = CardState::Review;
                c_good.step_index = 0;
                c_good.interval_days = grad;
                i64::from(grad) * SECONDS_PER_DAY
            };

            let mut c_easy = card.clone();
            c_easy.state = CardState::Review;
            c_easy.step_index = 0;
            c_easy.ease = base_ease;
            c_easy.interval_days = easy_grad;

            AllPreviews {
                again: make(c_again, learn_steps[0], false),
                hard: make(c_hard, hard_step_secs(&learn_steps, 0), false),
                good: make(c_good, good_ivl, false),
                easy: make(c_easy, i64::from(easy_grad) * SECONDS_PER_DAY, false),
            }
        }
        CardState::Learning | CardState::Relearning => {
            let steps = if card.state == CardState::Learning {
                &learn_steps
            } else {
                &relearn_steps
            };
            let idx = (card.step_index as usize).min(steps.len() - 1);
            let mut c_again = card.clone();
            c_again.step_index = 0;
            c_again.ease = base_ease;

            let mut c_hard = card.clone();
            c_hard.step_index = idx as u8;
            c_hard.ease = base_ease;

            let mut c_good = card.clone();
            c_good.ease = base_ease;
            let grad_days = if card.state == CardState::Relearning {
                card.interval_days.max(1).min(max_days)
            } else {
                grad
            };
            let good_ivl = if idx + 1 < steps.len() {
                c_good.step_index = (idx + 1) as u8;
                steps[idx + 1]
            } else {
                c_good.state = CardState::Review;
                c_good.step_index = 0;
                c_good.interval_days = grad_days;
                i64::from(grad_days) * SECONDS_PER_DAY
            };

            let mut c_easy = card.clone();
            let easy_days = grad_days.saturating_add(3).max(easy_grad).min(max_days);
            c_easy.state = CardState::Review;
            c_easy.step_index = 0;
            c_easy.ease = base_ease;
            c_easy.interval_days = easy_days;

            AllPreviews {
                again: make(c_again, steps[0], false),
                hard: make(c_hard, hard_step_secs(steps, idx), false),
                good: make(c_good, good_ivl, false),
                easy: make(c_easy, i64::from(easy_days) * SECONDS_PER_DAY, false),
            }
        }
        CardState::Review => {
            let cur_ivl = f64::from(card.interval_days.max(1));
            let hard_days = (cur_ivl * hard_mult * ivl_mod)
                .round()
                .max(cur_ivl + 1.0)
                .clamp(1.0, f64::from(max_days)) as u32;
            let good_days = (cur_ivl * base_ease * ivl_mod)
                .round()
                .max(f64::from(hard_days) + 1.0)
                .clamp(1.0, f64::from(max_days)) as u32;
            let easy_days = (cur_ivl * base_ease * easy_bonus * ivl_mod)
                .round()
                .max(f64::from(good_days) + 1.0)
                .clamp(1.0, f64::from(max_days)) as u32;

            let lapse_days = (cur_ivl * lapse_new).round().max(1.0).min(f64::from(max_days)) as u32;

            let mut c_again = card.clone();
            c_again.state = CardState::Relearning;
            c_again.step_index = 0;
            c_again.lapses = c_again.lapses.saturating_add(1);
            c_again.ease = (base_ease - 0.20).max(MIN_EASE);
            c_again.interval_days = lapse_days;

            let mut c_hard = card.clone();
            c_hard.state = CardState::Review;
            c_hard.ease = (base_ease - 0.15).max(MIN_EASE);
            c_hard.interval_days = hard_days;

            let mut c_good = card.clone();
            c_good.state = CardState::Review;
            c_good.ease = base_ease;
            c_good.interval_days = good_days;

            let mut c_easy = card.clone();
            c_easy.state = CardState::Review;
            c_easy.ease = base_ease + 0.15;
            c_easy.interval_days = easy_days;

            AllPreviews {
                again: make(c_again, relearn_steps[0], true),
                hard: make(c_hard, i64::from(hard_days) * SECONDS_PER_DAY, false),
                good: make(c_good, i64::from(good_days) * SECONDS_PER_DAY, false),
                easy: make(c_easy, i64::from(easy_days) * SECONDS_PER_DAY, false),
            }
        }
    }
}
