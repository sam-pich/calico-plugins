//! Calm Editorial E-Ink UI renderer for `calico.spotify` v0.2.0.
//!
//! Design principles (Braun / Teenage Engineering TP-7 / ECM print sleeve):
//! - Pure white paper (`#FFFFFF`), generous 48px outer margins, hairline dividers instead of nested boxes.
//! - `anim_frames: 0` EVERYWHERE — calm, static, event-driven E-Ink with zero ghosting or flicker.
//! - Pure antialiased `tiny_skia` vector primitives (Circle, Polygon, Line, FillRect, StrokeRect)
//!   for the minimal vinyl sleeve emblem and every icon — zero moire, zero stipple, zero nearest-neighbor jaggies.
//! - Zero developer jargon in any user-facing screen, banner, or label.
//! - Strict non-overlapping HitRegions >= 48x48 and all commands within [0..1264, 0..1680].

use crate::api::ApiConfig;
use crate::lyrics::active_line_index;
use crate::state::{
    format_followers, format_ms, AppState, DrillKind, LibraryTab, LyricSize, QueueTab, RepeatMode,
    Screen, SearchFilter, SleepTimer, TimeRange, PROGRESS_BAR_W, PROGRESS_BAR_X, PROGRESS_BAR_Y,
    VOLUME_BAR_W, VOLUME_BAR_X, VOLUME_BAR_Y,
};
use crate::demo;
use serde::Serialize;

pub const CANVAS_W: u16 = 1264;
pub const CANVAS_H: u16 = 1680;

// Calico 16-level E-Ink Grayscale Palette (exact multiples of 17)
pub const INK: u8 = 0;
pub const DARK: u8 = 34;
pub const MID: u8 = 102;
pub const MUTED: u8 = 119;
pub const LIGHT_RULE: u8 = 204;
pub const SOFT: u8 = 221;
pub const PARCHMENT: u8 = 238;
pub const PAPER: u8 = 255;

const MARGIN: i16 = 48;
const CONTENT_W: u16 = 1168; // 1264 - 2*48

