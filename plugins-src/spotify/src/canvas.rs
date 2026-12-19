//! Swiss / Braun SK-4 / Teenage Engineering monochrome E-Ink UI renderer.
//!
//! - Full-canvas 1264x1680 studio screens for Now Playing, Lyrics, Library, Search, Queue, Devices.
//! - Native `full_canvas: false` screen for Setup, Auth Diagnostics, and OAuth2 PKCE QR Handoff
//!   (unlocks Calico OS native header `Config` button + scannable `qr_handoff` card).
//! - Strictly enforces non-overlapping HitRegions >= 48x48 and all commands inside [0..1264, 0..1680].

use crate::api::ApiConfig;
use crate::auth::format_expiry_countdown;
use crate::demo;
use crate::lyrics::active_line_index;
use crate::state::{
    format_followers, format_ms, AppState, DrillKind, LibraryTab, QueueTab, RepeatMode, Screen,
    SearchFilter, SleepTimer, TimeRange, PROGRESS_BAR_W, PROGRESS_BAR_X, VOLUME_BAR_W,
    VOLUME_BAR_X,
};
use serde::Serialize;

pub const CANVAS_W: u16 = 1264;
pub const CANVAS_H: u16 = 1680;

// Calico E-Ink Grayscale Palette
pub const INK: u8 = 0;
pub const DARK: u8 = 34;
pub const MID: u8 = 102;
pub const MUTED: u8 = 119;
pub const RULE: u8 = 170;
pub const SOFT: u8 = 221;
pub const PARCHMENT: u8 = 238;
pub const PAPER: u8 = 255;

// Icon sprite sheet indices (icons.png, 48x48 stride, dark ink)
const IC_PREV: u16 = 0;
const IC_RW15: u16 = 1;
const IC_FF15: u16 = 4;
const IC_NEXT: u16 = 5;
const IC_HEART: u16 = 6;
const IC_HEART_FILL: u16 = 7;
const IC_SHUFFLE: u16 = 8;
const IC_REPEAT: u16 = 9;
const IC_REPEAT_1: u16 = 10;
const IC_VOL: u16 = 11;
const IC_MUTE: u16 = 12;
const IC_MOON: u16 = 13;
const IC_SEARCH: u16 = 14;
const IC_QUEUE: u16 = 15;

// icons_nav.png indices (dark ink)
const NAV_PLAYING: u16 = 0;
const NAV_LIBRARY: u16 = 1;
const NAV_SEARCH: u16 = 2;
const NAV_LYRICS: u16 = 3;
const NAV_QUEUE: u16 = 4;
const NAV_DEVICES: u16 = 5;
const NAV_SETUP: u16 = 6;
const NAV_SYNC: u16 = 7;

// icons_light.png indices (white ink)
const ICL_PLAY: u16 = 0;
const ICL_PAUSE: u16 = 1;
const ICL_NAV_BASE: u16 = 2; // 2..=7 match NAV_PLAYING..=NAV_DEVICES

fn is_zero_u16(v: &u16) -> bool {
    *v == 0
}
fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}
fn is_zero_i16(v: &i16) -> bool {
    *v == 0
}
fn is_zero_i8(v: &i8) -> bool {
    *v == 0
}
fn is_false(v: &bool) -> bool {
    !*v
}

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
        #[serde(skip_serializing_if = "is_zero_u16")]
        src_x: u16,
        #[serde(skip_serializing_if = "is_zero_u16")]
        src_y: u16,
        #[serde(skip_serializing_if = "is_zero_u16")]
        src_w: u16,
        #[serde(skip_serializing_if = "is_zero_u16")]
        src_h: u16,
        dst_x: i16,
        dst_y: i16,
        #[serde(skip_serializing_if = "is_zero_u16")]
        dst_w: u16,
        #[serde(skip_serializing_if = "is_zero_u16")]
        dst_h: u16,
        #[serde(skip_serializing_if = "is_false")]
        flip_x: bool,
        #[serde(skip_serializing_if = "is_false")]
        tile: bool,
        #[serde(skip_serializing_if = "is_zero_u16")]
        frame_stride_x: u16,
        #[serde(skip_serializing_if = "is_zero_u8")]
        frame_count: u8,
        #[serde(skip_serializing_if = "is_zero_i16")]
        scroll_x_per_frame: i16,
        #[serde(skip_serializing_if = "is_zero_i8")]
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
}

struct Builder {
    cmds: Vec<CanvasCmd>,
}

