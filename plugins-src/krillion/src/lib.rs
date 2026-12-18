mod bank;

use bank::{AnswerEntry, Category, CATEGORIES, DIVE_PACKS};
use serde::{Deserialize, Serialize};

const ROUNDS_PER_DIVE: usize = 7;

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "calico")]
extern "C" {
    fn host_kv_get(key_ptr: i32, key_len: i32) -> i64;
    fn host_kv_set(key_ptr: i32, key_len: i32, val_ptr: i32, val_len: i32) -> i32;
    fn host_now_epoch_ms() -> i64;
    fn host_random_u64() -> u64;
}

#[cfg(not(target_arch = "wasm32"))]
unsafe fn host_kv_get(_key_ptr: i32, _key_len: i32) -> i64 {
    0
}

#[cfg(not(target_arch = "wasm32"))]
unsafe fn host_kv_set(_key_ptr: i32, _key_len: i32, _val_ptr: i32, _val_len: i32) -> i32 {
    0
}

#[cfg(not(target_arch = "wasm32"))]
unsafe fn host_now_epoch_ms() -> i64 {
    0
}

#[cfg(not(target_arch = "wasm32"))]
unsafe fn host_random_u64() -> u64 {
    0
}

fn host_entropy_u64() -> u64 {
    let rand = unsafe { host_random_u64() };
    let now = unsafe { host_now_epoch_ms() } as u64;
    rand ^ now.rotate_left(17)
}

#[no_mangle]
pub extern "C" fn calico_alloc(len: i32) -> i32 {
    if len <= 0 {
        return 0;
    }
    let mut buf = Vec::<u8>::with_capacity(len as usize);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr as usize as i32
}

