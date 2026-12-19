//! Calm Editorial E-Ink UI renderer for `calico.spotify` v0.3.0.
//!
//! Design language (1264x1680 Kindle Paperwhite 6, 300 PPI E-Ink):
//! - Pure white paper (`#FFFFFF`), generous whitespace, hairline rules instead of nested boxes.
//! - Real Floyd-Steinberg dithered Spotify cover artwork via `ScreenView.remote_assets` + `BlitAsset`
//!   with 24-slot `__prefetch__*` lookahead for 0ms artwork on track skip and page turns.
//! - `anim_frames: 0` everywhere — calm, static, ghost-free E-Ink.
//! - Pure antialiased `tiny_skia` vector iconography (Play/Pause, Skip, Shuffle, Repeat, Heart,
//!   Volume, Speaker, Soundwave, Podcast mic) with zero crude gimmicks or developer jargon.
//! - Whole-row tappable lists, devices, and modals; non-overlapping HitRegions >= 48x48;
//!   all commands strictly within [0..1264, 0..1680].

use crate::api::ApiConfig;
use crate::demo;
use crate::lyrics::active_line_index;
use crate::state::{
    format_followers, format_ms, AppState, DrillKind, LibraryTab, LyricSize, QueueTab, RepeatMode,
    Screen, SearchFilter, SleepTimer, TimeRange, PROGRESS_BAR_W, PROGRESS_BAR_X, PROGRESS_BAR_Y,
    VOLUME_BAR_W, VOLUME_BAR_X, VOLUME_BAR_Y,
};
use serde::Serialize;
use std::collections::BTreeMap;

pub const CANVAS_W: u16 = 1264;
pub const CANVAS_H: u16 = 1680;

pub const INK: u8 = 0;
pub const DARK: u8 = 34;
pub const MID: u8 = 102;
pub const MUTED: u8 = 119;
pub const LIGHT_RULE: u8 = 204;
pub const SOFT: u8 = 221;
pub const PARCHMENT: u8 = 238;
pub const PAPER: u8 = 255;

const MARGIN: i16 = 48;
const RIGHT_EDGE: i16 = 1216;
const CONTENT_W: u16 = 1168;
const MAX_REMOTE_ASSETS: usize = 24;

pub fn centered_y(box_y: i16, box_h: u16, font_size: u8) -> i16 {
    box_y + (box_h as i16 / 2) - ((font_size as i16 * 72 + 50) / 100)
}

