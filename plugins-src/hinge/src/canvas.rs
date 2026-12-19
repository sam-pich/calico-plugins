//! Calm Editorial Monochrome E-Ink UI renderer for `calico.hinge` v0.1.0.
//!
//! Design language (1264x1680 Kindle Paperwhite 6, 300 PPI E-Ink):
//! - Editorial monochrome print folio meets Hinge ("Designed to be Deleted").
//! - Exact 16-level E-Ink grayscale palette (multiples of 17: 0, 34, 102, 119, 204, 221, 238, 255).
//! - `anim_frames: 0` EVERYWHERE — zero flicker, zero ghosting.
//! - Real remote Hinge profile photos rendered via `ScreenView.remote_assets` + `BlitAsset`
//!   with crisp silver-gelatin print framing and graceful vector fallbacks.
//! - Pure antialiased `tiny_skia` vector iconography (Heart, Rose, Star, Chat, Person,
//!   Verified check, Waveform, QR mark, Skip, Refresh, Undo) — zero crude ASCII glyphs.
//! - Strict geometry: every command inside [0..1264, 0..1680], every HitRegion >= 48x48
//!   with ZERO pairwise overlaps, total commands comfortably under 2048.
//! - Zero developer jargon in any rendered label, subtitle, or banner.

use crate::api::ApiConfig;
use crate::model::{
    format_height_cm, AuthFlowState, ChatMessage, DiscoverFilter, IncomingLike, LikeDraft,
    LikeTargetKind, MatchChannel, PhotoAsset, ProfileEditField, ProfileSubTab, PromptAnswer,
    PublicProfile, Screen, UserProfile, VideoOrVoicePrompt,
};
use crate::state::{AppState, CHAT_MESSAGES_PER_PAGE, MATCHES_PER_PAGE};
use serde::Serialize;
use std::collections::BTreeMap;

pub const CANVAS_W: u16 = 1264;
pub const CANVAS_H: u16 = 1680;

// Calico 16-level E-Ink Grayscale Palette (exact multiples of 17)
pub const INK: u8 = 0;
pub const DARK: u8 = 34;
pub const CHARCOAL: u8 = 68;
pub const MID: u8 = 102;
pub const MUTED: u8 = 119;
pub const SUBTLE: u8 = 153;
pub const LIGHT_RULE: u8 = 204;
pub const SOFT: u8 = 221;
pub const PARCHMENT: u8 = 238;
pub const PAPER: u8 = 255;

const MARGIN: i16 = 48;
const RIGHT_EDGE: i16 = 1216;
const CONTENT_W: u16 = 1168; // 1264 - 2*48
const MAX_REMOTE_ASSETS: usize = 24;
const MAX_PREFETCH_ASSETS: usize = 20;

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
    BlitAsset {
        asset: String,
        src_x: u16,
        src_y: u16,
        src_w: u16,
        src_h: u16,
        dst_x: i16,
        dst_y: i16,
        dst_w: u16,
        dst_h: u16,
        flip_x: bool,
        tile: bool,
        frame_stride_x: u16,
        frame_count: u8,
        scroll_x_per_frame: i16,
        bob_y_px: i8,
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub remote_assets: BTreeMap<String, String>,
}

// ---------------- Canvas Command Builder ----------------

struct Builder {
    cmds: Vec<CanvasCmd>,
    remote_assets: BTreeMap<String, String>,
}

