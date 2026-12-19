//! Steve Jobs 300-DPI Editorial E-Ink UI renderer for `calico.spotify` v0.4.0.
//!
//! Designed for a physical 6.8" 300-DPI Kindle Paperwhite (`1264 × 1680` = `4.21" × 5.60"`):
//! - Absolute minimum font size: `22px` (`>= 24px` nearly everywhere; zero microprint!).
//! - True paperback typography: `76px` hero title, `54px` Now Playing title, `42px` header titles,
//!   `36px` list titles, `32/40/48px` Lyrics reader.
//! - Effortless `>= 72px` primary touch targets (68px Search filter chips), generous 4-row lists,
//!   3-card Speakers, pure white paper, hairline dividers, and zero nested box clutter.
//! - Real Floyd-Steinberg dithered Spotify cover artwork via `ScreenView.remote_assets` + `BlitAsset`
//!   with 24-slot `__prefetch__*` lookahead and `poll_interval_ms` live sync.
//! - `anim_frames: 0` everywhere — calm, static, ghost-free E-Ink.

use crate::api::ApiConfig;
use crate::demo;
use crate::lyrics::active_line_index;
use crate::state::{
    format_followers, format_ms, AppState, DrillKind, LibraryTab, LyricSize, QueueTab, RepeatMode,
    Screen, SearchFilter, SleepTimer, TimeRange, DEVICES_PER_PAGE, LIST_PER_PAGE, MODAL_PER_PAGE,
    PROGRESS_BAR_W, PROGRESS_BAR_X, PROGRESS_BAR_Y, VOLUME_BAR_W, VOLUME_BAR_X, VOLUME_BAR_Y,
};
use serde::Serialize;
use std::collections::BTreeMap;

pub const CANVAS_W: u16 = 1264;
pub const CANVAS_H: u16 = 1680;
pub const MIN_FONT_PX: u8 = 22;

pub const INK: u8 = 0;
pub const DARK: u8 = 34;
pub const MID: u8 = 96;
pub const MUTED: u8 = 112;
pub const LIGHT_RULE: u8 = 204;
pub const SOFT: u8 = 221;
pub const PARCHMENT: u8 = 238;
pub const PAPER: u8 = 255;

const MARGIN: i16 = 48;
const RIGHT_EDGE: i16 = 1216;
const CONTENT_W: u16 = 1168;
const NP_X: i16 = 64;
const NP_W: u16 = 1136;
const NP_RIGHT: i16 = 1200;
const ROW_H: i16 = 236;
const LIST_PAGER_Y: i16 = 1424;
const MAX_REMOTE_ASSETS: usize = 24;

/// Vertically centers single-line text using `calico-render`'s `line_height = size * 1.3`.
pub fn centered_y(box_y: i16, box_h: u16, font_size: u8) -> i16 {
    let lh = (i32::from(font_size) * 130 + 50) / 100;
    box_y + ((i32::from(box_h) - lh) / 2) as i16
}

fn single_line_h(font_size: u8) -> u16 {
    ((u16::from(font_size) * 140).div_ceil(100)).max(u16::from(font_size) + 10)
}