fn remote_asset_key(prefix: &str, url: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in url.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{prefix}_{:012x}", hash & 0xffff_ffff_ffff)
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

struct Builder {
    cmds: Vec<CanvasCmd>,
    remote_assets: BTreeMap<String, String>,
    prefetch_slot: usize,
}

impl Builder {
    fn new() -> Self {
        Self {
            cmds: Vec::with_capacity(220),
            remote_assets: BTreeMap::new(),
            prefetch_slot: 0,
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

    fn blit_remote(&mut self, prefix: &str, url: &str, x: i16, y: i16, w: u16, h: u16) -> bool {
        let trimmed = url.trim();
        if trimmed.is_empty() || !trimmed.starts_with("https://") {
            return false;
        }
        let key = remote_asset_key(prefix, trimmed);
        if !self.remote_assets.contains_key(&key) && self.remote_assets.len() >= MAX_REMOTE_ASSETS {
            return false;
        }
        self.remote_assets.insert(key.clone(), trimmed.to_string());
        self.cmds.push(CanvasCmd::BlitAsset {
            asset: key,
            src_x: 0,
            src_y: 0,
            src_w: 0,
            src_h: 0,
            dst_x: x,
            dst_y: y,
            dst_w: w,
            dst_h: h,
            flip_x: false,
            tile: false,
            frame_stride_x: 0,
            frame_count: 0,
            scroll_x_per_frame: 0,
            bob_y_px: 0,
        });
        true
    }

    fn prefetch_urls(&mut self, urls: impl IntoIterator<Item = String>) {
        for raw in urls {
            if self.remote_assets.len() >= MAX_REMOTE_ASSETS {
                break;
            }
            let trimmed = raw.trim();
            if trimmed.is_empty() || !trimmed.starts_with("https://") {
                continue;
            }
            if self.remote_assets.values().any(|existing| existing == trimmed) {
                continue;
            }
            let key = format!("__prefetch__{}", self.prefetch_slot);
            self.remote_assets.insert(key, trimmed.to_string());
            self.prefetch_slot += 1;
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
        self.fill(x, y, w, h, if solid { INK } else { PARCHMENT });
        self.text(
            x + 8,
            centered_y(y, h, size),
            w.saturating_sub(16),
            (size as u16) + 12,
            label,
            "sans",
            size,
            if solid { PAPER } else { INK },
            "center",
        );
        self.hit(id, x, y, w, h, label);
    }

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
            self.fill(x + 16, y + h as i16 - 4, w.saturating_sub(32), 4, INK);
        }
        self.hit(id, x, y, w, h, label);
    }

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

    fn finish(self) -> (PluginCanvas, BTreeMap<String, String>) {
        (
            PluginCanvas {
                width: CANVAS_W,
                height: CANVAS_H,
                background: PAPER,
                anim_frames: 0,
                commands: self.cmds,
            },
            self.remote_assets,
        )
    }
}

// ---------------- Antialiased Vector Iconography ----------------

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
            b.circle(cx, cy, (sz * 9 / 24).max(4) as u16, gray, false, 2);
            b.circle(cx, cy, (sz * 3 / 24).max(2) as u16, gray, true, 1);
        }
        NavIcon::Library => {
            b.fill(x + p(3), y + p(4), p(4).max(2) as u16, p(16).max(4) as u16, gray);
            b.fill(x + p(9), y + p(3), p(4).max(2) as u16, p(17).max(4) as u16, gray);
            b.line(x + p(16), y + p(5), x + p(20), y + p(19), 3, gray);
            b.line(x + p(2), y + p(21), x + p(22), y + p(21), 2, gray);
        }
        NavIcon::Search => {
            b.circle(x + p(10), y + p(10), (sz * 6 / 24).max(3) as u16, gray, false, 2);
            b.line(x + p(15), y + p(15), x + p(21), y + p(21), 3, gray);
        }
        NavIcon::Lyrics => {
            b.stroke(x + p(3), y + p(4), p(18).max(8) as u16, p(16).max(8) as u16, 2, gray);
            b.line(x + p(7), y + p(9), x + p(17), y + p(9), 2, gray);
            b.line(x + p(7), y + p(13), x + p(17), y + p(13), 2, gray);
            b.line(x + p(7), y + p(17), x + p(13), y + p(17), 2, gray);
        }
        NavIcon::Queue => {
            b.line(x + p(3), y + p(6), x + p(16), y + p(6), 2, gray);
            b.line(x + p(3), y + p(12), x + p(21), y + p(12), 2, gray);
            b.line(x + p(3), y + p(18), x + p(21), y + p(18), 2, gray);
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
        [
            x + (vx * i32::from(sz) / 24) as i16,
            y + (vy * i32::from(sz) / 24) as i16,
        ]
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

fn vec_volume(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8, muted: bool) {
    let p = |v: i32| (v * i32::from(sz) / 24) as i16;
    b.fill(x + p(3), y + p(9), p(5).max(2) as u16, p(6).max(3) as u16, gray);
    b.poly(
        vec![
            [x + p(7), y + p(9)],
            [x + p(13), y + p(4)],
            [x + p(13), y + p(20)],
            [x + p(7), y + p(15)],
        ],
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

fn draw_podcast_emblem(b: &mut Builder, cx: i16, cy: i16, scale: i16, bg: u8) {
    let s = |v: i32| (v * i32::from(scale) / 100) as i16;
    let r_yoke = s(46).max(10) as u16;
    let r_cap = s(28).max(6) as u16;
    let t = if scale >= 70 { 5 } else { 2 };
    b.circle(cx, cy + s(12), r_yoke, INK, false, t);
    b.fill(
        cx - s(54),
        cy - s(42),
        (s(54) * 2).max(12) as u16,
        s(48).max(10) as u16,
        bg,
    );
    b.line(cx, cy + s(58), cx, cy + s(86), t, INK);
    b.line(cx - s(30), cy + s(86), cx + s(30), cy + s(86), t, INK);
    b.circle(cx, cy - s(32), r_cap, INK, true, 1);
    b.circle(cx, cy + s(10), r_cap, INK, true, 1);
    b.fill(
        cx - r_cap as i16,
        cy - s(32),
        r_cap * 2,
        s(42).max(8) as u16,
        INK,
    );
    let gt = if scale >= 70 { 4 } else { 2 };
    for gy in [cy - s(32), cy - s(18), cy - s(4)] {
        b.line(cx - s(14), gy, cx + s(14), gy, gt, bg);
    }
}

fn draw_soundwave_emblem(b: &mut Builder, cx: i16, cy: i16, scale: i16) {
    let s = |v: i32| (v * i32::from(scale) / 100) as i16;
    if scale >= 80 {
        b.circle(cx, cy, s(128).max(16) as u16, SOFT, false, 1);
        b.circle(cx, cy, s(108).max(14) as u16, LIGHT_RULE, false, 1);
    } else {
        b.circle(cx, cy, s(104).max(14) as u16, LIGHT_RULE, false, 1);
    }
    b.circle(cx, cy, s(88).max(12) as u16, INK, true, 1);
    let heights = [26i32, 56, 86, 52, 30];
    let step = s(22).max(6);
    let bar_w = s(8).max(3) as u16;
    let half_w = (bar_w / 2) as i16;
    let start_x = cx - step * 2;
    for (i, h) in heights.iter().enumerate() {
        let bh = s(*h).max(6);
        let bx = start_x + (i as i16) * step - half_w;
        b.fill(bx, cy - bh / 2, bar_w, bh as u16, PAPER);
    }
}

fn cover_initial(label: &str) -> String {
    label
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "♪".into())
}

fn draw_cover_thumb(
    b: &mut Builder,
    prefix: &str,
    image_url: &str,
    fallback_title: &str,
    is_podcast: bool,
    x: i16,
    y: i16,
    size: u16,
) {
    b.fill(x, y, size, size, PARCHMENT);
    if is_podcast {
        draw_podcast_emblem(
            b,
            x + size as i16 / 2,
            y + size as i16 / 2 - 2,
            (size as i16 * 40 / 100).max(24),
            PARCHMENT,
        );
    } else {
        let font_px = if size >= 80 { 34 } else { 22 };
        let initial = cover_initial(fallback_title);
        b.text(
            x,
            centered_y(y, size, font_px),
            size,
            (font_px as u16) + 14,
            initial,
            "display",
            font_px,
            DARK,
            "center",
        );
    }
    b.blit_remote(prefix, image_url, x, y, size, size);
    b.stroke(x, y, size, size, 1, LIGHT_RULE);
}

// ---------------- Entry Point ----------------

pub fn render_view(state: &AppState, cfg: &ApiConfig, now_ms: i64) -> ScreenView {
    if state.screen == Screen::Setup && (state.phone_qr_open || state.qr_handoff_open) {
        return render_qr_handoff(state);
    }

    let (page, total_pages) = state.active_page_and_total();
    let mode_badge = state.connection_mode_label(cfg);
    let signed_in = state.is_live(cfg);

    if state.screen == Screen::Setup && !signed_in && !state.demo_mode {
        let mut b = Builder::new();
        draw_signed_out_welcome(&mut b, state);
        let (canvas, remote_assets) = b.finish();
        return ScreenView {
            title: "Spotify".into(),
            subtitle: Some("Welcome".into()),
            search_bar: None,
            status_banner: None,
            qr_handoff: None,
            full_canvas: true,
            canvas: Some(canvas),
            items: Vec::new(),
            actions: Vec::new(),
            page,
            total_pages,
            remote_assets,
        };
    }

    let mut b = Builder::new();
    let screen_title = match state.screen {
        Screen::NowPlaying => "Spotify",
        Screen::Lyrics => "Lyrics",
        Screen::Library => "Library",
        Screen::Search => "Search",
        Screen::Queue => "Queue",
        Screen::Devices => "Speakers",
        Screen::Setup => "Account",
    };

    draw_header(&mut b, screen_title, mode_badge, state.screen);
    draw_status_line(&mut b, state);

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
            Screen::Setup => draw_account_screen(&mut b, state, cfg),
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

    let (canvas, remote_assets) = b.finish();
    ScreenView {
        title: "Spotify".into(),
        subtitle: Some(friendly_mode_label(mode_badge).into()),
        search_bar,
        status_banner: None,
        qr_handoff: None,
        full_canvas: true,
        canvas: Some(canvas),
        items: Vec::new(),
        actions: Vec::new(),
        page,
        total_pages,
        remote_assets,
    }
}

fn friendly_mode_label(mode_badge: &str) -> &'static str {
    match mode_badge {
        "LIVE" => "Connected",
        "BRIDGE" => "Custom Server",
        "SIGNED OUT" => "Not Connected",
        _ => "Sample",
    }
}

// ---------------- Calm Editorial Chrome ----------------

fn draw_header(b: &mut Builder, title: &str, mode_badge: &str, active: Screen) {
    b.fill(0, 0, CANVAS_W, 96, PAPER);

    b.quiet_btn("__close_plugin__", MARGIN, 20, 136, 56, "← Apps", 18);

    b.text(208, 18, 420, 44, title, "display", 32, INK, "left");
    let is_live = mode_badge == "LIVE" || mode_badge == "BRIDGE";
    if is_live {
        b.fill(208, 69, 8, 8, INK);
        b.text(224, 62, 260, 22, "CONNECTED", "mono", 12, DARK, "left");
    } else {
        b.fill(208, 62, 80, 22, PARCHMENT);
        b.text(208, 64, 80, 20, "SAMPLE", "mono", 12, MUTED, "center");
    }

    draw_header_icon_btn(b, "sync_now", 736, 20, 102, 56, NavIcon::Sync, "Sync", false);
    draw_header_icon_btn(
        b,
        "nav:devices",
        850,
        20,
        136,
        56,
        NavIcon::Devices,
        "Speakers",
        active == Screen::Devices,
    );
    draw_header_icon_btn(
        b,
        "nav:setup",
        998,
        20,
        126,
        56,
        NavIcon::Account,
        "Account",
        active == Screen::Setup,
    );
    b.quiet_btn("__quick_settings__", 1136, 20, 80, 56, "Light", 16);

    b.line(MARGIN, 95, RIGHT_EDGE, 95, 2, INK);
}

#[allow(clippy::too_many_arguments)]
fn draw_header_icon_btn(
    b: &mut Builder,
    id: &str,
    x: i16,
    y: i16,
    w: u16,
    h: u16,
    icon: NavIcon,
    label: &str,
    active: bool,
) {
    if active {
        b.fill(x, y, w, h, INK);
    } else {
        b.fill(x, y, w, h, PAPER);
        b.stroke(x, y, w, h, 1, LIGHT_RULE);
    }
    let fg = if active { PAPER } else { DARK };
    draw_nav_icon(b, icon, x + 14, y + (h as i16 - 22) / 2, 22, fg);
    b.text(
        x + 42,
        centered_y(y, h, 16),
        w.saturating_sub(50),
        24,
        label,
        "sans",
        16,
        fg,
        "left",
    );
    b.hit(id, x, y, w, h, label);
}

fn draw_status_line(b: &mut Builder, state: &AppState) {
    if !state.last_error.is_empty() {
        b.fill(MARGIN, 106, CONTENT_W, 42, PARCHMENT);
        b.fill(MARGIN, 106, 4, 42, INK);
        b.text(
            MARGIN + 18,
            centered_y(106, 42, 16),
            CONTENT_W - 36,
            26,
            state.last_error.as_str(),
            "sans",
            16,
            INK,
            "left",
        );
    } else if !state.status_message.is_empty() {
        b.text(
            MARGIN,
            centered_y(106, 42, 15),
            CONTENT_W,
            26,
            state.status_message.as_str(),
            "sans",
            15,
            MUTED,
            "left",
        );
    }
}

fn draw_bottom_dock(b: &mut Builder, active: Screen) {
    b.hairline(MARGIN, 1536, RIGHT_EDGE);
    let tabs = [
        (Screen::NowPlaying, "nav:now_playing", "Playing", NavIcon::Playing),
        (Screen::Library, "nav:library", "Library", NavIcon::Library),
        (Screen::Search, "nav:search", "Search", NavIcon::Search),
        (Screen::Lyrics, "nav:lyrics", "Lyrics", NavIcon::Lyrics),
        (Screen::Queue, "nav:queue", "Queue", NavIcon::Queue),
    ];
    let tab_w: i16 = 232;
    let y: i16 = 1538;
    let h: u16 = 114;
    for (i, (scr, id, label, icon)) in tabs.iter().enumerate() {
        let x = 52 + (i as i16) * tab_w;
        let is_active = *scr == active;
        if is_active {
            b.fill(x + 56, y, (tab_w - 112) as u16, 4, INK);
        }
        let fg = if is_active { INK } else { MUTED };
        draw_nav_icon(b, *icon, x + (tab_w - 34) / 2, y + 24, 34, if is_active { INK } else { MID });
        b.text(x + 8, y + 68, (tab_w - 16) as u16, 26, *label, "sans", 17, fg, "center");
        b.hit(*id, x, y, tab_w as u16, h, *label);
    }
}

// ---------------- Screen 1: Iconic Centered Now Playing ----------------

fn draw_now_playing(b: &mut Builder, state: &AppState, now_ms: i64) {
    let track = state.current_track.as_ref();
    let is_ep = track.is_some_and(|t| t.is_episode);
    let pos_ms = state.estimated_progress_ms(now_ms);
    let dur_ms = track.map(|t| t.duration_ms).unwrap_or(0);

    // 1. Centered 480x480 museum-grade cover art (zero HitRegion so swipes skip cleanly!)
    let art_x: i16 = 392;
    let art_y: i16 = 168;
    let art_sz: u16 = 480;
    let art_url = track.map(|t| t.image_url.trim()).unwrap_or("");
    let has_art = art_url.starts_with("https://");

    b.fill(art_x, art_y, art_sz, art_sz, if has_art { PARCHMENT } else { PAPER });
    if is_ep {
        let bg = if has_art { PARCHMENT } else { PAPER };
        draw_podcast_emblem(b, art_x + 240, art_y + 224, 100, bg);
        let cap = track
            .map(|t| {
                if !t.show_name.is_empty() {
                    t.show_name.to_uppercase()
                } else {
                    "EPISODE".into()
                }
            })
            .unwrap_or_else(|| "EPISODE".into());
        b.text(art_x + 36, art_y + 422, art_sz - 72, 24, cap, "mono", 13, MID, "center");
    } else {
        let initial = track
            .map(|t| cover_initial(&t.name))
            .unwrap_or_else(|| "♪".into());
        b.circle(art_x + 240, art_y + 222, 114, LIGHT_RULE, false, 1);
        b.circle(art_x + 240, art_y + 222, 96, INK, true, 1);
        b.text(art_x + 144, art_y + 174, 192, 96, initial, "display", 72, PAPER, "center");
        let foot = track
            .map(|t| {
                if !t.album.is_empty() {
                    t.album.to_uppercase()
                } else {
                    "SPOTIFY".into()
                }
            })
            .unwrap_or_else(|| "SPOTIFY".into());
        b.text(art_x + 36, art_y + 422, art_sz - 72, 24, foot, "mono", 13, MID, "center");
    }
    if has_art {
        b.blit_remote("remote:np_art", art_url, art_x, art_y, art_sz, art_sz);
    }
    b.stroke(art_x, art_y, art_sz, art_sz, 2, INK);

    // Preload next 8 queue covers + top playlists/liked/albums for 0ms artwork on skip/tab switch.
    let mut prefetch: Vec<String> = Vec::with_capacity(23);
    for q in state.queue_items.iter().take(8) {
        if !q.track.image_url.is_empty() {
            prefetch.push(q.track.image_url.clone());
        }
    }
    for pl in state.playlists.iter().take(6) {
        if !pl.image_url.is_empty() {
            prefetch.push(pl.image_url.clone());
        }
    }
    for tr in state.liked_tracks.iter().take(5) {
        if !tr.image_url.is_empty() {
            prefetch.push(tr.image_url.clone());
        }
    }
    for alb in state.albums.iter().take(4) {
        if !alb.image_url.is_empty() {
            prefetch.push(alb.image_url.clone());
        }
    }
    b.prefetch_urls(prefetch);

    // 2. Editorial Track Identity + pure vector Heart toggle
    let title = track.map(|t| t.name.as_str()).unwrap_or("Nothing playing");
    let artist = track
        .map(|t| {
            if t.artists.is_empty() {
                "Choose a song from Library or Search"
            } else {
                t.artists.as_str()
            }
        })
        .unwrap_or("Open Library or Search to start listening");
    let album_meta = track
        .map(|t| {
            let mut s = if is_ep && !t.show_name.is_empty() {
                t.show_name.clone()
            } else {
                t.album.clone()
            };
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

    let title_w: u16 = if is_ep { 1088 } else { 980 };
    b.text_wrap(88, 676, title_w, 96, title, "display", 38, INK, "left", 2);
    b.text(88, 776, 980, 32, artist, "sans", 24, DARK, "left");
    if !album_meta.is_empty() {
        b.text(88, 814, 980, 26, album_meta, "serif", 18, MID, "left");
    }

    if !is_ep && track.is_some() {
        vec_heart(b, 1118, 702, 40, if state.current_liked { INK } else { MID }, state.current_liked);
        b.hit(
            "ctl:like",
            1100,
            684,
            76,
            76,
            if state.current_liked { "Remove from Liked Songs" } else { "Save to Liked Songs" },
        );
    }

    // 3. Full-Width Tactile Scrubber (ZERO HitRegion — handled via CanvasTap)
    let bx = PROGRESS_BAR_X as i16;
    let by = PROGRESS_BAR_Y as i16;
    let bw = PROGRESS_BAR_W;

    b.fill(bx, by, bw, 6, SOFT);
    let fill_w = if dur_ms > 0 {
        ((pos_ms.min(dur_ms) * u64::from(bw)) / dur_ms) as u16
    } else {
        0
    };
    if fill_w > 0 {
        b.fill(bx, by, fill_w, 6, INK);
    }
    let knob_x = (bx + fill_w as i16).clamp(bx + 12, bx + bw as i16 - 12);
    b.circle(knob_x, by + 3, 12, PAPER, true, 1);
    b.circle(knob_x, by + 3, 12, INK, false, 3);

    b.text(bx, 898, 120, 24, format_ms(pos_ms), "mono", 16, INK, "left");
    b.text(bx + bw as i16 - 120, 898, 120, 24, format_ms(dur_ms), "mono", 16, MUTED, "right");
    let center_hint = if state.sleep_timer != SleepTimer::Off {
        format!("Sleep {}  ·  Swipe to skip", state.sleep_remaining_label(now_ms))
    } else if !state.is_playing && track.is_some() {
        "Paused  ·  Swipe to skip".into()
    } else {
        "Swipe to skip".into()
    };
    b.text(bx + 140, 898, bw - 280, 24, center_hint, "mono", 14, MUTED, "center");

    // 4. Pure Floating Transport Row (zero boxed rectangles around side controls!)
    vec_shuffle(b, 116, 1002, 32, if state.shuffle { INK } else { MID });
    if state.shuffle {
        b.circle(132, 1052, 4, INK, true, 1);
    }
    b.hit("ctl:shuffle", 88, 978, 88, 88, "Shuffle");

    if is_ep {
        vec_rw(b, 333, 988, 46, INK);
        b.text(296, 1042, 120, 22, "−15s", "mono", 14, DARK, "center");
        b.hit("ctl:back15", 296, 970, 120, 104, "Back 15 seconds");
    } else {
        vec_prev(b, 333, 999, 46, INK);
        b.hit("ctl:prev", 296, 970, 120, 104, "Previous track");
    }

    b.circle(632, 1022, 66, INK, true, 1);
    if state.is_playing {
        vec_pause(b, 607, 997, 50, PAPER);
    } else {
        vec_play(b, 611, 997, 50, PAPER);
    }
    b.hit("ctl:toggle", 562, 952, 140, 140, if state.is_playing { "Pause" } else { "Play" });

    if is_ep {
        vec_ff(b, 885, 988, 46, INK);
        b.text(848, 1042, 120, 22, "+30s", "mono", 14, DARK, "center");
        b.hit("ctl:fwd15", 848, 970, 120, 104, "Forward 30 seconds");
    } else {
        vec_next(b, 885, 999, 46, INK);
        b.hit("ctl:next", 848, 970, 120, 104, "Next track");
    }

    vec_repeat(
        b,
        1116,
        1002,
        32,
        if state.repeat != RepeatMode::Off { INK } else { MID },
        state.repeat == RepeatMode::Track,
    );
    if state.repeat != RepeatMode::Off {
        b.circle(1132, 1052, 4, INK, true, 1);
    }
    b.hit("ctl:repeat", 1088, 978, 88, 88, "Repeat");

    // 5. Clean Tactile Volume Bar (ZERO HitRegion over slider — handled via CanvasTap)
    let muted = state.volume_percent == 0;
    vec_volume(b, 106, 1143, 28, if muted { INK } else { DARK }, muted);
    b.hit("ctl:mute", 88, 1126, 64, 64, if muted { "Unmute" } else { "Mute" });

    vec_minus(b, 200, 1157, 10, DARK);
    b.hit("ctl:vol_down", 168, 1126, 64, 64, "Volume down");

    let vx = VOLUME_BAR_X as i16;
    let vy = VOLUME_BAR_Y as i16;
    let vw = VOLUME_BAR_W;
    b.fill(vx, vy, vw, 6, SOFT);
    let vfill = ((u32::from(state.volume_percent) * u32::from(vw)) / 100) as u16;
    if vfill > 0 {
        b.fill(vx, vy, vfill, 6, INK);
    }
    let vknob = (vx + vfill as i16).clamp(vx + 11, vx + vw as i16 - 11);
    b.circle(vknob, vy + 3, 11, PAPER, true, 1);
    b.circle(vknob, vy + 3, 11, INK, false, 3);

    vec_plus(b, 1016, 1157, 10, DARK);
    b.hit("ctl:vol_up", 984, 1126, 64, 64, "Volume up");

    b.text(
        1064,
        1143,
        112,
        28,
        format!("{}%", state.volume_percent),
        "mono",
        18,
        if muted { MUTED } else { INK },
        "right",
    );

    // 6. Calm Speaker & Utility Bar
    b.hairline(88, 1208, 1176);

    let dev_label = state
        .active_device()
        .map(|d| d.name.clone())
        .unwrap_or_else(|| "Choose a speaker".into());
    b.fill(88, 1220, 528, 64, PARCHMENT);
    draw_nav_icon(b, NavIcon::Devices, 108, 1240, 24, DARK);
    b.text(144, centered_y(1220, 64, 18), 360, 28, dev_label, "sans", 18, INK, "left");
    b.text(512, centered_y(1220, 64, 14), 88, 22, "Switch ›", "mono", 14, MID, "right");
    b.hit("nav:devices", 88, 1220, 528, 64, "Switch speaker");

    let sleep_lbl = if state.sleep_timer == SleepTimer::Off {
        "Sleep".into()
    } else {
        format!("Sleep {}", state.sleep_remaining_label(now_ms))
    };
    if is_ep {
        b.pill_btn("ctl:prev", 640, 1220, 170, 64, "Prev Ep", false, 17);
        b.pill_btn("ctl:next", 822, 1220, 170, 64, "Next Ep", false, 17);
        b.pill_btn(
            "ctl:sleep",
            1004,
            1220,
            172,
            64,
            &sleep_lbl,
            state.sleep_timer != SleepTimer::Off,
            17,
        );
    } else {
        b.pill_btn("open:add_to_playlist", 640, 1220, 170, 64, "+ Playlist", false, 17);
        b.pill_btn("radio:current", 822, 1220, 170, 64, "Radio", false, 17);
        b.pill_btn(
            "ctl:sleep",
            1004,
            1220,
            172,
            64,
            &sleep_lbl,
            state.sleep_timer != SleepTimer::Off,
            17,
        );
    }

    // 7. Airy Lyrics & Up Next Footer
    b.hairline(88, 1304, 1176);
    b.line(632, 1324, 632, 1492, 1, LIGHT_RULE);

    b.text(88, 1326, 300, 22, "LYRICS", "mono", 13, MUTED, "left");
    b.text(476, 1326, 132, 22, "Open ›", "mono", 13, INK, "right");
    let (cur_line, nxt_line) = match &state.current_lyrics {
        Some(lyr) if !lyr.lines.is_empty() => {
            if let Some(idx) = active_line_index(&lyr.lines, pos_ms) {
                (
                    lyr.lines[idx].text.as_str(),
                    lyr.lines.get(idx + 1).map(|l| l.text.as_str()).unwrap_or(""),
                )
            } else {
                (
                    lyr.lines[0].text.as_str(),
                    lyr.lines.get(1).map(|l| l.text.as_str()).unwrap_or(""),
                )
            }
        }
        _ => ("Tap to load synced lyrics", "Tap any line to jump straight there"),
    };
    b.text_wrap(88, 1362, 520, 72, cur_line, "serif", 23, INK, "left", 2);
    if !nxt_line.is_empty() {
        b.text(88, 1444, 520, 28, nxt_line, "serif", 17, MUTED, "left");
    }
    b.hit("nav:lyrics", 88, 1316, 520, 188, "Open Lyrics");

    b.text(656, 1326, 300, 22, "UP NEXT", "mono", 13, MUTED, "left");
    b.text(1044, 1326, 132, 22, "Queue ›", "mono", 13, INK, "right");
    if let Some(next_item) = state.queue_items.first() {
        b.text(656, 1362, 520, 34, &next_item.track.name, "serif", 23, INK, "left");
        b.text(656, 1404, 520, 28, &next_item.track.artists, "sans", 17, MUTED, "left");
        b.text(
            656,
            1444,
            520,
            24,
            format_ms(next_item.track.duration_ms),
            "mono",
            14,
            MUTED,
            "left",
        );
    } else {
        b.text(656, 1368, 520, 32, "Nothing queued yet", "serif", 21, MUTED, "left");
    }
    b.hit("nav:queue", 656, 1316, 520, 188, "Open Queue");
}

// ---------------- Whole-Row Tappable Add-to-Playlist Modal ----------------

fn draw_add_to_playlist_modal(b: &mut Builder, state: &AppState) {
    b.fill(MARGIN, 168, CONTENT_W, 1336, PAPER);
    b.stroke(MARGIN, 168, CONTENT_W, 1336, 2, INK);
    let title = state
        .current_track
        .as_ref()
        .map(|t| format!("Add \"{}\" to playlist", t.name))
        .unwrap_or_else(|| "Add to playlist".into());
    b.text(84, 198, 900, 42, title, "display", 28, INK, "left");
    b.quiet_btn("modal:close", 1016, 190, 164, 58, "Cancel", 18);
    b.hairline(84, 268, 1180);

    if state.playlists.is_empty() {
        b.text(
            84,
            420,
            1096,
            44,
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
    let mut y: i16 = 286;
    for (off, pl) in state.playlists.iter().skip(start).take(per_page).enumerate() {
        let i = start + off;
        draw_cover_thumb(
            b,
            &format!("remote:row_{off}"),
            &pl.image_url,
            &pl.name,
            false,
            84,
            y + 38,
            72,
        );
        b.text(180, y + 36, 820, 36, &pl.name, "serif", 25, INK, "left");
        b.text(
            180,
            y + 80,
            820,
            24,
            format!("{} songs  ·  {}", pl.track_count, pl.owner),
            "mono",
            15,
            MUTED,
            "left",
        );
        b.text(1024, centered_y(y, 148, 17), 156, 26, "+ Add", "sans", 17, INK, "right");
        b.hit(format!("pl:add_cur:{i}"), 84, y + 4, 1096, 138, &pl.name);
        y += 148;
        b.hairline(84, y, 1180);
        y += 4;
    }

    b.prefetch_urls(
        state
            .playlists
            .iter()
            .skip(start + per_page)
            .take(10)
            .map(|p| p.image_url.clone()),
    );

    if total_pages > 1 {
        draw_pager_bar(b, "modal:prev", "modal:next", page, total_pages, 1414);
    }
}

// ---------------- Screen 2: Calm Lyrics Reader ----------------

fn draw_lyrics(b: &mut Builder, state: &AppState, now_ms: i64) {
    let track = state.current_track.as_ref();
    let pos_ms = state.estimated_progress_ms(now_ms);

    let hdr_title = track
        .map(|t| format!("{} — {}", t.name, t.artists))
        .unwrap_or_else(|| "Nothing playing".into());
    b.text(MARGIN, 174, 636, 36, hdr_title, "display", 26, INK, "left");
    let src_tag = match &state.current_lyrics {
        Some(l) if l.synced => "Synced lyrics  ·  Tap any line to jump",
        Some(l) if l.instrumental => "Instrumental",
        Some(_) => "Lyrics",
        None => "No lyrics loaded",
    };
    b.text(MARGIN, 214, 636, 22, src_tag, "mono", 14, MUTED, "left");

    b.chip("lyrics:size:s", 708, 176, 64, 52, "S", matches!(state.lyric_size, LyricSize::Small));
    b.chip("lyrics:size:m", 782, 176, 64, 52, "M", matches!(state.lyric_size, LyricSize::Medium));
    b.chip("lyrics:size:l", 856, 176, 64, 52, "L", matches!(state.lyric_size, LyricSize::Large));
    b.pill_btn("lyrics:follow", 936, 176, 128, 52, "Follow", false, 17);
    b.quiet_btn("lyrics:refresh", 1076, 176, 140, 52, "Refresh", 17);

    b.hairline(MARGIN, 250, RIGHT_EDGE);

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
            let mut y: i16 = 276;
            for (offset, line) in lyr.lines.iter().skip(start).take(per_page).enumerate() {
                let global_idx = start + offset;
                let is_active = active_idx == Some(global_idx);
                if y + row_h as i16 > 1352 {
                    break;
                }
                if is_active {
                    b.fill(MARGIN, y, CONTENT_W, row_h - 6, PARCHMENT);
                    b.fill(MARGIN, y, 4, row_h - 6, INK);
                }
                let ts_str = line.time_ms.map(format_ms).unwrap_or_else(|| "—".into());
                b.text(
                    MARGIN + 22,
                    centered_y(y, row_h - 6, 15),
                    96,
                    24,
                    ts_str,
                    "mono",
                    15,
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
    b.hairline(MARGIN, 1444, RIGHT_EDGE);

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
        b.underline_tab(
            id,
            MARGIN + (i as i16) * (tab_w + 4),
            168,
            tab_w as u16,
            60,
            label,
            *tab == active_tab,
            20,
        );
    }
    b.hairline(MARGIN, 230, RIGHT_EDGE);

    if state.drill_kind != DrillKind::None {
        b.quiet_btn("lib:back", MARGIN, 252, 132, 54, "← Back", 17);
        b.text(204, centered_y(252, 54, 24), 800, 36, &state.drill_title, "display", 26, INK, "left");
        if state.drill_kind != DrillKind::Show {
            b.pill_btn("lib:play_drill_all", 1030, 252, 186, 54, "Play All", true, 18);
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
        b.text(MARGIN, centered_y(252, 54, 16), 820, 26, pl_msg, "mono", 16, MUTED, "left");
        b.pill_btn("__search__:create_playlist", 960, 252, 256, 54, "+ New Playlist", true, 18);
    } else if state.library_tab == LibraryTab::Top {
        b.chip("lib:top_tracks", MARGIN, 254, 144, 50, "Songs", !state.top_show_artists);
        b.chip("lib:top_artists", 204, 254, 144, 50, "Artists", state.top_show_artists);
        b.chip("lib:range:short", 704, 254, 160, 50, "4 Weeks", state.top_range == TimeRange::ShortTerm);
        b.chip("lib:range:medium", 876, 254, 164, 50, "6 Months", state.top_range == TimeRange::MediumTerm);
        b.chip("lib:range:long", 1052, 254, 164, 50, "All Time", state.top_range == TimeRange::LongTerm);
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
        b.text(MARGIN, centered_y(252, 54, 16), 900, 26, msg, "mono", 16, MUTED, "left");
    }
    b.hairline(MARGIN, 322, RIGHT_EDGE);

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

    let mut y: i16 = 350;
    let mut prefetch: Vec<String> = Vec::new();
    match state.drill_kind {
        DrillKind::Playlist | DrillKind::Album | DrillKind::Radio => {
            for (off, tr) in state.drill_tracks.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_row(
                    b,
                    y,
                    &format!("remote:row_{off}"),
                    &tr.image_url,
                    &tr.name,
                    tr.is_episode,
                    &format!("{}. {}", idx + 1, tr.name),
                    &join_meta(&tr.artists, &tr.album),
                    &format_ms(tr.duration_ms),
                    &format!("drill:play:{idx}"),
                    Some((&format!("drill:q:{idx}"), "+ Queue")),
                    false,
                    None,
                );
                y += 176;
            }
            prefetch.extend(
                state
                    .drill_tracks
                    .iter()
                    .skip(start + per_page)
                    .take(12)
                    .map(|t| t.image_url.clone()),
            );
        }
        DrillKind::Show => {
            for (off, ep) in state.drill_episodes.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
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
                    &format!("remote:row_{off}"),
                    &ep.image_url,
                    &ep.name,
                    true,
                    &ep.name,
                    &join_meta(&ep.release_date, &format_ms(ep.duration_ms)),
                    &progress.as_ref().map(|p| p.1.clone()).unwrap_or_else(|| "Unplayed".into()),
                    &format!("ep:play:{idx}"),
                    None,
                    false,
                    progress.map(|p| p.0),
                );
                y += 176;
            }
            prefetch.extend(
                state
                    .drill_episodes
                    .iter()
                    .skip(start + per_page)
                    .take(12)
                    .map(|e| e.image_url.clone()),
            );
        }
        DrillKind::None => match state.library_tab {
            LibraryTab::Playlists => {
                for (off, pl) in state.playlists.iter().skip(start).take(per_page).enumerate() {
                    let idx = start + off;
                    draw_list_row(
                        b,
                        y,
                        &format!("remote:row_{off}"),
                        &pl.image_url,
                        &pl.name,
                        false,
                        &pl.name,
                        &join_meta(&pl.owner, &pl.description),
                        &format!("{} songs", pl.track_count),
                        &format!("pl:open:{idx}"),
                        Some((&format!("pl:play:{idx}"), "▶ Play")),
                        true,
                        None,
                    );
                    y += 176;
                }
                prefetch.extend(
                    state
                        .playlists
                        .iter()
                        .skip(start + per_page)
                        .take(12)
                        .map(|p| p.image_url.clone()),
                );
            }
            LibraryTab::Liked => {
                for (off, tr) in state.liked_tracks.iter().skip(start).take(per_page).enumerate() {
                    let idx = start + off;
                    draw_list_row(
                        b,
                        y,
                        &format!("remote:row_{off}"),
                        &tr.image_url,
                        &tr.name,
                        false,
                        &tr.name,
                        &join_meta(&tr.artists, &tr.album),
                        &format_ms(tr.duration_ms),
                        &format!("liked:play:{idx}"),
                        Some((&format!("liked:unlike:{idx}"), "Remove")),
                        false,
                        None,
                    );
                    y += 176;
                }
                prefetch.extend(
                    state
                        .liked_tracks
                        .iter()
                        .skip(start + per_page)
                        .take(12)
                        .map(|t| t.image_url.clone()),
                );
            }
            LibraryTab::Albums => {
                for (off, alb) in state.albums.iter().skip(start).take(per_page).enumerate() {
                    let idx = start + off;
                    draw_list_row(
                        b,
                        y,
                        &format!("remote:row_{off}"),
                        &alb.image_url,
                        &alb.name,
                        false,
                        &alb.name,
                        &join_meta(&alb.artist, &alb.year),
                        &format!("{} songs", alb.track_count),
                        &format!("alb:open:{idx}"),
                        Some((&format!("alb:play:{idx}"), "▶ Play")),
                        true,
                        None,
                    );
                    y += 176;
                }
                prefetch.extend(
                    state
                        .albums
                        .iter()
                        .skip(start + per_page)
                        .take(12)
                        .map(|a| a.image_url.clone()),
                );
            }
            LibraryTab::Podcasts => {
                for (off, show) in state.shows.iter().skip(start).take(per_page).enumerate() {
                    let idx = start + off;
                    draw_list_row(
                        b,
                        y,
                        &format!("remote:row_{off}"),
                        &show.image_url,
                        &show.name,
                        true,
                        &show.name,
                        &show.publisher,
                        &format!("{} episodes", show.episode_count),
                        &format!("show:open:{idx}"),
                        None,
                        true,
                        None,
                    );
                    y += 176;
                }
                prefetch.extend(
                    state
                        .shows
                        .iter()
                        .skip(start + per_page)
                        .take(12)
                        .map(|s| s.image_url.clone()),
                );
            }
            LibraryTab::Top => {
                if state.top_show_artists {
                    for (off, art) in state.top_artists.iter().skip(start).take(per_page).enumerate() {
                        let idx = start + off;
                        draw_list_row(
                            b,
                            y,
                            &format!("remote:row_{off}"),
                            &art.image_url,
                            &art.name,
                            false,
                            &format!("{}. {}", idx + 1, art.name),
                            &art.genres,
                            &format_followers(art.followers),
                            &format!("top_art:radio:{idx}"),
                            None,
                            true,
                            None,
                        );
                        y += 176;
                    }
                    prefetch.extend(
                        state
                            .top_artists
                            .iter()
                            .skip(start + per_page)
                            .take(12)
                            .map(|a| a.image_url.clone()),
                    );
                } else {
                    for (off, tr) in state.top_tracks.iter().skip(start).take(per_page).enumerate() {
                        let idx = start + off;
                        draw_list_row(
                            b,
                            y,
                            &format!("remote:row_{off}"),
                            &tr.image_url,
                            &tr.name,
                            false,
                            &format!("{}. {}", idx + 1, tr.name),
                            &join_meta(&tr.artists, &tr.album),
                            &format_ms(tr.duration_ms),
                            &format!("top_tr:play:{idx}"),
                            Some((&format!("top_tr:radio:{idx}"), "Radio")),
                            false,
                            None,
                        );
                        y += 176;
                    }
                    prefetch.extend(
                        state
                            .top_tracks
                            .iter()
                            .skip(start + per_page)
                            .take(12)
                            .map(|t| t.image_url.clone()),
                    );
                }
            }
        },
    }
    b.prefetch_urls(prefetch);

    draw_pager_bar(b, "lib:prev", "lib:next", page, total_pages, 1454);
}

// ---------------- Screen 4: Search & Reading Moods ----------------

fn draw_search(b: &mut Builder, state: &AppState) {
    b.fill(MARGIN, 168, CONTENT_W, 76, PAPER);
    b.stroke(MARGIN, 168, CONTENT_W, 76, 2, INK);
    draw_nav_icon(b, NavIcon::Search, 72, 192, 28, INK);
    let (txt, col) = if state.search_query.is_empty() {
        ("Search songs, albums, artists, playlists, podcasts...", MUTED)
    } else {
        (state.search_query.as_str(), INK)
    };
    b.text(122, centered_y(168, 76, 21), 936, 34, txt, "sans", 21, col, "left");
    b.text(1070, centered_y(168, 76, 15), 124, 24, "Type ›", "mono", 15, MID, "right");
    b.hit("__search__:spotify_search", MARGIN, 168, CONTENT_W, 76, "Search Spotify");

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
        b.chip(id, x, 266, 182, 52, f.label(), !moods_active && *f == state.search_filter);
    }
    b.chip("search:moods", 1022, 266, 194, 52, "Moods", moods_active);

    if moods_active {
        b.text(MARGIN, 350, 600, 26, "READING MOODS", "mono", 14, MUTED, "left");
        b.hairline(MARGIN, 382, RIGHT_EDGE);

        let moods = demo::reading_moods();
        for (i, mood) in moods.iter().enumerate() {
            let col_i = (i % 2) as i16;
            let row_i = (i / 2) as i16;
            let x = MARGIN + col_i * (568 + 32);
            let y = 406 + row_i * (204 + 24);
            b.fill(x, y, 568, 204, PARCHMENT);
            b.fill(x, y, 4, 204, INK);
            b.text(x + 32, y + 26, 400, 22, &mood.tag, "mono", 14, MUTED, "left");
            b.text(x + 32, y + 58, 504, 46, &mood.title, "display", 32, INK, "left");
            b.text_wrap(x + 32, y + 112, 504, 48, &mood.subtitle, "sans", 18, DARK, "left", 2);
            b.text(x + 32, y + 166, 504, 22, "Play mood ›", "mono", 14, INK, "right");
            b.hit(format!("search:mood:{}", mood.id), x, y, 568, 204, &mood.title);
        }

        if !state.recent_searches.is_empty() {
            b.text(MARGIN, 1112, 600, 26, "RECENT SEARCHES", "mono", 14, MUTED, "left");
            b.hairline(MARGIN, 1144, RIGHT_EDGE);
            for (i, q) in state.recent_searches.iter().take(6).enumerate() {
                let col_i = (i % 2) as i16;
                let row_i = (i / 2) as i16;
                let x = MARGIN + col_i * (568 + 32);
                let y = 1168 + row_i * 92;
                draw_nav_icon(b, NavIcon::Search, x + 8, y + 24, 24, MID);
                b.text(x + 48, centered_y(y, 72, 20), 500, 32, q, "sans", 20, INK, "left");
                b.hairline(x, y + 76, x + 568);
                b.hit(format!("search:recent:{i}"), x, y, 568, 72, q);
            }
        }
        return;
    }

    b.hairline(MARGIN, 342, RIGHT_EDGE);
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

    let mut y: i16 = 358;
    let mut prefetch: Vec<String> = Vec::new();
    match state.search_filter {
        SearchFilter::Track => {
            for (off, tr) in state.search_results.tracks.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_row(
                    b,
                    y,
                    &format!("remote:row_{off}"),
                    &tr.image_url,
                    &tr.name,
                    tr.is_episode,
                    &tr.name,
                    &join_meta(&tr.artists, &tr.album),
                    &format_ms(tr.duration_ms),
                    &format!("search:play_tr:{idx}"),
                    Some((&format!("search:q_tr:{idx}"), "+ Queue")),
                    false,
                    None,
                );
                y += 176;
            }
            prefetch.extend(
                state
                    .search_results
                    .tracks
                    .iter()
                    .skip(start + per_page)
                    .take(12)
                    .map(|t| t.image_url.clone()),
            );
        }
        SearchFilter::Album => {
            for (off, alb) in state.search_results.albums.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_row(
                    b,
                    y,
                    &format!("remote:row_{off}"),
                    &alb.image_url,
                    &alb.name,
                    false,
                    &alb.name,
                    &join_meta(&alb.artist, &alb.year),
                    &format!("{} songs", alb.track_count),
                    &format!("search:open_alb:{idx}"),
                    None,
                    true,
                    None,
                );
                y += 176;
            }
            prefetch.extend(
                state
                    .search_results
                    .albums
                    .iter()
                    .skip(start + per_page)
                    .take(12)
                    .map(|a| a.image_url.clone()),
            );
        }
        SearchFilter::Artist => {
            for (off, art) in state.search_results.artists.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_row(
                    b,
                    y,
                    &format!("remote:row_{off}"),
                    &art.image_url,
                    &art.name,
                    false,
                    &art.name,
                    &art.genres,
                    &format_followers(art.followers),
                    &format!("search:radio_art:{idx}"),
                    None,
                    true,
                    None,
                );
                y += 176;
            }
            prefetch.extend(
                state
                    .search_results
                    .artists
                    .iter()
                    .skip(start + per_page)
                    .take(12)
                    .map(|a| a.image_url.clone()),
            );
        }
        SearchFilter::Playlist => {
            for (off, pl) in state.search_results.playlists.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_row(
                    b,
                    y,
                    &format!("remote:row_{off}"),
                    &pl.image_url,
                    &pl.name,
                    false,
                    &pl.name,
                    &pl.owner,
                    &format!("{} songs", pl.track_count),
                    &format!("search:open_pl:{idx}"),
                    None,
                    true,
                    None,
                );
                y += 176;
            }
            prefetch.extend(
                state
                    .search_results
                    .playlists
                    .iter()
                    .skip(start + per_page)
                    .take(12)
                    .map(|p| p.image_url.clone()),
            );
        }
        SearchFilter::Show => {
            for (off, sh) in state.search_results.shows.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_row(
                    b,
                    y,
                    &format!("remote:row_{off}"),
                    &sh.image_url,
                    &sh.name,
                    true,
                    &sh.name,
                    &sh.publisher,
                    &format!("{} episodes", sh.episode_count),
                    &format!("search:open_show:{idx}"),
                    None,
                    true,
                    None,
                );
                y += 176;
            }
            prefetch.extend(
                state
                    .search_results
                    .shows
                    .iter()
                    .skip(start + per_page)
                    .take(12)
                    .map(|s| s.image_url.clone()),
            );
        }
    }
    b.prefetch_urls(prefetch);

    draw_pager_bar(b, "search:prev", "search:next", page, total_pages, 1454);
}

