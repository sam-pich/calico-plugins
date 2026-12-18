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

pub const ICON_WAGON: u16 = 0;
pub const ICON_RIFLE: u16 = 1;
pub const ICON_CAMP: u16 = 2;
pub const ICON_SACK: u16 = 3;
pub const ICON_MAP: u16 = 4;
pub const ICON_CALENDAR: u16 = 5;
pub const ICON_CRATE: u16 = 6;
pub const ICON_WHEEL: u16 = 7;
pub const ICON_FAIR: u16 = 8;
pub const ICON_RAIN: u16 = 9;
pub const ICON_SNOW: u16 = 10;
pub const ICON_PARTY: u16 = 11;

pub const PORTRAIT_LEADER: u16 = 0;
pub const PORTRAIT_WOMAN: u16 = 1;
pub const PORTRAIT_DOCTOR: u16 = 2;
pub const PORTRAIT_TRADER: u16 = 3;
pub const PORTRAIT_FERRYMAN: u16 = 4;
pub const PORTRAIT_HAZARD: u16 = 5;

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

#[derive(Serialize)]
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

#[derive(Serialize)]
pub struct PluginCanvas {
    pub width: u16,
    pub height: u16,
    pub background: u8,
    pub anim_frames: u8,
    pub commands: Vec<CanvasCmd>,
}

pub struct CanvasBuilder {
    cmds: Vec<CanvasCmd>,
    anim_frames: u8,
}

pub struct ChoiceCardSpec<'a> {
    pub x: i16,
    pub y: i16,
    pub w: u16,
    pub h: u16,
    pub title: &'a str,
    pub desc: &'a str,
    pub tag: Option<&'a str>,
    pub cta_label: &'a str,
    pub action_id: &'a str,
    pub enabled: bool,
    pub max_lines: u8,
}

impl CanvasBuilder {
    pub fn new(anim_frames: u8) -> Self {
        Self {
            cmds: Vec::with_capacity(256),
            anim_frames,
        }
    }

    pub fn finish(self) -> PluginCanvas {
        PluginCanvas {
            width: CANVAS_W,
            height: CANVAS_H,
            background: PARCHMENT,
            anim_frames: self.anim_frames,
            commands: self.cmds,
        }
    }

    pub fn fill_rect(&mut self, x: i16, y: i16, w: u16, h: u16, gray: u8) {
        self.cmds.push(CanvasCmd::FillRect { x, y, w, h, gray });
    }