fn is_likely_multiline(text: &str, font_px: u8, max_w: u16) -> bool {
    let est_w: u32 = text
        .chars()
        .map(|c| match c {
            'i' | 'l' | 'I' | '!' | '.' | ',' | ':' | ';' | '\'' | ' ' => 28u32,
            'm' | 'w' | 'M' | 'W' => 86,
            c if c.is_uppercase() => 66,
            _ => 50,
        })
        .sum::<u32>()
        * u32::from(font_px)
        / 100;
    est_w > (u32::from(max_w) * 94) / 100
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll_interval_ms: Option<u32>,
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
        debug_assert!(size >= MIN_FONT_PX, "font size {size} < {MIN_FONT_PX}px floor");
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
        debug_assert!(size >= MIN_FONT_PX, "font size {size} < {MIN_FONT_PX}px floor");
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
            single_line_h(size),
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
            single_line_h(size),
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
            single_line_h(size),
            label,
            "sans",
            size,
            if active { INK } else { MID },
            "center",
        );
        if active {
            self.fill(x + 20, y + h as i16 - 5, w.saturating_sub(40), 5, INK);
        }
        self.hit(id, x, y, w, h, label);
    }

    #[allow(clippy::too_many_arguments)]
    fn chip(&mut self, id: &str, x: i16, y: i16, w: u16, h: u16, label: &str, active: bool, size: u8) {
        if active {
            self.fill(x, y, w, h, INK);
        } else {
            self.fill(x, y, w, h, PAPER);
            self.stroke(x, y, w, h, 1, LIGHT_RULE);
        }
        self.text(
            x + 6,
            centered_y(y, h, size),
            w.saturating_sub(12),
            single_line_h(size),
            label,
            "sans",
            size,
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

// ---------------- Bold 300-DPI Antialiased Vector Iconography ----------------

#[derive(Clone, Copy)]
enum NavIcon {
    Playing,
    Library,
    Search,
    Lyrics,
    Queue,
    Devices,
    Sync,
}

fn draw_nav_icon(b: &mut Builder, icon: NavIcon, x: i16, y: i16, sz: i16, gray: u8) {
    let cx = x + sz / 2;
    let cy = y + sz / 2;
    let p = |v: i32| -> i16 { (v * i32::from(sz) / 24) as i16 };
    let t: u8 = if sz >= 32 { 3 } else { 2 };
    match icon {
        NavIcon::Playing => {
            b.circle(cx, cy, (sz * 9 / 24).max(5) as u16, gray, false, t);
            b.circle(cx, cy, (sz * 3 / 24).max(2) as u16, gray, true, 1);
        }
        NavIcon::Library => {
            b.fill(x + p(3), y + p(4), p(4).max(3) as u16, p(16).max(5) as u16, gray);
            b.fill(x + p(9), y + p(3), p(4).max(3) as u16, p(17).max(5) as u16, gray);
            b.line(x + p(16), y + p(5), x + p(20), y + p(19), t.max(3), gray);
            b.line(x + p(2), y + p(21), x + p(22), y + p(21), t, gray);
        }
        NavIcon::Search => {
            b.circle(x + p(10), y + p(10), (sz * 6 / 24).max(4) as u16, gray, false, t);
            b.line(x + p(15), y + p(15), x + p(21), y + p(21), t + 1, gray);
        }
        NavIcon::Lyrics => {
            b.stroke(x + p(3), y + p(3), p(18).max(10) as u16, p(18).max(10) as u16, t, gray);
            b.line(x + p(7), y + p(8), x + p(17), y + p(8), t, gray);
            b.line(x + p(7), y + p(12), x + p(17), y + p(12), t, gray);
            b.line(x + p(7), y + p(16), x + p(13), y + p(16), t, gray);
        }
        NavIcon::Queue => {
            b.line(x + p(3), y + p(6), x + p(15), y + p(6), t, gray);
            b.line(x + p(3), y + p(12), x + p(21), y + p(12), t, gray);
            b.line(x + p(3), y + p(18), x + p(21), y + p(18), t, gray);
            b.poly(
                vec![[x + p(16), y + p(2)], [x + p(22), y + p(6)], [x + p(16), y + p(10)]],
                gray,
                true,
                1,
            );
        }
        NavIcon::Devices => {
            b.stroke(x + p(5), y + p(2), p(14).max(8) as u16, p(20).max(10) as u16, t, gray);
            b.circle(cx, y + p(7), (sz * 2 / 24).max(2) as u16, gray, true, 1);
            b.circle(cx, y + p(15), (sz * 4 / 24).max(3) as u16, gray, false, t);
        }
        NavIcon::Sync => {
            b.line(x + p(5), y + p(8), x + p(16), y + p(8), t, gray);
            b.line(x + p(5), y + p(8), x + p(5), y + p(12), t, gray);
            b.poly(
                vec![[x + p(14), y + p(4)], [x + p(21), y + p(8)], [x + p(14), y + p(12)]],
                gray,
                true,
                1,
            );
            b.line(x + p(19), y + p(16), x + p(8), y + p(16), t, gray);
            b.line(x + p(19), y + p(12), x + p(19), y + p(16), t, gray);
            b.poly(
                vec![[x + p(10), y + p(12)], [x + p(3), y + p(16)], [x + p(10), y + p(20)]],
                gray,
                true,
                1,
            );
        }
    }
}

fn vec_prev(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8) {
    let p = |v: i32| (v * i32::from(sz) / 24) as i16;
    b.fill(x + p(4), y + p(4), p(3).max(4) as u16, p(16).max(8) as u16, gray);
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
    b.fill(x + p(17), y + p(4), p(3).max(4) as u16, p(16).max(8) as u16, gray);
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
    b.fill(x + p(5), y + p(3), p(5).max(6) as u16, p(18).max(12) as u16, gray);
    b.fill(x + p(14), y + p(3), p(5).max(6) as u16, p(18).max(12) as u16, gray);
}

fn vec_shuffle(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8) {
    let p = |v: i32| (v * i32::from(sz) / 24) as i16;
    let t: u8 = if sz >= 34 { 3 } else { 2 };
    b.line(x + p(2), y + p(7), x + p(8), y + p(7), t, gray);
    b.line(x + p(8), y + p(7), x + p(15), y + p(17), t, gray);
    b.line(x + p(15), y + p(17), x + p(19), y + p(17), t, gray);
    b.line(x + p(2), y + p(17), x + p(8), y + p(17), t, gray);
    b.line(x + p(8), y + p(17), x + p(15), y + p(7), t, gray);
    b.line(x + p(15), y + p(7), x + p(19), y + p(7), t, gray);
    b.poly(
        vec![[x + p(17), y + p(3)], [x + p(23), y + p(7)], [x + p(17), y + p(11)]],
        gray,
        true,
        1,
    );
    b.poly(
        vec![[x + p(17), y + p(13)], [x + p(23), y + p(17)], [x + p(17), y + p(21)]],
        gray,
        true,
        1,
    );
}

fn vec_repeat(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8, one: bool) {
    let p = |v: i32| (v * i32::from(sz) / 24) as i16;
    let t: u8 = if sz >= 34 { 3 } else { 2 };
    b.line(x + p(4), y + p(7), x + p(17), y + p(7), t, gray);
    b.line(x + p(4), y + p(7), x + p(4), y + p(12), t, gray);
    b.poly(
        vec![[x + p(16), y + p(3)], [x + p(22), y + p(7)], [x + p(16), y + p(11)]],
        gray,
        true,
        1,
    );
    b.line(x + p(7), y + p(17), x + p(20), y + p(17), t, gray);
    b.line(x + p(20), y + p(12), x + p(20), y + p(17), t, gray);
    b.poly(
        vec![[x + p(8), y + p(13)], [x + p(2), y + p(17)], [x + p(8), y + p(21)]],
        gray,
        true,
        1,
    );
    if one {
        b.line(x + p(12), y + p(9), x + p(12), y + p(15), t, gray);
        b.line(x + p(10), y + p(11), x + p(12), y + p(9), 2, gray);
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
    b.poly(pts, gray, filled, 3);
}

fn vec_volume(b: &mut Builder, x: i16, y: i16, sz: i16, gray: u8, muted: bool) {
    let p = |v: i32| (v * i32::from(sz) / 24) as i16;
    let t: u8 = if sz >= 32 { 3 } else { 2 };
    b.fill(x + p(3), y + p(9), p(5).max(3) as u16, p(6).max(4) as u16, gray);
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
        b.line(x + p(16), y + p(8), x + p(22), y + p(16), t, gray);
        b.line(x + p(22), y + p(8), x + p(16), y + p(16), t, gray);
    } else {
        b.line(x + p(16), y + p(9), x + p(16), y + p(15), t, gray);
        b.line(x + p(20), y + p(6), x + p(20), y + p(18), t, gray);
    }
}

fn vec_minus(b: &mut Builder, cx: i16, cy: i16, half: i16, gray: u8) {
    b.line(cx - half, cy, cx + half, cy, 4, gray);
}

fn vec_plus(b: &mut Builder, cx: i16, cy: i16, half: i16, gray: u8) {
    b.line(cx - half, cy, cx + half, cy, 4, gray);
    b.line(cx, cy - half, cx, cy + half, 4, gray);
}

fn draw_podcast_emblem(b: &mut Builder, cx: i16, cy: i16, scale: i16, bg: u8) {
    let s = |v: i32| (v * i32::from(scale) / 100) as i16;
    let r_yoke = s(46).max(10) as u16;
    let r_cap = s(28).max(6) as u16;
    let t = if scale >= 70 { 5 } else { 3 };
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
        b.circle(cx, cy, s(128).max(16) as u16, SOFT, false, 2);
        b.circle(cx, cy, s(108).max(14) as u16, LIGHT_RULE, false, 2);
    } else {
        b.circle(cx, cy, s(104).max(14) as u16, LIGHT_RULE, false, 2);
    }
    b.circle(cx, cy, s(88).max(12) as u16, INK, true, 1);
    let heights = [26i32, 56, 86, 52, 30];
    let step = s(22).max(6);
    let bar_w = s(9).max(3) as u16;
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
        let font_px = if size >= 128 {
            48
        } else if size >= 96 {
            40
        } else {
            30
        };
        let initial = cover_initial(fallback_title);
        b.text(
            x,
            centered_y(y, size, font_px),
            size,
            single_line_h(font_px),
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
    let poll_interval_ms = state.live_poll_interval_ms(cfg);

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
            poll_interval_ms,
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
    let has_toast = draw_status_line(&mut b, state);

    if state.add_to_playlist_open {
        draw_add_to_playlist_modal(&mut b, state);
    } else {
        match state.screen {
            Screen::NowPlaying => draw_now_playing(&mut b, state, now_ms, has_toast),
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
        poll_interval_ms,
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

// ---------------- Calm Spacious Header & Dock ----------------

fn draw_header(b: &mut Builder, title: &str, mode_badge: &str, active: Screen) {
    b.fill(0, 0, CANVAS_W, 108, PAPER);

    b.quiet_btn("__close_plugin__", MARGIN, 18, 168, 72, "← Apps", 26);

    b.text(240, 8, 496, single_line_h(42), title, "display", 42, INK, "left");
    let is_live = mode_badge == "LIVE" || mode_badge == "BRIDGE";
    if is_live {
        b.circle(246, 82, 5, INK, true, 1);
        b.text(260, 66, 260, 32, "LIVE", "mono", 22, DARK, "left");
    } else {
        b.circle(246, 82, 5, MID, false, 2);
        b.text(260, 66, 260, 32, "SAMPLE", "mono", 22, MID, "left");
    }

    // Icon-only Refresh (72×72)
    b.fill(756, 18, 72, 72, PAPER);
    b.stroke(756, 18, 72, 72, 1, LIGHT_RULE);
    draw_nav_icon(b, NavIcon::Sync, 775, 37, 34, DARK);
    b.hit("sync_now", 756, 18, 72, 72, "Refresh");

    let spk_active = active == Screen::Devices;
    b.fill(844, 18, 184, 72, if spk_active { INK } else { PAPER });
    if !spk_active {
        b.stroke(844, 18, 184, 72, 1, LIGHT_RULE);
    }
    b.text(
        852,
        centered_y(18, 72, 24),
        168,
        single_line_h(24),
        "Speakers",
        "sans",
        24,
        if spk_active { PAPER } else { DARK },
        "center",
    );
    b.hit("nav:devices", 844, 18, 184, 72, "Speakers");

    let acct_active = active == Screen::Setup;
    b.fill(1044, 18, 172, 72, if acct_active { INK } else { PAPER });
    if !acct_active {
        b.stroke(1044, 18, 172, 72, 1, LIGHT_RULE);
    }
    b.text(
        1052,
        centered_y(18, 72, 24),
        156,
        single_line_h(24),
        "Account",
        "sans",
        24,
        if acct_active { PAPER } else { DARK },
        "center",
    );
    b.hit("nav:setup", 1044, 18, 172, 72, "Account");

    b.line(MARGIN, 108, RIGHT_EDGE, 108, 2, INK);
}

fn draw_status_line(b: &mut Builder, state: &AppState) -> bool {
    if !state.last_error.is_empty() {
        b.fill(MARGIN, 112, CONTENT_W, 38, PARCHMENT);
        b.fill(MARGIN, 112, 5, 38, INK);
        b.text(
            MARGIN + 20,
            centered_y(112, 38, 22),
            CONTENT_W - 36,
            single_line_h(22),
            state.last_error.as_str(),
            "sans",
            22,
            INK,
            "left",
        );
        true
    } else if !state.status_message.is_empty() {
        b.text(
            MARGIN,
            centered_y(112, 38, 22),
            CONTENT_W,
            single_line_h(22),
            state.status_message.as_str(),
            "sans",
            22,
            MID,
            "left",
        );
        true
    } else {
        false
    }
}

fn draw_bottom_dock(b: &mut Builder, active: Screen) {
    b.hairline(MARGIN, 1532, RIGHT_EDGE);
    let tabs = [
        (Screen::NowPlaying, "nav:now_playing", "Playing", NavIcon::Playing),
        (Screen::Library, "nav:library", "Library", NavIcon::Library),
        (Screen::Search, "nav:search", "Search", NavIcon::Search),
        (Screen::Lyrics, "nav:lyrics", "Lyrics", NavIcon::Lyrics),
        (Screen::Queue, "nav:queue", "Queue", NavIcon::Queue),
    ];
    let tab_w: i16 = 232;
    let y: i16 = 1532;
    let h: u16 = 148;
    for (i, (scr, id, label, icon)) in tabs.iter().enumerate() {
        let x = 52 + (i as i16) * tab_w;
        let is_active = *scr == active;
        if is_active {
            b.fill(x + 48, y, (tab_w - 96) as u16, 5, INK);
        }
        let fg = if is_active { INK } else { MID };
        draw_nav_icon(b, *icon, x + (tab_w - 40) / 2, y + 32, 40, fg);
        b.text(
            x + 8,
            y + 84,
            (tab_w - 16) as u16,
            single_line_h(24),
            *label,
            "sans",
            24,
            fg,
            "center",
        );
        b.hit(*id, x, y, tab_w as u16, h, *label);
    }
}

// ---------------- Screen 1: Iconic, Effortless Now Playing ----------------

fn draw_now_playing(b: &mut Builder, state: &AppState, now_ms: i64, has_toast: bool) {
    let track = state.current_track.as_ref();
    let is_ep = track.is_some_and(|t| t.is_episode);
    let pos_ms = state.display_progress_ms(now_ms);
    let dur_ms = track.map(|t| t.duration_ms).unwrap_or(0);

    // 1. Centered album art — 440×440 when pure white paper, 420×420 below ephemeral toast so zero overlap.
    let (art_sz, art_y): (u16, i16) = if has_toast { (420, 160) } else { (440, 132) };
    let art_x: i16 = ((CANVAS_W - art_sz) / 2) as i16;
    let art_cx = art_x + (art_sz / 2) as i16;
    let art_url = track.map(|t| t.image_url.trim()).unwrap_or("");
    let has_art = art_url.starts_with("https://");

    b.fill(art_x, art_y, art_sz, art_sz, if has_art { PARCHMENT } else { PAPER });
    if is_ep {
        let bg = if has_art { PARCHMENT } else { PAPER };
        draw_podcast_emblem(b, art_cx, art_y + (art_sz as i16) * 45 / 100, 92, bg);
        let cap = track
            .map(|t| {
                if !t.show_name.is_empty() {
                    t.show_name.to_uppercase()
                } else {
                    "EPISODE".into()
                }
            })
            .unwrap_or_else(|| "EPISODE".into());
        b.text(art_x + 28, art_y + art_sz as i16 - 52, art_sz - 56, 32, cap, "mono", 22, MID, "center");
    } else {
        let initial = track
            .map(|t| cover_initial(&t.name))
            .unwrap_or_else(|| "♪".into());
        b.circle(art_cx, art_y + (art_sz as i16) * 44 / 100, 108, LIGHT_RULE, false, 2);
        b.circle(art_cx, art_y + (art_sz as i16) * 44 / 100, 90, INK, true, 1);
        b.text(
            art_cx - 90,
            art_y + (art_sz as i16) * 44 / 100 - 52,
            180,
            108,
            initial,
            "display",
            76,
            PAPER,
            "center",
        );
        let foot = track
            .map(|t| {
                if !t.album.is_empty() {
                    t.album.to_uppercase()
                } else {
                    "SPOTIFY".into()
                }
            })
            .unwrap_or_else(|| "SPOTIFY".into());
        b.text(art_x + 28, art_y + art_sz as i16 - 52, art_sz - 56, 32, foot, "mono", 22, MID, "center");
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

    // 2. Track Identity (54px Display Serif up to 2 crisp lines + 34px Artist + 26px Album · Year)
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
                s.push('E');
            }
            s
        })
        .unwrap_or_default();

    let title_w: u16 = if is_ep || track.is_none() { NP_W } else { 1008 };
    let two_lines = is_likely_multiline(title, 54, title_w);
    if two_lines {
        b.text_wrap(NP_X, 586, title_w, 142, title, "display", 54, INK, "left", 2);
        b.text(NP_X, 732, title_w, single_line_h(34), artist, "sans", 34, DARK, "left");
        if !album_meta.is_empty() {
            b.text(NP_X, 782, NP_W, single_line_h(26), album_meta, "serif", 26, MID, "left");
        }
    } else {
        b.text_wrap(NP_X, 600, title_w, 82, title, "display", 54, INK, "left", 2);
        b.text(NP_X, 694, title_w, single_line_h(34), artist, "sans", 34, DARK, "left");
        if !album_meta.is_empty() {
            b.text(NP_X, 750, NP_W, single_line_h(26), album_meta, "serif", 26, MID, "left");
        }
    }

    if !is_ep && track.is_some() {
        vec_heart(
            b,
            1133,
            625,
            46,
            if state.current_liked { INK } else { MID },
            state.current_liked,
        );
        b.hit(
            "ctl:like",
            1112,
            604,
            88,
            88,
            if state.current_liked {
                "Remove from Liked Songs"
            } else {
                "Save to Liked Songs"
            },
        );
    }

    // 3. Generous Full-Width Scrubber (ZERO HitRegion — handled via CanvasTap)
    let bx = PROGRESS_BAR_X as i16;
    let by = PROGRESS_BAR_Y as i16;
    let bw = PROGRESS_BAR_W;

    b.fill(bx, by, bw, 10, SOFT);
    let fill_w = if dur_ms > 0 {
        ((pos_ms.min(dur_ms) * u64::from(bw)) / dur_ms) as u16
    } else {
        0
    };
    if fill_w > 0 {
        b.fill(bx, by, fill_w, 10, INK);
    }
    let knob_x = (bx + fill_w as i16).clamp(bx + 18, bx + bw as i16 - 18);
    b.circle(knob_x, by + 5, 18, PAPER, true, 1);
    b.circle(knob_x, by + 5, 18, INK, false, 4);

    b.text(bx, 874, 150, single_line_h(24), format_ms(pos_ms), "mono", 24, INK, "left");
    b.text(
        bx + bw as i16 - 150,
        874,
        150,
        single_line_h(24),
        format_ms(dur_ms),
        "mono",
        24,
        MID,
        "right",
    );
    let center_hint = if state.sleep_timer != SleepTimer::Off {
        format!("Sleep {}", state.sleep_remaining_label(now_ms))
    } else if !state.is_playing && track.is_some() {
        "Paused  ·  Swipe to skip".into()
    } else {
        "Swipe to skip".into()
    };
    b.text(bx + 160, 876, bw - 320, single_line_h(22), center_hint, "mono", 22, MID, "center");

    // 4. Iconic Floating Transport (ZERO boxed side buttons!)
    vec_shuffle(b, 93, 998, 38, if state.shuffle { INK } else { MID });
    if state.shuffle {
        b.circle(112, 1052, 5, INK, true, 1);
    }
    b.hit("ctl:shuffle", 64, 974, 96, 96, "Shuffle");

    if is_ep {
        vec_rw(b, 314, 978, 48, INK);
        b.text(272, 1036, 132, single_line_h(22), "−15s", "mono", 22, DARK, "center");
        b.hit("ctl:back15", 272, 962, 132, 120, "Back 15 seconds");
    } else {
        vec_prev(b, 314, 998, 48, INK);
        b.hit("ctl:prev", 272, 962, 132, 120, "Previous track");
    }

    b.circle(632, 1022, 74, INK, true, 1);
    if state.is_playing {
        vec_pause(b, 603, 993, 58, PAPER);
    } else {
        vec_play(b, 607, 993, 58, PAPER);
    }
    b.hit(
        "ctl:toggle",
        558,
        948,
        148,
        148,
        if state.is_playing { "Pause" } else { "Play" },
    );

    if is_ep {
        vec_ff(b, 902, 978, 48, INK);
        b.text(860, 1036, 132, single_line_h(22), "+30s", "mono", 22, DARK, "center");
        b.hit("ctl:fwd15", 860, 962, 132, 120, "Forward 30 seconds");
    } else {
        vec_next(b, 902, 998, 48, INK);
        b.hit("ctl:next", 860, 962, 132, 120, "Next track");
    }

    vec_repeat(
        b,
        1133,
        998,
        38,
        if state.repeat != RepeatMode::Off { INK } else { MID },
        state.repeat == RepeatMode::Track,
    );
    if state.repeat != RepeatMode::Off {
        b.circle(1152, 1052, 5, INK, true, 1);
    }
    b.hit("ctl:repeat", 1104, 974, 96, 96, "Repeat");

    // 5. Generous Volume Row (ZERO HitRegion over slider — handled via CanvasTap)
    let muted = state.volume_percent == 0;
    vec_volume(b, 87, 1173, 34, if muted { INK } else { DARK }, muted);
    b.hit("ctl:mute", 64, 1150, 80, 80, if muted { "Unmute" } else { "Mute" });

    vec_minus(b, 200, 1190, 12, DARK);
    b.hit("ctl:vol_down", 160, 1150, 80, 80, "Volume down");

    let vx = VOLUME_BAR_X as i16;
    let vy = VOLUME_BAR_Y as i16;
    let vw = VOLUME_BAR_W;
    b.fill(vx, vy, vw, 10, SOFT);
    let vfill = ((u32::from(state.volume_percent) * u32::from(vw)) / 100) as u16;
    if vfill > 0 {
        b.fill(vx, vy, vfill, 10, INK);
    }
    let vknob = (vx + vfill as i16).clamp(vx + 16, vx + vw as i16 - 16);
    b.circle(vknob, vy + 5, 16, PAPER, true, 1);
    b.circle(vknob, vy + 5, 16, INK, false, 4);

    vec_plus(b, 988, 1190, 12, DARK);
    b.hit("ctl:vol_up", 948, 1150, 80, 80, "Volume up");

    b.text(
        1044,
        centered_y(1150, 80, 28),
        156,
        single_line_h(28),
        format!("{}%", state.volume_percent),
        "mono",
        28,
        if muted { MID } else { INK },
        "right",
    );

    // 6. Clean Speaker & Actions Strip
    b.hairline(NP_X, 1246, NP_RIGHT);

    let dev_label = state
        .active_device()
        .map(|d| d.name.clone())
        .unwrap_or_else(|| "Choose a speaker".into());
    b.fill(NP_X, 1264, 516, 76, PARCHMENT);
    draw_nav_icon(b, NavIcon::Devices, NP_X + 20, 1288, 28, DARK);
    b.text(
        NP_X + 62,
        centered_y(1264, 76, 26),
        406,
        single_line_h(26),
        dev_label,
        "sans",
        26,
        INK,
        "left",
    );
    b.text(
        536,
        centered_y(1264, 76, 30),
        28,
        single_line_h(30),
        "›",
        "sans",
        30,
        MID,
        "right",
    );
    b.hit("nav:devices", NP_X, 1264, 516, 76, "Switch speaker");

    let sleep_lbl = if state.sleep_timer == SleepTimer::Off {
        "Sleep".into()
    } else {
        format!("Sleep {}", state.sleep_remaining_label(now_ms))
    };
    if is_ep {
        b.pill_btn("ctl:prev", 600, 1264, 188, 76, "Prev Ep", false, 24);
        b.pill_btn("ctl:next", 804, 1264, 180, 76, "Next Ep", false, 24);
    } else {
        b.pill_btn("open:add_to_playlist", 600, 1264, 188, 76, "+ List", false, 24);
        b.pill_btn("radio:current", 804, 1264, 180, 76, "Radio", false, 24);
    }
    b.pill_btn(
        "ctl:sleep",
        1000,
        1264,
        200,
        76,
        &sleep_lbl,
        state.sleep_timer != SleepTimer::Off,
        24,
    );

    // 7. Airy Lyrics & Up Next Footer
    b.hairline(NP_X, 1358, NP_RIGHT);
    b.line(632, 1372, 632, 1508, 1, LIGHT_RULE);

    b.text(NP_X, 1372, 260, single_line_h(22), "LYRICS", "mono", 22, MID, "left");
    b.text(462, 1372, 150, single_line_h(22), "Open ›", "mono", 22, INK, "right");
    let cur_line = match &state.current_lyrics {
        Some(lyr) if !lyr.lines.is_empty() => {
            if let Some(idx) = active_line_index(&lyr.lines, pos_ms) {
                lyr.lines[idx].text.as_str()
            } else {
                lyr.lines[0].text.as_str()
            }
        }
        _ => "Tap to open synced lyrics",
    };
    b.text_wrap(NP_X, 1412, 548, 84, cur_line, "serif", 28, INK, "left", 2);
    b.hit("nav:lyrics", NP_X, 1368, 548, 140, "Open Lyrics");

    b.text(652, 1372, 260, single_line_h(22), "UP NEXT", "mono", 22, MID, "left");
    b.text(1050, 1372, 150, single_line_h(22), "Queue ›", "mono", 22, INK, "right");
    if let Some(next_item) = state.queue_items.first() {
        b.text(652, 1412, 548, single_line_h(28), &next_item.track.name, "serif", 28, INK, "left");
        b.text(652, 1456, 548, single_line_h(24), &next_item.track.artists, "sans", 24, MID, "left");
    } else {
        b.text(652, 1416, 548, single_line_h(28), "Nothing queued yet", "serif", 28, MID, "left");
    }
    b.hit("nav:queue", 652, 1368, 548, 140, "Open Queue");
}

// ---------------- Whole-Row Tappable Add-to-Playlist Modal ----------------

fn draw_add_to_playlist_modal(b: &mut Builder, state: &AppState) {
    b.fill(MARGIN, 164, CONTENT_W, 1352, PAPER);
    b.stroke(MARGIN, 164, CONTENT_W, 1352, 2, INK);
    let title = state
        .current_track
        .as_ref()
        .map(|t| format!("Add \"{}\" to playlist", t.name))
        .unwrap_or_else(|| "Add to playlist".into());
    b.text(84, centered_y(182, 72, 34), 896, single_line_h(34), title, "display", 34, INK, "left");
    b.quiet_btn("modal:close", 1000, 182, 180, 72, "Cancel", 26);
    b.hairline(84, 268, 1180);

    if state.playlists.is_empty() {
        b.text(
            84,
            560,
            1096,
            single_line_h(32),
            "No playlists yet — create one in Library.",
            "serif",
            32,
            MID,
            "center",
        );
        return;
    }

    let per_page = MODAL_PER_PAGE;
    let total_pages = state.playlists.len().div_ceil(per_page).max(1);
    let page = state.add_to_playlist_page.min(total_pages - 1);
    let start = page * per_page;
    let mut y: i16 = 280;
    for (off, pl) in state.playlists.iter().skip(start).take(per_page).enumerate() {
        let i = start + off;
        let row_h: u16 = 212;
        draw_cover_thumb(
            b,
            &format!("remote:row_{off}"),
            &pl.image_url,
            &pl.name,
            false,
            84,
            y + 46,
            120,
        );
        b.text(228, y + 52, 760, single_line_h(34), &pl.name, "serif", 34, INK, "left");
        b.text(
            228,
            y + 114,
            760,
            single_line_h(24),
            format!("{} songs  ·  {}", pl.track_count, pl.owner),
            "mono",
            24,
            MID,
            "left",
        );
        b.text(
            1016,
            centered_y(y, row_h, 26),
            164,
            single_line_h(26),
            "+ Add",
            "sans",
            26,
            INK,
            "right",
        );
        b.hit(format!("pl:add_cur:{i}"), 84, y + 4, 1096, row_h - 8, &pl.name);
        y += row_h as i16;
        b.hairline(84, y, 1180);
    }

    b.prefetch_urls(
        state
            .playlists
            .iter()
            .skip(start + per_page)
            .take(10)
            .map(|p| p.image_url.clone()),
    );

    draw_pager_bar(b, "modal:prev", "modal:next", page, total_pages, 1420);
}

// ---------------- Screen 2: Book-Grade Lyrics Reader ----------------

fn draw_lyrics(b: &mut Builder, state: &AppState, now_ms: i64) {
    let track = state.current_track.as_ref();
    let pos_ms = state.display_progress_ms(now_ms);

    let hdr_title = track
        .map(|t| format!("{} — {}", t.name, t.artists))
        .unwrap_or_else(|| "Nothing playing".into());
    b.text(MARGIN, 162, 604, single_line_h(32), hdr_title, "display", 32, INK, "left");
    let src_tag = match &state.current_lyrics {
        Some(l) if l.synced => "Tap any line to jump",
        Some(l) if l.instrumental => "Instrumental",
        Some(_) => "Lyrics",
        None => "No lyrics loaded",
    };
    b.text(MARGIN, 208, 604, single_line_h(22), src_tag, "mono", 22, MID, "left");

    b.chip("lyrics:size:s", 668, 166, 72, 72, "S", matches!(state.lyric_size, LyricSize::Small), 24);
    b.chip("lyrics:size:m", 750, 166, 72, 72, "M", matches!(state.lyric_size, LyricSize::Medium), 24);
    b.chip("lyrics:size:l", 832, 166, 72, 72, "L", matches!(state.lyric_size, LyricSize::Large), 24);
    b.pill_btn("lyrics:follow", 916, 166, 140, 72, "Follow", false, 24);
    b.quiet_btn("lyrics:refresh", 1068, 166, 148, 72, "Refresh", 24);

    b.hairline(MARGIN, 256, RIGHT_EDGE);

    let per_page = state.lyric_size.lines_per_page();
    let row_h = state.lyric_size.row_h();
    let row_gap: i16 = match state.lyric_size {
        LyricSize::Small => 12,
        LyricSize::Medium => 16,
        LyricSize::Large => 20,
    };
    let font_px = state.lyric_size.font_px();
    let total_pages = state.lyrics_total_pages();
    let page = state.lyrics_page.min(total_pages - 1);

    if let Some(lyr) = &state.current_lyrics {
        if lyr.lines.is_empty() {
            b.text(
                MARGIN,
                680,
                CONTENT_W,
                single_line_h(36),
                "No lyric lines available.",
                "serif",
                36,
                MID,
                "center",
            );
        } else {
            let active_idx = active_line_index(&lyr.lines, pos_ms);
            let start = page * per_page;
            let mut y: i16 = 280;
            for (offset, line) in lyr.lines.iter().skip(start).take(per_page).enumerate() {
                let global_idx = start + offset;
                let is_active = active_idx == Some(global_idx);
                if y + row_h as i16 > 1312 {
                    break;
                }
                if is_active {
                    b.fill(MARGIN, y, CONTENT_W, row_h, PARCHMENT);
                    b.fill(MARGIN, y, 5, row_h, INK);
                }
                let ts_str = line.time_ms.map(format_ms).unwrap_or_else(|| "—".into());
                b.text(
                    MARGIN + 22,
                    centered_y(y, row_h, 24),
                    118,
                    single_line_h(24),
                    ts_str,
                    "mono",
                    24,
                    if is_active { INK } else { MID },
                    "left",
                );
                let text_w = CONTENT_W - 176;
                let lh = (u16::from(font_px) * 130).div_ceil(100);
                let text_h = row_h.saturating_sub(12);
                let text_y = if is_likely_multiline(&line.text, font_px, text_w) {
                    y + (row_h.saturating_sub((lh * 2).min(row_h)) / 2) as i16
                } else {
                    centered_y(y, row_h, font_px)
                };
                b.text_wrap(
                    MARGIN + 152,
                    text_y,
                    text_w,
                    text_h,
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
                        row_h,
                        format!("Jump to {}", format_ms(ms)),
                    );
                }
                y += row_h as i16 + row_gap;
            }
        }
    } else {
        b.text(
            MARGIN,
            640,
            CONTENT_W,
            single_line_h(42),
            "Lyrics not loaded yet.",
            "display",
            42,
            DARK,
            "center",
        );
        b.text(
            MARGIN,
            710,
            CONTENT_W,
            single_line_h(28),
            "Tap Refresh above to look up synced lyrics.",
            "sans",
            28,
            MID,
            "center",
        );
    }

    draw_pager_bar(b, "lyrics:prev", "lyrics:next", page, total_pages, 1326);
    b.hairline(MARGIN, 1418, RIGHT_EDGE);

    let dur_ms = track.map(|t| t.duration_ms).unwrap_or(0);
    b.quiet_btn("ctl:prev", MARGIN, 1436, 148, 76, "Prev", 26);
    b.pill_btn(
        "ctl:toggle",
        212,
        1436,
        176,
        76,
        if state.is_playing { "Pause" } else { "Play" },
        true,
        26,
    );
    b.quiet_btn("ctl:next", 404, 1436, 148, 76, "Next", 26);
    b.text(
        572,
        centered_y(1436, 76, 24),
        644,
        single_line_h(24),
        format!(
            "{} / {}  ·  {}",
            format_ms(pos_ms),
            format_ms(dur_ms),
            if state.is_playing { "Playing" } else { "Paused" }
        ),
        "mono",
        24,
        MID,
        "right",
    );
}

// ---------------- Screen 3: Generous 4-Row Library ----------------

fn draw_library(b: &mut Builder, state: &AppState) {
    let tabs = [
        (LibraryTab::Playlists, "lib:tab:playlists", "Playlists"),
        (LibraryTab::Liked, "lib:tab:liked", "Liked"),
        (LibraryTab::Albums, "lib:tab:albums", "Albums"),
        (LibraryTab::Podcasts, "lib:tab:podcasts", "Podcasts"),
        (LibraryTab::Top, "lib:tab:top", "Top"),
    ];
    let active_tab = match state.drill_kind {
        DrillKind::Playlist => LibraryTab::Playlists,
        DrillKind::Album => LibraryTab::Albums,
        DrillKind::Show => LibraryTab::Podcasts,
        DrillKind::Radio => LibraryTab::Top,
        DrillKind::None => state.library_tab,
    };
    let tab_w: i16 = 232;
    for (i, (tab, id, label)) in tabs.iter().enumerate() {
        b.underline_tab(
            id,
            MARGIN + (i as i16) * (tab_w + 2),
            164,
            tab_w as u16,
            74,
            label,
            *tab == active_tab,
            26,
        );
    }
    b.hairline(MARGIN, 240, RIGHT_EDGE);

    if state.drill_kind != DrillKind::None {
        b.quiet_btn("lib:back", MARGIN, 256, 156, 72, "← Back", 26);
        let title_w = if state.drill_kind != DrillKind::Show { 776 } else { 992 };
        b.text(
            224,
            centered_y(256, 72, 36),
            title_w,
            single_line_h(36),
            &state.drill_title,
            "display",
            36,
            INK,
            "left",
        );
        if state.drill_kind != DrillKind::Show {
            b.pill_btn("lib:play_drill_all", 1020, 256, 196, 72, "Play All", true, 26);
        }
    } else if state.library_tab == LibraryTab::Playlists {
        let pl_tot = state.playlists_total.max(state.playlists.len());
        let pl_msg = if pl_tot > state.playlists.len() {
            let a = state.playlists_offset + 1;
            let z = state.playlists_offset + state.playlists.len();
            format!("{pl_tot} playlists ({a}–{z})")
        } else {
            format!("{pl_tot} playlists")
        };
        b.text(MARGIN, centered_y(256, 72, 24), 820, single_line_h(24), pl_msg, "mono", 24, MID, "left");
        b.pill_btn("__search__:create_playlist", 900, 256, 316, 72, "+ New Playlist", true, 26);
    } else if state.library_tab == LibraryTab::Top {
        b.chip("lib:top_tracks", MARGIN, 256, 140, 72, "Songs", !state.top_show_artists, 24);
        b.chip("lib:top_artists", 200, 256, 156, 72, "Artists", state.top_show_artists, 24);
        b.chip("lib:range:short", 676, 256, 168, 72, "4 Weeks", state.top_range == TimeRange::ShortTerm, 24);
        b.chip("lib:range:medium", 856, 256, 176, 72, "6 Months", state.top_range == TimeRange::MediumTerm, 24);
        b.chip("lib:range:long", 1044, 256, 172, 72, "All Time", state.top_range == TimeRange::LongTerm, 24);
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
        b.text(MARGIN, centered_y(256, 72, 24), CONTENT_W, single_line_h(24), msg, "mono", 24, MID, "left");
    }
    b.hairline(MARGIN, 342, RIGHT_EDGE);

    let per_page = LIST_PER_PAGE;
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
            560,
            CONTENT_W,
            single_line_h(32),
            "Nothing here yet — tap Refresh or explore Search.",
            "serif",
            32,
            MID,
            "center",
        );
    }

    let mut y: i16 = 360;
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
                y += ROW_H;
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
                y += ROW_H;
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
                    y += ROW_H;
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
                    y += ROW_H;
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
                    y += ROW_H;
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
                    y += ROW_H;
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
                        y += ROW_H;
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
                        y += ROW_H;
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

    draw_pager_bar(b, "lib:prev", "lib:next", page, total_pages, LIST_PAGER_Y);
}