fn read_packed_string(packed: i64) -> Option<String> {
    if packed == 0 {
        return None;
    }
    let raw = packed as u64;
    let ptr = (raw >> 32) as u32 as usize;
    let len = (raw & 0xFFFF_FFFF) as u32 as usize;
    if ptr == 0 || len == 0 {
        return None;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
    Some(String::from_utf8_lossy(slice).into_owned())
}

fn pack_output(bytes: Vec<u8>) -> i64 {
    let len = bytes.len() as u64;
    let ptr = bytes.as_ptr() as usize as u64;
    std::mem::forget(bytes);
    ((ptr << 32) | (len & 0xFFFF_FFFF)) as i64
}

fn kv_get(key: &str) -> Option<String> {
    read_packed_string(unsafe { host_kv_get(key.as_ptr() as i32, key.len() as i32) })
}

fn kv_set(key: &str, val: &str) {
    unsafe {
        host_kv_set(
            key.as_ptr() as i32,
            key.len() as i32,
            val.as_ptr() as i32,
            val.len() as i32,
        );
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum PluginEvent {
    Init,
    Action { id: String },
    SearchSubmit { query: String },
    PageChange { page: usize },
    CanvasTap { x: u16, y: u16 },
    ConfigChanged,
}

#[derive(Serialize, Default)]
struct SearchBar {
    placeholder: String,
    query: String,
    submit_action: String,
}

#[derive(Serialize)]
struct ListItem {
    id: String,
    title: String,
    subtitle: String,
    badge: Option<String>,
    action_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    primary_label: Option<String>,
    secondary_action_id: Option<String>,
    secondary_label: Option<String>,
}

#[derive(Serialize)]
struct ActionBtn {
    id: String,
    label: String,
    primary: bool,
}

#[allow(dead_code)]
#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum CanvasCmd {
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
struct Canvas {
    width: u16,
    height: u16,
    background: u8,
    commands: Vec<CanvasCmd>,
}

#[derive(Serialize, Default)]
struct ScreenView {
    title: String,
    subtitle: Option<String>,
    search_bar: Option<SearchBar>,
    status_banner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    canvas: Option<Canvas>,
    items: Vec<ListItem>,
    actions: Vec<ActionBtn>,
    page: usize,
    total_pages: usize,
}

#[derive(Serialize, Deserialize, Clone)]
struct RoundRecord {
    category_idx: usize,
    answer: Option<String>,
    depth: u16,
    rarest_example: String,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Default)]
enum ViewMode {
    #[default]
    Play,
    Menu,
}

#[derive(Serialize, Deserialize)]
struct SavedState {
    mode: ViewMode,
    dive_name: String,
    pack_index: Option<usize>,
    rng_seed: u64,
    category_indices: Vec<usize>,
    round: usize,
    records: Vec<RoundRecord>,
    last_banner: Option<String>,
    page: usize,
    best_depth: u32,
    dives_completed: u32,
    krillion_hits: u32,
    #[serde(default)]
    previous_depth: u32,
    #[serde(default)]
    last_delta: u32,
    #[serde(default)]
    last_answer: Option<String>,
    #[serde(default)]
    canvas_tick: u32,
}

impl Default for SavedState {
    fn default() -> Self {
        let mut st = Self {
            mode: ViewMode::Play,
            dive_name: String::new(),
            pack_index: Some(0),
            rng_seed: 0x4B52_494C_4C49_4F4E,
            category_indices: Vec::new(),
            round: 0,
            records: Vec::new(),
            last_banner: Some(
                "Reverse trivia: type the RAREST valid answer for each prompt (up to 1,000m each)."
                    .into(),
            ),
            page: 0,
            best_depth: 0,
            dives_completed: 0,
            krillion_hits: 0,
            previous_depth: 0,
            last_delta: 0,
            last_answer: None,
            canvas_tick: 0,
        };
        st.start_pack(0);
        st
    }
}

impl SavedState {
    fn next_rand(&mut self) -> u64 {
        self.rng_seed = self.rng_seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.rng_seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn start_pack(&mut self, pack_idx: usize) {
        let idx = pack_idx % DIVE_PACKS.len();
        let (name, _desc, cats) = DIVE_PACKS[idx];
        self.mode = ViewMode::Play;
        self.dive_name = format!("Dive #{}: {name}", idx + 1);
        self.pack_index = Some(idx);
        self.category_indices = cats.iter().map(|&c| c % CATEGORIES.len()).collect();
        self.round = 0;
        self.records.clear();
        self.page = 0;
        self.previous_depth = 0;
        self.last_delta = 0;
        self.last_answer = None;
        self.canvas_tick = self.canvas_tick.wrapping_add(1);
        self.last_banner = Some(format!(
            "Started {name} · Tap the box above to type your rarest answer."
        ));
    }

    fn start_random_dive(&mut self) {
        let entropy = host_entropy_u64();
        if entropy != 0 {
            self.rng_seed ^= entropy;
        }
        let mut pool: Vec<usize> = (0..CATEGORIES.len()).collect();
        for i in (1..pool.len()).rev() {
            let j = (self.next_rand() as usize) % (i + 1);
            pool.swap(i, j);
        }
        pool.truncate(ROUNDS_PER_DIVE);
        self.mode = ViewMode::Play;
        self.dive_name = "Random Ocean Dive".into();
        self.pack_index = None;
        self.category_indices = pool;
        self.round = 0;
        self.records.clear();
        self.page = 0;
        self.previous_depth = 0;
        self.last_delta = 0;
        self.last_answer = None;
        self.canvas_tick = self.canvas_tick.wrapping_add(1);
        self.last_banner = Some(
            "Shuffled 7 fresh prompts · Aim for obscure answers to reach 7,000m!".into(),
        );
    }

    fn total_depth(&self) -> u32 {
        self.records.iter().map(|r| u32::from(r.depth)).sum()
    }

    fn current_category(&self) -> Option<(usize, &'static Category)> {
        let idx = *self.category_indices.get(self.round)?;
        CATEGORIES.get(idx).map(|cat| (idx, cat))
    }

    fn finish_if_complete(&mut self) {
        if self.round >= self.category_indices.len() {
            let total = self.total_depth();
            self.dives_completed = self.dives_completed.saturating_add(1);
            if total > self.best_depth {
                self.best_depth = total;
            }
            self.page = 0;
        }
    }
}

fn normalize(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        let mapped = match ch {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Õ' => 'o',
            'ú' | 'ù' | 'û' | 'ü' | 'Ú' | 'Ù' | 'Û' | 'Ü' => 'u',
            'ñ' | 'Ñ' => 'n',
            'ç' | 'Ç' => 'c',
            '#' => '#',
            '+' => '+',
            c if c.is_ascii_alphanumeric() => c.to_ascii_lowercase(),
            _ => continue,
        };
        out.push(mapped);
    }
    if let Some(rest) = out.strip_prefix("the") {
        if rest.len() >= 3 {
            return rest.to_string();
        }
    }
    out
}

fn lookup_answer(cat: &Category, guess: &str) -> Option<&'static AnswerEntry> {
    let target = normalize(guess);
    if target.is_empty() {
        return None;
    }
    cat.answers.iter().find(|entry| {
        normalize(entry.display) == target
            || entry.aliases.iter().any(|al| normalize(al) == target)
    })
}

fn rarest_answer_label(cat: &Category) -> String {
    cat.answers
        .iter()
        .max_by_key(|e| e.depth)
        .map(|e| format!("{} ({}m)", e.display, e.depth))
        .unwrap_or_default()
}

fn depth_zone(depth: u16) -> &'static str {
    match depth {
        0 => "Missed · Surface",
        1..=249 => "Sunlight Zone · Plankton",
        250..=449 => "Twilight Zone · Lanternfish",
        450..=649 => "Bathyal Zone · Nautilus",
        650..=849 => "Abyssal Zone · Giant Squid",
        850..=949 => "Hadal Trench · Anglerfish",
        _ => "ONE IN A KRILLION!",
    }
}

fn total_ocean_zone(total: u32) -> &'static str {
    match total {
        0..=999 => "SUNLIGHT ZONE",
        1000..=2499 => "TWILIGHT ZONE",
        2500..=4499 => "BATHYAL ZONE",
        4500..=5999 => "ABYSSAL ZONE",
        _ => "HADAL TRENCH",
    }
}

fn dive_rank(total: u32) -> &'static str {
    match total {
        0..=1499 => "Tidepool Diver",
        1500..=2999 => "Coral Explorer",
        3000..=4499 => "Bathyal Voyager",
        4500..=5799 => "Abyssal Navigator",
        5800..=6499 => "Mariana Legend",
        _ => "KRILLION MASTER",
    }
}

fn load_state() -> SavedState {
    kv_get("krillion_state_v1")
        .and_then(|raw| serde_json::from_str::<SavedState>(&raw).ok())
        .filter(|st| st.category_indices.len() == ROUNDS_PER_DIVE)
        .unwrap_or_default()
}

fn save_state(st: &SavedState) {
    if let Ok(json) = serde_json::to_string(st) {
        kv_set("krillion_state_v1", &json);
    }
}