// ---------------- Screen 5: Queue & Recently Played ----------------

fn draw_queue(b: &mut Builder, state: &AppState) {
    b.underline_tab("q:tab:up_next", MARGIN, 168, 340, 60, "Up Next", state.queue_tab == QueueTab::UpNext, 21);
    b.underline_tab("q:tab:recent", 412, 168, 340, 60, "Recently Played", state.queue_tab == QueueTab::Recent, 21);
    b.quiet_btn("q:refresh", 1044, 170, 172, 54, "Refresh", 18);
    b.hairline(MARGIN, 230, RIGHT_EDGE);

    b.fill(MARGIN, 252, CONTENT_W, 74, PARCHMENT);
    let cur_art = state.current_track.as_ref().map(|t| t.image_url.as_str()).unwrap_or("");
    let cur_name = state.current_track.as_ref().map(|t| t.name.as_str()).unwrap_or("");
    let cur_ep = state.current_track.as_ref().is_some_and(|t| t.is_episode);
    draw_cover_thumb(b, "remote:q_np", cur_art, cur_name, cur_ep, 64, 265, 48);
    b.text(132, 264, 200, 20, "NOW PLAYING", "mono", 12, MUTED, "left");
    let cur = state
        .current_track
        .as_ref()
        .map(|t| format!("{} — {}", t.name, t.artists))
        .unwrap_or_else(|| "Nothing playing".into());
    b.text(132, 286, 860, 30, cur, "serif", 22, INK, "left");
    b.quiet_btn("nav:now_playing", 1028, 263, 168, 52, "Player ›", 17);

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

    let mut y: i16 = 350;
    let mut prefetch: Vec<String> = Vec::new();
    match state.queue_tab {
        QueueTab::UpNext => {
            for (off, item) in state.queue_items.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_row(
                    b,
                    y,
                    &format!("remote:row_{off}"),
                    &item.track.image_url,
                    &item.track.name,
                    item.track.is_episode,
                    &format!("{}. {}", idx + 1, item.track.name),
                    &join_meta(&item.track.artists, &item.track.album),
                    &format_ms(item.track.duration_ms),
                    &format!("q:play:{idx}"),
                    None,
                    false,
                    None,
                );
                y += 176;
            }
            prefetch.extend(
                state
                    .queue_items
                    .iter()
                    .skip(start + per_page)
                    .take(12)
                    .map(|q| q.track.image_url.clone()),
            );
        }
        QueueTab::Recent => {
            for (off, item) in state.recent_items.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_row(
                    b,
                    y,
                    &format!("remote:row_{off}"),
                    &item.track.image_url,
                    &item.track.name,
                    item.track.is_episode,
                    &item.track.name,
                    &join_meta(&item.track.artists, &item.track.album),
                    &format!("Played {}", item.played_at),
                    &format!("q:rec_play:{idx}"),
                    Some((&format!("q:rec_q:{idx}"), "+ Queue")),
                    false,
                    None,
                );
                y += 176;
            }
            prefetch.extend(
                state
                    .recent_items
                    .iter()
                    .skip(start + per_page)
                    .take(12)
                    .map(|r| r.track.image_url.clone()),
            );
        }
    }
    b.prefetch_urls(prefetch);

    draw_pager_bar(b, "q:prev", "q:next", page, total_pages, 1454);
}