impl Builder {
    fn new() -> Self {
        Self {
            cmds: Vec::with_capacity(220),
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

    fn icon(&mut self, sheet: &str, idx: u16, dst_x: i16, dst_y: i16, dst_size: u16) {
        self.cmds.push(CanvasCmd::BlitAsset {
            asset: sheet.into(),
            src_x: idx * 48,
            src_y: 0,
            src_w: 48,
            src_h: 48,
            dst_x,
            dst_y,
            dst_w: dst_size,
            dst_h: dst_size,
            flip_x: false,
            tile: false,
            frame_stride_x: 0,
            frame_count: 0,
            scroll_x_per_frame: 0,
            bob_y_px: 0,
        });
    }

    fn button(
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
        if active {
            self.fill(x, y, w, h, INK);
        } else {
            self.fill(x, y, w, h, PAPER);
            self.stroke(x, y, w, h, 2, INK);
        }
        let fg = if active { PAPER } else { INK };
        let ty = centered_y(y, h, size);
        self.text(x + 8, ty, w.saturating_sub(16), (size as u16) + 12, label, "sans", size, fg, "center");
        self.hit(id, x, y, w, h, label);
    }

    fn chip(
        &mut self,
        id: &str,
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        label: &str,
        active: bool,
    ) {
        if active {
            self.fill(x, y, w, h, INK);
        } else {
            self.fill(x, y, w, h, PARCHMENT);
            self.stroke(x, y, w, h, 1, RULE);
        }
        let fg = if active { PAPER } else { DARK };
        self.text(x + 6, centered_y(y, h, 18), w.saturating_sub(12), 28, label, "mono", 18, fg, "center");
        self.hit(id, x, y, w, h, label);
    }

    fn build(self, anim_frames: u8) -> PluginCanvas {
        PluginCanvas {
            width: CANVAS_W,
            height: CANVAS_H,
            background: PAPER,
            anim_frames,
            commands: self.cmds,
        }
    }
}

pub fn render_view(state: &AppState, cfg: &ApiConfig, now_ms: i64) -> ScreenView {
    if state.screen == Screen::Setup {
        return render_setup_native(state, cfg, now_ms);
    }

    let mut b = Builder::new();
    let mode_badge = state.connection_mode_label(cfg);
    let screen_title = match state.screen {
        Screen::NowPlaying => "SPOTIFY STUDIO",
        Screen::Lyrics => "SYNCED LYRICS",
        Screen::Library => "LIBRARY",
        Screen::Search => "SEARCH & MOODS",
        Screen::Queue => "QUEUE & HISTORY",
        Screen::Devices => "CONNECT DEVICES",
        Screen::Setup => "SETUP",
    };

    draw_header(&mut b, screen_title, mode_badge);
    draw_status_strip(&mut b, state, now_ms);

    let anim_frames = if state.is_playing && state.screen == Screen::NowPlaying && !state.add_to_playlist_open {
        4
    } else {
        0
    };

    if state.add_to_playlist_open {
        draw_add_to_playlist_modal(&mut b, state);
    } else {
        match state.screen {
            Screen::NowPlaying => draw_now_playing(&mut b, state, mode_badge, now_ms),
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
        Screen::Library if state.library_tab == LibraryTab::Playlists && state.drill_kind == DrillKind::None => {
            Some(SearchBarView {
                placeholder: "Enter new playlist name...".into(),
                query: String::new(),
                submit_action: "create_playlist".into(),
            })
        }
        Screen::Search => Some(SearchBarView {
            placeholder: "Search tracks, albums, artists, shows...".into(),
            query: state.search_query.clone(),
            submit_action: "spotify_search".into(),
        }),
        _ => None,
    };

    ScreenView {
        title: "Spotify".into(),
        subtitle: Some(mode_badge.into()),
        search_bar,
        status_banner: None,
        qr_handoff: None,
        full_canvas: true,
        canvas: Some(b.build(anim_frames)),
        items: Vec::new(),
        actions: Vec::new(),
        page: 0,
        total_pages: 1,
    }
}

// ---------------- Chrome: Header, Status Strip, Bottom Dock ----------------

fn draw_header(b: &mut Builder, title: &str, mode_badge: &str) {
    b.fill(0, 0, CANVAS_W, 112, PAPER);

    // ← Apps button (164x72)
    b.fill(48, 24, 164, 72, PAPER);
    b.stroke(48, 24, 164, 72, 2, INK);
    b.text(56, centered_y(24, 72, 20), 148, 32, "← Apps", "sans", 20, INK, "center");
    b.hit("__close_plugin__", 48, 24, 164, 72, "Close Spotify");

    // Brand Title + Mode Badge
    b.text(236, 26, 480, 44, title, "display", 32, INK, "left");
    let badge_w: u16 = if mode_badge == "BRIDGE" { 108 } else { 88 };
    b.fill(236, 72, badge_w, 26, if mode_badge == "LIVE" { INK } else { PARCHMENT });
    if mode_badge != "LIVE" {
        b.stroke(236, 72, badge_w, 26, 1, DARK);
    }
    b.text(
        236,
        75,
        badge_w,
        22,
        mode_badge,
        "mono",
        15,
        if mode_badge == "LIVE" { PAPER } else { INK },
        "center",
    );
    b.text(
        236 + badge_w as i16 + 14,
        74,
        360,
        24,
        "CALICO AUDIO DECK",
        "mono",
        15,
        MUTED,
        "left",
    );

    // Sync button (116x72)
    b.fill(872, 24, 116, 72, PAPER);
    b.stroke(872, 24, 116, 72, 2, INK);
    b.icon("icons_nav.png", NAV_SYNC, 882, 42, 36);
    b.text(922, centered_y(24, 72, 18), 60, 28, "Sync", "sans", 18, INK, "left");
    b.hit("sync_now", 872, 24, 116, 72, "Sync Spotify");

    // Setup button (120x72)
    b.fill(1000, 24, 120, 72, PAPER);
    b.stroke(1000, 24, 120, 72, 2, INK);
    b.icon("icons_nav.png", NAV_SETUP, 1008, 42, 36);
    b.text(1046, centered_y(24, 72, 18), 68, 28, "Setup", "sans", 18, INK, "left");
    b.hit("nav:setup", 1000, 24, 120, 72, "Setup and Auth");

    // Quick Settings / Frontlight (84x72)
    b.fill(1132, 24, 84, 72, PAPER);
    b.stroke(1132, 24, 84, 72, 2, INK);
    b.text(1136, centered_y(24, 72, 15), 76, 26, "LIGHT", "mono", 15, INK, "center");
    b.hit("__quick_settings__", 1132, 24, 84, 72, "Quick Settings");

    // Crisp 2px Swiss rule under header
    b.line(48, 110, 1216, 110, 3, INK);
}

fn draw_status_strip(b: &mut Builder, state: &AppState, now_ms: i64) {
    let has_err = !state.last_error.is_empty();
    let bg = if has_err { DARK } else { PARCHMENT };
    let fg = if has_err { PAPER } else { DARK };
    b.fill(48, 122, 1168, 50, bg);
    b.stroke(48, 122, 1168, 50, 1, if has_err { INK } else { RULE });

    let left_text = if has_err {
        state.last_error.as_str()
    } else if !state.status_message.is_empty() {
        state.status_message.as_str()
    } else {
        "Ready."
    };
    b.text(64, centered_y(122, 50, 17), 860, 28, left_text, "mono", 17, fg, "left");

    let right_text = if state.sleep_timer != SleepTimer::Off {
        format!("SLEEP {}", state.sleep_remaining_label(now_ms))
    } else if state.last_http_status > 0 {
        format!("HTTP {}", state.last_http_status)
    } else {
        format!("VOL {}%", state.volume_percent)
    };
    b.text(
        940,
        centered_y(122, 50, 16),
        260,
        26,
        right_text,
        "mono",
        16,
        if has_err { PAPER } else { MID },
        "right",
    );
}

fn draw_bottom_dock(b: &mut Builder, active: Screen) {
    b.line(48, 1536, 1216, 1536, 3, INK);
    let tabs = [
        (Screen::NowPlaying, "nav:now_playing", "Playing", NAV_PLAYING),
        (Screen::Library, "nav:library", "Library", NAV_LIBRARY),
        (Screen::Search, "nav:search", "Search", NAV_SEARCH),
        (Screen::Lyrics, "nav:lyrics", "Lyrics", NAV_LYRICS),
        (Screen::Queue, "nav:queue", "Queue", NAV_QUEUE),
        (Screen::Devices, "nav:devices", "Devices", NAV_DEVICES),
    ];
    let tab_w: i16 = 186;
    let gap: i16 = 10;
    let y: i16 = 1548;
    let h: u16 = 104;
    for (i, (scr, id, label, icon_idx)) in tabs.iter().enumerate() {
        let x = 48 + (i as i16) * (tab_w + gap);
        let is_active = *scr == active;
        if is_active {
            b.fill(x, y, tab_w as u16, h, INK);
            b.icon("icons_light.png", ICL_NAV_BASE + *icon_idx, x + 73, y + 14, 40);
            b.text(x + 6, y + 62, (tab_w - 12) as u16, 28, *label, "sans", 18, PAPER, "center");
        } else {
            b.fill(x, y, tab_w as u16, h, PAPER);
            b.stroke(x, y, tab_w as u16, h, 1, RULE);
            b.icon("icons_nav.png", *icon_idx, x + 73, y + 14, 40);
            b.text(x + 6, y + 62, (tab_w - 12) as u16, 28, *label, "sans", 18, DARK, "center");
        }
        b.hit(*id, x, y, tab_w as u16, h, *label);
    }
}

// ---------------- Screen 1: Flagship Now Playing Studio ----------------

fn draw_now_playing(b: &mut Builder, state: &AppState, mode_badge: &str, now_ms: i64) {
    let track = state.current_track.as_ref();
    let is_ep = track.is_some_and(|t| t.is_episode);

    // 1. Hero Turntable / Vinyl Sleeve Card (48, 188, 1168x504)
    b.fill(48, 188, 1168, 504, PAPER);
    b.stroke(48, 188, 1168, 504, 2, INK);
    // Subtle recessed platter bay on left
    b.fill(64, 204, 484, 472, PARCHMENT);
    b.stroke(64, 204, 484, 472, 1, RULE);

    if is_ep {
        b.fill(144, 276, 320, 320, PAPER);
        b.stroke(144, 276, 320, 320, 2, INK);
        b.cmds.push(CanvasCmd::BlitAsset {
            asset: "podcast.png".into(),
            src_x: 0,
            src_y: 0,
            src_w: 240,
            src_h: 240,
            dst_x: 184,
            dst_y: 316,
            dst_w: 240,
            dst_h: 240,
            flip_x: false,
            tile: false,
            frame_stride_x: 0,
            frame_count: 0,
            scroll_x_per_frame: 0,
            bob_y_px: 0,
        });
        b.text(144, 616, 320, 28, "PODCAST BROADCAST", "mono", 16, MID, "center");
    } else {
        // Rotating 4-frame Vinyl Disc
        b.cmds.push(CanvasCmd::BlitAsset {
            asset: "vinyl.png".into(),
            src_x: 0,
            src_y: 0,
            src_w: 384,
            src_h: 384,
            dst_x: 78,
            dst_y: 248,
            dst_w: 384,
            dst_h: 384,
            flip_x: false,
            tile: false,
            frame_stride_x: 384,
            frame_count: if state.is_playing { 4 } else { 1 },
            scroll_x_per_frame: 0,
            bob_y_px: 0,
        });
        // Tonearm: frame 0 parked, frame 1 playing on groove
        b.cmds.push(CanvasCmd::BlitAsset {
            asset: "tonearm.png".into(),
            src_x: if state.is_playing { 144 } else { 0 },
            src_y: 0,
            src_w: 144,
            src_h: 384,
            dst_x: 398,
            dst_y: 248,
            dst_w: 144,
            dst_h: 384,
            flip_x: false,
            tile: false,
            frame_stride_x: 0,
            frame_count: 0,
            scroll_x_per_frame: 0,
            bob_y_px: 0,
        });
        // Corner screw accents on Braun platter plinth
        for (sx, sy) in [(82, 222), (530, 222), (82, 658), (530, 658)] {
            b.circle(sx, sy, 5, RULE, true, 1);
            b.circle(sx, sy, 5, DARK, false, 1);
        }
    }

    // Right metadata column (x=572..1192, w=620)
    b.text(
        572,
        214,
        260,
        28,
        if is_ep { "NOW STREAMING EPISODE" } else { "NOW PLAYING" },
        "mono",
        17,
        MID,
        "left",
    );
    // Track / State pill
    let kind_lbl = if state.is_playing {
        if is_ep { "PLAYING · PODCAST" } else { "PLAYING · VINYL" }
    } else {
        "PAUSED"
    };
    b.fill(838, 210, 240, 34, if state.is_playing { INK } else { PARCHMENT });
    if !state.is_playing {
        b.stroke(838, 210, 240, 34, 1, INK);
    }
    b.text(
        838,
        217,
        240,
        22,
        kind_lbl,
        "mono",
        15,
        if state.is_playing { PAPER } else { INK },
        "center",
    );
    // Animated EQ Bars
    b.cmds.push(CanvasCmd::BlitAsset {
        asset: "eq_bars.png".into(),
        src_x: 0,
        src_y: 0,
        src_w: 80,
        src_h: 44,
        dst_x: 1104,
        dst_y: 204,
        dst_w: 80,
        dst_h: 44,
        flip_x: false,
        tile: false,
        frame_stride_x: 80,
        frame_count: if state.is_playing { 4 } else { 1 },
        scroll_x_per_frame: 0,
        bob_y_px: 0,
    });

    b.line(572, 256, 1192, 256, 1, RULE);

    let title = track
        .map(|t| t.name.as_str())
        .unwrap_or("No track active");
    let artist = track
        .map(|t| {
            if t.artists.is_empty() {
                "Connect a device or choose from Library"
            } else {
                t.artists.as_str()
            }
        })
        .unwrap_or("Select Demo or configure Spotify in Setup");
    let album_meta = track
        .map(|t| {
            let mut s = if t.album.is_empty() {
                String::new()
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
                s.push_str("[E]");
            }
            s
        })
        .unwrap_or_default();

    b.text_wrap(572, 272, 620, 116, title, "display", 40, INK, "left", 2);
    b.text(572, 396, 620, 42, artist, "sans", 26, DARK, "left");
    b.text(572, 444, 620, 34, album_meta, "serif", 20, MID, "left");

    // Active Connect Device Pill (tap -> Devices)
    let dev_label = state
        .active_device()
        .map(|d| format!("{}  ·  {}", d.name, d.device_type.to_uppercase()))
        .unwrap_or_else(|| "No Active Device — Tap to Select".into());
    b.fill(572, 498, 620, 62, PARCHMENT);
    b.stroke(572, 498, 620, 62, 2, INK);
    b.icon("icons_nav.png", NAV_DEVICES, 586, 511, 36);
    b.text(632, centered_y(498, 62, 19), 460, 30, dev_label, "sans", 19, INK, "left");
    b.text(1092, centered_y(498, 62, 16), 88, 24, "SWITCH ›", "mono", 15, MID, "right");
    b.hit("nav:devices", 572, 498, 620, 62, "Switch Connect Device");

    // Audio-Features 4-Cell Swiss Telemetry Strip
    let feat = track
        .and_then(|t| {
            t.features
                .as_ref()
                .or_else(|| state.features_cache.get(&t.id))
        });
    let cells = if is_ep {
        [
            ("FORMAT", "AUDIO".to_string()),
            ("LENGTH", format_ms(track.map(|t| t.duration_ms).unwrap_or(0))),
            ("MODE", mode_badge.to_string()),
            ("SKIP", "-15/+30".to_string()),
        ]
    } else {
        [
            ("BPM", feat.map(|f| f.bpm_label()).unwrap_or_else(|| "—".into())),
            ("KEY", feat.map(|f| f.key_label()).unwrap_or_else(|| "—".into())),
            ("ENERGY", feat.map(|f| f.energy_pct()).unwrap_or_else(|| "—".into())),
            ("ACOUSTIC", feat.map(|f| f.acoustic_pct()).unwrap_or_else(|| "—".into())),
        ]
    };
    let cw: i16 = 148;
    let cgap: i16 = 9;
    for (i, (k, v)) in cells.iter().enumerate() {
        let cx = 572 + (i as i16) * (cw + cgap);
        b.fill(cx, 578, cw as u16, 92, PAPER);
        b.stroke(cx, 578, cw as u16, 92, 1, RULE);
        b.text(cx + 6, 590, (cw - 12) as u16, 22, *k, "mono", 15, MUTED, "center");
        b.text(cx + 6, 620, (cw - 12) as u16, 38, v.clone(), "sans", 26, INK, "center");
    }

    // 2. Progress & Tap-to-Seek Bar (handled via CanvasTap — ZERO overlapping HitRegion!)
    let pos_ms = state.estimated_progress_ms(now_ms);
    let dur_ms = track.map(|t| t.duration_ms).unwrap_or(0);
    b.text(48, 748, 100, 36, format_ms(pos_ms), "mono", 20, INK, "left");
    b.text(1116, 748, 100, 36, format_ms(dur_ms), "mono", 20, INK, "right");

    let bx = PROGRESS_BAR_X as i16;
    let bw = PROGRESS_BAR_W;
    b.fill(bx, 756, bw, 20, PARCHMENT);
    b.stroke(bx, 756, bw, 20, 2, INK);
    let fill_w = if dur_ms > 0 {
        ((pos_ms.min(dur_ms) * u64::from(bw)) / dur_ms) as u16
    } else {
        0
    };
    if fill_w > 0 {
        b.fill(bx, 756, fill_w, 20, INK);
    }
    let knob_x = (bx + fill_w as i16).clamp(bx + 10, bx + bw as i16 - 10);
    b.circle(knob_x, 766, 15, PAPER, true, 1);
    b.circle(knob_x, 766, 15, INK, false, 3);
    b.circle(knob_x, 766, 5, INK, true, 1);

    // Subtle quarter tick marks above the rail (keeps caption below clean & uncrowded)
    for q in 1..4u16 {
        let tx = bx + ((bw * q) / 4) as i16;
        b.line(tx, 742, tx, 750, 1, RULE);
    }
    b.text(
        160,
        794,
        944,
        24,
        format!(
            "TAP PROGRESS BAR TO SEEK   ·   SLEEP: {}   ·   QUEUE: {} UP NEXT",
            state.sleep_remaining_label(now_ms),
            state.queue_items.len()
        ),
        "mono",
        15,
        MUTED,
        "center",
    );

    // 3. Tactile Transport Deck (y=844..1000)
    // Prev (48, 856, 186x132)
    draw_transport_btn(b, "ctl:prev", 48, 856, 186, 132, IC_PREV, "PREV", false);
    // -15s (250, 856, 186x132)
    draw_transport_btn(b, "ctl:back15", 250, 856, 186, 132, IC_RW15, "-15s", false);

    // Bold Primary PLAY / PAUSE (452, 844, 360x156)
    b.fill(452, 844, 360, 156, INK);
    b.stroke(452, 844, 360, 156, 3, INK);
    b.icon(
        "icons_light.png",
        if state.is_playing { ICL_PAUSE } else { ICL_PLAY },
        602,
        866,
        60,
    );
    b.text(
        460,
        940,
        344,
        38,
        if state.is_playing { "PAUSE" } else { "PLAY" },
        "sans",
        26,
        PAPER,
        "center",
    );
    b.hit("ctl:toggle", 452, 844, 360, 156, if state.is_playing { "Pause" } else { "Play" });

    // +15s / +30s (828, 856, 186x132)
    draw_transport_btn(
        b,
        "ctl:fwd15",
        828,
        856,
        186,
        132,
        IC_FF15,
        if is_ep { "+30s" } else { "+15s" },
        false,
    );
    // Next (1030, 856, 186x132)
    draw_transport_btn(b, "ctl:next", 1030, 856, 186, 132, IC_NEXT, "NEXT", false);

    // 4. Playback Utility Strip (y=1028..1136) — 4 equal tactile toggles (280x104, gap 16)
    draw_utility_toggle(
        b,
        "ctl:shuffle",
        48,
        1028,
        280,
        104,
        IC_SHUFFLE,
        if state.shuffle { "SHUFFLE · ON" } else { "SHUFFLE · OFF" },
        state.shuffle,
    );
    let rep_icon = if state.repeat == RepeatMode::Track {
        IC_REPEAT_1
    } else {
        IC_REPEAT
    };
    draw_utility_toggle(
        b,
        "ctl:repeat",
        344,
        1028,
        280,
        104,
        rep_icon,
        &format!("REPEAT · {}", state.repeat.short_label()),
        state.repeat != RepeatMode::Off,
    );
    let is_ep = state.current_track.as_ref().is_some_and(|t| t.is_episode);
    if is_ep {
        b.fill(640, 1028, 280, 104, PARCHMENT);
        b.stroke(640, 1028, 280, 104, 1, RULE);
        b.text(648, centered_y(1028, 104, 17), 264, 28, "LIKES · N/A (PODCAST)", "mono", 16, MUTED, "center");
    } else {
        draw_utility_toggle(
            b,
            "ctl:like",
            640,
            1028,
            280,
            104,
            if state.current_liked { IC_HEART_FILL } else { IC_HEART },
            if state.current_liked { "LIKED · SAVED" } else { "SAVE TRACK" },
            state.current_liked,
        );
    }
    draw_utility_toggle(
        b,
        "ctl:sleep",
        936,
        1028,
        280,
        104,
        IC_MOON,
        &format!("SLEEP · {}", state.sleep_remaining_label(now_ms)),
        state.sleep_timer != SleepTimer::Off,
    );

    // 5. Volume Console (y=1168..1284) — bar handled via CanvasTap!
    b.fill(48, 1168, 1168, 116, PARCHMENT);
    b.stroke(48, 1168, 1168, 116, 2, INK);

    b.button("ctl:vol_down", 68, 1188, 148, 76, "VOL -10", false, 18);
    let muted = state.volume_percent == 0;
    b.fill(232, 1188, 148, 76, if muted { INK } else { PAPER });
    if !muted {
        b.stroke(232, 1188, 148, 76, 2, INK);
    }
    b.icon("icons.png", if muted { IC_MUTE } else { IC_VOL }, 246, 1208, 36);
    b.text(
        288,
        centered_y(1188, 76, 18),
        84,
        28,
        if muted { "MUTED" } else { "MUTE" },
        "sans",
        18,
        if muted { PAPER } else { INK },
        "left",
    );
    b.hit("ctl:mute", 232, 1188, 148, 76, "Mute Toggle");

    // Volume bar ticks (visual + CanvasTap target x=416..892)
    let vx = VOLUME_BAR_X as i16;
    let vw = VOLUME_BAR_W;
    b.fill(vx, 1214, vw, 24, PAPER);
    b.stroke(vx, 1214, vw, 24, 2, INK);
    let vfill = ((u32::from(state.volume_percent) * u32::from(vw)) / 100) as u16;
    if vfill > 0 {
        b.fill(vx, 1214, vfill, 24, INK);
    }
    for step in 1..10u16 {
        let tx = vx + ((vw * step) / 10) as i16;
        b.line(tx, 1244, tx, 1254, 1, MUTED);
    }
    let vknob = (vx + vfill as i16).clamp(vx + 8, vx + vw as i16 - 8);
    b.circle(vknob, 1226, 14, PAPER, true, 1);
    b.circle(vknob, 1226, 14, INK, false, 3);
    b.text(vx, 1182, vw, 22, "TAP BAR TO SET VOLUME", "mono", 14, MUTED, "center");

    b.text(
        916,
        centered_y(1188, 76, 26),
        112,
        40,
        format!("{}%", state.volume_percent),
        "mono",
        26,
        INK,
        "right",
    );
    b.button("ctl:vol_up", 1048, 1188, 148, 76, "VOL +10", false, 18);

    // 6. Quick Context Strip (y=1312..1512)
    // Left Card: Synced Lyrics Peek
    b.fill(48, 1312, 574, 200, PAPER);
    b.stroke(48, 1312, 574, 200, 2, INK);
    b.icon("icons_nav.png", NAV_LYRICS, 72, 1330, 32);
    b.text(114, 1332, 340, 26, "SYNCED LYRICS", "mono", 16, MID, "left");
    b.text(468, 1332, 134, 26, "OPEN ›", "mono", 16, INK, "right");
    b.line(72, 1368, 598, 1368, 1, RULE);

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
        _ => ("Tap to fetch synced LRCLIB lyrics", "Tap any timestamped line to seek Spotify"),
    };
    b.text_wrap(72, 1384, 526, 62, cur_line, "serif", 24, INK, "left", 2);
    b.text(72, 1458, 526, 30, nxt_line, "serif", 19, MUTED, "left");
    b.hit("nav:lyrics", 48, 1312, 574, 200, "Open Lyrics Reader");

    // Right Card: Up Next & Quick Actions (non-overlapping top info + bottom buttons)
    b.fill(642, 1312, 574, 200, PAPER);
    b.stroke(642, 1312, 574, 200, 2, INK);
    b.icon("icons.png", IC_QUEUE, 666, 1330, 32);
    b.text(708, 1332, 340, 26, "UP NEXT IN QUEUE", "mono", 16, MID, "left");
    b.text(1062, 1332, 134, 26, "QUEUE ›", "mono", 16, INK, "right");
    b.line(666, 1368, 1192, 1368, 1, RULE);
    if let Some(next_item) = state.queue_items.first() {
        b.text(666, 1378, 526, 30, &next_item.track.name, "serif", 22, INK, "left");
        b.text(666, 1406, 526, 24, &next_item.track.artists, "sans", 17, MUTED, "left");
    } else {
        b.text(666, 1386, 526, 30, "Queue is empty — browse Library or Search", "sans", 19, MUTED, "left");
    }
    b.hit("nav:queue", 642, 1312, 574, 118, "Open Queue");

    if is_ep {
        for (bx, lbl) in [(666i16, "Playlists: N/A"), (938i16, "Radio: N/A")] {
            b.fill(bx, 1438, 254, 58, PARCHMENT);
            b.stroke(bx, 1438, 254, 58, 1, RULE);
            b.text(bx + 6, centered_y(1438, 58, 17), 242, 26, lbl, "sans", 17, MUTED, "center");
        }
    } else {
        b.button("open:add_to_playlist", 666, 1438, 254, 58, "+ Add to Playlist", false, 18);
        b.button("radio:current", 938, 1438, 254, 58, "Start Track Radio", false, 18);
    }
}

fn draw_transport_btn(
    b: &mut Builder,
    id: &str,
    x: i16,
    y: i16,
    w: u16,
    h: u16,
    icon_idx: u16,
    label: &str,
    active: bool,
) {
    b.fill(x, y, w, h, if active { INK } else { PAPER });
    b.stroke(x, y, w, h, 2, INK);
    b.icon("icons.png", icon_idx, x + ((w - 48) / 2) as i16, y + 24, 48);
    b.text(x + 8, y + 84, w.saturating_sub(16), 28, label, "mono", 17, if active { PAPER } else { DARK }, "center");
    b.hit(id, x, y, w, h, label);
}

fn draw_utility_toggle(
    b: &mut Builder,
    id: &str,
    x: i16,
    y: i16,
    w: u16,
    h: u16,
    icon_idx: u16,
    label: &str,
    active: bool,
) {
    b.fill(x, y, w, h, if active { SOFT } else { PAPER });
    b.stroke(x, y, w, h, if active { 3 } else { 1 }, if active { INK } else { RULE });
    if active {
        b.fill(x, y, 10, h, INK);
    }
    b.icon("icons.png", icon_idx, x + 26, y + 32, 40);
    b.text(x + 76, centered_y(y, h, 18), w.saturating_sub(88), 28, label, "mono", 17, INK, "left");
    b.hit(id, x, y, w, h, label);
}

// ---------------- Add-to-Playlist Picker Modal ----------------

fn draw_add_to_playlist_modal(b: &mut Builder, state: &AppState) {
    b.fill(48, 192, 1168, 1320, PAPER);
    b.stroke(48, 192, 1168, 1320, 3, INK);
    let title = state
        .current_track
        .as_ref()
        .map(|t| format!("ADD \"{}\" TO PLAYLIST", t.name))
        .unwrap_or_else(|| "ADD TO PLAYLIST".into());
    b.text(80, 224, 900, 44, title, "display", 30, INK, "left");
    b.button("modal:close", 1016, 214, 168, 64, "Cancel", false, 20);
    b.line(80, 294, 1184, 294, 2, INK);

    if state.playlists.is_empty() {
        b.text(80, 360, 1100, 48, "No playlists available. Create one in Library → Playlists.", "serif", 24, MUTED, "center");
        return;
    }
    let per_page = 7usize;
    let total_pages = state.playlists.len().div_ceil(per_page).max(1);
    let page = state.add_to_playlist_page.min(total_pages - 1);
    let start = page * per_page;
    let mut y: i16 = 320;
    for (off, pl) in state.playlists.iter().skip(start).take(per_page).enumerate() {
        let i = start + off;
        b.fill(80, y, 1104, 116, PAPER);
        b.stroke(80, y, 1104, 116, 1, INK);
        b.text(108, y + 22, 820, 38, &pl.name, "serif", 26, INK, "left");
        b.text(
            108,
            y + 66,
            820,
            28,
            format!("{} tracks  ·  {}", pl.track_count, pl.owner),
            "mono",
            17,
            MUTED,
            "left",
        );
        b.button(&format!("pl:add_cur:{i}"), 968, y + 26, 190, 64, "Add Here", true, 20);
        y += 132;
    }
    if total_pages > 1 {
        draw_pager_bar(b, "modal:prev", "modal:next", page, total_pages, 1420);
    }
}

// ---------------- Screen 2: Synced Lyrics Reader ----------------

fn draw_lyrics(b: &mut Builder, state: &AppState, now_ms: i64) {
    let track = state.current_track.as_ref();
    let pos_ms = state.estimated_progress_ms(now_ms);

    // Header control bar (y=188..280)
    b.fill(48, 188, 1168, 92, PAPER);
    b.stroke(48, 188, 1168, 92, 2, INK);
    let hdr_title = track
        .map(|t| format!("{} — {}", t.name, t.artists))
        .unwrap_or_else(|| "No active track".into());
    b.text(72, 206, 620, 34, hdr_title, "serif", 24, INK, "left");
    let src_tag = match &state.current_lyrics {
        Some(l) if l.synced => format!("SYNCED · {} · TAP ANY LINE TO SEEK", l.source),
        Some(l) if l.instrumental => "INSTRUMENTAL TRACK".into(),
        Some(l) => format!("PLAIN LYRICS · {}", l.source),
        None => "NO LYRICS LOADED".into(),
    };
    b.text(72, 244, 620, 24, src_tag, "mono", 15, MUTED, "left");

    // Font size pills S / M / L + Follow + Refresh
    b.chip("lyrics:size:s", 708, 206, 64, 56, "S", matches!(state.lyric_size, crate::state::LyricSize::Small));
    b.chip("lyrics:size:m", 782, 206, 64, 56, "M", matches!(state.lyric_size, crate::state::LyricSize::Medium));
    b.chip("lyrics:size:l", 856, 206, 64, 56, "L", matches!(state.lyric_size, crate::state::LyricSize::Large));
    b.button("lyrics:follow", 936, 206, 122, 56, "Follow", false, 18);
    b.button("lyrics:refresh", 1070, 206, 126, 56, "Refresh", false, 18);

    // Lyrics Body (y=296..1360)
    b.fill(48, 296, 1168, 1068, PAPER);
    b.stroke(48, 296, 1168, 1068, 1, RULE);

    let per_page = state.lyric_size.lines_per_page();
    let row_h = state.lyric_size.row_h();
    let font_px = state.lyric_size.font_px();
    let total_pages = state.lyrics_total_pages();
    let page = state.lyrics_page.min(total_pages - 1);

    if let Some(lyr) = &state.current_lyrics {
        if lyr.lines.is_empty() {
            b.text(80, 740, 1104, 48, "No lyric lines available.", "serif", 26, MUTED, "center");
        } else {
            let active_idx = active_line_index(&lyr.lines, pos_ms);
            let start = page * per_page;
            let mut y: i16 = 324;
            for (offset, line) in lyr.lines.iter().skip(start).take(per_page).enumerate() {
                let global_idx = start + offset;
                let is_active = active_idx == Some(global_idx);
                if y + row_h as i16 > 1344 {
                    break;
                }
                if is_active {
                    b.fill(68, y, 1128, row_h - 6, PARCHMENT);
                    b.fill(68, y, 10, row_h - 6, INK);
                }
                let ts_str = line
                    .time_ms
                    .map(format_ms)
                    .unwrap_or_else(|| "  —  ".into());
                b.text(
                    96,
                    centered_y(y, row_h - 6, 18),
                    108,
                    28,
                    ts_str,
                    "mono",
                    18,
                    if is_active { INK } else { MUTED },
                    "left",
                );
                b.text_wrap(
                    212,
                    y + 12,
                    964,
                    row_h - 24,
                    &line.text,
                    if is_active { "serif" } else { "serif" },
                    font_px,
                    if is_active { INK } else { DARK },
                    "left",
                    2,
                );
                if let Some(ms) = line.time_ms {
                    b.hit(
                        format!("lyrics:seek:{ms}"),
                        68,
                        y,
                        1128,
                        row_h - 6,
                        format!("Seek to {}", format_ms(ms)),
                    );
                }
                y += row_h as i16;
            }
        }
    } else {
        b.text(80, 680, 1104, 48, "Lyrics not loaded yet.", "display", 32, DARK, "center");
        b.text(
            80,
            740,
            1104,
            36,
            "Tap Refresh above to query LRCLIB for synced lyrics.",
            "sans",
            22,
            MUTED,
            "center",
        );
    }

    // Pagination + Mini Playback Bar (y=1380..1516)
    draw_pager_bar(b, "lyrics:prev", "lyrics:next", page, total_pages, 1380);
    let dur_ms = track.map(|t| t.duration_ms).unwrap_or(0);
    b.fill(48, 1446, 1168, 70, PARCHMENT);
    b.stroke(48, 1446, 1168, 70, 2, INK);
    b.button("ctl:prev", 60, 1455, 112, 52, "Prev", false, 18);
    b.button(
        "ctl:toggle",
        184,
        1455,
        152,
        52,
        if state.is_playing { "Pause" } else { "Play" },
        true,
        18,
    );
    b.button("ctl:next", 348, 1455, 112, 52, "Next", false, 18);
    b.text(
        484,
        centered_y(1446, 70, 19),
        708,
        30,
        format!("{} / {}   ·   {}", format_ms(pos_ms), format_ms(dur_ms), if state.is_playing { "PLAYING" } else { "PAUSED" }),
        "mono",
        19,
        INK,
        "right",
    );
}

// ---------------- Screen 3: Library & Discovery Explorer ----------------

fn draw_library(b: &mut Builder, state: &AppState) {
    // Sub-tabs row (y=188..258) — 5 tabs, 224x70, gap 12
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
    for (i, (tab, id, label)) in tabs.iter().enumerate() {
        let x = 48 + (i as i16) * (224 + 12);
        b.button(id, x, 188, 224, 68, label, *tab == active_tab, 20);
    }

    // Sub-header / Drill-down / Action row (y=270..344)
    if state.drill_kind != DrillKind::None {
        b.fill(48, 270, 1168, 72, PARCHMENT);
        b.stroke(48, 270, 1168, 72, 1, INK);
        b.button("lib:back", 60, 278, 132, 56, "← Back", false, 18);
        b.text(210, centered_y(270, 72, 24), 790, 36, &state.drill_title, "display", 26, INK, "left");
        if state.drill_kind != DrillKind::Show {
            b.button("lib:play_drill_all", 1020, 278, 180, 56, "Play All", true, 19);
        }
    } else if state.library_tab == LibraryTab::Playlists {
        b.fill(48, 270, 1168, 72, PARCHMENT);
        b.stroke(48, 270, 1168, 72, 1, RULE);
        let pl_tot = state.playlists_total.max(state.playlists.len());
        let pl_msg = if pl_tot > state.playlists.len() {
            let a = state.playlists_offset + 1;
            let z = state.playlists_offset + state.playlists.len();
            format!("{pl_tot} playlists (loaded {a}–{z})")
        } else {
            format!("{pl_tot} playlists in your library")
        };
        b.text(
            72,
            centered_y(270, 72, 19),
            800,
            30,
            pl_msg,
            "mono",
            18,
            DARK,
            "left",
        );
        b.button("__search__:create_playlist", 936, 278, 264, 56, "+ New Playlist", true, 19);
    } else if state.library_tab == LibraryTab::Top {
        b.fill(48, 270, 1168, 72, PARCHMENT);
        b.stroke(48, 270, 1168, 72, 1, RULE);
        b.chip("lib:top_tracks", 64, 280, 148, 52, "Tracks", !state.top_show_artists);
        b.chip("lib:top_artists", 224, 280, 148, 52, "Artists", state.top_show_artists);
        b.chip("lib:range:short", 692, 280, 160, 52, "4 Weeks", state.top_range == TimeRange::ShortTerm);
        b.chip("lib:range:medium", 864, 280, 164, 52, "6 Months", state.top_range == TimeRange::MediumTerm);
        b.chip("lib:range:long", 1040, 280, 160, 52, "All Time", state.top_range == TimeRange::LongTerm);
    } else {
        b.fill(48, 270, 1168, 72, PARCHMENT);
        b.stroke(48, 270, 1168, 72, 1, RULE);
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
        b.text(72, centered_y(270, 72, 19), 900, 30, msg, "mono", 18, DARK, "left");
    }

    // List rows (y=360..1436, 6 cards x 162px + 14px gap = 1042px)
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
        b.fill(48, 368, 1168, 220, PAPER);
        b.stroke(48, 368, 1168, 220, 1, RULE);
        b.text(80, 444, 1104, 42, "Nothing here yet — tap Sync or explore Search.", "serif", 24, MUTED, "center");
    }

    let mut y: i16 = 364;
    match state.drill_kind {
        DrillKind::Playlist | DrillKind::Album | DrillKind::Radio => {
            for (offset, tr) in state.drill_tracks.iter().skip(start).take(per_page).enumerate() {
                let idx = start + offset;
                draw_list_card(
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
                y += 174;
            }
        }
        DrillKind::Show => {
            for (offset, ep) in state.drill_episodes.iter().skip(start).take(per_page).enumerate() {
                let idx = start + offset;
                let progress = if ep.fully_played {
                    Some((100, "PLAYED".to_string()))
                } else if ep.duration_ms > 0 && ep.resume_position_ms > 0 {
                    let pct = ((ep.resume_position_ms * 100) / ep.duration_ms).min(100) as u8;
                    Some((pct, format!("RESUME {}", format_ms(ep.resume_position_ms))))
                } else {
                    None
                };
                draw_list_card(
                    b,
                    y,
                    &ep.name,
                    &format!("{}  ·  {}", ep.release_date, format_ms(ep.duration_ms)),
                    &progress.as_ref().map(|p| p.1.clone()).unwrap_or_else(|| "UNPLAYED".into()),
                    &format!("ep:play:{idx}"),
                    if ep.resume_position_ms > 0 && !ep.fully_played { "Resume" } else { "Play" },
                    None,
                    progress.map(|p| p.0),
                );
                y += 174;
            }
        }
        DrillKind::None => match state.library_tab {
            LibraryTab::Playlists => {
                for (offset, pl) in state.playlists.iter().skip(start).take(per_page).enumerate() {
                    let idx = start + offset;
                    draw_list_card(
                        b,
                        y,
                        &pl.name,
                        &format!("{}  ·  {}", pl.owner, pl.description),
                        &format!("{} TRACKS", pl.track_count),
                        &format!("pl:open:{idx}"),
                        "Open",
                        Some((&format!("pl:play:{idx}"), "Play")),
                        None,
                    );
                    y += 174;
                }
            }
            LibraryTab::Liked => {
                for (offset, tr) in state.liked_tracks.iter().skip(start).take(per_page).enumerate() {
                    let idx = start + offset;
                    draw_list_card(
                        b,
                        y,
                        &tr.name,
                        &format!("{}  ·  {}", tr.artists, tr.album),
                        &format_ms(tr.duration_ms),
                        &format!("liked:play:{idx}"),
                        "Play",
                        Some((&format!("liked:unlike:{idx}"), "Unlike")),
                        None,
                    );
                    y += 174;
                }
            }
            LibraryTab::Albums => {
                for (offset, alb) in state.albums.iter().skip(start).take(per_page).enumerate() {
                    let idx = start + offset;
                    draw_list_card(
                        b,
                        y,
                        &alb.name,
                        &format!("{}  ·  {}", alb.artist, alb.year),
                        &format!("{} TRACKS", alb.track_count),
                        &format!("alb:open:{idx}"),
                        "Open",
                        Some((&format!("alb:play:{idx}"), "Play")),
                        None,
                    );
                    y += 174;
                }
            }
            LibraryTab::Podcasts => {
                for (offset, show) in state.shows.iter().skip(start).take(per_page).enumerate() {
                    let idx = start + offset;
                    draw_list_card(
                        b,
                        y,
                        &show.name,
                        &show.publisher,
                        &format!("{} EPISODES", show.episode_count),
                        &format!("show:open:{idx}"),
                        "Episodes",
                        None,
                        None,
                    );
                    y += 174;
                }
            }
            LibraryTab::Top => {
                if state.top_show_artists {
                    for (offset, art) in state.top_artists.iter().skip(start).take(per_page).enumerate() {
                        let idx = start + offset;
                        draw_list_card(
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
                        y += 174;
                    }
                } else {
                    for (offset, tr) in state.top_tracks.iter().skip(start).take(per_page).enumerate() {
                        let idx = start + offset;
                        draw_list_card(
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
                        y += 174;
                    }
                }
            }
        },
    }

    draw_pager_bar(b, "lib:prev", "lib:next", page, total_pages, 1456);
}

// ---------------- Screen 4: Universal Search & Reading Moods ----------------

fn draw_search(b: &mut Builder, state: &AppState) {
    // Tactile search input bar (y=188..272)
    b.fill(48, 188, 1168, 84, PAPER);
    b.stroke(48, 188, 1168, 84, 3, INK);
    b.icon("icons.png", IC_SEARCH, 70, 208, 44);
    let (txt, col) = if state.search_query.is_empty() {
        ("Tap to search songs, albums, artists, playlists, podcasts...", MUTED)
    } else {
        (state.search_query.as_str(), INK)
    };
    b.text(128, centered_y(188, 84, 24), 920, 38, txt, "sans", 24, col, "left");
    b.text(1062, centered_y(188, 84, 17), 130, 28, "KEYBOARD ›", "mono", 16, MID, "right");
    b.hit("__search__:spotify_search", 48, 188, 1168, 84, "Search Spotify");

    // Filter pills row (y=288..348)
    let filters = [
        (SearchFilter::Track, "search:filter:track"),
        (SearchFilter::Album, "search:filter:album"),
        (SearchFilter::Artist, "search:filter:artist"),
        (SearchFilter::Playlist, "search:filter:playlist"),
        (SearchFilter::Show, "search:filter:show"),
    ];
    let moods_active = state.show_moods || state.search_query.is_empty();
    for (i, (f, id)) in filters.iter().enumerate() {
        let x = 48 + (i as i16) * (182 + 10);
        b.chip(id, x, 288, 182, 56, f.label(), !moods_active && *f == state.search_filter);
    }
    b.chip("search:moods", 1018, 288, 198, 56, "Moods", moods_active);

    if moods_active {
        b.text(48, 372, 600, 34, "CURATED READING MOODS", "mono", 18, MID, "left");
        b.line(48, 410, 1216, 410, 2, INK);

        // 2x3 Swiss Grid of Reading Mood cards (572x212 each)
        let moods = demo::reading_moods();
        for (i, mood) in moods.iter().enumerate() {
            let col_i = (i % 2) as i16;
            let row_i = (i / 2) as i16;
            let x = 48 + col_i * (572 + 24);
            let y = 432 + row_i * (212 + 20);
            b.fill(x, y, 572, 212, if i % 2 == 0 { PAPER } else { PARCHMENT });
            b.stroke(x, y, 572, 212, 2, INK);
            b.fill(x, y, 12, 212, INK);
            b.text(x + 36, y + 26, 400, 24, &mood.tag, "mono", 16, MID, "left");
            b.text(x + 36, y + 60, 504, 46, &mood.title, "display", 32, INK, "left");
            b.text_wrap(x + 36, y + 114, 504, 48, &mood.subtitle, "sans", 19, DARK, "left", 2);
            b.text(x + 36, y + 176, 500, 24, "TAP TO PLAY MOOD ›", "mono", 15, INK, "right");
            b.hit(format!("search:mood:{}", mood.id), x, y, 572, 212, &mood.title);
        }

        // Recent searches strip (y=1144..1492)
        b.text(48, 1146, 600, 32, "RECENT SEARCHES", "mono", 18, MID, "left");
        b.line(48, 1182, 1216, 1182, 2, INK);
        for (i, q) in state.recent_searches.iter().take(6).enumerate() {
            let col_i = (i % 2) as i16;
            let row_i = (i / 2) as i16;
            let x = 48 + col_i * (572 + 24);
            let y = 1204 + row_i * 88;
            b.fill(x, y, 572, 68, PAPER);
            b.stroke(x, y, 572, 68, 1, INK);
            b.icon("icons.png", IC_SEARCH, x + 20, y + 18, 32);
            b.text(x + 64, centered_y(y, 68, 21), 480, 32, q, "sans", 21, INK, "left");
            b.hit(format!("search:recent:{i}"), x, y, 572, 68, q);
        }
        return;
    }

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
        b.fill(48, 384, 1168, 220, PAPER);
        b.stroke(48, 384, 1168, 220, 1, RULE);
        b.text(80, 466, 1104, 42, "No matching results found.", "serif", 24, MUTED, "center");
        return;
    }

    let mut y: i16 = 368;
    match state.search_filter {
        SearchFilter::Track => {
            for (off, tr) in state.search_results.tracks.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_card(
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
                y += 174;
            }
        }
        SearchFilter::Album => {
            for (off, alb) in state.search_results.albums.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_card(
                    b,
                    y,
                    &alb.name,
                    &format!("{}  ·  {}", alb.artist, alb.year),
                    &format!("{} TRACKS", alb.track_count),
                    &format!("search:open_alb:{idx}"),
                    "Open",
                    None,
                    None,
                );
                y += 174;
            }
        }
        SearchFilter::Artist => {
            for (off, art) in state.search_results.artists.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_card(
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
                y += 174;
            }
        }
        SearchFilter::Playlist => {
            for (off, pl) in state.search_results.playlists.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_card(
                    b,
                    y,
                    &pl.name,
                    &pl.owner,
                    &format!("{} TRACKS", pl.track_count),
                    &format!("search:open_pl:{idx}"),
                    "Open",
                    None,
                    None,
                );
                y += 174;
            }
        }
        SearchFilter::Show => {
            for (off, sh) in state.search_results.shows.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_card(
                    b,
                    y,
                    &sh.name,
                    &sh.publisher,
                    &format!("{} EPISODES", sh.episode_count),
                    &format!("search:open_show:{idx}"),
                    "Open",
                    None,
                    None,
                );
                y += 174;
            }
        }
    }

