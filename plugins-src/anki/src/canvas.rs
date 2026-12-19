use crate::cloze::{
    diff_type_answer, extract_type_in, has_furigana_markup, render_cloze, strip_anki_markup,
};
use crate::model::{
    flag_glyph, flag_name, BrowserFilter, InputTarget, NoteType, Screen, StudyOverlay,
    FLAG_META, MAX_ANSWER_TIME_MS,
};
use crate::state::{format_relative_due, truncate_chars, AnkiRuntime};
use serde::Serialize;

pub const CANVAS_W: u16 = 1264;
pub const CANVAS_H: u16 = 1680;

pub const INK: u8 = 0;
pub const DARK: u8 = 34;
pub const MID: u8 = 102;
pub const MUTED: u8 = 119;
pub const RULE: u8 = 170;
pub const PARCHMENT: u8 = 238;
pub const PAPER: u8 = 255;

const NAV_ICON_DECKS: u16 = 0;
const NAV_ICON_ADD: u16 = 1;
const NAV_ICON_BROWSE: u16 = 2;
const NAV_ICON_STATS: u16 = 3;
const NAV_ICON_CUSTOM: u16 = 4;

pub fn centered_y(box_y: i16, box_h: u16, font_size: u8) -> i16 {
    box_y + (box_h as i16 / 2) - ((font_size as i16 * 72 + 50) / 100)
}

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
    DitherRect {
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        gray_top: u8,
        gray_bottom: u8,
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
        #[serde(skip_serializing_if = "String::is_empty")]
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
pub struct ListItem {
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
pub struct ActionButton {
    pub id: String,
    pub label: String,
    pub primary: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct QrHandoff {
    pub title: String,
    pub caption: String,
    pub url: String,
    pub dismiss_action: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchBarView {
    pub placeholder: String,
    pub query: String,
    pub submit_action: String,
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
    pub qr_handoff: Option<QrHandoff>,
    pub full_canvas: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub canvas: Option<PluginCanvas>,
    pub items: Vec<ListItem>,
    pub actions: Vec<ActionButton>,
    pub page: usize,
    pub total_pages: usize,
}

pub struct CanvasBuilder {
    cmds: Vec<CanvasCmd>,
}

impl CanvasBuilder {
    pub fn new() -> Self {
        Self {
            cmds: Vec::with_capacity(192),
        }
    }

    pub fn fill(&mut self, x: i16, y: i16, w: u16, h: u16, gray: u8) {
        if w == 0 || h == 0 {
            return;
        }
        self.cmds.push(CanvasCmd::FillRect { x, y, w, h, gray });
    }

    pub fn stroke(&mut self, x: i16, y: i16, w: u16, h: u16, thickness: u8, gray: u8) {
        if w == 0 || h == 0 {
            return;
        }
        self.cmds.push(CanvasCmd::StrokeRect {
            x,
            y,
            w,
            h,
            thickness,
            gray,
        });
    }

    pub fn dither(&mut self, x: i16, y: i16, w: u16, h: u16, gray_top: u8, gray_bottom: u8) {
        if w == 0 || h == 0 {
            return;
        }
        self.cmds.push(CanvasCmd::DitherRect {
            x,
            y,
            w,
            h,
            gray_top,
            gray_bottom,
        });
    }

    pub fn line(&mut self, x0: i16, y0: i16, x1: i16, y1: i16, thickness: u8, gray: u8) {
        self.cmds.push(CanvasCmd::Line {
            x0,
            y0,
            x1,
            y1,
            thickness,
            gray,
        });
    }

    pub fn circle(&mut self, cx: i16, cy: i16, r: u16, gray: u8, fill: bool, thickness: u8) {
        self.cmds.push(CanvasCmd::Circle {
            cx,
            cy,
            r,
            gray,
            fill,
            thickness,
        });
    }

    pub fn poly(&mut self, points: Vec<[i16; 2]>, gray: u8, fill: bool, thickness: u8) {
        self.cmds.push(CanvasCmd::Polygon {
            points,
            gray,
            fill,
            thickness,
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text(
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
    pub fn text_wrap(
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

    pub fn blit_icon(&mut self, asset: &str, src_x: u16, src_w: u16, src_h: u16, dx: i16, dy: i16, dw: u16, dh: u16) {
        self.cmds.push(CanvasCmd::BlitAsset {
            asset: asset.into(),
            src_x,
            src_y: 0,
            src_w,
            src_h,
            dst_x: dx,
            dst_y: dy,
            dst_w: dw,
            dst_h: dh,
            flip_x: false,
            tile: false,
            frame_stride_x: 0,
            frame_count: 0,
            scroll_x_per_frame: 0,
            bob_y_px: 0,
        });
    }

    pub fn blit_tile(&mut self, asset: &str, dx: i16, dy: i16, dw: u16, dh: u16) {
        self.cmds.push(CanvasCmd::BlitAsset {
            asset: asset.into(),
            src_x: 0,
            src_y: 0,
            src_w: 32,
            src_h: 32,
            dst_x: dx,
            dst_y: dy,
            dst_w: dw,
            dst_h: dh,
            flip_x: false,
            tile: true,
            frame_stride_x: 0,
            frame_count: 0,
            scroll_x_per_frame: 0,
            bob_y_px: 0,
        });
    }

    pub fn hit(&mut self, id: impl Into<String>, x: i16, y: i16, w: u16, h: u16, label: impl Into<String>) {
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
    pub fn button(
        &mut self,
        id: impl Into<String>,
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        label: &str,
        primary: bool,
        size: u8,
    ) {
        let id_s = id.into();
        if primary {
            self.fill(x + 3, y + 3, w, h, MID);
            self.fill(x, y, w, h, INK);
            self.text(x + 6, centered_y(y, h, size), w.saturating_sub(12), h.min(44), label, "sans", size, PAPER, "center");
        } else {
            self.fill(x, y, w, h, PAPER);
            self.stroke(x, y, w, h, 2, INK);
            self.text(x + 6, centered_y(y, h, size), w.saturating_sub(12), h.min(44), label, "sans", size, INK, "center");
        }
        self.hit(id_s, x, y, w, h, label);
    }

    pub fn pill_btn(
        &mut self,
        id: impl Into<String>,
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        label: &str,
        active: bool,
        size: u8,
    ) {
        let bg = if active { INK } else { PARCHMENT };
        let fg = if active { PAPER } else { INK };
        self.fill(x, y, w, h, bg);
        if !active {
            self.stroke(x, y, w, h, 1, RULE);
        }
        self.text(x + 4, centered_y(y, h, size), w.saturating_sub(8), h.min(40), label, "sans", size, fg, "center");
        self.hit(id, x, y, w, h, label);
    }

    pub fn finish(self) -> PluginCanvas {
        PluginCanvas {
            width: CANVAS_W,
            height: CANVAS_H,
            background: PAPER,
            anim_frames: 0,
            commands: self.cmds,
        }
    }
}

pub fn render_screen(
    rt: &AnkiRuntime,
    now_epoch_ms: i64,
    ankiweb_email: &str,
    ankiconnect_url: &str,
    has_api_key: bool,
    deck_filter: &str,
) -> ScreenView {
    if rt.screen == Screen::Setup {
        return render_setup_native(
            rt,
            now_epoch_ms,
            ankiweb_email,
            ankiconnect_url,
            has_api_key,
            deck_filter,
        );
    }

    let now = now_epoch_ms / 1000;
    let mut b = CanvasBuilder::new();
    b.fill(0, 0, CANVAS_W, CANVAS_H, PAPER);

    match rt.screen {
        Screen::Decks => render_decks(rt, now, &mut b),
        Screen::Study => render_study(rt, now_epoch_ms, &mut b),
        Screen::Finished => render_finished(rt, now, &mut b),
        Screen::CustomStudy => render_custom_study(rt, now, &mut b),
        Screen::Browser => render_browser(rt, now, &mut b),
        Screen::NoteEditor => render_note_editor(rt, &mut b),
        Screen::DeckOptions => render_deck_options(rt, &mut b),
        Screen::Stats => render_stats(rt, now, &mut b),
        Screen::Import => render_import(rt, &mut b),
        Screen::Setup => unreachable!(),
    }

    let search_q = rt.active_search_query_for_ui();
    ScreenView {
        title: "Anki".into(),
        subtitle: None,
        search_bar: if matches!(
            rt.input_target,
            InputTarget::BrowserSearch
                | InputTarget::CustomQuery
                | InputTarget::TypeAnswer
                | InputTarget::NewDeckName
                | InputTarget::NoteFront
                | InputTarget::NoteBack
                | InputTarget::NoteExtra
                | InputTarget::NoteTags
                | InputTarget::ImportData
        ) {
            Some(SearchBarView {
                placeholder: String::new(),
                query: search_q,
                submit_action: "submit_input".into(),
            })
        } else {
            None
        },
        status_banner: None,
        qr_handoff: None,
        full_canvas: true,
        canvas: Some(b.finish()),
        items: Vec::new(),
        actions: Vec::new(),
        page: 0,
        total_pages: 1,
    }
}

fn draw_top_bar(
    b: &mut CanvasBuilder,
    left_id: &str,
    left_label: &str,
    title: &str,
    subtitle: &str,
    right_extra: Option<(&str, &str)>,
) {
    b.fill(0, 0, CANVAS_W, 108, PAPER);
    b.button(left_id, 36, 20, 160, 66, left_label, false, 20);

    let title_w = if right_extra.is_some() { 640 } else { 820 };
    b.text(212, 18, title_w, 42, title, "display", 32, INK, "left");
    b.text(212, 64, title_w, 28, subtitle, "mono", 16, MUTED, "left");

    if let Some((rid, rlabel)) = right_extra {
        b.button(rid, 896, 20, 170, 66, rlabel, false, 20);
    }
    b.button("__quick_settings__", 1080, 20, 148, 66, "Light", false, 20);
    b.line(36, 106, 1228, 106, 3, INK);
}

fn draw_bottom_dock(b: &mut CanvasBuilder, active: &Screen) {
    b.line(36, 1516, 1228, 1516, 2, INK);
    let tabs: [(&str, &str, u16, bool); 5] = [
        ("nav:decks", "Decks", NAV_ICON_DECKS, *active == Screen::Decks),
        ("nav:add", "Add", NAV_ICON_ADD, *active == Screen::NoteEditor),
        ("nav:browse", "Browse", NAV_ICON_BROWSE, *active == Screen::Browser),
        ("nav:stats", "Stats", NAV_ICON_STATS, *active == Screen::Stats),
        ("nav:custom", "Custom", NAV_ICON_CUSTOM, *active == Screen::CustomStudy),
    ];
    let x0 = 40i16;
    let w = 224u16;
    let gap = 16i16;
    let y = 1532i16;
    let h = 124u16;
    for (i, (id, lbl, icon_idx, is_active)) in tabs.iter().enumerate() {
        let sx = x0 + (i as i16) * (w as i16 + gap);
        if *is_active {
            b.fill(sx, y, w, h, INK);
            b.fill(sx + 8, y + 8, w - 16, 4, PAPER);
            b.blit_icon("icons_nav_light.png", icon_idx * 64, 64, 64, sx + 88, y + 14, 48, 48);
            b.text(sx + 8, y + 72, w - 16, 36, *lbl, "sans", 22, PAPER, "center");
        } else {
            b.fill(sx, y, w, h, PAPER);
            b.stroke(sx, y, w, h, 2, INK);
            b.blit_icon("icons_nav.png", icon_idx * 64, 64, 64, sx + 88, y + 14, 48, 48);
            b.text(sx + 8, y + 72, w - 16, 36, *lbl, "sans", 22, INK, "center");
        }
        b.hit(*id, sx, y, w, h, *lbl);
    }
}

fn draw_banner(b: &mut CanvasBuilder, text: &str, y: i16) {
    b.fill(40, y, 1184, 52, PARCHMENT);
    b.stroke(40, y, 1184, 52, 1, DARK);
    b.text(58, centered_y(y, 52, 18), 1148, 32, truncate_chars(text, 88), "mono", 18, INK, "left");
}

fn draw_flag_glyph(b: &mut CanvasBuilder, cx: i16, cy: i16, flag: u8) {
    match flag {
        1 => {
            // ★ Red
            let pts = vec![
                [cx, cy - 11],
                [cx + 3, cy - 3],
                [cx + 11, cy - 3],
                [cx + 5, cy + 2],
                [cx + 7, cy + 10],
                [cx, cy + 5],
                [cx - 7, cy + 10],
                [cx - 5, cy + 2],
                [cx - 11, cy - 3],
                [cx - 3, cy - 3],
            ];
            b.poly(pts, INK, true, 1);
        }
        2 => {
            // ▲ Orange
            b.poly(vec![[cx, cy - 11], [cx + 11, cy + 9], [cx - 11, cy + 9]], INK, true, 1);
        }
        3 => {
            // ● Green
            b.circle(cx, cy, 9, INK, true, 1);
        }
        4 => {
            // ■ Blue
            b.fill(cx - 9, cy - 9, 18, 18, DARK);
            b.stroke(cx - 9, cy - 9, 18, 18, 2, INK);
        }
        5 => {
            // ◆ Pink
            b.poly(vec![[cx, cy - 11], [cx + 10, cy], [cx, cy + 11], [cx - 10, cy]], MID, true, 1);
            b.poly(vec![[cx, cy - 11], [cx + 10, cy], [cx, cy + 11], [cx - 10, cy]], INK, false, 2);
        }
        6 => {
            // ✦ Cyan (outlined star diamond)
            b.poly(
                vec![
                    [cx, cy - 11],
                    [cx + 3, cy - 3],
                    [cx + 11, cy],
                    [cx + 3, cy + 3],
                    [cx, cy + 11],
                    [cx - 3, cy + 3],
                    [cx - 11, cy],
                    [cx - 3, cy - 3],
                ],
                INK,
                false,
                2,
            );
        }
        7 => {
            // ⬟ Purple (pentagon)
            b.poly(
                vec![
                    [cx, cy - 11],
                    [cx + 10, cy - 3],
                    [cx + 6, cy + 10],
                    [cx - 6, cy + 10],
                    [cx - 10, cy - 3],
                ],
                INK,
                true,
                1,
            );
        }
        _ => {}
    }
}

// =============================================================================
// 1. HIERARCHICAL DECK TREE BROWSER
// =============================================================================
fn render_decks(rt: &AnkiRuntime, now: i64, b: &mut CanvasBuilder) {
    let sub = format!(
        "Anki v{} · {} · {} cards",
        env!("CARGO_PKG_VERSION"),
        rt.meta.default_scheduler.label(),
        rt.cards.len()
    );
    draw_top_bar(b, "__close_plugin__", "← Apps", "ANKI", &sub, Some(("nav:setup", "Setup")));

    let tree = rt.build_deck_tree(now);
    let stats = rt.compute_analytics(now);
    let total_new: usize = tree.iter().filter(|n| n.depth == 0).map(|n| n.new_due).sum();
    let total_lrn: usize = tree.iter().filter(|n| n.depth == 0).map(|n| n.learn_due).sum();
    let total_rev: usize = tree.iter().filter(|n| n.depth == 0).map(|n| n.rev_due).sum();
    let total_due = total_new + total_lrn + total_rev;

    // Hero Summary Ribbon (y=124..264)
    b.fill(40, 124, 1184, 140, PAPER);
    b.dither(42, 126, 1180, 136, PARCHMENT, PAPER);
    b.stroke(40, 124, 1184, 140, 2, INK);
    b.blit_icon("anki_mark.png", 0, 96, 96, 62, 146, 96, 96);

    let kpis: [(&str, String); 4] = [
        ("REVIEWED TODAY", format!("{}", rt.meta.daily.reviewed)),
        ("DUE NOW", format!("{total_due}")),
        ("STREAK", format!("{}d", stats.streak_days)),
        (
            "OUTBOX",
            if rt.outbox.is_empty() {
                "SYNCED".into()
            } else {
                format!("{} PEND", rt.outbox.len())
            },
        ),
    ];
    for (i, (label, val)) in kpis.iter().enumerate() {
        let kx = 186 + (i as i16) * 204;
        if i > 0 {
            b.line(kx - 14, 148, kx - 14, 240, 1, RULE);
        }
        b.text(kx, 146, 180, 22, *label, "mono", 14, MUTED, "left");
        b.text(kx, 174, 180, 52, val.clone(), "display", 38, INK, "left");
    }

    // Sync button inside right side of hero card
    b.button("global:sync", 1018, 152, 184, 84, "Sync Now", true, 22);

    // Quick Action Strip (y=282..348)
    let qa_w = 284u16;
    let qa_gap = 16i16;
    b.button("deck:new_open", 40, 282, qa_w, 64, "+ New Deck", false, 20);
    b.button("nav:custom", 40 + (qa_w as i16 + qa_gap), 282, qa_w, 64, "Custom Study", false, 20);
    b.button("nav:import", 40 + 2 * (qa_w as i16 + qa_gap), 282, qa_w, 64, "Import TSV", false, 20);
    let undo_lbl = if rt.undo_stack.is_empty() {
        "Undo".into()
    } else {
        format!("Undo ({})", rt.undo_stack.len())
    };
    b.button("global:undo", 40 + 3 * (qa_w as i16 + qa_gap), 282, qa_w, 64, &undo_lbl, false, 20);

    let mut list_top = 368i16;
    if let Some(msg) = &rt.banner {
        draw_banner(b, msg, 362);
        list_top = 426;
    }

    // New Deck Modal Overlay replaces tree cleanly with zero overlapping hits
    if rt.new_deck_modal {
        render_new_deck_modal(rt, b);
        draw_bottom_dock(b, &Screen::Decks);
        return;
    }

    // Column Headers
    b.fill(40, list_top, 1184, 42, PARCHMENT);
    b.text(60, centered_y(list_top, 42, 14), 560, 24, "DECK HIERARCHY", "mono", 14, DARK, "left");
    b.text(650, centered_y(list_top, 42, 14), 90, 24, "NEW", "mono", 14, DARK, "center");
    b.text(752, centered_y(list_top, 42, 14), 90, 24, "LRN", "mono", 14, DARK, "center");
    b.text(854, centered_y(list_top, 42, 14), 90, 24, "REV", "mono", 14, DARK, "center");
    b.text(964, centered_y(list_top, 42, 14), 130, 24, "MASTERY", "mono", 14, DARK, "center");
    b.text(1112, centered_y(list_top, 42, 14), 96, 24, "OPTS", "mono", 14, DARK, "center");
    b.line(40, list_top + 42, 1224, list_top + 42, 2, INK);

    let per_page = if rt.banner.is_some() { 8usize } else { 9usize };
    let total_pages = tree.len().max(1).div_ceil(per_page);
    let page = rt.deck_page.min(total_pages.saturating_sub(1));
    let start = page * per_page;
    let slice = &tree[start..(start + per_page).min(tree.len())];

    let row_h = 102i16;
    for (idx, node) in slice.iter().enumerate() {
        let ry = list_top + 46 + (idx as i16) * row_h;
        if idx % 2 == 1 {
            b.fill(40, ry, 1184, (row_h - 2) as u16, 249);
        }

        let indent = (node.depth.min(3) as i16) * 40;
        // Hairline tree connector for nested decks
        if node.depth > 0 {
            let cx = 56 + indent - 22;
            b.line(cx, ry, cx, ry + 50, 1, RULE);
            b.line(cx, ry + 50, cx + 16, ry + 50, 1, RULE);
        }

        let label_x = if node.has_children {
            // Chevron HitRegion (54x54)
            let chev_x = 46 + indent;
            let frame_x = if node.collapsed { 0u16 } else { 32u16 };
            b.fill(chev_x, ry + 24, 54, 54, PAPER);
            b.stroke(chev_x, ry + 24, 54, 54, 1, RULE);
            b.blit_icon("deck_chevron.png", frame_x, 32, 32, chev_x + 11, ry + 35, 32, 32);
            b.hit(
                format!("deck:toggle:{}", node.full_name),
                chev_x,
                ry + 22,
                56,
                56,
                "Toggle Subdeck",
            );
            chev_x + 68
        } else {
            58 + indent
        };

        let title_w = (636 - label_x).max(160) as u16;
        let title_font = if node.depth == 0 { "serif" } else { "sans" };
        let title_size = if node.depth == 0 { 27 } else { 23 };
        b.text(
            label_x,
            ry + 16,
            title_w,
            36,
            truncate_chars(&node.display_name, 30),
            title_font,
            title_size,
            INK,
            "left",
        );
        let meta_line = format!(
            "{} cards · {} mature · {}",
            node.total_cards, node.mature_cards, node.scheduler_label
        );
        b.text(label_x, ry + 58, title_w, 26, meta_line, "mono", 14, MUTED, "left");

        // Deck Study HitRegion (covers deck name + counters, stops before Opts button)
        let study_hit_w = (1100 - label_x).max(160) as u16;
        b.hit(
            format!("deck:study:{}", node.full_name),
            label_x,
            ry + 8,
            study_hit_w,
            84,
            format!("Study {}", node.display_name),
        );

        // Classic 3-column Anki Due Pills: New (outlined), Learn (mid-shaded), Review (solid ink)
        // New pill
        b.fill(654, ry + 26, 82, 46, PAPER);
        b.stroke(654, ry + 26, 82, 46, 2, if node.new_due > 0 { INK } else { RULE });
        b.text(
            654,
            centered_y(ry + 26, 46, 21),
            82,
            30,
            format!("{}", node.new_due),
            "mono",
            21,
            if node.new_due > 0 { INK } else { RULE },
            "center",
        );

        // Learn pill
        b.fill(756, ry + 26, 82, 46, if node.learn_due > 0 { PARCHMENT } else { PAPER });
        b.stroke(756, ry + 26, 82, 46, 2, if node.learn_due > 0 { DARK } else { RULE });
        b.text(
            756,
            centered_y(ry + 26, 46, 21),
            82,
            30,
            format!("{}", node.learn_due),
            "mono",
            21,
            if node.learn_due > 0 { INK } else { RULE },
            "center",
        );

        // Review pill
        b.fill(858, ry + 26, 82, 46, if node.rev_due > 0 { INK } else { PAPER });
        if node.rev_due == 0 {
            b.stroke(858, ry + 26, 82, 46, 1, RULE);
        }
        b.text(
            858,
            centered_y(ry + 26, 46, 21),
            82,
            30,
            format!("{}", node.rev_due),
            "mono",
            21,
            if node.rev_due > 0 { PAPER } else { RULE },
            "center",
        );

        // Mastery % bar
        let pct = if node.total_cards > 0 {
            ((node.mature_cards as f64 / node.total_cards as f64) * 100.0).round() as u32
        } else {
            0
        };
        b.fill(966, ry + 42, 120, 14, PARCHMENT);
        b.stroke(966, ry + 42, 120, 14, 1, DARK);
        let fill_w = ((116 * pct) / 100) as u16;
        if fill_w > 0 {
            b.fill(968, ry + 44, fill_w, 10, INK);
        }
        b.text(966, ry + 62, 120, 22, format!("{pct}%"), "mono", 14, MID, "center");

        // Deck Options Button (102x56)
        b.button(
            format!("deck:opts:{}", node.full_name),
            1110,
            ry + 22,
            102,
            56,
            "Opts",
            false,
            18,
        );

        b.line(40, ry + row_h - 1, 1224, ry + row_h - 1, 1, RULE);
    }

    // Empty state
    if tree.is_empty() {
        b.text(100, 620, 1064, 48, "No decks yet.", "serif", 32, MID, "center");
        b.text(100, 680, 1064, 34, "Tap + New Deck, Import, or Sign in on Phone.", "sans", 22, MUTED, "center");
    }

    // Footer Pager / Legend Strip (y=1442..1504)
    if total_pages > 1 {
        if page > 0 {
            b.button("deck:prev_page", 40, 1446, 170, 56, "← Prev", false, 18);
        }
        b.text(240, centered_y(1446, 56, 16), 784, 28, format!("Page {} of {} · Tap a deck to study", page + 1, total_pages), "mono", 16, MID, "center");
        if page + 1 < total_pages {
            b.button("deck:next_page", 1054, 1446, 170, 56, "Next →", false, 18);
        }
    } else {
        b.text(
            40,
            1462,
            1184,
            28,
            format!(
                "Tap any deck to study · {} decks · {} total cards · {} due now · Daily goal: {}/{}",
                tree.len(),
                rt.cards.len(),
                total_due,
                rt.meta.daily.reviewed,
                50
            ),
            "mono",
            15,
            MUTED,
            "center",
        );
    }

    draw_bottom_dock(b, &Screen::Decks);
}

fn render_new_deck_modal(rt: &AnkiRuntime, b: &mut CanvasBuilder) {
    b.fill(140, 520, 984, 460, PAPER);
    b.stroke(140, 520, 984, 460, 4, INK);
    b.fill(148, 528, 968, 64, INK);
    b.text(172, centered_y(528, 64, 24), 920, 38, "Create New Deck (use :: for subdecks)", "sans", 24, PAPER, "left");

    b.text(184, 624, 896, 30, "Example: Languages::Spanish::Verbs", "mono", 18, MUTED, "left");

    // Single search box bound to NewDeckName
    b.fill(184, 672, 896, 86, PARCHMENT);
    b.stroke(184, 672, 896, 86, 3, INK);
    let shown = if rt.new_deck_draft.is_empty() {
        "Tap here to type deck name..."
    } else {
        rt.new_deck_draft.as_str()
    };
    b.text(210, centered_y(672, 86, 26), 844, 40, shown, "sans", 26, if rt.new_deck_draft.is_empty() { MUTED } else { INK }, "left");
    b.hit("__search__:submit_input", 184, 672, 896, 86, "Type Deck Name");

    b.button("deck:new_cancel", 184, 824, 420, 82, "Cancel", false, 24);
    b.text(632, centered_y(824, 82, 18), 448, 56, "Submit in keyboard\nto create deck.", "mono", 16, MID, "center");
}

// =============================================================================
// 2. MUSEUM-GRADE E-INK STUDY REVIEWER
// =============================================================================
fn render_study(rt: &AnkiRuntime, now_epoch_ms: i64, b: &mut CanvasBuilder) {
    let now = now_epoch_ms / 1000;
    let Some(cid) = rt.current_card_id else {
        render_finished(rt, now, b);
        return;
    };
    let Some(card) = rt.find_card(cid) else {
        render_finished(rt, now, b);
        return;
    };
    let Some(note) = rt.find_note(card.note_id) else {
        render_finished(rt, now, b);
        return;
    };
    let opts = rt.deck_options(&card.deck);
    let (n_cnt, l_cnt, r_cnt) = rt.study_counts(now);
    let deck_short = truncate_chars(card.deck.rsplit("::").next().unwrap_or(&card.deck), 28);
    let sub = format!("New {n_cnt} · Learn {l_cnt} · Review {r_cnt}");

    // Top bar (non-overlapping HitRegions >= 48px)
    b.button("nav:decks", 36, 20, 152, 66, "← Decks", false, 20);
    b.text(204, 18, 520, 40, deck_short, "display", 30, INK, "left");
    b.text(204, 62, 520, 26, sub, "mono", 15, MUTED, "left");
    b.button("global:undo", 740, 20, 114, 66, "Undo", false, 18);
    b.button("study:overlay_info", 866, 20, 108, 66, "Info", rt.study_overlay == StudyOverlay::CardInfo, 18);
    b.button("study:edit", 986, 20, 102, 66, "Edit", false, 18);
    b.button("__quick_settings__", 1100, 20, 128, 66, "Light", false, 18);
    b.line(36, 104, 1228, 104, 3, INK);

    // Status strip (y=114..164)
    let type_badge = match note.note_type {
        NoteType::Cloze => format!("CLOZE c{}", card.ord),
        NoteType::BasicReversed if card.ord == 1 => "REVERSED".into(),
        other => other.short_badge().into(),
    };
    b.fill(40, 116, 148, 40, INK);
    b.text(40, centered_y(116, 40, 15), 148, 24, type_badge, "mono", 15, PAPER, "center");

    let mut badge_x = 200i16;
    if card.flag > 0 {
        draw_flag_glyph(b, badge_x + 16, 136, card.flag);
        b.text(badge_x + 34, centered_y(116, 40, 15), 110, 24, flag_name(card.flag), "mono", 15, INK, "left");
        badge_x += 126;
    }
    if note.marked {
        b.text(badge_x, centered_y(116, 40, 18), 110, 28, "★ MARKED", "mono", 15, INK, "left");
        badge_x += 116;
    }
    if rt.session.is_cram {
        let cram_lbl = if rt.session.reschedule {
            "CRAM · SRS"
        } else {
            "CRAM · NO RESCHED"
        };
        b.fill(badge_x, 116, 200, 40, PARCHMENT);
        b.stroke(badge_x, 116, 200, 40, 1, INK);
        b.text(badge_x, centered_y(116, 40, 13), 200, 24, cram_lbl, "mono", 13, INK, "center");
    }

    let show_furi_toggle = has_furigana_markup(&note.front)
        || has_furigana_markup(&note.back)
        || card.deck.to_ascii_lowercase().contains("japanese");
    // Right side of strip: Leech badge + Timer (capped at 60s) + conditional Furigana toggle
    let right_edge = if show_furi_toggle {
        b.pill_btn(
            "study:toggle_furigana",
            1120,
            112,
            104,
            48,
            if opts.show_furigana { "Furi ON" } else { "Furi OFF" },
            opts.show_furigana,
            14,
        );
        1108i16
    } else {
        1224i16
    };
    let timer_right = if opts.show_timer {
        let elapsed_s = ((now_epoch_ms.saturating_sub(rt.card_shown_epoch_ms)).max(0) as u32)
            .min(MAX_ANSWER_TIME_MS)
            / 1000;
        let timer_str = format!("00:{elapsed_s:02}");
        let tx = right_edge - 96;
        b.text(tx, centered_y(116, 40, 18), 96, 28, timer_str, "mono", 18, MID, "right");
        tx - 16
    } else {
        right_edge - 12
    };
    if note.has_tag("leech") || card.lapses >= opts.leech_threshold {
        let lx = timer_right - 142;
        b.fill(lx, 116, 142, 40, PARCHMENT);
        b.stroke(lx, 116, 142, 40, 2, INK);
        b.text(lx, centered_y(116, 40, 14), 142, 24, format!("LEECH ({})", card.lapses), "mono", 14, INK, "center");
    }

    // Handle active overlays (Flag Picker / Card Info) cleanly inside card box
    if rt.study_overlay == StudyOverlay::FlagPicker {
        render_flag_picker_overlay(card.flag, b);
        return;
    }
    if rt.study_overlay == StudyOverlay::CardInfo {
        render_card_info_overlay(rt, now, b);
        return;
    }

    // Main Letterpress Flashcard Surface (y=172..1278)
    b.fill(46, 178, 1184, 1104, PARCHMENT); // subtle shadow plate
    b.fill(40, 172, 1184, 1104, PAPER);
    b.blit_tile("paper_dot.png", 44, 176, 1176, 1096);
    b.stroke(40, 172, 1184, 1104, 3, INK);

    // Optional leech notice strip inside card top
    let mut content_y = 204i16;
    if let Some(lmsg) = &rt.study_leech_msg {
        b.fill(72, content_y, 1120, 48, PARCHMENT);
        b.stroke(72, content_y, 1120, 48, 2, INK);
        b.text(90, centered_y(content_y, 48, 17), 1084, 30, truncate_chars(lmsg, 78), "mono", 17, INK, "center");
        content_y += 66;
    }

    // Prepare front / back text according to note type
    let (raw_front, raw_back, type_expected) = match note.note_type {
        NoteType::Basic => (note.front.clone(), note.back.clone(), None),
        NoteType::BasicReversed => {
            if card.ord == 1 {
                (note.back.clone(), note.front.clone(), None)
            } else {
                (note.front.clone(), note.back.clone(), None)
            }
        }
        NoteType::Cloze => (
            render_cloze(&note.front, card.ord, false),
            render_cloze(&note.front, card.ord, true),
            None,
        ),
        NoteType::TypeIn => {
            let (clean_front, exp) = extract_type_in(&note.front, &note.back);
            (clean_front, note.back.clone(), exp)
        }
    };

    let f_parsed = strip_anki_markup(&raw_front, opts.show_furigana);
    let b_parsed = strip_anki_markup(&raw_back, opts.show_furigana);
    let e_parsed = strip_anki_markup(&note.extra, opts.show_furigana);

    // Optical vertical centering: center prompt nicely when answer is hidden, top-split when revealed
    let front_len = f_parsed.text.chars().count();
    let front_size = if front_len <= 26 {
        46
    } else if front_len <= 90 {
        36
    } else if front_len <= 200 {
        28
    } else {
        23
    };
    let approx_lines = ((front_len as f32 / (if front_size >= 44 { 20.0 } else if front_size >= 34 { 32.0 } else { 48.0 })).ceil() as u16)
        .max(f_parsed.text.lines().count() as u16)
        .clamp(1, 8);
    let est_text_h = (approx_lines * (front_size as u16 + 14)).clamp(76, 360);

    if !rt.answer_revealed {
        let extra_widgets_h = (if f_parsed.audio_tags.is_empty() { 0 } else { 64 })
            + (if f_parsed.hints.is_empty() { 0 } else { 86 })
            + (if note.note_type == NoteType::TypeIn { 150 } else { 0 });
        let total_front_h = 42 + est_text_h + extra_widgets_h;
        let card_usable_top = content_y;
        let card_usable_bot = 1196i16;
        let avail = (card_usable_bot - card_usable_top).max(total_front_h as i16);
        content_y = card_usable_top + ((avail - total_front_h as i16) / 2).max(20);
    }

    // Front label
    b.text(80, content_y, 1104, 24, "QUESTION", "mono", 14, MUTED, "center");
    content_y += 40;

    let front_box_h = if rt.answer_revealed {
        est_text_h.clamp(110, 250)
    } else {
        est_text_h.clamp(96, 380)
    };
    b.text_wrap(
        84,
        content_y,
        1096,
        front_box_h,
        &f_parsed.text,
        "serif",
        front_size,
        INK,
        "center",
        10,
    );
    content_y += front_box_h as i16 + 22;

    // Audio metadata badges (ASCII label, zero missing-glyph tofu)
    if !f_parsed.audio_tags.is_empty() {
        let audio_lbl = f_parsed
            .audio_tags
            .iter()
            .take(2)
            .map(|a| format!("[AUDIO] {a}"))
            .collect::<Vec<_>>()
            .join("   ");
        b.fill(320, content_y, 624, 46, PARCHMENT);
        b.stroke(320, content_y, 624, 46, 1, RULE);
        b.text(332, centered_y(content_y, 46, 17), 600, 28, audio_lbl, "mono", 17, DARK, "center");
        content_y += 64;
    }

    // Collapsible Hints
    if !f_parsed.hints.is_empty() {
        let hint_text = f_parsed.hints.join(" · ");
        if rt.hints_revealed {
            b.fill(160, content_y, 944, 72, PARCHMENT);
            b.stroke(160, content_y, 944, 72, 1, DARK);
            b.text_wrap(180, content_y + 12, 904, 48, format!("Hint: {hint_text}"), "sans", 20, DARK, "center", 2);
            b.hit("study:toggle_hint", 160, content_y, 944, 72, "Hide Hint");
        } else {
            b.button("study:toggle_hint", 442, content_y, 380, 58, "Show Hint", false, 20);
        }
        content_y += 86;
    }

    // Type-in-the-answer box before reveal
    if note.note_type == NoteType::TypeIn && !rt.answer_revealed {
        let box_y = (content_y + 42).clamp(620, 960);
        b.text(120, box_y - 34, 1024, 26, "TYPE YOUR ANSWER", "mono", 14, MUTED, "center");
        b.fill(120, box_y, 1024, 92, PAPER);
        b.stroke(120, box_y, 1024, 92, 3, INK);
        let disp = if rt.typed_answer.is_empty() {
            "Tap here to type answer..."
        } else {
            rt.typed_answer.as_str()
        };
        b.text(
            148,
            centered_y(box_y, 92, 28),
            968,
            44,
            disp,
            "mono",
            28,
            if rt.typed_answer.is_empty() { MUTED } else { INK },
            "center",
        );
        b.hit("__search__:submit_input", 120, box_y, 1024, 92, "Type Answer");
    }

    // Answer section after reveal
    if rt.answer_revealed {
        let div_y = content_y.max(540);
        b.line(84, div_y, 540, div_y, 2, INK);
        b.text(552, div_y - 12, 160, 24, "ANSWER", "mono", 15, INK, "center");
        b.line(724, div_y, 1180, div_y, 2, INK);

        let mut ay = div_y + 34;

        if note.note_type == NoteType::TypeIn {
            let expected = type_expected.as_deref().unwrap_or(b_parsed.text.trim());
            let diff = diff_type_answer(&rt.typed_answer, expected);
            if diff.exact_match {
                b.fill(382, ay, 500, 68, INK);
                b.text(382, centered_y(ay, 68, 28), 500, 42, "OK · EXACT MATCH", "sans", 28, PAPER, "center");
                ay += 92;
                b.text(100, ay, 1064, 52, expected, "mono", 34, INK, "center");
                ay += 72;
            } else {
                b.fill(100, ay, 1064, 210, PARCHMENT);
                b.stroke(100, ay, 1064, 210, 2, INK);
                b.text(130, ay + 18, 1004, 24, "CHARACTER DIFF  ([wrong] · {missing})", "mono", 14, DARK, "left");
                b.text_wrap(
                    130,
                    ay + 56,
                    1004,
                    60,
                    format!("Typed:    {}", if diff.typed_display.is_empty() { "(blank)" } else { &diff.typed_display }),
                    "mono",
                    24,
                    INK,
                    "left",
                    2,
                );
                b.text_wrap(
                    130,
                    ay + 128,
                    1004,
                    60,
                    format!("Expected: {}", diff.expected_display),
                    "mono",
                    24,
                    INK,
                    "left",
                    2,
                );
                ay += 236;
            }
        } else {
            let back_len = b_parsed.text.chars().count();
            let back_size = if back_len <= 24 {
                44
            } else if back_len <= 80 {
                32
            } else {
                24
            };
            let bh = 230u16;
            b.text_wrap(88, ay, 1088, bh, &b_parsed.text, "serif", back_size, INK, "center", 7);
            ay += bh as i16 + 12;
        }

        if !e_parsed.text.is_empty() && ay < 1150 {
            b.line(180, ay, 1084, ay, 1, RULE);
            ay += 18;
            b.text_wrap(100, ay, 1064, 160, &e_parsed.text, "sans", 21, DARK, "center", 4);
        }
    }

    // Bottom metadata inside card frame (Tags + FSRS/SM-2 stats)
    let tags_str = if note.tags.is_empty() {
        String::new()
    } else {
        note.tags.iter().take(5).map(|t| format!("#{t}")).collect::<Vec<_>>().join(" ")
    };
    let srs_str = match opts.scheduler {
        crate::model::SchedulerKind::Fsrs5 if card.stability > 0.0 => {
            let r = crate::scheduler::card_retrievability(card, now) * 100.0;
            format!("S {:.1}d · D {:.1} · R {:.0}%", card.stability, card.difficulty, r)
        }
        _ => format!("Ease {:.0}% · Ivl {}d · Reps {}", card.ease * 100.0, card.interval_days, card.reps),
    };
    b.line(72, 1218, 1192, 1218, 1, RULE);
    b.text(76, 1230, 620, 28, truncate_chars(&tags_str, 48), "mono", 14, MUTED, "left");
    b.text(704, 1230, 484, 28, srs_str, "mono", 14, MUTED, "right");

    // Card Action Toolbar (y=1296..1364) — 6 non-overlapping buttons
    let tw = 186u16;
    let tgap = 13i16;
    let tx0 = 40i16;
    let ty = 1298i16;
    let flag_lbl = if card.flag > 0 {
        format!("{} Flag", flag_glyph(card.flag))
    } else {
        "Flag".into()
    };
    b.button("study:overlay_flag", tx0, ty, tw, 64, &flag_lbl, card.flag > 0, 19);
    b.button(
        "study:mark",
        tx0 + (tw as i16 + tgap),
        ty,
        tw,
        64,
        if note.marked { "★ Marked" } else { "Mark" },
        note.marked,
        19,
    );
    b.button("study:bury", tx0 + 2 * (tw as i16 + tgap), ty, tw, 64, "Bury", false, 19);
    b.button("study:suspend", tx0 + 3 * (tw as i16 + tgap), ty, tw, 64, "Suspend", false, 19);
    b.button(
        "study:toggle_timer",
        tx0 + 4 * (tw as i16 + tgap),
        ty,
        tw,
        64,
        if opts.show_timer { "Timer ON" } else { "Timer OFF" },
        false,
        18,
    );
    b.button("nav:stats", tx0 + 5 * (tw as i16 + tgap), ty, tw, 64, "Stats", false, 19);

    // Answer Footer (y=1388..1648)
    if !rt.answer_revealed {
        b.button("study:reveal", 40, 1404, 1184, 152, "SHOW ANSWER", true, 32);
        b.text(
            40,
            1584,
            1184,
            32,
            format!(
                "{} · Retention {:.0}% · Session: {} studied · {} passed",
                opts.scheduler.label(),
                opts.desired_retention * 100.0,
                rt.session.studied,
                rt.session.passed
            ),
            "mono",
            16,
            MUTED,
            "center",
        );
    } else if let Some(prev) = rt.current_previews(now) {
        let btns: [(&str, &str, &str, bool); 4] = [
            ("study:rate:1", "AGAIN", &prev.again.label, false),
            ("study:rate:2", "HARD", &prev.hard.label, false),
            ("study:rate:3", "GOOD", &prev.good.label, true),
            ("study:rate:4", "EASY", &prev.easy.label, false),
        ];
        let bw = 284u16;
        let bgap = 16i16;
        let by = 1400i16;
        let bh = 176u16;
        for (i, (id, lbl, ivl, primary)) in btns.iter().enumerate() {
            let bx = 40 + (i as i16) * (bw as i16 + bgap);
            if *primary {
                b.fill(bx + 4, by + 4, bw, bh, MID);
                b.fill(bx, by, bw, bh, INK);
                b.text(bx, by + 34, bw, 36, *ivl, "mono", 28, PAPER, "center");
                b.line(bx + 48, by + 84, bx + bw as i16 - 48, by + 84, 1, RULE);
                b.text(bx, by + 104, bw, 40, *lbl, "sans", 28, PAPER, "center");
            } else {
                let bg = if i == 1 { PARCHMENT } else { PAPER };
                b.fill(bx, by, bw, bh, bg);
                b.stroke(bx, by, bw, bh, if i == 0 || i == 3 { 3 } else { 2 }, INK);
                if i == 0 {
                    b.stroke(bx + 6, by + 6, bw - 12, bh - 12, 1, DARK);
                }
                b.text(bx, by + 34, bw, 36, *ivl, "mono", 28, INK, "center");
                b.line(bx + 48, by + 84, bx + bw as i16 - 48, by + 84, 1, RULE);
                b.text(bx, by + 104, bw, 40, *lbl, "sans", 28, INK, "center");
            }
            b.hit(*id, bx, by, bw, bh, format!("{lbl} ({ivl})"));
        }
        b.text(
            40,
            1602,
            1184,
            28,
            format!(
                "Deck: {} · {} · Session: {} studied · {} passed",
                truncate_chars(&card.deck, 34),
                opts.scheduler.label(),
                rt.session.studied,
                rt.session.passed
            ),
            "mono",
            15,
            MUTED,
            "center",
        );
    }
}

fn render_flag_picker_overlay(current_flag: u8, b: &mut CanvasBuilder) {
    b.fill(140, 290, 984, 920, PAPER);
    b.stroke(140, 290, 984, 920, 4, INK);
    b.fill(148, 298, 968, 72, INK);
    b.text(176, centered_y(298, 72, 26), 912, 40, "SET ANKI CARD FLAG", "sans", 26, PAPER, "center");

    for (idx, (fid, name, _)) in FLAG_META.iter().enumerate() {
        let col = (idx % 2) as i16;
        let row = (idx / 2) as i16;
        let bx = 192 + col * 452;
        let by = 414 + row * 150;
        let bw = 428u16;
        let bh = 122u16;
        let active = *fid == current_flag;
        b.fill(bx, by, bw, bh, if active { PARCHMENT } else { PAPER });
        b.stroke(bx, by, bw, bh, if active { 4 } else { 2 }, INK);
        if *fid > 0 {
            draw_flag_glyph(b, bx + 62, by + 61, *fid);
            b.text(bx + 106, centered_y(by, bh, 26), 290, 40, format!("{fid}  {name}"), "sans", 26, INK, "left");
        } else {
            b.text(bx + 20, centered_y(by, bh, 24), bw - 40, 38, "Clear Flag", "sans", 24, MID, "center");
        }
        b.hit(format!("study:flag:{fid}"), bx, by, bw, bh, format!("Flag {name}"));
    }

    b.button("study:overlay_close", 192, 1054, 880, 92, "Cancel", false, 24);
}

fn render_card_info_overlay(rt: &AnkiRuntime, now: i64, b: &mut CanvasBuilder) {
    let Some(cid) = rt.current_card_id else { return };
    let Some(card) = rt.find_card(cid) else { return };
    let Some(note) = rt.find_note(card.note_id) else { return };
    let opts = rt.deck_options(&card.deck);

    b.fill(100, 220, 1064, 1220, PAPER);
    b.stroke(100, 220, 1064, 1220, 4, INK);
    b.fill(108, 228, 1048, 72, INK);
    b.text(136, centered_y(228, 72, 26), 992, 40, "CARD DOSSIER & SCHEDULING", "sans", 26, PAPER, "left");

    let ret_pct = crate::scheduler::card_retrievability(card, now) * 100.0;
    let rows: [(&str, String); 13] = [
        ("Card ID", format!("#{} (Note #{})", card.id, note.id)),
        ("Deck", truncate_chars(&card.deck, 44)),
        ("Note Type", format!("{} (ord {})", note.note_type.label(), card.ord)),
        ("Scheduler", format!("{} (target {:.0}%)", opts.scheduler.label(), opts.desired_retention * 100.0)),
        ("State", card.state.label().into()),
        ("Interval", format!("{} days", card.interval_days)),
        ("Stability", if card.stability > 0.0 { format!("{:.2} days", card.stability) } else { "—".into() }),
        ("Difficulty", if card.difficulty > 0.0 { format!("{:.2} / 10.0", card.difficulty) } else { "—".into() }),
        ("SM-2 Ease", format!("{:.0}%", card.ease * 100.0)),
        ("Reps / Lapses", format!("{} reps · {} lapses", card.reps, card.lapses)),
        ("Retrievability", if card.stability > 0.0 { format!("{ret_pct:.1}%") } else { "—".into() }),
        ("Due", format_relative_due(card.due_epoch, now)),
        ("Tags", if note.tags.is_empty() { "(none)".into() } else { truncate_chars(&note.tags.join(", "), 48) }),
    ];

    for (i, (k, v)) in rows.iter().enumerate() {
        let ry = 328 + (i as i16) * 70;
        if i % 2 == 1 {
            b.fill(124, ry, 1016, 68, 248);
        }
        b.text(148, centered_y(ry, 68, 20), 300, 34, *k, "mono", 20, MUTED, "left");
        b.text(468, centered_y(ry, 68, 21), 650, 34, v.clone(), "sans", 21, INK, "left");
        b.line(124, ry + 68, 1140, ry + 68, 1, RULE);
    }

    b.button("study:overlay_close", 148, 1312, 968, 86, "Back to Study", true, 26);
}

// =============================================================================
// 3. DECK FINISHED / CONGRATULATIONS
// =============================================================================
fn render_finished(rt: &AnkiRuntime, now: i64, b: &mut CanvasBuilder) {
    draw_top_bar(b, "nav:decks", "← Decks", "COMPLETE", &rt.session.deck_label, None);

    b.fill(92, 196, 1080, 1200, PAPER);
    b.blit_tile("paper_dot.png", 96, 200, 1072, 1192);
    b.stroke(92, 196, 1080, 1200, 3, INK);

    b.blit_icon("trophy_done.png", 0, 128, 128, 568, 264, 128, 128);
    b.text(120, 424, 1024, 56, "Session Complete!", "display", 44, INK, "center");
    b.text(
        120,
        494,
        1024,
        36,
        format!("You finished all due cards in {}.", truncate_chars(&rt.session.deck_label, 38)),
        "serif",
        24,
        DARK,
        "center",
    );

    let stats = rt.compute_analytics(now);
    let sess_ret = if rt.session.studied > 0 {
        (rt.session.passed as f64 / rt.session.studied as f64) * 100.0
    } else {
        stats.true_retention_pct
    };
    let avg_s = if rt.session.studied > 0 {
        (rt.session.total_ms as f64 / 1000.0) / rt.session.studied as f64
    } else {
        stats.avg_secs_per_card
    };

    let tiles: [(&str, String); 4] = [
        ("CARDS STUDIED", format!("{}", rt.session.studied)),
        ("RETENTION", format!("{sess_ret:.0}%")),
        ("AVG SEC / CARD", format!("{avg_s:.1}s")),
        ("STREAK", format!("{}d", stats.streak_days)),
    ];
    for (i, (lbl, val)) in tiles.iter().enumerate() {
        let col = (i % 2) as i16;
        let row = (i / 2) as i16;
        let tx = 180 + col * 468;
        let ty = 588 + row * 172;
        b.fill(tx, ty, 436, 142, PAPER);
        b.stroke(tx, ty, 436, 142, 2, INK);
        b.text(tx, ty + 24, 436, 22, *lbl, "mono", 14, MUTED, "center");
        b.text(tx, ty + 58, 436, 56, val.clone(), "display", 42, INK, "center");
    }

    b.button("custom:preset:ahead_1d", 180, 976, 904, 88, "Custom Study (+1 Day Ahead)", true, 24);
    b.button("custom:preset:forgotten", 180, 1088, 904, 82, "Review Forgotten Cards", false, 23);
    b.button("nav:decks", 180, 1194, 440, 82, "Back to Decks", false, 22);
    b.button("nav:stats", 644, 1194, 440, 82, "View Statistics", false, 22);

    draw_bottom_dock(b, &Screen::Finished);
}

// =============================================================================
// 4. CUSTOM STUDY & FILTERED CRAM DECK
// =============================================================================
fn render_custom_study(rt: &AnkiRuntime, now: i64, b: &mut CanvasBuilder) {
    draw_top_bar(b, "nav:decks", "← Decks", "CUSTOM STUDY", "Filtered decks & cram previews", None);

    let mut y = 132i16;
    if let Some(msg) = &rt.banner {
        draw_banner(b, msg, y);
        y += 68;
    }

    // Reschedule toggle card
    b.fill(40, y, 1184, 92, PARCHMENT);
    b.stroke(40, y, 1184, 92, 2, INK);
    b.text(68, y + 20, 760, 28, "RESCHEDULE CARDS BASED ON ANSWERS", "sans", 21, INK, "left");
    b.text(
        68,
        y + 52,
        760,
        24,
        if rt.meta.custom_reschedule {
            "ON — Updates FSRS-5 / SM-2 intervals normally"
        } else {
            "OFF — Pure cram preview without changing due dates"
        },
        "mono",
        14,
        DARK,
        "left",
    );
    b.button(
        "custom:toggle_resched",
        920,
        y + 16,
        276,
        60,
        if rt.meta.custom_reschedule { "SRS: ON" } else { "CRAM ONLY" },
        rt.meta.custom_reschedule,
        20,
    );
    y += 116;

    // Preset cards: top strip (+1 Day & +3 Days Ahead) + 2x2 grid? Clean 3x2 grid (5 presets + Ahead +1d)!
    let presets: [(&str, &str, &str); 5] = [
        ("ahead_1d", "Study Ahead (+1 Day)", "Review tomorrow's cards early"),
        ("ahead_3d", "Study Ahead (+3 Days)", "Pull 3 days of upcoming reviews"),
        ("forgotten", "Today's Forgotten", "Re-drill missed & relearning cards"),
        ("flagged", "Cram Flagged Cards", "All cards with Anki flags F1-F7"),
        ("leeches", "Practice Leeches", "High-lapse cards needing focus"),
    ];
    for (i, (key, title, desc)) in presets.iter().enumerate() {
        let (px, py, pw, ph) = if i < 4 {
            let col = (i % 2) as i16;
            let row = (i / 2) as i16;
            (40 + col * 600, y + row * 124, 584u16, 112u16)
        } else {
            (40, y + 248, 1184u16, 102u16)
        };
        b.fill(px, py, pw, ph, PAPER);
        b.stroke(px, py, pw, ph, 2, INK);
        b.text(px + 26, py + 18, pw - 200, 32, *title, "serif", 24, INK, "left");
        b.text(px + 26, py + 58, pw - 200, 26, *desc, "sans", 17, MUTED, "left");
        b.text(px + pw as i16 - 160, centered_y(py, ph, 14), 136, 24, "START →", "mono", 14, DARK, "right");
        b.hit(format!("custom:preset:{key}"), px, py, pw, ph, *title);
    }
    y += 374;

    // Custom Anki Query Builder
    b.fill(40, y, 1184, 420, PAPER);
    b.stroke(40, y, 1184, 420, 3, INK);
    b.text(68, y + 24, 1128, 30, "CUSTOM ANKI QUERY FILTER", "mono", 16, INK, "left");

    // Search input HitRegion
    b.fill(68, y + 66, 1128, 84, PARCHMENT);
    b.stroke(68, y + 66, 1128, 84, 3, INK);
    let q_disp = if rt.meta.custom_query.is_empty() {
        "Tap to enter query (e.g. deck:CS is:leech -is:suspended)"
    } else {
        rt.meta.custom_query.as_str()
    };
    b.text(
        92,
        centered_y(y + 66, 84, 22),
        1080,
        36,
        truncate_chars(q_disp, 68),
        "mono",
        22,
        if rt.meta.custom_query.is_empty() { MUTED } else { INK },
        "left",
    );
    b.hit("__search__:submit_input", 68, y + 66, 1128, 84, "Edit Custom Query");

    let match_count = rt.query_card_ids(&rt.meta.custom_query, now).len();
    b.button(
        "custom:preset:query",
        68,
        y + 174,
        1128,
        82,
        &format!("Start Custom Session ({match_count} cards match)"),
        true,
        24,
    );

    b.text_wrap(
        68,
        y + 278,
        1128,
        120,
        "Syntax: deck:Japanese   tag:rust   is:due   is:new   is:learn   is:review   is:suspended   is:buried   is:leech   is:marked   flag:1..7   prop:lapses>=3   prop:ivl>=14   -negated",
        "mono",
        16,
        DARK,
        "left",
        4,
    );

    draw_bottom_dock(b, &Screen::CustomStudy);
}

// =============================================================================
// 5. FULL CARD BROWSER & INSPECTOR
// =============================================================================
fn render_browser(rt: &AnkiRuntime, now: i64, b: &mut CanvasBuilder) {
    let ids = rt.filtered_browser_cards(now);
    let sub = format!("{} matches · Sort: {}", ids.len(), rt.meta.browser_sort.label());
    draw_top_bar(b, "nav:decks", "← Decks", "BROWSE", &sub, Some(("browser:sort_cycle", "Sort ↻")));

    // Search bar (bound to BrowserSearch on entering Browser)
    b.fill(40, 124, 1184, 74, PAPER);
    b.stroke(40, 124, 1184, 74, 3, INK);
    let q_disp = if rt.meta.browser_query.is_empty() {
        "Search text, deck:, tag:, is:leech, flag:1, prop:lapses>=3..."
    } else {
        rt.meta.browser_query.as_str()
    };
    b.text(
        64,
        centered_y(124, 74, 21),
        1136,
        34,
        truncate_chars(q_disp, 68),
        "mono",
        21,
        if rt.meta.browser_query.is_empty() { MUTED } else { INK },
        "left",
    );
    b.hit("__search__:submit_input", 40, 124, 1184, 74, "Search Cards");

    // Filter pills row (8 pills across 1184px: 136px w + 13px gap)
    let filters: [(BrowserFilter, &str); 8] = [
        (BrowserFilter::All, "all"),
        (BrowserFilter::Due, "due"),
        (BrowserFilter::New, "new"),
        (BrowserFilter::Learn, "learn"),
        (BrowserFilter::Review, "review"),
        (BrowserFilter::Suspended, "suspended"),
        (BrowserFilter::Leech, "leech"),
        (BrowserFilter::Flagged, "flagged"),
    ];
    for (i, (f, key)) in filters.iter().enumerate() {
        let px = 40 + (i as i16) * 149;
        b.pill_btn(
            format!("browser:filter:{key}"),
            px,
            212,
            138,
            50,
            f.label(),
            rt.meta.browser_filter == *f,
            17,
        );
    }

    let mut list_top = 278i16;
    if let Some(msg) = &rt.banner {
        draw_banner(b, msg, 274);
        list_top = 338;
    }

    // Card Inspector Modal
    if rt.browser_show_inspector {
        if let Some(cid) = rt.selected_browser_card_id {
            render_browser_inspector(rt, cid, now, b);
            draw_bottom_dock(b, &Screen::Browser);
            return;
        }
    }

    let per_page = if rt.banner.is_some() { 7usize } else { 8usize };
    let total_pages = ids.len().max(1).div_ceil(per_page);
    let page = rt.browser_page.min(total_pages.saturating_sub(1));
    let start = page * per_page;
    let slice = &ids[start..(start + per_page).min(ids.len())];

    let row_h = 136i16;
    for (idx, &cid) in slice.iter().enumerate() {
        let Some(card) = rt.find_card(cid) else { continue };
        let Some(note) = rt.find_note(card.note_id) else { continue };
        let ry = list_top + (idx as i16) * row_h;

        let bg = if card.suspended { PARCHMENT } else if idx % 2 == 1 { 249 } else { PAPER };
        b.fill(40, ry, 1184, (row_h - 8) as u16, bg);
        b.stroke(40, ry, 1184, (row_h - 8) as u16, 1, if card.suspended { DARK } else { RULE });

        let snippet = rt.card_front_snippet(card, 52);
        let mark_str = if note.marked { "★ " } else { "" };
        b.text(60, ry + 16, 860, 34, format!("{mark_str}{snippet}"), "serif", 22, INK, "left");

        let deck_short = truncate_chars(&card.deck, 30);
        let state_str = if card.suspended {
            "SUSP".into()
        } else {
            card.state.label().to_uppercase()
        };
        let due_str = format_relative_due(card.due_epoch, now);
        let meta = format!(
            "{deck_short}  ·  {state_str}  ·  Ivl {}d  ·  Lapses {}  ·  Due {due_str}",
            card.interval_days, card.lapses
        );
        b.text(60, ry + 62, 860, 26, meta, "mono", 14, MUTED, "left");

        if card.flag > 0 {
            draw_flag_glyph(b, 858, ry + 34, card.flag);
            b.text(874, ry + 22, 46, 24, flag_glyph(card.flag), "mono", 14, INK, "left");
        }
        // Tap row body to open full Inspector (Info, Flag, Mark, Reset, Delete)
        b.hit(format!("browser:inspect:{cid}"), 44, ry + 6, 880, (row_h - 20) as u16, "Inspect Card");

        // Direct quick buttons on right
        b.button(format!("browser:edit:{cid}"), 940, ry + 34, 118, 58, "Edit", false, 18);
        b.button(
            format!("browser:suspend:{cid}"),
            1070,
            ry + 34,
            134,
            58,
            if card.suspended { "Resume" } else { "Susp" },
            card.suspended,
            18,
        );
    }

    if slice.is_empty() {
        b.text(100, 620, 1064, 48, "No matching cards.", "serif", 30, MID, "center");
    }

    // Pager bar (y=1442..1504)
    if page > 0 {
        b.button("browser:prev_page", 40, 1444, 180, 58, "← Prev", false, 19);
    }
    b.text(
        240,
        centered_y(1444, 58, 16),
        784,
        28,
        format!("Page {} of {} ({} cards) · Tap any row for Info/Flag/Reset/Delete", page + 1, total_pages, ids.len()),
        "mono",
        15,
        MID,
        "center",
    );
    if page + 1 < total_pages {
        b.button("browser:next_page", 1044, 1444, 180, 58, "Next →", false, 19);
    }

    draw_bottom_dock(b, &Screen::Browser);
}

fn render_browser_inspector(rt: &AnkiRuntime, cid: u64, now: i64, b: &mut CanvasBuilder) {
    let Some(card) = rt.find_card(cid) else { return };
    let Some(note) = rt.find_note(card.note_id) else { return };

    b.fill(90, 356, 1084, 1020, PAPER);
    b.stroke(90, 356, 1084, 1020, 4, INK);
    b.fill(98, 364, 1068, 66, INK);
    b.text(124, centered_y(364, 66, 22), 1016, 36, format!("CARD #{}  ·  {}", card.id, note.note_type.label()), "mono", 22, PAPER, "left");

    let front_txt = truncate_chars(&rt.card_front_snippet(card, 160), 160);
    b.text_wrap(124, 456, 1016, 110, format!("Front: {front_txt}"), "serif", 22, INK, "left", 3);
    let back_txt = truncate_chars(&note.back.replace('\n', " "), 120);
    b.text_wrap(124, 580, 1016, 80, format!("Back: {back_txt}"), "sans", 20, DARK, "left", 2);

    let details = format!(
        "Deck: {}\nState: {}   Ivl: {}d   Ease: {:.0}%   Stab: {:.1}d   Reps: {}   Lapses: {}\nFlag: {}   Marked: {}   Suspended: {}   Due: {}\nTags: {}",
        card.deck,
        card.state.label(),
        card.interval_days,
        card.ease * 100.0,
        card.stability,
        card.reps,
        card.lapses,
        flag_name(card.flag),
        if note.marked { "Yes" } else { "No" },
        if card.suspended { "Yes" } else { "No" },
        format_relative_due(card.due_epoch, now),
        if note.tags.is_empty() { "(none)".into() } else { note.tags.join(" ") }
    );
    b.fill(124, 676, 1016, 210, PARCHMENT);
    b.stroke(124, 676, 1016, 210, 1, DARK);
    b.text_wrap(148, 700, 968, 170, details, "mono", 18, INK, "left", 6);

    // 2x3 action grid
    let actions: [(&str, &str, bool); 6] = [
        ("browser:insp_edit", "Edit Note", true),
        ("browser:insp_flag", "Cycle Flag", false),
        ("browser:insp_mark", if note.marked { "Unmark ★" } else { "Mark ★" }, false),
        ("browser:insp_suspend", if card.suspended { "Unsuspend" } else { "Suspend" }, false),
        ("browser:insp_reset", "Reset to New", false),
        ("browser:insp_delete", "Delete Card", false),
    ];
    for (i, (id, lbl, prim)) in actions.iter().enumerate() {
        let col = (i % 3) as i16;
        let row = (i / 3) as i16;
        b.button(*id, 124 + col * 348, 926 + row * 108, 324, 84, *lbl, *prim, 21);
    }

    b.button("browser:close_inspector", 124, 1260, 1016, 80, "Close Inspector", false, 23);
}

// =============================================================================
// 6. ADD / EDIT NOTE COMPOSER
// =============================================================================
fn render_note_editor(rt: &AnkiRuntime, b: &mut CanvasBuilder) {
    let is_edit = rt.note_draft.editing_note_id.is_some();
    let title = if is_edit { "EDIT NOTE" } else { "ADD NOTE" };
    let gen_cnt = AnkiRuntime::preview_note_card_count(&rt.note_draft);
    let sub = format!(
        "Creates {gen_cnt} card{} · Saved on Kindle",
        if gen_cnt == 1 { "" } else { "s" }
    );
    draw_top_bar(b, "composer:cancel", "← Back", title, &sub, None);

    let mut y = 124i16;
    if let Some(msg) = &rt.banner {
        draw_banner(b, msg, y);
        y += 66;
    }

    // Deck selector row
    b.text(44, y + 18, 120, 28, "DECK", "mono", 16, MUTED, "left");
    b.button("composer:deck_prev", 160, y, 80, 62, "◀", false, 22);
    b.fill(254, y, 876, 62, PARCHMENT);
    b.stroke(254, y, 876, 62, 2, INK);
    b.text(274, centered_y(y, 62, 22), 836, 36, truncate_chars(&rt.note_draft.deck, 42), "serif", 22, INK, "center");
    b.button("composer:deck_next", 1144, y, 80, 62, "▶", false, 22);
    y += 80;

    // Note Type pills
    let types: [(NoteType, &str, &str); 4] = [
        (NoteType::Basic, "basic", "Basic"),
        (NoteType::BasicReversed, "reversed", "Reversed (2)"),
        (NoteType::Cloze, "cloze", "Cloze"),
        (NoteType::TypeIn, "type_in", "Type-In"),
    ];
    for (i, (nt, key, lbl)) in types.iter().enumerate() {
        let tx = 40 + (i as i16) * 300;
        b.pill_btn(
            format!("composer:type:{key}"),
            tx,
            y,
            284,
            56,
            *lbl,
            rt.note_draft.note_type == *nt,
            19,
        );
    }
    y += 74;

    // Helper insert pills (Cloze / Hint / Type)
    b.button("composer:insert_c1", 40, y, 284, 52, "+ {{c1::...}}", false, 17);
    b.button("composer:insert_c2", 340, y, 284, 52, "+ {{c2::...}}", false, 17);
    b.button("composer:insert_hint", 640, y, 284, 52, "+ {{hint:...}}", false, 17);
    b.button("composer:insert_type", 940, y, 284, 52, "+ {{type:...}}", false, 17);
    y += 72;

    // 4 Field Boxes: focused field owns "__search__:submit_input" (1 tap -> OS keyboard!),
    // unfocused fields switch focus unambiguously ("composer:focus:<name>").
    let is_cloze = rt.note_draft.note_type == NoteType::Cloze;
    let back_label = if is_cloze {
        "BACK EXTRA (optional for Cloze)"
    } else {
        "BACK / ANSWER"
    };
    let fields: [(u8, &str, &str, &str, u16, bool); 4] = [
        (0, "front", "FRONT / CLOZE TEXT", &rt.note_draft.front, 200, false),
        (1, "back", back_label, &rt.note_draft.back, 160, is_cloze),
        (2, "extra", "EXTRA / NOTES (optional)", &rt.note_draft.extra, 128, false),
        (3, "tags", "TAGS (space-separated)", &rt.note_draft.tags, 96, false),
    ];

    for (idx, key, label, value, fh, dimmed) in fields {
        let focused = rt.note_draft.focused_field == idx;
        b.fill(40, y, 1184, fh, if focused { PAPER } else if dimmed { 242 } else { 248 });
        b.stroke(40, y, 1184, fh, if focused { 4 } else { 1 }, if focused { INK } else { RULE });

        let tag = if focused {
            format!("{label}   [TAP BOX TO TYPE]")
        } else {
            format!("{label}   [TAP TO SELECT]")
        };
        b.text(64, y + 14, 1136, 22, tag, "mono", 14, if focused { INK } else { MUTED }, "left");

        let disp = if value.is_empty() {
            if focused { "Tap here to open keyboard..." } else { "(empty)" }
        } else {
            value
        };
        b.text_wrap(
            64,
            y + 44,
            1136,
            fh.saturating_sub(56),
            disp,
            if idx == 3 { "mono" } else { "serif" },
            if idx == 3 { 20 } else { 23 },
            if value.is_empty() { MUTED } else { INK },
            "left",
            4,
        );

        let hit_id = if focused {
            "__search__:submit_input".to_string()
        } else {
            format!("composer:focus:{key}")
        };
        b.hit(hit_id, 40, y, 1184, fh, label);
        y += fh as i16 + 18;
    }

    // Save / Cancel / Delete buttons (y=1240..1360 or relative)
    let act_y = y.max(1220);
    if is_edit {
        b.button("composer:save", 40, act_y, 560, 88, "Save Changes", true, 24);
        b.button("composer:cancel", 620, act_y, 290, 88, "Cancel", false, 22);
        b.button("composer:delete_note", 930, act_y, 294, 88, "Delete Note", false, 22);
    } else {
        b.button("composer:save", 40, act_y, 760, 88, "Save Note to Deck", true, 25);
        b.button("composer:cancel", 820, act_y, 404, 88, "Cancel", false, 23);
    }

    draw_bottom_dock(b, &Screen::NoteEditor);
}

// =============================================================================
// 7. DECK OPTIONS EDITOR
// =============================================================================
fn render_deck_options(rt: &AnkiRuntime, b: &mut CanvasBuilder) {
    let name = rt.options_deck_name.clone();
    let opts = rt.deck_options(&name);
    draw_top_bar(
        b,
        "nav:decks",
        "← Decks",
        "DECK OPTIONS",
        &truncate_chars(&name, 48),
        None,
    );

    let mut y = 132i16;
    if let Some(msg) = &rt.banner {
        draw_banner(b, msg, y);
        y += 68;
    }

    if rt.pending_delete_deck {
        b.fill(140, 480, 984, 380, PAPER);
        b.stroke(140, 480, 984, 380, 4, INK);
        b.text(180, 540, 904, 46, "Delete Deck & All Cards?", "display", 34, INK, "center");
        b.text(180, 608, 904, 34, truncate_chars(&name, 46), "mono", 20, MID, "center");
        b.button("opts:delete_cancel", 190, 710, 412, 86, "Cancel", false, 24);
        b.button("opts:delete_confirm", 662, 710, 412, 86, "Confirm Delete", true, 24);
        return;
    }

    // Stepper rows
    let rows: [(&str, String, Option<(&str, &str)>); 10] = [
        ("New Cards / Day", format!("{}", opts.new_per_day), Some(("opts:new_dec", "opts:new_inc"))),
        ("Max Reviews / Day", format!("{}", opts.reviews_per_day), Some(("opts:rev_dec", "opts:rev_inc"))),
        ("Scheduler Engine", opts.scheduler.label().into(), None),
        ("FSRS Target Retention", format!("{:.0}%", opts.desired_retention * 100.0), Some(("opts:ret_dec", "opts:ret_inc"))),
        ("Learning Steps", opts.learning_steps.clone(), None),
        ("Leech Threshold", format!("{} lapses", opts.leech_threshold), Some(("opts:leech_dec", "opts:leech_inc"))),
        ("Bury Siblings", if opts.bury_siblings { "ON".into() } else { "OFF".into() }, None),
        ("Auto-Suspend Leeches", if opts.auto_suspend_leeches { "ON".into() } else { "OFF".into() }, None),
        ("Show Review Timer", if opts.show_timer { "ON".into() } else { "OFF".into() }, None),
        ("Show Furigana", if opts.show_furigana { "ON".into() } else { "OFF".into() }, None),
    ];
    let toggle_ids = [
        "",
        "",
        "opts:sched_toggle",
        "",
        "opts:steps_cycle",
        "",
        "opts:bury_toggle",
        "opts:autosusp_toggle",
        "opts:timer_toggle",
        "opts:furi_toggle",
    ];

    for (i, (label, val, step)) in rows.iter().enumerate() {
        let ry = y + (i as i16) * 112;
        if i % 2 == 1 {
            b.fill(40, ry, 1184, 102, 248);
        }
        b.stroke(40, ry, 1184, 102, 1, RULE);
        b.text(72, centered_y(ry, 102, 24), 560, 38, *label, "sans", 24, INK, "left");

        if let Some((dec_id, inc_id)) = step {
            b.button(*dec_id, 750, ry + 18, 96, 66, "−", false, 28);
            b.text(858, centered_y(ry, 102, 24), 220, 38, val.clone(), "mono", 24, INK, "center");
            b.button(*inc_id, 1090, ry + 18, 96, 66, "+", false, 28);
        } else {
            let tid = toggle_ids[i];
            let is_on = val == "ON" || val == "FSRS-5";
            b.button(tid, 820, ry + 18, 366, 66, val, is_on, 22);
        }
    }

    b.button("nav:decks", 40, 1460, 760, 88, "Save & Return to Decks", true, 24);
    b.button("opts:delete_request", 828, 1460, 396, 88, "Delete Deck", false, 22);
}

// =============================================================================
// 8. RICH E-INK STATISTICS & ANALYTICS DASHBOARD
// =============================================================================
fn render_stats(rt: &AnkiRuntime, now: i64, b: &mut CanvasBuilder) {
    let stats = rt.compute_analytics(now);
    draw_top_bar(
        b,
        "nav:decks",
        "← Decks",
        "STATISTICS",
        &format!("Scope: {}", stats.scope_label),
        Some(("stats:toggle_scope", "Scope ↻")),
    );

    // 4 KPI Cards (y=128..264)
    let kpis: [(&str, String); 4] = [
        ("STREAK", format!("{}d", stats.streak_days)),
        ("TOTAL REVIEWS", format!("{}", stats.total_reviews)),
        ("TRUE RETENTION", format!("{:.1}%", stats.true_retention_pct)),
        ("AVG RETRIEVABILITY", format!("{:.0}%", stats.avg_retrievability_pct)),
    ];
    for (i, (lbl, val)) in kpis.iter().enumerate() {
        let kx = 40 + (i as i16) * 300;
        b.fill(kx, 128, 284, 132, PAPER);
        b.stroke(kx, 128, 284, 132, 2, INK);
        b.text(kx, 148, 284, 22, *lbl, "mono", 13, MUTED, "center");
        b.text(kx, 182, 284, 56, val.clone(), "display", 42, INK, "center");
    }

    // -------------------------------------------------------------------------
    // 12-Week Review Heatmap Calendar (y=286..654)
    // -------------------------------------------------------------------------
    b.fill(40, 286, 1184, 368, PAPER);
    b.dither(42, 288, 1180, 52, PARCHMENT, PAPER);
    b.stroke(40, 286, 1184, 368, 2, INK);
    b.text(68, 308, 600, 28, "12-WEEK REVIEW HEATMAP", "mono", 16, INK, "left");
    b.text(
        700,
        308,
        492,
        28,
        format!("Today: {} cards ({:.1} min)", stats.today_reviewed, stats.today_minutes),
        "mono",
        15,
        MID,
        "right",
    );

    let max_hm = stats.heatmap.iter().copied().max().unwrap_or(1).max(1);
    let cell_sz = 32u16;
    let col_w = 74u16;
    let col_gap = 16i16;
    let start_x = 120i16;
    let start_y = 356i16;
    let day_labels = ["M", "", "W", "", "F", "", "S"];
    for (r, dl) in day_labels.iter().enumerate() {
        if !dl.is_empty() {
            b.text(68, start_y + (r as i16) * (cell_sz as i16 + 4) + 5, 44, 24, *dl, "mono", 14, MUTED, "center");
        }
    }
    for (i, &count) in stats.heatmap.iter().enumerate() {
        let col = (i / 7) as i16;
        let row = (i % 7) as i16;
        let cx = start_x + col * (col_w as i16 + col_gap);
        let cy = start_y + row * (cell_sz as i16 + 4);
        let ratio = count as f64 / max_hm as f64;
        if count == 0 {
            b.fill(cx, cy, col_w, cell_sz - 4, PAPER);
            b.stroke(cx, cy, col_w, cell_sz - 4, 1, PARCHMENT);
        } else if ratio < 0.25 {
            b.fill(cx, cy, col_w, cell_sz - 4, PARCHMENT);
            b.stroke(cx, cy, col_w, cell_sz - 4, 1, RULE);
        } else if ratio < 0.50 {
            b.fill(cx, cy, col_w, cell_sz - 4, RULE);
        } else if ratio < 0.78 {
            b.fill(cx, cy, col_w, cell_sz - 4, MID);
        } else {
            b.fill(cx, cy, col_w, cell_sz - 4, INK);
        }
    }
    // Intensity legend
    b.text(780, 616, 80, 22, "Less", "mono", 13, MUTED, "right");
    for (i, g) in [PAPER, PARCHMENT, RULE, MID, INK].iter().enumerate() {
        let lx = 872 + (i as i16) * 34;
        b.fill(lx, 616, 26, 18, *g);
        b.stroke(lx, 616, 26, 18, 1, RULE);
    }
    b.text(1048, 616, 80, 22, "More", "mono", 13, MUTED, "left");

    // -------------------------------------------------------------------------
    // 14-Day Future Due Forecast (y=678..1028)
    // -------------------------------------------------------------------------
    b.fill(40, 678, 1184, 348, PAPER);
    b.dither(42, 680, 1180, 52, PARCHMENT, PAPER);
    b.stroke(40, 678, 1184, 348, 2, INK);
    let max_fc = stats.forecast_14d.iter().copied().max().unwrap_or(1).max(1);
    b.text(68, 700, 700, 28, "14-DAY DUE FORECAST (LEARN / REVIEW)", "mono", 16, INK, "left");
    b.text(800, 700, 392, 28, format!("Peak: {max_fc} cards/day"), "mono", 15, MID, "right");

    let chart_base = 964i16;
    let chart_h = 196.0f64;
    b.line(84, chart_base - 196, 1188, chart_base - 196, 1, PARCHMENT);
    b.line(84, chart_base - 98, 1188, chart_base - 98, 1, PARCHMENT);
    b.line(84, chart_base, 1188, chart_base, 2, INK);

    for (d, &cnt) in stats.forecast_14d.iter().enumerate() {
        let bx = 98 + (d as i16) * 78;
        let bh = ((cnt as f64 / max_fc as f64) * chart_h).round() as u16;
        if bh > 0 {
            let fill_g = if d == 0 { INK } else if d < 4 { DARK } else { MID };
            b.fill(bx, chart_base - bh as i16, 52, bh, fill_g);
            if cnt > 0 {
                b.text(bx - 6, chart_base - bh as i16 - 26, 64, 22, format!("{cnt}"), "mono", 13, INK, "center");
            }
        }
        let lbl = if d == 0 {
            "Now".into()
        } else {
            format!("+{d}")
        };
        if d == 0 || d % 2 == 0 {
            b.text(bx - 6, chart_base + 12, 64, 22, lbl, "mono", 13, MUTED, "center");
        }
    }

    // -------------------------------------------------------------------------
    // Card Maturity Stacked Bar (y=1050..1240)
    // -------------------------------------------------------------------------
    b.fill(40, 1050, 1184, 188, PAPER);
    b.stroke(40, 1050, 1184, 188, 2, INK);
    b.text(68, 1072, 600, 26, "CARD MATURITY BREAKDOWN", "mono", 16, INK, "left");
    let mat_total = stats.maturity.iter().sum::<usize>().max(1);
    let bar_x = 68i16;
    let bar_w = 1128usize;
    let bar_y = 1114i16;
    let bar_h = 46u16;
    let mat_specs: [(&str, usize, u8); 5] = [
        ("New", stats.maturity[0], PAPER),
        ("Learn", stats.maturity[1], PARCHMENT),
        ("Young", stats.maturity[2], RULE),
        ("Mature", stats.maturity[3], INK),
        ("Susp", stats.maturity[4], MID),
    ];
    let mut cx = bar_x;
    let bar_right = bar_x + bar_w as i16;
    let mut prev_gray: Option<u8> = None;
    for (_, cnt, gray) in &mat_specs {
        let raw_w = ((*cnt as f64 / mat_total as f64) * bar_w as f64).round() as i16;
        let seg_w = raw_w.min(bar_right - cx).max(0) as u16;
        if seg_w > 0 {
            b.fill(cx, bar_y, seg_w, bar_h, *gray);
            if let Some(pg) = prev_gray {
                let div_color = if pg == INK { PAPER } else { INK };
                b.line(cx, bar_y, cx, bar_y + bar_h as i16, 2, div_color);
            }
            cx += seg_w as i16;
            prev_gray = Some(*gray);
        }
    }
    b.stroke(bar_x, bar_y, bar_w as u16, bar_h, 2, INK);
    for (i, (lbl, cnt, gray)) in mat_specs.iter().enumerate() {
        let lx = 68 + (i as i16) * 228;
        let pct = (*cnt as f64 / mat_total as f64) * 100.0;
        b.fill(lx, 1180, 24, 24, *gray);
        b.stroke(lx, 1180, 24, 24, 1, INK);
        b.text(lx + 34, 1180, 188, 26, format!("{lbl}: {cnt} ({pct:.0}%)"), "mono", 14, INK, "left");
    }

    // -------------------------------------------------------------------------
    // Answer Buttons & Study Speed (y=1260..1492)
    // -------------------------------------------------------------------------
    b.fill(40, 1260, 1184, 234, PAPER);
    b.stroke(40, 1260, 1184, 234, 2, INK);
    b.text(68, 1282, 540, 26, "ANSWER BUTTONS", "mono", 16, INK, "left");
    b.text(
        640,
        1282,
        552,
        26,
        format!("Avg {:.1}s / card · {:.1} min today", stats.avg_secs_per_card, stats.today_minutes),
        "mono",
        15,
        MID,
        "right",
    );

    let r_total = stats.ratings.iter().sum::<usize>().max(1);
    let r_specs: [(&str, usize, u8, bool); 4] = [
        ("Again", stats.ratings[0], RULE, true),
        ("Hard", stats.ratings[1], MID, true),
        ("Good", stats.ratings[2], INK, false),
        ("Easy", stats.ratings[3], DARK, false),
    ];
    for (i, (lbl, cnt, gray, outlined)) in r_specs.iter().enumerate() {
        let ry = 1324 + (i as i16) * 40;
        b.text(68, ry + 2, 100, 24, *lbl, "mono", 15, INK, "left");
        b.fill(176, ry + 2, 820, 24, 245);
        b.stroke(176, ry + 2, 820, 24, 1, RULE);
        let pct = *cnt as f64 / r_total as f64;
        let fw = (pct * 820.0).round() as u16;
        if fw > 0 {
            b.fill(176, ry + 2, fw, 24, *gray);
            if *outlined {
                b.stroke(176, ry + 2, fw, 24, 2, INK);
            }
        }
        b.text(1012, ry + 2, 180, 24, format!("{cnt} ({:.0}%)", pct * 100.0), "mono", 15, INK, "right");
    }

    draw_bottom_dock(b, &Screen::Stats);
}

// =============================================================================
// 9. TSV QUICK-IMPORT & JSON DECK BRIDGE
// =============================================================================
fn render_import(rt: &AnkiRuntime, b: &mut CanvasBuilder) {
    draw_top_bar(b, "nav:decks", "← Decks", "IMPORT", "TSV paste or JSON deck URL", None);

    let mut y = 136i16;
    if let Some(msg) = &rt.banner {
        draw_banner(b, msg, y);
        y += 68;
    }

    b.pill_btn("import:mode_tsv", 40, y, 580, 66, "TSV Quick-Import (front\\tback)", !rt.meta.import_url_mode, 21);
    b.pill_btn("import:mode_url", 644, y, 580, 66, "JSON Deck URL (Bridge)", rt.meta.import_url_mode, 21);
    y += 96;

    // Target deck picker
    b.text(44, y + 18, 220, 28, "TARGET DECK:", "mono", 18, MUTED, "left");
    b.fill(268, y, 760, 64, PARCHMENT);
    b.stroke(268, y, 760, 64, 2, INK);
    b.text(288, centered_y(y, 64, 22), 720, 36, truncate_chars(&rt.meta.import_deck, 40), "serif", 22, INK, "center");
    b.button("import:deck_next", 1044, y, 180, 64, "Next ↻", false, 20);
    y += 96;

    b.fill(40, y, 1184, 340, PAPER);
    b.stroke(40, y, 1184, 340, 3, INK);
    let label = if rt.meta.import_url_mode {
        "JSON DECK URL  [TAP TO TYPE]"
    } else {
        "TSV LINES (front\\tback\\textra\\ttags)  [TAP TO TYPE]"
    };
    b.text(68, y + 20, 1128, 24, label, "mono", 15, INK, "left");
    let disp = if rt.meta.import_input.is_empty() {
        if rt.meta.import_url_mode {
            "https://example.org/deck.json or http://192.168.1.x:8080/deck.json"
        } else {
            "Question\\tAnswer\\tOptional extra\\ttag1 tag2"
        }
    } else {
        rt.meta.import_input.as_str()
    };
    b.text_wrap(
        68,
        y + 62,
        1128,
        244,
        disp,
        "mono",
        20,
        if rt.meta.import_input.is_empty() { MUTED } else { INK },
        "left",
        8,
    );
    b.hit("__search__:submit_input", 40, y, 1184, 340, "Edit Import Data");
    y += 374;

    b.button("import:run", 40, y, 1184, 92, "Import Notes Now", true, 26);
    y += 126;

    b.fill(40, y, 1184, 240, PARCHMENT);
    b.stroke(40, y, 1184, 240, 1, DARK);
    b.text_wrap(
        68,
        y + 28,
        1128,
        184,
        "TSV Example (use literal \\t between columns, \\n between notes):\nCapital of France\\tParis\\tSeine River\\tgeo eu\\n{{c1::Rust}} prevents data races\\t\\tMemory safety\\tcs\n\nJSON Bridge Schema:\n{\"deck\":\"My Deck\", \"notes\":[{\"front\":\"Q\",\"back\":\"A\",\"type\":\"basic|reversed|cloze|type_in\",\"tags\":[\"t1\"]}]}",
        "mono",
        17,
        INK,
        "left",
        7,
    );

    draw_bottom_dock(b, &Screen::Import);
}

// =============================================================================
// 10. SYNC & SETUP (full_canvas: false -> native Config header & QR handoff!)
// =============================================================================
fn render_setup_native(
    rt: &AnkiRuntime,
    now_epoch_ms: i64,
    ankiweb_email: &str,
    ankiconnect_url: &str,
    has_api_key: bool,
    deck_filter: &str,
) -> ScreenView {
    let now_s = now_epoch_ms / 1000;
    let email_trimmed = ankiweb_email.trim();
    let url_trimmed = ankiconnect_url.trim();
    let filter_display = if deck_filter.trim().is_empty() {
        "All decks"
    } else {
        deck_filter.trim()
    };
    let last_sync = rt
        .meta
        .sync
        .last_sync_epoch
        .map(|ts| {
            let ago = now_s.saturating_sub(ts);
            let rel = if ago < 60 {
                "Just now".to_string()
            } else if ago < 3600 {
                format!("{}m ago", ago / 60)
            } else if ago < 86_400 {
                format!("{}h ago", ago / 3600)
            } else {
                format!("{}d ago", ago / 86_400)
            };
            format!("Last synced {rel}")
        })
        .unwrap_or_else(|| "Not synced yet".into());

    let qr = rt.meta.sync.qr_visible.then(|| QrHandoff {
        title: "Connect Anki on Phone".into(),
        caption: "Scan with your phone camera to sign in to AnkiWeb or upload an .apkg deck file.".into(),
        url: "calico://anki-signin".into(),
        dismiss_action: "setup:dismiss_qr".into(),
    });

    let reset_item = if rt.meta.sync.pending_reset_confirm {
        ListItem {
            id: "reset_confirm".into(),
            title: "Confirm Reset Starter Decks?".into(),
            subtitle: "Replaces current cards & review history with the 4 starter decks.".into(),
            badge: Some("CAUTION".into()),
            action_id: "setup:reset_confirm".into(),
            primary_label: Some("Yes, Reset".into()),
            secondary_action_id: Some("setup:reset_cancel".into()),
            secondary_label: Some("Cancel".into()),
        }
    } else {
        ListItem {
            id: "reset_starter".into(),
            title: "Reset / Restore Starter Decks".into(),
            subtitle: "Reloads World, Japanese, CS Rust, and Cell Biology starter decks + 30d history.".into(),
            badge: Some(format!("{} cards", rt.cards.len())),
            action_id: "setup:reset_request".into(),
            primary_label: Some("Reset".into()),
            secondary_action_id: None,
            secondary_label: None,
        }
    };

    let account_subtitle = if !email_trimmed.is_empty() {
        format!("Signed in as {email_trimmed} — scan QR anytime to re-sync or import an .apkg deck.")
    } else {
        "Not signed in — scan QR with your phone to log in with your AnkiWeb email & password or import a .apkg deck.".into()
    };

    let status_line = rt
        .meta
        .sync
        .last_error
        .as_deref()
        .unwrap_or(if rt.meta.sync.last_status.trim().is_empty() {
            "Ready to study offline."
        } else {
            rt.meta.sync.last_status.as_str()
        });

    let desktop_configured = !url_trimmed.is_empty();
    let desktop_badge = if desktop_configured {
        if has_api_key {
            "CONNECTED · LOCKED"
        } else {
            "CONNECTED"
        }
    } else {
        "OPTIONAL"
    };
    let desktop_subtitle = if desktop_configured {
        format!("Connected to your computer over Wi-Fi ({filter_display}).")
    } else {
        "Optional: sync directly with Desktop Anki over home Wi-Fi using the Phone QR page.".into()
    };

    let items = vec![
        ListItem {
            id: "ankiweb_account".into(),
            title: "AnkiWeb Account".into(),
            subtitle: account_subtitle,
            badge: Some(if !email_trimmed.is_empty() {
                "CONNECTED".into()
            } else {
                "NOT SIGNED IN".into()
            }),
            action_id: "setup:phone_qr".into(),
            primary_label: Some("Phone QR".into()),
            secondary_action_id: None,
            secondary_label: None,
        },
        ListItem {
            id: "sync_status".into(),
            title: "Collection & Sync Status".into(),
            subtitle: format!("{last_sync}\n{status_line}"),
            badge: Some(format!(
                "{} cards · {} decks · {} · {:.0}%",
                rt.cards.len(),
                rt.meta.decks.len(),
                rt.meta.default_scheduler.label(),
                rt.meta.default_retention * 100.0
            )),
            action_id: if rt.outbox.is_empty() {
                String::new()
            } else {
                "setup:clear_outbox".into()
            },
            primary_label: if rt.outbox.is_empty() {
                None
            } else {
                Some("Clear Queue".into())
            },
            secondary_action_id: None,
            secondary_label: None,
        },
        ListItem {
            id: "desktop_sync".into(),
            title: "Desktop Sync (Optional)".into(),
            subtitle: desktop_subtitle,
            badge: Some(desktop_badge.into()),
            action_id: if desktop_configured {
                "setup:sync".into()
            } else {
                String::new()
            },
            primary_label: if desktop_configured {
                Some("Sync Now".into())
            } else {
                None
            },
            secondary_action_id: None,
            secondary_label: None,
        },
        reset_item,
    ];

    let mut actions = vec![ActionButton {
        id: "setup:phone_qr".into(),
        label: "Sign in / Import on Phone (QR)".into(),
        primary: true,
    }];
    if desktop_configured {
        actions.push(ActionButton {
            id: "setup:sync".into(),
            label: "Sync Desktop".into(),
            primary: false,
        });
    }
    actions.push(ActionButton {
        id: "nav:decks".into(),
        label: "← Decks".into(),
        primary: false,
    });

    ScreenView {
        title: "Anki Sync & Setup".into(),
        subtitle: Some("AnkiWeb sign-in & .apkg import".into()),
        search_bar: None,
        status_banner: rt.banner.clone().or_else(|| {
            Some("Tap Sign in / Import on Phone (QR) to bring your Anki decks to Kindle.".into())
        }),
        qr_handoff: qr,
        full_canvas: false,
        canvas: None,
        items,
        actions,
        page: 0,
        total_pages: 1,
    }
}