// ---------------- Screen 6: Whole-Row Tappable Speakers ----------------

fn draw_devices(b: &mut Builder, state: &AppState) {
    b.text(MARGIN, 174, 820, 22, "SPEAKERS & DEVICES", "mono", 14, MUTED, "left");
    let summary = state
        .active_device()
        .map(|d| format!("Playing on {} ({}%)", d.name, d.volume_percent))
        .unwrap_or_else(|| "No active speaker found".into());
    b.text(MARGIN, 202, 860, 36, summary, "display", 26, INK, "left");
    b.quiet_btn("dev:refresh", 996, 178, 220, 56, "Refresh Devices", 17);
    b.hairline(MARGIN, 256, RIGHT_EDGE);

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

    let mut y: i16 = 288;
    for (off, dev) in state.devices.iter().skip(start).take(per_page).enumerate() {
        let idx = start + off;
        let card_h: u16 = 240;
        if dev.is_active {
            b.fill(MARGIN, y, CONTENT_W, card_h, PARCHMENT);
            b.fill(MARGIN, y, 4, card_h, INK);
        }

        let badge = if dev.is_active {
            format!("{}  ·  ACTIVE", dev.device_type.to_ascii_uppercase())
        } else if dev.is_restricted {
            format!("{}  ·  VOLUME LOCKED", dev.device_type.to_ascii_uppercase())
        } else {
            dev.device_type.to_ascii_uppercase()
        };
        b.text(80, y + 34, 540, 22, badge, "mono", 14, if dev.is_active { INK } else { MUTED }, "left");
        b.text(80, y + 68, 540, 44, &dev.name, "display", 30, INK, "left");

        let bar_w: u16 = 420;
        b.fill(80, y + 158, bar_w, 6, SOFT);
        let fill_w = ((u32::from(dev.volume_percent) * u32::from(bar_w)) / 100) as u16;
        if fill_w > 0 {
            b.fill(80, y + 158, fill_w, 6, if dev.is_restricted { MUTED } else { INK });
        }
        b.text(
            518,
            y + 144,
            90,
            30,
            format!("{}%", dev.volume_percent),
            "mono",
            18,
            if dev.is_restricted { MUTED } else { INK },
            "left",
        );

        // Whole left 600px of speaker card transfers playback!
        b.hit(format!("dev:transfer:{idx}"), MARGIN, y + 4, 600, 232, &dev.name);

        if dev.is_restricted {
            b.text(920, centered_y(y + 92, 64, 17), 264, 28, "Volume Locked", "sans", 17, MUTED, "right");
        } else {
            let status_txt = if dev.is_active { "Playing Here" } else { "Tap speaker to switch" };
            b.text(740, y + 36, 444, 24, status_txt, "mono", 14, if dev.is_active { INK } else { MUTED }, "right");

            b.fill(740, y + 118, 96, 64, PAPER);
            b.stroke(740, y + 118, 96, 64, 1, LIGHT_RULE);
            vec_minus(b, 740 + 48, y + 150, 9, DARK);
            b.hit(format!("dev:vdown:{idx}"), 740, y + 118, 96, 64, "Volume down");

            b.fill(852, y + 118, 96, 64, PAPER);
            b.stroke(852, y + 118, 96, 64, 1, LIGHT_RULE);
            vec_plus(b, 852 + 48, y + 150, 9, DARK);
            b.hit(format!("dev:vup:{idx}"), 852, y + 118, 96, 64, "Volume up");

            if dev.is_active {
                b.fill(976, y + 118, 208, 64, PAPER);
                b.stroke(976, y + 118, 208, 64, 1, INK);
                b.text(984, centered_y(y + 118, 64, 18), 192, 26, "Active", "sans", 18, INK, "center");
            } else {
                b.pill_btn(&format!("dev:transfer:{idx}"), 976, y + 118, 208, 64, "Play Here", true, 18);
            }
        }

        y += 240;
        b.hairline(MARGIN, y, RIGHT_EDGE);
        y += 24;
    }

    draw_pager_bar(b, "dev:prev", "dev:next", page, total_pages, 1454);
}