    draw_pager_bar(b, "search:prev", "search:next", page, total_pages, 1456);
}

// ---------------- Screen 5: Queue & Recently Played ----------------

fn draw_queue(b: &mut Builder, state: &AppState) {
    b.button("q:tab:up_next", 48, 188, 420, 68, "Up Next Queue", state.queue_tab == QueueTab::UpNext, 21);
    b.button("q:tab:recent", 484, 188, 420, 68, "Recently Played", state.queue_tab == QueueTab::Recent, 21);
    b.button("q:refresh", 920, 188, 296, 68, "Refresh", false, 20);

    // Current track banner (y=272..354)
    b.fill(48, 272, 1168, 82, PARCHMENT);
    b.stroke(48, 272, 1168, 82, 2, INK);
    b.text(72, 286, 200, 22, "NOW PLAYING", "mono", 15, MID, "left");
    let cur = state
        .current_track
        .as_ref()
        .map(|t| format!("{} — {}", t.name, t.artists))
        .unwrap_or_else(|| "Nothing playing".into());
    b.text(72, 310, 920, 32, cur, "serif", 23, INK, "left");
    b.button("nav:now_playing", 1020, 286, 178, 54, "Deck ›", false, 18);

    let per_page = 6usize;
    let total = match state.queue_tab {
        QueueTab::UpNext => state.queue_items.len(),
        QueueTab::Recent => state.recent_items.len(),
    };
    let total_pages = total.div_ceil(per_page).max(1);
    let page = state.queue_page.min(total_pages - 1);
    let start = page * per_page;

    if total == 0 {
        b.fill(48, 384, 1168, 220, PAPER);
        b.stroke(48, 384, 1168, 220, 1, RULE);
        b.text(80, 466, 1104, 42, "No tracks in this list yet.", "serif", 24, MUTED, "center");
    }

    let mut y: i16 = 374;
    match state.queue_tab {
        QueueTab::UpNext => {
            for (off, item) in state.queue_items.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_card(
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
                y += 174;
            }
        }
        QueueTab::Recent => {
            for (off, item) in state.recent_items.iter().skip(start).take(per_page).enumerate() {
                let idx = start + off;
                draw_list_card(
                    b,
                    y,
                    &item.track.name,
                    &format!("{}  ·  {}", item.track.artists, item.track.album),
                    &format!("PLAYED {}", item.played_at),
                    &format!("q:rec_play:{idx}"),
                    "Play",
                    Some((&format!("q:rec_q:{idx}"), "+ Queue")),
                    None,
                );
                y += 174;
            }
        }
    }
    draw_pager_bar(b, "q:prev", "q:next", page, total_pages, 1456);
}