impl Builder {
    fn new() -> Self {
        Self {
            cmds: Vec::with_capacity(240),
            remote_assets: BTreeMap::new(),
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

    fn blit_remote(&mut self, prefix: &str, url: &str, dst_x: i16, dst_y: i16, dst_w: u16, dst_h: u16) {
        let trimmed = url.trim();
        if trimmed.is_empty() {
            return;
        }
        let key = remote_asset_key(prefix, trimmed);
        if !self.remote_assets.contains_key(&key) && self.remote_assets.len() >= MAX_REMOTE_ASSETS {
            return;
        }
        self.remote_assets.insert(key.clone(), trimmed.to_string());
        self.cmds.push(CanvasCmd::BlitAsset {
            asset: key,
            src_x: 0,
            src_y: 0,
            src_w: 0,
            src_h: 0,
            dst_x,
            dst_y,
            dst_w,
            dst_h,
            flip_x: false,
            tile: false,
            frame_stride_x: 0,
            frame_count: 0,
            scroll_x_per_frame: 0,
            bob_y_px: 0,
        });
    }

    fn prefetch_remote(&mut self, urls: impl IntoIterator<Item = String>) {
        let mut slot = 0usize;
        for raw in urls {
            if slot >= MAX_PREFETCH_ASSETS {
                break;
            }
            let optimized = crate::api::optimize_hinge_photo_url(&raw);
            let trimmed = optimized.trim();
            if trimmed.is_empty() {
                continue;
            }
            if self.remote_assets.values().any(|existing| existing == trimmed) {
                continue;
            }
            if self.remote_assets.len() >= MAX_REMOTE_ASSETS {
                break;
            }
            let key = format!("__prefetch__{slot}");
            self.remote_assets.insert(key, trimmed.to_string());
            slot += 1;
        }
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

    /// Framed silver-gelatin monochrome remote photo with graceful parchment fallback.
    fn remote_photo(
        &mut self,
        key: &str,
        url: Option<&str>,
        x: i16,
        y: i16,
        size: u16,
        fallback_label: &str,
    ) {
        self.fill(x, y, size, size, PARCHMENT);
        let cx = x + (size as i16) / 2;
        let cy = y + (size as i16) / 2;
        let icon_sz = (size as i16 / 4).clamp(28, 84);
        vec_person(
            self,
            cx - icon_sz / 2,
            cy - icon_sz / 2 - if size >= 240 { 14 } else { 0 },
            icon_sz,
            LIGHT_RULE,
            false,
        );
        if size >= 240 && !fallback_label.is_empty() {
            self.text(
                x + 24,
                cy + icon_sz / 2 + 12,
                size.saturating_sub(48),
                26,
                fallback_label,
                "mono",
                14,
                MUTED,
                "center",
            );
        }
        if let Some(u) = url {
            let optimized = crate::api::optimize_hinge_photo_url(u);
            if !optimized.trim().is_empty() {
                self.blit_remote(key, &optimized, x, y, size, size);
            }
        }
        self.stroke(x - 2, y - 2, size + 4, size + 4, 2, INK);
    }

    /// Solid ink primary pill or flat parchment secondary button.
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
            x + 10,
            centered_y(y, h, size),
            w.saturating_sub(20),
            (size as u16) + 12,
            label,
            "sans",
            size,
            fg,
            "center",
        );
        self.hit(id, x, y, w, h, label);
    }

    /// Crisp quiet white outlined button.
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

    /// Crisp 2px ink-outlined secondary button (for high-contrast actions like Skip / Sign Out).
    #[allow(clippy::too_many_arguments)]
    fn ink_outline_btn(&mut self, id: &str, x: i16, y: i16, w: u16, h: u16, label: &str, size: u8) {
        self.fill(x, y, w, h, PAPER);
        self.stroke(x, y, w, h, 2, INK);
        self.text(
            x + 8,
            centered_y(y, h, size),
            w.saturating_sub(16),
            (size as u16) + 12,
            label,
            "sans",
            size,
            INK,
            "center",
        );
        self.hit(id, x, y, w, h, label);
    }

    /// Hairline-underlined segmented sub-tab.
    #[allow(clippy::too_many_arguments)]
    fn underline_tab(
        &mut self,
        id: &str,
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        label: &str,
        active: bool,
        size: u8,
    ) {
        self.text(
            x + 6,
            centered_y(y, h, size),
            w.saturating_sub(12),
            (size as u16) + 12,
            label,
            "sans",
            size,
            if active { INK } else { MUTED },
            "center",
        );
        if active {
            self.fill(x + 20, y + h as i16 - 4, w.saturating_sub(40), 4, INK);
        }
        self.hit(id, x, y, w, h, label);
    }

    /// Flat filter chip (solid ink active, crisp white + light rule inactive).
    #[allow(clippy::too_many_arguments)]
    fn chip(&mut self, id: &str, x: i16, y: i16, w: u16, h: u16, label: &str, active: bool) {
        if active {
            self.fill(x, y, w, h, INK);
        } else {
            self.fill(x, y, w, h, PAPER);
            self.stroke(x, y, w, h, 1, LIGHT_RULE);
        }
        self.text(
            x + 8,
            centered_y(y, h, 17),
            w.saturating_sub(16),
            28,
            label,
            "sans",
            17,
            if active { PAPER } else { DARK },
            "center",
        );
        self.hit(id, x, y, w, h, label);
    }

    /// Signature circular Hinge Heart button (>= 56x56).
    fn heart_circle_btn(&mut self, id: &str, x: i16, y: i16, w: u16, h: u16, label: &str) {
        let cx = x + (w as i16) / 2;
        let cy = y + (h as i16) / 2;
        let r = ((w.min(h)) / 2).saturating_sub(2);
        self.circle(cx, cy, r, PAPER, true, 1);
        self.circle(cx, cy, r, INK, false, 2);
        let icon_sz = ((w.min(h) as i16) * 52 / 100).max(24);
        vec_heart(self, cx - icon_sz / 2, cy - icon_sz / 2 + 1, icon_sz, INK, false);
        self.hit(id, x, y, w, h, label);
    }

    fn finish(self) -> (PluginCanvas, BTreeMap<String, String>) {
        let canvas = PluginCanvas {
            width: CANVAS_W,
            height: CANVAS_H,
            background: PAPER,
            anim_frames: 0,
            commands: self.cmds,
        };
        (canvas, self.remote_assets)
    }
}

// ---------------- Crisp Antialiased Vector Iconography ----------------

#[derive(Clone, Copy)]
enum TabIcon {
    Discover,
    Standouts,
    Likes,
    Matches,
    Profile,
}

fn draw_tab_icon(b: &mut Builder, icon: TabIcon, x: i16, y: i16, sz: i16, gray: u8, active: bool) {
    match icon {
        TabIcon::Discover => vec_discover(b, x, y, sz, gray, active),
        TabIcon::Standouts => vec_star(b, x, y, sz, gray, active),
        TabIcon::Likes => vec_heart(b, x, y, sz, gray, active),
        TabIcon::Matches => vec_chat(b, x, y, sz, gray, active),
        TabIcon::Profile => vec_person(b, x, y, sz, gray, active),
    }
}

fn vec_discover(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8, filled: bool) {
    let p = |v: i32| (v * i32::from(sz) / 24) as i16;
    // Stylized Hinge 'H' architectural folio mark
    let stroke_w = p(3).max(2) as u16;
    if filled {
        b.fill(x + p(4), y + p(3), stroke_w + 1, p(18).max(8) as u16, gray);
        b.fill(x + p(16), y + p(3), stroke_w + 1, p(18).max(8) as u16, gray);
        b.line(x + p(6), y + p(13), x + p(18), y + p(10), 3, gray);
    } else {
        b.line(x + p(6), y + p(4), x + p(6), y + p(20), 2, gray);
        b.line(x + p(18), y + p(4), x + p(18), y + p(20), 2, gray);
        b.line(x + p(6), y + p(13), x + p(18), y + p(10), 2, gray);
    }
    b.line(x + p(3), y + p(20), x + p(9), y + p(20), 2, gray);
    b.line(x + p(15), y + p(20), x + p(21), y + p(20), 2, gray);
}

fn vec_heart(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8, filled: bool) {
    let p = |vx: i32, vy: i32| -> [i16; 2] {
        [
            x + (vx * i32::from(sz) / 24) as i16,
            y + (vy * i32::from(sz) / 24) as i16,
        ]
    };
    let pts = vec![
        p(12, 21),
        p(4, 13),
        p(2, 8),
        p(5, 4),
        p(9, 4),
        p(12, 7),
        p(15, 4),
        p(19, 4),
        p(22, 8),
        p(20, 13),
        p(12, 21),
    ];
    b.poly(pts, gray, filled, 2);
}

fn vec_rose(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8, bg: u8) {
    let p = |v: i32| (v * i32::from(sz) / 24) as i16;
    let cx = x + p(12);
    let cy = y + p(8);
    // Botanical rosette bloom
    b.circle(cx, cy, p(6).max(4) as u16, gray, true, 1);
    b.circle(cx, cy, p(3).max(2) as u16, bg, false, 2);
    // Stem
    b.line(cx, y + p(14), cx, y + p(22), 2, gray);
    // Crisp botanical leaves
    b.poly(
        vec![
            [cx, y + p(18)],
            [x + p(6), y + p(15)],
            [x + p(8), y + p(19)],
        ],
        gray,
        true,
        1,
    );
    b.poly(
        vec![
            [cx, y + p(17)],
            [x + p(18), y + p(14)],
            [x + p(16), y + p(18)],
        ],
        gray,
        true,
        1,
    );
}

fn vec_star(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8, filled: bool) {
    let p = |vx: i32, vy: i32| -> [i16; 2] {
        [
            x + (vx * i32::from(sz) / 24) as i16,
            y + (vy * i32::from(sz) / 24) as i16,
        ]
    };
    // Crisp 4-point editorial sparkle star
    let pts = vec![
        p(12, 2),
        p(15, 9),
        p(22, 12),
        p(15, 15),
        p(12, 22),
        p(9, 15),
        p(2, 12),
        p(9, 9),
        p(12, 2),
    ];
    b.poly(pts, gray, filled, 2);
}

fn vec_chat(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8, filled: bool) {
    let p = |vx: i32, vy: i32| -> [i16; 2] {
        [
            x + (vx * i32::from(sz) / 24) as i16,
            y + (vy * i32::from(sz) / 24) as i16,
        ]
    };
    let pts = vec![
        p(3, 5),
        p(21, 5),
        p(21, 16),
        p(10, 16),
        p(5, 21),
        p(5, 16),
        p(3, 16),
        p(3, 5),
    ];
    b.poly(pts, gray, filled, 2);
}

fn vec_person(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8, filled: bool) {
    let p = |v: i32| (v * i32::from(sz) / 24) as i16;
    let cx = x + sz / 2;
    b.circle(cx, y + p(8), (sz * 4 / 24).max(3) as u16, gray, filled, 2);
    b.poly(
        vec![
            [x + p(4), y + p(21)],
            [x + p(6), y + p(15)],
            [x + p(18), y + p(15)],
            [x + p(20), y + p(21)],
            [x + p(4), y + p(21)],
        ],
        gray,
        filled,
        2,
    );
}

fn vec_close_x(b: &mut Builder, cx: i16, cy: i16, half: i16, gray: u8, thickness: u8) {
    b.line(cx - half, cy - half, cx + half, cy + half, thickness, gray);
    b.line(cx + half, cy - half, cx - half, cy + half, thickness, gray);
}

fn vec_refresh(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8) {
    let p = |v: i32| (v * i32::from(sz) / 24) as i16;
    b.line(x + p(5), y + p(8), x + p(16), y + p(8), 2, gray);
    b.poly(
        vec![
            [x + p(14), y + p(4)],
            [x + p(20), y + p(8)],
            [x + p(14), y + p(12)],
        ],
        gray,
        true,
        1,
    );
    b.line(x + p(19), y + p(16), x + p(8), y + p(16), 2, gray);
    b.poly(
        vec![
            [x + p(10), y + p(12)],
            [x + p(4), y + p(16)],
            [x + p(10), y + p(20)],
        ],
        gray,
        true,
        1,
    );
}

fn vec_undo(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8) {
    let p = |v: i32| (v * i32::from(sz) / 24) as i16;
    b.poly(
        vec![
            [x + p(9), y + p(4)],
            [x + p(3), y + p(9)],
            [x + p(9), y + p(14)],
        ],
        gray,
        true,
        1,
    );
    b.line(x + p(8), y + p(9), x + p(17), y + p(9), 2, gray);
    b.line(x + p(17), y + p(9), x + p(19), y + p(14), 2, gray);
    b.line(x + p(19), y + p(14), x + p(15), y + p(19), 2, gray);
    b.line(x + p(15), y + p(19), x + p(8), y + p(19), 2, gray);
}

fn vec_verified(b: &mut Builder, cx: i16, cy: i16, r: u16, fg: u8, check_color: u8) {
    b.circle(cx, cy, r, fg, true, 1);
    let ri = r as i16;
    b.line(
        cx - ri / 2,
        cy,
        cx - ri / 8,
        cy + ri / 2 - 1,
        2,
        check_color,
    );
    b.line(
        cx - ri / 8,
        cy + ri / 2 - 1,
        cx + ri / 2,
        cy - ri / 3,
        2,
        check_color,
    );
}

fn vec_minus(b: &mut Builder, cx: i16, cy: i16, half: i16, gray: u8) {
    b.line(cx - half, cy, cx + half, cy, 3, gray);
}

fn vec_plus(b: &mut Builder, cx: i16, cy: i16, half: i16, gray: u8) {
    b.line(cx - half, cy, cx + half, cy, 3, gray);
    b.line(cx, cy - half, cx, cy + half, 3, gray);
}

fn vec_qr_emblem(b: &mut Builder, x: i16, y: i16, sz: u16, gray: u8) {
    let s = sz as i16;
    let finder = (s * 34 / 100) as u16;
    let inner = (s * 14 / 100) as u16;
    let pad = (finder as i16 - inner as i16) / 2;

    // Three finder squares (top-left, top-right, bottom-left)
    let corners = [
        (x, y),
        (x + s - finder as i16, y),
        (x, y + s - finder as i16),
    ];
    for (fx, fy) in corners {
        b.stroke(fx, fy, finder, finder, 3, gray);
        b.fill(fx + pad, fy + pad, inner, inner, gray);
    }

    // Minimal geometric data modules in bottom-right quadrant
    let cell = (s / 8).max(8) as u16;
    let bx = x + s / 2 + 4;
    let by = y + s / 2 + 4;
    b.fill(bx, by, cell, cell, gray);
    b.fill(bx + (cell as i16) * 2, by, cell, cell, gray);
    b.fill(bx + (cell as i16), by + (cell as i16), cell, cell, gray);
    b.fill(bx, by + (cell as i16) * 2, cell, cell, gray);
    b.fill(bx + (cell as i16) * 2, by + (cell as i16) * 2, cell, cell, gray);
}

fn draw_waveform_bars(b: &mut Builder, x: i16, y: i16, w: u16, h: u16, seed_str: &str) {
    b.fill(x, y, w, h, PARCHMENT);
    let mid_y = y + (h as i16) / 2;
    b.line(x + 16, mid_y, x + w as i16 - 16, mid_y, 1, LIGHT_RULE);

    let mut hash: u64 = 0x517c_c1b7_2722_0a95;
    for byte in seed_str.bytes() {
        hash = hash.wrapping_mul(0x1000_0000_01b3) ^ u64::from(byte);
    }
    let bar_w: u16 = 10;
    let step: i16 = 22;
    let inner_x = x + 22;
    let count = ((w as i16 - 44) / step).max(1) as usize;
    let max_half = ((h as i16) / 2 - 10).max(8);

    for i in 0..count {
        let mix = hash
            .wrapping_add((i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15))
            .rotate_left(((i % 13) + 5) as u32);
        let pct = ((mix % 78) + 18) as i16; // 18..95%
        // Gentle envelope taper at ends
        let edge_dist = i.min(count.saturating_sub(1 + i)) as i16;
        let taper = if edge_dist < 3 { 65 + edge_dist * 12 } else { 100 };
        let half = ((max_half * pct / 100) * taper / 100).max(4);
        let bx = inner_x + (i as i16) * step;
        let gray = if half > max_half * 55 / 100 { INK } else { MID };
        b.fill(bx, mid_y - half, bar_w, (half * 2) as u16, gray);
    }
}

// ---------------- Entry Point ----------------

pub fn render_view(state: &AppState, cfg: &ApiConfig, now_ms: i64) -> ScreenView {
    // 1. Native Calico Phone QR Handoff Card (`full_canvas: false`)
    if state.qr_handoff_open {
        let banner = if !state.last_error.is_empty() {
            state.last_error.clone()
        } else if !state.status_message.is_empty() {
            state.status_message.clone()
        } else {
            "Point your phone camera at the code below to connect your Hinge account.".into()
        };
        return ScreenView {
            title: "Sign in to Hinge".into(),
            subtitle: Some("Phone Sign-In".into()),
            search_bar: None,
            status_banner: Some(banner),
            qr_handoff: Some(QrHandoffView {
                title: "Sign in to Hinge".into(),
                caption: "Scan with your phone camera to connect your Hinge account.".into(),
                url: "calico://hinge-signin".into(),
                dismiss_action: "auth:dismiss_qr".into(),
            }),
            full_canvas: false,
            canvas: None,
            items: Vec::new(),
            actions: vec![ActionBtnView {
                id: "auth:dismiss_qr".into(),
                label: "Back to Sign-In".into(),
                primary: false,
            }],
            page: 0,
            total_pages: 1,
            remote_assets: BTreeMap::new(),
        };
    }

    let search_bar = state
        .active_search_bar()
        .map(|(placeholder, query, submit_action)| SearchBarView {
            placeholder,
            query,
            submit_action,
        });

    let mut b = Builder::new();

    // 2. Signed-out / Sign-In Screen (no bottom 5-tab dock)
    if !state.is_signed_in() || state.screen == Screen::SignIn {
        draw_sign_in_screen(&mut b, state, cfg);
        let (canvas, remote_assets) = b.finish();
        return ScreenView {
            title: "Hinge".into(),
            subtitle: Some("Sign In".into()),
            search_bar,
            status_banner: None,
            qr_handoff: None,
            full_canvas: true,
            canvas: Some(canvas),
            items: Vec::new(),
            actions: Vec::new(),
            page: 0,
            total_pages: 1,
            remote_assets,
        };
    }

    // 3. Authenticated Full-Canvas Editorial Screens
    draw_top_chrome(&mut b, state, cfg);
    draw_status_strip(&mut b, state);

    if let Some(draft) = &state.like_composer {
        draw_like_composer(&mut b, state, draft);
    } else if let Some(field) = state.editing_field {
        draw_profile_edit_modal(&mut b, state, field);
    } else {
        match &state.screen {
            Screen::SignIn => draw_sign_in_screen(&mut b, state, cfg),
            Screen::Discover => draw_discover(&mut b, state),
            Screen::Standouts => draw_standouts(&mut b, state),
            Screen::LikesYou => draw_likes_you(&mut b, state),
            Screen::Matches => draw_matches(&mut b, state, now_ms),
            Screen::Chat(_) => draw_chat(&mut b, state, now_ms),
            Screen::Profile => draw_profile(&mut b, state, cfg),
        }
    }

    draw_bottom_tabs(&mut b, state);

    let (canvas, remote_assets) = b.finish();
    let sub = if cfg.is_custom_server() {
        "Connected · Custom Server"
    } else {
        "Connected to Hinge"
    };

    let (view_page, view_total_pages) =
        if state.like_composer.is_some() || state.editing_field.is_some() {
            (0, 1)
        } else {
            match &state.screen {
                Screen::Discover => {
                    if let Some(prof) = state.current_discover_profile() {
                        let total = prof.total_pages().max(1);
                        (state.card_page.min(total - 1), total)
                    } else {
                        (0, 1)
                    }
                }
                Screen::Standouts => {
                    if state.standout_detail_open {
                        if let Some(prof) = state.current_standout_profile() {
                            let total = prof.total_pages().max(1);
                            (state.standout_card_page.min(total - 1), total)
                        } else {
                            (0, 1)
                        }
                    } else {
                        let total = state.standouts.len().max(1);
                        let pg = if state.standouts.is_empty() {
                            0
                        } else {
                            state.standout_idx.min(total - 1)
                        };
                        (pg, total)
                    }
                }
                Screen::LikesYou => {
                    if state.likes_detail_open {
                        if let Some(prof) = state
                            .current_incoming_like()
                            .and_then(|l| l.profile.as_ref())
                        {
                            let total = prof.total_pages().max(1);
                            (state.likes_card_page.min(total - 1), total)
                        } else {
                            (0, 1)
                        }
                    } else {
                        let total = state.incoming_likes.len().max(1);
                        let pg = if state.incoming_likes.is_empty() {
                            0
                        } else {
                            state.likes_idx.min(total - 1)
                        };
                        (pg, total)
                    }
                }
                Screen::Matches => {
                    let total = state.matches_total_pages();
                    (state.matches_page.min(total.saturating_sub(1)), total)
                }
                Screen::Chat(_) => {
                    let total = state.chat_total_pages();
                    (state.chat_page.min(total.saturating_sub(1)), total)
                }
                _ => (0, 1),
            }
        };

    ScreenView {
        title: "Hinge".into(),
        subtitle: Some(sub.into()),
        search_bar,
        status_banner: None,
        qr_handoff: None,
        full_canvas: true,
        canvas: Some(canvas),
        items: Vec::new(),
        actions: Vec::new(),
        page: view_page,
        total_pages: view_total_pages,
        remote_assets,
    }
}

// ---------------- Sign-In Screen (Real Hinge, Zero Fake Cast) ----------------

fn draw_sign_in_screen(b: &mut Builder, state: &AppState, cfg: &ApiConfig) {
    // Minimal serene top chrome
    b.fill(0, 0, CANVAS_W, 112, PAPER);
    b.quiet_btn("__close_plugin__", MARGIN, 24, 144, 64, "← Apps", 19);
    if cfg.is_custom_server() {
        b.text(
            360,
            centered_y(24, 64, 14),
            544,
            24,
            "CUSTOM SERVER CONFIGURED",
            "mono",
            14,
            MUTED,
            "center",
        );
    }
    b.quiet_btn("__quick_settings__", 1112, 24, 104, 64, "Light", 17);
    b.line(MARGIN, 110, RIGHT_EDGE, 110, 1, LIGHT_RULE);

    // Optional inline status / error notice (y = 122..170)
    if !state.last_error.is_empty() || !state.status_message.is_empty() {
        let is_err = !state.last_error.is_empty();
        let msg = if is_err {
            state.last_error.as_str()
        } else {
            state.status_message.as_str()
        };
        b.fill(MARGIN, 122, 1100, 48, PARCHMENT);
        if is_err {
            b.fill(MARGIN, 122, 5, 48, INK);
        }
        b.text(
            MARGIN + 20,
            centered_y(122, 48, 16),
            1064,
            28,
            msg,
            "sans",
            16,
            if is_err { INK } else { DARK },
            "left",
        );
        b.fill(1160, 122, 56, 48, PAPER);
        b.stroke(1160, 122, 56, 48, 1, LIGHT_RULE);
        vec_close_x(b, 1188, 146, 8, DARK, 2);
        b.hit("banner:dismiss", 1160, 122, 56, 48, "Dismiss notice");
    }

    // Editorial Hinge Crest & Wordmark (y = 200..520)
    b.circle(632, 266, 52, INK, false, 2);
    b.circle(632, 266, 44, LIGHT_RULE, false, 1);
    b.text(584, 232, 96, 68, "H", "display", 52, INK, "center");
    vec_star(b, 536, 254, 22, LIGHT_RULE, true);
    vec_star(b, 706, 254, 22, LIGHT_RULE, true);

    b.text(120, 336, 1024, 78, "Hinge", "display", 64, INK, "center");
    b.text(
        120,
        424,
        1024,
        42,
        "Designed to be Deleted",
        "serif",
        28,
        DARK,
        "center",
    );
    b.text(
        160,
        474,
        944,
        30,
        "Connect your real Hinge account for calm, distraction-free reading on E-Ink.",
        "sans",
        19,
        MUTED,
        "center",
    );
    b.line(544, 526, 720, 526, 2, INK);

    // Card 1: Phone QR Sign-In (Primary Recommended) (y = 564..856)
    b.fill(96, 564, 1072, 292, PARCHMENT);
    b.fill(96, 564, 6, 292, INK);
    b.stroke(96, 564, 1072, 292, 1, LIGHT_RULE);

    b.fill(138, 636, 148, 148, PAPER);
    b.stroke(138, 636, 148, 148, 1, LIGHT_RULE);
    vec_qr_emblem(b, 154, 652, 116, INK);

    b.text(
        320,
        598,
        800,
        24,
        "RECOMMENDED  ·  FASTEST SETUP",
        "mono",
        14,
        MUTED,
        "left",
    );
    b.text(
        320,
        630,
        800,
        46,
        "Sign in on Your Phone",
        "display",
        34,
        INK,
        "left",
    );
    b.text_wrap(
        320,
        682,
        800,
        56,
        "Scan a QR code with your phone camera to enter your phone number, text code, or existing session without typing on Kindle.",
        "sans",
        18,
        DARK,
        "left",
        2,
    );
    b.pill_btn(
        "auth:open_qr",
        320,
        756,
        480,
        76,
        "Sign in on Phone (QR)",
        true,
        20,
    );

    // Divider: OR SIGN IN ON KINDLE (y = 890..922)
    b.hairline(96, 906, 506);
    b.text(
        516,
        894,
        232,
        24,
        "OR SIGN IN ON KINDLE",
        "mono",
        14,
        MUTED,
        "center",
    );
    b.hairline(758, 906, 1168);

    // Card 2: Direct On-Kindle Phone / SMS / Email Verification Flow (y = 948..1504)
    b.fill(96, 948, 1072, 556, PAPER);
    b.stroke(96, 948, 1072, 556, 2, INK);

    let step_idx = match &state.auth_flow {
        AuthFlowState::SignedOutPhone => 0,
        AuthFlowState::AwaitingSmsOtp => 1,
        AuthFlowState::AwaitingEmail2Fa { .. } => 2,
        AuthFlowState::SignedIn => 2,
    };
    let steps = ["1. Phone Number", "2. Text Code", "3. Email Check"];
    for (i, label) in steps.iter().enumerate() {
        let sx = 144 + (i as i16) * 330;
        b.text(
            sx,
            980,
            310,
            26,
            *label,
            "mono",
            15,
            if i == step_idx { INK } else { MUTED },
            "left",
        );
        if i == step_idx {
            b.fill(sx, 1012, 168, 3, INK);
        }
    }
    b.hairline(144, 1026, 1120);

    match &state.auth_flow {
        AuthFlowState::SignedOutPhone | AuthFlowState::SignedIn => {
            b.text(
                144,
                1052,
                976,
                42,
                "Sign in with Phone Number",
                "display",
                31,
                INK,
                "left",
            );
            b.text(
                144,
                1100,
                976,
                28,
                "Include your country code (for example +1 555 010 1234).",
                "sans",
                18,
                MUTED,
                "left",
            );

            // Phone number input field
            b.fill(144, 1152, 976, 92, PAPER);
            b.stroke(144, 1152, 976, 92, 2, INK);
            let has_phone = !state.phone_draft.trim().is_empty();
            if has_phone {
                b.text(
                    174,
                    centered_y(1152, 92, 26),
                    780,
                    38,
                    &state.phone_draft,
                    "mono",
                    26,
                    INK,
                    "left",
                );
            } else {
                b.text(
                    174,
                    centered_y(1152, 92, 21),
                    780,
                    32,
                    "Tap here to enter your phone number...",
                    "sans",
                    21,
                    MUTED,
                    "left",
                );
            }
            b.text(
                974,
                centered_y(1152, 92, 16),
                122,
                26,
                "Edit ›",
                "mono",
                16,
                DARK,
                "right",
            );
            b.hit(
                "__search__:auth_phone",
                144,
                1152,
                976,
                92,
                "Enter phone number",
            );

            b.pill_btn(
                "auth:send_sms",
                144,
                1274,
                440,
                84,
                "Send Verification Code",
                has_phone,
                20,
            );
            b.text_wrap(
                144,
                1390,
                976,
                72,
                "Hinge will text a 6-digit code to this number. Your session stays stored privately on this Kindle.",
                "sans",
                17,
                MUTED,
                "left",
                2,
            );
        }
        AuthFlowState::AwaitingSmsOtp => {
            let shown_phone = if !state.phone_draft.trim().is_empty() {
                state.phone_draft.trim()
            } else if !state.session.phone_number.trim().is_empty() {
                state.session.phone_number.trim()
            } else {
                "your phone"
            };
            b.text(
                144,
                1052,
                976,
                42,
                "Enter 6-Digit Text Code",
                "display",
                31,
                INK,
                "left",
            );
            b.text(
                144,
                1100,
                976,
                28,
                format!("Enter the verification code Hinge sent to {shown_phone}."),
                "sans",
                18,
                MUTED,
                "left",
            );

            b.fill(144, 1152, 976, 92, PAPER);
            b.stroke(144, 1152, 976, 92, 2, INK);
            let has_otp = !state.otp_draft.trim().is_empty();
            if has_otp {
                b.text(
                    174,
                    centered_y(1152, 92, 28),
                    780,
                    40,
                    &state.otp_draft,
                    "mono",
                    28,
                    INK,
                    "left",
                );
            } else {
                b.text(
                    174,
                    centered_y(1152, 92, 21),
                    780,
                    32,
                    "Tap here to enter your 6-digit text code...",
                    "sans",
                    21,
                    MUTED,
                    "left",
                );
            }
            b.text(
                974,
                centered_y(1152, 92, 16),
                122,
                26,
                "Type ›",
                "mono",
                16,
                DARK,
                "right",
            );
            b.hit("__search__:auth_otp", 144, 1152, 976, 92, "Enter text code");

            b.pill_btn(
                "auth:verify_otp",
                144,
                1274,
                420,
                84,
                "Verify & Sign In",
                has_otp,
                20,
            );
            b.quiet_btn("auth:resend_sms", 588, 1274, 254, 84, "Resend Code", 18);
            b.quiet_btn("auth:back_phone", 866, 1274, 254, 84, "Change Number", 18);

            b.text_wrap(
                144,
                1390,
                976,
                72,
                "If Hinge asks to verify this new device by email, you will be prompted on the next step automatically.",
                "sans",
                17,
                MUTED,
                "left",
                2,
            );
        }
        AuthFlowState::AwaitingEmail2Fa { email, .. } => {
            let masked_email = if email.trim().is_empty() {
                "your account email"
            } else {
                email.trim()
            };
            b.text(
                144,
                1052,
                976,
                42,
                "Confirm Email Verification",
                "display",
                31,
                INK,
                "left",
            );
            b.text(
                144,
                1100,
                976,
                28,
                format!("Hinge sent a device confirmation code to {masked_email}."),
                "sans",
                18,
                MUTED,
                "left",
            );

            b.fill(144, 1152, 976, 92, PAPER);
            b.stroke(144, 1152, 976, 92, 2, INK);
            let has_code = !state.email_code_draft.trim().is_empty();
            if has_code {
                b.text(
                    174,
                    centered_y(1152, 92, 28),
                    780,
                    40,
                    &state.email_code_draft,
                    "mono",
                    28,
                    INK,
                    "left",
                );
            } else {
                b.text(
                    174,
                    centered_y(1152, 92, 21),
                    780,
                    32,
                    "Tap here to enter the code from your email...",
                    "sans",
                    21,
                    MUTED,
                    "left",
                );
            }
            b.text(
                974,
                centered_y(1152, 92, 16),
                122,
                26,
                "Type ›",
                "mono",
                16,
                DARK,
                "right",
            );
            b.hit(
                "__search__:auth_email",
                144,
                1152,
                976,
                92,
                "Enter email verification code",
            );

            b.pill_btn(
                "auth:verify_email",
                144,
                1274,
                460,
                84,
                "Complete Sign-In",
                has_code,
                20,
            );
            b.quiet_btn("auth:back_phone", 628, 1274, 260, 84, "Start Over", 18);

            b.text_wrap(
                144,
                1390,
                976,
                72,
                "Checking your email once confirms this Kindle as a trusted device for your Hinge account.",
                "sans",
                17,
                MUTED,
                "left",
                2,
            );
        }
    }

    // Subtle footer whisper
    b.text(
        MARGIN,
        1556,
        CONTENT_W,
        28,
        "Need advanced server settings? Open Config from the Calico Apps screen.",
        "sans",
        16,
        MUTED,
        "center",
    );
}

// ---------------- Authenticated Editorial Chrome ----------------

fn draw_top_chrome(b: &mut Builder, state: &AppState, cfg: &ApiConfig) {
    b.fill(0, 0, CANVAS_W, 112, PAPER);

    // Left: ← Apps
    b.quiet_btn("__close_plugin__", MARGIN, 24, 144, 64, "← Apps", 19);

    // Center: Hinge Serif wordmark + understated connection whisper
    b.text(360, 14, 544, 48, "Hinge", "display", 38, INK, "center");
    let mode_sub = if cfg.is_custom_server() {
        "CUSTOM SERVER"
    } else if state.user_profile.as_ref().is_some_and(|u| u.paused) {
        "ACCOUNT PAUSED"
    } else {
        "CONNECTED TO HINGE"
    };
    b.text(360, 68, 544, 22, mode_sub, "mono", 13, MUTED, "center");

    // Right contextual Refresh button
    let refresh_action = match state.screen {
        Screen::Discover => "discover:refresh",
        Screen::Standouts => "standouts:refresh",
        Screen::LikesYou => "likes:refresh",
        Screen::Matches => "matches:refresh",
        Screen::Chat(_) => "chat:refresh",
        Screen::Profile => "profile:refresh",
        Screen::SignIn => "discover:refresh",
    };
    b.fill(956, 24, 144, 64, PAPER);
    b.stroke(956, 24, 144, 64, 1, LIGHT_RULE);
    vec_refresh(b, 974, 44, 24, DARK);
    b.text(
        1006,
        centered_y(24, 64, 17),
        84,
        28,
        "Refresh",
        "sans",
        17,
        DARK,
        "left",
    );
    b.hit(refresh_action, 956, 24, 144, 64, "Refresh");

    // Light / Quick Settings
    b.quiet_btn("__quick_settings__", 1112, 24, 104, 64, "Light", 17);

    // Crisp bottom ink rule
    b.line(MARGIN, 110, RIGHT_EDGE, 110, 2, INK);
}

fn draw_status_strip(b: &mut Builder, state: &AppState) {
    if !state.last_error.is_empty() {
        b.fill(MARGIN, 116, 1100, 48, PARCHMENT);
        b.fill(MARGIN, 116, 5, 48, INK);
        b.text(
            MARGIN + 20,
            centered_y(116, 48, 16),
            1064,
            28,
            &state.last_error,
            "sans",
            16,
            INK,
            "left",
        );
        b.fill(1160, 116, 56, 48, PAPER);
        b.stroke(1160, 116, 56, 48, 1, LIGHT_RULE);
        vec_close_x(b, 1188, 140, 8, DARK, 2);
        b.hit("banner:dismiss", 1160, 116, 56, 48, "Dismiss error");
    } else if !state.status_message.is_empty() {
        b.text(
            MARGIN,
            centered_y(116, 48, 16),
            1096,
            28,
            &state.status_message,
            "sans",
            16,
            MUTED,
            "left",
        );
        b.fill(1160, 116, 56, 48, PAPER);
        b.stroke(1160, 116, 56, 48, 1, LIGHT_RULE);
        vec_close_x(b, 1188, 140, 8, MUTED, 2);
        b.hit("banner:dismiss", 1160, 116, 56, 48, "Dismiss notice");
    }
}

fn draw_bottom_tabs(b: &mut Builder, state: &AppState) {
    b.line(MARGIN, 1548, RIGHT_EDGE, 1548, 1, INK);

    let likes_count = state.incoming_likes.len();
    let your_turn = state.your_turn_count();
    let paused = state.user_profile.as_ref().is_some_and(|u| u.paused);

    let active_tab = match state.screen {
        Screen::Discover | Screen::SignIn => 0,
        Screen::Standouts => 1,
        Screen::LikesYou => 2,
        Screen::Matches | Screen::Chat(_) => 3,
        Screen::Profile => 4,
    };

    let tabs = [
        ("tab:discover", "Discover", TabIcon::Discover, 0usize, false),
        ("tab:standouts", "Standouts", TabIcon::Standouts, 0usize, false),
        ("tab:likes", "Likes You", TabIcon::Likes, likes_count, false),
        ("tab:matches", "Matches", TabIcon::Matches, your_turn, false),
        ("tab:profile", "Profile", TabIcon::Profile, 0usize, paused),
    ];

    let tab_w: i16 = 230;
    let step: i16 = 234; // 4px gap -> 50..1216
    let y: i16 = 1550;
    let h: u16 = 116;

    for (i, (id, label, icon, badge_count, show_dot)) in tabs.iter().enumerate() {
        let x = 50 + (i as i16) * step;
        let is_active = i == active_tab;
        if is_active {
            b.fill(x, y, tab_w as u16, h, PARCHMENT);
            b.fill(x + 24, y, (tab_w - 48) as u16, 4, INK);
        }
        let icon_fg = if is_active { INK } else { MID };
        let txt_fg = if is_active { INK } else { MUTED };
        let ix = x + (tab_w - 34) / 2;
        draw_tab_icon(b, *icon, ix, y + 22, 34, icon_fg, is_active);

        if *badge_count > 0 {
            let badge_txt = if *badge_count > 99 {
                "99+".to_string()
            } else {
                badge_count.to_string()
            };
            let bw: u16 = if badge_txt.len() >= 3 { 42 } else { 30 };
            let bx = ix + 26;
            let by = y + 14;
            b.fill(bx, by, bw, 24, INK);
            b.text(
                bx + 2,
                centered_y(by, 24, 13),
                bw.saturating_sub(4),
                20,
                badge_txt,
                "mono",
                13,
                PAPER,
                "center",
            );
        } else if *show_dot {
            b.circle(ix + 34, y + 26, 5, INK, true, 1);
        }

        b.text(
            x + 6,
            y + 68,
            (tab_w - 12) as u16,
            28,
            *label,
            "sans",
            17,
            txt_fg,
            "center",
        );
        b.hit(*id, x, y, tab_w as u16, h, *label);
    }
}

// ---------------- Screen 1: Discover ----------------

fn draw_discover(b: &mut Builder, state: &AppState) {
    // Filter Chips & Limits Bar (y = 174..232)
    b.chip(
        "discover:filter:all",
        MARGIN,
        176,
        112,
        48,
        DiscoverFilter::All.label(),
        state.discover_filter == DiscoverFilter::All,
    );
    b.chip(
        "discover:filter:new_here",
        172,
        176,
        160,
        48,
        DiscoverFilter::NewHere.label(),
        state.discover_filter == DiscoverFilter::NewHere,
    );
    b.chip(
        "discover:filter:active_today",
        344,
        176,
        192,
        48,
        DiscoverFilter::ActiveToday.label(),
        state.discover_filter == DiscoverFilter::ActiveToday,
    );

    // Subtle daily likes & roses readout
    let likes_left = state.like_limit.likes.max(0);
    let roses_left = state.like_limit.superlikes.max(0);
    b.fill(668, 176, 304, 48, PARCHMENT);
    vec_heart(b, 686, 189, 22, INK, true);
    b.text(
        716,
        centered_y(176, 48, 15),
        104,
        24,
        plural_i32(likes_left, "Like", "Likes"),
        "mono",
        15,
        INK,
        "left",
    );
    vec_rose(b, 826, 188, 24, INK, PARCHMENT);
    b.text(
        856,
        centered_y(176, 48, 15),
        104,
        24,
        plural_i32(roses_left, "Rose", "Roses"),
        "mono",
        15,
        INK,
        "left",
    );

    // Repeat Skipped button
    b.fill(988, 176, 228, 48, PAPER);
    b.stroke(988, 176, 228, 48, 1, LIGHT_RULE);
    vec_undo(b, 1004, 188, 22, DARK);
    b.text(
        1034,
        centered_y(176, 48, 16),
        172,
        26,
        "Repeat Skipped",
        "sans",
        16,
        DARK,
        "left",
    );
    b.hit("discover:repeat_skipped", 988, 176, 228, 48, "Repeat skipped");

    b.hairline(MARGIN, 236, RIGHT_EDGE);

    let Some(p) = state.current_discover_profile() else {
        draw_discover_empty(b, state);
        return;
    };

    let total_pages = p.total_pages().max(1);
    let page = state.card_page.min(total_pages - 1);
    let counter_label = format!(
        "PROFILE {} OF {}",
        state
            .discover_idx
            .min(state.discover_profiles.len().saturating_sub(1))
            + 1,
        state.discover_profiles.len().max(1)
    );
    draw_profile_folio_body(
        b,
        p,
        page,
        total_pages,
        roses_left,
        0,
        972,
        406,
        &counter_label,
        "discover:page",
        "remote:disc",
        Some("discover:like:photo"),
        Some("discover:like:prompt"),
        "Tap heart to like this prompt & write a comment",
    );

    // Discover Action Dock (y = 1404..1524, strictly above y=1548)
    b.hairline(MARGIN, 1396, RIGHT_EDGE);
    let dock_y: i16 = 1416;
    let dock_h: u16 = 96;

    // Skip (✕)
    b.fill(MARGIN, dock_y, 196, dock_h, PAPER);
    b.stroke(MARGIN, dock_y, 196, dock_h, 2, INK);
    vec_close_x(b, MARGIN + 48, dock_y + 48, 12, INK, 3);
    b.text(
        MARGIN + 76,
        centered_y(dock_y, dock_h, 20),
        104,
        30,
        "Skip",
        "sans",
        20,
        INK,
        "left",
    );
    b.hit("discover:skip", MARGIN, dock_y, 196, dock_h, "Skip profile");

    // Rose
    b.fill(260, dock_y, 260, dock_h, INK);
    vec_rose(b, 286, dock_y + 32, 32, PAPER, INK);
    b.text(
        328,
        centered_y(dock_y, dock_h, 20),
        178,
        30,
        format!("Rose ({roses_left})"),
        "sans",
        20,
        PAPER,
        "left",
    );
    b.hit("discover:rose", 260, dock_y, 260, dock_h, "Send Rose");

    // Prev Page
    if page > 0 {
        b.quiet_btn("discover:page:prev", 548, dock_y, 212, dock_h, "← Prev Page", 19);
    } else {
        b.fill(548, dock_y, 212, dock_h, PARCHMENT);
        b.text(
            558,
            centered_y(dock_y, dock_h, 19),
            192,
            30,
            "← Prev Page",
            "sans",
            19,
            SUBTLE,
            "center",
        );
    }

    // Next Page / Back to Page 1 / Like Photo (every button works honestly)
    if page + 1 < total_pages {
        let next_lbl = format!("Next Page ({}/{}) →", page + 2, total_pages);
        b.pill_btn("discover:page:next", 776, dock_y, 440, dock_h, &next_lbl, true, 20);
    } else if total_pages > 1 {
        b.pill_btn("discover:page:0", 776, dock_y, 440, dock_h, "← Back to Page 1", true, 20);
    } else if !p.photos.is_empty() {
        b.pill_btn("discover:like:photo:0", 776, dock_y, 440, dock_h, "Like Photo", true, 20);
    } else if !p.answers.is_empty() {
        b.pill_btn("discover:like:prompt:0", 776, dock_y, 440, dock_h, "Like Prompt", true, 20);
    } else {
        b.pill_btn("discover:refresh", 776, dock_y, 440, dock_h, "Refresh Feed", true, 20);
    }

    let disc_idx = state
        .discover_idx
        .min(state.discover_profiles.len().saturating_sub(1));
    let mut prefetch_urls = Vec::with_capacity(MAX_PREFETCH_ASSETS);
    push_remaining_profile_photos(&mut prefetch_urls, p, page);
    for offset in 1..=6 {
        if let Some(next_prof) = state.discover_profiles.get(disc_idx + offset) {
            if let Some(url) = next_prof.primary_photo_url() {
                prefetch_urls.push(url.to_string());
            }
        }
    }
    for offset in 1..=4 {
        if let Some(next_prof) = state.discover_profiles.get(disc_idx + offset) {
            push_nth_photo(&mut prefetch_urls, next_prof, 1);
        }
    }
    b.prefetch_remote(prefetch_urls);
}

fn draw_discover_empty(b: &mut Builder, state: &AppState) {
    b.fill(96, 390, 1072, 480, PARCHMENT);
    b.fill(96, 390, 6, 480, INK);
    b.stroke(96, 390, 1072, 480, 1, LIGHT_RULE);

    vec_discover(b, 602, 448, 60, MID, false);
    let heading = if state.discover_filter == DiscoverFilter::All {
        "You've Reached the End of Your Feed"
    } else {
        "No Profiles Match This Filter"
    };
    b.text(144, 536, 976, 48, heading, "display", 34, INK, "center");
    b.text_wrap(
        180,
        600,
        904,
        74,
        "Refresh to ask Hinge for new recommendations, broaden your filter above, or revisit people you previously skipped.",
        "serif",
        22,
        DARK,
        "center",
        2,
    );
    b.pill_btn("discover:filter:all", 224, 728, 396, 82, "Show All Recommendations", true, 19);
    b.ink_outline_btn("discover:repeat_skipped", 644, 728, 396, 82, "Repeat Skipped Profiles", 19);
}

#[allow(clippy::too_many_arguments)]
fn draw_profile_folio_body(
    b: &mut Builder,
    p: &PublicProfile,
    page: usize,
    total_pages: usize,
    roses_left: i32,
    top_offset: i16,
    bottom_y: i16,
    bottom_h: u16,
    counter_label: &str,
    page_action_prefix: &str,
    photo_key_prefix: &str,
    photo_like_prefix: Option<&str>,
    prompt_like_prefix: Option<&str>,
    prompt_hint: &str,
) {
    // Profile Identity Header (y = 246+top_offset .. 338+top_offset)
    let hdr_y = 246 + top_offset;
    let title = if p.age > 0 {
        format!("{}, {}", p.display_name(), p.age)
    } else {
        p.display_name().to_string()
    };
    b.text(MARGIN, hdr_y, 780, 54, title, "display", 42, INK, "left");

    let mut sub_x = MARGIN;
    if p.selfie_verified {
        vec_verified(b, MARGIN + 11, hdr_y + 70, 11, INK, PAPER);
        sub_x = MARGIN + 30;
    }
    let mut sub_parts: Vec<&str> = Vec::new();
    if p.selfie_verified {
        sub_parts.push("Verified");
    }
    if !p.location.trim().is_empty() {
        sub_parts.push(p.location.trim());
    }
    if !p.dating_intention.trim().is_empty() && sub_parts.len() < 2 {
        sub_parts.push(p.dating_intention.trim());
    }
    let sub_line = if sub_parts.is_empty() {
        "Hinge Member".to_string()
    } else {
        sub_parts.join("  ·  ")
    };
    b.text(
        sub_x,
        hdr_y + 58,
        (828 - sub_x).max(200) as u16,
        28,
        sub_line,
        "sans",
        19,
        MID,
        "left",
    );

    // Right Profile Counter + Section Page Pills (1..N)
    b.text(852, hdr_y + 2, 364, 22, counter_label, "mono", 14, MUTED, "right");

    let pill_w: i16 = 52;
    let pill_gap: i16 = 8;
    let pills_y = hdr_y + 32;
    let total_pills_w =
        (total_pages as i16) * pill_w + ((total_pages.saturating_sub(1)) as i16) * pill_gap;
    let pills_x0 = RIGHT_EDGE - total_pills_w;
    for i in 0..total_pages {
        let px = pills_x0 + (i as i16) * (pill_w + pill_gap);
        let active = i == page;
        if active {
            b.fill(px, pills_y, pill_w as u16, 52, INK);
        } else {
            b.fill(px, pills_y, pill_w as u16, 52, PAPER);
            b.stroke(px, pills_y, pill_w as u16, 52, 1, LIGHT_RULE);
        }
        b.text(
            px + 4,
            centered_y(pills_y, 52, 18),
            (pill_w - 8) as u16,
            28,
            format!("{}", i + 1),
            "mono",
            18,
            if active { PAPER } else { DARK },
            "center",
        );
        b.hit(
            format!("{page_action_prefix}:{i}"),
            px,
            pills_y,
            pill_w as u16,
            52,
            format!("Page {}", i + 1),
        );
    }

    b.hairline(MARGIN, hdr_y + 98, RIGHT_EDGE);

    // Main Top Content Band
    if let Some(photo) = p.photos.get(page) {
        let photo_like_id = photo_like_prefix.map(|prefix| format!("{prefix}:{page}"));
        draw_discover_photo_and_side(
            b,
            p,
            photo,
            page,
            364 + top_offset,
            photo_key_prefix,
            photo_like_id.as_deref(),
        );
    } else {
        draw_discover_vitals_wide(b, p, page, 366 + top_offset);
    }

    // Main Bottom Content Band
    if let Some(ans) = p.answers.get(page) {
        let prompt_like_id = prompt_like_prefix.map(|prefix| format!("{prefix}:{page}"));
        draw_prompt_card(
            b,
            bottom_y,
            bottom_h,
            ans,
            page,
            prompt_like_id.as_deref(),
            prompt_hint,
        );
    } else if let Some(extra) = p.extras.get(page.saturating_sub(p.answers.len())) {
        draw_extra_prompt_card(b, bottom_y, bottom_h, extra);
    } else {
        draw_discover_rose_callout(b, p, roses_left, bottom_y, bottom_h);
    }
}

fn draw_discover_photo_and_side(
    b: &mut Builder,
    p: &PublicProfile,
    photo: &PhotoAsset,
    page: usize,
    top_y: i16,
    key_prefix: &str,
    photo_like_action_id: Option<&str>,
) {
    let key = format!("{key_prefix}_{page}");
    b.remote_photo(&key, Some(&photo.url), 50, top_y, 520, "Loading Hinge photo...");

    // Caption + optional Heart button directly below 520x520 photo
    let caption = if !photo.prompt_text.trim().is_empty() {
        photo.prompt_text.trim().to_string()
    } else if !photo.caption.trim().is_empty() {
        photo.caption.trim().to_string()
    } else if !photo.location.trim().is_empty() {
        photo.location.trim().to_string()
    } else {
        format!("Photo {} of {}", page + 1, p.photos.len().max(1))
    };
    if let Some(like_id) = photo_like_action_id {
        b.text_wrap(MARGIN, top_y + 534, 450, 52, caption, "serif", 18, DARK, "left", 2);
        b.heart_circle_btn(like_id, 508, top_y + 530, 64, 58, "Like this photo");
    } else {
        b.text_wrap(MARGIN, top_y + 534, 522, 52, caption, "serif", 18, DARK, "left", 2);
    }

    // Right Editorial Column (x = 604..1216)
    if page == 0 {
        draw_vitals_column(b, p, 604, top_y, 612);
    } else {
        // On secondary pages, display photo prompt/caption details + extended vitals or extras
        b.text(
            604,
            top_y + 2,
            400,
            24,
            format!("PHOTO {} DETAILS", page + 1),
            "mono",
            14,
            MUTED,
            "left",
        );
        b.hairline(604, top_y + 32, RIGHT_EDGE);

        let mut cy: i16 = top_y + 50;
        let max_cy = top_y + 524;
        if !photo.prompt_text.trim().is_empty() {
            b.text(604, cy, 612, 22, "PHOTO PROMPT", "mono", 13, MUTED, "left");
            b.text_wrap(
                604,
                cy + 26,
                612,
                66,
                &photo.prompt_text,
                "serif",
                23,
                INK,
                "left",
                2,
            );
            cy += 104;
            b.hairline(604, cy - 10, RIGHT_EDGE);
        }
        if !photo.caption.trim().is_empty() {
            b.text(604, cy, 612, 22, "CAPTION", "mono", 13, MUTED, "left");
            b.text_wrap(
                604,
                cy + 26,
                612,
                92,
                &photo.caption,
                "serif",
                22,
                DARK,
                "left",
                3,
            );
            cy += 126;
            b.hairline(604, cy - 10, RIGHT_EDGE);
        }
        if !photo.location.trim().is_empty() {
            b.text(604, cy, 160, 22, "PLACE", "mono", 13, MUTED, "left");
            b.text(772, cy - 4, 444, 30, &photo.location, "sans", 20, INK, "left");
            cy += 48;
            b.hairline(604, cy - 8, RIGHT_EDGE);
        }

        // Fill remaining right column with extended vitals not yet highlighted
        let extra_vitals = collect_extended_vitals(p);
        for (lbl, val) in extra_vitals {
            if cy + 56 > max_cy {
                break;
            }
            b.text(604, cy + 6, 168, 22, lbl, "mono", 13, MUTED, "left");
            b.text(776, cy, 440, 32, val, "sans", 20, INK, "left");
            cy += 56;
            b.hairline(604, cy - 8, RIGHT_EDGE);
        }
    }
}

fn draw_vitals_column(b: &mut Builder, p: &PublicProfile, x: i16, y: i16, w: u16) {
    b.text(x, y + 2, 340, 24, "VITALS & DETAILS", "mono", 14, MUTED, "left");
    if p.is_standout {
        b.fill(x + w as i16 - 140, y - 2, 140, 30, INK);
        b.text(
            x + w as i16 - 136,
            centered_y(y - 2, 30, 13),
            132,
            20,
            "STANDOUT",
            "mono",
            13,
            PAPER,
            "center",
        );
    }
    b.hairline(x, y + 34, x + w as i16);

    let rows = collect_primary_vitals(p);
    let mut ry = y + 50;
    if rows.is_empty() {
        b.text_wrap(
            x,
            ry + 24,
            w,
            64,
            "Browse prompts and photos below to learn more.",
            "serif",
            22,
            MUTED,
            "left",
            2,
        );
    } else {
        for (lbl, val) in rows.into_iter().take(7) {
            if ry + 58 > y + 480 {
                break;
            }
            b.text(x, ry + 8, 164, 22, lbl, "mono", 13, MUTED, "left");
            b.text(
                x + 172,
                ry + 2,
                w.saturating_sub(172),
                32,
                val,
                "sans",
                20,
                INK,
                "left",
            );
            ry += 62;
            b.hairline(x, ry - 8, x + w as i16);
        }
    }

    // Bottom highlight strip if standout reason or extra exists
    if !p.standout_reason.trim().is_empty() {
        let box_y = y + 432;
        b.fill(x, box_y, w, 92, PARCHMENT);
        b.fill(x, box_y, 4, 92, INK);
        b.text(x + 22, box_y + 14, w.saturating_sub(36), 20, "FEATURED NOTE", "mono", 12, MUTED, "left");
        b.text_wrap(
            x + 22,
            box_y + 38,
            w.saturating_sub(36),
            46,
            &p.standout_reason,
            "serif",
            19,
            INK,
            "left",
            2,
        );
    }
}

fn draw_discover_vitals_wide(b: &mut Builder, p: &PublicProfile, page: usize, top_y: i16) {
    // Full-width vitals & extras folio when a profile has more prompts/extras than photos
    b.fill(MARGIN, top_y, CONTENT_W, 560, PAPER);
    b.stroke(MARGIN, top_y, CONTENT_W, 560, 1, LIGHT_RULE);
    b.text(
        MARGIN + 32,
        top_y + 30,
        600,
        24,
        format!("PROFILE FOLIO  ·  PAGE {}", page + 1),
        "mono",
        14,
        MUTED,
        "left",
    );
    b.hairline(MARGIN + 32, top_y + 64, RIGHT_EDGE - 32);

    let all_vitals = collect_all_vitals(p);
    let col_w: u16 = 524;
    for (i, (lbl, val)) in all_vitals.into_iter().take(8).enumerate() {
        let col = (i % 2) as i16;
        let row = (i / 2) as i16;
        let cx = MARGIN + 32 + col * 560;
        let cy = top_y + 88 + row * 110;
        b.text(cx, cy, col_w, 22, lbl, "mono", 13, MUTED, "left");
        b.text_wrap(cx, cy + 28, col_w, 60, val, "serif", 22, INK, "left", 2);
        b.hairline(cx, cy + 96, cx + col_w as i16);
    }
}

fn draw_prompt_card(
    b: &mut Builder,
    y: i16,
    h: u16,
    ans: &PromptAnswer,
    idx: usize,
    like_action_id: Option<&str>,
    hint: &str,
) {
    b.fill(MARGIN, y, CONTENT_W, h, PARCHMENT);
    b.fill(MARGIN, y, 6, h, INK);
    b.stroke(MARGIN, y, CONTENT_W, h, 1, LIGHT_RULE);

    let q_label = if ans.question.trim().is_empty() {
        format!("PROMPT {}", idx + 1)
    } else {
        ans.question.trim().to_uppercase()
    };
    b.text(96, y + 34, 1020, 28, q_label, "mono", 15, MUTED, "left");
    b.hairline(96, y + 72, 1168);

    let answer_txt = if ans.answer.trim().is_empty() {
        "—".to_string()
    } else {
        ans.answer.trim().to_string()
    };
    let ans_w: u16 = if like_action_id.is_some() { 960 } else { 1072 };
    let hint_w: u16 = if like_action_id.is_some() { 820 } else { 1072 };
    b.text_wrap(
        96,
        y + 98,
        ans_w,
        h.saturating_sub(194),
        answer_txt,
        "display",
        34,
        INK,
        "left",
        4,
    );

    b.text(
        96,
        y + h as i16 - 58,
        hint_w,
        28,
        hint,
        "sans",
        16,
        MUTED,
        "left",
    );
    if let Some(id) = like_action_id {
        b.heart_circle_btn(
            id,
            1088,
            y + h as i16 - 108,
            88,
            88,
            "Like prompt",
        );
    }
}

fn draw_extra_prompt_card(b: &mut Builder, y: i16, h: u16, extra: &VideoOrVoicePrompt) {
    b.fill(MARGIN, y, CONTENT_W, h, PAPER);
    b.stroke(MARGIN, y, CONTENT_W, h, 2, INK);

    let tag = if extra.is_poll {
        "PROMPT POLL"
    } else {
        "VOICE / VIDEO PROMPT"
    };
    b.fill(84, y + 28, 224, 34, INK);
    b.text(
        92,
        centered_y(y + 28, 34, 13),
        208,
        22,
        tag,
        "mono",
        13,
        PAPER,
        "center",
    );

    let q = if extra.question.trim().is_empty() {
        "Featured Prompt"
    } else {
        extra.question.trim()
    };
    b.text_wrap(84, y + 78, 1096, 62, q, "display", 26, INK, "left", 2);

    if extra.is_poll && !extra.poll_options.is_empty() {
        let (opt_pitch, opt_h): (i16, u16) = if h < 380 { (62, 52) } else { (74, 60) };
        for (i, opt) in extra.poll_options.iter().take(3).enumerate() {
            let oy = y + 156 + (i as i16) * opt_pitch;
            b.fill(84, oy, 1096, opt_h, PARCHMENT);
            b.fill(84, oy, 4, opt_h, INK);
            b.text(
                108,
                centered_y(oy, opt_h, 20),
                1048,
                30,
                opt,
                "serif",
                20,
                INK,
                "left",
            );
        }
    } else {
        draw_waveform_bars(b, 84, y + 152, 1096, 80, &extra.id);
        let transcript = if !extra.transcript.trim().is_empty() {
            format!("“{}”", extra.transcript.trim())
        } else {
            "Audio and video prompts are summarized here for quiet E-Ink reading.".to_string()
        };
        b.text_wrap(
            84,
            y + 248,
            1096,
            h.saturating_sub(268),
            transcript,
            "serif",
            22,
            DARK,
            "left",
            4,
        );
    }
}

fn draw_discover_rose_callout(
    b: &mut Builder,
    p: &PublicProfile,
    roses_left: i32,
    y: i16,
    h: u16,
) {
    b.fill(MARGIN, y, CONTENT_W, h, PARCHMENT);
    b.fill(MARGIN, y, 6, h, INK);
    b.stroke(MARGIN, y, CONTENT_W, h, 1, LIGHT_RULE);

    let shift: i16 = if h < 380 { -20 } else { 0 };
    vec_rose(b, 96, y + (h as i16) / 2 - 44, 88, INK, PARCHMENT);
    b.text(
        216,
        y + 116 + shift,
        920,
        24,
        "MAKE A LASTING IMPRESSION",
        "mono",
        14,
        MUTED,
        "left",
    );
    b.text(
        216,
        y + 150 + shift,
        920,
        46,
        format!("Stand out to {}", p.display_name()),
        "display",
        34,
        INK,
        "left",
    );
    b.text_wrap(
        216,
        y + 208 + shift,
        920,
        66,
        format!(
            "Roses place your note at the top of their Likes You list. You currently have {roses_left} available."
        ),
        "serif",
        22,
        DARK,
        "left",
        2,
    );
}

// ---------------- Modal: Like & Comment Composer ----------------

fn draw_like_composer(b: &mut Builder, state: &AppState, draft: &LikeDraft) {
    b.fill(72, 192, 1120, 1320, PAPER);
    b.stroke(72, 192, 1120, 1320, 2, INK);

    let eyebrow = if draft.use_rose {
        "SEND A ROSE"
    } else {
        "SEND A LIKE"
    };
    b.text(120, 224, 600, 24, eyebrow, "mono", 15, MUTED, "left");
    let to_title = if draft.profile_age > 0 {
        format!("To {}, {}", draft.profile_name, draft.profile_age)
    } else {
        format!("To {}", draft.profile_name)
    };
    b.text(120, 254, 900, 48, to_title, "display", 36, INK, "left");
    b.hairline(120, 316, 1144);

    // Quoted Target Item Card (y = 340..668)
    b.fill(120, 340, 1024, 328, PARCHMENT);
    b.fill(120, 340, 6, 328, INK);
    b.stroke(120, 340, 1024, 328, 1, LIGHT_RULE);

    if draft.target_kind == LikeTargetKind::Photo {
        let photo_url = draft.photo.as_ref().map(|ph| ph.url.as_str());
        b.remote_photo(
            "remote:composer_photo",
            photo_url,
            154,
            384,
            240,
            "Photo",
        );
        b.text(
            428,
            390,
            680,
            24,
            format!("LIKING THEIR {}", draft.target_heading.to_uppercase()),
            "mono",
            14,
            MUTED,
            "left",
        );
        let excerpt = if draft.target_excerpt.trim().is_empty() {
            "Selected portrait from their profile".to_string()
        } else {
            draft.target_excerpt.trim().to_string()
        };
        b.text_wrap(428, 432, 680, 180, excerpt, "serif", 26, INK, "left", 4);
    } else {
        b.text(
            156,
            374,
            952,
            26,
            draft.target_heading.to_uppercase(),
            "mono",
            15,
            MUTED,
            "left",
        );
        b.hairline(156, 410, 1108);
        let excerpt = if draft.target_excerpt.trim().is_empty() {
            "Selected prompt answer".to_string()
        } else {
            draft.target_excerpt.trim().to_string()
        };
        b.text_wrap(156, 434, 952, 206, excerpt, "display", 30, INK, "left", 4);
    }

    // Comment Input Section (y = 702..972)
    b.text(
        120,
        712,
        600,
        24,
        "ADD A COMMENT (OPTIONAL)",
        "mono",
        14,
        MUTED,
        "left",
    );
    if !draft.comment.trim().is_empty() {
        b.quiet_btn("composer:clear_comment", 1016, 698, 128, 48, "Clear", 16);
    }

    b.fill(120, 758, 1024, 208, PAPER);
    b.stroke(120, 758, 1024, 208, 2, INK);
    if !draft.comment.trim().is_empty() {
        b.text_wrap(
            152,
            782,
            960,
            138,
            &draft.comment,
            "serif",
            25,
            INK,
            "left",
            4,
        );
    } else {
        b.text(
            152,
            796,
            960,
            34,
            "Tap here to write a thoughtful comment...",
            "sans",
            22,
            MUTED,
            "left",
        );
    }
    b.text(
        824,
        926,
        292,
        24,
        "Tap to open keyboard ›",
        "mono",
        14,
        MUTED,
        "right",
    );
    b.hit(
        "__search__:like_comment",
        120,
        758,
        1024,
        208,
        "Write a comment",
    );

    // Like vs Rose Toggle Row (y = 1004..1136)
    b.hairline(120, 998, 1144);
    let likes_left = state.like_limit.likes.max(0);
    let roses_left = state.like_limit.superlikes.max(0);
    b.text(
        120,
        1026,
        596,
        30,
        if draft.use_rose {
            "Sending with a Rose"
        } else {
            "Sending a Standard Like"
        },
        "sans",
        21,
        INK,
        "left",
    );
    b.text(
        120,
        1064,
        596,
        24,
        format!(
            "Remaining today: {}  ·  {}",
            plural_i32(likes_left, "like", "likes"),
            plural_i32(roses_left, "rose", "roses")
        ),
        "mono",
        14,
        MUTED,
        "left",
    );
    b.pill_btn(
        "composer:toggle_rose",
        744,
        1024,
        400,
        82,
        if draft.use_rose {
            "Switch to Standard Like"
        } else {
            "Upgrade to Rose"
        },
        draft.use_rose,
        18,
    );

    // Calm Delivery Note
    b.text_wrap(
        120,
        1156,
        1024,
        66,
        "Your note is sent directly to Hinge attached to this photo or prompt.",
        "sans",
        18,
        MUTED,
        "left",
        2,
    );

    // Primary Footer Buttons (y = 1356..1452)
    b.hairline(120, 1320, 1144);
    b.quiet_btn("composer:cancel", 120, 1356, 320, 96, "Cancel", 20);

    b.fill(464, 1356, 680, 96, INK);
    if draft.use_rose {
        vec_rose(b, 696, 1388, 32, PAPER, INK);
        b.text(
            740,
            centered_y(1356, 96, 22),
            240,
            34,
            "Send Rose",
            "sans",
            22,
            PAPER,
            "left",
        );
    } else {
        vec_heart(b, 696, 1390, 30, PAPER, true);
        b.text(
            740,
            centered_y(1356, 96, 22),
            240,
            34,
            "Send Like",
            "sans",
            22,
            PAPER,
            "left",
        );
    }
    b.hit(
        "composer:send",
        464,
        1356,
        680,
        96,
        if draft.use_rose { "Send Rose" } else { "Send Like" },
    );
}

// ---------------- Screen 2: Standouts ----------------

fn draw_standouts(b: &mut Builder, state: &AppState) {
    let roses_left = state.like_limit.superlikes.max(0);

    if state.standout_detail_open {
        if let Some(p) = state.current_standout_profile() {
            draw_standout_detail(b, state, p, roses_left);
            return;
        }
    }

    // Header (y = 176..264)
    b.text(MARGIN, 176, 520, 52, "Standouts", "display", 40, INK, "left");
    b.text(
        MARGIN,
        232,
        740,
        28,
        "Featured prompts Hinge selected for you today",
        "sans",
        18,
        MUTED,
        "left",
    );

    b.fill(952, 186, 264, 56, PARCHMENT);
    b.stroke(952, 186, 264, 56, 1, INK);
    vec_rose(b, 976, 200, 28, INK, PARCHMENT);
    b.text(
        1014,
        centered_y(186, 56, 18),
        188,
        28,
        format!("{} Left", plural_i32(roses_left, "Rose", "Roses")),
        "sans",
        18,
        INK,
        "left",
    );
    b.hairline(MARGIN, 276, RIGHT_EDGE);

    let Some(p) = state.current_standout_profile() else {
        b.fill(96, 400, 1072, 440, PARCHMENT);
        b.fill(96, 400, 6, 440, INK);
        b.stroke(96, 400, 1072, 440, 1, LIGHT_RULE);
        vec_star(b, 604, 464, 56, MID, false);
        b.text(
            144,
            546,
            976,
            48,
            if state.standouts_loaded {
                "No Standouts Available Right Now"
            } else {
                "Standouts Ready to Load"
            },
            "display",
            34,
            INK,
            "center",
        );
        b.text_wrap(
            180,
            610,
            904,
            66,
            "Tap Refresh above or below to fetch today's featured prompts from Hinge.",
            "serif",
            22,
            DARK,
            "center",
            2,
        );
        b.pill_btn("standouts:refresh", 432, 718, 400, 82, "Load Standouts", true, 20);
        return;
    };

    let idx = state.standout_idx.min(state.standouts.len().saturating_sub(1));

    // Top Portrait + Identity Row (y = 304..824) — tapping portrait, header, or button opens full profile
    b.remote_photo(
        "remote:standout_photo",
        p.primary_photo_url(),
        50,
        304,
        520,
        "Loading Standout portrait...",
    );
    b.hit("standouts:open_profile", 50, 304, 520, 520, "View full profile");

    b.fill(604, 304, 192, 34, INK);
    b.text(
        612,
        centered_y(304, 34, 13),
        176,
        22,
        "STANDOUT PICK",
        "mono",
        13,
        PAPER,
        "center",
    );
    b.text(
        960,
        310,
        256,
        24,
        format!("{} OF {}", idx + 1, state.standouts.len().max(1)),
        "mono",
        15,
        MUTED,
        "right",
    );

    let title = if p.age > 0 {
        format!("{}, {}", p.display_name(), p.age)
    } else {
        p.display_name().to_string()
    };
    b.text(604, 354, 612, 54, title, "display", 42, INK, "left");

    let mut lx = 604;
    if p.selfie_verified {
        vec_verified(b, 615, 430, 11, INK, PAPER);
        lx = 636;
    }
    let loc = if p.location.trim().is_empty() {
        "Standout Member"
    } else {
        p.location.trim()
    };
    b.text(lx, 418, (RIGHT_EDGE - lx) as u16, 28, loc, "sans", 20, MID, "left");
    b.hairline(604, 458, RIGHT_EDGE);

    let has_reason = !p.standout_reason.trim().is_empty();
    let vitals_limit = if has_reason { 3 } else { 4 };
    let vitals = collect_primary_vitals(p);
    let mut ry: i16 = 474;
    for (lbl, val) in vitals.into_iter().take(vitals_limit) {
        b.text(604, ry + 6, 164, 22, lbl, "mono", 13, MUTED, "left");
        b.text(776, ry, 440, 32, val, "sans", 20, INK, "left");
        ry += 56;
        b.hairline(604, ry - 8, RIGHT_EDGE);
    }

    if has_reason {
        b.fill(604, 648, 612, 72, PARCHMENT);
        b.fill(604, 648, 4, 72, INK);
        b.text_wrap(
            628,
            660,
            568,
            50,
            &p.standout_reason,
            "serif",
            19,
            DARK,
            "left",
            2,
        );
    }
    b.hit("standouts:open_profile", 604, 304, 612, 424, "View full profile");

    // High-contrast E-Ink CTA button to open full Standout profile
    b.ink_outline_btn(
        "standouts:open_profile",
        604,
        742,
        612,
        80,
        "View Full Profile  →",
        20,
    );

    // Clear metadata hint line above signature prompt (y = 836..864)
    let meta = format!(
        "{}  ·  {}  ·  Swipe profiles or tap to open",
        plural_usize(p.photos.len(), "photo", "photos"),
        plural_usize(p.answers.len(), "prompt", "prompts")
    );
    b.text(50, 838, 1166, 26, meta, "mono", 14, MUTED, "left");

    // Highlighted Signature Prompt (y = 876..1320)
    if let Some(ans) = p.answers.first() {
        draw_prompt_card(
            b,
            876,
            444,
            ans,
            0,
            Some("standouts:like_prompt"),
            "Tap heart to like this prompt, or send a Rose below",
        );
    } else {
        draw_discover_rose_callout(b, p, roses_left, 876, 444);
    }

    // Action Bar (y = 1376..1472)
    b.hairline(MARGIN, 1344, RIGHT_EDGE);
    b.quiet_btn("standouts:prev", MARGIN, 1376, 230, 96, "← Prev", 19);

    b.fill(302, 1376, 660, 96, INK);
    vec_rose(b, 530, 1408, 32, PAPER, INK);
    b.text(
        576,
        centered_y(1376, 96, 21),
        240,
        32,
        "Send Rose",
        "sans",
        21,
        PAPER,
        "left",
    );
    b.hit("standouts:rose", 302, 1376, 660, 96, "Send Rose");

    b.quiet_btn("standouts:next", 986, 1376, 230, 96, "Next →", 19);

    let mut prefetch_urls = Vec::with_capacity(MAX_PREFETCH_ASSETS);
    for u in p
        .photos
        .iter()
        .map(|ph| ph.url.trim())
        .filter(|u| !u.is_empty())
        .skip(1)
    {
        prefetch_urls.push(u.to_string());
    }
    if state.standouts.len() > 1 {
        for offset in 1..state.standouts.len() {
            let other_idx = (idx + offset) % state.standouts.len();
            if let Some(url) = state
                .standouts
                .get(other_idx)
                .and_then(|pr| pr.primary_photo_url())
            {
                prefetch_urls.push(url.to_string());
            }
        }
        for offset in 1..state.standouts.len() {
            let other_idx = (idx + offset) % state.standouts.len();
            if let Some(other) = state.standouts.get(other_idx) {
                push_nth_photo(&mut prefetch_urls, other, 1);
            }
        }
    }
    b.prefetch_remote(prefetch_urls);
}

fn draw_standout_detail(b: &mut Builder, state: &AppState, p: &PublicProfile, roses_left: i32) {
    let idx = state.standout_idx.min(state.standouts.len().saturating_sub(1));
    let total_pages = p.total_pages().max(1);
    let page = state.standout_card_page.min(total_pages - 1);

    // Top Standouts Detail Sub-Bar (y = 176..224)
    b.quiet_btn("standouts:close_profile", MARGIN, 176, 200, 48, "← Standouts", 17);

    b.fill(268, 176, 236, 48, INK);
    b.text(
        276,
        centered_y(176, 48, 13),
        220,
        22,
        format!("STANDOUT {} OF {}", idx + 1, state.standouts.len().max(1)),
        "mono",
        13,
        PAPER,
        "center",
    );

    b.fill(520, 176, 240, 48, PARCHMENT);
    vec_rose(b, 538, 188, 24, INK, PARCHMENT);
    b.text(
        572,
        centered_y(176, 48, 15),
        172,
        24,
        format!("{} Left", plural_i32(roses_left, "Rose", "Roses")),
        "mono",
        15,
        INK,
        "left",
    );

    let page_badge = if page < p.photos.len() {
        format!("Photo {} / {}", page + 1, total_pages)
    } else {
        format!("Page {} / {}", page + 1, total_pages)
    };
    b.fill(920, 176, 296, 48, PAPER);
    b.stroke(920, 176, 296, 48, 1, LIGHT_RULE);
    b.text(
        928,
        centered_y(176, 48, 16),
        280,
        24,
        &page_badge,
        "mono",
        16,
        INK,
        "center",
    );
    b.hairline(MARGIN, 236, RIGHT_EDGE);

    draw_profile_folio_body(
        b,
        p,
        page,
        total_pages,
        roses_left,
        0,
        972,
        406,
        &page_badge,
        "standouts:page",
        "remote:standout",
        Some("standouts:like:photo"),
        Some("standouts:like:prompt"),
        "Tap heart to like this prompt, or Send Rose below",
    );

    // Bottom Action Dock (y = 1416..1512)
    b.hairline(MARGIN, 1396, RIGHT_EDGE);
    let dock_y: i16 = 1416;
    let dock_h: u16 = 96;

    b.fill(MARGIN, dock_y, 360, dock_h, INK);
    vec_rose(b, MARGIN + 68, dock_y + 32, 32, PAPER, INK);
    b.text(
        MARGIN + 112,
        centered_y(dock_y, dock_h, 20),
        220,
        30,
        format!("Send Rose ({roses_left})"),
        "sans",
        20,
        PAPER,
        "left",
    );
    b.hit("standouts:rose", MARGIN, dock_y, 360, dock_h, "Send Rose");

    if page > 0 {
        b.quiet_btn("standouts:page_prev", 436, dock_y, 276, dock_h, "← Prev", 19);
    } else {
        b.fill(436, dock_y, 276, dock_h, PARCHMENT);
        b.text(
            446,
            centered_y(dock_y, dock_h, 19),
            256,
            30,
            "← Prev",
            "sans",
            19,
            SUBTLE,
            "center",
        );
    }

    if page + 1 < total_pages {
        let next_lbl = format!("Next ({}/{}) →", page + 2, total_pages);
        b.pill_btn("standouts:page_next", 732, dock_y, 484, dock_h, &next_lbl, true, 20);
    } else if total_pages > 1 {
        b.ink_outline_btn("standouts:page:0", 732, dock_y, 484, dock_h, "← Back to Page 1", 20);
    } else {
        b.ink_outline_btn(
            "standouts:close_profile",
            732,
            dock_y,
            484,
            dock_h,
            "← Back to Standouts",
            20,
        );
    }

    let mut prefetch_urls = Vec::with_capacity(MAX_PREFETCH_ASSETS);
    push_remaining_profile_photos(&mut prefetch_urls, p, page);
    if state.standouts.len() > 1 {
        for offset in 1..state.standouts.len() {
            let other_idx = (idx + offset) % state.standouts.len();
            if let Some(url) = state
                .standouts
                .get(other_idx)
                .and_then(|pr| pr.primary_photo_url())
            {
                prefetch_urls.push(url.to_string());
            }
        }
        for offset in 1..state.standouts.len() {
            let other_idx = (idx + offset) % state.standouts.len();
            if let Some(other) = state.standouts.get(other_idx) {
                push_nth_photo(&mut prefetch_urls, other, 1);
            }
        }
    }
    b.prefetch_remote(prefetch_urls);
}

// ---------------- Screen 3: Likes You ----------------

fn draw_likes_you(b: &mut Builder, state: &AppState) {
    if state.likes_detail_open {
        if let Some(like) = state.current_incoming_like() {
            draw_likes_detail(b, state, like);
            return;
        }
    }

    // Header (y = 176..264)
    b.text(MARGIN, 176, 480, 52, "Likes You", "display", 40, INK, "left");
    b.text(
        MARGIN,
        232,
        740,
        28,
        "People who already liked something on your profile",
        "sans",
        18,
        MUTED,
        "left",
    );

    if !state.incoming_likes.is_empty() {
        let idx = state.likes_idx.min(state.incoming_likes.len().saturating_sub(1));
        b.text(
            960,
            200,
            256,
            28,
            format!("{} OF {}", idx + 1, state.incoming_likes.len()),
            "mono",
            16,
            MUTED,
            "right",
        );
    }

    b.hairline(MARGIN, 276, RIGHT_EDGE);

    let Some(like) = state.current_incoming_like() else {
        b.fill(96, 400, 1072, 440, PARCHMENT);
        b.fill(96, 400, 6, 440, INK);
        b.stroke(96, 400, 1072, 440, 1, LIGHT_RULE);
        vec_heart(b, 604, 464, 56, MID, false);
        b.text(
            144,
            546,
            976,
            48,
            if state.likes_loaded {
                "You're All Caught Up"
            } else {
                "Incoming Likes Ready to Load"
            },
            "display",
            34,
            INK,
            "center",
        );
        b.text_wrap(
            180,
            610,
            904,
            66,
            "When someone likes your photos or prompts on Hinge, they will appear right here.",
            "serif",
            22,
            DARK,
            "center",
            2,
        );
        b.pill_btn("tab:discover", 252, 718, 360, 82, "Explore Discover", true, 19);
        b.ink_outline_btn("likes:refresh", 652, 718, 360, 82, "Check for Likes", 19);
        return;
    };

    let has_multiple = state.incoming_likes.len() > 1;
    draw_incoming_like_deck_card(b, like, has_multiple);
    prefetch_likes_assets(b, state, like, None);
}

fn prefetch_likes_assets(
    b: &mut Builder,
    state: &AppState,
    like: &IncomingLike,
    active_detail_page: Option<usize>,
) {
    let cur_idx = state
        .likes_idx
        .min(state.incoming_likes.len().saturating_sub(1));
    let mut prefetch_urls = Vec::with_capacity(MAX_PREFETCH_ASSETS);
    if let Some(ref prof) = like.profile {
        if let Some(pg) = active_detail_page {
            push_remaining_profile_photos(&mut prefetch_urls, prof, pg);
        } else {
            for u in prof
                .photos
                .iter()
                .map(|ph| ph.url.trim())
                .filter(|u| !u.is_empty())
                .skip(1)
            {
                prefetch_urls.push(u.to_string());
            }
        }
    }
    if state.incoming_likes.len() > 1 {
        for offset in 1..state.incoming_likes.len() {
            let next_idx = (cur_idx + offset) % state.incoming_likes.len();
            if let Some(url) = state
                .incoming_likes
                .get(next_idx)
                .and_then(|l| l.profile.as_ref())
                .and_then(|pr| pr.primary_photo_url())
            {
                prefetch_urls.push(url.to_string());
            }
        }
        for offset in 1..state.incoming_likes.len() {
            let next_idx = (cur_idx + offset) % state.incoming_likes.len();
            if let Some(prof) = state
                .incoming_likes
                .get(next_idx)
                .and_then(|l| l.profile.as_ref())
            {
                push_nth_photo(&mut prefetch_urls, prof, 1);
            }
        }
    }
    b.prefetch_remote(prefetch_urls);
}

fn format_liked_label(like: &IncomingLike) -> String {
    let raw_lbl = like.liked_item_label.trim();
    if raw_lbl.is_empty() {
        "LIKED YOUR PROFILE".to_string()
    } else if raw_lbl.to_ascii_lowercase().starts_with("liked your") {
        raw_lbl.to_uppercase()
    } else if raw_lbl.eq_ignore_ascii_case("photo")
        || raw_lbl.eq_ignore_ascii_case("profile")
        || raw_lbl.eq_ignore_ascii_case("voice prompt")
    {
        format!("LIKED YOUR {}", raw_lbl.to_uppercase())
    } else {
        format!("LIKED YOUR PROMPT  ·  {}", raw_lbl.to_uppercase())
    }
}

fn draw_incoming_like_deck_card(b: &mut Builder, like: &IncomingLike, has_multiple: bool) {
    let photo_url = like.profile.as_ref().and_then(|p| p.primary_photo_url());
    b.remote_photo(
        "remote:like_photo",
        photo_url,
        50,
        304,
        520,
        "Loading admirer photo...",
    );
    b.hit("likes:open_profile", 50, 304, 520, 520, "View full profile");

    // Right Column Identity & Vitals (x = 604..1216, y = 304..728) — taps open full profile
    if like.is_rose {
        b.fill(604, 304, 240, 36, INK);
        vec_rose(b, 616, 310, 22, PAPER, INK);
        b.text(
            646,
            centered_y(304, 36, 13),
            190,
            22,
            "SENT YOU A ROSE",
            "mono",
            13,
            PAPER,
            "left",
        );
    } else {
        b.fill(604, 304, 232, 36, PARCHMENT);
        b.text(
            614,
            centered_y(304, 36, 13),
            212,
            22,
            "LIKED YOUR PROFILE",
            "mono",
            13,
            INK,
            "center",
        );
    }
    if !like.created.trim().is_empty() {
        let short_date: String = like.created.trim().chars().take(10).collect();
        b.text(860, 312, 356, 22, short_date, "mono", 14, MUTED, "right");
    }

    let (name, age, verified, loc) = if let Some(p) = &like.profile {
        (p.display_name().to_string(), p.age, p.selfie_verified, p.location.clone())
    } else {
        ("Hinge Member".to_string(), 0, false, String::new())
    };
    let heading = if age > 0 {
        format!("{name}, {age}")
    } else {
        name.clone()
    };
    b.text(604, 354, 612, 54, heading, "display", 42, INK, "left");

    let mut lx = 604;
    if verified {
        vec_verified(b, 615, 430, 11, INK, PAPER);
        lx = 636;
    }
    b.text(
        lx,
        418,
        (RIGHT_EDGE - lx) as u16,
        28,
        if loc.trim().is_empty() { "Likes your profile" } else { loc.trim() },
        "sans",
        20,
        MID,
        "left",
    );
    b.hairline(604, 458, RIGHT_EDGE);

    if let Some(p) = &like.profile {
        let mut ry: i16 = 474;
        for (lbl, val) in collect_primary_vitals(p).into_iter().take(4) {
            b.text(604, ry + 6, 164, 22, lbl, "mono", 13, MUTED, "left");
            b.text(776, ry, 440, 32, val, "sans", 20, INK, "left");
            ry += 56;
            b.hairline(604, ry - 8, RIGHT_EDGE);
        }
    } else {
        b.text_wrap(
            604,
            492,
            612,
            80,
            "Tap View Full Profile below to load their photos and prompts from Hinge.",
            "serif",
            21,
            MUTED,
            "left",
            2,
        );
    }
    b.hit("likes:open_profile", 604, 304, 612, 424, "View full profile");

    // High-contrast E-Ink CTA button to open full admirer profile
    b.ink_outline_btn(
        "likes:open_profile",
        604,
        742,
        612,
        80,
        "View Full Profile  →",
        20,
    );

    // Clear metadata line (y = 838..864)
    let meta = match &like.profile {
        Some(p) => format!(
            "{}  ·  {}  ·  Swipe likes or tap to open",
            plural_usize(p.photos.len(), "photo", "photos"),
            plural_usize(p.answers.len(), "prompt", "prompts")
        ),
        None => "Swipe likes or tap to open full profile".to_string(),
    };
    b.text(50, 838, 1166, 26, meta, "mono", 14, MUTED, "left");

    // What They Liked Card (y = 876..1064)
    b.fill(MARGIN, 876, CONTENT_W, 188, PAPER);
    b.fill(MARGIN, 876, 4, 188, MID);
    b.stroke(MARGIN, 876, CONTENT_W, 188, 1, LIGHT_RULE);
    let liked_lbl = format_liked_label(like);
    b.text(84, 898, 1096, 24, liked_lbl, "mono", 14, MUTED, "left");
    let liked_ex = if like.liked_item_excerpt.trim().is_empty() {
        "Your photo or prompt caught their attention.".to_string()
    } else {
        like.liked_item_excerpt.trim().to_string()
    };
    b.text_wrap(84, 932, 1096, 112, liked_ex, "serif", 25, DARK, "left", 3);

    // Their Comment Card (y = 1082..1320)
    b.fill(MARGIN, 1082, CONTENT_W, 238, PARCHMENT);
    b.fill(MARGIN, 1082, 6, 238, INK);
    b.stroke(MARGIN, 1082, CONTENT_W, 238, 1, LIGHT_RULE);
    b.text(
        84,
        1110,
        1096,
        24,
        format!("{}'S NOTE", name.to_uppercase()),
        "mono",
        14,
        INK,
        "left",
    );
    if !like.comment.trim().is_empty() {
        b.text_wrap(
            84,
            1148,
            1096,
            148,
            format!("“{}”", like.comment.trim()),
            "display",
            30,
            INK,
            "left",
            3,
        );
    } else {
        b.text_wrap(
            84,
            1158,
            1096,
            100,
            "Sent without a note — tap Match below to open a conversation.",
            "serif",
            24,
            MUTED,
            "left",
            2,
        );
    }

    // Bottom Action Bar (y = 1376..1472)
    b.hairline(MARGIN, 1344, RIGHT_EDGE);
    if has_multiple {
        b.quiet_btn("likes:prev", MARGIN, 1376, 176, 96, "← Prev", 19);
    } else {
        b.fill(MARGIN, 1376, 176, 96, PARCHMENT);
        b.text(
            MARGIN + 8,
            centered_y(1376, 96, 19),
            160,
            30,
            "← Prev",
            "sans",
            19,
            SUBTLE,
            "center",
        );
    }

    b.fill(240, 1376, 232, 96, PAPER);
    b.stroke(240, 1376, 232, 96, 2, INK);
    vec_close_x(b, 304, 1424, 11, INK, 3);
    b.text(
        332,
        centered_y(1376, 96, 21),
        112,
        32,
        "Pass",
        "sans",
        21,
        INK,
        "left",
    );
    b.hit("likes:pass", 240, 1376, 232, 96, "Pass incoming like");

    b.fill(488, 1376, 536, 96, INK);
    vec_heart(b, 684, 1410, 28, PAPER, true);
    b.text(
        724,
        centered_y(1376, 96, 22),
        180,
        34,
        "Match",
        "sans",
        22,
        PAPER,
        "left",
    );
    b.hit("likes:match", 488, 1376, 536, 96, "Match and start chat");

    if has_multiple {
        b.quiet_btn("likes:next", 1040, 1376, 176, 96, "Next →", 19);
    } else {
        b.fill(1040, 1376, 176, 96, PARCHMENT);
        b.text(
            1048,
            centered_y(1376, 96, 19),
            160,
            30,
            "Next →",
            "sans",
            19,
            SUBTLE,
            "center",
        );
    }
}

fn draw_likes_detail(b: &mut Builder, state: &AppState, like: &IncomingLike) {
    let idx = state.likes_idx.min(state.incoming_likes.len().saturating_sub(1));
    let roses_left = state.like_limit.superlikes.max(0);
    let total_pages = like
        .profile
        .as_ref()
        .map(|p| p.total_pages().max(1))
        .unwrap_or(1);
    let page = state.likes_card_page.min(total_pages - 1);

    // Top Sub-Bar (y = 176..224)
    b.quiet_btn("likes:close_profile", MARGIN, 176, 200, 48, "← Likes You", 17);

    if like.is_rose {
        b.fill(268, 176, 240, 48, INK);
        vec_rose(b, 280, 188, 22, PAPER, INK);
        b.text(
            310,
            centered_y(176, 48, 13),
            188,
            22,
            "SENT YOU A ROSE",
            "mono",
            13,
            PAPER,
            "left",
        );
    } else {
        b.fill(268, 176, 240, 48, PARCHMENT);
        b.text(
            276,
            centered_y(176, 48, 13),
            224,
            22,
            format!("LIKE {} OF {}", idx + 1, state.incoming_likes.len().max(1)),
            "mono",
            13,
            INK,
            "center",
        );
    }

    let page_badge = match &like.profile {
        Some(p) if page < p.photos.len() => format!("Photo {} / {}", page + 1, total_pages),
        _ => format!("Page {} / {}", page + 1, total_pages),
    };
    b.fill(920, 176, 296, 48, PAPER);
    b.stroke(920, 176, 296, 48, 1, LIGHT_RULE);
    b.text(
        928,
        centered_y(176, 48, 16),
        280,
        24,
        &page_badge,
        "mono",
        16,
        INK,
        "center",
    );
    b.hairline(MARGIN, 232, RIGHT_EDGE);

    // Compact Incoming Like Comment / Target Banner (y = 240..302)
    b.fill(MARGIN, 240, CONTENT_W, 62, PARCHMENT);
    b.fill(
        MARGIN,
        240,
        4,
        62,
        if like.is_rose || !like.comment.trim().is_empty() {
            INK
        } else {
            MID
        },
    );
    b.stroke(MARGIN, 240, CONTENT_W, 62, 1, LIGHT_RULE);
    b.text(72, 246, 860, 20, format_liked_label(like), "mono", 12, MUTED, "left");
    if !like.created.trim().is_empty() {
        let short_date: String = like.created.trim().chars().take(10).collect();
        b.text(960, 246, 236, 20, short_date, "mono", 12, MUTED, "right");
    }
    let banner_line = if !like.comment.trim().is_empty() {
        format!("“{}”", like.comment.trim())
    } else if !like.liked_item_excerpt.trim().is_empty() {
        like.liked_item_excerpt.trim().to_string()
    } else {
        "Liked your profile — no note added.".to_string()
    };
    b.text(72, 268, 1124, 28, banner_line, "serif", 19, INK, "left");

    // Expanded Profile Body
    if let Some(p) = &like.profile {
        draw_profile_folio_body(
            b,
            p,
            page,
            total_pages,
            roses_left,
            64,
            1028,
            354,
            &page_badge,
            "likes:page",
            "remote:like_detail",
            None,
            None,
            "Tap Match below to connect and start chatting",
        );
    } else {
        b.fill(96, 460, 1072, 340, PARCHMENT);
        b.fill(96, 460, 6, 340, INK);
        b.stroke(96, 460, 1072, 340, 1, LIGHT_RULE);
        b.text(144, 540, 976, 46, "Profile Details Unavailable", "display", 32, INK, "center");
        b.text_wrap(
            180,
            606,
            904,
            84,
            "Hinge did not return extra photos or prompts for this member right now. You can still Match or Pass below.",
            "serif",
            22,
            DARK,
            "center",
            2,
        );
    }

    // Bottom Action Dock (y = 1416..1512)
    b.hairline(MARGIN, 1396, RIGHT_EDGE);
    let dock_y: i16 = 1416;
    let dock_h: u16 = 96;

    b.fill(MARGIN, dock_y, 210, dock_h, PAPER);
    b.stroke(MARGIN, dock_y, 210, dock_h, 2, INK);
    vec_close_x(b, MARGIN + 56, dock_y + 48, 11, INK, 3);
    b.text(
        MARGIN + 84,
        centered_y(dock_y, dock_h, 20),
        108,
        30,
        "Pass",
        "sans",
        20,
        INK,
        "left",
    );
    b.hit("likes:pass", MARGIN, dock_y, 210, dock_h, "Pass incoming like");

    b.fill(274, dock_y, 360, dock_h, INK);
    vec_heart(b, 392, dock_y + 34, 28, PAPER, true);
    b.text(
        432,
        centered_y(dock_y, dock_h, 21),
        160,
        32,
        "Match",
        "sans",
        21,
        PAPER,
        "left",
    );
    b.hit("likes:match", 274, dock_y, 360, dock_h, "Match and start chat");

    if page > 0 {
        b.quiet_btn("likes:page_prev", 658, dock_y, 224, dock_h, "← Prev", 19);
    } else {
        b.fill(658, dock_y, 224, dock_h, PARCHMENT);
        b.text(
            666,
            centered_y(dock_y, dock_h, 19),
            208,
            30,
            "← Prev",
            "sans",
            19,
            SUBTLE,
            "center",
        );
    }

    if page + 1 < total_pages {
        let next_lbl = format!("Next ({}/{}) →", page + 2, total_pages);
        b.pill_btn("likes:page_next", 898, dock_y, 318, dock_h, &next_lbl, true, 19);
    } else if total_pages > 1 {
        b.ink_outline_btn("likes:page:0", 898, dock_y, 318, dock_h, "← Back to Page 1", 19);
    } else {
        b.ink_outline_btn("likes:close_profile", 898, dock_y, 318, dock_h, "← Likes You", 19);
    }

    prefetch_likes_assets(b, state, like, Some(page));
}

// ---------------- Screen 4: Matches Inbox ----------------

fn draw_matches(b: &mut Builder, state: &AppState, now_ms: i64) {
    let ordered = state.ordered_matches();
    let your_turn = state.your_turn_count();

    // Header (y = 176..264)
    b.text(MARGIN, 176, 480, 52, "Matches", "display", 40, INK, "left");
    b.text(
        MARGIN,
        232,
        780,
        28,
        format!(
            "{}  ·  {} awaiting your reply",
            plural_usize(ordered.len(), "conversation", "conversations"),
            your_turn
        ),
        "sans",
        18,
        MUTED,
        "left",
    );

    if your_turn > 0 {
        b.fill(964, 190, 252, 48, INK);
        b.text(
            976,
            centered_y(190, 48, 15),
            228,
            24,
            format!("YOUR TURN  ·  {your_turn}"),
            "mono",
            15,
            PAPER,
            "center",
        );
    }

    b.hairline(MARGIN, 276, RIGHT_EDGE);

    if ordered.is_empty() {
        b.fill(96, 400, 1072, 440, PARCHMENT);
        b.fill(96, 400, 6, 440, INK);
        b.stroke(96, 400, 1072, 440, 1, LIGHT_RULE);
        vec_chat(b, 604, 464, 56, MID, false);
        b.text(
            144,
            546,
            976,
            48,
            if state.matches_loaded {
                "No Conversations Yet"
            } else {
                "Matches Ready to Load"
            },
            "display",
            34,
            INK,
            "center",
        );
        b.text_wrap(
            180,
            610,
            904,
            66,
            "Send a thoughtful like in Discover or respond to an admirer in Likes You to start chatting.",
            "serif",
            22,
            DARK,
            "center",
            2,
        );
        b.pill_btn("tab:discover", 252, 718, 360, 82, "Open Discover", true, 19);
        b.ink_outline_btn("matches:refresh", 652, 718, 360, 82, "Refresh Matches", 19);
        return;
    }

    let per_page = MATCHES_PER_PAGE;
    let total_pages = ordered.len().div_ceil(per_page).max(1);
    let page = state.matches_page.min(total_pages - 1);
    let start = page * per_page;

    let mut y: i16 = 292;
    let mut last_section_your_turn: Option<bool> = None;

    for (off, m) in ordered.iter().skip(start).take(per_page).enumerate() {
        if last_section_your_turn != Some(m.your_turn) {
            if last_section_your_turn.is_some() {
                y += 10;
            }
            if m.your_turn {
                b.fill(MARGIN, y + 4, 156, 30, INK);
                b.text(
                    MARGIN + 6,
                    centered_y(y + 4, 30, 13),
                    144,
                    20,
                    "YOUR TURN",
                    "mono",
                    13,
                    PAPER,
                    "center",
                );
            } else {
                b.text(MARGIN, y + 8, 220, 24, "THEIR TURN", "mono", 14, MUTED, "left");
            }
            y += 44;
            last_section_your_turn = Some(m.your_turn);
        }

        draw_match_row(b, m, off, y, now_ms);
        y += 172;
    }

    if total_pages > 1 {
        draw_pager_bar(b, "matches:page:prev", "matches:page:next", page, total_pages, 1450);
    }

    let mut prefetch_urls = Vec::with_capacity(MAX_PREFETCH_ASSETS);
    for m in ordered.iter().skip(start + per_page).chain(ordered.iter().take(start)) {
        let u = m.peer_photo_url.trim();
        if !u.is_empty() {
            prefetch_urls.push(u.to_string());
        }
    }
    b.prefetch_remote(prefetch_urls);
}

fn draw_match_row(b: &mut Builder, m: &MatchChannel, idx: usize, y: i16, now_ms: i64) {
    let row_h: u16 = 160;
    if m.your_turn {
        b.fill(MARGIN, y, CONTENT_W, row_h, PARCHMENT);
        b.fill(MARGIN, y, 5, row_h, INK);
    }

    let av_url = if m.peer_photo_url.trim().is_empty() {
        None
    } else {
        Some(m.peer_photo_url.as_str())
    };
    b.remote_photo(
        &format!("remote:match_av_{idx}"),
        av_url,
        72,
        y + 24,
        112,
        "",
    );

    let title = if m.peer_age > 0 {
        if !m.peer_location.trim().is_empty() {
            format!("{}, {}  ·  {}", m.display_name(), m.peer_age, m.peer_location.trim())
        } else {
            format!("{}, {}", m.display_name(), m.peer_age)
        }
    } else {
        m.display_name().to_string()
    };
    b.text(212, y + 20, 740, 38, title, "display", 28, INK, "left");

    let preview = if !m.last_message.trim().is_empty() {
        m.last_message.trim().to_string()
    } else if !m.match_note.trim().is_empty() {
        m.match_note.trim().to_string()
    } else {
        "Matched — tap to start the conversation.".to_string()
    };
    b.text_wrap(212, y + 64, 740, 62, preview, "serif", 21, DARK, "left", 2);

    if !m.match_note.trim().is_empty() && !m.last_message.trim().is_empty() {
        b.text(212, y + 130, 740, 22, &m.match_note, "mono", 13, MUTED, "left");
    }

    // Right column: time + status badge + open hint
    let time_str = format_relative_time(m.last_message_at_ms, now_ms);
    if !time_str.is_empty() {
        b.text(976, y + 24, 216, 22, time_str, "mono", 14, MUTED, "right");
    }
    if m.your_turn {
        b.fill(1036, y + 60, 156, 34, INK);
        b.text(
            1042,
            centered_y(y + 60, 34, 13),
            144,
            20,
            "YOUR TURN",
            "mono",
            13,
            PAPER,
            "center",
        );
    } else {
        b.fill(1036, y + 60, 156, 34, PAPER);
        b.stroke(1036, y + 60, 156, 34, 1, LIGHT_RULE);
        b.text(
            1042,
            centered_y(y + 60, 34, 13),
            144,
            20,
            "THEIR TURN",
            "mono",
            13,
            MUTED,
            "center",
        );
    }
    let right_foot = if m.unread_count > 0 {
        format!("{} new  ›", m.unread_count)
    } else {
        "Open ›".to_string()
    };
    b.text(1020, y + 114, 172, 24, right_foot, "mono", 14, DARK, "right");

    b.hairline(MARGIN, y + row_h as i16 + 4, RIGHT_EDGE);
    b.hit(
        format!("matches:open:{}", m.key()),
        MARGIN,
        y,
        CONTENT_W,
        row_h,
        format!("Open chat with {}", m.display_name()),
    );
}

// ---------------- Screen 5: Chat Thread ----------------

fn draw_chat(b: &mut Builder, state: &AppState, now_ms: i64) {
    let Some(m) = state.active_match() else {
        b.fill(96, 400, 1072, 340, PARCHMENT);
        b.text(144, 500, 976, 48, "Conversation Not Found", "display", 34, INK, "center");
        b.pill_btn("chat:back", 432, 600, 400, 82, "← Back to Matches", true, 20);
        return;
    };

    // Chat Header (y = 176..304)
    b.quiet_btn("chat:back", MARGIN, 208, 168, 64, "← Matches", 18);

    let av_url = if m.peer_photo_url.trim().is_empty() {
        None
    } else {
        Some(m.peer_photo_url.as_str())
    };
    b.remote_photo("remote:chat_av", av_url, 236, 184, 112, "");

    let name_line = if m.peer_age > 0 {
        format!("{}, {}", m.display_name(), m.peer_age)
    } else {
        m.display_name().to_string()
    };
    b.text(372, 192, 616, 46, name_line, "display", 34, INK, "left");
    let loc_line = if !m.peer_location.trim().is_empty() {
        m.peer_location.trim().to_string()
    } else {
        "Hinge Conversation".to_string()
    };
    b.text(372, 244, 616, 28, loc_line, "sans", 18, MID, "left");
    let ts = format_relative_time(m.last_message_at_ms, now_ms);
    if !ts.is_empty() {
        b.text(372, 274, 616, 22, format!("Active {ts}"), "mono", 13, MUTED, "left");
    }

    // Turn Status Pill on Right
    if m.your_turn {
        b.fill(1036, 218, 180, 44, INK);
        b.text(
            1044,
            centered_y(218, 44, 14),
            164,
            22,
            "YOUR TURN",
            "mono",
            14,
            PAPER,
            "center",
        );
    } else {
        b.fill(1036, 218, 180, 44, PARCHMENT);
        b.text(
            1044,
            centered_y(218, 44, 14),
            164,
            22,
            "THEIR TURN",
            "mono",
            14,
            DARK,
            "center",
        );
    }

    b.hairline(MARGIN, 312, RIGHT_EDGE);

    // Optional Pinned Match Origin Banner (y = 326..398)
    let mut stream_top: i16 = 330;
    if !m.match_note.trim().is_empty() {
        b.fill(MARGIN, 326, CONTENT_W, 74, PARCHMENT);
        b.fill(MARGIN, 326, 4, 74, INK);
        b.text(74, 336, 360, 20, "MATCH NOTE", "mono", 12, MUTED, "left");
        b.text(74, 360, 1116, 30, m.match_note.trim(), "serif", 20, DARK, "left");
        stream_top = 416;
    }

    // Message Stream (y = stream_top..1326)
    let msgs = &state.active_chat_messages;
    if msgs.is_empty() {
        b.fill(96, stream_top + 120, 1072, 260, PARCHMENT);
        b.text(
            144,
            stream_top + 190,
            976,
            42,
            format!("Say hello to {}", m.display_name()),
            "display",
            32,
            INK,
            "center",
        );
        b.text(
            144,
            stream_top + 250,
            976,
            30,
            "Tap the compose bar below to send your first message.",
            "serif",
            21,
            MUTED,
            "center",
        );
    } else {
        let per_page = CHAT_MESSAGES_PER_PAGE;
        let total_pages = msgs.len().div_ceil(per_page).max(1);
        // Page 0 shows the newest messages; higher pages step back into older history.
        let page = state.chat_page.min(total_pages - 1);
        let end = msgs.len().saturating_sub(page * per_page);
        let start = end.saturating_sub(per_page);
        let slice = &msgs[start..end];

        let mut my = stream_top + 6;
        let max_y: i16 = if total_pages > 1 { 1320 } else { 1388 };

        for msg in slice {
            let bubble_h = estimate_bubble_height(&msg.text);
            if my + bubble_h as i16 > max_y {
                break;
            }
            draw_chat_bubble(b, msg, m.display_name(), my, bubble_h, now_ms);
            my += bubble_h as i16 + 14;
        }

        if total_pages > 1 {
            draw_chat_pager(b, page, total_pages, 1330);
        }
    }

    // Bottom Compose Bar (y = 1412..1512)
    b.hairline(MARGIN, 1400, RIGHT_EDGE);
    b.fill(MARGIN, 1414, CONTENT_W, 96, PAPER);
    b.stroke(MARGIN, 1414, CONTENT_W, 96, 2, INK);
    b.text(
        80,
        centered_y(1414, 96, 21),
        860,
        32,
        format!("Write a message to {}...", m.display_name()),
        "sans",
        21,
        MUTED,
        "left",
    );
    b.fill(968, 1430, 224, 64, INK);
    b.text(
        976,
        centered_y(1430, 64, 19),
        208,
        30,
        "Type & Send ›",
        "sans",
        19,
        PAPER,
        "center",
    );
    b.hit(
        "__search__:chat_send",
        MARGIN,
        1414,
        CONTENT_W,
        96,
        format!("Message {}", m.display_name()),
    );
}

fn estimate_bubble_height(text: &str) -> u16 {
    let chars = text.chars().count();
    let lines = (chars / 44 + 1).clamp(1, 4) as u16;
    54 + lines * 32
}

fn draw_chat_bubble(
    b: &mut Builder,
    msg: &ChatMessage,
    peer_name: &str,
    y: i16,
    h: u16,
    now_ms: i64,
) {
    let bubble_w: u16 = 836;
    let ts = format_relative_time(msg.created_at_ms, now_ms);
    if msg.from_me {
        let bx = RIGHT_EDGE - bubble_w as i16;
        b.fill(bx, y, bubble_w, h, INK);
        let head = if ts.is_empty() {
            "YOU".to_string()
        } else {
            format!("YOU  ·  {ts}")
        };
        b.text(bx + 26, y + 14, bubble_w - 52, 20, head, "mono", 12, LIGHT_RULE, "right");
        b.text_wrap(
            bx + 26,
            y + 40,
            bubble_w - 52,
            h.saturating_sub(48),
            &msg.text,
            "sans",
            21,
            PAPER,
            "left",
            4,
        );
    } else {
        let bx = MARGIN;
        b.fill(bx, y, bubble_w, h, PARCHMENT);
        b.fill(bx, y, 4, h, MID);
        b.stroke(bx, y, bubble_w, h, 1, LIGHT_RULE);
        let sender = if !msg.sender_name.trim().is_empty() {
            msg.sender_name.trim().to_uppercase()
        } else {
            peer_name.to_uppercase()
        };
        let head = if ts.is_empty() {
            sender
        } else {
            format!("{sender}  ·  {ts}")
        };
        b.text(bx + 26, y + 14, bubble_w - 52, 20, head, "mono", 12, MUTED, "left");
        b.text_wrap(
            bx + 26,
            y + 40,
            bubble_w - 52,
            h.saturating_sub(48),
            &msg.text,
            "serif",
            22,
            INK,
            "left",
            4,
        );
    }
}

fn draw_chat_pager(b: &mut Builder, page: usize, total_pages: usize, y: i16) {
    if page + 1 < total_pages {
        b.quiet_btn("chat:page:prev", MARGIN, y, 224, 54, "← Older Messages", 17);
    }
    b.text(
        312,
        centered_y(y, 54, 16),
        640,
        26,
        format!("Page {} of {}", page + 1, total_pages),
        "mono",
        16,
        MUTED,
        "center",
    );
    if page > 0 {
        b.quiet_btn("chat:page:next", 992, y, 224, 54, "Newer Messages →", 17);
    }
}

// ---------------- Screen 6: Profile / Preferences / Account ----------------

fn draw_profile(b: &mut Builder, state: &AppState, cfg: &ApiConfig) {
    // Segmented Sub-Tabs (y = 176..248)
    b.underline_tab(
        "profile:sub:my",
        MARGIN,
        178,
        380,
        66,
        "My Profile",
        state.profile_sub_tab == ProfileSubTab::MyProfile,
        21,
    );
    b.underline_tab(
        "profile:sub:prefs",
        442,
        178,
        380,
        66,
        "Preferences",
        state.profile_sub_tab == ProfileSubTab::Preferences,
        21,
    );
    b.underline_tab(
        "profile:sub:account",
        836,
        178,
        380,
        66,
        "Account",
        state.profile_sub_tab == ProfileSubTab::Account,
        21,
    );
    b.hairline(MARGIN, 248, RIGHT_EDGE);

    match state.profile_sub_tab {
        ProfileSubTab::MyProfile => draw_my_profile_tab(b, state),
        ProfileSubTab::Preferences => draw_preferences_tab(b, state),
        ProfileSubTab::Account => draw_account_tab(b, state, cfg),
    }
}

fn draw_my_profile_tab(b: &mut Builder, state: &AppState) {
    let default_profile = UserProfile::default();
    let up = state.user_profile.as_ref().unwrap_or(&default_profile);

    // Identity Hero (y = 270..476)
    b.remote_photo(
        "remote:self_photo",
        up.primary_photo_url(),
        52,
        286,
        160,
        "",
    );

    let name_hdr = if up.age > 0 {
        format!("{}, {}", up.display_name(), up.age)
    } else {
        up.display_name().to_string()
    };
    b.text(244, 286, 640, 50, name_hdr, "display", 38, INK, "left");

    let mut line2 = Vec::new();
    if !up.location.trim().is_empty() {
        line2.push(up.location.trim().to_string());
    }
    if !up.job_title.trim().is_empty() {
        line2.push(up.job_title.trim().to_string());
    }
    if !line2.is_empty() {
        b.text(244, 344, 640, 30, line2.join("  ·  "), "sans", 20, DARK, "left");
    }

    let ht = if up.hometown.trim().is_empty() {
        "Hometown not set".to_string()
    } else {
        format!("From {}", up.hometown.trim())
    };
    b.text(244, 382, 640, 28, ht, "serif", 20, MID, "left");

    let intent = if up.dating_intention.trim().is_empty() {
        "Dating intention not set".to_string()
    } else {
        up.dating_intention.trim().to_string()
    };
    b.text(244, 418, 640, 26, intent, "mono", 15, MUTED, "left");

    // Pause Account Control on Right
    b.text(
        916,
        292,
        300,
        22,
        if up.paused { "DISCOVERY PAUSED" } else { "DISCOVERY ACTIVE" },
        "mono",
        13,
        if up.paused { INK } else { MUTED },
        "center",
    );
    b.pill_btn(
        "profile:toggle_pause",
        916,
        326,
        300,
        68,
        if up.paused { "Resume Profile" } else { "Pause Account" },
        up.paused,
        19,
    );
    b.text(
        916,
        406,
        300,
        24,
        "Existing matches stay open",
        "sans",
        15,
        MUTED,
        "center",
    );

    // Quick Edit Buttons (y = 492..558)
    b.quiet_btn("profile:edit:hometown", MARGIN, 494, 340, 60, "Edit Hometown", 18);
    b.quiet_btn(
        "profile:cycle_intention",
        408,
        494,
        480,
        60,
        "Cycle Dating Intention  ↻",
        18,
    );
    b.hairline(MARGIN, 578, RIGHT_EDGE);

    // Your 3 Prompts (y = 598..1504)
    b.text(MARGIN, 598, 420, 24, "YOUR PROFILE PROMPTS", "mono", 14, MUTED, "left");
    b.text(
        760,
        598,
        456,
        24,
        "Changes sync directly to Hinge",
        "mono",
        13,
        MUTED,
        "right",
    );

    for i in 0..3 {
        let py = 640 + (i as i16) * 290;
        let card_h: u16 = 266;
        b.fill(MARGIN, py, CONTENT_W, card_h, PARCHMENT);
        b.fill(MARGIN, py, 5, card_h, INK);
        b.stroke(MARGIN, py, CONTENT_W, card_h, 1, LIGHT_RULE);

        let (q_txt, a_txt) = match up.answers.get(i) {
            Some(ans) => {
                let q = if ans.question.trim().is_empty() {
                    format!("PROMPT {}", i + 1)
                } else {
                    ans.question.trim().to_uppercase()
                };
                let a = if ans.answer.trim().is_empty() {
                    "Tap Edit to write an answer.".to_string()
                } else {
                    ans.answer.trim().to_string()
                };
                (q, a)
            }
            None => (
                format!("PROMPT {}", i + 1),
                "Tap Edit to add a prompt answer.".to_string(),
            ),
        };

        b.text(84, py + 24, 880, 24, q_txt, "mono", 14, MUTED, "left");
        b.text_wrap(
            84,
            py + 62,
            880,
            174,
            a_txt,
            "display",
            28,
            INK,
            "left",
            4,
        );
        if i < up.answers.len() {
            b.ink_outline_btn(
                &format!("profile:edit:prompt:{i}"),
                1016,
                py + 98,
                164,
                68,
                "Edit",
                19,
            );
        } else {
            b.text(
                1016,
                py + 118,
                164,
                28,
                "Not set",
                "mono",
                14,
                MUTED,
                "center",
            );
        }
    }
}

fn draw_profile_edit_modal(b: &mut Builder, state: &AppState, field: ProfileEditField) {
    b.fill(96, 224, 1072, 1140, PAPER);
    b.stroke(96, 224, 1072, 1140, 2, INK);

    b.text(144, 260, 600, 24, "EDIT LIVE PROFILE", "mono", 15, MUTED, "left");
    b.text(144, 294, 976, 48, field.label(), "display", 38, INK, "left");
    b.hairline(144, 360, 1120);

    let mut box_y: i16 = 396;
    if let ProfileEditField::Prompt(idx) = field {
        let q = state
            .user_profile
            .as_ref()
            .and_then(|u| u.answers.get(idx))
            .map(|a| a.question.as_str())
            .filter(|q| !q.trim().is_empty())
            .unwrap_or("Your Hinge Prompt");
        b.fill(144, 392, 976, 86, PARCHMENT);
        b.fill(144, 392, 5, 86, INK);
        b.text(172, 404, 920, 20, "PROMPT QUESTION", "mono", 12, MUTED, "left");
        b.text(172, 430, 920, 32, q, "serif", 22, INK, "left");
        box_y = 508;
    }

    b.text(144, box_y, 976, 24, "CURRENT TEXT", "mono", 14, MUTED, "left");
    let field_y = box_y + 36;
    b.fill(144, field_y, 976, 240, PAPER);
    b.stroke(144, field_y, 976, 240, 2, INK);

    let val = state.editing_field_value();
    if !val.trim().is_empty() {
        b.text_wrap(176, field_y + 28, 912, 152, val, "serif", 26, INK, "left", 4);
    } else {
        b.text(
            176,
            field_y + 40,
            912,
            34,
            "Tap here to enter text with the Kindle keyboard...",
            "sans",
            22,
            MUTED,
            "left",
        );
    }
    b.text(
        760,
        field_y + 196,
        332,
        24,
        "Tap to edit & save ›",
        "mono",
        15,
        INK,
        "right",
    );
    b.hit(
        "__search__:profile_save",
        144,
        field_y,
        976,
        240,
        format!("Edit {}", field.label()),
    );

    b.text_wrap(
        144,
        field_y + 276,
        976,
        66,
        "Submitting your edit sends the update immediately to your live Hinge profile.",
        "sans",
        18,
        MUTED,
        "left",
        2,
    );

    b.hairline(144, 1188, 1120);
    b.quiet_btn("profile:edit:cancel", 144, 1228, 340, 88, "Cancel & Return", 20);
}

fn draw_preferences_tab(b: &mut Builder, state: &AppState) {
    let prefs = &state.preferences;

    b.text(MARGIN, 276, 680, 24, "DISCOVERY PREFERENCES", "mono", 14, MUTED, "left");
    b.text(
        MARGIN,
        304,
        820,
        30,
        "Adjust who appears in your Hinge recommendations",
        "sans",
        18,
        DARK,
        "left",
    );
    b.hairline(MARGIN, 348, RIGHT_EDGE);

    // 3 Tactile Stepper Rows (y = 368..788)
    draw_stepper_row(
        b,
        368,
        "Minimum Age",
        "Youngest age shown in Discover",
        &format!("{}", prefs.age_min),
        "prefs:age_min:dec",
        "prefs:age_min:inc",
    );
    draw_stepper_row(
        b,
        508,
        "Maximum Age",
        "Oldest age shown in Discover",
        &format!("{}", prefs.age_max),
        "prefs:age_max:dec",
        "prefs:age_max:inc",
    );
    draw_stepper_row(
        b,
        648,
        "Maximum Distance",
        "Search radius around your current location",
        &format!("{} mi", prefs.max_distance_miles),
        "prefs:dist:dec",
        "prefs:dist:inc",
    );

    // Interested In Cycle Row (y = 788..928)
    b.text(MARGIN, 814, 620, 34, "Interested In", "display", 26, INK, "left");
    b.text(
        MARGIN,
        854,
        620,
        26,
        "Tap to cycle your gender preference",
        "sans",
        17,
        MUTED,
        "left",
    );
    b.pill_btn(
        "prefs:gender:cycle",
        832,
        814,
        384,
        68,
        &format!("{}  ↻", prefs.gender_label()),
        true,
        20,
    );
    b.hairline(MARGIN, 916, RIGHT_EDGE);

    // Dealbreaker Toggle Rows (y = 944..1224)
    b.text(MARGIN, 944, 600, 24, "DEALBREAKERS", "mono", 14, MUTED, "left");
    b.hairline(MARGIN, 976, RIGHT_EDGE);

    draw_toggle_row(
        b,
        992,
        "Age Dealbreaker",
        "Strictly hide people outside your chosen age range",
        prefs.age_dealbreaker,
        "prefs:toggle:age_dealbreaker",
    );
    draw_toggle_row(
        b,
        1120,
        "Distance Dealbreaker",
        "Strictly hide people farther than your maximum distance",
        prefs.distance_dealbreaker,
        "prefs:toggle:distance_dealbreaker",
    );

    // Save CTA Bar (y = 1324..1456)
    b.fill(MARGIN, 1320, CONTENT_W, 136, PARCHMENT);
    b.fill(MARGIN, 1320, 5, 136, INK);
    b.text(
        84,
        1352,
        680,
        32,
        "Ready to apply changes?",
        "display",
        26,
        INK,
        "left",
    );
    b.text(
        84,
        1394,
        680,
        26,
        "Tap Save to sync your updated preferences with Hinge.",
        "sans",
        17,
        DARK,
        "left",
    );
    b.pill_btn("prefs:save", 804, 1346, 380, 84, "Save Preferences", true, 20);
}

#[allow(clippy::too_many_arguments)]
fn draw_stepper_row(
    b: &mut Builder,
    y: i16,
    title: &str,
    subtitle: &str,
    value: &str,
    dec_id: &str,
    inc_id: &str,
) {
    b.text(MARGIN, y + 26, 680, 34, title, "display", 26, INK, "left");
    b.text(MARGIN, y + 66, 680, 26, subtitle, "sans", 17, MUTED, "left");

    b.fill(832, y + 28, 84, 68, PAPER);
    b.stroke(832, y + 28, 84, 68, 2, INK);
    vec_minus(b, 874, y + 62, 11, INK);
    b.hit(dec_id, 832, y + 28, 84, 68, format!("Decrease {title}"));

    b.text(926, y + 36, 196, 46, value, "display", 34, INK, "center");

    b.fill(1132, y + 28, 84, 68, PAPER);
    b.stroke(1132, y + 28, 84, 68, 2, INK);
    vec_plus(b, 1174, y + 62, 11, INK);
    b.hit(inc_id, 1132, y + 28, 84, 68, format!("Increase {title}"));

    b.hairline(MARGIN, y + 126, RIGHT_EDGE);
}

fn draw_toggle_row(
    b: &mut Builder,
    y: i16,
    title: &str,
    subtitle: &str,
    enabled: bool,
    action_id: &str,
) {
    b.text(MARGIN, y + 20, 860, 34, title, "display", 25, INK, "left");
    b.text(MARGIN, y + 58, 860, 26, subtitle, "sans", 17, MUTED, "left");

    b.pill_btn(
        action_id,
        1008,
        y + 22,
        208,
        64,
        if enabled { "On" } else { "Off" },
        enabled,
        19,
    );
    b.hairline(MARGIN, y + 112, RIGHT_EDGE);
}

fn draw_account_tab(b: &mut Builder, state: &AppState, cfg: &ApiConfig) {
    let display_name = state
        .user_profile
        .as_ref()
        .map(|u| u.display_name().to_string())
        .filter(|n| !n.is_empty() && n != "Your Profile")
        .unwrap_or_else(|| "Your Hinge Account".to_string());

    // Connected Status Card (y = 282..650)
    b.fill(MARGIN, 282, CONTENT_W, 368, PARCHMENT);
    b.fill(MARGIN, 282, 6, 368, INK);
    b.stroke(MARGIN, 282, CONTENT_W, 368, 1, LIGHT_RULE);

    b.circle(98, 326, 6, INK, true, 1);
    b.text(116, 314, 480, 24, "SESSION ACTIVE", "mono", 14, INK, "left");
    b.text(
        92,
        352,
        1060,
        52,
        format!("Signed in as {display_name}"),
        "display",
        38,
        INK,
        "left",
    );

    let phone = if !state.session.phone_number.trim().is_empty() {
        state.session.phone_number.trim().to_string()
    } else if !cfg.hinge_phone.trim().is_empty() {
        cfg.hinge_phone.trim().to_string()
    } else {
        "Connected via phone sign-in".to_string()
    };
    let chat_status = if state.session.has_sendbird_auth() {
        "Hinge messaging connected"
    } else {
        "Messaging will reconnect automatically when you open Matches"
    };
    let server_note = if cfg.is_custom_server() {
        "Connected through your configured custom server."
    } else {
        "Connected directly to Hinge."
    };

    b.text(92, 424, 1060, 28, format!("Phone: {phone}"), "sans", 20, DARK, "left");
    b.text(92, 464, 1060, 28, chat_status, "sans", 19, DARK, "left");
    b.text(92, 504, 1060, 28, server_note, "sans", 18, MUTED, "left");
    b.text(
        92,
        578,
        1060,
        26,
        format!(
            "Today's remaining balance: {}  ·  {}",
            plural_i32(state.like_limit.likes.max(0), "like", "likes"),
            plural_i32(state.like_limit.superlikes.max(0), "rose", "roses")
        ),
        "mono",
        15,
        INK,
        "left",
    );

    // Reconnect via Phone QR Card (y = 684..1000)
    b.fill(MARGIN, 684, CONTENT_W, 316, PAPER);
    b.stroke(MARGIN, 684, CONTENT_W, 316, 2, INK);
    b.fill(92, 768, 148, 148, PARCHMENT);
    vec_qr_emblem(b, 108, 784, 116, INK);

    b.text(
        276,
        724,
        880,
        24,
        "PHONE HANDOFF",
        "mono",
        14,
        MUTED,
        "left",
    );
    b.text(
        276,
        758,
        880,
        44,
        "Reconnect or Switch on Phone",
        "display",
        33,
        INK,
        "left",
    );
    b.text_wrap(
        276,
        812,
        880,
        56,
        "Scan a QR code with your phone camera anytime to refresh your session or sign into another Hinge account.",
        "sans",
        18,
        DARK,
        "left",
        2,
    );
    b.pill_btn(
        "auth:open_qr",
        276,
        886,
        440,
        76,
        "Open Phone Sign-In (QR)",
        true,
        19,
    );

    // Sign Out Section (y = 1044..1228)
    b.hairline(MARGIN, 1044, RIGHT_EDGE);
    b.text(MARGIN, 1082, 820, 38, "Sign Out of This Kindle", "display", 28, INK, "left");
    b.text_wrap(
        MARGIN,
        1128,
        820,
        60,
        "Clears your sign-in from this Kindle. Your Hinge profile, likes, and matches remain untouched.",
        "sans",
        18,
        MUTED,
        "left",
        2,
    );
    b.ink_outline_btn("auth:sign_out", 916, 1096, 300, 76, "Sign Out", 20);
    b.hairline(MARGIN, 1226, RIGHT_EDGE);
}

// ---------------- Shared Pager & Vitals Helpers ----------------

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

fn collect_primary_vitals(p: &PublicProfile) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    let height = if !p.height_display.trim().is_empty() {
        p.height_display.trim().to_string()
    } else if let Some(cm) = p.height_cm {
        format_height_cm(cm)
    } else {
        String::new()
    };
    if !height.is_empty() {
        rows.push(("HEIGHT", height));
    }
    let work = match (p.job_title.trim(), p.work.trim()) {
        ("", "") => String::new(),
        (j, "") => j.to_string(),
        ("", w) => w.to_string(),
        (j, w) if j.eq_ignore_ascii_case(w) => j.to_string(),
        (j, w) => format!("{j} at {w}"),
    };
    if !work.is_empty() {
        rows.push(("WORK", work));
    }
    if !p.school.trim().is_empty() {
        rows.push(("SCHOOL", p.school.trim().to_string()));
    }
    if !p.dating_intention.trim().is_empty() {
        rows.push(("INTENTIONS", p.dating_intention.trim().to_string()));
    }
    if !p.hometown.trim().is_empty() {
        rows.push(("HOMETOWN", p.hometown.trim().to_string()));
    }
    if !p.drinking.trim().is_empty() {
        rows.push(("DRINKING", p.drinking.trim().to_string()));
    }
    rows
}