pub fn centered_y(box_y: i16, box_h: u16, font_size: u8) -> i16 {
    box_y + (box_h as i16 / 2) - ((font_size as i16 * 72 + 50) / 100)
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CanvasCmd {
    FillRect {
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        gray: u8,
    },
    StrokeRect {
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        thickness: u8,
        gray: u8,
    },
    Line {
        x0: i16,
        y0: i16,
        x1: i16,
        y1: i16,
        thickness: u8,
        gray: u8,
    },
    Circle {
        cx: i16,
        cy: i16,
        r: u16,
        gray: u8,
        fill: bool,
        thickness: u8,
    },
    Polygon {
        points: Vec<[i16; 2]>,
        gray: u8,
        fill: bool,
        thickness: u8,
    },
    Text {
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        text: String,
        font: String,
        size: u8,
        gray: u8,
        align: String,
    },
    TextWrap {
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        text: String,
        font: String,
        size: u8,
        gray: u8,
        align: String,
        max_lines: u8,
    },
    HitRegion {
        id: String,
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        label: String,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct PluginCanvas {
    pub width: u16,
    pub height: u16,
    pub background: u8,
    pub anim_frames: u8,
    pub commands: Vec<CanvasCmd>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchBarView {
    pub placeholder: String,
    pub query: String,
    pub submit_action: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ListItemView {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    pub action_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secondary_action_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secondary_label: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActionBtnView {
    pub id: String,
    pub label: String,
    pub primary: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct QrHandoffView {
    pub title: String,
    pub caption: String,
    pub url: String,
    pub dismiss_action: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScreenView {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search_bar: Option<SearchBarView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_banner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qr_handoff: Option<QrHandoffView>,
    pub full_canvas: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub canvas: Option<PluginCanvas>,
    pub items: Vec<ListItemView>,
    pub actions: Vec<ActionBtnView>,
    pub page: usize,
    pub total_pages: usize,
}

struct Builder {
    cmds: Vec<CanvasCmd>,
}

impl Builder {
    fn new() -> Self {
        Self {
            cmds: Vec::with_capacity(200),
        }
    }

    fn fill(&mut self, x: i16, y: i16, w: u16, h: u16, gray: u8) {
        self.cmds.push(CanvasCmd::FillRect { x, y, w, h, gray });
    }

    fn stroke(&mut self, x: i16, y: i16, w: u16, h: u16, thickness: u8, gray: u8) {
        self.cmds.push(CanvasCmd::StrokeRect {
            x,
            y,
            w,
            h,
            thickness,
            gray,
        });
    }

    fn line(&mut self, x0: i16, y0: i16, x1: i16, y1: i16, thickness: u8, gray: u8) {
        self.cmds.push(CanvasCmd::Line {
            x0,
            y0,
            x1,
            y1,
            thickness,
            gray,
        });
    }

    fn circle(&mut self, cx: i16, cy: i16, r: u16, gray: u8, fill: bool, thickness: u8) {
        self.cmds.push(CanvasCmd::Circle {
            cx,
            cy,
            r,
            gray,
            fill,
            thickness,
        });
    }

    fn poly(&mut self, points: Vec<[i16; 2]>, gray: u8, fill: bool, thickness: u8) {
        self.cmds.push(CanvasCmd::Polygon {
            points,
            gray,
            fill,
            thickness,
        });
    }

    fn hairline(&mut self, x0: i16, y: i16, x1: i16) {
        self.line(x0, y, x1, y, 1, LIGHT_RULE);
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        text: impl Into<String>,
        font: &str,
        size: u8,
        gray: u8,
        align: &str,
    ) {
        self.cmds.push(CanvasCmd::Text {
            x,
            y,
            w,
            h,
            text: text.into(),
            font: font.into(),
            size,
            gray,
            align: align.into(),
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn text_wrap(
        &mut self,
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        text: impl Into<String>,
        font: &str,
        size: u8,
        gray: u8,
        align: &str,
        max_lines: u8,
    ) {
        self.cmds.push(CanvasCmd::TextWrap {
            x,
            y,
            w,
            h,
            text: text.into(),
            font: font.into(),
            size,
            gray,
            align: align.into(),
            max_lines,
        });
    }

    fn hit(&mut self, id: impl Into<String>, x: i16, y: i16, w: u16, h: u16, label: impl Into<String>) {
        self.cmds.push(CanvasCmd::HitRegion {
            id: id.into(),
            x,
            y,
            w,
            h,
            label: label.into(),
        });
    }

    /// Quiet flat editorial button: solid ink when primary/active, flat soft fill or hairline outline when quiet.
    #[allow(clippy::too_many_arguments)]
    fn pill_btn(
        &mut self,
        id: &str,
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        label: &str,
        solid: bool,
        size: u8,
    ) {
        if solid {
            self.fill(x, y, w, h, INK);
        } else {
            self.fill(x, y, w, h, PARCHMENT);
        }
        let fg = if solid { PAPER } else { INK };
        self.text(
            x + 8,
            centered_y(y, h, size),
            w.saturating_sub(16),
            (size as u16) + 12,
            label,
            "sans",
            size,
            fg,
            "center",
        );
        self.hit(id, x, y, w, h, label);
    }

    /// Subtle outlined button for quiet secondary header / pager actions.
    #[allow(clippy::too_many_arguments)]
    fn quiet_btn(&mut self, id: &str, x: i16, y: i16, w: u16, h: u16, label: &str, size: u8) {
        self.fill(x, y, w, h, PAPER);
        self.stroke(x, y, w, h, 1, LIGHT_RULE);
        self.text(
            x + 8,
            centered_y(y, h, size),
            w.saturating_sub(16),
            (size as u16) + 12,
            label,
            "sans",
            size,
            DARK,
            "center",
        );
        self.hit(id, x, y, w, h, label);
    }

    /// Hairline-underlined calm tab selector (used in Library & Queue sub-tabs).
    #[allow(clippy::too_many_arguments)]
    fn underline_tab(&mut self, id: &str, x: i16, y: i16, w: u16, h: u16, label: &str, active: bool, size: u8) {
        self.text(
            x + 4,
            centered_y(y, h, size),
            w.saturating_sub(8),
            (size as u16) + 12,
            label,
            "sans",
            size,
            if active { INK } else { MUTED },
            "center",
        );
        if active {
            self.fill(x + 12, y + h as i16 - 4, w.saturating_sub(24), 4, INK);
        }
        self.hit(id, x, y, w, h, label);
    }

    /// Flat chip for filter rows (solid ink when active, crisp paper + light rule when inactive).
    fn chip(&mut self, id: &str, x: i16, y: i16, w: u16, h: u16, label: &str, active: bool) {
        if active {
            self.fill(x, y, w, h, INK);
        } else {
            self.fill(x, y, w, h, PAPER);
            self.stroke(x, y, w, h, 1, LIGHT_RULE);
        }
        self.text(
            x + 6,
            centered_y(y, h, 17),
            w.saturating_sub(12),
            28,
            label,
            "sans",
            17,
            if active { PAPER } else { DARK },
            "center",
        );
        self.hit(id, x, y, w, h, label);
    }

    fn build(self) -> PluginCanvas {
        // Always anim_frames: 0 — calm, static, ghost-free E-Ink!
        PluginCanvas {
            width: CANVAS_W,
            height: CANVAS_H,
            background: PAPER,
            anim_frames: 0,
            commands: self.cmds,
        }
    }
}

// ---------------- Crisp Vector Icons (tiny_skia antialiased!) ----------------

#[derive(Clone, Copy)]
enum NavIcon {
    Playing,
    Library,
    Search,
    Lyrics,
    Queue,
    Devices,
    Account,
    Sync,
}

fn draw_nav_icon(b: &mut Builder, icon: NavIcon, x: i16, y: i16, sz: i16, gray: u8) {
    let cx = x + sz / 2;
    let cy = y + sz / 2;
    let p = |v: i32| -> i16 { (v * i32::from(sz) / 24) as i16 };
    match icon {
        NavIcon::Playing => {
            b.circle(cx, cy, (sz * 9 / 24).max(4) as u16, gray, false, 3);
            b.circle(cx, cy, (sz * 3 / 24).max(2) as u16, gray, true, 1);
        }
        NavIcon::Library => {
            b.fill(x + p(3), y + p(4), p(4).max(2) as u16, p(16).max(4) as u16, gray);
            b.fill(x + p(9), y + p(3), p(4).max(2) as u16, p(17).max(4) as u16, gray);
            b.line(x + p(16), y + p(5), x + p(20), y + p(19), 3, gray);
            b.line(x + p(2), y + p(21), x + p(22), y + p(21), 2, gray);
        }
        NavIcon::Search => {
            b.circle(x + p(10), y + p(10), (sz * 6 / 24).max(3) as u16, gray, false, 3);
            b.line(x + p(15), y + p(15), x + p(21), y + p(21), 3, gray);
        }
        NavIcon::Lyrics => {
            b.stroke(x + p(3), y + p(4), p(18).max(8) as u16, p(16).max(8) as u16, 2, gray);
            b.line(x + p(7), y + p(9), x + p(17), y + p(9), 2, gray);
            b.line(x + p(7), y + p(13), x + p(17), y + p(13), 2, gray);
            b.line(x + p(7), y + p(17), x + p(13), y + p(17), 2, gray);
        }
        NavIcon::Queue => {
            b.line(x + p(3), y + p(6), x + p(16), y + p(6), 3, gray);
            b.line(x + p(3), y + p(12), x + p(21), y + p(12), 3, gray);
            b.line(x + p(3), y + p(18), x + p(21), y + p(18), 3, gray);
            b.poly(
                vec![[x + p(17), y + p(3)], [x + p(22), y + p(6)], [x + p(17), y + p(9)]],
                gray,
                true,
                1,
            );
        }
        NavIcon::Devices => {
            b.stroke(x + p(5), y + p(2), p(14).max(8) as u16, p(20).max(10) as u16, 2, gray);
            b.circle(cx, y + p(7), (sz * 2 / 24).max(1) as u16, gray, true, 1);
            b.circle(cx, y + p(15), (sz * 4 / 24).max(2) as u16, gray, false, 2);
        }
        NavIcon::Account => {
            b.circle(cx, y + p(8), (sz * 4 / 24).max(3) as u16, gray, false, 2);
            b.poly(
                vec![
                    [x + p(5), y + p(21)],
                    [x + p(7), y + p(15)],
                    [x + p(17), y + p(15)],
                    [x + p(19), y + p(21)],
                ],
                gray,
                false,
                2,
            );
        }
        NavIcon::Sync => {
            b.line(x + p(5), y + p(9), x + p(16), y + p(9), 2, gray);
            b.poly(
                vec![[x + p(14), y + p(5)], [x + p(20), y + p(9)], [x + p(14), y + p(13)]],
                gray,
                true,
                1,
            );
            b.line(x + p(19), y + p(16), x + p(8), y + p(16), 2, gray);
            b.poly(
                vec![[x + p(10), y + p(12)], [x + p(4), y + p(16)], [x + p(10), y + p(20)]],
                gray,
                true,
                1,
            );
        }
    }
}

fn vec_prev(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8) {
    let p = |v: i32| (v * i32::from(sz) / 24) as i16;
    b.fill(x + p(4), y + p(4), p(3).max(3) as u16, p(16).max(6) as u16, gray);
    b.poly(
        vec![[x + p(19), y + p(4)], [x + p(19), y + p(20)], [x + p(8), y + p(12)]],
        gray,
        true,
        1,
    );
}

fn vec_next(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8) {
    let p = |v: i32| (v * i32::from(sz) / 24) as i16;
    b.poly(
        vec![[x + p(5), y + p(4)], [x + p(5), y + p(20)], [x + p(16), y + p(12)]],
        gray,
        true,
        1,
    );
    b.fill(x + p(17), y + p(4), p(3).max(3) as u16, p(16).max(6) as u16, gray);
}

fn vec_rw(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8) {
    let p = |v: i32| (v * i32::from(sz) / 24) as i16;
    b.poly(
        vec![[x + p(12), y + p(5)], [x + p(12), y + p(19)], [x + p(2), y + p(12)]],
        gray,
        true,
        1,
    );
    b.poly(
        vec![[x + p(22), y + p(5)], [x + p(22), y + p(19)], [x + p(12), y + p(12)]],
        gray,
        true,
        1,
    );
}

fn vec_ff(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8) {
    let p = |v: i32| (v * i32::from(sz) / 24) as i16;
    b.poly(
        vec![[x + p(2), y + p(5)], [x + p(2), y + p(19)], [x + p(12), y + p(12)]],
        gray,
        true,
        1,
    );
    b.poly(
        vec![[x + p(12), y + p(5)], [x + p(12), y + p(19)], [x + p(22), y + p(12)]],
        gray,
        true,
        1,
    );
}

fn vec_play(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8) {
    let p = |v: i32| (v * i32::from(sz) / 24) as i16;
    b.poly(
        vec![[x + p(6), y + p(3)], [x + p(6), y + p(21)], [x + p(21), y + p(12)]],
        gray,
        true,
        1,
    );
}

fn vec_pause(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8) {
    let p = |v: i32| (v * i32::from(sz) / 24) as i16;
    b.fill(x + p(5), y + p(3), p(5).max(4) as u16, p(18).max(8) as u16, gray);
    b.fill(x + p(14), y + p(3), p(5).max(4) as u16, p(18).max(8) as u16, gray);
}

fn vec_shuffle(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8) {
    let p = |v: i32| (v * i32::from(sz) / 24) as i16;
    b.line(x + p(3), y + p(7), x + p(8), y + p(7), 2, gray);
    b.line(x + p(8), y + p(7), x + p(15), y + p(17), 2, gray);
    b.line(x + p(15), y + p(17), x + p(19), y + p(17), 2, gray);
    b.line(x + p(3), y + p(17), x + p(8), y + p(17), 2, gray);
    b.line(x + p(8), y + p(17), x + p(15), y + p(7), 2, gray);
    b.line(x + p(15), y + p(7), x + p(19), y + p(7), 2, gray);
    b.poly(
        vec![[x + p(18), y + p(3)], [x + p(23), y + p(7)], [x + p(18), y + p(11)]],
        gray,
        true,
        1,
    );
    b.poly(
        vec![[x + p(18), y + p(13)], [x + p(23), y + p(17)], [x + p(18), y + p(21)]],
        gray,
        true,
        1,
    );
}

fn vec_repeat(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8, one: bool) {
    let p = |v: i32| (v * i32::from(sz) / 24) as i16;
    b.line(x + p(4), y + p(7), x + p(17), y + p(7), 2, gray);
    b.line(x + p(4), y + p(7), x + p(4), y + p(12), 2, gray);
    b.poly(
        vec![[x + p(16), y + p(3)], [x + p(21), y + p(7)], [x + p(16), y + p(11)]],
        gray,
        true,
        1,
    );
    b.line(x + p(7), y + p(17), x + p(20), y + p(17), 2, gray);
    b.line(x + p(20), y + p(12), x + p(20), y + p(17), 2, gray);
    b.poly(
        vec![[x + p(8), y + p(13)], [x + p(3), y + p(17)], [x + p(8), y + p(21)]],
        gray,
        true,
        1,
    );
    if one {
        b.line(x + p(12), y + p(9), x + p(12), y + p(15), 2, gray);
    }
}

fn vec_heart(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8, filled: bool) {
    let p = |vx: i32, vy: i32| -> [i16; 2] {
        [x + (vx * i32::from(sz) / 24) as i16, y + (vy * i32::from(sz) / 24) as i16]
    };
    let pts = vec![
        p(12, 20),
        p(4, 13),
        p(3, 8),
        p(6, 5),
        p(10, 5),
        p(12, 8),
        p(14, 5),
        p(18, 5),
        p(21, 8),
        p(20, 13),
        p(12, 20),
    ];
    b.poly(pts, gray, filled, 2);
}

fn vec_moon(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8, bg: u8) {
    let cx = x + sz / 2;
    let cy = y + sz / 2;
    let r = (sz * 9 / 24).max(4) as u16;
    b.circle(cx, cy, r, gray, true, 1);
    b.circle(cx + sz * 4 / 24, cy - sz * 3 / 24, (sz * 7 / 24).max(3) as u16, bg, true, 1);
}

fn vec_volume(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8, muted: bool) {
    let p = |v: i32| (v * i32::from(sz) / 24) as i16;
    b.fill(x + p(3), y + p(9), p(5).max(2) as u16, p(6).max(3) as u16, gray);
    b.poly(
        vec![[x + p(7), y + p(9)], [x + p(13), y + p(4)], [x + p(13), y + p(20)], [x + p(7), y + p(15)]],
        gray,
        true,
        1,
    );
    if muted {
        b.line(x + p(16), y + p(8), x + p(22), y + p(16), 2, gray);
        b.line(x + p(22), y + p(8), x + p(16), y + p(16), 2, gray);
    } else {
        b.line(x + p(16), y + p(9), x + p(16), y + p(15), 2, gray);
        b.line(x + p(20), y + p(6), x + p(20), y + p(18), 2, gray);
    }
}

fn vec_minus(b: &mut Builder, cx: i16, cy: i16, half: i16, gray: u8) {
    b.line(cx - half, cy, cx + half, cy, 3, gray);
}

fn vec_plus(b: &mut Builder, cx: i16, cy: i16, half: i16, gray: u8) {
    b.line(cx - half, cy, cx + half, cy, 3, gray);
    b.line(cx, cy - half, cx, cy + half, 3, gray);
}

/// Minimalist Braun podcast microphone emblem rendered purely in vector primitives.
fn draw_podcast_emblem(b: &mut Builder, cx: i16, cy: i16, bg: u8) {
    // Minimal U-yoke (drawn first, upper half masked cleanly with sleeve bg)
    b.circle(cx, cy + 12, 48, INK, false, 6);
    b.fill(cx - 56, cy - 44, 112, 48, bg);
    // Stem & base
    b.line(cx, cy + 60, cx, cy + 88, 6, INK);
    b.line(cx - 32, cy + 88, cx + 32, cy + 88, 6, INK);
    // Capsule body on top (vertical rounded silhouette via filled circles + rect)
    b.circle(cx, cy - 34, 30, INK, true, 1);
    b.circle(cx, cy + 10, 30, INK, true, 1);
    b.fill(cx - 30, cy - 34, 60, 44, INK);
    // Clean horizontal grille lines
    for gy in [cy - 34, cy - 20, cy - 6] {
        b.line(cx - 16, gy, cx + 16, gy, 4, bg);
    }
}

// ---------------- Entry Point ----------------

pub fn render_view(state: &AppState, cfg: &ApiConfig, now_ms: i64) -> ScreenView {
    if state.screen == Screen::Setup {
        return render_setup_native(state, cfg);
    }

    let mut b = Builder::new();
    let mode_badge = state.connection_mode_label(cfg);
    let screen_title = match state.screen {
        Screen::NowPlaying => "Spotify",
        Screen::Lyrics => "Lyrics",
        Screen::Library => "Library",
        Screen::Search => "Search",
        Screen::Queue => "Queue",
        Screen::Devices => "Devices",
        Screen::Setup => "Account",
    };

    draw_header(&mut b, screen_title, mode_badge);
    draw_status_line(&mut b, state, now_ms);

    if state.add_to_playlist_open {
        draw_add_to_playlist_modal(&mut b, state);
    } else {
        match state.screen {
            Screen::NowPlaying => draw_now_playing(&mut b, state, now_ms),
            Screen::Lyrics => draw_lyrics(&mut b, state, now_ms),
            Screen::Library => draw_library(&mut b, state),
            Screen::Search => draw_search(&mut b, state),
            Screen::Queue => draw_queue(&mut b, state),
            Screen::Devices => draw_devices(&mut b, state),
            Screen::Setup => {}
        }
    }

    draw_bottom_dock(&mut b, state.screen);

    let search_bar = match state.screen {
        Screen::Library
            if state.library_tab == LibraryTab::Playlists && state.drill_kind == DrillKind::None =>
        {
            Some(SearchBarView {
                placeholder: "Enter new playlist name...".into(),
                query: String::new(),
                submit_action: "create_playlist".into(),
            })
        }
        Screen::Search => Some(SearchBarView {
            placeholder: "Search songs, albums, artists, shows...".into(),
            query: state.search_query.clone(),
            submit_action: "spotify_search".into(),
        }),
        _ => None,
    };

    ScreenView {
        title: "Spotify".into(),
        subtitle: Some(friendly_mode_label(mode_badge).into()),
        search_bar,
        status_banner: None,
        qr_handoff: None,
        full_canvas: true,
        canvas: Some(b.build()),
        items: Vec::new(),
        actions: Vec::new(),
        page: 0,
        total_pages: 1,
    }
}

fn friendly_mode_label(mode_badge: &str) -> &'static str {
    match mode_badge {
        "LIVE" => "Connected",
        "BRIDGE" => "Custom Server",
        _ => "Demo Preview",
    }
}

// ---------------- Calm Editorial Chrome ----------------

fn draw_header(b: &mut Builder, title: &str, mode_badge: &str) {
    b.fill(0, 0, CANVAS_W, 112, PAPER);

    // ← Apps button (calm subtle outline)
    b.quiet_btn("__close_plugin__", MARGIN, 24, 144, 64, "← Apps", 19);

    // Display Serif title + understated status dot/label
    b.text(220, 22, 420, 48, title, "display", 34, INK, "left");
    let is_live = mode_badge == "LIVE" || mode_badge == "BRIDGE";
    b.circle(226, 82, 4, if is_live { INK } else { MUTED }, is_live, 1);
    b.text(
        240,
        71,
        360,
        24,
        friendly_mode_label(mode_badge).to_ascii_uppercase(),
        "mono",
        13,
        if is_live { DARK } else { MUTED },
        "left",
    );

    // Right quiet action buttons: Sync, Account, Light
    b.fill(838, 24, 116, 64, PAPER);
    b.stroke(838, 24, 116, 64, 1, LIGHT_RULE);
    draw_nav_icon(b, NavIcon::Sync, 854, 44, 24, DARK);
    b.text(886, centered_y(24, 64, 17), 60, 28, "Sync", "sans", 17, DARK, "left");
    b.hit("sync_now", 838, 24, 116, 64, "Refresh Spotify");

    b.fill(966, 24, 142, 64, PAPER);
    b.stroke(966, 24, 142, 64, 1, LIGHT_RULE);
    draw_nav_icon(b, NavIcon::Account, 982, 44, 24, DARK);
    b.text(1014, centered_y(24, 64, 17), 86, 28, "Account", "sans", 17, DARK, "left");
    b.hit("nav:setup", 966, 24, 142, 64, "Account and Sign In");

    b.quiet_btn("__quick_settings__", 1120, 24, 96, 64, "Light", 17);

    // Single crisp ink rule under header
    b.line(MARGIN, 110, 1216, 110, 2, INK);
}

fn draw_status_line(b: &mut Builder, state: &AppState, now_ms: i64) {
    let has_err = !state.last_error.is_empty();
    if has_err {
        b.fill(MARGIN, 124, CONTENT_W, 44, PARCHMENT);
        b.fill(MARGIN, 124, 4, 44, INK);
        b.text(
            MARGIN + 18,
            centered_y(124, 44, 16),
            920,
            28,
            state.last_error.as_str(),
            "sans",
            16,
            INK,
            "left",
        );
    } else {
        let msg = if !state.status_message.is_empty() {
            state.status_message.as_str()
        } else {
            ""
        };
        if !msg.is_empty() {
            b.text(
                MARGIN,
                centered_y(124, 44, 16),
                900,
                28,
                msg,
                "sans",
                16,
                MUTED,
                "left",
            );
        }
    }

    let right_text = if state.sleep_timer != SleepTimer::Off {
        format!("Sleep {}", state.sleep_remaining_label(now_ms))
    } else {
        format!("Vol {}%", state.volume_percent)
    };
    b.text(
        972,
        centered_y(124, 44, 14),
        244,
        24,
        right_text,
        "mono",
        14,
        MUTED,
        "right",
    );
}

fn draw_bottom_dock(b: &mut Builder, active: Screen) {
    b.line(MARGIN, 1536, 1216, 1536, 1, INK);
    let tabs = [
        (Screen::NowPlaying, "nav:now_playing", "Playing", NavIcon::Playing),
        (Screen::Library, "nav:library", "Library", NavIcon::Library),
        (Screen::Search, "nav:search", "Search", NavIcon::Search),
        (Screen::Lyrics, "nav:lyrics", "Lyrics", NavIcon::Lyrics),
        (Screen::Queue, "nav:queue", "Queue", NavIcon::Queue),
        (Screen::Devices, "nav:devices", "Devices", NavIcon::Devices),
    ];
    let tab_w: i16 = 194; // 6 * 194 = 1164 (aligned inside 48..1216)
    let y: i16 = 1538;
    let h: u16 = 108;
    for (i, (scr, id, label, icon)) in tabs.iter().enumerate() {
        let x = 50 + (i as i16) * tab_w;
        let is_active = *scr == active;
        if is_active {
            b.fill(x, y, tab_w as u16, h, PARCHMENT);
            b.fill(x + 18, y, (tab_w - 36) as u16, 4, INK);
        }
        let icon_fg = if is_active { INK } else { MID };
        let txt_fg = if is_active { INK } else { MUTED };
        draw_nav_icon(b, *icon, x + (tab_w - 34) / 2, y + 22, 34, icon_fg);
        b.text(x + 6, y + 66, (tab_w - 12) as u16, 26, *label, "sans", 17, txt_fg, "center");
        b.hit(*id, x, y, tab_w as u16, h, *label);
    }
}

// ---------------- Screen 1: Calm Print-Sleeve Now Playing ----------------

fn draw_now_playing(b: &mut Builder, state: &AppState, now_ms: i64) {
    let track = state.current_track.as_ref();
    let is_ep = track.is_some_and(|t| t.is_episode);
    let pos_ms = state.estimated_progress_ms(now_ms);
    let dur_ms = track.map(|t| t.duration_ms).unwrap_or(0);

    // 1. Minimalist ECM / Braun Print Sleeve + Solid-Ink Vinyl Crescent (NO moire, NO tonearm!)
    if is_ep {
        b.fill(MARGIN, 208, 376, 376, PARCHMENT);
        b.stroke(MARGIN, 208, 376, 376, 2, INK);
        b.text(72, 226, 160, 22, "PODCAST", "mono", 13, MUTED, "left");
        b.text(280, 226, 120, 22, format_ms(dur_ms), "mono", 13, MUTED, "right");
        b.hairline(72, 256, 400);
        draw_podcast_emblem(b, 236, 390, PARCHMENT);
        b.hairline(72, 520, 400);
        let cap = track
            .map(|t| {
                if !t.show_name.is_empty() {
                    t.show_name.to_uppercase()
                } else {
                    "EPISODE".into()
                }
            })
            .unwrap_or_else(|| "EPISODE".into());
        b.text(72, 536, 328, 26, cap, "mono", 13, MID, "center");
    } else {
        // Pure solid matte-black minimal disc peeking smoothly 60px from right of sleeve
        b.circle(316, 396, 164, INK, true, 1);

        // Crisp square editorial print sleeve
        b.fill(MARGIN, 208, 376, 376, PAPER);
        b.stroke(MARGIN, 208, 376, 376, 2, INK);

        b.text(72, 226, 160, 22, "SIDE A  ·  LP", "mono", 13, MUTED, "left");
        let yr = track
            .map(|t| if !t.year.is_empty() { t.year.clone() } else { format_ms(t.duration_ms) })
            .unwrap_or_default();
        b.text(280, 226, 120, 22, yr, "mono", 13, MUTED, "right");
        b.hairline(72, 256, 400);

        // Bold geometric circular emblem with crisp Display Serif initial monogram
        let initial = track
            .and_then(|t| t.name.chars().find(|c| c.is_alphanumeric()))
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "♪".into());
        b.circle(236, 388, 86, INK, true, 1);
        b.circle(236, 388, 96, LIGHT_RULE, false, 1);
        b.text(160, 344, 152, 88, initial, "display", 64, PAPER, "center");

        b.hairline(72, 520, 400);
        let sleeve_foot = track
            .map(|t| {
                if !t.album.is_empty() {
                    t.album.to_uppercase()
                } else {
                    "SPOTIFY".into()
                }
            })
            .unwrap_or_else(|| "SPOTIFY".into());
        b.text(72, 536, 328, 26, sleeve_foot, "mono", 13, MID, "center");
    }

    // 2. Spacious Right Editorial Typography Column (NO surrounding box, NO 4 mini metric boxes!)
    // Crisp pixel-aligned status indicator (avoids scalloped small raster circle)
    if state.is_playing {
        b.fill(527, 228, 8, 8, INK);
    } else {
        b.stroke(527, 228, 8, 8, 1, MUTED);
    }
    let eyebrow = if state.is_playing {
        if is_ep { "PLAYING EPISODE" } else { "NOW PLAYING" }
    } else {
        "PAUSED"
    };
    b.text(548, 220, 360, 26, eyebrow, "mono", 14, MUTED, "left");

    let title = track.map(|t| t.name.as_str()).unwrap_or("Nothing playing");
    let artist = track
        .map(|t| {
            if t.artists.is_empty() {
                "Pick a song from Library or Search"
            } else {
                t.artists.as_str()
            }
        })
        .unwrap_or("Open Account to sign in or try sample songs");
    let album_meta = track
        .map(|t| {
            let mut s = t.album.clone();
            if !t.year.is_empty() {
                if !s.is_empty() {
                    s.push_str("  ·  ");
                }
                s.push_str(&t.year);
            }
            if t.explicit {
                if !s.is_empty() {
                    s.push_str("  ");
                }
                s.push_str("E");
            }
            s
        })
        .unwrap_or_default();

    b.text_wrap(524, 264, 692, 124, title, "display", 42, INK, "left", 2);
    b.text(524, 396, 692, 42, artist, "sans", 25, DARK, "left");
    if !album_meta.is_empty() {
        b.text(524, 444, 692, 34, album_meta, "serif", 20, MID, "left");
    }

    // Single understated mono line for audio metadata (ONLY when available — NO 4 boxes!)
    let feat = track.and_then(|t| {
        t.features
            .as_ref()
            .or_else(|| state.features_cache.get(&t.id))
    });
    let audio_line = if is_ep {
        format!("Episode  ·  {}  ·  Skip -15s / +30s", format_ms(dur_ms))
    } else if let Some(f) = feat {
        let mut parts: Vec<String> = Vec::with_capacity(4);
        if f.tempo > 1.0 {
            parts.push(format!("{} BPM", f.tempo.round() as u16));
        }
        let k = f.key_label();
        if k != "—" {
            parts.push(k);
        }
        if f.acousticness >= 0.6 {
            parts.push("Acoustic".into());
        } else if f.energy > 0.0 {
            parts.push(format!("Energy {}", f.energy_pct()));
        }
        parts.join("  ·  ")
    } else {
        String::new()
    };
    if !audio_line.is_empty() {
        b.text(524, 492, 692, 28, audio_line, "mono", 15, MUTED, "left");
    }

    // Quiet Device Pill (flat parchment, no heavy black border)
    let dev_label = state
        .active_device()
        .map(|d| d.name.clone())
        .unwrap_or_else(|| "Choose a speaker".into());
    b.fill(524, 534, 692, 54, PARCHMENT);
    draw_nav_icon(b, NavIcon::Devices, 542, 547, 28, DARK);
    b.text(582, centered_y(534, 54, 18), 516, 30, dev_label, "sans", 18, INK, "left");
    b.text(1106, centered_y(534, 54, 14), 92, 24, "Switch ›", "mono", 14, MID, "right");
    b.hit("nav:devices", 524, 534, 692, 54, "Switch speaker");

    // Crisp hairline divider beneath Hero
    b.hairline(MARGIN, 636, 1216);

    // 3. Clean Scrubber Bar (ZERO ruler tick marks, NO box outline, handled via CanvasTap!)
    let bx = PROGRESS_BAR_X as i16;
    let by = PROGRESS_BAR_Y as i16;
    let bw = PROGRESS_BAR_W;
    b.text(MARGIN, 700, 96, 32, format_ms(pos_ms), "mono", 19, INK, "left");
    b.text(1120, 700, 96, 32, format_ms(dur_ms), "mono", 19, MUTED, "right");

    b.fill(bx, by, bw, 8, SOFT);
    let fill_w = if dur_ms > 0 {
        ((pos_ms.min(dur_ms) * u64::from(bw)) / dur_ms) as u16
    } else {
        0
    };
    if fill_w > 0 {
        b.fill(bx, by, fill_w, 8, INK);
    }
    let knob_x = (bx + fill_w as i16).clamp(bx + 13, bx + bw as i16 - 13);
    // r=13 stays on tiny_skia smooth vector path (matches crisp volume thumb below!)
    b.circle(knob_x, by + 4, 13, PAPER, true, 1);
    b.circle(knob_x, by + 4, 13, INK, false, 3);

    let seek_hint = if state.sleep_timer != SleepTimer::Off {
        format!("Tap bar to seek  ·  Sleep {}", state.sleep_remaining_label(now_ms))
    } else {
        "Tap bar to seek".into()
    };
    b.text(bx, 746, bw, 24, seek_hint, "mono", 14, MUTED, "center");

    // 4. Spacious Tactile Transport Row (calm side buttons + bold solid-ink center Play/Pause)
    draw_transport_btn(b, "ctl:prev", MARGIN, 824, 186, 132, "prev", "Prev");
    draw_transport_btn(b, "ctl:back15", 254, 824, 186, 132, "rw", "-15s");

    b.fill(468, 812, 328, 156, INK);
    if state.is_playing {
        vec_pause(b, 606, 840, 52, PAPER);
    } else {
        vec_play(b, 606, 840, 52, PAPER);
    }
    b.text(
        476,
        910,
        312,
        34,
        if state.is_playing { "PAUSE" } else { "PLAY" },
        "sans",
        21,
        PAPER,
        "center",
    );
    b.hit("ctl:toggle", 468, 812, 328, 156, if state.is_playing { "Pause" } else { "Play" });

    draw_transport_btn(
        b,
        "ctl:fwd15",
        824,
        824,
        186,
        132,
        "ff",
        if is_ep { "+30s" } else { "+15s" },
    );
    draw_transport_btn(b, "ctl:next", 1030, 824, 186, 132, "next", "Next");

    // 5. Quiet Flat Utility Row (no heavy outlines!)
    let u_y: i16 = 1008;
    let u_w: u16 = 274;
    let u_h: u16 = 82;
    draw_utility_pill(
        b,
        "ctl:shuffle",
        MARGIN,
        u_y,
        u_w,
        u_h,
        "shuffle",
        if state.shuffle { "Shuffle · On" } else { "Shuffle" },
        state.shuffle,
    );
    draw_utility_pill(
        b,
        "ctl:repeat",
        346,
        u_y,
        u_w,
        u_h,
        match state.repeat {
            RepeatMode::Track => "repeat1",
            _ => "repeat",
        },
        match state.repeat {
            RepeatMode::Off => "Repeat",
            RepeatMode::Context => "Repeat · All",
            RepeatMode::Track => "Repeat · 1",
        },
        state.repeat != RepeatMode::Off,
    );
    if is_ep {
        b.fill(644, u_y, u_w, u_h, PARCHMENT);
        b.text(652, centered_y(u_y, u_h, 16), u_w - 16, 26, "Podcast", "sans", 16, MUTED, "center");
    } else {
        draw_utility_pill(
            b,
            "ctl:like",
            644,
            u_y,
            u_w,
            u_h,
            if state.current_liked { "heart_fill" } else { "heart" },
            if state.current_liked { "Saved" } else { "Save" },
            state.current_liked,
        );
    }
    draw_utility_pill(
        b,
        "ctl:sleep",
        942,
        u_y,
        u_w,
        u_h,
        "moon",
        &if state.sleep_timer == SleepTimer::Off {
            "Sleep".into()
        } else {
            format!("Sleep · {}", state.sleep_remaining_label(now_ms))
        },
        state.sleep_timer != SleepTimer::Off,
    );

    // 6. Clean Volume Row (NO outer wrapper box, NO tick marks, smooth bar via CanvasTap!)
    let vy = VOLUME_BAR_Y as i16;
    let vx = VOLUME_BAR_X as i16;
    let vw = VOLUME_BAR_W;

    // − button
    b.fill(MARGIN, 1144, 92, 64, PAPER);
    b.stroke(MARGIN, 1144, 92, 64, 1, LIGHT_RULE);
    vec_minus(b, MARGIN + 46, 1176, 10, DARK);
    b.hit("ctl:vol_down", MARGIN, 1144, 92, 64, "Volume down");

    // Smooth volume track
    b.fill(vx, vy, vw, 8, SOFT);
    let vfill = ((u32::from(state.volume_percent) * u32::from(vw)) / 100) as u16;
    if vfill > 0 {
        b.fill(vx, vy, vfill, 8, INK);
    }
    let vknob = (vx + vfill as i16).clamp(vx + 8, vx + vw as i16 - 8);
    b.circle(vknob, vy + 4, 12, PAPER, true, 1);
    b.circle(vknob, vy + 4, 12, INK, false, 3);

    // Percentage
    b.text(
        864,
        centered_y(1144, 64, 19),
        88,
        30,
        format!("{}%", state.volume_percent),
        "mono",
        19,
        INK,
        "right",
    );

    // + button
    b.fill(974, 1144, 92, 64, PAPER);
    b.stroke(974, 1144, 92, 64, 1, LIGHT_RULE);
    vec_plus(b, 974 + 46, 1176, 10, DARK);
    b.hit("ctl:vol_up", 974, 1144, 92, 64, "Volume up");

    // Mute toggle
    let muted = state.volume_percent == 0;
    b.fill(1086, 1144, 130, 64, if muted { INK } else { PAPER });
    if !muted {
        b.stroke(1086, 1144, 130, 64, 1, LIGHT_RULE);
    }
    vec_volume(b, 1102, 1163, 26, if muted { PAPER } else { DARK }, muted);
    b.text(
        1136,
        centered_y(1144, 64, 17),
        70,
        28,
        if muted { "Muted" } else { "Mute" },
        "sans",
        17,
        if muted { PAPER } else { DARK },
        "left",
    );
    b.hit("ctl:mute", 1086, 1144, 130, 64, "Toggle mute");

    // 7. Airy Lyrics & Up Next Footer (hairline rules ONLY — ZERO double boxes!)
    b.hairline(MARGIN, 1254, 1216);
    b.line(632, 1278, 632, 1492, 1, LIGHT_RULE);

    // Left: Lyrics Peek
    b.text(MARGIN, 1280, 340, 24, "LYRICS", "mono", 14, MUTED, "left");
    b.text(468, 1280, 136, 24, "Open ›", "mono", 14, INK, "right");
    let (cur_line, nxt_line) = match &state.current_lyrics {
        Some(lyr) if !lyr.lines.is_empty() => {
            if let Some(idx) = active_line_index(&lyr.lines, pos_ms) {
                let c = lyr.lines[idx].text.as_str();
                let n = lyr.lines.get(idx + 1).map(|l| l.text.as_str()).unwrap_or("");
                (c, n)
            } else {
                (
                    lyr.lines[0].text.as_str(),
                    lyr.lines.get(1).map(|l| l.text.as_str()).unwrap_or(""),
                )
            }
        }
        _ => ("Tap to load synced lyrics", "Tap any line to jump to that moment"),
    };
    b.text_wrap(MARGIN, 1320, 556, 78, cur_line, "serif", 25, INK, "left", 2);
    b.text(MARGIN, 1412, 556, 32, nxt_line, "serif", 19, MUTED, "left");
    b.hit("nav:lyrics", MARGIN, 1270, 556, 232, "Open Lyrics");

    // Right: Up Next + Quick Actions (strict non-overlapping regions!)
    b.text(660, 1280, 340, 24, "UP NEXT", "mono", 14, MUTED, "left");
    b.text(1080, 1280, 136, 24, "Queue ›", "mono", 14, INK, "right");
    if let Some(next_item) = state.queue_items.first() {
        b.text(660, 1320, 556, 34, &next_item.track.name, "serif", 25, INK, "left");
        b.text(660, 1360, 556, 28, &next_item.track.artists, "sans", 18, MUTED, "left");
    } else {
        b.text(660, 1328, 556, 34, "Queue is empty", "serif", 22, MUTED, "left");
    }
    b.hit("nav:queue", 660, 1270, 556, 138, "Open Queue");

    if is_ep {
        b.fill(660, 1428, 268, 58, PARCHMENT);
        b.text(668, centered_y(1428, 58, 16), 252, 26, "Playlists N/A", "sans", 16, MUTED, "center");
        b.fill(948, 1428, 268, 58, PARCHMENT);
        b.text(956, centered_y(1428, 58, 16), 252, 26, "Radio N/A", "sans", 16, MUTED, "center");
    } else {
        b.pill_btn("open:add_to_playlist", 660, 1428, 268, 58, "+ Add to Playlist", false, 17);
        b.pill_btn("radio:current", 948, 1428, 268, 58, "Start Radio", false, 17);
    }
}

fn draw_transport_btn(b: &mut Builder, id: &str, x: i16, y: i16, w: u16, h: u16, kind: &str, label: &str) {
    b.fill(x, y, w, h, PAPER);
    b.stroke(x, y, w, h, 1, LIGHT_RULE);
    let ix = x + (w as i16 - 38) / 2;
    let iy = y + 26;
    match kind {
        "prev" => vec_prev(b, ix, iy, 38, INK),
        "next" => vec_next(b, ix, iy, 38, INK),
        "rw" => vec_rw(b, ix, iy, 38, INK),
        "ff" => vec_ff(b, ix, iy, 38, INK),
        _ => {}
    }
    b.text(x + 8, y + 84, w.saturating_sub(16), 26, label, "sans", 17, DARK, "center");
    b.hit(id, x, y, w, h, label);
}

#[allow(clippy::too_many_arguments)]
fn draw_utility_pill(
    b: &mut Builder,
    id: &str,
    x: i16,
    y: i16,
    w: u16,
    h: u16,
    kind: &str,
    label: &str,
    active: bool,
) {
    let bg = if active { SOFT } else { PARCHMENT };
    b.fill(x, y, w, h, bg);
    if active {
        b.fill(x, y + h as i16 - 4, w, 4, INK);
    }
    let fg = if active { INK } else { DARK };
    let ix = x + 28;
    let iy = y + (h as i16 - 26) / 2;
    match kind {
        "shuffle" => vec_shuffle(b, ix, iy, 26, fg),
        "repeat" => vec_repeat(b, ix, iy, 26, fg, false),
        "repeat1" => vec_repeat(b, ix, iy, 26, fg, true),
        "heart" => vec_heart(b, ix, iy, 26, fg, false),
        "heart_fill" => vec_heart(b, ix, iy, 26, fg, true),
        "moon" => vec_moon(b, ix, iy, 26, fg, bg),
        _ => {}
    }
    b.text(x + 70, centered_y(y, h, 18), w.saturating_sub(86), 28, label, "sans", 18, fg, "left");
    b.hit(id, x, y, w, h, label);
}

// ---------------- Add-to-Playlist Picker Modal ----------------

fn draw_add_to_playlist_modal(b: &mut Builder, state: &AppState) {
    b.fill(MARGIN, 192, CONTENT_W, 1316, PAPER);
    b.stroke(MARGIN, 192, CONTENT_W, 1316, 2, INK);
    let title = state
        .current_track
        .as_ref()
        .map(|t| format!("Add \"{}\" to playlist", t.name))
        .unwrap_or_else(|| "Add to playlist".into());
    b.text(84, 224, 900, 44, title, "display", 30, INK, "left");
    b.quiet_btn("modal:close", 1016, 214, 164, 62, "Cancel", 19);
    b.hairline(84, 294, 1180);

    if state.playlists.is_empty() {
        b.text(
            84,
            400,
            1096,
            48,
            "No playlists yet — create one in Library.",
            "serif",
            24,
            MUTED,
            "center",
        );
        return;
    }
    let per_page = 7usize;
    let total_pages = state.playlists.len().div_ceil(per_page).max(1);
    let page = state.add_to_playlist_page.min(total_pages - 1);
    let start = page * per_page;
    let mut y: i16 = 318;
    for (off, pl) in state.playlists.iter().skip(start).take(per_page).enumerate() {
        let i = start + off;
        b.text(84, y + 20, 840, 38, &pl.name, "serif", 26, INK, "left");
        b.text(
            84,
            y + 64,
            840,
            26,
            format!("{} songs  ·  {}", pl.track_count, pl.owner),
            "mono",
            15,
            MUTED,
            "left",
        );
        b.pill_btn(&format!("pl:add_cur:{i}"), 988, y + 28, 192, 60, "Add Here", true, 18);
        y += 126;
        b.hairline(84, y, 1180);
    }
    if total_pages > 1 {
        draw_pager_bar(b, "modal:prev", "modal:next", page, total_pages, 1420);
    }
}

// ---------------- Screen 2: Calm Lyrics Reader ----------------

fn draw_lyrics(b: &mut Builder, state: &AppState, now_ms: i64) {
    let track = state.current_track.as_ref();
    let pos_ms = state.estimated_progress_ms(now_ms);

    let hdr_title = track
        .map(|t| format!("{} — {}", t.name, t.artists))
        .unwrap_or_else(|| "Nothing playing".into());
    b.text(MARGIN, 198, 636, 36, hdr_title, "display", 26, INK, "left");
    let src_tag = match &state.current_lyrics {
        Some(l) if l.synced => "Synced lyrics  ·  Tap any line to jump",
        Some(l) if l.instrumental => "Instrumental",
        Some(_) => "Lyrics",
        None => "No lyrics loaded",
    };
    b.text(MARGIN, 240, 636, 24, src_tag, "mono", 14, MUTED, "left");

    b.chip("lyrics:size:s", 708, 200, 64, 54, "S", matches!(state.lyric_size, LyricSize::Small));
    b.chip("lyrics:size:m", 782, 200, 64, 54, "M", matches!(state.lyric_size, LyricSize::Medium));
    b.chip("lyrics:size:l", 856, 200, 64, 54, "L", matches!(state.lyric_size, LyricSize::Large));
    b.pill_btn("lyrics:follow", 936, 200, 128, 54, "Follow", false, 17);
    b.quiet_btn("lyrics:refresh", 1076, 200, 140, 54, "Refresh", 17);

    b.hairline(MARGIN, 278, 1216);

    let per_page = state.lyric_size.lines_per_page();
    let row_h = state.lyric_size.row_h();
    let font_px = state.lyric_size.font_px();
    let total_pages = state.lyrics_total_pages();
    let page = state.lyrics_page.min(total_pages - 1);

    if let Some(lyr) = &state.current_lyrics {
        if lyr.lines.is_empty() {
            b.text(MARGIN, 740, CONTENT_W, 48, "No lyric lines available.", "serif", 26, MUTED, "center");
        } else {
            let active_idx = active_line_index(&lyr.lines, pos_ms);
            let start = page * per_page;
            let mut y: i16 = 304;
            for (offset, line) in lyr.lines.iter().skip(start).take(per_page).enumerate() {
                let global_idx = start + offset;
                let is_active = active_idx == Some(global_idx);
                if y + row_h as i16 > 1344 {
                    break;
                }
                if is_active {
                    b.fill(MARGIN, y, CONTENT_W, row_h - 6, PARCHMENT);
                    b.fill(MARGIN, y, 5, row_h - 6, INK);
                }
                let ts_str = line.time_ms.map(format_ms).unwrap_or_else(|| "—".into());
                b.text(
                    MARGIN + 22,
                    centered_y(y, row_h - 6, 16),
                    96,
                    26,
                    ts_str,
                    "mono",
                    16,
                    if is_active { INK } else { MUTED },
                    "left",
                );
                b.text_wrap(
                    MARGIN + 132,
                    y + 12,
                    CONTENT_W - 156,
                    row_h - 24,
                    &line.text,
                    "serif",
                    font_px,
                    if is_active { INK } else { DARK },
                    "left",
                    2,
                );
                if let Some(ms) = line.time_ms {
                    b.hit(
                        format!("lyrics:seek:{ms}"),
                        MARGIN,
                        y,
                        CONTENT_W,
                        row_h - 6,
                        format!("Jump to {}", format_ms(ms)),
                    );
                }
                y += row_h as i16;
            }
        }
    } else {
        b.text(MARGIN, 680, CONTENT_W, 48, "Lyrics not loaded yet.", "display", 32, DARK, "center");
        b.text(
            MARGIN,
            740,
            CONTENT_W,
            36,
            "Tap Refresh above to look up synced lyrics.",
            "sans",
            21,
            MUTED,
            "center",
        );
    }

    draw_pager_bar(b, "lyrics:prev", "lyrics:next", page, total_pages, 1372);
    b.hairline(MARGIN, 1446, 1216);

    let dur_ms = track.map(|t| t.duration_ms).unwrap_or(0);
    b.quiet_btn("ctl:prev", MARGIN, 1460, 118, 56, "Prev", 18);
    b.pill_btn(
        "ctl:toggle",
        180,
        1460,
        152,
        56,
        if state.is_playing { "Pause" } else { "Play" },
        true,
        18,
    );
    b.quiet_btn("ctl:next", 346, 1460, 118, 56, "Next", 18);
    b.text(
        486,
        centered_y(1460, 56, 17),
        730,
        28,
        format!(
            "{} / {}  ·  {}",
            format_ms(pos_ms),
            format_ms(dur_ms),
            if state.is_playing { "Playing" } else { "Paused" }
        ),
        "mono",
        17,
        MID,
        "right",
    );
}

// ---------------- Screen 3: Calm Library ----------------

fn draw_library(b: &mut Builder, state: &AppState) {
    let tabs = [
        (LibraryTab::Playlists, "lib:tab:playlists", "Playlists"),
        (LibraryTab::Liked, "lib:tab:liked", "Liked"),
        (LibraryTab::Albums, "lib:tab:albums", "Albums"),
        (LibraryTab::Podcasts, "lib:tab:podcasts", "Podcasts"),
        (LibraryTab::Top, "lib:tab:top", "Top & Radio"),
    ];
    let active_tab = match state.drill_kind {
        DrillKind::Playlist => LibraryTab::Playlists,
        DrillKind::Album => LibraryTab::Albums,
        DrillKind::Show => LibraryTab::Podcasts,
        DrillKind::Radio => LibraryTab::Top,
        DrillKind::None => state.library_tab,
    };
    let tab_w: i16 = 230;
    for (i, (tab, id, label)) in tabs.iter().enumerate() {
        b.underline_tab(id, MARGIN + (i as i16) * (tab_w + 4), 192, tab_w as u16, 62, label, *tab == active_tab, 20);
    }
    b.hairline(MARGIN, 256, 1216);

    // Sub-header row
    if state.drill_kind != DrillKind::None {
        b.quiet_btn("lib:back", MARGIN, 274, 132, 54, "← Back", 17);
        b.text(204, centered_y(274, 54, 24), 800, 36, &state.drill_title, "display", 26, INK, "left");
        if state.drill_kind != DrillKind::Show {
            b.pill_btn("lib:play_drill_all", 1030, 274, 186, 54, "Play All", true, 18);
        }
    } else if state.library_tab == LibraryTab::Playlists {
        let pl_tot = state.playlists_total.max(state.playlists.len());
        let pl_msg = if pl_tot > state.playlists.len() {
            let a = state.playlists_offset + 1;
            let z = state.playlists_offset + state.playlists.len();
            format!("{pl_tot} playlists (showing {a}–{z})")
        } else {
            format!("{pl_tot} playlists")
        };
        b.text(MARGIN, centered_y(274, 54, 17), 820, 28, pl_msg, "mono", 16, MUTED, "left");
        b.pill_btn("__search__:create_playlist", 960, 274, 256, 54, "+ New Playlist", true, 18);
    } else if state.library_tab == LibraryTab::Top {
        b.chip("lib:top_tracks", MARGIN, 276, 144, 50, "Songs", !state.top_show_artists);
        b.chip("lib:top_artists", 204, 276, 144, 50, "Artists", state.top_show_artists);
        b.chip("lib:range:short", 704, 276, 160, 50, "4 Weeks", state.top_range == TimeRange::ShortTerm);
        b.chip("lib:range:medium", 876, 276, 164, 50, "6 Months", state.top_range == TimeRange::MediumTerm);
        b.chip("lib:range:long", 1052, 276, 164, 50, "All Time", state.top_range == TimeRange::LongTerm);
    } else {
        let msg = match state.library_tab {
            LibraryTab::Liked => {
                let lt = state.liked_total.max(state.liked_tracks.len());
                if lt > state.liked_tracks.len() {
                    let a = state.liked_offset + 1;
                    let z = state.liked_offset + state.liked_tracks.len();
                    format!("{lt} saved songs (loaded {a}–{z})")
                } else {
                    format!("{lt} saved songs")
                }
            }
            LibraryTab::Albums => format!("{} saved albums", state.albums.len()),
            LibraryTab::Podcasts => format!("{} followed shows", state.shows.len()),
            _ => String::new(),
        };
        b.text(MARGIN, centered_y(274, 54, 17), 900, 28, msg, "mono", 16, MUTED, "left");
    }
    b.hairline(MARGIN, 344, 1216);

    let per_page = 6usize;
    let total_items = match state.drill_kind {
        DrillKind::Playlist | DrillKind::Album | DrillKind::Radio => state.drill_tracks.len(),
        DrillKind::Show => state.drill_episodes.len(),
        DrillKind::None => match state.library_tab {
            LibraryTab::Playlists => state.playlists_total.max(state.playlists.len()),
            LibraryTab::Liked => state.liked_total.max(state.liked_tracks.len()),
            LibraryTab::Albums => state.albums.len(),
            LibraryTab::Podcasts => state.shows.len(),
            LibraryTab::Top => {
                if state.top_show_artists {
                    state.top_artists.len()
                } else {
                    state.top_tracks.len()
                }
            }
        },
    };
    let total_pages = total_items.div_ceil(per_page).max(1);
    let page = state.library_page.min(total_pages - 1);
    let global_start = page * per_page;
    let start = match (state.drill_kind, state.library_tab) {
        (DrillKind::None, LibraryTab::Playlists) => global_start.saturating_sub(state.playlists_offset),
        (DrillKind::None, LibraryTab::Liked) => global_start.saturating_sub(state.liked_offset),
        _ => global_start,
    };

    if total_items == 0 {
        b.text(
            MARGIN,
            520,
            CONTENT_W,
            44,
            "Nothing here yet — tap Sync or explore Search.",
            "serif",
            24,
            MUTED,
            "center",
        );
    }

    let mut y: i16 = 358;
    match state.drill_kind {
        DrillKind::Playlist | DrillKind::Album | DrillKind::Radio => {
            for (offset, tr) in state.drill_tracks.iter().skip(start).take(per_page).enumerate() {
                let idx = start + offset;
                draw_list_row(
                    b,
                    y,
                    &format!("{}. {}", idx + 1, tr.name),
                    &format!("{}  ·  {}", tr.artists, tr.album),
                    &format_ms(tr.duration_ms),
                    &format!("drill:play:{idx}"),
                    "Play",
                    Some((&format!("drill:q:{idx}"), "+ Queue")),
                    None,
                );
                y += 176;
            }
        }
        DrillKind::Show => {
            for (offset, ep) in state.drill_episodes.iter().skip(start).take(per_page).enumerate() {
                let idx = start + offset;
                let progress = if ep.fully_played {
                    Some((100, "Played".to_string()))
                } else if ep.duration_ms > 0 && ep.resume_position_ms > 0 {
                    let pct = ((ep.resume_position_ms * 100) / ep.duration_ms).min(100) as u8;
                    Some((pct, format!("Resume {}", format_ms(ep.resume_position_ms))))
                } else {
                    None
                };
                draw_list_row(
                    b,
                    y,
                    &ep.name,
                    &format!("{}  ·  {}", ep.release_date, format_ms(ep.duration_ms)),
                    &progress.as_ref().map(|p| p.1.clone()).unwrap_or_else(|| "Unplayed".into()),
                    &format!("ep:play:{idx}"),
                    if ep.resume_position_ms > 0 && !ep.fully_played { "Resume" } else { "Play" },
                    None,
                    progress.map(|p| p.0),
                );
                y += 176;
            }
        }
        DrillKind::None => match state.library_tab {
            LibraryTab::Playlists => {
                for (offset, pl) in state.playlists.iter().skip(start).take(per_page).enumerate() {
                    let idx = start + offset;
                    draw_list_row(
                        b,
                        y,
                        &pl.name,
                        &format!("{}  ·  {}", pl.owner, pl.description),
                        &format!("{} songs", pl.track_count),
                        &format!("pl:open:{idx}"),
                        "Open",
                        Some((&format!("pl:play:{idx}"), "Play")),
                        None,
                    );
                    y += 176;
                }
            }
            LibraryTab::Liked => {
                for (offset, tr) in state.liked_tracks.iter().skip(start).take(per_page).enumerate() {
                    let idx = start + offset;
                    draw_list_row(
                        b,
                        y,
                        &tr.name,
                        &format!("{}  ·  {}", tr.artists, tr.album),
                        &format_ms(tr.duration_ms),
                        &format!("liked:play:{idx}"),
                        "Play",
                        Some((&format!("liked:unlike:{idx}"), "Remove")),
                        None,
                    );
                    y += 176;
                }
            }
            LibraryTab::Albums => {
                for (offset, alb) in state.albums.iter().skip(start).take(per_page).enumerate() {
                    let idx = start + offset;
                    draw_list_row(
                        b,
                        y,
                        &alb.name,
                        &format!("{}  ·  {}", alb.artist, alb.year),
                        &format!("{} songs", alb.track_count),
                        &format!("alb:open:{idx}"),
                        "Open",
                        Some((&format!("alb:play:{idx}"), "Play")),
                        None,
                    );
                    y += 176;
                }
            }
            LibraryTab::Podcasts => {
                for (offset, show) in state.shows.iter().skip(start).take(per_page).enumerate() {
                    let idx = start + offset;
                    draw_list_row(
                        b,
                        y,
                        &show.name,
                        &show.publisher,
                        &format!("{} episodes", show.episode_count),
                        &format!("show:open:{idx}"),
                        "Episodes",
                        None,
                        None,
                    );
                    y += 176;
                }
            }
            LibraryTab::Top => {
                if state.top_show_artists {
                    for (offset, art) in state.top_artists.iter().skip(start).take(per_page).enumerate() {
                        let idx = start + offset;
                        draw_list_row(
                            b,
                            y,
                            &format!("{}. {}", idx + 1, art.name),
                            &art.genres,
                            &format_followers(art.followers),
                            &format!("top_art:radio:{idx}"),
                            "Radio",
                            None,
                            None,
                        );
                        y += 176;
                    }
                } else {
                    for (offset, tr) in state.top_tracks.iter().skip(start).take(per_page).enumerate() {
                        let idx = start + offset;
                        draw_list_row(
                            b,
                            y,
                            &format!("{}. {}", idx + 1, tr.name),
                            &format!("{}  ·  {}", tr.artists, tr.album),
                            &format_ms(tr.duration_ms),
                            &format!("top_tr:play:{idx}"),
                            "Play",
                            Some((&format!("top_tr:radio:{idx}"), "Radio")),
                            None,
                        );
                        y += 176;
                    }
                }
            }
        },
    }

    draw_pager_bar(b, "lib:prev", "lib:next", page, total_pages, 1454);
}

// ---------------- Screen 4: Search & Reading Moods ----------------

fn draw_search(b: &mut Builder, state: &AppState) {
    // Clean single search input bar
    b.fill(MARGIN, 196, CONTENT_W, 78, PAPER);
    b.stroke(MARGIN, 196, CONTENT_W, 78, 2, INK);
    draw_nav_icon(b, NavIcon::Search, 72, 220, 30, INK);
    let (txt, col) = if state.search_query.is_empty() {
        ("Search songs, albums, artists, playlists, podcasts...", MUTED)
    } else {
        (state.search_query.as_str(), INK)
    };
    b.text(122, centered_y(196, 78, 22), 936, 36, txt, "sans", 22, col, "left");
    b.text(1070, centered_y(196, 78, 15), 124, 26, "Type ›", "mono", 15, MID, "right");
    b.hit("__search__:spotify_search", MARGIN, 196, CONTENT_W, 78, "Search Spotify");

    // Filter chips
    let filters = [
        (SearchFilter::Track, "search:filter:track"),
        (SearchFilter::Album, "search:filter:album"),
        (SearchFilter::Artist, "search:filter:artist"),
        (SearchFilter::Playlist, "search:filter:playlist"),
        (SearchFilter::Show, "search:filter:show"),
    ];
    let moods_active = state.show_moods || state.search_query.is_empty();
    for (i, (f, id)) in filters.iter().enumerate() {
        let x = MARGIN + (i as i16) * (182 + 12);
        b.chip(id, x, 294, 182, 52, f.label(), !moods_active && *f == state.search_filter);
    }
    b.chip("search:moods", 1022, 294, 194, 52, "Moods", moods_active);

    if moods_active {
        b.text(MARGIN, 380, 600, 28, "READING MOODS", "mono", 15, MUTED, "left");
        b.hairline(MARGIN, 416, 1216);

        let moods = demo::reading_moods();
        for (i, mood) in moods.iter().enumerate() {
            let col_i = (i % 2) as i16;
            let row_i = (i / 2) as i16;
            let x = MARGIN + col_i * (568 + 32);
            let y = 442 + row_i * (204 + 24);
            b.fill(x, y, 568, 204, PARCHMENT);
            b.fill(x, y, 4, 204, INK);
            b.text(x + 32, y + 26, 400, 22, &mood.tag, "mono", 14, MUTED, "left");
            b.text(x + 32, y + 58, 504, 46, &mood.title, "display", 32, INK, "left");
            b.text_wrap(x + 32, y + 112, 504, 48, &mood.subtitle, "sans", 18, DARK, "left", 2);
            b.text(x + 32, y + 166, 504, 22, "Play mood ›", "mono", 14, INK, "right");
            b.hit(format!("search:mood:{}", mood.id), x, y, 568, 204, &mood.title);
        }

        b.text(MARGIN, 1146, 600, 28, "RECENT SEARCHES", "mono", 15, MUTED, "left");
        b.hairline(MARGIN, 1182, 1216);
        for (i, q) in state.recent_searches.iter().take(6).enumerate() {
            let col_i = (i % 2) as i16;
            let row_i = (i / 2) as i16;
            let x = MARGIN + col_i * (568 + 32);
            let y = 1204 + row_i * 88;
            draw_nav_icon(b, NavIcon::Search, x + 8, y + 22, 24, MID);
            b.text(x + 48, centered_y(y, 68, 20), 500, 32, q, "sans", 20, INK, "left");
            b.hairline(x, y + 72, x + 568);
            b.hit(format!("search:recent:{i}"), x, y, 568, 68, q);
        }
        return;
    }

    b.hairline(MARGIN, 366, 1216);
    let per_page = 6usize;
    let total = match state.search_filter {
        SearchFilter::Track => state.search_results.tracks.len(),
        SearchFilter::Album => state.search_results.albums.len(),
        SearchFilter::Artist => state.search_results.artists.len(),
        SearchFilter::Playlist => state.search_results.playlists.len(),
        SearchFilter::Show => state.search_results.shows.len(),
    };
    let total_pages = total.div_ceil(per_page).max(1);
    let page = state.search_page.min(total_pages - 1);
    let start = page * per_page;

    if total == 0 {
        b.text(MARGIN, 520, CONTENT_W, 44, "No matching results found.", "serif", 24, MUTED, "center");
        return;
    }

    let mut y: i16 = 374;
    match state.search_filter {
        SearchFilter::Track => {
            for (off, tr) in state.search_results.tracks.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_row(
                    b,
                    y,
                    &tr.name,
                    &format!("{}  ·  {}", tr.artists, tr.album),
                    &format_ms(tr.duration_ms),
                    &format!("search:play_tr:{idx}"),
                    "Play",
                    Some((&format!("search:q_tr:{idx}"), "+ Queue")),
                    None,
                );
                y += 176;
            }
        }
        SearchFilter::Album => {
            for (off, alb) in state.search_results.albums.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_row(
                    b,
                    y,
                    &alb.name,
                    &format!("{}  ·  {}", alb.artist, alb.year),
                    &format!("{} songs", alb.track_count),
                    &format!("search:open_alb:{idx}"),
                    "Open",
                    None,
                    None,
                );
                y += 176;
            }
        }
        SearchFilter::Artist => {
            for (off, art) in state.search_results.artists.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_row(
                    b,
                    y,
                    &art.name,
                    &art.genres,
                    &format_followers(art.followers),
                    &format!("search:radio_art:{idx}"),
                    "Radio",
                    None,
                    None,
                );
                y += 176;
            }
        }
        SearchFilter::Playlist => {
            for (off, pl) in state.search_results.playlists.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_row(
                    b,
                    y,
                    &pl.name,
                    &pl.owner,
                    &format!("{} songs", pl.track_count),
                    &format!("search:open_pl:{idx}"),
                    "Open",
                    None,
                    None,
                );
                y += 176;
            }
        }
        SearchFilter::Show => {
            for (off, sh) in state.search_results.shows.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_row(
                    b,
                    y,
                    &sh.name,
                    &sh.publisher,
                    &format!("{} episodes", sh.episode_count),
                    &format!("search:open_show:{idx}"),
                    "Open",
                    None,
                    None,
                );
                y += 176;
            }
        }
    }
    draw_pager_bar(b, "search:prev", "search:next", page, total_pages, 1454);
}

// ---------------- Screen 5: Queue & Recently Played ----------------

fn draw_queue(b: &mut Builder, state: &AppState) {
    b.underline_tab("q:tab:up_next", MARGIN, 192, 340, 62, "Up Next", state.queue_tab == QueueTab::UpNext, 21);
    b.underline_tab("q:tab:recent", 412, 192, 340, 62, "Recently Played", state.queue_tab == QueueTab::Recent, 21);
    b.quiet_btn("q:refresh", 1044, 194, 172, 54, "Refresh", 18);
    b.hairline(MARGIN, 256, 1216);

    // Calm current track strip
    b.fill(MARGIN, 274, CONTENT_W, 74, PARCHMENT);
    b.text(72, 286, 200, 20, "NOW PLAYING", "mono", 13, MUTED, "left");
    let cur = state
        .current_track
        .as_ref()
        .map(|t| format!("{} — {}", t.name, t.artists))
        .unwrap_or_else(|| "Nothing playing".into());
    b.text(72, 308, 920, 30, cur, "serif", 22, INK, "left");
    b.quiet_btn("nav:now_playing", 1028, 285, 168, 52, "Player ›", 17);

    let per_page = 6usize;
    let total = match state.queue_tab {
        QueueTab::UpNext => state.queue_items.len(),
        QueueTab::Recent => state.recent_items.len(),
    };
    let total_pages = total.div_ceil(per_page).max(1);
    let page = state.queue_page.min(total_pages - 1);
    let start = page * per_page;

    if total == 0 {
        b.text(MARGIN, 520, CONTENT_W, 44, "No songs in this list yet.", "serif", 24, MUTED, "center");
    }

    let mut y: i16 = 374;
    match state.queue_tab {
        QueueTab::UpNext => {
            for (off, item) in state.queue_items.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_row(
                    b,
                    y,
                    &format!("{}. {}", idx + 1, item.track.name),
                    &format!("{}  ·  {}", item.track.artists, item.track.album),
                    &format_ms(item.track.duration_ms),
                    &format!("q:play:{idx}"),
                    "Play Now",
                    None,
                    None,
                );
                y += 176;
            }
        }
        QueueTab::Recent => {
            for (off, item) in state.recent_items.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_row(
                    b,
                    y,
                    &item.track.name,
                    &format!("{}  ·  {}", item.track.artists, item.track.album),
                    &format!("Played {}", item.played_at),
                    &format!("q:rec_play:{idx}"),
                    "Play",
                    Some((&format!("q:rec_q:{idx}"), "+ Queue")),
                    None,
                );
                y += 176;
            }
        }
    }
    draw_pager_bar(b, "q:prev", "q:next", page, total_pages, 1454);
}

// ---------------- Screen 6: Devices ----------------

fn draw_devices(b: &mut Builder, state: &AppState) {
    b.text(MARGIN, 198, 820, 24, "SPEAKERS & DEVICES", "mono", 14, MUTED, "left");
    let summary = state
        .active_device()
        .map(|d| format!("Playing on {} ({}%)", d.name, d.volume_percent))
        .unwrap_or_else(|| "No active speaker found".into());
    b.text(MARGIN, 226, 860, 34, summary, "display", 26, INK, "left");
    b.quiet_btn("dev:refresh", 996, 202, 220, 56, "Refresh Devices", 17);
    b.hairline(MARGIN, 278, 1216);

    let per_page = 4usize;
    let total_pages = state.devices.len().div_ceil(per_page).max(1);
    let page = state.devices_page.min(total_pages - 1);
    let start = page * per_page;

    if state.devices.is_empty() {
        b.text(
            MARGIN,
            460,
            CONTENT_W,
            44,
            "Open Spotify on any speaker, phone, or computer and tap Refresh.",
            "serif",
            23,
            MUTED,
            "center",
        );
    }

    let mut y: i16 = 304;
    for (off, dev) in state.devices.iter().skip(start).take(per_page).enumerate() {
        let idx = start + off;
        let card_h: u16 = 240;
        if dev.is_active {
            b.fill(MARGIN, y, CONTENT_W, card_h, PARCHMENT);
            b.fill(MARGIN, y, 5, card_h, INK);
        }

        let badge = if dev.is_active {
            format!("{}  ·  ACTIVE", dev.device_type.to_ascii_uppercase())
        } else if dev.is_restricted {
            format!("{}  ·  VOLUME LOCKED", dev.device_type.to_ascii_uppercase())
        } else {
            dev.device_type.to_ascii_uppercase()
        };
        b.text(80, y + 30, 760, 24, badge, "mono", 14, if dev.is_active { INK } else { MUTED }, "left");
        b.text(80, y + 66, 800, 46, &dev.name, "display", 32, INK, "left");

        // Smooth minimalist volume bar (no heavy outline!)
        let bar_w: u16 = 460;
        b.fill(80, y + 158, bar_w, 8, SOFT);
        let fill_w = ((u32::from(dev.volume_percent) * u32::from(bar_w)) / 100) as u16;
        if fill_w > 0 {
            b.fill(80, y + 158, fill_w, 8, if dev.is_restricted { MUTED } else { INK });
        }
        b.text(
            558,
            y + 144,
            88,
            32,
            format!("{}%", dev.volume_percent),
            "mono",
            19,
            if dev.is_restricted { MUTED } else { INK },
            "left",
        );

        if dev.is_restricted {
            b.text(952, centered_y(y + 84, 96, 17), 232, 28, "Restricted", "sans", 17, MUTED, "center");
        } else {
            b.fill(676, y + 132, 92, 56, PAPER);
            b.stroke(676, y + 132, 92, 56, 1, LIGHT_RULE);
            vec_minus(b, 676 + 46, y + 160, 9, DARK);
            b.hit(format!("dev:vdown:{idx}"), 676, y + 132, 92, 56, "Volume down");

            b.fill(784, y + 132, 92, 56, PAPER);
            b.stroke(784, y + 132, 92, 56, 1, LIGHT_RULE);
            vec_plus(b, 784 + 46, y + 160, 9, DARK);
            b.hit(format!("dev:vup:{idx}"), 784, y + 132, 92, 56, "Volume up");

            if dev.is_active {
                b.quiet_btn(&format!("dev:transfer:{idx}"), 956, y + 84, 228, 84, "Playing Here", 19);
            } else {
                b.pill_btn(&format!("dev:transfer:{idx}"), 956, y + 84, 228, 84, "Play Here", true, 19);
            }
        }

        y += 240;
        b.hairline(MARGIN, y, 1216);
        y += 24;
    }

    draw_pager_bar(b, "dev:prev", "dev:next", page, total_pages, 1454);
}

// ---------------- Shared Hairline List Row & Pager ----------------

#[allow(clippy::too_many_arguments)]
fn draw_list_row(
    b: &mut Builder,
    y: i16,
    title: &str,
    subtitle: &str,
    badge: &str,
    primary_id: &str,
    primary_label: &str,
    secondary: Option<(&str, &str)>,
    progress_pct: Option<u8>,
) {
    let h: u16 = 160;
    let text_w: u16 = if secondary.is_some() { 756 } else { 912 };
    b.text(MARGIN, y + 20, text_w, 36, title, "serif", 26, INK, "left");
    b.text_wrap(MARGIN, y + 62, text_w, 48, subtitle, "sans", 18, DARK, "left", 2);
    let badge_w: u16 = if progress_pct.is_some() { 240 } else { 360 };
    b.text(MARGIN, y + 116, badge_w, 24, badge, "mono", 15, MUTED, "left");

    if let Some(pct) = progress_pct {
        let bx = 304i16;
        let bw = 280u16;
        b.fill(bx, y + 124, bw, 6, SOFT);
        let fw = ((u32::from(pct.min(100)) * u32::from(bw)) / 100) as u16;
        if fw > 0 {
            b.fill(bx, y + 124, fw, 6, INK);
        }
    }

    if let Some((sec_id, sec_lbl)) = secondary {
        b.pill_btn(sec_id, 848, y + 50, 168, 60, sec_lbl, false, 18);
        b.pill_btn(primary_id, 1032, y + 50, 184, 60, primary_label, true, 18);
    } else {
        b.pill_btn(primary_id, 1016, y + 50, 200, 60, primary_label, true, 19);
    }

    b.hairline(MARGIN, y + h as i16, 1216);
}

fn draw_pager_bar(
    b: &mut Builder,
    prev_id: &str,
    next_id: &str,
    page: usize,
    total_pages: usize,
    y: i16,
) {
    if page > 0 {
        b.quiet_btn(prev_id, MARGIN, y, 208, 58, "← Previous", 18);
    }
    b.text(
        292,
        centered_y(y, 58, 17),
        680,
        28,
        format!("Page {} of {}", page + 1, total_pages.max(1)),
        "mono",
        17,
        MUTED,
        "center",
    );
    if page + 1 < total_pages {
        b.quiet_btn(next_id, 1008, y, 208, 58, "Next →", 18);
    }
}

// ---------------- Screen 7: Zero-Jargon Native Account Screen (`full_canvas: false`) ----------------

fn lyrics_saved_badge(count: usize) -> String {
    if count == 1 {
        "1 lyric saved".into()
    } else {
        format!("{count} lyrics saved")
    }
}

fn render_setup_native(state: &AppState, cfg: &ApiConfig) -> ScreenView {
    let signed_in = state.is_live(cfg);
    let mode_label = friendly_mode_label(state.connection_mode_label(cfg));

    // Primary 1-scan Phone Sign-In QR (`calico://spotify-signin` resolved by Calico OS!)
    if state.phone_qr_open {
        let banner = if !state.last_error.is_empty() {
            state.last_error.clone()
        } else {
            "Point your phone camera at the code below to connect Spotify.".into()
        };
        return ScreenView {
            title: "Sign in to Spotify".into(),
            subtitle: Some("Phone Sign-In".into()),
            search_bar: None,
            status_banner: Some(banner),
            qr_handoff: Some(QrHandoffView {
                title: "Sign in to Spotify".into(),
                caption: "Scan this code with your phone camera to connect your Spotify account.".into(),
                url: "calico://spotify-signin".into(),
                dismiss_action: "auth:dismiss_qr".into(),
            }),
            full_canvas: false,
            canvas: None,
            items: Vec::new(),
            actions: Vec::new(),
            page: 0,
            total_pages: 1,
        };
    }

    // Legacy fallback QR flow (only if user explicitly triggers `auth:start_pkce`)
    if state.qr_handoff_open {
        if let Some(pkce) = &state.pkce {
            let banner = if !state.last_error.is_empty() {
                state.last_error.clone()
            } else {
                "Scan with your phone, sign in, then paste the final page link above.".into()
            };
            return ScreenView {
                title: "Sign in to Spotify".into(),
                subtitle: Some("Manual Sign-In".into()),
                search_bar: Some(SearchBarView {
                    placeholder: "Paste the sign-in link here".into(),
                    query: String::new(),
                    submit_action: "oauth_code".into(),
                }),
                status_banner: Some(banner),
                qr_handoff: Some(QrHandoffView {
                    title: "Sign in to Spotify".into(),
                    caption: "Scan this code with your phone camera, sign in to Spotify, then copy and paste the final web link above.".into(),
                    url: pkce.authorize_url.clone(),
                    dismiss_action: "auth:dismiss_qr".into(),
                }),
                full_canvas: false,
                canvas: None,
                items: Vec::new(),
                actions: Vec::new(),
                page: 0,
                total_pages: 1,
            };
        }
    }

    let items = if signed_in {
        let name = state
            .profile
            .as_ref()
            .filter(|p| p.id != "demo_reader" && !p.display_name.trim().is_empty())
            .map(|p| p.display_name.clone())
            .unwrap_or_else(|| "Spotify User".into());
        let plan_sub = match &state.profile {
            Some(p) if p.product.eq_ignore_ascii_case("premium") => {
                format!("Premium plan ({}) — ready to play and control speakers.", p.country)
            }
            Some(p) if p.id != "demo_reader" => {
                format!("{} plan — Spotify requires Premium to control playback remotely.", p.product)
            }
            _ => "Account connected — tap Refresh to update what's playing.".into(),
        };
        vec![
            ListItemView {
                id: "account_connected".into(),
                title: format!("Connected as {name}"),
                subtitle: "Account active — playback controls ready.".into(),
                badge: Some("CONNECTED".into()),
                action_id: "auth:disconnect".into(),
                primary_label: Some("Sign Out".into()),
                secondary_action_id: None,
                secondary_label: None,
            },
            ListItemView {
                id: "account_plan".into(),
                title: "Playback & Speakers".into(),
                subtitle: plan_sub,
                badge: Some(lyrics_saved_badge(state.lyrics_cache.entries.len())),
                action_id: "nav:now_playing".into(),
                primary_label: Some("Open Player".into()),
                secondary_action_id: None,
                secondary_label: None,
            },
            ListItemView {
                id: "account_settings".into(),
                title: "App Settings & Storage".into(),
                subtitle: format!(
                    "Region: {} · Clear saved lyrics and track notes on this Kindle.",
                    cfg.market_code()
                ),
                badge: Some(mode_label.to_ascii_uppercase()),
                action_id: "auth:clear_cache".into(),
                primary_label: Some("Clear Cache".into()),
                secondary_action_id: None,
                secondary_label: None,
            },
        ]
    } else {
        vec![
            ListItemView {
                id: "setup_phone_signin".into(),
                title: "Sign in with your phone".into(),
                subtitle: "Scan a QR code with your phone camera to connect Spotify — no passwords or codes to type on Kindle.".into(),
                badge: Some("RECOMMENDED".into()),
                action_id: "auth:phone_qr".into(),
                primary_label: Some("Sign In".into()),
                secondary_action_id: None,
                secondary_label: None,
            },
            ListItemView {
                id: "setup_demo".into(),
                title: "Demo Preview".into(),
                subtitle: "Try the player with sample tracks before signing in.".into(),
                badge: Some("SAMPLE MUSIC".into()),
                action_id: "nav:now_playing".into(),
                primary_label: Some("Open Player".into()),
                secondary_action_id: None,
                secondary_label: None,
            },
            ListItemView {
                id: "setup_settings".into(),
                title: "App Settings".into(),
                subtitle: format!(
                    "Region: {} · Tap Config above only if you need manual settings.",
                    cfg.market_code()
                ),
                badge: Some(lyrics_saved_badge(state.lyrics_cache.entries.len())),
                action_id: "auth:clear_cache".into(),
                primary_label: Some("Clear Cache".into()),
                secondary_action_id: None,
                secondary_label: None,
            },
        ]
    };

    let banner = if !state.last_error.is_empty() {
        state.last_error.clone()
    } else if !state.status_message.is_empty() {
        state.status_message.clone()
    } else if signed_in {
        "Connected to Spotify.".into()
    } else {
        "Tap Sign in on Phone (QR) below to connect your Spotify account.".into()
    };

    let actions = if signed_in {
        vec![
            ActionBtnView {
                id: "auth:test".into(),
                label: "Refresh".into(),
                primary: true,
            },
            ActionBtnView {
                id: "auth:disconnect".into(),
                label: "Sign Out".into(),
                primary: false,
            },
            ActionBtnView {
                id: "auth:toggle_demo".into(),
                label: "Demo Preview".into(),
                primary: false,
            },
        ]
    } else {
        vec![
            ActionBtnView {
                id: "auth:phone_qr".into(),
                label: "Sign in on Phone (QR)".into(),
                primary: true,
            },
            ActionBtnView {
                id: "auth:test".into(),
                label: "Refresh".into(),
                primary: false,
            },
            ActionBtnView {
                id: if state.has_live_auth(cfg) { "auth:toggle_demo" } else { "nav:now_playing" }.into(),
                label: if state.has_live_auth(cfg) { "Switch to Live" } else { "Open Player" }.into(),
                primary: false,
            },
        ]
    };

    ScreenView {
        title: "Spotify Account".into(),
        subtitle: Some(mode_label.into()),
        search_bar: None,
        status_banner: Some(banner),
        qr_handoff: None,
        full_canvas: false,
        canvas: None,
        items,
        actions,
        page: 0,
        total_pages: 1,
    }
}