// ---------------- Shared Whole-Row List Item & Pager ----------------

#[allow(clippy::too_many_arguments)]
fn draw_list_row(
    b: &mut Builder,
    y: i16,
    asset_prefix: &str,
    image_url: &str,
    fallback_title: &str,
    is_podcast: bool,
    title: &str,
    subtitle: &str,
    badge: &str,
    primary_id: &str,
    secondary: Option<(&str, &str)>,
    show_chevron: bool,
    progress_pct: Option<u8>,
) {
    let h: u16 = 160;
    draw_cover_thumb(b, asset_prefix, image_url, fallback_title, is_podcast, MARGIN, y + 32, 96);

    let text_x: i16 = 168;
    let (row_hit_w, text_w, chev_x) = if secondary.is_some() {
        (912u16, if show_chevron { 744u16 } else { 784u16 }, 924i16)
    } else {
        (CONTENT_W, if show_chevron { 972u16 } else { 1044u16 }, 1172i16)
    };

    b.text(text_x, y + 24, text_w, 34, title, "serif", 25, INK, "left");
    b.text_wrap(text_x, y + 66, text_w, 46, subtitle, "sans", 18, DARK, "left", 2);
    let badge_w: u16 = if progress_pct.is_some() { 210 } else { 360 };
    b.text(text_x, y + 118, badge_w, 22, badge, "mono", 14, MUTED, "left");

    if let Some(pct) = progress_pct {
        let bx = 392i16;
        let bw = 280u16;
        b.fill(bx, y + 125, bw, 6, SOFT);
        let fw = ((u32::from(pct.min(100)) * u32::from(bw)) / 100) as u16;
        if fw > 0 {
            b.fill(bx, y + 125, fw, 6, INK);
        }
    }

    if show_chevron {
        b.text(chev_x, centered_y(y, h, 26), 28, 36, "›", "sans", 26, MUTED, "right");
    }

    b.hit(primary_id, MARGIN, y + 4, row_hit_w, 152, title);

    if let Some((sec_id, sec_lbl)) = secondary {
        b.pill_btn(sec_id, 996, y + 50, 220, 60, sec_lbl, false, 18);
    }

    b.hairline(MARGIN, y + h as i16, RIGHT_EDGE);
}