// ---------------- Screen 4: Inviting Search & Reading Moods ----------------

fn draw_search(b: &mut Builder, state: &AppState) {
    b.fill(MARGIN, 166, CONTENT_W, 88, PAPER);
    b.stroke(MARGIN, 166, CONTENT_W, 88, 2, INK);
    draw_nav_icon(b, NavIcon::Search, 76, 193, 34, INK);
    let (txt, col) = if state.search_query.is_empty() {
        ("Search songs, albums, artists, shows...", MID)
    } else {
        (state.search_query.as_str(), INK)
    };
    b.text(128, centered_y(166, 88, 28), 906, single_line_h(28), txt, "sans", 28, col, "left");
    b.text(1046, centered_y(166, 88, 24), 144, single_line_h(24), "Type ›", "mono", 24, MID, "right");
    b.hit("__search__:spotify_search", MARGIN, 166, CONTENT_W, 88, "Search Spotify");

    let filters = [
        (SearchFilter::Track, "search:filter:track", "Songs"),
        (SearchFilter::Album, "search:filter:album", "Albums"),
        (SearchFilter::Artist, "search:filter:artist", "Artists"),
        (SearchFilter::Playlist, "search:filter:playlist", "Lists"),
        (SearchFilter::Show, "search:filter:show", "Shows"),
    ];
    let moods_active = state.show_moods || state.search_query.is_empty();
    for (i, (f, id, label)) in filters.iter().enumerate() {
        let x = MARGIN + (i as i16) * (184 + 12);
        b.chip(id, x, 276, 184, 68, label, !moods_active && *f == state.search_filter, 24);
    }
    b.chip("search:moods", MARGIN + 5 * 196, 276, 188, 68, "Moods", moods_active, 24);

    if moods_active {
        b.text(MARGIN, 374, 600, single_line_h(22), "READING MOODS", "mono", 22, MID, "left");
        b.hairline(MARGIN, 410, RIGHT_EDGE);

        let moods = demo::reading_moods();
        for (i, mood) in moods.iter().enumerate() {
            let col_i = (i % 2) as i16;
            let row_i = (i / 2) as i16;
            let x = MARGIN + col_i * (568 + 32);
            let y = 434 + row_i * (224 + 28);
            b.fill(x, y, 568, 224, PARCHMENT);
            b.fill(x, y, 5, 224, INK);
            b.text(x + 32, y + 20, 504, single_line_h(22), &mood.tag, "mono", 22, MID, "left");
            b.text(x + 32, y + 54, 504, single_line_h(38), &mood.title, "display", 38, INK, "left");
            b.text_wrap(x + 32, y + 108, 504, 70, &mood.subtitle, "sans", 26, DARK, "left", 2);
            b.text(x + 32, y + 186, 504, single_line_h(22), "Play ›", "mono", 22, INK, "right");
            b.hit(format!("search:mood:{}", mood.id), x, y, 568, 224, &mood.title);
        }

        if !state.recent_searches.is_empty() {
            b.text(MARGIN, 1192, 600, single_line_h(22), "RECENT SEARCHES", "mono", 22, MID, "left");
            b.hairline(MARGIN, 1228, RIGHT_EDGE);
            for (i, q) in state.recent_searches.iter().take(6).enumerate() {
                let col_i = (i % 2) as i16;
                let row_i = (i / 2) as i16;
                let x = MARGIN + col_i * (568 + 32);
                let y = 1240 + row_i * 88;
                draw_nav_icon(b, NavIcon::Search, x + 8, y + 24, 28, MID);
                b.text(x + 52, centered_y(y, 76, 26), 500, single_line_h(26), q, "sans", 26, INK, "left");
                b.hairline(x, y + 76, x + 568);
                b.hit(format!("search:recent:{i}"), x, y, 568, 76, q);
            }
        }
        return;
    }

    b.hairline(MARGIN, 358, RIGHT_EDGE);
    let per_page = LIST_PER_PAGE;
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
        b.text(
            MARGIN,
            560,
            CONTENT_W,
            single_line_h(32),
            "No matching results found.",
            "serif",
            32,
            MID,
            "center",
        );
        return;
    }

    let mut y: i16 = 372;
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
                y += ROW_H;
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
                y += ROW_H;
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
                y += ROW_H;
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
                y += ROW_H;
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
                y += ROW_H;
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

    draw_pager_bar(b, "search:prev", "search:next", page, total_pages, LIST_PAGER_Y);
}