fn process_event(st: &mut SavedState, event: PluginEvent) {
    match event {
        PluginEvent::Init | PluginEvent::ConfigChanged => {}
        PluginEvent::PageChange { page } => {
            st.page = page;
        }
        PluginEvent::CanvasTap { x, y } => {
            st.canvas_tick = st.canvas_tick.wrapping_add(1);
            if st.mode == ViewMode::Play {
                let total = st.total_depth();
                if let Some((_, cat)) = st.current_category() {
                    st.last_banner = Some(format!(
                        "Sonar ping ({x},{y}) · {total}m ({}) · {} valid answers for this prompt.",
                        total_ocean_zone(total),
                        cat.answers.len()
                    ));
                } else {
                    st.last_banner = Some(format!(
                        "Final depth {total}m / 7,000m · Rank: {} · Tap Next Dive or Random Dive.",
                        dive_rank(total)
                    ));
                }
            }
        }
        PluginEvent::SearchSubmit { query } => {
            if st.mode != ViewMode::Play {
                return;
            }
            let Some((cat_idx, cat)) = st.current_category() else {
                return;
            };
            let trimmed = query.trim();
            if trimmed.is_empty() {
                st.last_banner = Some("Type an answer or tap Skip Round.".into());
                return;
            }
            if let Some(hit) = lookup_answer(cat, trimmed) {
                let prev_total = st.total_depth();
                let rarest = rarest_answer_label(cat);
                if hit.depth >= 950 {
                    st.krillion_hits = st.krillion_hits.saturating_add(1);
                }
                let zone = depth_zone(hit.depth);
                st.previous_depth = prev_total;
                st.last_delta = u32::from(hit.depth);
                st.last_answer = Some(hit.display.to_string());
                st.canvas_tick = st.canvas_tick.wrapping_add(1);
                st.records.push(RoundRecord {
                    category_idx: cat_idx,
                    answer: Some(hit.display.to_string()),
                    depth: hit.depth,
                    rarest_example: rarest.clone(),
                });
                st.round += 1;
                st.finish_if_complete();
                if st.round >= ROUNDS_PER_DIVE {
                    let total = st.total_depth();
                    st.last_banner = Some(format!(
                        "Dive complete! {total}m / 7,000m · Rank: {}",
                        dive_rank(total)
                    ));
                } else {
                    st.last_banner = Some(format!(
                        "{} · {}m · {zone} (Deepest: {rarest})",
                        hit.display, hit.depth
                    ));
                }
            } else {
                st.last_banner = Some(format!(
                    "'{trimmed}' not recognized for this prompt. Try another or tap Skip."
                ));
            }
        }
        PluginEvent::Action { id } => {
            if id == "skip" {
                if let Some((cat_idx, cat)) = st.current_category() {
                    let prev_total = st.total_depth();
                    let rarest = rarest_answer_label(cat);
                    st.previous_depth = prev_total;
                    st.last_delta = 0;
                    st.last_answer = None;
                    st.canvas_tick = st.canvas_tick.wrapping_add(1);
                    st.records.push(RoundRecord {
                        category_idx: cat_idx,
                        answer: None,
                        depth: 0,
                        rarest_example: rarest.clone(),
                    });
                    st.round += 1;
                    st.finish_if_complete();
                    st.last_banner = Some(format!("Skipped (0m) · Deepest answer: {rarest}"));
                }
            } else if id == "random_dive" {
                st.start_random_dive();
            } else if id == "next_pack" {
                let next = st.pack_index.map_or(0, |i| (i + 1) % DIVE_PACKS.len());
                st.start_pack(next);
            } else if id == "menu" {
                st.mode = ViewMode::Menu;
                st.page = 0;
            } else if id == "resume" {
                st.mode = ViewMode::Play;
                st.page = 0;
            } else if let Some(pack_str) = id.strip_prefix("pack:") {
                if let Ok(idx) = pack_str.parse::<usize>() {
                    st.start_pack(idx);
                }
            }
        }
    }
}

fn wave_offset(x: i16, phase: i32, amp: i16) -> i16 {
    const SIN16: [i16; 16] = [0, 38, 71, 92, 100, 92, 71, 38, 0, -38, -71, -92, -100, -92, -71, -38];
    let idx = (((x as i32) / 14 + phase).rem_euclid(16)) as usize;
    (SIN16[idx] * amp) / 100
}