    pub fn stroke_rect(&mut self, x: i16, y: i16, w: u16, h: u16, thickness: u8, gray: u8) {
        self.cmds.push(CanvasCmd::StrokeRect {
            x,
            y,
            w,
            h,
            thickness,
            gray,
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

    pub fn polygon(&mut self, points: Vec<[i16; 2]>, gray: u8, fill: bool, thickness: u8) {
        self.cmds.push(CanvasCmd::Polygon {
            points,
            gray,
            fill,
            thickness,
        });
    }

    pub fn text(
        &mut self,
        r: [i16; 4],
        text: impl Into<String>,
        font: &str,
        size: u8,
        gray: u8,
        align: &str,
    ) {
        self.cmds.push(CanvasCmd::Text {
            x: r[0],
            y: r[1],
            w: r[2].max(0) as u16,
            h: r[3].max(0) as u16,
            text: text.into(),
            font: font.into(),
            size,
            gray,
            align: align.into(),
        });
    }

    pub fn text_wrap(
        &mut self,
        r: [i16; 4],
        text: impl Into<String>,
        style: (&str, u8, u8, &str),
        max_lines: u8,
    ) {
        self.cmds.push(CanvasCmd::TextWrap {
            x: r[0],
            y: r[1],
            w: r[2].max(0) as u16,
            h: r[3].max(0) as u16,
            text: text.into(),
            font: style.0.into(),
            size: style.1,
            gray: style.2,
            align: style.3.into(),
            max_lines,
        });
    }

    pub fn blit_full(&mut self, asset: &str, x: i16, y: i16, w: u16, h: u16) {
        self.cmds.push(CanvasCmd::BlitAsset {
            asset: asset.into(),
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
    }

    pub fn blit_bg_scroll(&mut self, asset: &str, x: i16, y: i16, w: u16, h: u16, scroll: i16) {
        self.cmds.push(CanvasCmd::BlitAsset {
            asset: asset.into(),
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
            scroll_x_per_frame: scroll,
            bob_y_px: 0,
        });
    }

    pub fn blit_sprite_anim(
        &mut self,
        asset: &str,
        frame_size: (u16, u16),
        dst: (i16, i16),
        frame_count: u8,
        bob_y_px: i8,
    ) {
        self.cmds.push(CanvasCmd::BlitAsset {
            asset: asset.into(),
            src_x: 0,
            src_y: 0,
            src_w: frame_size.0,
            src_h: frame_size.1,
            dst_x: dst.0,
            dst_y: dst.1,
            dst_w: frame_size.0,
            dst_h: frame_size.1,
            flip_x: false,
            tile: false,
            frame_stride_x: frame_size.0,
            frame_count,
            scroll_x_per_frame: 0,
            bob_y_px,
        });
    }

    pub fn blit_tile(&mut self, asset: &str, x: i16, y: i16, w: u16, h: u16) {
        self.cmds.push(CanvasCmd::BlitAsset {
            asset: asset.into(),
            src_x: 0,
            src_y: 0,
            src_w: 0,
            src_h: 0,
            dst_x: x,
            dst_y: y,
            dst_w: w,
            dst_h: h,
            flip_x: false,
            tile: true,
            frame_stride_x: 0,
            frame_count: 0,
            scroll_x_per_frame: 0,
            bob_y_px: 0,
        });
    }

    pub fn icon(&mut self, idx: u16, x: i16, y: i16, w: u16, h: u16) {
        self.cmds.push(CanvasCmd::BlitAsset {
            asset: "icons_12.png".into(),
            src_x: idx.saturating_mul(84),
            src_y: 0,
            src_w: 84,
            src_h: 84,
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
    }

    pub fn portrait(&mut self, idx: u16, x: i16, y: i16, w: u16, h: u16) {
        self.cmds.push(CanvasCmd::BlitAsset {
            asset: "portraits_6.png".into(),
            src_x: idx.saturating_mul(196),
            src_y: 0,
            src_w: 196,
            src_h: 232,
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

    pub fn birch_frame(&mut self) {
        self.blit_tile("tex_birch.png", 0, 0, CANVAS_W, 34);
        self.blit_tile("tex_birch.png", 0, 1638, CANVAS_W, 42);
        self.blit_tile("tex_birch.png", 0, 34, 38, 1604);
        self.blit_tile("tex_birch.png", 1226, 34, 38, 1604);
        self.blit_tile("tex_birch.png", 34, 174, 1196, 26);
        self.blit_tile("tex_birch.png", 34, 712, 1196, 36);
        self.blit_tile("tex_birch.png", 34, 1448, 1196, 194);
        self.stroke_rect(0, 0, CANVAS_W, CANVAS_H, 4, INK);
        self.stroke_rect(14, 14, CANVAS_W - 28, CANVAS_H - 28, 2, DARK);
        for (rx, ry) in [
            (22i16, 22i16),
            (CANVAS_W as i16 - 22, 22),
            (22, CANVAS_H as i16 - 22),
            (CANVAS_W as i16 - 22, CANVAS_H as i16 - 22),
        ] {
            self.circle(rx, ry, 5, PAPER, true, 1);
            self.circle(rx, ry, 5, INK, false, 2);
        }
    }

    pub fn riveted_panel(&mut self, x: i16, y: i16, w: u16, h: u16, bg: u8) {
        self.fill_rect(x + 3, y + 3, w, h, MID);
        self.fill_rect(x, y, w, h, bg);
        self.stroke_rect(x, y, w, h, 3, INK);
        if w > 16 && h > 16 {
            self.stroke_rect(x + 5, y + 5, w - 10, h - 10, 1, RULE);
            for (rx, ry) in [
                (x + 11, y + 11),
                (x + w as i16 - 11, y + 11),
                (x + 11, y + h as i16 - 11),
                (x + w as i16 - 11, y + h as i16 - 11),
            ] {
                self.circle(rx, ry, 3, DARK, true, 1);
            }
        }
    }

    pub fn parchment_card(&mut self, x: i16, y: i16, w: u16, h: u16) {
        self.fill_rect(x + 4, y + 4, w, h, MID);
        self.fill_rect(x, y, w, h, PAPER);
        self.stroke_rect(x, y, w, h, 3, INK);
        self.stroke_rect(x + 8, y + 8, w - 16, h - 16, 1, RULE);
        for (nx, ny) in [
            (x + 8, y + 8),
            (x + w as i16 - 18, y + 8),
            (x + 8, y + h as i16 - 18),
            (x + w as i16 - 18, y + h as i16 - 18),
        ] {
            self.stroke_rect(nx, ny, 10, 10, 1, DARK);
        }
    }

    pub fn tactile_btn(
        &mut self,
        r: [i16; 4],
        label: &str,
        action_id: &str,
        primary: bool,
        font_size: u8,
    ) {
        let (x, y) = (r[0], r[1]);
        let w = r[2].max(0) as u16;
        let h = r[3].max(0) as u16;
        if primary {
            self.fill_rect(x + 5, y + 5, w, h, MID);
            self.fill_rect(x, y, w, h, INK);
            self.stroke_rect(x, y, w, h, 3, INK);
            if w > 14 && h > 14 {
                self.stroke_rect(x + 5, y + 5, w - 10, h - 10, 2, PAPER);
            }
        } else {
            self.fill_rect(x + 5, y + 5, w, h, INK);
            self.fill_rect(x, y, w, h, PAPER);
            self.stroke_rect(x, y, w, h, 3, INK);
        }
        let ty = centered_y(y, h, font_size);
        self.text(
            [x + 10, ty, w.saturating_sub(20) as i16, (font_size + 14) as i16],
            label,
            "sans",
            font_size,
            if primary { PAPER } else { INK },
            "center",
        );
        if !action_id.is_empty() {
            self.hit(action_id, x, y, w, h, label);
        }
    }

    pub fn toggle_btn(
        &mut self,
        r: [i16; 4],
        label: &str,
        action_id: &str,
        selected: bool,
        font_size: u8,
    ) {
        let (x, y) = (r[0], r[1]);
        let w = r[2].max(0) as u16;
        let h = r[3].max(0) as u16;
        let text_out = if selected {
            format!("✓ {label}")
        } else {
            label.to_string()
        };
        let ty = centered_y(y, h, font_size);
        if selected {
            self.fill_rect(x, y, w, h, INK);
            self.stroke_rect(x, y, w, h, 3, INK);
            self.text(
                [x + 8, ty, w.saturating_sub(16) as i16, (font_size + 14) as i16],
                text_out,
                "sans",
                font_size,
                PAPER,
                "center",
            );
        } else {
            self.fill_rect(x + 4, y + 4, w, h, INK);
            self.fill_rect(x, y, w, h, PAPER);
            self.stroke_rect(x, y, w, h, 3, INK);
            self.text(
                [x + 8, ty, w.saturating_sub(16) as i16, (font_size + 14) as i16],
                text_out,
                "sans",
                font_size,
                INK,
                "center",
            );
        }
        if !action_id.is_empty() {
            self.hit(action_id, x, y, w, h, label);
        }
    }

    pub fn disabled_strip(&mut self, r: [i16; 4], label: &str, font_size: u8) {
        let (x, y) = (r[0], r[1]);
        let w = r[2].max(0) as u16;
        let h = r[3].max(0) as u16;
        self.fill_rect(x, y, w, h, PARCHMENT);
        self.line(x, y, x + w as i16, y, 1, RULE);
        self.line(x, y + h as i16 - 1, x + w as i16, y + h as i16 - 1, 1, RULE);
        let ty = centered_y(y, h, font_size);
        self.text(
            [x + 12, ty, w.saturating_sub(24) as i16, (font_size + 14) as i16],
            label,
            "mono",
            font_size,
            MUTED,
            "center",
        );
    }

    pub fn prompt_strip(&mut self, r: [i16; 4], text: &str) {
        let (x, y) = (r[0], r[1]);
        let w = r[2].max(0) as u16;
        let h = r[3].max(0) as u16;
        self.fill_rect(x, y, w, h, PAPER);
        self.line(x, y, x + w as i16, y, 1, RULE);
        self.line(x, y + h as i16 - 1, x + w as i16, y + h as i16 - 1, 1, RULE);
        let ty = centered_y(y, h, 23);
        self.text(
            [x + 24, ty, w.saturating_sub(48) as i16, 36],
            text,
            "serif",
            23,
            DARK,
            "center",
        );
    }

    pub fn choice_card(&mut self, spec: ChoiceCardSpec<'_>) {
        if spec.enabled {
            self.fill_rect(spec.x + 5, spec.y + 5, spec.w, spec.h, INK);
            self.fill_rect(spec.x, spec.y, spec.w, spec.h, PAPER);
            self.stroke_rect(spec.x, spec.y, spec.w, spec.h, 3, INK);
        } else {
            self.fill_rect(spec.x, spec.y, spec.w, spec.h, PARCHMENT);
            self.line(
                spec.x,
                spec.y + spec.h as i16 - 1,
                spec.x + spec.w as i16,
                spec.y + spec.h as i16 - 1,
                1,
                RULE,
            );
        }

        let title_gray = if spec.enabled { INK } else { MUTED };
        let desc_gray = if spec.enabled { DARK } else { MUTED };
        let tag_gray = if spec.enabled { MID } else { MUTED };

        if spec.w >= 700 {
            let cta_w = 204u16;
            let cta_h = 52u16;
            let cta_x = spec.x + (spec.w.saturating_sub(cta_w + 18)) as i16;
            let cta_y = spec.y + ((spec.h.saturating_sub(cta_h)) / 2) as i16;
            if spec.enabled {
                self.fill_rect(cta_x, cta_y, cta_w, cta_h, INK);
                self.text(
                    [cta_x + 8, centered_y(cta_y, cta_h, 17), (cta_w - 16) as i16, 28],
                    spec.cta_label,
                    "sans",
                    17,
                    PAPER,
                    "center",
                );
            } else {
                self.text(
                    [cta_x, centered_y(spec.y, spec.h, 15), cta_w as i16, 26],
                    spec.cta_label,
                    "mono",
                    15,
                    MUTED,
                    "right",
                );
            }

            let text_x = spec.x + 20;
            let text_w = (cta_x - text_x - 24).max(120) as u16;
            let est_lines: i16 = if spec.desc.is_empty() {
                0
            } else {
                ((spec.desc.chars().count() as f32 * 17.0 * 0.55) / text_w as f32)
                    .ceil()
                    .clamp(1.0, spec.max_lines.max(1) as f32) as i16
            };
            let tag_block = if spec.tag.is_some() { 22i16 } else { 0i16 };
            let title_block = if est_lines > 0 { 36i16 } else { 30i16 };
            let desc_est = if est_lines > 0 { est_lines * 23 + 4 } else { 0 };
            let block_h = tag_block + title_block + desc_est;
            let mut cur_y = spec.y + ((spec.h as i16 - block_h) / 2).max(12);

            if let Some(tag) = spec.tag {
                self.text([text_x, cur_y, text_w as i16, 20], tag, "mono", 13, tag_gray, "left");
                cur_y += 22;
            }
            self.text([text_x, cur_y, text_w as i16, 30], spec.title, "serif", 23, title_gray, "left");
            cur_y += 36;
            if !spec.desc.is_empty() {
                let desc_box_h = (spec.y + spec.h as i16 - cur_y - 6).max(desc_est);
                self.text_wrap(
                    [text_x, cur_y, text_w as i16, desc_box_h],
                    spec.desc,
                    ("sans", 17, desc_gray, "left"),
                    spec.max_lines,
                );
            }
        } else if spec.h < 136 {
            let cta_w = 132u16;
            let cta_h = 46u16;
            let cta_x = spec.x + (spec.w.saturating_sub(cta_w + 14)) as i16;
            let cta_y = spec.y + ((spec.h.saturating_sub(cta_h)) / 2) as i16;
            if spec.enabled {
                self.fill_rect(cta_x, cta_y, cta_w, cta_h, INK);
                self.text(
                    [cta_x + 6, centered_y(cta_y, cta_h, 17), (cta_w - 12) as i16, 28],
                    spec.cta_label,
                    "sans",
                    17,
                    PAPER,
                    "center",
                );
            } else {
                self.text(
                    [cta_x, centered_y(spec.y, spec.h, 15), cta_w as i16, 26],
                    spec.cta_label,
                    "mono",
                    15,
                    MUTED,
                    "right",
                );
            }

            let text_x = spec.x + 16;
            let text_w = (cta_x - text_x - 16).max(120) as u16;
            if let Some(tag) = spec.tag {
                let tag_w = 108i16;
                let title_w = (text_w as i16 - tag_w - 4).max(120);
                self.text([text_x, spec.y + 18, title_w, 28], spec.title, "serif", 20, title_gray, "left");
                self.text([spec.x + 298, spec.y + 21, tag_w, 24], tag, "mono", 14, tag_gray, "right");
            } else {
                self.text([text_x, spec.y + 18, text_w as i16, 28], spec.title, "serif", 20, title_gray, "left");
            }
            if !spec.desc.is_empty() {
                self.text_wrap(
                    [text_x, spec.y + 50, text_w as i16, 26],
                    spec.desc,
                    ("sans", 15, desc_gray, "left"),
                    1,
                );
            }
        } else {
            let cta_w = 168u16;
            let cta_h = 44u16;
            let cta_x = spec.x + (spec.w.saturating_sub(cta_w + 16)) as i16;
            let cta_y = spec.y + (spec.h.saturating_sub(cta_h + 14)) as i16;
            self.text(
                [spec.x + 18, spec.y + 16, spec.w.saturating_sub(36) as i16, 30],
                spec.title,
                "serif",
                22,
                title_gray,
                "left",
            );
            if !spec.desc.is_empty() {
                let desc_h = (cta_y - 10 - (spec.y + 48) - 4).max(24);
                self.text_wrap(
                    [spec.x + 18, spec.y + 48, spec.w.saturating_sub(36) as i16, desc_h],
                    spec.desc,
                    ("sans", 16, desc_gray, "left"),
                    spec.max_lines,
                );
            }
            self.line(spec.x + 18, cta_y - 10, spec.x + spec.w as i16 - 18, cta_y - 10, 1, RULE);
            if let Some(tag) = spec.tag {
                let tag_w = (cta_x - (spec.x + 18) - 16).max(60);
                self.text(
                    [spec.x + 18, centered_y(cta_y, cta_h, 14), tag_w, 26],
                    tag,
                    "mono",
                    14,
                    if spec.enabled { DARK } else { MUTED },
                    "left",
                );
            }
            if spec.enabled {
                self.fill_rect(cta_x, cta_y, cta_w, cta_h, INK);
                self.text(
                    [cta_x + 6, centered_y(cta_y, cta_h, 17), (cta_w - 12) as i16, 28],
                    spec.cta_label,
                    "sans",
                    17,
                    PAPER,
                    "center",
                );
            } else {
                self.text(
                    [cta_x, centered_y(cta_y, cta_h, 15), cta_w as i16, 26],
                    spec.cta_label,
                    "mono",
                    15,
                    MUTED,
                    "right",
                );
            }
        }

        if spec.enabled && !spec.action_id.is_empty() {
            self.hit(spec.action_id, spec.x, spec.y, spec.w, spec.h, spec.title);
        }
    }

    pub fn draw_heart(&mut self, cx: i16, cy: i16, alive: bool, sick: bool) {
        if !alive {
            self.line(cx - 7, cy - 7, cx + 7, cy + 7, 2, MID);
            self.line(cx + 7, cy - 7, cx - 7, cy + 7, 2, MID);
            return;
        }
        let pts = vec![
            [cx, cy + 9],
            [cx - 9, cy],
            [cx - 9, cy - 5],
            [cx - 4, cy - 8],
            [cx, cy - 4],
            [cx + 4, cy - 8],
            [cx + 9, cy - 5],
            [cx + 9, cy],
        ];
        if sick {
            self.polygon(pts.clone(), PARCHMENT, true, 1);
            self.polygon(pts, INK, false, 2);
        } else {
            self.polygon(pts, INK, true, 1);
        }
    }

    pub fn draw_progress_bar(&mut self, x: i16, y: i16, w: u16, h: u16, num: u32, den: u32) {
        self.fill_rect(x, y, w, h, PARCHMENT);
        self.stroke_rect(x, y, w, h, 2, INK);
        let fill_w = if den == 0 {
            0
        } else {
            ((u64::from(num.min(den)) * u64::from(w.saturating_sub(4))) / u64::from(den)) as u16
        };
        if fill_w > 0 {
            self.fill_rect(x + 2, y + 2, fill_w, h.saturating_sub(4), MID);
        }
    }
}