// ---------------- Screen 5: Queue & Recently Played ----------------

fn draw_queue(b: &mut Builder, state: &AppState) {
    b.underline_tab("q:tab:up_next", MARGIN, 164, 280, 74, "Up Next", state.queue_tab == QueueTab::UpNext, 26);
    b.underline_tab("q:tab:recent", 352, 164, 340, 74, "Recently Played", state.queue_tab == QueueTab::Recent, 26);
    b.quiet_btn("q:refresh", 1040, 164, 176, 72, "Refresh", 24);
    b.hairline(MARGIN, 240, RIGHT_EDGE);

    b.fill(MARGIN, 256, CONTENT_W, 92, PARCHMENT);
    let cur_art = state.current_track.as_ref().map(|t| t.image_url.as_str()).unwrap_or("");
    let cur_name = state.current_track.as_ref().map(|t| t.name.as_str()).unwrap_or("");
    let cur_ep = state.current_track.as_ref().is_some_and(|t| t.is_episode);
    draw_cover_thumb(b, "remote:q_np", cur_art, cur_name, cur_ep, 60, 268, 68);
    b.text(148, 264, 260, single_line_h(22), "NOW PLAYING", "mono", 22, MID, "left");
    let cur = state
        .current_track
        .as_ref()
        .map(|t| format!("{} — {}", t.name, t.artists))
        .unwrap_or_else(|| "Nothing playing".into());
    b.text(148, 298, 826, single_line_h(28), cur, "serif", 28, INK, "left");
    b.quiet_btn("nav:now_playing", 996, 266, 204, 72, "Player ›", 24);

    let per_page = LIST_PER_PAGE;
    let total = match state.queue_tab {
        QueueTab::UpNext => state.queue_items.len(),
        QueueTab::Recent => state.recent_items.len(),
    };
    let total_pages = total.div_ceil(per_page).max(1);
    let page = state.queue_page.min(total_pages - 1);
    let start = page * per_page;

    if total == 0 {
        b.text(
            MARGIN,
            560,
            CONTENT_W,
            single_line_h(32),
            "No songs in this list yet.",
            "serif",
            32,
            MID,
            "center",
        );
    }

    let mut y: i16 = 368;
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
                y += ROW_H;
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
                y += ROW_H;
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

    draw_pager_bar(b, "q:prev", "q:next", page, total_pages, LIST_PAGER_Y);
}