fn build_ocean_canvas(st: &SavedState) -> Canvas {
    let total = st.total_depth().min(7_000);
    let is_dark = total >= 4_500;
    let phase = ((total / 120) as i32) + (st.canvas_tick as i32) * 3;
    let mut cmds: Vec<CanvasCmd> = Vec::with_capacity(96);

    // 1. Ocean depth Bayer dither gradient & surface wave polygons
    let (gray_top, gray_bottom, has_sky) = match total {
        0..=1_199 => (238u8, 136u8, true),
        1_200..=2_499 => (204, 102, false),
        2_500..=4_499 => (153, 51, false),
        4_500..=5_999 => (102, 34, false),
        _ => (68, 17, false),
    };

    if has_sky {
        cmds.push(CanvasCmd::DitherRect {
            x: 0,
            y: 30,
            w: 600,
            h: 194,
            gray_top,
            gray_bottom,
        });

        // Subtle sunlit horizon streaks in sky
        cmds.push(CanvasCmd::Line {
            x0: 248,
            y0: 14,
            x1: 318,
            y1: 14,
            thickness: 1,
            gray: 204,
        });
        cmds.push(CanvasCmd::Line {
            x0: 382,
            y0: 20,
            x1: 472,
            y1: 20,
            thickness: 1,
            gray: 187,
        });

        // Back ocean swell wave line
        let mut back_wave: Vec<[i16; 2]> = Vec::with_capacity(21);
        for step in 0..=20 {
            let x = step * 30;
            let y = 37 + wave_offset(x, phase + 5, 4);
            back_wave.push([x, y]);
        }
        cmds.push(CanvasCmd::Polygon {
            points: back_wave,
            gray: 119,
            fill: false,
            thickness: 1,
        });

        // White sky cutout polygon following the main surface wave contour
        let mut sky_mask: Vec<[i16; 2]> = Vec::with_capacity(23);
        sky_mask.push([0, 0]);
        sky_mask.push([600, 0]);
        let mut front_wave: Vec<[i16; 2]> = Vec::with_capacity(21);
        for step in (0..=20).rev() {
            let x = step * 30;
            let y = 41 + wave_offset(x, phase, 5);
            sky_mask.push([x, y]);
            front_wave.push([x, y]);
        }
        front_wave.reverse();
        cmds.push(CanvasCmd::Polygon {
            points: sky_mask,
            gray: 255,
            fill: true,
            thickness: 1,
        });

        // Crisp woodcut surface wave crest & white foam highlight
        cmds.push(CanvasCmd::Polygon {
            points: front_wave.clone(),
            gray: 0,
            fill: false,
            thickness: 2,
        });
        let foam_wave: Vec<[i16; 2]> = front_wave.into_iter().map(|[x, y]| [x, y + 4]).collect();
        cmds.push(CanvasCmd::Polygon {
            points: foam_wave,
            gray: 255,
            fill: false,
            thickness: 1,
        });

        // Sunbeams piercing into the sunlight zone
        for &(x0, x1) in &[(268, 238), (336, 304), (424, 386), (476, 444)] {
            cmds.push(CanvasCmd::Line {
                x0,
                y0: 46,
                x1,
                y1: 156,
                thickness: 2,
                gray: 255,
            });
        }
    } else {
        cmds.push(CanvasCmd::DitherRect {
            x: 0,
            y: 0,
            w: 600,
            h: 224,
            gray_top,
            gray_bottom,
        });

        // Overhead surface-swell / thermocline wave polygon
        let mut swell_fill: Vec<[i16; 2]> = Vec::with_capacity(23);
        swell_fill.push([0, 0]);
        swell_fill.push([600, 0]);
        let mut swell_line: Vec<[i16; 2]> = Vec::with_capacity(21);
        for step in (0..=20).rev() {
            let x = step * 30;
            let y = 16 + wave_offset(x, phase, 4);
            swell_fill.push([x, y]);
            swell_line.push([x, y]);
        }
        swell_line.reverse();
        cmds.push(CanvasCmd::Polygon {
            points: swell_fill,
            gray: if is_dark { 85 } else { 221 },
            fill: true,
            thickness: 1,
        });
        cmds.push(CanvasCmd::Polygon {
            points: swell_line,
            gray: if is_dark { 170 } else { 68 },
            fill: false,
            thickness: 1,
        });

        // Horizontal deep-current ribbons
        let ribbon_gray = if is_dark { 102 } else { 187 };
        for &(x0, y, x1) in &[(236, 56, 312), (414, 72, 492), (244, 176, 326)] {
            cmds.push(CanvasCmd::Line {
                x0,
                y0: y,
                x1,
                y1: y,
                thickness: 1,
                gray: ribbon_gray,
            });
        }
    }

    // 2. Depth-zone atmospheric fauna / trench terrain
    if total < 2_500 {
        // Small darting fish school silhouettes
        let fish_gray = if total < 1_200 { 51 } else { 34 };
        for &(fx, fy) in &[(266, 138), (284, 150), (456, 98), (474, 110)] {
            cmds.push(CanvasCmd::Polygon {
                points: vec![
                    [fx + 10, fy],
                    [fx, fy - 4],
                    [fx - 8, fy],
                    [fx - 14, fy - 4],
                    [fx - 14, fy + 4],
                    [fx - 8, fy],
                    [fx, fy + 4],
                ],
                gray: fish_gray,
                fill: true,
                thickness: 1,
            });
        }
    } else if total < 4_500 {
        // Bathyal manta silhouette gliding in background
        cmds.push(CanvasCmd::Polygon {
            points: vec![
                [462, 54],
                [494, 68],
                [464, 76],
                [456, 96],
                [452, 76],
                [424, 66],
            ],
            gray: 34,
            fill: true,
            thickness: 1,
        });
    } else if total < 6_000 {
        // Abyssal seafloor crags + anglerfish lure
        cmds.push(CanvasCmd::Polygon {
            points: vec![
                [216, 224],
                [240, 198],
                [282, 206],
                [328, 196],
                [382, 212],
                [444, 192],
                [512, 202],
                [512, 224],
            ],
            gray: 0,
            fill: true,
            thickness: 1,
        });
        cmds.push(CanvasCmd::Polygon {
            points: vec![
                [466, 152],
                [486, 146],
                [494, 160],
                [484, 172],
                [464, 168],
                [454, 176],
                [456, 156],
            ],
            gray: 221,
            fill: false,
            thickness: 1,
        });
        cmds.push(CanvasCmd::Line {
            x0: 466,
            y0: 152,
            x1: 448,
            y1: 142,
            thickness: 1,
            gray: 238,
        });
        cmds.push(CanvasCmd::Circle {
            cx: 446,
            cy: 142,
            r: 3,
            gray: 255,
            fill: true,
            thickness: 1,
        });
    } else {
        // Hadal trench canyon walls + rising hydrothermal vent bubbles
        cmds.push(CanvasCmd::Polygon {
            points: vec![
                [214, 224],
                [214, 88],
                [246, 118],
                [264, 162],
                [284, 224],
            ],
            gray: 0,
            fill: true,
            thickness: 1,
        });
        cmds.push(CanvasCmd::Polygon {
            points: vec![
                [514, 224],
                [514, 76],
                [482, 116],
                [466, 168],
                [442, 224],
            ],
            gray: 0,
            fill: true,
            thickness: 1,
        });
        for &(vx, vy, vr) in &[(294, 208, 4), (300, 194, 3), (434, 206, 5), (428, 190, 3)] {
            cmds.push(CanvasCmd::Circle {
                cx: vx,
                cy: vy,
                r: vr,
                gray: 221,
                fill: false,
                thickness: 1,
            });
        }
    }

    // 3. Silhouette diver polygon + sonar rings & bubble circles
    let sway = [-8i16, 0, 8, 0][(st.canvas_tick as usize) & 3];
    let diver_x: i16 = 360 + sway;
    let diver_y: i16 = 88 + ((total * 74) / 7_000) as i16;
    let (diver_fill, diver_accent, sonar_gray, bubble_fill, bubble_stroke) = if is_dark {
        (255u8, 17u8, 221u8, 238u8, 255u8)
    } else {
        (0, 255, 34, 255, 17)
    };

    // Concentric sonar pulse circles radiating from diver lamp
    let pulse = ((st.canvas_tick % 3) * 4) as u16;
    let sonar_cx = diver_x + 26;
    let sonar_cy = diver_y + 18;
    for &(base_r, gray_shift) in &[(12u16, 0u8), (24, 34), (38, 68)] {
        let ring_gray = if is_dark {
            sonar_gray.saturating_sub(gray_shift)
        } else {
            sonar_gray.saturating_add(gray_shift)
        };
        cmds.push(CanvasCmd::Circle {
            cx: sonar_cx,
            cy: sonar_cy,
            r: base_r + pulse,
            gray: ring_gray,
            fill: false,
            thickness: 1,
        });
    }

    // Scuba tank along diver's back
    cmds.push(CanvasCmd::Polygon {
        points: vec![
            [diver_x - 6, diver_y - 11],
            [diver_x + 11, diver_y - 2],
            [diver_x + 8, diver_y + 3],
            [diver_x - 9, diver_y - 6],
        ],
        gray: diver_fill,
        fill: true,
        thickness: 1,
    });
    // Crisp diver silhouette (torso, outstretched arm, legs & flippers)
    cmds.push(CanvasCmd::Polygon {
        points: vec![
            [diver_x + 12, diver_y + 4],
            [diver_x + 28, diver_y + 17],
            [diver_x + 24, diver_y + 21],
            [diver_x + 7, diver_y + 13],
            [diver_x - 8, diver_y + 6],
            [diver_x - 24, diver_y + 4],
            [diver_x - 39, diver_y - 1],
            [diver_x - 36, diver_y - 7],
            [diver_x - 22, diver_y - 2],
            [diver_x - 13, diver_y - 1],
            [diver_x - 26, diver_y - 13],
            [diver_x - 38, diver_y - 21],
            [diver_x - 32, diver_y - 26],
            [diver_x - 21, diver_y - 16],
            [diver_x - 5, diver_y - 3],
        ],
        gray: diver_fill,
        fill: true,
        thickness: 1,
    });
    // Diver helmet & glowing mask visor
    cmds.push(CanvasCmd::Circle {
        cx: diver_x + 17,
        cy: diver_y + 9,
        r: 7,
        gray: diver_fill,
        fill: true,
        thickness: 1,
    });
    cmds.push(CanvasCmd::Circle {
        cx: diver_x + 20,
        cy: diver_y + 9,
        r: 3,
        gray: diver_accent,
        fill: true,
        thickness: 1,
    });

    // Rising bubbles from diver regulator (kept safely below surface waves)
    let bubble_min_y: i16 = if has_sky { 50 } else { 22 };
    for &(dx, dy, r) in &[
        (22i16, -2i16, 2u16),
        (16, -12, 3),
        (24, -23, 4),
        (14, -35, 3),
        (22, -48, 5),
        (18, -62, 3),
    ] {
        let by = diver_y + dy;
        if by >= bubble_min_y {
            cmds.push(CanvasCmd::Circle {
                cx: diver_x + dx,
                cy: by,
                r,
                gray: bubble_fill,
                fill: true,
                thickness: 1,
            });
            cmds.push(CanvasCmd::Circle {
                cx: diver_x + dx,
                cy: by,
                r,
                gray: bubble_stroke,
                fill: false,
                thickness: 1,
            });
        }
    }

    // 4. Right-hand depth sounding ruler (x: 510..588, y: 14..210)
    let (card_bg, card_fg, card_sub, card_border, card_rule, shadow_gray) = if is_dark {
        (17u8, 255u8, 204u8, 255u8, 102u8, 0u8)
    } else {
        (255, 0, 68, 0, 187, 85)
    };
    let cur_ruler_y: i16 = 28 + ((total * 168) / 7_000) as i16;

    // Horizontal sighting hairline pointing to current depth on ruler
    cmds.push(CanvasCmd::Line {
        x0: 462,
        y0: cur_ruler_y,
        x1: 508,
        y1: cur_ruler_y,
        thickness: 1,
        gray: if is_dark { 204 } else { 68 },
    });

    cmds.push(CanvasCmd::FillRect {
        x: 510,
        y: 14,
        w: 78,
        h: 196,
        gray: card_bg,
    });
    cmds.push(CanvasCmd::StrokeRect {
        x: 510,
        y: 14,
        w: 78,
        h: 196,
        thickness: 1,
        gray: card_border,
    });
    cmds.push(CanvasCmd::Line {
        x0: 524,
        y0: 24,
        x1: 524,
        y1: 200,
        thickness: 2,
        gray: card_fg,
    });

    // Previous-depth descent bar on ruler
    if st.last_delta > 0 && st.previous_depth < total {
        let prev_y: i16 = 28 + ((st.previous_depth.min(7_000) * 168) / 7_000) as i16;
        cmds.push(CanvasCmd::Line {
            x0: 524,
            y0: prev_y,
            x1: 524,
            y1: cur_ruler_y,
            thickness: 4,
            gray: card_fg,
        });
    }

    // Major ruler ticks & labels (exact linear scale 0m..7000m)
    for &(depth_m, label) in &[
        (0u32, "0m"),
        (1_000, "1k"),
        (3_000, "3k"),
        (5_000, "5k"),
        (7_000, "7k"),
    ] {
        let ty = 28 + ((depth_m * 168) / 7_000) as i16;
        cmds.push(CanvasCmd::Line {
            x0: 518,
            y0: ty,
            x1: 530,
            y1: ty,
            thickness: 2,
            gray: card_fg,
        });
        cmds.push(CanvasCmd::Text {
            x: 534,
            y: ty - 9,
            w: 50,
            h: 18,
            text: label.into(),
            font: "mono".into(),
            size: 11,
            gray: card_fg,
            align: "left".into(),
        });
    }
    // Minor intermediate ticks at 2k, 4k, 6k
    for &depth_m in &[2_000u32, 4_000, 6_000] {
        let ty = 28 + ((depth_m * 168) / 7_000) as i16;
        cmds.push(CanvasCmd::Line {
            x0: 520,
            y0: ty,
            x1: 528,
            y1: ty,
            thickness: 1,
            gray: card_sub,
        });
    }

    // Sliding depth pointer triangle
    cmds.push(CanvasCmd::Polygon {
        points: vec![
            [512, cur_ruler_y - 5],
            [523, cur_ruler_y],
            [512, cur_ruler_y + 5],
        ],
        gray: card_fg,
        fill: true,
        thickness: 1,
    });

    // 5. Left-hand framed depth HUD card (x: 14..222, y: 16..208)
    cmds.push(CanvasCmd::FillRect {
        x: 18,
        y: 20,
        w: 208,
        h: 192,
        gray: shadow_gray,
    });
    cmds.push(CanvasCmd::FillRect {
        x: 14,
        y: 16,
        w: 208,
        h: 192,
        gray: card_bg,
    });
    cmds.push(CanvasCmd::StrokeRect {
        x: 14,
        y: 16,
        w: 208,
        h: 192,
        thickness: 2,
        gray: card_border,
    });
    cmds.push(CanvasCmd::StrokeRect {
        x: 18,
        y: 20,
        w: 200,
        h: 184,
        thickness: 1,
        gray: card_sub,
    });

    // Zone header
    cmds.push(CanvasCmd::Text {
        x: 26,
        y: 26,
        w: 184,
        h: 20,
        text: total_ocean_zone(total).into(),
        font: "mono".into(),
        size: 12,
        gray: card_sub,
        align: "left".into(),
    });
    cmds.push(CanvasCmd::Line {
        x0: 24,
        y0: 48,
        x1: 212,
        y1: 48,
        thickness: 1,
        gray: card_rule,
    });

    // Big depth odometer readout
    cmds.push(CanvasCmd::Text {
        x: 24,
        y: 52,
        w: 188,
        h: 44,
        text: format!("{total} m"),
        font: "serif".into(),
        size: 32,
        gray: card_fg,
        align: "left".into(),
    });

    // Round & target status
    let round_text = if st.round >= ROUNDS_PER_DIVE {
        format!("DONE · {}", dive_rank(total).to_uppercase())
    } else {
        format!("TARGET 7,000m · R{}/{}", st.round + 1, ROUNDS_PER_DIVE)
    };
    cmds.push(CanvasCmd::Text {
        x: 26,
        y: 96,
        w: 184,
        h: 20,
        text: round_text,
        font: "mono".into(),
        size: 11,
        gray: card_sub,
        align: "left".into(),
    });

    // Depth progress bar
    cmds.push(CanvasCmd::StrokeRect {
        x: 26,
        y: 120,
        w: 184,
        h: 10,
        thickness: 1,
        gray: card_border,
    });
    let bar_fill_w = ((total * 180) / 7_000) as u16;
    if bar_fill_w > 0 {
        cmds.push(CanvasCmd::FillRect {
            x: 28,
            y: 122,
            w: bar_fill_w,
            h: 6,
            gray: card_fg,
        });
    }
    cmds.push(CanvasCmd::Line {
        x0: 24,
        y0: 138,
        x1: 212,
        y1: 138,
        thickness: 1,
        gray: card_rule,
    });

    // Last answer & delta or active dive name
    let detail_line = match &st.last_answer {
        Some(ans) if st.last_delta > 0 => format!("{ans} (+{}m)", st.last_delta),
        _ => st.dive_name.clone(),
    };
    cmds.push(CanvasCmd::Text {
        x: 26,
        y: 144,
        w: 184,
        h: 24,
        text: detail_line,
        font: "sans".into(),
        size: 14,
        gray: card_fg,
        align: "left".into(),
    });

    // Personal best & Krillion hit count
    cmds.push(CanvasCmd::Text {
        x: 26,
        y: 172,
        w: 184,
        h: 22,
        text: format!("BEST {}m · {} KRILLION", st.best_depth, st.krillion_hits),
        font: "mono".into(),
        size: 11,
        gray: card_sub,
        align: "left".into(),
    });

    Canvas {
        width: 600,
        height: 224,
        background: 255,
        commands: cmds,
    }
}