fn join_meta(a: &str, b: &str) -> String {
    let a = a.trim();
    let b = b.trim();
    match (a.is_empty(), b.is_empty()) {
        (true, true) => String::new(),
        (false, true) => a.to_string(),
        (true, false) => b.to_string(),
        (false, false) => format!("{a}  ·  {b}"),
    }
}

fn draw_pager_bar(
    b: &mut Builder,
    prev_id: &str,
    next_id: &str,
    page: usize,
    total_pages: usize,
    y: i16,
) {
    if total_pages <= 1 {
        return;
    }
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

// ---------------- Screen 7: Calm Full-Canvas Welcome, Account & Native QR ----------------

fn lyrics_saved_badge(count: usize) -> String {
    if count == 1 {
        "1 lyric saved".into()
    } else {
        format!("{count} lyrics saved")
    }
}

fn draw_signed_out_welcome(b: &mut Builder, state: &AppState) {
    b.fill(0, 0, CANVAS_W, CANVAS_H, PAPER);
    b.quiet_btn("__close_plugin__", MARGIN, 20, 136, 56, "← Apps", 18);
    b.quiet_btn("__quick_settings__", 1136, 20, 80, 56, "Light", 16);

    draw_soundwave_emblem(b, 632, 470, 100);

    b.text(132, 628, 1000, 68, "Spotify", "display", 56, INK, "center");
    b.text_wrap(
        252,
        716,
        760,
        76,
        "Control playback, browse your library, and read synced lyrics on E-Ink.",
        "serif",
        24,
        MID,
        "center",
        2,
    );
    b.hairline(532, 830, 732);

    b.pill_btn("auth:phone_qr", 352, 886, 560, 88, "Sign in with Phone (QR)", true, 22);
    b.quiet_btn("auth:enter_demo", 352, 1002, 560, 76, "Preview with Sample Music", 20);

    if !state.last_error.is_empty() {
        b.text(160, 1130, 944, 30, &state.last_error, "sans", 17, INK, "center");
    }
    b.text(
        160,
        1182,
        944,
        26,
        "Scan with your phone camera  ·  No passwords to type on Kindle",
        "mono",
        15,
        MUTED,
        "center",
    );
}

fn draw_account_screen(b: &mut Builder, state: &AppState, cfg: &ApiConfig) {
    let signed_in = state.is_live(cfg);
    let saved = lyrics_saved_badge(state.lyrics_cache.entries.len());

    if signed_in {
        let name = state
            .profile
            .as_ref()
            .filter(|p| p.id != "demo_reader" && !p.display_name.trim().is_empty())
            .map(|p| p.display_name.clone())
            .unwrap_or_else(|| "Spotify Listener".into());
        let plan_sub = match &state.profile {
            Some(p) if p.product.eq_ignore_ascii_case("premium") => {
                format!("Premium  ·  {}  ·  {}", p.country, saved)
            }
            Some(p) if p.id != "demo_reader" => {
                format!("{} plan  ·  Premium required for playback control", p.product)
            }
            _ => format!("Connected  ·  Region {}  ·  {}", cfg.market_code(), saved),
        };

        b.circle(124, 272, 56, INK, true, 1);
        b.text(68, 240, 112, 64, cover_initial(&name), "display", 46, PAPER, "center");
        b.text(216, 224, 960, 48, format!("Connected as {name}"), "display", 34, INK, "left");
        b.text(216, 282, 960, 32, plan_sub, "sans", 20, MID, "left");
        b.hairline(MARGIN, 376, RIGHT_EDGE);

        let mut y: i16 = 408;
        draw_account_row(
            b,
            y,
            "Open Player",
            "Return to Now Playing and playback controls",
            "›",
            "nav:now_playing",
        );
        y += 128;
        draw_account_row(
            b,
            y,
            "Refresh Account",
            "Verify your Spotify connection and update what's playing",
            "›",
            "auth:test",
        );
        y += 128;
        draw_account_row(
            b,
            y,
            "Clear Saved Lyrics",
            &format!("{saved} on this Kindle"),
            "Clear",
            "auth:clear_cache",
        );
        y += 128;
        draw_account_row(
            b,
            y,
            "Try Sample Preview",
            "Explore the interface with built-in sample music",
            "›",
            "auth:toggle_demo",
        );
        y += 128;
        draw_account_row(
            b,
            y,
            "Sign Out",
            "Disconnect your Spotify account from this Kindle",
            "Sign Out",
            "auth:disconnect",
        );
    } else {
        draw_soundwave_emblem(b, 124, 272, 60);
        b.text(216, 224, 960, 48, "Previewing Sample Music", "display", 34, INK, "left");
        b.text(
            216,
            282,
            960,
            32,
            format!("Connect your Spotify account to control your own music  ·  {saved}"),
            "sans",
            19,
            MID,
            "left",
        );
        b.pill_btn("auth:phone_qr", MARGIN, 376, 460, 76, "Sign in with Phone (QR)", true, 20);
        b.hairline(MARGIN, 484, RIGHT_EDGE);

        let mut y: i16 = 512;
        draw_account_row(
            b,
            y,
            "Open Player",
            "Keep browsing the sample player",
            "›",
            "nav:now_playing",
        );
        y += 128;
        draw_account_row(
            b,
            y,
            "Refresh Connection",
            "Check if Spotify sign-in has completed",
            "›",
            "auth:test",
        );
        y += 128;
        draw_account_row(
            b,
            y,
            "Clear Saved Lyrics",
            &format!("{saved} on this Kindle"),
            "Clear",
            "auth:clear_cache",
        );
    }
}

fn draw_account_row(
    b: &mut Builder,
    y: i16,
    title: &str,
    subtitle: &str,
    trailing: &str,
    action_id: &str,
) {
    let h: u16 = 112;
    b.text(MARGIN, y + 24, 920, 34, title, "serif", 26, INK, "left");
    b.text(MARGIN, y + 66, 920, 28, subtitle, "sans", 18, MUTED, "left");
    let tr_sz = if trailing == "›" { 28 } else { 18 };
    b.text(
        1016,
        centered_y(y, h, tr_sz),
        200,
        36,
        trailing,
        "sans",
        tr_sz,
        if trailing == "Sign Out" { INK } else { MID },
        "right",
    );
    b.hit(action_id, MARGIN, y, CONTENT_W, h, title);
    b.hairline(MARGIN, y + h as i16 + 8, RIGHT_EDGE);
}

fn render_qr_handoff(state: &AppState) -> ScreenView {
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
            remote_assets: BTreeMap::new(),
        };
    }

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
            remote_assets: BTreeMap::new(),
        };
    }

    let mut b = Builder::new();
    draw_signed_out_welcome(&mut b, state);
    let (canvas, remote_assets) = b.finish();
    ScreenView {
        title: "Spotify".into(),
        subtitle: Some("Welcome".into()),
        search_bar: None,
        status_banner: None,
        qr_handoff: None,
        full_canvas: true,
        canvas: Some(canvas),
        items: Vec::new(),
        actions: Vec::new(),
        page: 0,
        total_pages: 1,
        remote_assets,
    }
}