// ---------------- Screen 6: 3-Card Generous Speakers ----------------

fn draw_devices(b: &mut Builder, state: &AppState) {
    b.text(MARGIN, 166, 840, single_line_h(22), "SPEAKERS & DEVICES", "mono", 22, MID, "left");
    let summary = state
        .active_device()
        .map(|d| format!("Playing on {} · {}%", d.name, d.volume_percent))
        .unwrap_or_else(|| "No active speaker found".into());
    b.text(MARGIN, 198, 916, single_line_h(36), summary, "display", 36, INK, "left");
    b.quiet_btn("dev:refresh", 996, 168, 220, 72, "Refresh", 26);
    b.hairline(MARGIN, 264, RIGHT_EDGE);

    let per_page = DEVICES_PER_PAGE;
    let total_pages = state.devices.len().div_ceil(per_page).max(1);
    let page = state.devices_page.min(total_pages - 1);
    let start = page * per_page;

    if state.devices.is_empty() {
        b.text_wrap(
            MARGIN,
            520,
            CONTENT_W,
            100,
            "Open Spotify on any speaker, phone, or computer and tap Refresh.",
            "serif",
            32,
            MID,
            "center",
            2,
        );
    }

    let mut y: i16 = 292;
    for (off, dev) in state.devices.iter().skip(start).take(per_page).enumerate() {
        let idx = start + off;
        let card_h: u16 = 312;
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
        b.text(
            80,
            y + 34,
            600,
            single_line_h(24),
            badge,
            "mono",
            24,
            if dev.is_active { INK } else { MID },
            "left",
        );
        b.text(80, y + 78, 600, single_line_h(40), &dev.name, "display", 40, INK, "left");

        let bar_w: u16 = 450;
        b.fill(80, y + 205, bar_w, 10, SOFT);
        let fill_w = ((u32::from(dev.volume_percent) * u32::from(bar_w)) / 100) as u16;
        if fill_w > 0 {
            b.fill(80, y + 205, fill_w, 10, if dev.is_restricted { MID } else { INK });
        }
        b.text(
            548,
            centered_y(y + 168, 84, 28),
            120,
            single_line_h(28),
            format!("{}%", dev.volume_percent),
            "mono",
            28,
            if dev.is_restricted { MID } else { INK },
            "left",
        );

        // Whole left 640px of speaker card transfers playback!
        b.hit(format!("dev:transfer:{idx}"), MARGIN, y + 4, 640, card_h - 8, &dev.name);

        if dev.is_restricted {
            b.text(
                860,
                centered_y(y + 168, 84, 26),
                324,
                single_line_h(26),
                "Volume Locked",
                "sans",
                26,
                MID,
                "right",
            );
        } else {
            let status_txt = if dev.is_active { "Playing Here" } else { "Tap card to switch" };
            b.text(
                712,
                y + 34,
                472,
                single_line_h(22),
                status_txt,
                "mono",
                22,
                if dev.is_active { INK } else { MID },
                "right",
            );

            b.fill(740, y + 168, 84, 84, PAPER);
            b.stroke(740, y + 168, 84, 84, 1, LIGHT_RULE);
            vec_minus(b, 740 + 42, y + 210, 12, DARK);
            b.hit(format!("dev:vdown:{idx}"), 740, y + 168, 84, 84, "Volume down");

            b.fill(844, y + 168, 84, 84, PAPER);
            b.stroke(844, y + 168, 84, 84, 1, LIGHT_RULE);
            vec_plus(b, 844 + 42, y + 210, 12, DARK);
            b.hit(format!("dev:vup:{idx}"), 844, y + 168, 84, 84, "Volume up");

            if dev.is_active {
                b.fill(956, y + 168, 228, 84, PAPER);
                b.stroke(956, y + 168, 228, 84, 2, INK);
                b.text(
                    964,
                    centered_y(y + 168, 84, 26),
                    212,
                    single_line_h(26),
                    "Active",
                    "sans",
                    26,
                    INK,
                    "center",
                );
            } else {
                b.pill_btn(&format!("dev:transfer:{idx}"), 956, y + 168, 228, 84, "Play Here", true, 26);
            }
        }

        y += card_h as i16;
        b.hairline(MARGIN, y, RIGHT_EDGE);
        y += 28;
    }

    draw_pager_bar(b, "dev:prev", "dev:next", page, total_pages, LIST_PAGER_Y);
}