fn render_view(st: &SavedState) -> ScreenView {
    let total = st.total_depth();
    match st.mode {
        ViewMode::Menu => {
            const PER_PAGE: usize = 4;
            let total_pages = DIVE_PACKS.len().div_ceil(PER_PAGE).max(1);
            let page = st.page.min(total_pages - 1);
            let items: Vec<ListItem> = DIVE_PACKS
                .iter()
                .enumerate()
                .skip(page * PER_PAGE)
                .take(PER_PAGE)
                .map(|(idx, (name, desc, _))| ListItem {
                    id: format!("pack-{idx}"),
                    title: format!("Dive #{}: {name}", idx + 1),
                    subtitle: (*desc).to_string(),
                    badge: Some(if st.pack_index == Some(idx) {
                        "ACTIVE DIVE · 7 PROMPTS".into()
                    } else {
                        "7 PROMPTS · MAX 7,000m".into()
                    }),
                    action_id: format!("pack:{idx}"),
                    primary_label: Some("Dive →".into()),
                    secondary_action_id: None,
                    secondary_label: None,
                })
                .collect();
            ScreenView {
                title: "Krillion · Dive Packs".into(),
                subtitle: Some(format!(
                    "Best {}m · {} dives · {} Krillion hits",
                    st.best_depth, st.dives_completed, st.krillion_hits
                )),
                search_bar: None,
                status_banner: Some(format!(
                    "{} trivia categories · {} ranked answers offline",
                    CATEGORIES.len(),
                    CATEGORIES.iter().map(|c| c.answers.len()).sum::<usize>()
                )),
                canvas: None,
                items,
                actions: vec![
                    ActionBtn {
                        id: "resume".into(),
                        label: "← Resume Dive".into(),
                        primary: false,
                    },
                    ActionBtn {
                        id: "random_dive".into(),
                        label: "Random 7-Dive".into(),
                        primary: true,
                    },
                ],
                page,
                total_pages,
            }
        }
        ViewMode::Play => {
            if let Some((_, cat)) = st.current_category() {
                let mut items = Vec::with_capacity(4);
                items.push(ListItem {
                    id: format!("prompt-{}-{}", st.round, cat.id),
                    title: format!("Round {}/{}: {}", st.round + 1, ROUNDS_PER_DIVE, cat.prompt),
                    subtitle: format!("{} ({} accepted answers)", cat.hint, cat.answers.len()),
                    badge: Some(format!("{} · TYPE RAREST ANSWER ABOVE", st.dive_name)),
                    action_id: String::new(),
                    primary_label: None,
                    secondary_action_id: None,
                    secondary_label: None,
                });
                for (rev_i, rec) in st.records.iter().enumerate().rev().take(2) {
                    let round_num = rev_i + 1;
                    let prompt_title = CATEGORIES
                        .get(rec.category_idx)
                        .map(|c| c.prompt)
                        .unwrap_or("Prompt");
                    let answer_text = rec.answer.as_deref().unwrap_or("Skipped");
                    items.push(ListItem {
                        id: format!("log-{round_num}"),
                        title: format!("R{round_num}: {answer_text} · {}m", rec.depth),
                        subtitle: format!("{prompt_title} · Deepest: {}", rec.rarest_example),
                        badge: Some(depth_zone(rec.depth).into()),
                        action_id: String::new(),
                        primary_label: None,
                        secondary_action_id: None,
                        secondary_label: None,
                    });
                }
                ScreenView {
                    title: "Krillion".into(),
                    subtitle: Some(format!(
                        "R{}/{} · {total}m · Best {}m",
                        st.round + 1,
                        ROUNDS_PER_DIVE,
                        st.best_depth
                    )),
                    search_bar: Some(SearchBar {
                        placeholder: "Tap here to type a rare valid answer...".into(),
                        query: String::new(),
                        submit_action: "guess".into(),
                    }),
                    status_banner: st.last_banner.clone(),
                    canvas: Some(build_ocean_canvas(st)),
                    items,
                    actions: vec![
                        ActionBtn {
                            id: "skip".into(),
                            label: "Skip (0m)".into(),
                            primary: false,
                        },
                        ActionBtn {
                            id: "menu".into(),
                            label: "Dive Packs".into(),
                            primary: false,
                        },
                        ActionBtn {
                            id: "random_dive".into(),
                            label: "Random Dive".into(),
                            primary: true,
                        },
                    ],
                    page: 0,
                    total_pages: 1,
                }
            } else {
                const PER_PAGE: usize = 3;
                let total_pages = st.records.len().div_ceil(PER_PAGE).max(1);
                let page = st.page.min(total_pages - 1);
                let items: Vec<ListItem> = st
                    .records
                    .iter()
                    .enumerate()
                    .skip(page * PER_PAGE)
                    .take(PER_PAGE)
                    .map(|(i, rec)| {
                        let prompt = CATEGORIES
                            .get(rec.category_idx)
                            .map(|c| c.prompt)
                            .unwrap_or("Prompt");
                        let ans = rec.answer.as_deref().unwrap_or("Skipped");
                        ListItem {
                            id: format!("sum-{i}"),
                            title: format!("Round {}: {ans} ({}m)", i + 1, rec.depth),
                            subtitle: format!("{prompt} · Deepest: {}", rec.rarest_example),
                            badge: Some(depth_zone(rec.depth).into()),
                            action_id: String::new(),
                            primary_label: None,
                            secondary_action_id: None,
                            secondary_label: None,
                        }
                    })
                    .collect();
                ScreenView {
                    title: format!("Krillion · {total}m / 7,000m"),
                    subtitle: Some(format!(
                        "{} · Best {}m · {} dives",
                        dive_rank(total),
                        st.best_depth,
                        st.dives_completed
                    )),
                    search_bar: None,
                    status_banner: st.last_banner.clone(),
                    canvas: Some(build_ocean_canvas(st)),
                    items,
                    actions: vec![
                        ActionBtn {
                            id: "menu".into(),
                            label: "Dive Packs".into(),
                            primary: false,
                        },
                        ActionBtn {
                            id: "random_dive".into(),
                            label: "Random Dive".into(),
                            primary: false,
                        },
                        ActionBtn {
                            id: "next_pack".into(),
                            label: "Next Dive →".into(),
                            primary: true,
                        },
                    ],
                    page,
                    total_pages,
                }
            }
        }
    }
}