fn collect_extended_vitals(p: &PublicProfile) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    if !p.hometown.trim().is_empty() {
        rows.push(("HOMETOWN", p.hometown.trim().to_string()));
    }
    if !p.drinking.trim().is_empty() {
        rows.push(("DRINKING", p.drinking.trim().to_string()));
    }
    if !p.smoking.trim().is_empty() {
        rows.push(("SMOKING", p.smoking.trim().to_string()));
    }
    if !p.religion.trim().is_empty() {
        rows.push(("BELIEFS", p.religion.trim().to_string()));
    }
    if !p.politics.trim().is_empty() {
        rows.push(("POLITICS", p.politics.trim().to_string()));
    }
    rows
}

fn collect_all_vitals(p: &PublicProfile) -> Vec<(&'static str, String)> {
    let mut rows = collect_primary_vitals(p);
    for (lbl, val) in collect_extended_vitals(p) {
        if !rows.iter().any(|(existing, _)| *existing == lbl) {
            rows.push((lbl, val));
        }
    }
    rows
}

fn plural_i32(n: i32, singular: &str, plural: &str) -> String {
    if n == 1 {
        format!("{n} {singular}")
    } else {
        format!("{n} {plural}")
    }
}

fn plural_usize(n: usize, singular: &str, plural: &str) -> String {
    if n == 1 {
        format!("{n} {singular}")
    } else {
        format!("{n} {plural}")
    }
}