// ---------------- Shared 4-Row Generous List Item & Pager ----------------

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
    let h: u16 = ROW_H as u16;
    draw_cover_thumb(b, asset_prefix, image_url, fallback_title, is_podcast, MARGIN, y + 50, 136);

    let text_x: i16 = 208;
    let (row_hit_w, text_w, chev_x) = if secondary.is_some() {
        (916u16, if show_chevron { 700u16 } else { 740u16 }, 926i16)
    } else {
        (CONTENT_W, if show_chevron { 948u16 } else { 996u16 }, 1176i16)
    };

    b.text(text_x, y + 48, text_w, single_line_h(36), title, "serif", 36, INK, "left");
    if !subtitle.is_empty() {
        b.text(text_x, y + 104, text_w, single_line_h(28), subtitle, "sans", 28, DARK, "left");
    }
    let badge_w: u16 = if progress_pct.is_some() { 260 } else { text_w };
    b.text(text_x, y + 154, badge_w, single_line_h(24), badge, "mono", 24, MID, "left");

    if let Some(pct) = progress_pct {
        let bx = 486i16;
        let bw = 280u16;
        b.fill(bx, y + 166, bw, 8, SOFT);
        let fw = ((u32::from(pct.min(100)) * u32::from(bw)) / 100) as u16;
        if fw > 0 {
            b.fill(bx, y + 166, fw, 8, INK);
        }
    }

    if show_chevron {
        b.text(chev_x, centered_y(y, h, 34), 32, single_line_h(34), "›", "sans", 34, MID, "right");
    }

    b.hit(primary_id, MARGIN, y + 4, row_hit_w, h - 8, title);

    if let Some((sec_id, sec_lbl)) = secondary {
        b.pill_btn(sec_id, 1000, y + 76, 216, 84, sec_lbl, false, 26);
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
        b.quiet_btn(prev_id, MARGIN, y, 224, 72, "← Prev", 26);
    }
    b.text(
        296,
        centered_y(y, 72, 24),
        672,
        single_line_h(24),
        format!("Page {} of {}", page + 1, total_pages.max(1)),
        "mono",
        24,
        MID,
        "center",
    );
    if page + 1 < total_pages {
        b.quiet_btn(next_id, 992, y, 224, 72, "Next →", 26);
    }
}