#[no_mangle]
pub extern "C" fn calico_handle_event(ptr: i32, len: i32) -> i64 {
    let input = if ptr != 0 && len > 0 {
        unsafe { std::slice::from_raw_parts(ptr as *const u8, len as usize) }
    } else {
        &[]
    };
    let event: PluginEvent = serde_json::from_slice(input).unwrap_or(PluginEvent::Init);
    let mut st = load_state();
    process_event(&mut st, event);
    save_state(&st);
    let view = render_view(&st);
    let out = serde_json::to_vec(&view).unwrap_or_default();
    pack_output(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bank_integrity_and_scoring() {
        assert!(CATEGORIES.len() >= 25);
        let total_answers: usize = CATEGORIES.iter().map(|c| c.answers.len()).sum();
        assert!(total_answers >= 1000, "got {total_answers}");
        for cat in CATEGORIES {
            assert!(!cat.answers.is_empty());
            assert!(
                cat.answers.iter().any(|e| e.depth >= 950),
                "category {} must have a Krillion-tier answer",
                cat.id
            );
        }
        let mut st = SavedState::default();
        process_event(
            &mut st,
            PluginEvent::SearchSubmit {
                query: "Suriname".into(),
            },
        );
        assert_eq!(st.round, 1);
        assert_eq!(st.total_depth(), 1000);
        assert_eq!(st.krillion_hits, 1);

        process_event(
            &mut st,
            PluginEvent::SearchSubmit {
                query: "not a real element".into(),
            },
        );
        assert_eq!(st.round, 1);

        process_event(
            &mut st,
            PluginEvent::SearchSubmit {
                query: "Praseodymium".into(),
            },
        );
        assert_eq!(st.round, 2);
        assert_eq!(st.total_depth(), 2000);

        for _ in 0..5 {
            process_event(
                &mut st,
                PluginEvent::Action {
                    id: "skip".into(),
                },
            );
        }
        assert_eq!(st.round, 7);
        assert_eq!(st.dives_completed, 1);
        assert_eq!(st.best_depth, 2000);
        let summary = render_view(&st);
        assert!(summary.title.contains("2000m"));
        assert!(summary.canvas.is_some());
    }

    #[test]
    fn canvas_display_list_and_tap_abi() {
        let mut st = SavedState::default();
        let view = render_view(&st);
        let canvas = view.canvas.as_ref().expect("play mode emits ocean canvas");
        assert_eq!(canvas.width, 600);
        assert_eq!(canvas.height, 224);
        assert_eq!(canvas.background, 255);
        assert!(canvas.commands.len() <= 2048);

        let json = serde_json::to_string(&view).expect("serialize ScreenView");
        assert!(!json.contains("depth_gauge"));
        assert!(json.contains("\"canvas\""));
        assert!(json.contains("\"op\":\"dither_rect\""));
        assert!(json.contains("\"op\":\"polygon\""));
        assert!(json.contains("\"op\":\"circle\""));
        assert!(json.contains("\"op\":\"fill_rect\""));
        assert!(json.contains("\"op\":\"stroke_rect\""));
        assert!(json.contains("\"op\":\"line\""));
        assert!(json.contains("\"op\":\"text\""));

        // Verify CanvasTap deserialization and non-destructive handling
        let tap_ev: PluginEvent =
            serde_json::from_str(r#"{"kind":"canvas_tap","x":312,"y":118}"#).unwrap();
        let prev_round = st.round;
        process_event(&mut st, tap_ev);
        assert_eq!(st.round, prev_round);
        assert!(st.last_banner.as_deref().unwrap_or("").contains("Sonar ping"));

        // Verify Menu uses primary_label and omits canvas
        process_event(&mut st, PluginEvent::Action { id: "menu".into() });
        let menu_view = render_view(&st);
        assert!(menu_view.canvas.is_none());
        let menu_json = serde_json::to_string(&menu_view).unwrap();
        assert!(!menu_json.contains("\"canvas\""));
        assert!(menu_json.contains("\"primary_label\":\"Dive →\""));

        // Exercise every depth zone (Twilight, Bathyal, Abyssal, Hadal)
        for target_depth in [0u32, 1_500, 3_200, 5_100, 6_800] {
            let mut probe = SavedState::default();
            probe.records.clear();
            let mut rem = target_depth;
            while rem > 0 {
                let d = rem.min(1_000) as u16;
                probe.records.push(RoundRecord {
                    category_idx: 0,
                    answer: Some("Probe".into()),
                    depth: d,
                    rarest_example: "Probe (1000m)".into(),
                });
                rem -= u32::from(d);
            }
            let c = build_ocean_canvas(&probe);
            assert!(c.commands.len() <= 2048);
            for cmd in &c.commands {
                if let CanvasCmd::Polygon { points, .. } = cmd {
                    assert!(points.len() <= 64);
                }
            }
        }
    }
}