// ---------------- Screen 6: Spotify Connect Device Switcher ----------------

fn draw_devices(b: &mut Builder, state: &AppState) {
    b.fill(48, 188, 1168, 86, PARCHMENT);
    b.stroke(48, 188, 1168, 86, 2, INK);
    b.text(72, 204, 820, 26, "SPOTIFY CONNECT OUTPUTS", "mono", 16, MID, "left");
    let summary = state
        .active_device()
        .map(|d| format!("Active: {} ({}%)", d.name, d.volume_percent))
        .unwrap_or_else(|| "No active Connect device found".into());
    b.text(72, 232, 820, 32, summary, "serif", 24, INK, "left");
    b.button("dev:refresh", 956, 202, 240, 58, "Refresh Devices", false, 19);

    let per_page = 4usize;
    let total_pages = state.devices.len().div_ceil(per_page).max(1);
    let page = state.devices_page.min(total_pages - 1);
    let start = page * per_page;

    if state.devices.is_empty() {
        b.fill(48, 320, 1168, 220, PAPER);
        b.stroke(48, 320, 1168, 220, 1, RULE);
        b.text(80, 404, 1104, 42, "Open Spotify on any speaker, phone, or computer and tap Refresh.", "serif", 23, MUTED, "center");
    }

    let mut y: i16 = 304;
    for (off, dev) in state.devices.iter().skip(start).take(per_page).enumerate() {
        let idx = start + off;
        let card_h: u16 = 250;
        b.fill(48, y, 1168, card_h, if dev.is_active { PARCHMENT } else { PAPER });
        b.stroke(48, y, 1168, card_h, if dev.is_active { 3 } else { 2 }, INK);
        if dev.is_active {
            b.fill(48, y, 14, card_h, INK);
        }

        // Device type badge box
        let kind_upper = dev.device_type.to_ascii_uppercase();
        b.fill(84, y + 28, 176, 42, if dev.is_active { INK } else { PARCHMENT });
        if !dev.is_active {
            b.stroke(84, y + 28, 176, 42, 1, INK);
        }
        b.text(
            84,
            centered_y(y + 28, 42, 16),
            176,
            24,
            kind_upper,
            "mono",
            16,
            if dev.is_active { PAPER } else { INK },
            "center",
        );

        if dev.is_active {
            b.fill(276, y + 28, 132, 42, INK);
            b.text(276, centered_y(y + 28, 42, 16), 132, 24, "ACTIVE", "mono", 16, PAPER, "center");
        } else if dev.is_restricted {
            b.fill(276, y + 28, 160, 42, SOFT);
            b.stroke(276, y + 28, 160, 42, 1, DARK);
            b.text(276, centered_y(y + 28, 42, 16), 160, 24, "RESTRICTED", "mono", 16, DARK, "center");
        }

        b.text(84, y + 86, 760, 46, &dev.name, "display", 32, INK, "left");

        // Volume bar inside device card
        let bar_w: u16 = 460;
        b.fill(84, y + 162, bar_w, 20, PAPER);
        b.stroke(84, y + 162, bar_w, 20, 1, if dev.is_restricted { RULE } else { INK });
        let fill_w = ((u32::from(dev.volume_percent) * u32::from(bar_w)) / 100) as u16;
        if fill_w > 0 {
            b.fill(84, y + 162, fill_w, 20, if dev.is_restricted { RULE } else { INK });
        }
        b.text(560, y + 154, 100, 34, format!("{}%", dev.volume_percent), "mono", 22, if dev.is_restricted { MUTED } else { INK }, "left");
        if dev.is_restricted {
            for (bx, lbl) in [(680i16, "Vol -10"), (822i16, "Vol +10")] {
                b.fill(bx, y + 144, 128, 56, PARCHMENT);
                b.stroke(bx, y + 144, 128, 56, 1, RULE);
                b.text(bx + 6, centered_y(y + 144, 56, 18), 116, 26, lbl, "sans", 18, MUTED, "center");
            }
            b.fill(966, y + 84, 222, 116, PARCHMENT);
            b.stroke(966, y + 84, 222, 116, 1, RULE);
            b.text(974, centered_y(y + 84, 116, 20), 206, 30, "Restricted", "sans", 20, MUTED, "center");
        } else {
            b.button(&format!("dev:vdown:{idx}"), 680, y + 144, 128, 56, "Vol -10", false, 18);
            b.button(&format!("dev:vup:{idx}"), 822, y + 144, 128, 56, "Vol +10", false, 18);
            b.button(
                &format!("dev:transfer:{idx}"),
                966,
                y + 84,
                222,
                116,
                if dev.is_active { "Playing Here" } else { "Transfer Here" },
                !dev.is_active,
                20,
            );
        }
        y += 276;
    }

    draw_pager_bar(b, "dev:prev", "dev:next", page, total_pages, 1456);
}