fn push_remaining_profile_photos(out: &mut Vec<String>, p: &PublicProfile, current_page: usize) {
    for ph in p
        .photos
        .iter()
        .skip(current_page + 1)
        .chain(p.photos.iter().take(current_page))
    {
        let u = ph.url.trim();
        if !u.is_empty() {
            out.push(u.to_string());
        }
    }
}

fn push_nth_photo(out: &mut Vec<String>, p: &PublicProfile, n: usize) {
    if let Some(u) = p
        .photos
        .iter()
        .map(|ph| ph.url.trim())
        .filter(|u| !u.is_empty())
        .nth(n)
    {
        out.push(u.to_string());
    }
}

fn remote_asset_key(prefix: &str, url: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in url.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{prefix}_{:012x}", hash & 0xffff_ffff_ffff)
}

fn format_relative_time(ts_ms: i64, now_ms: i64) -> String {
    if ts_ms <= 0 {
        return String::new();
    }
    if now_ms <= ts_ms {
        return "Just now".to_string();
    }
    let diff_secs = (now_ms - ts_ms) / 1000;
    if diff_secs < 60 {
        "Just now".to_string()
    } else if diff_secs < 3600 {
        format!("{}m ago", diff_secs / 60)
    } else if diff_secs < 86_400 {
        format!("{}h ago", diff_secs / 3600)
    } else if diff_secs < 86_400 * 14 {
        format!("{}d ago", diff_secs / 86_400)
    } else {
        format!("{}w ago", diff_secs / (86_400 * 7))
    }
}