// ---------------- Screen 7: Gallery-Scale Welcome, Account & Native QR ----------------

fn lyrics_saved_badge(count: usize) -> String {
    if count == 1 {
        "1 lyric saved".into()
    } else {
        format!("{count} lyrics saved")
    }
}

fn draw_signed_out_welcome(b: &mut Builder, state: &AppState) {
    b.fill(0, 0, CANVAS_W, CANVAS_H, PAPER);
    b.quiet_btn("__close_plugin__", MARGIN, 18, 168, 72, "← Apps", 26);

    draw_soundwave_emblem(b, 632, 416, 112);

    b.text(132, 592, 1000, single_line_h(76), "Spotify", "display", 76, INK, "center");
    b.text_wrap(
        182,
        716,
        900,
        92,
        "Playback, library, and synced lyrics on E-Ink.",
        "serif",
        32,
        MID,
        "center",
        2,
    );
    b.hairline(532, 840, 732);

    b.pill_btn("auth:phone_qr", 312, 888, 640, 104, "Sign in with Phone (QR)", true, 32);
    b.quiet_btn("auth:enter_demo", 312, 1020, 640, 92, "Preview with Sample Music", 28);

    if !state.last_error.is_empty() {
        b.text(80, 1148, 1104, single_line_h(24), &state.last_error, "sans", 24, INK, "center");
    }
    b.text(
        80,
        1208,
        1104,
        single_line_h(24),
        "Scan with your phone  ·  No passwords to type",
        "mono",
        24,
        MID,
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

        b.circle(128, 258, 60, INK, true, 1);
        b.text(68, 218, 120, single_line_h(56), cover_initial(&name), "display", 56, PAPER, "center");
        b.text(220, 200, 996, single_line_h(44), format!("Connected as {name}"), "display", 44, INK, "left");
        b.text(220, 272, 996, single_line_h(28), plan_sub, "sans", 28, MID, "left");
        b.hairline(MARGIN, 356, RIGHT_EDGE);

        let mut y: i16 = 376;
        draw_account_row(
            b,
            y,
            "Open Player",
            "Return to Now Playing and playback controls",
            "›",
            "nav:now_playing",
        );
        y += 132;
        draw_account_row(
            b,
            y,
            "Refresh Account",
            "Verify your Spotify connection and update playback",
            "›",
            "auth:test",
        );
        y += 132;
        draw_account_row(
            b,
            y,
            "Clear Saved Lyrics",
            &format!("{saved} on this Kindle"),
            "Clear",
            "auth:clear_cache",
        );
        y += 132;
        draw_account_row(
            b,
            y,
            "Try Sample Preview",
            "Explore the player with built-in sample music",
            "›",
            "auth:toggle_demo",
        );
        y += 132;
        draw_account_row(
            b,
            y,
            "Sign Out",
            "Disconnect your Spotify account from this Kindle",
            "Sign Out",
            "auth:disconnect",
        );
    } else {
        draw_soundwave_emblem(b, 128, 258, 62);
        b.text(220, 200, 996, single_line_h(44), "Previewing Sample Music", "display", 44, INK, "left");
        b.text(
            220,
            272,
            996,
            single_line_h(28),
            format!("Connect Spotify for your music  ·  {saved}"),
            "sans",
            28,
            MID,
            "left",
        );
        b.pill_btn("auth:phone_qr", MARGIN, 368, 560, 88, "Sign in with Phone (QR)", true, 28);
        b.hairline(MARGIN, 488, RIGHT_EDGE);

        let mut y: i16 = 508;
        draw_account_row(
            b,
            y,
            "Open Player",
            "Keep browsing the sample player",
            "›",
            "nav:now_playing",
        );
        y += 132;
        draw_account_row(
            b,
            y,
            "Refresh Connection",
            "Check if Spotify sign-in has completed",
            "›",
            "auth:test",
        );
        y += 132;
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
    let h: u16 = 124;
    b.text(MARGIN, y + 22, 920, single_line_h(36), title, "serif", 36, INK, "left");
    b.text(MARGIN, y + 76, 920, single_line_h(26), subtitle, "sans", 26, MID, "left");
    let tr_sz = if trailing == "›" { 36 } else { 26 };
    b.text(
        1016,
        centered_y(y, h, tr_sz),
        200,
        single_line_h(tr_sz),
        trailing,
        "sans",
        tr_sz,
        if trailing == "Sign Out" { INK } else { MID },
        "right",
    );
    b.hit(action_id, MARGIN, y + 4, CONTENT_W, h - 8, title);
    b.hairline(MARGIN, y + 132, RIGHT_EDGE);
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
            poll_interval_ms: None,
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
            poll_interval_ms: None,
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
        poll_interval_ms: None,
    }
}