// ---------------- Shared List Card & Pager Helpers ----------------

#[allow(clippy::too_many_arguments)]
fn draw_list_card(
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
    let h: u16 = 158;
    b.fill(48, y, 1168, h, PAPER);
    b.stroke(48, y, 1168, h, 1, INK);

    let text_w: u16 = if secondary.is_some() { 736 } else { 888 };
    b.text(76, y + 16, text_w, 36, title, "serif", 25, INK, "left");
    b.text_wrap(76, y + 56, text_w, 50, subtitle, "sans", 19, DARK, "left", 2);
    let badge_w: u16 = if progress_pct.is_some() { 250 } else { 360 };
    b.text(76, y + 114, badge_w, 26, badge, "mono", 16, MID, "left");

    if let Some(pct) = progress_pct {
        let bx = 340i16;
        let bw = 280u16;
        b.fill(bx, y + 120, bw, 12, PARCHMENT);
        b.stroke(bx, y + 120, bw, 12, 1, INK);
        let fw = ((u32::from(pct.min(100)) * u32::from(bw)) / 100) as u16;
        if fw > 0 {
            b.fill(bx, y + 120, fw, 12, INK);
        }
    }

    if let Some((sec_id, sec_lbl)) = secondary {
        b.button(sec_id, 848, y + 46, 162, 66, sec_lbl, false, 19);
        b.button(primary_id, 1026, y + 46, 164, 66, primary_label, true, 19);
    } else {
        b.button(primary_id, 1000, y + 46, 190, 66, primary_label, true, 20);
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
    if page > 0 {
        b.button(prev_id, 48, y, 220, 62, "← Prev", false, 19);
    }
    b.text(
        292,
        centered_y(y, 62, 19),
        680,
        30,
        format!("Page {} of {}", page + 1, total_pages.max(1)),
        "mono",
        19,
        MID,
        "center",
    );
    if page + 1 < total_pages {
        b.button(next_id, 996, y, 220, 62, "Next →", false, 19);
    }
}

// ---------------- Screen 7: Native Setup / Auth / PKCE QR Handoff (`full_canvas: false`) ----------------

fn render_setup_native(state: &AppState, cfg: &ApiConfig, now_ms: i64) -> ScreenView {
    let mode_label = state.connection_mode_label(cfg);

    // If OAuth2 PKCE QR Handoff is open, show native scannable QR card + paste-code bar!
    if state.qr_handoff_open {
        if let Some(pkce) = &state.pkce {
            let banner = if !state.last_error.is_empty() {
                state.last_error.clone()
            } else {
                "1) Scan QR on phone & approve  2) Tap bar above & paste redirect URL or code.".into()
            };
            return ScreenView {
                title: "Spotify PKCE Sign-In".into(),
                subtitle: Some("OAuth2 S256 QR Handoff".into()),
                search_bar: Some(SearchBarView {
                    placeholder: "Paste redirect URL (http://...?code=...) or code".into(),
                    query: String::new(),
                    submit_action: "oauth_code".into(),
                }),
                status_banner: Some(banner),
                qr_handoff: Some(QrHandoffView {
                    title: "Authorize Spotify on Your Phone".into(),
                    caption: "Scan this code with your phone camera, sign in to Spotify, copy the callback URL (or ?code=...), then tap the input bar above to finish connecting.".into(),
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

    let profile_title = state
        .profile
        .as_ref()
        .map(|p| format!("Account: {}", p.display_name))
        .unwrap_or_else(|| "Account: Not Signed In".into());
    let profile_sub = match &state.profile {
        Some(p) if p.product.eq_ignore_ascii_case("premium") => {
            format!("Plan: Premium ({}) · Full playback control unlocked", p.country)
        }
        Some(p) => format!(
            "Plan: {} ({}) · Note: Spotify requires Premium for remote playback control",
            p.product, p.country
        ),
        None => "Tap 'Config' in header to set Client ID, Access Token, or Refresh Token.".into(),
    };

    let has_access = !cfg.access_token_secret.trim().is_empty() || !state.token_cache.access_token.is_empty();
    let has_refresh = !cfg.refresh_token_secret.trim().is_empty() || !state.token_cache.refresh_token.is_empty();
    let token_status = if has_access && has_refresh {
        format!("Access + Refresh configured · {}", format_expiry_countdown(state.token_cache.expires_at_ms, now_ms))
    } else if has_access {
        "Direct Access Token configured (auto-refresh inactive without refresh token)".into()
    } else if has_refresh {
        "Refresh Token configured · Tap Refresh / Test to obtain an access token".into()
    } else {
        "No tokens set · Use PKCE QR Sign-In or tap Config in the header".into()
    };

    let bridge_sub = if cfg.is_bridge() {
        format!("Custom bridge: {} · Lyrics: {}", cfg.api_root(), cfg.lyrics_root())
    } else {
        format!("API: api.spotify.com · Lyrics: {}", cfg.lyrics_root())
    };

    let has_session_to_clear = !state.token_cache.is_empty() || state.qr_handoff_open || !state.demo_mode;
    let all_items = vec![
        ListItemView {
            id: "setup_player".into(),
            title: "Return to Now Playing Studio".into(),
            subtitle: format!("Mode: {mode_label} · {} cached lyrics · {} cached audio profiles", state.lyrics_cache.entries.len(), state.features_cache.len()),
            badge: Some(if state.last_http_status > 0 { format!("LAST HTTP {}", state.last_http_status) } else { "READY".into() }),
            action_id: "nav:now_playing".into(),
            primary_label: Some("Open Deck".into()),
            secondary_action_id: None,
            secondary_label: None,
        },
        ListItemView {
            id: "setup_account".into(),
            title: profile_title,
            subtitle: profile_sub,
            badge: Some(format!("MODE: {mode_label}")),
            action_id: String::new(),
            primary_label: None,
            secondary_action_id: None,
            secondary_label: None,
        },
        ListItemView {
            id: "setup_auth".into(),
            title: "OAuth2 Token & PKCE Status".into(),
            subtitle: token_status,
            badge: Some(if cfg.client_id.trim().is_empty() { "CLIENT ID: MISSING".into() } else { "CLIENT ID: SET".into() }),
            action_id: if has_session_to_clear { "auth:disconnect".into() } else { String::new() },
            primary_label: if has_session_to_clear { Some("Disconnect".into()) } else { None },
            secondary_action_id: None,
            secondary_label: None,
        },
        ListItemView {
            id: "setup_bridge".into(),
            title: "Endpoints & Offline Cache".into(),
            subtitle: bridge_sub,
            badge: Some(format!("MARKET: {}", cfg.market_code())),
            action_id: "auth:clear_cache".into(),
            primary_label: Some("Clear Cache".into()),
            secondary_action_id: None,
            secondary_label: None,
        },
    ];

    let banner = if !state.last_error.is_empty() {
        state.last_error.clone()
    } else if !state.status_message.is_empty() {
        state.status_message.clone()
    } else {
        "Tap Config in the header to edit Spotify credentials & bridge URLs.".into()
    };

    let actions = vec![
        ActionBtnView {
            id: "auth:start_pkce".into(),
            label: "PKCE QR Sign-In".into(),
            primary: true,
        },
        ActionBtnView {
            id: "auth:test".into(),
            label: "Refresh / Test".into(),
            primary: false,
        },
        ActionBtnView {
            id: "auth:toggle_demo".into(),
            label: if state.demo_mode { "Switch to Live" } else { "Demo Mode" }.into(),
            primary: false,
        },
    ];

    ScreenView {
        title: "Spotify Setup".into(),
        subtitle: Some(format!("{mode_label} · Tap Config for keys")),
        search_bar: None,
        status_banner: Some(banner),
        qr_handoff: None,
        full_canvas: false,
        canvas: None,
        items: all_items,
        actions,
        page: 0,
        total_pages: 1,
    }
}
