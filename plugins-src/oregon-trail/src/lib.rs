mod canvas;
mod world;

use canvas::{
    centered_y, CanvasBuilder, ChoiceCardSpec, PluginCanvas, DARK, ICON_CALENDAR, ICON_CAMP,
    ICON_CRATE, ICON_FAIR, ICON_MAP, ICON_PARTY, ICON_RAIN, ICON_RIFLE, ICON_SACK, ICON_SNOW,
    ICON_WAGON, ICON_WHEEL, INK, MID, MUTED, PAPER, PARCHMENT, PORTRAIT_DOCTOR, PORTRAIT_FERRYMAN,
    PORTRAIT_HAZARD, PORTRAIT_LEADER, PORTRAIT_TRADER, PORTRAIT_WOMAN, RULE,
};
use serde::{Deserialize, Serialize};
use world::{
    biome_for_miles, format_1848_date, LandmarkKind, DEFAULT_NAMES, ILLNESSES, LANDMARKS,
    STORE_ITEMS, TOTAL_MILES,
};

const KV_SAVE_KEY: &str = "oregon_save_v2";
const KV_GRAVES_KEY: &str = "oregon_graves_v1";
const KV_SCORES_KEY: &str = "oregon_scores_v1";

const DIORAMA_X: i16 = 40;
const DIORAMA_Y: i16 = 200;
const DIORAMA_W: u16 = 1184;
const DIORAMA_H: u16 = 520;

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "calico")]
extern "C" {
    fn host_kv_get(key_ptr: i32, key_len: i32) -> i64;
    fn host_kv_set(key_ptr: i32, key_len: i32, val_ptr: i32, val_len: i32) -> i32;
}

#[cfg(not(target_arch = "wasm32"))]
std::thread_local! {
    static MOCK_KV: std::cell::RefCell<std::collections::BTreeMap<String, Vec<u8>>> =
        const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

fn kv_get(key: &str) -> Option<String> {
    #[cfg(target_arch = "wasm32")]
    {
        let packed = unsafe { host_kv_get(key.as_ptr() as i32, key.len() as i32) };
        if packed <= 0 {
            return None;
        }
        let ptr = ((packed as u64) >> 32) as usize as *const u8;
        let len = ((packed as u64) & 0xFFFF_FFFF) as usize;
        if ptr.is_null() || len == 0 {
            return None;
        }
        let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
        String::from_utf8(slice.to_vec()).ok()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        MOCK_KV.with(|m| {
            m.borrow()
                .get(key)
                .and_then(|v| String::from_utf8(v.clone()).ok())
        })
    }
}

fn kv_set(key: &str, val: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = unsafe {
            host_kv_set(
                key.as_ptr() as i32,
                key.len() as i32,
                val.as_ptr() as i32,
                val.len() as i32,
            )
        };
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        MOCK_KV.with(|m| {
            m.borrow_mut().insert(key.to_string(), val.as_bytes().to_vec());
        });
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

#[derive(Serialize)]
struct ScreenView {
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    subtitle: Option<String>,
    full_canvas: bool,
    canvas: PluginCanvas,
    items: Vec<()>,
    actions: Vec<()>,
    page: usize,
    total_pages: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Profession {
    Banker,
    Carpenter,
    Farmer,
}

impl Profession {
    fn label(self) -> &'static str {
        match self {
            Self::Banker => "Banker from Boston",
            Self::Carpenter => "Carpenter from Ohio",
            Self::Farmer => "Farmer from Illinois",
        }
    }

    fn cash(self) -> u32 {
        match self {
            Self::Banker => 1_600,
            Self::Carpenter => 800,
            Self::Farmer => 400,
        }
    }

    fn multiplier(self) -> u32 {
        match self {
            Self::Banker => 1,
            Self::Carpenter => 2,
            Self::Farmer => 3,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Pace {
    Steady,
    Strenuous,
    Grueling,
}

impl Pace {
    fn miles_per_day(self) -> u32 {
        match self {
            Self::Steady => 15,
            Self::Strenuous => 21,
            Self::Grueling => 27,
        }
    }

    fn health_drain(self) -> i32 {
        match self {
            Self::Steady => 0,
            Self::Strenuous => 3,
            Self::Grueling => 7,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Rations {
    Filling,
    Meager,
    BareBones,
}

impl Rations {
    fn lbs_per_person(self) -> u32 {
        match self {
            Self::Filling => 3,
            Self::Meager => 2,
            Self::BareBones => 1,
        }
    }

    fn health_delta(self) -> i32 {
        match self {
            Self::Filling => 3,
            Self::Meager => -2,
            Self::BareBones => -6,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum DraftTeam {
    Oxen,
    Horses,
}

#[derive(Clone, Serialize, Deserialize)]
struct Member {
    name: String,
    hp: i32,
    alive: bool,
    illness: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct GraveRecord {
    miles: u32,
    name: String,
    cause: String,
    date: String,
    epitaph: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct ScoreEntry {
    leader: String,
    profession: String,
    score: u32,
    date: String,
    survivors: u8,
}

#[derive(Clone, Serialize, Deserialize)]
struct HuntTarget {
    id: String,
    species: String,
    asset: String,
    x: i16,
    y: i16,
    w: u16,
    h: u16,
    meat_lb: u32,
    ammo_cost: u32,
    hit_pct: u32,
    alive: bool,
}

#[derive(Clone, Serialize, Deserialize)]
enum TrailEvent {
    BrokenPart {
        part: String,
    },
    IllnessStrike {
        member_idx: usize,
        illness: String,
    },
    AlkaliWater,
    WildBerries,
    PassingTrader {
        offer_item: String,
        offer_qty: u32,
        ask_item: String,
        ask_qty: u32,
    },
    MidnightThief,
    RoadsideGrave {
        name: String,
        epitaph: String,
        date: String,
    },
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
enum Mode {
    Title,
    Month,
    Store {
        fort_idx: usize,
        price_pct: u32,
    },
    Trail,
    Event,
    River {
        landmark_idx: usize,
        depth_tenths: u32,
        width_ft: u32,
        ferry_cost: u32,
    },
    Fork {
        landmark_idx: usize,
    },
    FinalFork,
    Camp,
    Hunt {
        shots_left: u8,
        meat_hauled: u32,
        last_msg: String,
    },
    Supplies,
    Map,
    Grave {
        member_name: String,
        cause: String,
        epitaph_saved: bool,
    },
    Victory {
        final_score: u32,
    },
    GameOver {
        reason: String,
    },
    Scores,
}

#[derive(Clone, Serialize, Deserialize)]
struct GameState {
    mode: Mode,
    profession: Profession,
    day_of_year: u32,
    miles: u32,
    previous_miles: u32,
    next_landmark_idx: usize,
    weather: String,
    pace: Pace,
    rations: Rations,
    cash: u32,
    oxen: u32,
    horses: u32,
    preferred_team: DraftTeam,
    food: u32,
    clothes: u32,
    ammo: u32,
    wheels: u32,
    axles: u32,
    tongues: u32,
    wagon_condition: u8,
    party: Vec<Member>,
    journal: Vec<String>,
    active_event: Option<TrailEvent>,
    hunt_targets: Vec<HuntTarget>,
    rng: u64,
    travel_pulse: bool,
    map_page: usize,
}

impl Default for GameState {
    fn default() -> Self {
        Self::new_title()
    }
}

impl GameState {
    fn new_title() -> Self {
        Self {
            mode: Mode::Title,
            profession: Profession::Carpenter,
            day_of_year: 92,
            miles: 0,
            previous_miles: 0,
            next_landmark_idx: 1,
            weather: "fair".into(),
            pace: Pace::Steady,
            rations: Rations::Filling,
            cash: 800,
            oxen: 4,
            horses: 0,
            preferred_team: DraftTeam::Oxen,
            food: 400,
            clothes: 4,
            ammo: 60,
            wheels: 1,
            axles: 1,
            tongues: 1,
            wagon_condition: 100,
            party: DEFAULT_NAMES
                .iter()
                .map(|n| Member {
                    name: (*n).into(),
                    hp: 100,
                    alive: true,
                    illness: None,
                })
                .collect(),
            journal: vec![
                "Spring 1848 in Independence, Missouri. Choose your profession to outfit a prairie schooner and lead five pioneers 2,040 miles west to Oregon City.".into(),
            ],
            active_event: None,
            hunt_targets: Vec::new(),
            rng: 0x4F52_4547_4F4E_1848,
            travel_pulse: false,
            map_page: 0,
        }
    }

    fn load_with_existed() -> (Self, bool) {
        match kv_get(KV_SAVE_KEY).and_then(|raw| serde_json::from_str::<GameState>(&raw).ok()) {
            Some(state) => (state, true),
            None => (Self::new_title(), false),
        }
    }

    fn save(&self) {
        if let Ok(raw) = serde_json::to_string(self) {
            kv_set(KV_SAVE_KEY, &raw);
        }
    }

    fn next_rand(&mut self) -> u32 {
        let mut x = self.rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        self.rng = x;
        ((x ^ (x >> 31)) & 0xFFFF_FFFF) as u32
    }

    fn rand_range(&mut self, lo: u32, hi_inclusive: u32) -> u32 {
        if hi_inclusive <= lo {
            return lo;
        }
        lo + (self.next_rand() % (hi_inclusive - lo + 1))
    }

    fn log(&mut self, msg: impl Into<String>) {
        self.journal.insert(0, msg.into());
        self.journal.truncate(12);
    }

    fn alive_count(&self) -> usize {
        self.party.iter().filter(|m| m.alive).count()
    }

    fn any_sick(&self) -> bool {
        self.party.iter().any(|m| m.alive && m.illness.is_some())
    }

    fn health_label(&self) -> &'static str {
        let alive: Vec<i32> = self.party.iter().filter(|m| m.alive).map(|m| m.hp).collect();
        if alive.is_empty() {
            return "NONE";
        }
        let avg = alive.iter().sum::<i32>() / (alive.len() as i32);
        match avg {
            78..=100 => "GOOD",
            52..=77 => "FAIR",
            28..=51 => "POOR",
            _ => "CRITICAL",
        }
    }

    fn active_team(&self) -> DraftTeam {
        match (self.preferred_team, self.oxen > 0, self.horses > 0) {
            (DraftTeam::Horses, _, true) => DraftTeam::Horses,
            (DraftTeam::Oxen, true, _) => DraftTeam::Oxen,
            (_, false, true) => DraftTeam::Horses,
            _ => DraftTeam::Oxen,
        }
    }

    fn total_draft_animals(&self) -> u32 {
        self.oxen.saturating_add(self.horses)
    }

    fn team_label(&self) -> String {
        match (self.oxen, self.horses) {
            (0, 0) => "No team".into(),
            (o, 0) => format!("{o} Oxen"),
            (0, h) => format!("{h} Horses"),
            (o, h) => match self.active_team() {
                DraftTeam::Horses => format!("{h}H + {o} Ox"),
                DraftTeam::Oxen => format!("{o} Ox + {h}H"),
            },
        }
    }

    fn current_biome(&self) -> &'static str {
        if self.miles == self.next_landmark().miles {
            self.next_landmark().biome
        } else {
            biome_for_miles(self.miles)
        }
    }

    fn next_landmark(&self) -> &'static world::Landmark {
        let idx = self.next_landmark_idx.min(LANDMARKS.len().saturating_sub(1));
        &LANDMARKS[idx]
    }

    fn miles_to_next(&self) -> u32 {
        self.next_landmark().miles.saturating_sub(self.miles)
    }

    fn start_profession(&mut self, prof: Profession) {
        let seed = self.rng.wrapping_add(17);
        *self = Self::new_title();
        self.rng = seed;
        self.profession = prof;
        self.cash = prof.cash();
        self.oxen = 0;
        self.horses = 0;
        self.food = 0;
        self.clothes = 0;
        self.ammo = 0;
        self.wheels = 0;
        self.axles = 0;
        self.tongues = 0;
        self.mode = Mode::Month;
        self.journal = vec![format!(
            "Chosen {}. Purse: ${} ({}x final score multiplier). Pick your departure month and optionally rename your wagon leader.",
            prof.label(),
            self.cash,
            prof.multiplier()
        )];
    }

    fn pick_month(&mut self, day_of_year: u32, month_name: &str) {
        self.day_of_year = day_of_year;
        self.mode = Mode::Store {
            fort_idx: 0,
            price_pct: 100,
        };
        self.log(format!(
            "Departing in {month_name} 1848. Outfit your wagon at Matt's General Store with Oxen (tougher) or Draft Horses (faster), food, clothes, ammo, and spare parts."
        ));
    }

    fn apply_starter_kit(&mut self, horses: bool) {
        if !matches!(self.mode, Mode::Store { fort_idx: 0, .. }) {
            return;
        }
        let kit_cost = if horses { 204 } else { 154 };
        if self.cash < kit_cost {
            self.log(format!("Need ${kit_cost} for that starter kit. Buy individual items instead."));
            return;
        }
        self.cash -= kit_cost;
        if horses {
            self.horses += 4;
            self.preferred_team = DraftTeam::Horses;
        } else {
            self.oxen += 4;
            self.preferred_team = DraftTeam::Oxen;
        }
        self.food += 200;
        self.clothes += 2;
        self.ammo += 40;
        self.wheels += 1;
        self.axles += 1;
        self.tongues += 1;
        let team_desc = if horses {
            "4 Draft Horses (fast plains speed)"
        } else {
            "4 Yoked Oxen (tough river & mountain haul)"
        };
        self.log(format!(
            "Loaded starter kit for ${kit_cost}: {team_desc}, 200 lb food, 2 winter clothes, 40 ammo, and 1 of each spare part."
        ));
    }

    fn buy_item(&mut self, item_id: &str, price_pct: u32) {
        let Some(&(_, name, _, base_price, qty)) = STORE_ITEMS.iter().find(|i| i.0 == item_id) else {
            return;
        };
        let price = ((base_price * price_pct) + 50) / 100;
        if self.cash < price {
            self.log(format!("Not enough cash for {name} (costs ${price}, have ${}).", self.cash));
            return;
        }
        self.cash -= price;
        match item_id {
            "oxen" => {
                self.oxen = (self.oxen + qty).min(12);
                if self.horses == 0 {
                    self.preferred_team = DraftTeam::Oxen;
                }
            }
            "horses" => {
                self.horses = (self.horses + qty).min(12);
                self.preferred_team = DraftTeam::Horses;
            }
            "food" => self.food = (self.food + qty).min(2_500),
            "clothes" => self.clothes = (self.clothes + qty).min(20),
            "ammo" => self.ammo = (self.ammo + qty).min(600),
            "wheel" => self.wheels = (self.wheels + qty).min(6),
            "axle" => self.axles = (self.axles + qty).min(6),
            "tongue" => self.tongues = (self.tongues + qty).min(6),
            _ => {}
        }
        self.log(format!("Bought {name} for ${price}. Cash remaining: ${}.", self.cash));
    }

    fn leave_store(&mut self) {
        if self.total_draft_animals() == 0 {
            self.log("You cannot pull a Conestoga wagon without draft animals! Buy Oxen or Draft Horses first.");
            return;
        }
        if self.food == 0 && self.cash >= 20 {
            self.log("Buy at least one sack of food before rolling west!");
            return;
        }
        self.mode = Mode::Trail;
        self.travel_pulse = true;
        self.log(format!(
            "Hit the trail with {} and {} lb of provisions toward {} ({} mi).",
            self.team_label(),
            self.food,
            self.next_landmark().name,
            self.miles_to_next()
        ));
    }

    fn roll_weather(&mut self) {
        let r = self.rand_range(0, 99);
        let biome = self.current_biome();
        let late = self.day_of_year >= 265;
        self.weather = match (biome, late) {
            ("mountains", true) | ("valley", true) => {
                if r < 34 {
                    "snow".into()
                } else if r < 62 {
                    "rain".into()
                } else {
                    "fair".into()
                }
            }
            ("mountains", false) => {
                if r < 18 {
                    "snow".into()
                } else if r < 40 {
                    "rain".into()
                } else {
                    "fair".into()
                }
            }
            ("canyon", _) | ("plains", _) => {
                if r < 24 {
                    "rain".into()
                } else {
                    "fair".into()
                }
            }
            _ => {
                if r < 28 {
                    "rain".into()
                } else {
                    "fair".into()
                }
            }
        };
    }

    fn simulate_day(&mut self, resting: bool) -> Option<(String, String)> {
        self.day_of_year += 1;
        self.roll_weather();
        let alive = self.alive_count() as u32;
        let eat = alive * self.rations.lbs_per_person();
        let starving = if self.food >= eat {
            self.food -= eat;
            false
        } else {
            self.food = 0;
            true
        };
        let cold_pen = if self.weather == "snow" && (self.clothes as usize) < self.alive_count() {
            -6
        } else {
            0
        };
        let mut death: Option<(String, String)> = None;
        for m in &mut self.party {
            if !m.alive {
                continue;
            }
            let mut delta = if resting { 11 } else { self.rations.health_delta() - self.pace.health_drain() };
            if starving {
                delta -= 14;
            }
            delta += cold_pen;
            if m.illness.is_some() {
                delta -= if resting { 2 } else { 8 };
                if resting && m.hp >= 62 {
                    m.illness = None;
                }
            }
            m.hp = (m.hp + delta).clamp(0, 100);
            if m.hp == 0 {
                m.alive = false;
                let cause = m.illness.clone().unwrap_or_else(|| {
                    if starving {
                        "Starvation".into()
                    } else {
                        "Exhaustion".into()
                    }
                });
                if death.is_none() {
                    death = Some((m.name.clone(), cause));
                }
            }
        }
        death
    }

    fn trigger_death_or_gameover(&mut self, name: String, cause: String) {
        if self.alive_count() == 0 {
            self.mode = Mode::GameOver {
                reason: format!(
                    "{name} perished of {cause} at mile {}. None of your wagon party survived the trail.",
                    self.miles
                ),
            };
        } else {
            self.mode = Mode::Grave {
                member_name: name.clone(),
                cause: cause.clone(),
                epitaph_saved: false,
            };
            self.log(format!(
                "{name} died of {cause} on {} at mile {}.",
                format_1848_date(self.day_of_year),
                self.miles
            ));
        }
    }

    fn roll_west(&mut self) {
        if self.total_draft_animals() == 0 {
            self.mode = Mode::GameOver {
                reason: "Your last draft animal was lost on the frontier. Your wagon is stranded.".into(),
            };
            return;
        }
        self.previous_miles = self.miles;
        self.travel_pulse = true;
        let mut moved = 0u32;
        for _ in 0..3 {
            if let Some((name, cause)) = self.simulate_day(false) {
                self.trigger_death_or_gameover(name, cause);
                return;
            }
            let team = self.active_team();
            let team_count = self.total_draft_animals().min(6);
            let mut daily = self.pace.miles_per_day();
            if team == DraftTeam::Horses {
                daily += 4;
            }
            if team_count < 2 {
                daily = daily.saturating_sub(6).max(5);
            }
            if self.weather == "snow" {
                daily = daily.saturating_sub(if team == DraftTeam::Oxen { 4 } else { 6 }).max(4);
            } else if self.weather == "rain" {
                daily = daily.saturating_sub(2).max(5);
            }
            if self.wagon_condition < 60 {
                daily = daily.saturating_sub(3).max(5);
            }
            let target = self.next_landmark().miles;
            let step = daily.min(target.saturating_sub(self.miles));
            self.miles += step;
            moved += step;
            self.wagon_condition = self.wagon_condition.saturating_sub(1).max(35);

            if self.miles >= target {
                self.arrive_at_landmark();
                return;
            }

            if let Some(ev) = self.maybe_roll_interactive_event() {
                self.active_event = Some(ev);
                self.mode = Mode::Event;
                return;
            }
        }
        let date = format_1848_date(self.day_of_year);
        self.log(format!(
            "{date}: Rolled {moved} mi west with {} toward {} ({} mi ahead).",
            self.team_label(),
            self.next_landmark().name,
            self.miles_to_next()
        ));
    }

    fn maybe_roll_interactive_event(&mut self) -> Option<TrailEvent> {
        let graves = load_graves();
        if let Some(g) = graves
            .into_iter()
            .find(|g| g.miles >= self.previous_miles && g.miles <= self.miles)
        {
            return Some(TrailEvent::RoadsideGrave {
                name: g.name,
                epitaph: g.epitaph,
                date: g.date,
            });
        }
        let roll = self.rand_range(0, 99);
        if roll < 8 {
            let parts = ["Wheel", "Axle", "Tongue"];
            let part = parts[(self.next_rand() as usize) % parts.len()].to_string();
            return Some(TrailEvent::BrokenPart { part });
        }
        if roll < 16 {
            let candidates: Vec<usize> = self
                .party
                .iter()
                .enumerate()
                .filter(|(_, m)| m.alive && m.illness.is_none())
                .map(|(i, _)| i)
                .collect();
            if !candidates.is_empty() {
                let idx = candidates[(self.next_rand() as usize) % candidates.len()];
                let ill = ILLNESSES[(self.next_rand() as usize) % ILLNESSES.len()].to_string();
                self.party[idx].illness = Some(ill.clone());
                self.party[idx].hp = (self.party[idx].hp - 18).max(15);
                return Some(TrailEvent::IllnessStrike {
                    member_idx: idx,
                    illness: ill,
                });
            }
        }
        if roll < 22 {
            return Some(TrailEvent::PassingTrader {
                offer_item: "food".into(),
                offer_qty: 90,
                ask_item: "clothes".into(),
                ask_qty: 1,
            });
        }
        if roll < 26 {
            return Some(TrailEvent::WildBerries);
        }
        if roll < 30 {
            return Some(TrailEvent::AlkaliWater);
        }
        if roll < 33 {
            return Some(TrailEvent::MidnightThief);
        }
        None
    }

    fn resolve_event(&mut self, choice: &str) {
        let Some(ev) = self.active_event.take() else {
            self.mode = Mode::Trail;
            return;
        };
        match (ev, choice) {
            (TrailEvent::BrokenPart { part }, "use_spare") => {
                let used = match part.as_str() {
                    "Wheel" if self.wheels > 0 => {
                        self.wheels -= 1;
                        true
                    }
                    "Axle" if self.axles > 0 => {
                        self.axles -= 1;
                        true
                    }
                    "Tongue" if self.tongues > 0 => {
                        self.tongues -= 1;
                        true
                    }
                    _ => false,
                };
                if used {
                    self.wagon_condition = (self.wagon_condition + 20).min(100);
                    self.log(format!(
                        "Fitted your spare wagon {part} in an hour and kept rolling west without losing a day."
                    ));
                } else {
                    self.day_of_year += 2;
                    self.wagon_condition = self.wagon_condition.saturating_sub(15).max(40);
                    self.log(format!(
                        "No spare {part} aboard. Spent 2 days splinting the timber on the trail."
                    ));
                }
            }
            (TrailEvent::BrokenPart { part }, "patch") => {
                for _ in 0..2 {
                    if let Some((n, c)) = self.simulate_day(true) {
                        self.trigger_death_or_gameover(n, c);
                        return;
                    }
                }
                let ok = self.rand_range(0, 99) < 78;
                if ok {
                    self.wagon_condition = (self.wagon_condition + 15).min(100);
                    self.log(format!(
                        "Spent 2 days crafting an oak splint for the broken {part}. Holds solid!"
                    ));
                } else {
                    self.wagon_condition = self.wagon_condition.saturating_sub(20).max(35);
                    self.log(format!(
                        "Rough repair on the {part}. The wagon rolls slower until you reach a fort."
                    ));
                }
            }
            (TrailEvent::IllnessStrike { member_idx, illness }, "tend") => {
                for _ in 0..2 {
                    if let Some((n, c)) = self.simulate_day(true) {
                        self.trigger_death_or_gameover(n, c);
                        return;
                    }
                }
                if let Some(m) = self.party.get_mut(member_idx) {
                    if m.alive {
                        m.hp = (m.hp + 26).min(100);
                        m.illness = None;
                        let nm = m.name.clone();
                        self.log(format!(
                            "Camped 2 days to nurse {nm} through {illness}. Fever broke and spirits lifted!"
                        ));
                    }
                }
            }
            (TrailEvent::IllnessStrike { member_idx, illness }, _) => {
                let nm = self
                    .party
                    .get(member_idx)
                    .map(|m| m.name.clone())
                    .unwrap_or_else(|| "Traveler".into());
                self.log(format!(
                    "Pressed onward while {nm} battles {illness}. Rest at camp soon to avoid tragedy."
                ));
            }
            (TrailEvent::AlkaliWater, "boil") => {
                if let Some((n, c)) = self.simulate_day(true) {
                    self.trigger_death_or_gameover(n, c);
                    return;
                }
                self.log("Spent a day boiling and filtering creek water. Everyone stayed healthy.");
            }
            (TrailEvent::AlkaliWater, _) => {
                if self.rand_range(0, 99) < 48 {
                    if let Some(m) = self.party.iter_mut().find(|m| m.alive) {
                        m.illness = Some("Dysentery".into());
                        m.hp = (m.hp - 22).max(10);
                        let nm = m.name.clone();
                        self.log(format!("Bad alkali water! {nm} came down with Dysentery."));
                    }
                } else {
                    self.log("Drank quickly and moved on without falling ill. Lucky break.");
                }
            }
            (TrailEvent::WildBerries, "forage") => {
                let lb = self.rand_range(28, 48);
                self.food = (self.food + lb).min(2_500);
                self.log(format!("Foraged {lb} lb of wild serviceberries and prairie plums along the draw!"));
            }
            (TrailEvent::WildBerries, _) => {
                self.log("Kept the team moving past the thicket to save daylight.");
            }
            (
                TrailEvent::PassingTrader {
                    offer_qty, ask_qty, ..
                },
                "accept_trade",
            ) => {
                if self.clothes >= ask_qty {
                    self.clothes -= ask_qty;
                    self.food = (self.food + offer_qty).min(2_500);
                    self.log(format!(
                        "Traded {ask_qty} winter outfit to an eastbound wagon for {offer_qty} lb of salted pork!"
                    ));
                } else {
                    self.log("You had no spare clothes to trade. The wagons parted ways.");
                }
            }
            (TrailEvent::PassingTrader { .. }, _) => {
                self.log("Wished the passing emigrant train godspeed and rolled onward.");
            }
            (TrailEvent::MidnightThief, "guard") => {
                if self.ammo >= 4 {
                    self.ammo -= 4;
                    self.log("Fired a warning shot into the night! The raider fled empty-handed (-4 ammo).");
                } else {
                    let lost = self.food.min(45);
                    self.food -= lost;
                    self.log(format!("Out of powder! A midnight prowler made off with {lost} lb of provisions."));
                }
            }
            (TrailEvent::MidnightThief, _) => {
                let lost = self.food.min(50);
                self.food -= lost;
                self.log(format!("Kept quiet inside the bonnet. Discovered {lost} lb of flour missing at dawn."));
            }
            (TrailEvent::RoadsideGrave { name, .. }, _) => {
                self.log(format!("Paused quietly beside {name}'s trail grave before rolling west."));
            }
            _ => {}
        }
        self.mode = Mode::Trail;
    }

    fn arrive_at_landmark(&mut self) {
        let idx = self.next_landmark_idx.min(LANDMARKS.len() - 1);
        let lm = &LANDMARKS[idx];
        self.wagon_condition = self.wagon_condition.max(60);
        match lm.kind {
            LandmarkKind::River {
                base_depth_tenths,
                width_ft,
                ferry_cost,
            } => {
                let jitter = self.rand_range(0, 12);
                let rain_add = if self.weather == "rain" { 8 } else { 0 };
                let depth = (base_depth_tenths + jitter + rain_add).saturating_sub(5);
                self.mode = Mode::River {
                    landmark_idx: idx,
                    depth_tenths: depth,
                    width_ft,
                    ferry_cost,
                };
                self.log(format!(
                    "Reached {} ({}.{} ft deep, {} ft wide). {}",
                    lm.name,
                    depth / 10,
                    depth % 10,
                    width_ft,
                    lm.local_tip
                ));
            }
            LandmarkKind::Fort { price_pct } => {
                self.next_landmark_idx = (idx + 1).min(LANDMARKS.len() - 1);
                self.wagon_condition = 100;
                self.mode = Mode::Store {
                    fort_idx: idx,
                    price_pct,
                };
                self.log(format!(
                    "Arrived at {} ({price_pct}% frontier prices). Wagon greased and checked. {}",
                    lm.name, lm.local_tip
                ));
            }
            LandmarkKind::Fork { .. } => {
                self.mode = Mode::Fork { landmark_idx: idx };
                self.log(format!("Reached {}! Choose your overland route ahead.", lm.name));
            }
            LandmarkKind::FinalFork => {
                self.mode = Mode::FinalFork;
                self.log("Reached The Dalles! Choose the Barlow Toll Road ($10) or raft the Columbia River.");
            }
            LandmarkKind::Goal => {
                let score = self.compute_score();
                save_score(ScoreEntry {
                    leader: self.party[0].name.clone(),
                    profession: self.profession.label().into(),
                    score,
                    date: format_1848_date(self.day_of_year),
                    survivors: self.alive_count() as u8,
                });
                self.mode = Mode::Victory { final_score: score };
                self.log(format!(
                    "Arrived in Oregon City on {}! Final score: {score} points!",
                    format_1848_date(self.day_of_year)
                ));
            }
            LandmarkKind::Town | LandmarkKind::Monument => {
                self.next_landmark_idx = (idx + 1).min(LANDMARKS.len() - 1);
                self.mode = Mode::Trail;
                self.log(format!("Reached {}! {} {}", lm.name, lm.note, lm.local_tip));
            }
        }
    }

    fn resolve_river(&mut self, choice: &str) {
        let Mode::River {
            landmark_idx,
            depth_tenths,
            width_ft,
            ferry_cost,
        } = self.mode
        else {
            return;
        };
        let lm_name = LANDMARKS[landmark_idx].name;
        if choice == "wait" {
            if let Some((n, c)) = self.simulate_day(true) {
                self.trigger_death_or_gameover(n, c);
                return;
            }
            let drop = self.rand_range(2, 6);
            let new_depth = depth_tenths.saturating_sub(drop).max(16);
            self.mode = Mode::River {
                landmark_idx,
                depth_tenths: new_depth,
                width_ft,
                ferry_cost,
            };
            self.log(format!(
                "Waited 1 day at {lm_name}. Water receded to {}.{} ft.",
                new_depth / 10,
                new_depth % 10
            ));
            return;
        }
        let oxen_bonus: u32 = if self.active_team() == DraftTeam::Oxen { 8 } else { 0 };
        match choice {
            "ferry" => {
                if self.cash < ferry_cost {
                    self.log(format!("Need ${ferry_cost} for the ferry! Choose Ford, Caulk, or Wait."));
                    return;
                }
                self.cash -= ferry_cost;
                self.day_of_year += 1;
                self.next_landmark_idx = (landmark_idx + 1).min(LANDMARKS.len() - 1);
                self.mode = Mode::Trail;
                self.travel_pulse = true;
                self.log(format!("Ferried safely across {lm_name} for ${ferry_cost}. Dry flour and intact wheels!"));
            }
            "caulk" => {
                let base_risk: u32 = if depth_tenths > 48 { 38 } else { 20 };
                let risk = base_risk.saturating_sub(oxen_bonus);
                if self.rand_range(0, 99) < risk {
                    let lost_food = self.food.min(75);
                    self.food -= lost_food;
                    self.log(format!(
                        "Wagon pitched in the {lm_name} rapids while caulked! Lost {lost_food} lb of food, but everyone reached shore."
                    ));
                } else {
                    self.log(format!("Caulked the plank seams and floated cleanly across {lm_name}!"));
                }
                self.next_landmark_idx = (landmark_idx + 1).min(LANDMARKS.len() - 1);
                self.mode = Mode::Trail;
                self.travel_pulse = true;
            }
            _ => {
                let base_risk: u32 = if depth_tenths <= 30 {
                    8
                } else if depth_tenths <= 40 {
                    42
                } else {
                    72
                };
                let risk = base_risk.saturating_sub(oxen_bonus);
                if self.rand_range(0, 99) < risk {
                    let lost_food = self.food.min(110);
                    self.food -= lost_food;
                    if self.oxen > 1 && self.active_team() == DraftTeam::Oxen {
                        self.oxen -= 1;
                    } else if self.horses > 1 && self.active_team() == DraftTeam::Horses {
                        self.horses -= 1;
                    }
                    self.log(format!(
                        "Swamped fording {lm_name}! Lost {lost_food} lb of provisions and 1 draft animal in the current."
                    ));
                } else {
                    self.log(format!("Forded {lm_name} safely with dry powder and steady hooves!"));
                }
                self.next_landmark_idx = (landmark_idx + 1).min(LANDMARKS.len() - 1);
                self.mode = Mode::Trail;
                self.travel_pulse = true;
            }
        }
    }

    fn open_hunt(&mut self) {
        if self.ammo < 2 {
            self.log("No rifle ammunition left! Trade or visit a fort store first.");
            return;
        }
        self.spawn_hunt_targets();
        self.mode = Mode::Hunt {
            shots_left: 4,
            meat_hauled: 0,
            last_msg: "Tap directly on any animal in the diorama above to fire your flintlock! Max 100 lb carried back to the wagon.".into(),
        };
    }

    fn spawn_hunt_targets(&mut self) {
        type HuntSpec = (&'static str, &'static str, &'static str, u16, u16, u32, u32, u32);
        let biome = self.current_biome();
        let mut targets = Vec::new();
        let pool: &[HuntSpec] = match biome {
            "mountains" | "valley" => &[
                ("elk", "Rocky Mountain Elk", "wild_elk.png", 230, 196, 85, 4, 66),
                ("deer", "Frontier Mule Deer", "wild_deer.png", 204, 160, 52, 3, 74),
                ("wolf", "Timber Wolf", "wild_wolf.png", 196, 128, 25, 3, 72),
                ("rabbit", "Prairie Jackrabbit", "wild_rabbit.png", 104, 96, 14, 2, 88),
            ],
            _ => &[
                ("bison", "American Bison", "wild_bison.png", 260, 172, 100, 6, 54),
                ("deer", "Frontier Mule Deer", "wild_deer.png", 204, 160, 52, 3, 74),
                ("elk", "Plains Elk", "wild_elk.png", 230, 196, 80, 4, 64),
                ("rabbit", "Prairie Jackrabbit", "wild_rabbit.png", 104, 96, 14, 2, 88),
            ],
        };
        let slots: [(i16, i16); 4] = [(96, 514), (420, 492), (710, 518), (970, 558)];
        for (i, &(id, species, asset, w, h, meat_lb, ammo_cost, hit_pct)) in pool.iter().enumerate() {
            let jitter_x = self.rand_range(0, 44) as i16 - 22;
            let jitter_y = self.rand_range(0, 18) as i16 - 9;
            let (sx, sy) = slots[i];
            targets.push(HuntTarget {
                id: id.into(),
                species: species.into(),
                asset: asset.into(),
                x: (sx + jitter_x).clamp(DIORAMA_X + 12, DIORAMA_X + DIORAMA_W as i16 - w as i16 - 12),
                y: (sy + jitter_y).clamp(DIORAMA_Y + 240, DIORAMA_Y + DIORAMA_H as i16 - h as i16 - 8),
                w,
                h,
                meat_lb,
                ammo_cost,
                hit_pct,
                alive: true,
            });
        }
        self.hunt_targets = targets;
    }

    fn shoot_target(&mut self, target_id: Option<&str>) -> bool {
        let Mode::Hunt {
            mut shots_left,
            mut meat_hauled,
            ..
        } = self.mode
        else {
            return false;
        };
        if shots_left == 0 {
            return false;
        }
        let Some(tid) = target_id else {
            let cost = self.ammo.min(2);
            self.ammo -= cost;
            shots_left = shots_left.saturating_sub(1);
            self.mode = Mode::Hunt {
                shots_left,
                meat_hauled,
                last_msg: format!("CRACK! Your shot kicked up dirt beside the trail (-{cost} ammo). Aim directly on an animal!"),
            };
            return true;
        };
        let Some(idx) = self.hunt_targets.iter().position(|t| t.id == tid && t.alive) else {
            return false;
        };
        let cost = self.hunt_targets[idx].ammo_cost;
        if self.ammo < cost {
            self.mode = Mode::Hunt {
                shots_left,
                meat_hauled,
                last_msg: format!(
                    "Need {cost} bullets for {} (only {} left).",
                    self.hunt_targets[idx].species, self.ammo
                ),
            };
            return true;
        }
        self.ammo -= cost;
        shots_left = shots_left.saturating_sub(1);
        let hit = self.rand_range(0, 99) < self.hunt_targets[idx].hit_pct;
        let species = self.hunt_targets[idx].species.clone();
        let meat = self.hunt_targets[idx].meat_lb;
        let msg = if hit {
            self.hunt_targets[idx].alive = false;
            let added = meat.min(100u32.saturating_sub(meat_hauled));
            meat_hauled = (meat_hauled + added).min(100);
            if added < meat {
                format!("CRACK! Dropped {species} ({meat} lb), packed {added} lb to fill your 100 lb carry limit!")
            } else {
                format!("CRACK! Clean shot on {species}! Packed +{added} lb of fresh meat ({meat_hauled}/100 lb).")
            }
        } else {
            let dx = self.rand_range(0, 60) as i16 - 30;
            let t = &mut self.hunt_targets[idx];
            t.x = (t.x + dx).clamp(DIORAMA_X + 16, DIORAMA_X + DIORAMA_W as i16 - t.w as i16 - 16);
            format!("WHOOSH! Your flintlock grazed past {species} (-{cost} ammo). It bolted across the clearing!")
        };
        self.mode = Mode::Hunt {
            shots_left,
            meat_hauled,
            last_msg: msg,
        };
        true
    }

    fn finish_hunt(&mut self) {
        let Mode::Hunt { meat_hauled, .. } = self.mode else {
            return;
        };
        if let Some((n, c)) = self.simulate_day(true) {
            self.trigger_death_or_gameover(n, c);
            return;
        }
        self.food = (self.food + meat_hauled).min(2_500);
        self.mode = Mode::Trail;
        self.log(format!(
            "Returned from the hunt with {meat_hauled} lb of fresh meat. Food stock: {} lb.",
            self.food
        ));
    }

    fn rest_camp(&mut self, days: u32) {
        for _ in 0..days {
            if let Some((n, c)) = self.simulate_day(true) {
                self.trigger_death_or_gameover(n, c);
                return;
            }
        }
        self.log(format!(
            "Rested {days} day(s) by the campfire. Party health: {} ({} lb food left).",
            self.health_label(),
            self.food
        ));
    }

    fn compute_score(&self) -> u32 {
        let survivors = self.alive_count() as u32;
        let base = survivors * 500
            + 50
            + self.oxen * 10
            + self.horses * 14
            + (self.wheels + self.axles + self.tongues) * 4
            + self.clothes * 2
            + self.ammo / 25
            + self.food / 12
            + self.cash / 5;
        base * self.profession.multiplier()
    }

    fn apply_event(&mut self, ev: PluginEvent) -> bool {
        self.travel_pulse = false;
        match ev {
            PluginEvent::Init | PluginEvent::ConfigChanged => false,
            PluginEvent::PageChange { page } => {
                self.map_page = page;
                false
            }
            PluginEvent::SearchSubmit { query } => {
                let cleaned = query.trim();
                match &mut self.mode {
                    Mode::Month => {
                        if !cleaned.is_empty() {
                            self.party[0].name = cleaned.chars().take(18).collect();
                            let nm = self.party[0].name.clone();
                            self.log(format!("Wagon leader named {nm}."));
                            true
                        } else {
                            false
                        }
                    }
                    Mode::Grave {
                        member_name,
                        cause,
                        epitaph_saved,
                    } => {
                        let ep = if cleaned.is_empty() {
                            format!("Here lies {member_name}, gone west too soon.")
                        } else {
                            cleaned.chars().take(64).collect()
                        };
                        save_grave(GraveRecord {
                            miles: self.miles,
                            name: member_name.clone(),
                            cause: cause.clone(),
                            date: format_1848_date(self.day_of_year),
                            epitaph: ep.clone(),
                        });
                        *epitaph_saved = true;
                        self.log(format!("Carved epitaph: \"{ep}\""));
                        true
                    }
                    _ => false,
                }
            }
            PluginEvent::CanvasTap { x, y } => {
                if matches!(self.mode, Mode::Hunt { .. })
                    && (x as i16) >= DIORAMA_X
                    && (x as i16) < DIORAMA_X + DIORAMA_W as i16
                    && (y as i16) >= DIORAMA_Y
                    && (y as i16) < DIORAMA_Y + DIORAMA_H as i16
                {
                    let hit_id = self
                        .hunt_targets
                        .iter()
                        .rev()
                        .find(|t| {
                            t.alive
                                && (x as i16) >= t.x - 12
                                && (x as i16) <= t.x + t.w as i16 + 12
                                && (y as i16) >= t.y - 12
                                && (y as i16) <= t.y + t.h as i16 + 12
                        })
                        .map(|t| t.id.clone());
                    self.shoot_target(hit_id.as_deref())
                } else if matches!(self.mode, Mode::Trail)
                    && (x as i16) >= DIORAMA_X
                    && (x as i16) < DIORAMA_X + DIORAMA_W as i16
                    && (y as i16) >= DIORAMA_Y
                    && (y as i16) < DIORAMA_Y + DIORAMA_H as i16
                {
                    self.travel_pulse = true;
                    false
                } else {
                    false
                }
            }
            PluginEvent::Action { id } => self.handle_action(&id),
        }
    }

    #[cfg(test)]
    fn handle_event(&mut self, ev: PluginEvent) {
        if self.apply_event(ev) {
            self.save();
        }
    }

    fn handle_action(&mut self, id: &str) -> bool {
        if let Some(prof) = id.strip_prefix("prof:") {
            match prof {
                "banker" => self.start_profession(Profession::Banker),
                "carpenter" => self.start_profession(Profession::Carpenter),
                _ => self.start_profession(Profession::Farmer),
            }
            return true;
        }
        if let Some(m) = id.strip_prefix("month:") {
            match m {
                "mar" => self.pick_month(61, "March"),
                "apr" => self.pick_month(92, "April"),
                "may" => self.pick_month(122, "May"),
                _ => self.pick_month(153, "June"),
            }
            return true;
        }
        if let Some(item) = id.strip_prefix("buy:") {
            if let Mode::Store { price_pct, .. } = self.mode {
                self.buy_item(item, price_pct);
                return true;
            }
            return false;
        }
        if let Some(choice) = id.strip_prefix("event:") {
            self.resolve_event(choice);
            return true;
        }
        if let Some(choice) = id.strip_prefix("river:") {
            self.resolve_river(choice);
            return true;
        }
        if let Some(tid) = id.strip_prefix("shoot:") {
            return self.shoot_target(Some(tid));
        }
        match id {
            "kit_oxen" => self.apply_starter_kit(false),
            "kit_horses" => self.apply_starter_kit(true),
            "leave_store" => self.leave_store(),
            "roll_west" => match self.mode {
                Mode::Trail => self.roll_west(),
                Mode::Camp | Mode::Supplies | Mode::Map => {
                    self.mode = Mode::Trail;
                    self.roll_west();
                }
                Mode::Store { .. } => self.leave_store(),
                _ => return false,
            },
            "pace:steady" => self.pace = Pace::Steady,
            "pace:strenuous" => self.pace = Pace::Strenuous,
            "pace:grueling" => self.pace = Pace::Grueling,
            "rations:filling" => self.rations = Rations::Filling,
            "rations:meager" => self.rations = Rations::Meager,
            "rations:bare" => self.rations = Rations::BareBones,
            "toggle_hitch" => {
                if self.oxen > 0 && self.horses > 0 {
                    self.preferred_team = match self.preferred_team {
                        DraftTeam::Oxen => DraftTeam::Horses,
                        DraftTeam::Horses => DraftTeam::Oxen,
                    };
                    self.log(format!("Hitched {} to the front of the wagon.", self.team_label()));
                } else {
                    return false;
                }
            }
            "dock_hunt" => {
                if matches!(self.mode, Mode::Trail | Mode::Camp | Mode::Supplies | Mode::Map) {
                    self.open_hunt();
                } else {
                    return false;
                }
            }
            "finish_hunt" => self.finish_hunt(),
            "dock_camp" => {
                if matches!(self.mode, Mode::Trail | Mode::Supplies | Mode::Map) {
                    self.mode = Mode::Camp;
                } else {
                    return false;
                }
            }
            "rest_1" => self.rest_camp(1),
            "rest_3" => self.rest_camp(3),
            "break_camp" => self.mode = Mode::Trail,
            "dock_supplies" => {
                if matches!(self.mode, Mode::Trail | Mode::Camp | Mode::Map) {
                    self.mode = Mode::Supplies;
                } else {
                    return false;
                }
            }
            "dock_map" => {
                if matches!(self.mode, Mode::Trail | Mode::Camp | Mode::Supplies) {
                    self.map_page = 0;
                    self.mode = Mode::Map;
                } else {
                    return false;
                }
            }
            "map_prev" => {
                self.map_page = self.map_page.saturating_sub(1);
                return false;
            }
            "map_next" => {
                self.map_page = (self.map_page + 1).min(2);
                return false;
            }
            "back_trail" => self.mode = Mode::Trail,
            "open_barter" => {
                if matches!(self.mode, Mode::Trail) {
                    self.active_event = Some(TrailEvent::PassingTrader {
                        offer_item: "food".into(),
                        offer_qty: 90,
                        ask_item: "clothes".into(),
                        ask_qty: 1,
                    });
                    self.mode = Mode::Event;
                } else {
                    return false;
                }
            }
            "fork_a" => {
                if let Mode::Fork { landmark_idx } = self.mode {
                    if let LandmarkKind::Fork { opt_a_next_idx, opt_a_label, .. } = LANDMARKS[landmark_idx].kind {
                        self.next_landmark_idx = opt_a_next_idx;
                        self.mode = Mode::Trail;
                        self.travel_pulse = true;
                        self.log(format!("Turned onto {opt_a_label}."));
                    }
                } else {
                    return false;
                }
            }
            "fork_b" => {
                if let Mode::Fork { landmark_idx } = self.mode {
                    if let LandmarkKind::Fork { opt_b_next_idx, opt_b_label, .. } = LANDMARKS[landmark_idx].kind {
                        self.next_landmark_idx = opt_b_next_idx;
                        self.mode = Mode::Trail;
                        self.travel_pulse = true;
                        self.log(format!("Turned onto {opt_b_label}."));
                    }
                } else {
                    return false;
                }
            }
            "barlow_toll" => {
                if self.cash >= 10 {
                    self.cash -= 10;
                    self.miles = TOTAL_MILES;
                    self.next_landmark_idx = LANDMARKS.len() - 1;
                    self.arrive_at_landmark();
                } else {
                    self.log("Not enough cash ($10) for the Barlow Toll Road. You must raft the Columbia!");
                }
            }
            "raft_columbia" => {
                let risk = self.rand_range(0, 99);
                if risk < 30 {
                    let lost = self.food.min(120);
                    self.food -= lost;
                    self.log(format!("Wild rapids on the Columbia! Lost {lost} lb of cargo, but reached Oregon City!"));
                }
                self.miles = TOTAL_MILES;
                self.next_landmark_idx = LANDMARKS.len() - 1;
                self.arrive_at_landmark();
            }
            "continue_after_grave" => self.mode = Mode::Trail,
            "open_scores" => {
                self.mode = Mode::Scores;
                return false;
            }
            "new_game" => *self = Self::new_title(),
            _ => return false,
        }
        true
    }

    fn render_view(&self) -> ScreenView {
        let anim_frames = if self.travel_pulse && matches!(self.mode, Mode::Trail) {
            4
        } else {
            0
        };
        let mut c = CanvasBuilder::new(anim_frames);
        c.birch_frame();
        self.draw_hud(&mut c);
        self.draw_diorama(&mut c);
        self.draw_story_card(&mut c);
        self.draw_bottom_bar(&mut c);

        ScreenView {
            title: "Oregon Trail".into(),
            subtitle: None,
            full_canvas: true,
            canvas: c.finish(),
            items: Vec::new(),
            actions: Vec::new(),
            page: 0,
            total_pages: 1,
        }
    }

    fn draw_hud(&self, c: &mut CanvasBuilder) {
        c.riveted_panel(34, 30, 1196, 148, PAPER);

        c.tactile_btn([52, 54, 104, 100], "← Apps", "__close_plugin__", false, 20);
        c.line(170, 44, 170, 164, 2, RULE);

        let is_title = matches!(self.mode, Mode::Title);
        let col1_top = if is_title {
            "Spring 1848".to_string()
        } else {
            format_1848_date(self.day_of_year)
        };
        let col1_mid = if is_title {
            "Choose Role".to_string()
        } else {
            format!("Cash: ${}", self.cash)
        };
        let col1_bot = if is_title {
            "Independence".to_string()
        } else {
            self.team_label()
        };

        c.icon(ICON_CALENDAR, 178, 46, 52, 52);
        c.text([236, 48, 134, 28], col1_top, "mono", 16, INK, "left");
        c.text([236, 78, 134, 30], col1_mid, "sans", 18, DARK, "left");
        c.text([178, 117, 192, 30], col1_bot, "mono", 15, MID, "left");
        c.line(376, 44, 376, 164, 2, RULE);

        let track_x = 390i16;
        let track_w = 248u16;
        let prog = ((u64::from(self.miles.min(TOTAL_MILES)) * u64::from(track_w - 52))
            / u64::from(TOTAL_MILES)) as i16;
        c.icon(ICON_WAGON, track_x + prog, 42, 52, 42);
        c.draw_progress_bar(track_x, 88, track_w, 16, self.miles, TOTAL_MILES);
        c.text(
            [track_x, 114, track_w as i16, 34],
            format!("{} / 2,040 mi", self.miles),
            "sans",
            20,
            INK,
            "center",
        );
        c.line(652, 44, 652, 164, 2, RULE);

        c.icon(ICON_PARTY, 662, 44, 54, 54);
        c.text(
            [720, 46, 156, 26],
            format!("PARTY {}/5", self.alive_count()),
            "mono",
            16,
            INK,
            "left",
        );
        c.text([720, 74, 156, 26], self.health_label(), "sans", 17, DARK, "left");
        for (i, m) in self.party.iter().take(5).enumerate() {
            let hx = 687 + (i as i16) * 40;
            c.draw_heart(hx, 128, m.alive, m.illness.is_some());
        }
        c.line(882, 44, 882, 164, 2, RULE);

        c.icon(ICON_CRATE, 908, 44, 58, 58);
        let food_str = if is_title {
            "--".to_string()
        } else {
            format!("{} lb", self.food)
        };
        c.text([886, 114, 102, 34], food_str, "sans", 20, INK, "center");
        c.line(992, 44, 992, 164, 2, RULE);

        c.icon(ICON_WHEEL, 1014, 44, 58, 58);
        c.text(
            [996, 114, 94, 34],
            format!("{}%", self.wagon_condition),
            "sans",
            20,
            INK,
            "center",
        );
        c.line(1094, 44, 1094, 164, 2, RULE);

        let w_icon = match self.weather.as_str() {
            "rain" => ICON_RAIN,
            "snow" => ICON_SNOW,
            _ => ICON_FAIR,
        };
        c.fill_rect(1113, 59, 104, 100, INK);
        c.fill_rect(1108, 54, 104, 100, PAPER);
        c.stroke_rect(1108, 54, 104, 100, 3, INK);
        c.icon(w_icon, 1138, 60, 44, 44);
        c.text([1114, 116, 92, 30], "Light", "sans", 18, INK, "center");
        c.hit("__quick_settings__", 1108, 54, 104, 100, "Light & Quick Settings");
    }

    fn draw_diorama(&self, c: &mut CanvasBuilder) {
        c.riveted_panel(DIORAMA_X - 6, DIORAMA_Y - 6, DIORAMA_W + 12, DIORAMA_H + 12, PAPER);

        if matches!(self.mode, Mode::Map) {
            self.draw_overland_map(c);
            return;
        }

        let biome_bg = match self.current_biome() {
            "prairie" => "bg_prairie.png",
            "plains" => "bg_plains.png",
            "mountains" => "bg_mountains.png",
            "canyon" => "bg_canyon.png",
            _ => "bg_valley.png",
        };

        match &self.mode {
            Mode::River { .. } | Mode::FinalFork => {
                c.blit_full("bg_river.png", DIORAMA_X, DIORAMA_Y, DIORAMA_W, DIORAMA_H);
                c.blit_full("wagon_river.png", DIORAMA_X + 370, DIORAMA_Y + 204, 430, 260);
            }
            Mode::Store { .. } => {
                c.blit_full("bg_fort.png", DIORAMA_X, DIORAMA_Y, DIORAMA_W, DIORAMA_H);
                self.draw_team_and_wagon(c, false);
            }
            Mode::Camp => {
                c.blit_full("bg_camp.png", DIORAMA_X, DIORAMA_Y, DIORAMA_W, DIORAMA_H);
                c.blit_sprite_anim("wagon_2f.png", (420, 260), (DIORAMA_X + 110, DIORAMA_Y + 216), 1, 0);
                c.blit_full("campfire.png", DIORAMA_X + 716, DIORAMA_Y + 324, 178, 168);
            }
            Mode::Grave { .. } | Mode::GameOver { .. } => {
                c.blit_full("bg_grave.png", DIORAMA_X, DIORAMA_Y, DIORAMA_W, DIORAMA_H);
            }
            Mode::Hunt { .. } => {
                c.blit_full(biome_bg, DIORAMA_X, DIORAMA_Y, DIORAMA_W, DIORAMA_H);
                for t in &self.hunt_targets {
                    if !t.alive {
                        continue;
                    }
                    c.blit_full(&t.asset, t.x, t.y, t.w, t.h);
                    let cx = t.x + (t.w / 2) as i16;
                    let cy = t.y + (t.h / 2) as i16;
                    c.circle(cx, cy, 24, PAPER, false, 4);
                    c.circle(cx, cy, 24, INK, false, 2);
                    c.line(cx - 32, cy, cx - 10, cy, 2, INK);
                    c.line(cx + 10, cy, cx + 32, cy, 2, INK);
                    c.line(cx, cy - 32, cx, cy - 10, 2, INK);
                    c.line(cx, cy + 10, cx, cy + 32, 2, INK);
                }
            }
            Mode::Victory { .. } => {
                c.blit_full("bg_valley.png", DIORAMA_X, DIORAMA_Y, DIORAMA_W, DIORAMA_H);
                self.draw_team_and_wagon(c, false);
            }
            _ => {
                let scroll = if self.travel_pulse { -22 } else { 0 };
                c.blit_bg_scroll(biome_bg, DIORAMA_X, DIORAMA_Y, DIORAMA_W, DIORAMA_H, scroll);
                self.draw_team_and_wagon(c, self.travel_pulse);
            }
        }

        self.draw_weather_fx(c);
        c.stroke_rect(DIORAMA_X, DIORAMA_Y, DIORAMA_W, DIORAMA_H, 3, INK);
    }

    fn draw_team_and_wagon(&self, c: &mut CanvasBuilder, animate: bool) {
        let frames = if animate { 4 } else { 1 };
        let w_frames = if animate { 2 } else { 1 };
        let bob = if animate { -2 } else { 0 };

        let team_asset = match self.active_team() {
            DraftTeam::Horses => "horses_4f.png",
            DraftTeam::Oxen => "oxen_4f.png",
        };

        c.blit_sprite_anim(
            team_asset,
            (336, 188),
            (DIORAMA_X + 224, DIORAMA_Y + 288),
            frames,
            0,
        );
        c.blit_sprite_anim(
            "wagon_2f.png",
            (420, 260),
            (DIORAMA_X + 506, DIORAMA_Y + 212),
            w_frames,
            bob,
        );
        if self.alive_count() >= 2 {
            c.blit_full("pioneer_walk.png", DIORAMA_X + 926, DIORAMA_Y + 308, 104, 176);
        }
    }

    fn draw_weather_fx(&self, c: &mut CanvasBuilder) {
        if matches!(self.mode, Mode::Camp | Mode::Map) {
            return;
        }
        match self.weather.as_str() {
            "rain" => {
                for i in 0..22i16 {
                    let rx = DIORAMA_X + 36 + (i * 53) % (DIORAMA_W as i16 - 60);
                    let ry = DIORAMA_Y + 20 + ((i * 89) % 340);
                    c.line(rx, ry, rx - 10, ry + 26, 2, DARK);
                }
            }
            "snow" => {
                for i in 0..26i16 {
                    let sx = DIORAMA_X + 28 + (i * 47) % (DIORAMA_W as i16 - 50);
                    let sy = DIORAMA_Y + 24 + ((i * 71) % 410);
                    c.circle(sx, sy, 4, DARK, true, 1);
                    c.circle(sx, sy, 2, PAPER, true, 1);
                }
            }
            _ => {}
        }
    }

    fn draw_overland_map(&self, c: &mut CanvasBuilder) {
        c.fill_rect(DIORAMA_X, DIORAMA_Y, DIORAMA_W, DIORAMA_H, PARCHMENT);
        c.stroke_rect(DIORAMA_X + 12, DIORAMA_Y + 12, DIORAMA_W - 24, DIORAMA_H - 24, 2, DARK);
        c.text(
            [DIORAMA_X + 24, DIORAMA_Y + 24, (DIORAMA_W - 48) as i16, 40],
            "OVERLAND EMIGRANT ROUTE · INDEPENDENCE TO OREGON CITY (2,040 MILES)",
            "mono",
            17,
            INK,
            "center",
        );

        let route_pts: [(i16, i16, &str, u32, bool); 9] = [
            (DIORAMA_X + 1070, DIORAMA_Y + 370, "Independence", 0, false),
            (DIORAMA_X + 940, DIORAMA_Y + 318, "Ft. Kearney", 304, true),
            (DIORAMA_X + 810, DIORAMA_Y + 278, "Chimney Rock", 554, false),
            (DIORAMA_X + 690, DIORAMA_Y + 260, "Ft. Laramie", 640, true),
            (DIORAMA_X + 550, DIORAMA_Y + 275, "South Pass", 932, false),
            (DIORAMA_X + 435, DIORAMA_Y + 235, "Ft. Hall", 1_352, false),
            (DIORAMA_X + 315, DIORAMA_Y + 215, "Snake River", 1_534, true),
            (DIORAMA_X + 205, DIORAMA_Y + 195, "The Dalles", 1_933, false),
            (DIORAMA_X + 102, DIORAMA_Y + 188, "Oregon City", 2_040, true),
        ];

        for pair in route_pts.windows(2) {
            let (x0, y0, _, m0, _) = pair[0];
            let (x1, y1, _, _, _) = pair[1];
            let col = if self.miles >= m0 { INK } else { MID };
            c.line(x0, y0, x1, y1, 4, col);
        }

        for &(px, py, label, mi, above) in &route_pts {
            let reached = self.miles >= mi;
            c.circle(px, py, 9, if reached { INK } else { PAPER }, true, 1);
            c.circle(px, py, 9, INK, false, 2);
            let ly = if above { py - 34 } else { py + 18 };
            c.text([px - 62, ly, 124, 22], label, "mono", 13, INK, "center");
        }

        let (wx, wy) = interp_route(&route_pts, self.miles);
        c.icon(ICON_WAGON, wx - 28, wy - 44, 56, 44);

        let graves = load_graves();
        for g in graves.iter().take(6) {
            let (gx, base_gy) = interp_route(&route_pts, g.miles);
            let gy = base_gy + 24;
            c.line(gx, gy - 8, gx, gy + 8, 2, DARK);
            c.line(gx - 5, gy - 3, gx + 5, gy - 3, 2, DARK);
        }

        c.text(
            [DIORAMA_X + 30, DIORAMA_Y + 462, (DIORAMA_W - 60) as i16, 32],
            format!(
                "Current Mile: {} · Next Stop: {} ({} mi) · Saved Trail Graves: {}",
                self.miles,
                self.next_landmark().name,
                self.miles_to_next(),
                graves.len()
            ),
            "sans",
            18,
            DARK,
            "center",
        );
        c.stroke_rect(DIORAMA_X, DIORAMA_Y, DIORAMA_W, DIORAMA_H, 3, INK);
    }

    fn draw_story_card(&self, c: &mut CanvasBuilder) {
        c.parchment_card(34, 744, 1196, 708);

        let (portrait_idx, headline, badge, body) = self.header_copy();
        c.portrait(portrait_idx, 56, 766, 196, 232);

        let badge_w = ((badge.chars().count() as u16) * 10 + 16).clamp(96, 310);
        let bx = 1208 - badge_w as i16;
        let title_w = (bx - 274 - 16).max(180) as u16;
        let headline_sz = if headline.chars().count() > 24 { 28u8 } else { 34u8 };
        let headline_y = if headline_sz < 34 { 771i16 } else { 768i16 };
        c.text([274, headline_y, title_w as i16, 46], headline, "display", headline_sz, INK, "left");
        c.text([bx, 780, badge_w as i16, 26], badge, "mono", 15, DARK, "right");
        c.line(274, 822, 1208, 822, 2, RULE);

        c.text_wrap([274, 834, 934, 168], body, ("serif", 23, DARK, "left"), 5);
        c.line(56, 1014, 1208, 1014, 2, RULE);

        self.draw_stage_controls(c);
    }

    fn header_copy(&self) -> (u16, String, String, String) {
        match &self.mode {
            Mode::Title => (
                PORTRAIT_LEADER,
                "THE OREGON TRAIL · 1848".into(),
                "2,040 MILES".into(),
                "Outfit a Conestoga prairie schooner in Independence, Missouri and lead five pioneers across rivers, buffalo plains, the Rockies, and Snake River canyon to Oregon City. Choose your profession below to begin.".into(),
            ),
            Mode::Month => (
                PORTRAIT_WOMAN,
                "CHOOSE DEPARTURE MONTH".into(),
                format!("LEADER: {}", self.party[0].name.to_ascii_uppercase()),
                format!(
                    "Starting as {} with ${}. Leave too early and prairie grass is sparse; leave too late and autumn blizzards trap wagons in the Blue Mountains.",
                    self.profession.label(),
                    self.cash
                ),
            ),
            Mode::Store { fort_idx, price_pct } => {
                let lm = &LANDMARKS[*fort_idx];
                (
                    PORTRAIT_TRADER,
                    if *fort_idx == 0 {
                        "MATT'S GENERAL STORE".into()
                    } else {
                        format!("{} TRADING POST", lm.name.to_ascii_uppercase())
                    },
                    format!("CASH ${} · {}%", self.cash, price_pct),
                    format!(
                        "{} Buy Yoked Oxen (tougher in rivers and passes) or Draft Horses (faster daily speed) and watch your live team swap on the trail!",
                        lm.local_tip
                    ),
                )
            }
            Mode::Trail => {
                let next = self.next_landmark();
                let top_log = self.journal.first().cloned().unwrap_or_default();
                (
                    if self.any_sick() { PORTRAIT_DOCTOR } else { PORTRAIT_LEADER },
                    format!("ROAD TO {}", next.name.to_ascii_uppercase()),
                    format!("NEXT: {} MI", self.miles_to_next()),
                    format!("{top_log} {}", next.note),
                )
            }
            Mode::Event => self.event_header_copy(),
            Mode::River {
                landmark_idx,
                depth_tenths,
                width_ft,
                ..
            } => {
                let lm = &LANDMARKS[*landmark_idx];
                (
                    PORTRAIT_FERRYMAN,
                    lm.name.to_ascii_uppercase(),
                    format!("{}.{} FT · {} FT WIDE", depth_tenths / 10, depth_tenths % 10, width_ft),
                    format!(
                        "{} {} Current depth is {}.{} ft (safe fording below 3.0 ft).",
                        lm.note,
                        lm.local_tip,
                        depth_tenths / 10,
                        depth_tenths % 10
                    ),
                )
            }
            Mode::Fork { landmark_idx } => {
                let lm = &LANDMARKS[*landmark_idx];
                (
                    PORTRAIT_LEADER,
                    format!("TRAIL FORK: {}", lm.name.to_ascii_uppercase()),
                    format!("MILE {}", self.miles),
                    format!("{} {}", lm.note, lm.local_tip),
                )
            }
            Mode::FinalFork => (
                PORTRAIT_FERRYMAN,
                "THE DALLES · FINAL STRETCH".into(),
                "107 MI TO OREGON".into(),
                "The open wagon road ends at the Columbia gorge. Pay $10 to drive over Sam Barlow's timber toll road, or lash your wagon to a log raft and run the Columbia River rapids for free.".into(),
            ),
            Mode::Camp => (
                PORTRAIT_WOMAN,
                "PRAIRIE CAMPFIRE REST".into(),
                format!("PARTY {}/5 · {}", self.alive_count(), self.health_label()),
                "A warm fire and full rations mend exhaustion and break trail fevers. Choose how long to rest before breaking camp and rolling west.".into(),
            ),
            Mode::Hunt {
                shots_left,
                meat_hauled,
                last_msg,
            } => (
                PORTRAIT_LEADER,
                "FRONTIER HUNTING GROUNDS".into(),
                format!("AMMO {} · {}/100 LB", self.ammo, meat_hauled),
                format!("{last_msg} Shots remaining: {shots_left}."),
            ),
            Mode::Supplies => (
                PORTRAIT_TRADER,
                "WAGON MANIFEST & PARTY".into(),
                format!("CASH ${} · {} OX / {} H", self.cash, self.oxen, self.horses),
                format!(
                    "Review provisions, spare parts, and pioneer health. Active hitch: {}. Own both Oxen and Horses to swap teams anytime.",
                    self.team_label()
                ),
            ),
            Mode::Map => (
                PORTRAIT_LEADER,
                "OVERLAND TRAIL MAP".into(),
                format!("{} / 2,040 MI", self.miles),
                format!(
                    "Next landmark: {} ({} mi ahead). Current biome: {}. Use the route overview above and inspect upcoming stops below.",
                    self.next_landmark().name,
                    self.miles_to_next(),
                    self.current_biome().to_ascii_uppercase()
                ),
            ),
            Mode::Grave {
                member_name,
                cause,
                epitaph_saved,
            } => (
                PORTRAIT_HAZARD,
                format!("IN MEMORIAM: {}", member_name.to_ascii_uppercase()),
                format!("MILE {}", self.miles),
                if *epitaph_saved {
                    format!("{member_name} rests beneath the prairie sod after {cause}. Your carved marker is saved for future journeys.")
                } else {
                    format!("{member_name} perished of {cause} on {} at mile {}. Carve a custom epitaph onto the wooden marker or press west.", format_1848_date(self.day_of_year), self.miles)
                },
            ),
            Mode::Victory { final_score } => (
                PORTRAIT_LEADER,
                "WELCOME TO OREGON CITY!".into(),
                format!("SCORE: {final_score}"),
                format!(
                    "You brought {} of 5 pioneers safely across 2,040 miles into the green Willamette Valley beneath Mount Hood on {}! Recorded in the Hall of Fame.",
                    self.alive_count(),
                    format_1848_date(self.day_of_year)
                ),
            ),
            Mode::GameOver { reason } => (
                PORTRAIT_HAZARD,
                "JOURNEY ENDED ON THE TRAIL".into(),
                format!("MILE {}", self.miles),
                reason.clone(),
            ),
            Mode::Scores => (
                PORTRAIT_LEADER,
                "OREGON TRAIL HALL OF FAME".into(),
                "1848 LEDGER".into(),
                "Top wagon leaders who reached Willamette Valley, Oregon. Higher difficulty professions multiply your final score up to 3x.".into(),
            ),
        }
    }

    fn event_header_copy(&self) -> (u16, String, String, String) {
        match self.active_event.as_ref() {
            Some(TrailEvent::BrokenPart { part }) => (
                PORTRAIT_HAZARD,
                format!("BROKEN WAGON {}!", part.to_ascii_uppercase()),
                "HAZARD EVENT".into(),
                format!("A deep boulder rut cracked your wagon {part} with a loud timber snap! Decide whether to fit a spare part or spend two days crafting an oak splint."),
            ),
            Some(TrailEvent::IllnessStrike { member_idx, illness }) => {
                let nm = self.party.get(*member_idx).map_or("A pioneer", |m| m.name.as_str());
                (
                    PORTRAIT_DOCTOR,
                    format!("{nm} HAS {}!", illness.to_ascii_uppercase()),
                    "MEDICAL ALERT".into(),
                    format!("{nm} collapsed with {illness} after a hard stretch of trail. Stopping to camp and brew tea breaks fever fast, while pushing onward risks a roadside grave."),
                )
            }
            Some(TrailEvent::AlkaliWater) => (
                PORTRAIT_DOCTOR,
                "BAD ALKALI WATER HOLE".into(),
                "WATER HAZARD".into(),
                "The creek bed smells of sulfur and white alkali crust lines the bank. Boiling and filtering water takes a full day, while drinking straight risks severe dysentery.".into(),
            ),
            Some(TrailEvent::WildBerries) => (
                PORTRAIT_WOMAN,
                "WILD BERRY THICKET".into(),
                "FORTUNE".into(),
                "Clara spots heavy clusters of wild serviceberries and prairie plums thriving along a shaded gulch beside the trail. Worth an afternoon's foraging!".into(),
            ),
            Some(TrailEvent::PassingTrader { offer_qty, ask_qty, .. }) => (
                PORTRAIT_TRADER,
                "EASTBOUND EMIGRANT TRADER".into(),
                "TRAIL BARTER".into(),
                format!("A weathered freight wagon halts beside you. The driver offers {offer_qty} lb of salted pork and flour in exchange for {ask_qty} set of winter clothing (you have {}).", self.clothes),
            ),
            Some(TrailEvent::MidnightThief) => (
                PORTRAIT_HAZARD,
                "MIDNIGHT PROWLER IN CAMP!".into(),
                "AMBUSH".into(),
                "Hooves crunch in the dark outside your wagon bed as a shadowy figure cuts at your provision ropes. Fire a warning shot or keep quiet inside the canvas bonnet.".into(),
            ),
            Some(TrailEvent::RoadsideGrave { name, epitaph, date }) => (
                PORTRAIT_HAZARD,
                format!("ROADSIDE GRAVE: {}", name.to_ascii_uppercase()),
                date.clone(),
                format!("You pass a weathered trail marker from an earlier expedition: \"{epitaph}\""),
            ),
            None => (
                PORTRAIT_LEADER,
                "ON THE OREGON TRAIL".into(),
                format!("MILE {}", self.miles),
                "The trail stretches west toward Oregon.".into(),
            ),
        }
    }

    fn draw_stage_controls(&self, c: &mut CanvasBuilder) {
        match &self.mode {
            Mode::Title => {
                c.choice_card(ChoiceCardSpec {
                    x: 56,
                    y: 1028,
                    w: 1152,
                    h: 126,
                    title: "Be a Banker from Boston",
                    desc: "Start with $1,600 in gold coin to outfit a lavish wagon and full draft team. 1x final score multiplier.",
                    tag: Some("$1,600 · 1X SCORE"),
                    cta_label: "CHOOSE →",
                    action_id: "prof:banker",
                    enabled: true,
                    max_lines: 2,
                });
                c.choice_card(ChoiceCardSpec {
                    x: 56,
                    y: 1166,
                    w: 1152,
                    h: 126,
                    title: "Be a Carpenter from Ohio",
                    desc: "Balanced $800 frontier purse with enough funds for horses or oxen and spare axles. 2x final score multiplier.",
                    tag: Some("$800 · 2X SCORE"),
                    cta_label: "CHOOSE →",
                    action_id: "prof:carpenter",
                    enabled: true,
                    max_lines: 2,
                });
                c.choice_card(ChoiceCardSpec {
                    x: 56,
                    y: 1304,
                    w: 1152,
                    h: 126,
                    title: "Be a Farmer from Illinois",
                    desc: "Tight $400 starting budget requiring sharp hunting and trading to survive the Rockies. 3x final score multiplier.",
                    tag: Some("$400 · 3X SCORE"),
                    cta_label: "CHOOSE →",
                    action_id: "prof:farmer",
                    enabled: true,
                    max_lines: 2,
                });
            }
            Mode::Month => {
                let months = [
                    ("March 1848", "Early spring mud and thin prairie grass, but generous margin before autumn mountain snows.", "EARLY", "LEAVE MAR →", "month:mar"),
                    ("April 1848", "Ideal balanced spring grass and steady river depth. Recommended for first journeys west.", "RECOMMENDED", "LEAVE APR →", "month:apr"),
                    ("May 1848", "Lush green prairie feed and warm skies, though Rocky Mountain passes run late in fall.", "LUSH GRASS", "LEAVE MAY →", "month:may"),
                    ("June 1848", "Fast dry roads at first, but high danger of early Blue Mountain blizzards before Oregon.", "BLIZZARD RISK", "LEAVE JUN →", "month:jun"),
                ];
                for (i, (title, desc, tag, cta, act)) in months.iter().enumerate() {
                    let col = (i % 2) as i16;
                    let row = (i / 2) as i16;
                    c.choice_card(ChoiceCardSpec {
                        x: 56 + col * 584,
                        y: 1044 + row * 194,
                        w: 568,
                        h: 176,
                        title,
                        desc,
                        tag: Some(tag),
                        cta_label: cta,
                        action_id: act,
                        enabled: true,
                        max_lines: 2,
                    });
                }
            }
            Mode::Store { price_pct, .. } => {
                for (i, &(id, name, desc, base_price, _)) in STORE_ITEMS.iter().enumerate() {
                    let price = ((base_price * price_pct) + 50) / 100;
                    let owned = match id {
                        "oxen" => self.oxen,
                        "horses" => self.horses,
                        "food" => self.food,
                        "clothes" => self.clothes,
                        "ammo" => self.ammo,
                        "wheel" => self.wheels,
                        "axle" => self.axles,
                        _ => self.tongues,
                    };
                    let affordable = self.cash >= price;
                    let col = (i % 2) as i16;
                    let row = (i / 2) as i16;
                    let tag = format!("OWN {owned}");
                    let cta = if affordable {
                        format!("BUY ${price}")
                    } else {
                        format!("NEED ${price}")
                    };
                    let act = if affordable {
                        format!("buy:{id}")
                    } else {
                        String::new()
                    };
                    c.choice_card(ChoiceCardSpec {
                        x: 56 + col * 584,
                        y: 1028 + row * 102,
                        w: 568,
                        h: 92,
                        title: name,
                        desc,
                        tag: Some(&tag),
                        cta_label: &cta,
                        action_id: &act,
                        enabled: affordable,
                        max_lines: 1,
                    });
                }
            }
            Mode::Trail => {
                c.text([56, centered_y(1028, 58, 18), 124, 32], "PACE", "mono", 18, DARK, "left");
                c.toggle_btn([188, 1028, 332, 58], "Steady (15 mi)", "pace:steady", self.pace == Pace::Steady, 18);
                c.toggle_btn([532, 1028, 332, 58], "Strenuous (21 mi)", "pace:strenuous", self.pace == Pace::Strenuous, 18);
                c.toggle_btn([876, 1028, 332, 58], "Grueling (27 mi)", "pace:grueling", self.pace == Pace::Grueling, 18);

                c.text([56, centered_y(1100, 58, 18), 124, 32], "RATIONS", "mono", 18, DARK, "left");
                c.toggle_btn([188, 1100, 332, 58], "Filling (3 lb)", "rations:filling", self.rations == Rations::Filling, 18);
                c.toggle_btn([532, 1100, 332, 58], "Meager (2 lb)", "rations:meager", self.rations == Rations::Meager, 18);
                c.toggle_btn([876, 1100, 332, 58], "Bare Bones (1 lb)", "rations:bare", self.rations == Rations::BareBones, 18);

                c.line(56, 1176, 1208, 1176, 1, RULE);
                c.text([56, 1184, 340, 24], "PIONEER TRAIL JOURNAL", "mono", 15, MID, "left");
                let log_body = if self.journal.len() > 1 {
                    self.journal
                        .iter()
                        .skip(1)
                        .take(3)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    self.journal
                        .iter()
                        .take(3)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                c.text_wrap([56, 1212, 1152, 124], log_body, ("serif", 19, DARK, "left"), 5);
                c.line(56, 1352, 1208, 1352, 1, RULE);

                if self.oxen > 0 && self.horses > 0 {
                    c.tactile_btn([56, 1366, 568, 66], "Barter with Passing Wagons →", "open_barter", false, 20);
                    let next_team = match self.active_team() {
                        DraftTeam::Horses => "Switch Hitch to Oxen",
                        DraftTeam::Oxen => "Switch Hitch to Draft Horses",
                    };
                    c.tactile_btn([640, 1366, 568, 66], next_team, "toggle_hitch", false, 20);
                } else {
                    c.tactile_btn([56, 1366, 1152, 66], "Barter with Passing Wagons →", "open_barter", false, 20);
                }
            }
            Mode::Event => self.draw_event_choices(c),
            Mode::River {
                depth_tenths,
                ferry_cost,
                ..
            } => {
                c.text(
                    [56, centered_y(1031, 18, 16), 544, 26],
                    format!("RIVER DEPTH: {}.{} FT (SAFE FORD <= 3.0 FT)", depth_tenths / 10, depth_tenths % 10),
                    "mono",
                    16,
                    INK,
                    "left",
                );
                c.draw_progress_bar(612, 1031, 596, 18, (*depth_tenths).min(70), 70);
                let ford_tag = if *depth_tenths <= 30 { "SAFE · FREE" } else { "SWAMP RISK · FREE" };
                let can_ferry = self.cash >= *ferry_cost;
                let ferry_cta = if can_ferry {
                    format!("FERRY ${ferry_cost} →")
                } else {
                    format!("NEED ${ferry_cost}")
                };
                c.choice_card(ChoiceCardSpec {
                    x: 56,
                    y: 1064,
                    w: 568,
                    h: 176,
                    title: "Ford the River",
                    desc: "Drive your draft team straight across the riverbed. Safe below 3.0 ft; deeper water risks cargo or animals.",
                    tag: Some(ford_tag),
                    cta_label: "FORD →",
                    action_id: "river:ford",
                    enabled: true,
                    max_lines: 2,
                });
                c.choice_card(ChoiceCardSpec {
                    x: 640,
                    y: 1064,
                    w: 568,
                    h: 176,
                    title: "Caulk & Float Across",
                    desc: "Pitch the wagon box with tar and swim your animals across deep water. Moderate risk in fast rapids.",
                    tag: Some("MOD RISK · FREE"),
                    cta_label: "CAULK →",
                    action_id: "river:caulk",
                    enabled: true,
                    max_lines: 2,
                });
                c.choice_card(ChoiceCardSpec {
                    x: 56,
                    y: 1254,
                    w: 568,
                    h: 176,
                    title: "Hire the River Ferry",
                    desc: &format!("Cross dry and steady with local frontier boatmen. Cash on hand: ${}.", self.cash),
                    tag: Some("SAFEST"),
                    cta_label: &ferry_cta,
                    action_id: if can_ferry { "river:ferry" } else { "" },
                    enabled: can_ferry,
                    max_lines: 2,
                });
                c.choice_card(ChoiceCardSpec {
                    x: 640,
                    y: 1254,
                    w: 568,
                    h: 176,
                    title: "Wait 1 Day on the Bank",
                    desc: "Camp by the crossing and wait for spring snowmelt or storm runoff to recede before fording.",
                    tag: Some("-1 DAY RATIONS"),
                    cta_label: "WAIT 1D →",
                    action_id: "river:wait",
                    enabled: true,
                    max_lines: 2,
                });
            }
            Mode::Fork { landmark_idx } => {
                if let LandmarkKind::Fork {
                    opt_a_label,
                    opt_a_desc,
                    opt_b_label,
                    opt_b_desc,
                    ..
                } = LANDMARKS[*landmark_idx].kind
                {
                    c.choice_card(ChoiceCardSpec {
                        x: 56,
                        y: 1060,
                        w: 1152,
                        h: 156,
                        title: opt_a_label,
                        desc: opt_a_desc,
                        tag: Some("ROUTE A · RESUPPLY"),
                        cta_label: "TAKE ROUTE A →",
                        action_id: "fork_a",
                        enabled: true,
                        max_lines: 3,
                    });
                    c.choice_card(ChoiceCardSpec {
                        x: 56,
                        y: 1240,
                        w: 1152,
                        h: 156,
                        title: opt_b_label,
                        desc: opt_b_desc,
                        tag: Some("ROUTE B · SHORTCUT"),
                        cta_label: "TAKE ROUTE B →",
                        action_id: "fork_b",
                        enabled: true,
                        max_lines: 3,
                    });
                }
            }
            Mode::FinalFork => {
                let can_toll = self.cash >= 10;
                c.choice_card(ChoiceCardSpec {
                    x: 56,
                    y: 1060,
                    w: 1152,
                    h: 156,
                    title: "Drive Sam Barlow's Toll Road ($10)",
                    desc: &format!("A carved timber wagon track curving south around Mount Hood straight to Oregon City. Cash available: ${}.", self.cash),
                    tag: Some("SAFE · $10 TOLL"),
                    cta_label: if can_toll { "PAY $10 →" } else { "NEED $10" },
                    action_id: if can_toll { "barlow_toll" } else { "" },
                    enabled: can_toll,
                    max_lines: 3,
                });
                c.choice_card(ChoiceCardSpec {
                    x: 56,
                    y: 1240,
                    w: 1152,
                    h: 156,
                    title: "Raft Down the Columbia River",
                    desc: "Lash your wagon onto cedar logs and run the gorge rapids for free. Fast arrival, but hidden rocks can sweep away cargo.",
                    tag: Some("FREE · RAPIDS RISK"),
                    cta_label: "RAFT FREE →",
                    action_id: "raft_columbia",
                    enabled: true,
                    max_lines: 3,
                });
            }
            Mode::Hunt {
                shots_left,
                meat_hauled,
                ..
            } => {
                c.text(
                    [56, centered_y(1031, 18, 16), 508, 26],
                    format!("WAGON CARRY HAUL: {meat_hauled} / 100 LB"),
                    "mono",
                    16,
                    INK,
                    "left",
                );
                c.draw_progress_bar(580, 1031, 628, 18, *meat_hauled, 100);
                for (i, t) in self.hunt_targets.iter().take(4).enumerate() {
                    let col = (i % 2) as i16;
                    let row = (i / 2) as i16;
                    let can_fire = t.alive && *shots_left > 0 && self.ammo >= t.ammo_cost;
                    let tag = if !t.alive {
                        "BAGGED".into()
                    } else {
                        format!("{}% · {} AMMO", t.hit_pct, t.ammo_cost)
                    };
                    let cta = if !t.alive {
                        "✓ BAGGED"
                    } else if *shots_left == 0 {
                        "NO SHOTS"
                    } else if self.ammo < t.ammo_cost {
                        "NO AMMO"
                    } else {
                        "FIRE!"
                    };
                    let shoot_act = if can_fire {
                        format!("shoot:{}", t.id)
                    } else {
                        String::new()
                    };
                    c.choice_card(ChoiceCardSpec {
                        x: 56 + col * 584,
                        y: 1068 + row * 184,
                        w: 568,
                        h: 170,
                        title: &t.species,
                        desc: &format!("Yields ~{} lb fresh meat. Tap the animal in the scene above or tap here to fire.", t.meat_lb),
                        tag: Some(&tag),
                        cta_label: cta,
                        action_id: &shoot_act,
                        enabled: can_fire,
                        max_lines: 2,
                    });
                }
            }
            Mode::Camp => {
                for (i, m) in self.party.iter().enumerate() {
                    let ry = 1034 + (i as i16) * 59;
                    c.text([56, centered_y(ry + 4, 20, 22), 244, 34], &m.name, "serif", 22, INK, "left");
                    let status = if !m.alive {
                        "PERISHED".into()
                    } else if let Some(ill) = &m.illness {
                        format!("SICK: {ill}")
                    } else {
                        format!("HEALTH {}%", m.hp)
                    };
                    c.text(
                        [310, centered_y(ry + 4, 20, 16), 288, 28],
                        status,
                        "mono",
                        16,
                        if m.illness.is_some() { INK } else { MID },
                        "left",
                    );
                    c.draw_progress_bar(610, ry + 4, 598, 20, m.hp.max(0) as u32, 100);
                    if i < 4 {
                        c.line(56, ry + 44, 1208, ry + 44, 1, RULE);
                    }
                }
                c.tactile_btn([56, 1344, 372, 82], "Rest 1 Day (+Health)", "rest_1", false, 20);
                c.tactile_btn([446, 1344, 372, 82], "Rest 3 Days (Heal Sick)", "rest_3", false, 20);
                c.tactile_btn([836, 1344, 372, 82], "Break Camp →", "break_camp", true, 21);
            }
            Mode::Supplies => {
                let stats = [
                    ("Draft Oxen", format!("{} head", self.oxen)),
                    ("Draft Horses", format!("{} head", self.horses)),
                    ("Provisions", format!("{} lb food", self.food)),
                    ("Winter Clothes", format!("{} sets", self.clothes)),
                    ("Rifle Ammo", format!("{} bullets", self.ammo)),
                    ("Spare Parts", format!("{}W / {}A / {}T", self.wheels, self.axles, self.tongues)),
                    ("Cash Purse", format!("${}", self.cash)),
                    ("Wagon Condition", format!("{}%", self.wagon_condition)),
                ];
                for (i, (k, v)) in stats.iter().enumerate() {
                    let col = (i % 2) as i16;
                    let row = (i / 2) as i16;
                    let bx = 56 + col * 584;
                    let by = 1032 + row * 74;
                    c.text([bx + 8, by + 16, 272, 34], *k, "serif", 22, DARK, "left");
                    c.text([bx + 288, by + 17, 272, 34], v.clone(), "mono", 20, INK, "right");
                    c.line(bx, by + 62, bx + 568, by + 62, 1, RULE);
                }
                if self.oxen > 0 && self.horses > 0 {
                    c.tactile_btn([56, 1352, 568, 76], "Swap Active Hitch (Oxen / Horses)", "toggle_hitch", false, 20);
                    c.tactile_btn([640, 1352, 568, 76], "Return to Trail →", "back_trail", true, 21);
                } else {
                    c.tactile_btn([56, 1352, 1152, 76], "Return to Trail →", "back_trail", true, 22);
                }
            }
            Mode::Map => {
                let start = self.map_page * 6;
                for (row, lm) in LANDMARKS.iter().skip(start).take(6).enumerate() {
                    let y = 1028 + (row as i16) * 50;
                    let reached = self.miles >= lm.miles;
                    if row % 2 == 0 {
                        c.fill_rect(56, y, 1152, 50, PARCHMENT);
                    }
                    c.line(56, y + 50, 1208, y + 50, 1, RULE);
                    let title = if reached {
                        format!("✓ {}", lm.name)
                    } else {
                        lm.name.to_string()
                    };
                    c.text([70, centered_y(y, 50, 20), 316, 28], title, "serif", 20, if reached { INK } else { DARK }, "left");
                    c.text([398, centered_y(y, 50, 16), 684, 26], lm.note, "sans", 16, DARK, "left");
                    c.text([1094, centered_y(y, 50, 16), 100, 26], format!("{} mi", lm.miles), "mono", 16, INK, "right");
                }
                if self.map_page > 0 {
                    c.tactile_btn([56, 1360, 260, 68], "← Earlier", "map_prev", false, 19);
                } else {
                    c.disabled_strip([56, 1360, 260, 68], "START OF ROUTE", 15);
                }
                if (self.map_page + 1) * 6 < LANDMARKS.len() {
                    c.tactile_btn([336, 1360, 260, 68], "Further West →", "map_next", false, 19);
                } else {
                    c.disabled_strip([336, 1360, 260, 68], "OREGON CITY END", 15);
                }
                c.tactile_btn([616, 1360, 592, 68], "Return to Trail →", "back_trail", true, 21);
            }
            Mode::Grave { epitaph_saved, .. } => {
                if !*epitaph_saved {
                    c.choice_card(ChoiceCardSpec {
                        x: 56,
                        y: 1149,
                        w: 1152,
                        h: 160,
                        title: "Carve a Custom Epitaph on the Trail Marker",
                        desc: "Opens the touch keyboard to inscribe your remembrance. Future wagon parties passing this mile will read your carved epitaph.",
                        tag: Some("SAVED TO TRAIL"),
                        cta_label: "CARVE →",
                        action_id: "__search__:save_epitaph",
                        enabled: true,
                        max_lines: 3,
                    });
                } else {
                    c.text_wrap(
                        [72, 1170, 1120, 120],
                        "Your carved wooden trail marker now stands beside the emigrant road for future wagon trains to discover.",
                        ("serif", 24, DARK, "center"),
                        3,
                    );
                }
            }
            Mode::Victory { final_score } => {
                let rows = [
                    ("Final Score", format!("{final_score} pts ({} {}x)", self.profession.label(), self.profession.multiplier())),
                    ("Pioneers Arrived", format!("{} of 5 safe in Oregon City", self.alive_count())),
                    ("Remaining Provisions", format!("{} lb food · ${} cash", self.food, self.cash)),
                    ("Active Draft Team", self.team_label()),
                ];
                for (i, (k, v)) in rows.iter().enumerate() {
                    let y = 1060 + (i as i16) * 86;
                    c.text([56, y + 20, 360, 36], *k, "serif", 24, DARK, "left");
                    c.text([424, y + 22, 784, 36], v.clone(), "mono", 21, INK, "right");
                    c.line(56, y + 74, 1208, y + 74, 1, RULE);
                }
            }
            Mode::GameOver { .. } => {
                let rows = [
                    ("Distance Reached", format!("{} of 2,040 miles west", self.miles)),
                    ("Final Date", format_1848_date(self.day_of_year)),
                    ("Next Landmark", self.next_landmark().name.to_string()),
                    ("Profession", format!("{} ({}x multiplier)", self.profession.label(), self.profession.multiplier())),
                ];
                for (i, (k, v)) in rows.iter().enumerate() {
                    let y = 1060 + (i as i16) * 86;
                    c.text([56, y + 20, 360, 36], *k, "serif", 24, DARK, "left");
                    c.text([424, y + 22, 784, 36], v.clone(), "mono", 21, INK, "right");
                    c.line(56, y + 74, 1208, y + 74, 1, RULE);
                }
            }
            Mode::Scores => {
                let scores = load_scores();
                if scores.is_empty() {
                    c.text_wrap(
                        [72, 1170, 1120, 120],
                        "No wagon parties have reached Willamette Valley yet. Start a journey below to become the first pioneer recorded in the 1848 Oregon City ledger!",
                        ("serif", 24, DARK, "center"),
                        3,
                    );
                } else {
                    for (i, s) in scores.iter().take(6).enumerate() {
                        let y = 1036 + (i as i16) * 60;
                        if i % 2 == 0 {
                            c.fill_rect(56, y, 1152, 60, PARCHMENT);
                        }
                        c.line(56, y + 60, 1208, y + 60, 1, RULE);
                        c.text([72, centered_y(y, 60, 22), 340, 32], format!("#{} {}", i + 1, s.leader), "serif", 22, INK, "left");
                        c.text([424, centered_y(y, 60, 17), 510, 28], format!("{} · {}/5 · {}", s.profession, s.survivors, s.date), "sans", 17, DARK, "left");
                        c.text([946, centered_y(y, 60, 20), 246, 30], format!("{} pts", s.score), "mono", 20, INK, "right");
                    }
                }
            }
        }
    }

    fn draw_event_choices(&self, c: &mut CanvasBuilder) {
        match self.active_event.as_ref() {
            Some(TrailEvent::BrokenPart { part }) => {
                let has_spare = match part.as_str() {
                    "Wheel" => self.wheels > 0,
                    "Axle" => self.axles > 0,
                    _ => self.tongues > 0,
                };
                c.choice_card(ChoiceCardSpec {
                    x: 56,
                    y: 1060,
                    w: 1152,
                    h: 156,
                    title: &format!("Fit Your Spare Wagon {part}"),
                    desc: if has_spare {
                        "Swap in your spare timber part right on the trail and roll west immediately with restored wagon condition."
                    } else {
                        "You carry no spare of this part in the wagon box. Patch the break below instead."
                    },
                    tag: Some(if has_spare { "0 DAYS · SAFE" } else { "0 IN STOCK" }),
                    cta_label: if has_spare { "FIT SPARE →" } else { "NO SPARE" },
                    action_id: if has_spare { "event:use_spare" } else { "" },
                    enabled: has_spare,
                    max_lines: 3,
                });
                c.choice_card(ChoiceCardSpec {
                    x: 56,
                    y: 1240,
                    w: 1152,
                    h: 156,
                    title: &format!("Halt 2 Days to Splint & Patch the {part}"),
                    desc: "Keep your spare parts intact and lash the cracked timber with rawhide and iron hoops. 78% chance of a solid repair.",
                    tag: Some("2 DAYS · 78% ODDS"),
                    cta_label: "PATCH 2D →",
                    action_id: "event:patch",
                    enabled: true,
                    max_lines: 3,
                });
            }
            Some(TrailEvent::IllnessStrike { .. }) => {
                c.choice_card(ChoiceCardSpec {
                    x: 56,
                    y: 1060,
                    w: 1152,
                    h: 156,
                    title: "Make Camp for 2 Days & Tend the Sick",
                    desc: "Boil clean water, brew willow bark tea, and rest the team. High chance of full recovery at the cost of 2 days rations.",
                    tag: Some("2 DAYS · FULL HEAL"),
                    cta_label: "TEND SICK →",
                    action_id: "event:tend",
                    enabled: true,
                    max_lines: 3,
                });
                c.choice_card(ChoiceCardSpec {
                    x: 56,
                    y: 1240,
                    w: 1152,
                    h: 156,
                    title: "Keep Rolling West Despite the Fever",
                    desc: "Stay on schedule ahead of mountain winter, but the sick traveler will keep losing health until you rest.",
                    tag: Some("0 DAYS · HIGH RISK"),
                    cta_label: "ROLL ON →",
                    action_id: "event:push",
                    enabled: true,
                    max_lines: 3,
                });
            }
            Some(TrailEvent::AlkaliWater) => {
                c.choice_card(ChoiceCardSpec {
                    x: 56,
                    y: 1060,
                    w: 1152,
                    h: 156,
                    title: "Spend 1 Day Boiling & Filtering Water",
                    desc: "Fill every keg cleanly without risking dysentery or cholera. Costs one day of trail rations.",
                    tag: Some("1 DAY · SAFE"),
                    cta_label: "BOIL 1D →",
                    action_id: "event:boil",
                    enabled: true,
                    max_lines: 3,
                });
                c.choice_card(ChoiceCardSpec {
                    x: 56,
                    y: 1240,
                    w: 1152,
                    h: 156,
                    title: "Drink Quickly & Push Onward",
                    desc: "Lose no time on the road, but nearly half of wagon parties drinking alkali water contract dysentery.",
                    tag: Some("0 DAYS · 48% ILLNESS"),
                    cta_label: "DRINK →",
                    action_id: "event:drink",
                    enabled: true,
                    max_lines: 3,
                });
            }
            Some(TrailEvent::WildBerries) => {
                c.choice_card(ChoiceCardSpec {
                    x: 56,
                    y: 1060,
                    w: 1152,
                    h: 156,
                    title: "Forage the Berry Thicket",
                    desc: "Fill buckets with sweet serviceberries and wild plums (+28 to 48 lb fresh provisions at zero cost).",
                    tag: Some("+28-48 LB FOOD"),
                    cta_label: "FORAGE →",
                    action_id: "event:forage",
                    enabled: true,
                    max_lines: 3,
                });
                c.choice_card(ChoiceCardSpec {
                    x: 56,
                    y: 1240,
                    w: 1152,
                    h: 156,
                    title: "Leave the Thicket & Hold Pace",
                    desc: "Stay focused on the wagon ruts and save your daylight.",
                    tag: Some("SAFE · 0 TIME"),
                    cta_label: "SKIP →",
                    action_id: "event:skip",
                    enabled: true,
                    max_lines: 3,
                });
            }
            Some(TrailEvent::PassingTrader { offer_qty, ask_qty, .. }) => {
                let can_trade = self.clothes >= *ask_qty;
                c.choice_card(ChoiceCardSpec {
                    x: 56,
                    y: 1060,
                    w: 1152,
                    h: 156,
                    title: &format!("Trade {ask_qty} Winter Outfit for {offer_qty} lb Food"),
                    desc: &format!("Swap {ask_qty} set of clothes (you carry {}) for {offer_qty} lb of salted pork and flour.", self.clothes),
                    tag: Some(&format!("+{offer_qty} LB FOOD")),
                    cta_label: if can_trade { "TRADE →" } else { "NO CLOTHES" },
                    action_id: if can_trade { "event:accept_trade" } else { "" },
                    enabled: can_trade,
                    max_lines: 3,
                });
                c.choice_card(ChoiceCardSpec {
                    x: 56,
                    y: 1240,
                    w: 1152,
                    h: 156,
                    title: "Decline Trade & Roll West",
                    desc: "Keep your warm coats for the Rockies and bid the eastbound wagon farewell.",
                    tag: Some("KEEP CLOTHES"),
                    cta_label: "DECLINE →",
                    action_id: "event:decline",
                    enabled: true,
                    max_lines: 3,
                });
            }
            Some(TrailEvent::MidnightThief) => {
                let can_guard = self.ammo >= 4;
                c.choice_card(ChoiceCardSpec {
                    x: 56,
                    y: 1060,
                    w: 1152,
                    h: 156,
                    title: "Fire a Warning Shot with Your Flintlock",
                    desc: &format!("Spend 4 bullets (you carry {}) to scatter the midnight raider and protect your supplies.", self.ammo),
                    tag: Some("-4 AMMO · SAVE GOODS"),
                    cta_label: if can_guard { "FIRE SHOT →" } else { "NEED 4 AMMO" },
                    action_id: if can_guard { "event:guard" } else { "" },
                    enabled: can_guard,
                    max_lines: 3,
                });
                c.choice_card(ChoiceCardSpec {
                    x: 56,
                    y: 1240,
                    w: 1152,
                    h: 156,
                    title: "Stay Quiet Inside the Wagon",
                    desc: "Avoid a dark skirmish, though the prowler will slash open a flour sack before riding off.",
                    tag: Some("LOSE ~50 LB FOOD"),
                    cta_label: "STAY QUIET →",
                    action_id: "event:hide",
                    enabled: true,
                    max_lines: 3,
                });
            }
            _ => {
                c.text_wrap(
                    [72, 1170, 1120, 120],
                    "Your party pauses in silent remembrance beside the wooden trail marker before tightening the reins.",
                    ("serif", 24, DARK, "center"),
                    3,
                );
            }
        }
    }

    fn draw_bottom_bar(&self, c: &mut CanvasBuilder) {
        match &self.mode {
            Mode::Trail | Mode::Camp | Mode::Supplies | Mode::Map => self.draw_trail_dock(c),
            Mode::Title => {
                c.tactile_btn(
                    [34, 1497, 1196, 124],
                    "View 1848 Oregon Trail Hall of Fame Ledger →",
                    "open_scores",
                    false,
                    24,
                );
            }
            Mode::Month => {
                c.tactile_btn(
                    [34, 1497, 1196, 124],
                    &format!("Rename Wagon Leader: {} (Open Keyboard) →", self.party[0].name),
                    "__search__:set_leader",
                    false,
                    23,
                );
            }
            Mode::Store { fort_idx, .. } => {
                if *fort_idx == 0 && self.total_draft_animals() == 0 {
                    if self.cash >= 154 {
                        c.tactile_btn([34, 1497, 582, 124], "Buy Oxen Starter Kit ($154)", "kit_oxen", false, 23);
                    } else {
                        c.disabled_strip([34, 1497, 582, 124], "OXEN KIT · NEED $154", 18);
                    }
                    if self.cash >= 204 {
                        c.tactile_btn([648, 1497, 582, 124], "Buy Horse Starter Kit ($204)", "kit_horses", false, 23);
                    } else {
                        c.disabled_strip([648, 1497, 582, 124], "HORSE KIT · NEED $204", 18);
                    }
                } else {
                    c.tactile_btn(
                        [34, 1497, 1196, 124],
                        "LEAVE STORE & HIT THE TRAIL WEST →",
                        "leave_store",
                        true,
                        25,
                    );
                }
            }
            Mode::Hunt { meat_hauled, .. } => {
                c.tactile_btn(
                    [34, 1497, 1196, 124],
                    &format!("PACK {meat_hauled} LB MEAT & RETURN TO TRAIL →"),
                    "finish_hunt",
                    true,
                    24,
                );
            }
            Mode::Grave { .. } => {
                c.tactile_btn(
                    [34, 1497, 1196, 124],
                    "CONTINUE JOURNEY WEST →",
                    "continue_after_grave",
                    true,
                    25,
                );
            }
            Mode::Event if matches!(self.active_event, Some(TrailEvent::RoadsideGrave { .. }) | None) => {
                c.tactile_btn(
                    [34, 1497, 1196, 124],
                    "CONTINUE JOURNEY WEST →",
                    "event:continue",
                    true,
                    25,
                );
            }
            Mode::Event => {
                c.prompt_strip(
                    [34, 1511, 1196, 96],
                    "Tap an available choice card above to resolve this trail event.",
                );
            }
            Mode::River { .. } => {
                c.prompt_strip(
                    [34, 1511, 1196, 96],
                    "Tap a raised river crossing card above to continue your journey.",
                );
            }
            Mode::Fork { .. } | Mode::FinalFork => {
                c.prompt_strip(
                    [34, 1511, 1196, 96],
                    "Tap your chosen route card above to steer the wagon train west.",
                );
            }
            Mode::Victory { .. } | Mode::GameOver { .. } => {
                c.tactile_btn([34, 1497, 582, 124], "View Hall of Fame", "open_scores", false, 24);
                c.tactile_btn([648, 1497, 582, 124], "START NEW 1848 JOURNEY →", "new_game", true, 24);
            }
            Mode::Scores => {
                c.tactile_btn([34, 1497, 1196, 124], "START NEW 1848 JOURNEY →", "new_game", true, 25);
            }
        }
    }

    fn draw_trail_dock(&self, c: &mut CanvasBuilder) {
        let on_trail = matches!(self.mode, Mode::Trail);
        let can_hunt = self.ammo >= 2;
        let buttons = [
            (ICON_WAGON, if on_trail { "ROLL WEST →" } else { "ROLL WEST" }, "roll_west", false, on_trail, true),
            (ICON_RIFLE, if can_hunt { "HUNT" } else { "NO AMMO" }, "dock_hunt", false, false, can_hunt),
            (ICON_CAMP, "CAMP", "dock_camp", matches!(self.mode, Mode::Camp), false, true),
            (ICON_SACK, "SUPPLIES", "dock_supplies", matches!(self.mode, Mode::Supplies), false, true),
            (ICON_MAP, "MAP", "dock_map", matches!(self.mode, Mode::Map), false, true),
        ];
        for (i, (icon_idx, label, act, active_tab, hero_primary, enabled)) in buttons.iter().enumerate() {
            let x = 34 + (i as i16) * 242;
            let y = 1474i16;
            let w = 228u16;
            let h = 168u16;
            let label_y = centered_y(y + 112, 56, 20);
            if !*enabled {
                c.fill_rect(x, y, w, h, PARCHMENT);
                c.line(x, y, x + w as i16, y, 1, RULE);
                c.line(x, y + h as i16 - 1, x + w as i16, y + h as i16 - 1, 1, RULE);
                c.text([x + 10, centered_y(y, h, 18), (w - 20) as i16, 36], *label, "mono", 18, MUTED, "center");
                continue;
            }
            if *hero_primary {
                c.fill_rect(x + 5, y + 5, w, h, MID);
                c.fill_rect(x, y, w, h, INK);
                c.stroke_rect(x, y, w, h, 3, INK);
                c.stroke_rect(x + 5, y + 5, w - 10, h - 10, 2, PAPER);
                c.fill_rect(x + 64, y + 11, 100, 92, PAPER);
                c.icon(*icon_idx, x + 70, y + 13, 88, 88);
                c.text([x + 8, label_y, (w - 16) as i16, 34], *label, "sans", 20, PAPER, "center");
                c.hit(*act, x, y, w, h, *label);
            } else if *active_tab {
                c.fill_rect(x, y, w, h, PAPER);
                c.stroke_rect(x, y, w, h, 3, INK);
                c.icon(*icon_idx, x + 70, y + 13, 88, 88);
                c.fill_rect(x, y + 112, w, 56, INK);
                c.text([x + 8, label_y, (w - 16) as i16, 34], format!("✓ {label}"), "sans", 20, PAPER, "center");
            } else {
                c.fill_rect(x + 5, y + 5, w, h, INK);
                c.fill_rect(x, y, w, h, PAPER);
                c.stroke_rect(x, y, w, h, 3, INK);
                c.icon(*icon_idx, x + 70, y + 13, 88, 88);
                c.text([x + 8, label_y, (w - 16) as i16, 34], *label, "sans", 20, INK, "center");
                c.hit(*act, x, y, w, h, *label);
            }
        }
    }
}

fn interp_route(route_pts: &[(i16, i16, &str, u32, bool)], miles: u32) -> (i16, i16) {
    let m = miles.min(TOTAL_MILES);
    for pair in route_pts.windows(2) {
        let (x0, y0, _, m0, _) = pair[0];
        let (x1, y1, _, m1, _) = pair[1];
        if m <= m1 {
            let span = m1.saturating_sub(m0).max(1) as f32;
            let t = (m.saturating_sub(m0) as f32) / span;
            let x = (x0 as f32 + (x1 - x0) as f32 * t).round() as i16;
            let y = (y0 as f32 + (y1 - y0) as f32 * t).round() as i16;
            return (x, y);
        }
    }
    let last = route_pts[route_pts.len() - 1];
    (last.0, last.1)
}

fn load_graves() -> Vec<GraveRecord> {
    kv_get(KV_GRAVES_KEY)
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_grave(g: GraveRecord) {
    let mut graves = load_graves();
    graves.insert(0, g);
    graves.truncate(12);
    if let Ok(raw) = serde_json::to_string(&graves) {
        kv_set(KV_GRAVES_KEY, &raw);
    }
}

fn load_scores() -> Vec<ScoreEntry> {
    kv_get(KV_SCORES_KEY)
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_score(entry: ScoreEntry) {
    let mut scores = load_scores();
    scores.push(entry);
    scores.sort_by_key(|a| std::cmp::Reverse(a.score));
    scores.truncate(10);
    if let Ok(raw) = serde_json::to_string(&scores) {
        kv_set(KV_SCORES_KEY, &raw);
    }
}

std::thread_local! {
    static SCRATCH: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static CACHED_STATE: std::cell::RefCell<Option<GameState>> = const { std::cell::RefCell::new(None) };
    static LAST_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn dispatch_event(event: PluginEvent) -> Vec<u8> {
    CACHED_STATE.with(|slot| {
        let mut guard = slot.borrow_mut();
        let force_reload = matches!(event, PluginEvent::Init | PluginEvent::ConfigChanged);
        let mut needs_initial_save = false;
        if force_reload || guard.is_none() {
            let (loaded, existed) = GameState::load_with_existed();
            if matches!(event, PluginEvent::Init) && !existed {
                needs_initial_save = true;
            }
            *guard = Some(loaded);
        }
        let state = guard.get_or_insert_with(GameState::new_title);
        let dirty = state.apply_event(event) || needs_initial_save;
        if dirty {
            state.save();
        }
        let view = state.render_view();
        serde_json::to_vec(&view).unwrap_or_else(|_| b"{}".to_vec())
    })
}

#[no_mangle]
pub extern "C" fn calico_alloc(size: i32) -> i32 {
    let need = (size.max(1) as usize).next_multiple_of(8);
    SCRATCH.with(|cell| {
        let mut arena = cell.borrow_mut();
        if arena.capacity() < 65_536 {
            let cap_delta = 65_536 - arena.len();
            arena.reserve(cap_delta);
        }
        let offset = arena.len();
        arena.resize(offset + need, 0);
        unsafe { arena.as_mut_ptr().add(offset) as i32 }
    })
}

#[no_mangle]
pub extern "C" fn calico_reset_scratch() {
    SCRATCH.with(|cell| {
        cell.borrow_mut().clear();
    });
}

#[no_mangle]
pub extern "C" fn calico_handle_event(ptr: i32, len: i32) -> i64 {
    let event = if ptr <= 0 || len <= 0 {
        PluginEvent::Init
    } else {
        let input = unsafe { std::slice::from_raw_parts(ptr as usize as *const u8, len as usize) };
        serde_json::from_slice(input).unwrap_or(PluginEvent::Init)
    };
    let out = dispatch_event(event);
    calico_reset_scratch();
    LAST_OUT.with(|slot| {
        let mut guard = slot.borrow_mut();
        *guard = out;
        let out_ptr = guard.as_ptr() as usize as u64;
        let out_len = guard.len() as u64;
        ((out_ptr << 32) | out_len) as i64
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_modern_wild_west_flow_horses_oxen_events_hunt_and_victory() {
        let mut g = GameState::new_title();
        let v0 = g.render_view();
        assert!(v0.full_canvas);
        assert_eq!(v0.canvas.width, canvas::CANVAS_W);
        assert_eq!(v0.canvas.height, canvas::CANVAS_H);

        g.handle_event(PluginEvent::Action { id: "prof:carpenter".into() });
        assert!(matches!(g.mode, Mode::Month));
        g.handle_event(PluginEvent::SearchSubmit { query: "Wyatt".into() });
        assert_eq!(g.party[0].name, "Wyatt");

        g.handle_event(PluginEvent::Action { id: "month:apr".into() });
        assert!(matches!(g.mode, Mode::Store { fort_idx: 0, .. }));
        g.handle_event(PluginEvent::Action { id: "kit_horses".into() });
        assert_eq!(g.horses, 4);
        assert_eq!(g.active_team(), DraftTeam::Horses);
        g.handle_event(PluginEvent::Action { id: "buy:oxen".into() });
        assert_eq!(g.oxen, 2);

        g.handle_event(PluginEvent::Action { id: "leave_store".into() });
        assert!(matches!(g.mode, Mode::Trail));
        g.handle_event(PluginEvent::Action { id: "toggle_hitch".into() });
        assert_eq!(g.active_team(), DraftTeam::Oxen);

        g.handle_event(PluginEvent::Action { id: "roll_west".into() });
        assert!(g.miles > 0);
        let vt = g.render_view();
        assert!(vt.canvas.commands.len() <= 2048);

        g.mode = Mode::Trail;
        g.handle_event(PluginEvent::Action { id: "dock_hunt".into() });
        assert!(matches!(g.mode, Mode::Hunt { .. }));
        assert_eq!(g.hunt_targets.len(), 4);
        let t0 = g.hunt_targets[0].clone();
        g.handle_event(PluginEvent::CanvasTap {
            x: (t0.x + (t0.w / 2) as i16) as u16,
            y: (t0.y + (t0.h / 2) as i16) as u16,
        });
        g.handle_event(PluginEvent::Action { id: "finish_hunt".into() });
        assert!(matches!(g.mode, Mode::Trail));

        g.active_event = Some(TrailEvent::BrokenPart { part: "Wheel".into() });
        g.mode = Mode::Event;
        g.handle_event(PluginEvent::Action { id: "event:use_spare".into() });
        assert!(matches!(g.mode, Mode::Trail));

        g.mode = Mode::FinalFork;
        g.handle_event(PluginEvent::Action { id: "barlow_toll".into() });
        assert!(matches!(g.mode, Mode::Victory { .. }));
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct BoxRect {
        x: i16,
        y: i16,
        w: u16,
        h: u16,
    }

    impl BoxRect {
        fn right(self) -> i16 {
            self.x + self.w as i16
        }

        fn bottom(self) -> i16 {
            self.y + self.h as i16
        }

        fn intersects(self, other: Self) -> bool {
            self.x < other.right()
                && self.right() > other.x
                && self.y < other.bottom()
                && self.bottom() > other.y
        }

        fn contains(self, inner: Self) -> bool {
            inner.x >= self.x
                && inner.y >= self.y
                && inner.right() <= self.right()
                && inner.bottom() <= self.bottom()
        }
    }

    #[derive(Clone, Debug)]
    struct TextRec {
        rect: BoxRect,
        text: String,
        font: String,
        size: u8,
        gray: u8,
        align: String,
        max_lines: Option<u8>,
    }

    fn optical_center(y: i16, size: u8) -> f32 {
        y as f32 + (size as f32) * 0.72
    }

    fn char_width_factor(font: &str) -> f32 {
        match font {
            "mono" => 0.62,
            "display" => 0.58,
            "serif" => 0.54,
            _ => 0.56,
        }
    }

    fn est_text_w(text: &str, font: &str, size: u8) -> f32 {
        (text.chars().count() as f32) * (size as f32) * char_width_factor(font)
    }

    fn est_wrap_lines(text: &str, font: &str, size: u8, box_w: u16) -> usize {
        if text.is_empty() {
            return 0;
        }
        let max_w = (box_w as f32).max(1.0);
        let cw = (size as f32) * char_width_factor(font);
        let mut total = 0usize;
        for para in text.split('\n') {
            if para.trim().is_empty() {
                total += 1;
                continue;
            }
            let mut lines = 1usize;
            let mut cur_w = 0.0f32;
            for word in para.split_whitespace() {
                let ww = (word.chars().count() as f32) * cw;
                if cur_w == 0.0 {
                    cur_w = ww;
                } else if cur_w + cw + ww <= max_w {
                    cur_w += cw + ww;
                } else {
                    lines += 1;
                    cur_w = ww;
                }
            }
            total += lines;
        }
        total.max(1)
    }

    fn seg_dist(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len2 = dx * dx + dy * dy;
        let t = if len2 <= 0.0001 {
            0.0
        } else {
            (((px - x0) * dx + (py - y0) * dy) / len2).clamp(0.0, 1.0)
        };
        let cx = x0 + t * dx;
        let cy = y0 + t * dy;
        ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
    }

    fn polyline_dist(px: f32, py: f32, segs: &[(i16, i16, i16, i16)]) -> f32 {
        segs.iter()
            .map(|&(x0, y0, x1, y1)| {
                seg_dist(px, py, x0 as f32, y0 as f32, x1 as f32, y1 as f32)
            })
            .fold(f32::INFINITY, f32::min)
    }

    fn audit_snapshot(name: &str, state: &GameState) {
        use canvas::CanvasCmd;

        let view = state.render_view();
        let cmds = &view.canvas.commands;
        assert_eq!(view.canvas.width, canvas::CANVAS_W, "{name}: canvas width");
        assert_eq!(view.canvas.height, canvas::CANVAS_H, "{name}: canvas height");
        assert!(cmds.len() <= 2048, "{name}: too many commands {}", cmds.len());

        let mut fills: Vec<(BoxRect, u8)> = Vec::new();
        let mut strokes: Vec<(BoxRect, u8, u8)> = Vec::new();
        let mut lines: Vec<(i16, i16, i16, i16, u8, u8)> = Vec::new();
        let mut circles: Vec<(i16, i16, u16, u8, bool)> = Vec::new();
        let mut texts: Vec<TextRec> = Vec::new();
        let mut blits: Vec<(String, u16, i16, i16, u16, u16)> = Vec::new();
        let mut hits: Vec<(String, BoxRect)> = Vec::new();

        for cmd in cmds {
            match cmd {
                CanvasCmd::FillRect { x, y, w, h, gray } => {
                    fills.push((BoxRect { x: *x, y: *y, w: *w, h: *h }, *gray));
                }
                CanvasCmd::StrokeRect { x, y, w, h, thickness, gray } => {
                    strokes.push((BoxRect { x: *x, y: *y, w: *w, h: *h }, *thickness, *gray));
                }
                CanvasCmd::Line { x0, y0, x1, y1, thickness, gray } => {
                    lines.push((*x0, *y0, *x1, *y1, *thickness, *gray));
                }
                CanvasCmd::Circle { cx, cy, r, gray, fill, .. } => {
                    circles.push((*cx, *cy, *r, *gray, *fill));
                }
                CanvasCmd::Text { x, y, w, h, text, font, size, gray, align } => {
                    texts.push(TextRec {
                        rect: BoxRect { x: *x, y: *y, w: *w, h: *h },
                        text: text.clone(),
                        font: font.clone(),
                        size: *size,
                        gray: *gray,
                        align: align.clone(),
                        max_lines: None,
                    });
                }
                CanvasCmd::TextWrap { x, y, w, h, text, font, size, gray, align, max_lines } => {
                    texts.push(TextRec {
                        rect: BoxRect { x: *x, y: *y, w: *w, h: *h },
                        text: text.clone(),
                        font: font.clone(),
                        size: *size,
                        gray: *gray,
                        align: align.clone(),
                        max_lines: Some(*max_lines),
                    });
                }
                CanvasCmd::BlitAsset { asset, src_x, dst_x, dst_y, dst_w, dst_h, .. } => {
                    blits.push((asset.clone(), *src_x, *dst_x, *dst_y, *dst_w, *dst_h));
                }
                CanvasCmd::HitRegion { id, x, y, w, h, .. } => {
                    hits.push((id.clone(), BoxRect { x: *x, y: *y, w: *w, h: *h }));
                }
                CanvasCmd::Polygon { .. } => {}
            }
        }

        for &(r, _, _) in &strokes {
            if r.x >= 252 && r.x < 1210 && r.y >= 752 && r.bottom() <= 1014 {
                panic!("{name}: INV1 forbidden StrokeRect inside story header: {r:?}");
            }
        }

        let is_progress_bar = |r: BoxRect, t: u8, g: u8| -> bool {
            t == 2
                && g == INK
                && (14..=24).contains(&r.h)
                && fills.iter().any(|&(fr, fg)| fr == r && fg == PARCHMENT)
        };

        for &(r, t, g) in &strokes {
            if r.x >= 44 && r.right() <= 1220 && r.y >= 1014 && r.bottom() <= 1444 {
                let exact_hit = hits.iter().any(|(_, hr)| *hr == r);
                let inner_frame = g == PAPER
                    && hits.iter().any(|(_, hr)| {
                        r.x >= hr.x + 4
                            && r.x <= hr.x + 5
                            && r.y >= hr.y + 4
                            && r.y <= hr.y + 5
                            && hr.right() - r.right() >= 4
                            && hr.right() - r.right() <= 5
                            && hr.bottom() - r.bottom() >= 4
                            && hr.bottom() - r.bottom() <= 5
                    });
                assert!(
                    exact_hit || inner_frame || is_progress_bar(r, t, g),
                    "{name}: INV1 forbidden StrokeRect in stage controls: {r:?} (t={t}, g={g})"
                );
            }
        }

        for (i, (id, r)) in hits.iter().enumerate() {
            assert!(!id.is_empty(), "{name}: INV2 empty hit id");
            assert!(
                r.x >= 0 && r.y >= 0 && r.right() <= 1264 && r.bottom() <= 1680,
                "{name}: INV2 hit out of bounds: {id} {r:?}"
            );
            assert!(
                r.w >= 48 && r.h >= 48,
                "{name}: INV2 hit smaller than 48px: {id} {r:?}"
            );
            for (id2, r2) in hits.iter().skip(i + 1) {
                assert!(
                    !r.intersects(*r2),
                    "{name}: INV2 overlapping hits {id} {r:?} vs {id2} {r2:?}"
                );
            }
        }

        let dock_ids = ["roll_west", "dock_hunt", "dock_camp", "dock_supplies", "dock_map"];
        let is_dock_mode = matches!(state.mode, Mode::Trail | Mode::Camp | Mode::Supplies | Mode::Map);
        if !is_dock_mode {
            for (id, _) in &hits {
                assert!(
                    !dock_ids.contains(&id.as_str()),
                    "{name}: INV3 dead dock hit {id} on modal mode"
                );
            }
        } else {
            if matches!(state.mode, Mode::Camp) {
                assert!(!hits.iter().any(|(id, _)| id == "dock_camp"), "{name}: INV3 active camp tab clickable");
            }
            if matches!(state.mode, Mode::Supplies) {
                assert!(!hits.iter().any(|(id, _)| id == "dock_supplies"), "{name}: INV3 active supplies tab clickable");
            }
            if matches!(state.mode, Mode::Map) {
                assert!(!hits.iter().any(|(id, _)| id == "dock_map"), "{name}: INV3 active map tab clickable");
            }
            if state.ammo < 2 {
                assert!(!hits.iter().any(|(id, _)| id == "dock_hunt"), "{name}: INV3 hunt clickable with < 2 ammo");
            }
        }

        let mut cards: Vec<(BoxRect, bool)> = Vec::new();
        for (_, hr) in &hits {
            if hr.y >= 1020 && hr.bottom() <= 1440 && hr.h >= 88 && hr.w >= 500 {
                cards.push((*hr, true));
            }
        }
        for &(fr, fg) in &fills {
            if fg == PARCHMENT
                && fr.y >= 1020
                && fr.bottom() <= 1440
                && fr.h >= 88
                && fr.w >= 500
                && !cards.iter().any(|(cr, _)| *cr == fr)
            {
                cards.push((fr, false));
            }
        }
        cards.sort_by_key(|(r, _)| (r.x, r.y));

        let mut col_ctas: std::collections::BTreeMap<i16, Vec<(i16, u16)>> = std::collections::BTreeMap::new();
        for &(card, enabled) in &cards {
            let expected_cta_w = if card.w >= 700 {
                204u16
            } else if card.h < 136 {
                132u16
            } else {
                168u16
            };
            let cta_rect = if enabled {
                let cta_fills: Vec<BoxRect> = fills
                    .iter()
                    .filter(|&&(fr, fg)| {
                        fg == INK
                            && fr.x > card.x
                            && fr.y > card.y
                            && fr.right() < card.right()
                            && fr.bottom() < card.bottom()
                    })
                    .map(|&(fr, _)| fr)
                    .collect();
                assert_eq!(cta_fills.len(), 1, "{name}: INV4 expected 1 CTA fill in {card:?}, got {cta_fills:?}");
                let cr = cta_fills[0];
                assert_eq!(cr.w, expected_cta_w, "{name}: INV4 CTA width mismatch in {card:?}");
                let cta_texts: Vec<&TextRec> = texts
                    .iter()
                    .filter(|t| cr.contains(t.rect) && t.gray == PAPER)
                    .collect();
                assert_eq!(cta_texts.len(), 1, "{name}: INV5 expected 1 CTA text in {cr:?}");
                let ct = cta_texts[0];
                let diff = (optical_center(ct.rect.y, ct.size) - (cr.y as f32 + cr.h as f32 / 2.0)).abs();
                assert!(diff <= 2.5, "{name}: INV5 CTA text vertical center off by {diff:.2}px in {cr:?}");
                cr
            } else {
                let status_texts: Vec<&TextRec> = texts
                    .iter()
                    .filter(|t| {
                        card.contains(t.rect)
                            && t.align == "right"
                            && t.gray == MUTED
                            && t.font == "mono"
                            && t.size == 15
                    })
                    .collect();
                assert_eq!(status_texts.len(), 1, "{name}: INV4 expected 1 disabled CTA in {card:?}");
                let st = status_texts[0];
                assert_eq!(st.rect.w, expected_cta_w, "{name}: INV4 disabled CTA width mismatch in {card:?}");
                if card.w >= 700 || card.h < 136 {
                    let diff = (optical_center(st.rect.y, st.size) - (card.y as f32 + card.h as f32 / 2.0)).abs();
                    assert!(diff <= 2.5, "{name}: INV5 disabled CTA vertical center off by {diff:.2}px in {card:?}");
                } else {
                    let cta_y = card.y + (card.h - 44 - 14) as i16;
                    let diff = (optical_center(st.rect.y, st.size) - (cta_y as f32 + 22.0)).abs();
                    assert!(diff <= 2.5, "{name}: INV5 disabled Layout C CTA center off by {diff:.2}px");
                }
                st.rect
            };
            col_ctas.entry(card.x).or_default().push((cta_rect.x, cta_rect.w));

            if matches!(state.mode, Mode::Store { .. }) {
                let own_tags: Vec<&TextRec> = texts
                    .iter()
                    .filter(|t| card.contains(t.rect) && t.text.starts_with("OWN "))
                    .collect();
                assert_eq!(own_tags.len(), 1, "{name}: INV4 missing OWN tag on store card {card:?} (enabled={enabled})");
                assert_eq!(own_tags[0].rect.x, card.x + 298, "{name}: INV4 store OWN tag x mismatch");
                assert_eq!(own_tags[0].rect.w, 108, "{name}: INV4 store OWN tag w mismatch");
            }

            let card_texts: Vec<&TextRec> = texts
                .iter()
                .filter(|t| card.contains(t.rect) && !cta_rect.contains(t.rect) && t.rect != cta_rect)
                .collect();
            for ct in &card_texts {
                assert!(ct.rect.x >= card.x + 16, "{name}: INV6 left pad < 16 in {card:?}: {ct:?}");
                assert!(ct.rect.y >= card.y + 12, "{name}: INV6 top pad < 12 in {card:?}: {ct:?}");
                if card.w >= 700 {
                    assert!(
                        ct.rect.right() <= cta_rect.x - 24,
                        "{name}: INV6 Layout A text-CTA clearance < 24px: {:?} vs {cta_rect:?}",
                        ct.rect
                    );
                } else if card.h < 136 {
                    assert!(
                        ct.rect.right() <= cta_rect.x - 16,
                        "{name}: INV6 Layout B text-CTA clearance < 16px: {:?} vs {cta_rect:?}",
                        ct.rect
                    );
                } else {
                    let cta_y = card.y + (card.h - 44 - 14) as i16;
                    if ct.rect.y >= cta_y - 4 {
                        assert!(
                            ct.rect.right() <= cta_rect.x - 16,
                            "{name}: INV6 Layout C tag-CTA clearance < 16px: {:?} vs {cta_rect:?}",
                            ct.rect
                        );
                        let diff = (optical_center(ct.rect.y, ct.size) - (cta_y as f32 + 22.0)).abs();
                        assert!(diff <= 2.5, "{name}: INV5 Layout C footer tag off by {diff:.2}px");
                    } else {
                        assert!(
                            ct.rect.right() <= card.right() - 16,
                            "{name}: INV6 Layout C right pad < 16px: {:?}",
                            ct.rect
                        );
                    }
                }
            }
            if card.w < 700 && card.h >= 136 {
                let cta_y = card.y + (card.h - 44 - 14) as i16;
                let has_hairline = lines.iter().any(|&(x0, y0, x1, y1, th, gr)| {
                    x0 == card.x + 18 && x1 == card.right() - 18 && y0 == cta_y - 10 && y1 == cta_y - 10 && th == 1 && gr == RULE
                });
                assert!(has_hairline, "{name}: INV6 missing Layout C hairline in {card:?}");
            }
            if card.w >= 700 && card.h >= 150 {
                let top_y = card_texts.iter().map(|t| t.rect.y).min().unwrap_or(card.y);
                let bot_y = card_texts
                    .iter()
                    .map(|t| {
                        let ls = if t.max_lines.is_some() {
                            est_wrap_lines(&t.text, &t.font, t.size, t.rect.w) as f32
                        } else {
                            1.0
                        };
                        t.rect.y + (ls * t.size as f32 * 1.3).round() as i16
                    })
                    .max()
                    .unwrap_or(card.bottom());
                let top_pad = top_y - card.y;
                let bot_pad = card.bottom() - bot_y;
                assert!(
                    (top_pad - bot_pad).abs() <= 16,
                    "{name}: INV7 Layout A inner cavity imbalance top={top_pad} bot={bot_pad} in {card:?}"
                );
            }
        }

        for (col_x, entries) in &col_ctas {
            let first = entries[0];
            for &entry in entries.iter().skip(1) {
                assert_eq!(
                    entry, first,
                    "{name}: INV4 CTA column x={col_x} misaligned: {entry:?} vs {first:?}"
                );
            }
        }

        for (id, hr) in &hits {
            if id == "__quick_settings__" || cards.iter().any(|(cr, _)| cr == hr) || hr.y == 1474 {
                continue;
            }
            let btn_texts: Vec<&TextRec> = texts.iter().filter(|t| hr.contains(t.rect)).collect();
            assert_eq!(btn_texts.len(), 1, "{name}: INV5 expected 1 text in button {id} {hr:?}");
            let bt = btn_texts[0];
            let diff = (optical_center(bt.rect.y, bt.size) - (hr.y as f32 + hr.h as f32 / 2.0)).abs();
            assert!(diff <= 2.5, "{name}: INV5 button {id} optical center off by {diff:.2}px");
        }

        for &(fr, fg) in &fills {
            if fg == PARCHMENT && fr.y >= 1340 && fr.w >= 200 && (60..=130).contains(&fr.h) {
                let has_top = lines.iter().any(|&(x0, y0, x1, y1, _, gr)| {
                    x0 == fr.x && x1 == fr.right() && y0 == fr.y && y1 == fr.y && gr == RULE
                });
                let has_bot = lines.iter().any(|&(x0, y0, x1, y1, _, gr)| {
                    x0 == fr.x && x1 == fr.right() && y0 == fr.bottom() - 1 && y1 == fr.bottom() - 1 && gr == RULE
                });
                if has_top && has_bot {
                    let st: Vec<&TextRec> = texts.iter().filter(|t| fr.contains(t.rect)).collect();
                    assert_eq!(st.len(), 1, "{name}: INV5 expected 1 text in strip {fr:?}");
                    let diff = (optical_center(st[0].rect.y, st[0].size) - (fr.y as f32 + fr.h as f32 / 2.0)).abs();
                    assert!(diff <= 2.5, "{name}: INV5 strip optical center off by {diff:.2}px");
                }
            }
        }

        if !cards.is_empty() {
            let mut min_y = cards.iter().map(|(c, _)| c.y).min().unwrap_or(1014);
            let max_bot = cards.iter().map(|(c, _)| c.bottom()).max().unwrap_or(1444);
            if matches!(state.mode, Mode::River { .. } | Mode::Hunt { .. }) {
                for t in &texts {
                    if t.rect.y >= 1014 && t.rect.y < min_y {
                        min_y = t.rect.y;
                    }
                }
            }
            let top_pad = min_y - 1014;
            let bot_pad = 1444 - max_bot;
            assert!(
                top_pad >= 12 && bot_pad >= 12 && (top_pad - bot_pad).abs() <= 16,
                "{name}: INV7 stage cavity imbalance top={top_pad} bot={bot_pad}"
            );
        }

        let mut vis_rects: Vec<(&TextRec, BoxRect)> = Vec::new();
        for t in &texts {
            assert!(
                t.rect.x >= 0 && t.rect.y >= 0 && t.rect.right() <= 1264 && t.rect.bottom() <= 1680,
                "{name}: INV8 text out of canvas bounds: {t:?}"
            );
            if let Some(ml) = t.max_lines {
                let needed = est_wrap_lines(&t.text, &t.font, t.size, t.rect.w);
                let box_lines = ((t.rect.h as f32) / (t.size as f32 * 1.3)).floor().max(1.0) as usize;
                let cap = (ml as usize).min(box_lines);
                assert!(
                    needed <= cap,
                    "{name}: INV8 TextWrap overflow need={needed} cap={cap} (ml={ml}, box_lines={box_lines}): {t:?}"
                );
                let vh = ((needed as f32) * (t.size as f32) * 1.25).ceil() as u16;
                vis_rects.push((t, BoxRect { x: t.rect.x, y: t.rect.y, w: t.rect.w, h: vh }));
            } else {
                let est_w = est_text_w(&t.text, &t.font, t.size);
                assert!(
                    est_w <= t.rect.w as f32 * 1.04,
                    "{name}: INV8 single-line text overflow est_w={est_w:.1} > w={}: {:?}",
                    t.rect.w,
                    t
                );
                let vh = ((t.size as f32) * 1.15).ceil() as u16;
                vis_rects.push((t, BoxRect { x: t.rect.x, y: t.rect.y, w: t.rect.w, h: vh }));
            }
        }
        for (i, (t1, r1)) in vis_rects.iter().enumerate() {
            for (t2, r2) in vis_rects.iter().skip(i + 1) {
                assert!(
                    !r1.intersects(*r2),
                    "{name}: INV8 overlapping text {:?} ({r1:?}) vs {:?} ({r2:?})",
                    t1.text,
                    t2.text
                );
            }
        }

        assert!(
            lines.iter().any(|&(x0, y0, x1, y1, th, gr)| x0 == 274 && y0 == 822 && x1 == 1208 && y1 == 822 && th == 2 && gr == RULE),
            "{name}: INV9 missing canonical header divider 274..1208"
        );
        assert!(
            lines.iter().any(|&(x0, y0, x1, y1, th, gr)| x0 == 56 && y0 == 1014 && x1 == 1208 && y1 == 1014 && th == 2 && gr == RULE),
            "{name}: INV9 missing canonical mid divider 56..1208"
        );
        let badge_ok = texts.iter().any(|t| {
            t.rect.y == 780 && t.rect.right() == 1208 && t.align == "right" && t.font == "mono" && t.size == 15
        });
        assert!(badge_ok, "{name}: INV9 header badge missing or not right-aligned to 1208");

        for &(card, _) in &cards {
            if card.w >= 700 {
                assert_eq!((card.x, card.w), (56, 1152), "{name}: INV9 Layout A off canonical grid");
            } else {
                assert!(
                    (card.x == 56 && card.w == 568) || (card.x == 640 && card.w == 568),
                    "{name}: INV9 2-col card off canonical grid: {card:?}"
                );
            }
        }

        let mut btn_rows: std::collections::BTreeMap<i16, Vec<BoxRect>> = std::collections::BTreeMap::new();
        for (id, hr) in &hits {
            if hr.y >= 1014 && !cards.iter().any(|(cr, _)| cr == hr) {
                if matches!(state.mode, Mode::Map) && hr.y == 1360 && id == "back_trail" {
                    continue;
                }
                btn_rows.entry(hr.y).or_default().push(*hr);
            }
        }
        for (ry, row_btns) in &btn_rows {
            let first = row_btns[0];
            for b in row_btns.iter().skip(1) {
                assert_eq!(
                    (b.w, b.h),
                    (first.w, first.h),
                    "{name}: INV9 asymmetric sibling buttons at y={ry}: {b:?} vs {first:?}"
                );
            }
        }

        if matches!(state.mode, Mode::Trail) {
            for (id, hr) in &hits {
                if id.starts_with("pace:") {
                    assert_eq!((hr.y, hr.w, hr.h), (1028, 332, 58), "{name}: INV9 pace toggle {id} geometry");
                    assert!([188, 532, 876].contains(&hr.x), "{name}: INV9 pace toggle {id} x");
                }
                if id.starts_with("rations:") {
                    assert_eq!((hr.y, hr.w, hr.h), (1100, 332, 58), "{name}: INV9 rations toggle {id} geometry");
                    assert!([188, 532, 876].contains(&hr.x), "{name}: INV9 rations toggle {id} x");
                }
            }
            let selected_pace_x = match state.pace {
                Pace::Steady => 188,
                Pace::Strenuous => 532,
                Pace::Grueling => 876,
            };
            let selected_rations_x = match state.rations {
                Rations::Filling => 188,
                Rations::Meager => 532,
                Rations::BareBones => 876,
            };
            for &(sx, sy) in &[(selected_pace_x, 1028i16), (selected_rations_x, 1100i16)] {
                assert!(
                    fills.iter().any(|&(r, g)| r == BoxRect { x: sx, y: sy, w: 332, h: 58 } && g == INK),
                    "{name}: INV9 selected toggle missing solid INK fill at ({sx},{sy})"
                );
                assert!(
                    !fills.iter().any(|&(r, g)| r == BoxRect { x: sx + 4, y: sy + 4, w: 332, h: 58 } && g == INK),
                    "{name}: INV9 selected toggle must not cast raised drop shadow at ({sx},{sy})"
                );
            }
            for &(label, row_y) in &[("PACE", 1028i16), ("RATIONS", 1100i16)] {
                let lbl = texts.iter().find(|t| t.text == label).expect("trail row label");
                let diff = (optical_center(lbl.rect.y, lbl.size) - (row_y as f32 + 29.0)).abs();
                assert!(diff <= 2.5, "{name}: INV5 {label} optical center off by {diff:.2}px");
            }
            if state.journal.len() > 1 {
                let jbox = texts
                    .iter()
                    .find(|t| t.rect == BoxRect { x: 56, y: 1212, w: 1152, h: 124 })
                    .expect("trail journal body");
                assert!(
                    !jbox.text.contains(&state.journal[0]),
                    "{name}: INV8 trail journal duplicates top header entry verbatim"
                );
            }
        }

        if matches!(state.mode, Mode::Camp) {
            for (i, expected_x) in [56i16, 446, 836].into_iter().enumerate() {
                let btn = hits
                    .iter()
                    .find(|(_, r)| r.y == 1344 && r.x == expected_x)
                    .map(|(_, r)| *r)
                    .expect("camp button");
                assert_eq!(btn, BoxRect { x: expected_x, y: 1344, w: 372, h: 82 }, "{name}: INV9 camp btn {i}");
            }
        }

        if matches!(state.mode, Mode::Supplies) {
            for row in 0..4i16 {
                let ly = 1032 + row * 74 + 62;
                assert!(
                    lines.iter().any(|&(x0, y0, x1, y1, th, gr)| x0 == 56 && x1 == 624 && y0 == ly && y1 == ly && th == 1 && gr == RULE),
                    "{name}: INV9 supplies left divider at y={ly}"
                );
                assert!(
                    lines.iter().any(|&(x0, y0, x1, y1, th, gr)| x0 == 640 && x1 == 1208 && y0 == ly && y1 == ly && th == 1 && gr == RULE),
                    "{name}: INV9 supplies right divider at y={ly}"
                );
            }
        }

        if matches!(state.mode, Mode::Victory { .. } | Mode::GameOver { .. }) {
            for i in 0..4i16 {
                let ly = 1060 + i * 86 + 74;
                assert!(
                    lines.iter().any(|&(x0, y0, x1, y1, th, gr)| x0 == 56 && x1 == 1208 && y0 == ly && y1 == ly && th == 1 && gr == RULE),
                    "{name}: INV9 summary divider 56..1208 at y={ly}"
                );
            }
        }

        if matches!(state.mode, Mode::Event)
            && !matches!(state.active_event, Some(TrailEvent::RoadsideGrave { .. }) | None)
        {
            assert!(
                texts.iter().any(|t| t.text == "Tap an available choice card above to resolve this trail event."),
                "{name}: INV9 event prompt strip copy mismatch"
            );
        }

        if !is_dock_mode {
            let is_prompt_mode = matches!(
                state.mode,
                Mode::River { .. } | Mode::Fork { .. } | Mode::FinalFork
            ) || (matches!(state.mode, Mode::Event)
                && !matches!(state.active_event, Some(TrailEvent::RoadsideGrave { .. }) | None));
            let bottom_hits: Vec<BoxRect> = hits.iter().filter(|(_, r)| r.y >= 1456).map(|(_, r)| *r).collect();
            if is_prompt_mode {
                assert!(bottom_hits.is_empty(), "{name}: INV9 prompt mode should have no bottom hits");
                let prompt = fills.iter().find(|&&(r, g)| g == PAPER && r.y >= 1456);
                let (pr, _) = prompt.expect("prompt strip in prompt mode");
                assert_eq!(*pr, BoxRect { x: 34, y: 1511, w: 1196, h: 96 }, "{name}: INV9 prompt strip geometry");
            } else {
                let mut bottom_slots = bottom_hits;
                for &(r, g) in &fills {
                    if g == PARCHMENT && r.y >= 1456 && !bottom_slots.contains(&r) {
                        bottom_slots.push(r);
                    }
                }
                assert!(!bottom_slots.is_empty(), "{name}: INV9 missing bottom bar controls");
                for bs in &bottom_slots {
                    assert_eq!((bs.y, bs.h), (1497, 124), "{name}: INV9 bottom control not centered at y=1497 h=124: {bs:?}");
                }
                if bottom_slots.len() == 2 {
                    bottom_slots.sort_by_key(|r| r.x);
                    assert_eq!(
                        bottom_slots[0],
                        BoxRect { x: 34, y: 1497, w: 582, h: 124 },
                        "{name}: INV9 left bottom button geometry"
                    );
                    assert_eq!(
                        bottom_slots[1],
                        BoxRect { x: 648, y: 1497, w: 582, h: 124 },
                        "{name}: INV9 right bottom button geometry"
                    );
                }
            }
        }

        for &(r, t, g) in &strokes {
            if r.y >= 1014 && r.bottom() <= 1444 && is_progress_bar(r, t, g) {
                assert_eq!(r.right(), 1208, "{name}: INV10 progress bar right edge != 1208: {r:?}");
                let bar_mid = r.y as f32 + r.h as f32 / 2.0;
                for txt in &texts {
                    if txt.rect.right() <= r.x && (txt.rect.y - r.y).abs() <= 14 {
                        let diff = (optical_center(txt.rect.y, txt.size) - bar_mid).abs();
                        assert!(
                            diff <= 2.5,
                            "{name}: INV10 inline progress label {:?} off by {diff:.2}px from {r:?}",
                            txt.text
                        );
                    }
                }
            }
        }

        let apps_hit = hits.iter().find(|(id, _)| id == "__close_plugin__").expect("close plugin hit").1;
        assert_eq!(apps_hit, BoxRect { x: 52, y: 54, w: 104, h: 100 }, "{name}: INV11 Apps button geometry");
        let qs_hit = hits.iter().find(|(id, _)| id == "__quick_settings__").expect("quick settings hit").1;
        assert_eq!(qs_hit, BoxRect { x: 1108, y: 54, w: 104, h: 100 }, "{name}: INV11 Light button symmetry");

        let hud_wagon = blits
            .iter()
            .find(|(a, sx, _, dy, _, _)| a == "icons_12.png" && *sx == ICON_WAGON * 84 && *dy < 178)
            .expect("HUD wagon icon");
        assert!(
            hud_wagon.2 >= 390 && hud_wagon.2 + hud_wagon.4 as i16 <= 638,
            "{name}: INV11 HUD wagon overflows track: x={}..{}",
            hud_wagon.2,
            hud_wagon.2 + hud_wagon.4 as i16
        );
        for txt in &texts {
            if txt.rect.y >= 110 && txt.rect.y <= 125 && txt.rect.x >= 170 {
                let diff = (optical_center(txt.rect.y, txt.size) - 128.0).abs();
                assert!(diff <= 1.5, "{name}: INV11 HUD bottom text {:?} off baseline 128 by {diff:.2}px", txt.text);
            }
        }
        for (i, m) in state.party.iter().take(5).enumerate() {
            let expected_hx = 687 + (i as i16) * 40;
            if !m.alive {
                let has_x = lines.iter().any(|&(x0, y0, x1, y1, _, _)| {
                    x0 == expected_hx - 7 && y0 == 121 && x1 == expected_hx + 7 && y1 == 135
                });
                assert!(has_x, "{name}: INV11 dead heart cross missing at ({expected_hx}, 128)");
            } else {
                let has_heart = cmds.iter().any(|cmd| {
                    matches!(cmd, CanvasCmd::Polygon { points, .. } if points.first() == Some(&[expected_hx, 137]))
                });
                assert!(has_heart, "{name}: INV11 live heart missing at ({expected_hx}, 128)");
            }
        }
        if matches!(state.mode, Mode::Title) {
            let hud_texts: Vec<&str> = texts.iter().filter(|t| t.rect.y < 178).map(|t| t.text.as_str()).collect();
            for req in ["Spring 1848", "Choose Role", "Independence", "--"] {
                assert!(hud_texts.contains(&req), "{name}: INV11 Title HUD missing {req:?}");
            }
            for leak in ["Cash: $800", "400 lb", "4 Oxen"] {
                assert!(!hud_texts.contains(&leak), "{name}: INV11 Title HUD leaks {leak:?}");
            }
        }

        if matches!(state.mode, Mode::Map) {
            let route_segs: Vec<(i16, i16, i16, i16)> = lines
                .iter()
                .filter(|&&(x0, y0, x1, y1, th, _)| {
                    th == 4
                        && x0 >= DIORAMA_X
                        && x1 >= DIORAMA_X
                        && y0 >= DIORAMA_Y
                        && y1 >= DIORAMA_Y
                        && y0 < DIORAMA_Y + DIORAMA_H as i16
                        && y1 < DIORAMA_Y + DIORAMA_H as i16
                })
                .map(|&(x0, y0, x1, y1, _, _)| (x0, y0, x1, y1))
                .collect();
            assert_eq!(route_segs.len(), 8, "{name}: INV12 expected 8 map route segments");

            let map_wagon = blits
                .iter()
                .find(|(a, sx, _, dy, _, _)| {
                    a == "icons_12.png"
                        && *sx == ICON_WAGON * 84
                        && *dy >= DIORAMA_Y
                        && *dy < DIORAMA_Y + DIORAMA_H as i16
                })
                .expect("map wagon icon");
            let wx = (map_wagon.2 + (map_wagon.4 / 2) as i16) as f32;
            let wy = (map_wagon.3 + map_wagon.5 as i16) as f32;
            let wd = polyline_dist(wx, wy, &route_segs);
            assert!(wd <= 1.5, "{name}: INV12 map wagon off polyline by {wd:.2}px at mile {}", state.miles);

            for &(x0, y0, x1, y1, th, gr) in &lines {
                if th == 2
                    && gr == DARK
                    && x0 == x1
                    && y1 - y0 == 16
                    && y0 >= DIORAMA_Y
                    && y1 < DIORAMA_Y + DIORAMA_H as i16
                {
                    let gx = x0 as f32;
                    let gy = ((y0 + y1) / 2 - 24) as f32;
                    let gd = polyline_dist(gx, gy, &route_segs);
                    assert!(gd <= 1.5, "{name}: INV12 map grave off polyline by {gd:.2}px");
                }
            }

            let map_dots: Vec<(i16, i16)> = circles
                .iter()
                .filter(|&&(cx, cy, r, _, fill)| {
                    fill && r == 9 && cx >= DIORAMA_X && cy >= DIORAMA_Y && cy < DIORAMA_Y + DIORAMA_H as i16
                })
                .map(|&(cx, cy, _, _, _)| (cx, cy))
                .collect();
            assert_eq!(map_dots.len(), 9, "{name}: INV12 expected 9 map city dots");
            let map_labels: Vec<&TextRec> = texts
                .iter()
                .filter(|t| {
                    t.font == "mono"
                        && t.size == 13
                        && t.rect.y >= DIORAMA_Y
                        && t.rect.bottom() <= DIORAMA_Y + DIORAMA_H as i16
                })
                .collect();
            assert_eq!(map_labels.len(), 9, "{name}: INV12 expected 9 map city labels");
            for (i, l1) in map_labels.iter().enumerate() {
                for l2 in map_labels.iter().skip(i + 1) {
                    assert!(
                        !l1.rect.intersects(l2.rect),
                        "{name}: INV12 overlapping map labels {:?} vs {:?}",
                        l1.text,
                        l2.text
                    );
                }
                for &(dx, dy) in &map_dots {
                    let dot_box = BoxRect { x: dx - 9, y: dy - 9, w: 18, h: 18 };
                    assert!(
                        !l1.rect.intersects(dot_box),
                        "{name}: INV12 map label {:?} overlaps dot ({dx},{dy})",
                        l1.text
                    );
                }
                let ink_w = est_text_w(&l1.text, &l1.font, l1.size);
                let cx = l1.rect.x as f32 + l1.rect.w as f32 / 2.0;
                let lx0 = cx - ink_w / 2.0;
                let lx1 = cx + ink_w / 2.0;
                let ly0 = l1.rect.y as f32;
                let ly1 = l1.rect.y as f32 + (l1.size as f32) * 1.15;
                for &(sx0, sy0, sx1, sy1) in &route_segs {
                    let steps = 20usize;
                    for step in 0..=steps {
                        let t = (step as f32) / (steps as f32);
                        let px = sx0 as f32 + (sx1 - sx0) as f32 * t;
                        let py = sy0 as f32 + (sy1 - sy0) as f32 * t;
                        assert!(
                            !(px >= lx0 && px <= lx1 && py >= ly0 && py <= ly1),
                            "{name}: INV12 map label {:?} ink intersects route segment ({sx0},{sy0})->({sx1},{sy1}) at ({px:.1},{py:.1})",
                            l1.text
                        );
                    }
                }
            }

            let zebra_fills: Vec<BoxRect> = fills
                .iter()
                .filter(|&&(r, g)| g == PARCHMENT && r.x == 56 && r.w == 1152 && r.y >= 1014 && r.y < 1350)
                .map(|&(r, _)| r)
                .collect();
            assert!(!zebra_fills.is_empty(), "{name}: INV12 expected map zebra fills");
            for zf in &zebra_fills {
                assert_eq!(zf.h, 50, "{name}: INV12 map zebra fill height != 50");
                let has_div = lines.iter().any(|&(x0, y0, x1, y1, _, gr)| {
                    x0 == 56 && x1 == 1208 && y0 == zf.bottom() && y1 == zf.bottom() && gr == RULE
                });
                assert!(has_div, "{name}: INV12 map zebra row sliver at {zf:?}");
            }
            let row_divs: Vec<i16> = lines
                .iter()
                .filter(|&&(x0, y0, x1, y1, th, gr)| {
                    x0 == 56 && x1 == 1208 && y0 == y1 && y0 > 1014 && y0 <= 1350 && th == 1 && gr == RULE
                })
                .map(|&(_, y0, _, _, _, _)| y0)
                .collect();
            for pair in row_divs.windows(2) {
                assert_eq!(pair[1] - pair[0], 50, "{name}: INV12 map zebra stride != 50");
            }
        }

        if matches!(state.mode, Mode::Scores) {
            let zebra_fills: Vec<BoxRect> = fills
                .iter()
                .filter(|&&(r, g)| g == PARCHMENT && r.x == 56 && r.w == 1152 && r.y >= 1014 && r.y < 1420)
                .map(|&(r, _)| r)
                .collect();
            for zf in &zebra_fills {
                assert_eq!(zf.h, 60, "{name}: INV12 scores zebra fill height != 60");
                let has_div = lines.iter().any(|&(x0, y0, x1, y1, _, gr)| {
                    x0 == 56 && x1 == 1208 && y0 == zf.bottom() && y1 == zf.bottom() && gr == RULE
                });
                assert!(has_div, "{name}: INV12 scores zebra sliver at {zf:?}");
            }
            let row_divs: Vec<i16> = lines
                .iter()
                .filter(|&&(x0, y0, x1, y1, th, gr)| {
                    x0 == 56 && x1 == 1208 && y0 == y1 && y0 > 1014 && y0 <= 1420 && th == 1 && gr == RULE
                })
                .map(|&(_, y0, _, _, _, _)| y0)
                .collect();
            for pair in row_divs.windows(2) {
                assert_eq!(pair[1] - pair[0], 60, "{name}: INV12 scores zebra stride != 60");
            }
        }

        if is_dock_mode {
            let expected_label_y = centered_y(1474 + 112, 56, 20);
            for i in 0..5i16 {
                let sx = 34 + i * 242;
                let slot_box = BoxRect { x: sx, y: 1474, w: 228, h: 168 };
                let is_active = fills
                    .iter()
                    .any(|&(r, g)| r == BoxRect { x: sx, y: 1474 + 112, w: 228, h: 56 } && g == INK);
                let is_disabled = !is_active
                    && fills.iter().any(|&(r, g)| r == slot_box && g == PARCHMENT);
                if is_disabled {
                    let lbl = texts.iter().find(|t| slot_box.contains(t.rect)).expect("disabled dock label");
                    let diff = (optical_center(lbl.rect.y, lbl.size) - (1474.0 + 84.0)).abs();
                    assert!(diff <= 2.5, "{name}: INV12 disabled dock label off center by {diff:.2}px");
                } else {
                    if is_active {
                        assert!(
                            !fills.iter().any(|&(r, _)| r == BoxRect { x: sx + 5, y: 1479, w: 228, h: 168 }),
                            "{name}: INV12 active dock tab {i} must not cast drop shadow"
                        );
                    } else {
                        let has_border = strokes
                            .iter()
                            .any(|&(r, th, gr)| r == slot_box && th == 3 && gr == INK);
                        assert!(has_border, "{name}: INV12 dock slot {i} shifted from (y=1474, h=168)");
                    }
                    let icon = blits
                        .iter()
                        .find(|(a, _, dx, dy, _, _)| {
                            a == "icons_12.png" && *dx == sx + 70 && *dy >= 1474
                        })
                        .expect("dock icon");
                    assert_eq!(icon.3, 1487, "{name}: INV12 dock slot {i} icon y != 1487");
                    let lbl = texts.iter().find(|t| slot_box.contains(t.rect)).expect("dock label");
                    assert_eq!(lbl.rect.y, expected_label_y, "{name}: INV12 dock slot {i} baseline broken");
                    assert_eq!(lbl.size, 20, "{name}: INV12 dock slot {i} font size != 20");
                }
            }
        }
    }

    #[test]
    fn audit_all_15_modes_layout_invariants() {
        MOCK_KV.with(|m| m.borrow_mut().clear());

        let mut snapshots: Vec<(String, GameState)> = Vec::new();

        snapshots.push(("01_title".into(), GameState::new_title()));

        let mut month_def = GameState::new_title();
        month_def.start_profession(Profession::Carpenter);
        snapshots.push(("02_month_default".into(), month_def.clone()));

        let mut month_long = month_def;
        month_long.party[0].name = "Bartholomew J. Fox".into();
        snapshots.push(("03_month_long_leader".into(), month_long));

        let mut store_starter = GameState::new_title();
        store_starter.start_profession(Profession::Farmer);
        store_starter.pick_month(92, "April");
        snapshots.push(("04_store_matts_starter".into(), store_starter.clone()));

        let mut store_broke = store_starter.clone();
        store_broke.cash = 12;
        snapshots.push(("05_store_matts_broke".into(), store_broke));

        let mut store_one_kit = store_starter;
        store_one_kit.cash = 180;
        snapshots.push(("05b_store_matts_one_kit".into(), store_one_kit));

        let mut store_walla_rich = GameState::new_title();
        store_walla_rich.mode = Mode::Store { fort_idx: 15, price_pct: 250 };
        store_walla_rich.cash = 1_600;
        store_walla_rich.oxen = 12;
        store_walla_rich.horses = 12;
        store_walla_rich.food = 2_500;
        store_walla_rich.clothes = 20;
        store_walla_rich.ammo = 600;
        snapshots.push(("06_store_walla_walla_rich".into(), store_walla_rich.clone()));

        let mut store_walla_mixed = store_walla_rich;
        store_walla_mixed.cash = 30;
        snapshots.push(("07_store_walla_walla_mixed".into(), store_walla_mixed));

        let mut trail_oxen = GameState::new_title();
        trail_oxen.mode = Mode::Trail;
        snapshots.push(("08_trail_oxen_only".into(), trail_oxen.clone()));

        let mut trail_dual = trail_oxen.clone();
        trail_dual.oxen = 10;
        trail_dual.horses = 10;
        trail_dual.preferred_team = DraftTeam::Horses;
        trail_dual.next_landmark_idx = LANDMARKS.len() - 1;
        trail_dual.miles = 1_960;
        trail_dual.pace = Pace::Strenuous;
        trail_dual.rations = Rations::Meager;
        trail_dual.weather = "rain".into();
        trail_dual.log("Crossed The Dalles after a hard mountain descent.");
        trail_dual.log("Traded winter coats for salted pork at Fort Walla Walla.");
        trail_dual.log("Caulked the wagon seams across Snake River.");
        snapshots.push(("09_trail_dual_willamette".into(), trail_dual));

        let mut trail_end = trail_oxen;
        trail_end.ammo = 0;
        trail_end.pace = Pace::Grueling;
        trail_end.rations = Rations::BareBones;
        trail_end.weather = "snow".into();
        trail_end.miles = TOTAL_MILES;
        trail_end.party[1].illness = Some("Dysentery".into());
        snapshots.push(("10_trail_no_ammo_mile_2040".into(), trail_end));

        let mut ev_part_ok = GameState::new_title();
        ev_part_ok.mode = Mode::Event;
        ev_part_ok.active_event = Some(TrailEvent::BrokenPart { part: "Wheel".into() });
        snapshots.push(("11_event_broken_part_enabled".into(), ev_part_ok.clone()));

        let mut ev_part_no = ev_part_ok;
        ev_part_no.tongues = 0;
        ev_part_no.active_event = Some(TrailEvent::BrokenPart { part: "Tongue".into() });
        snapshots.push(("12_event_broken_part_disabled".into(), ev_part_no));

        let mut ev_ill = GameState::new_title();
        ev_ill.mode = Mode::Event;
        ev_ill.party[0].name = "Bartholomew J. Fox".into();
        ev_ill.active_event = Some(TrailEvent::IllnessStrike { member_idx: 0, illness: "Exhaustion".into() });
        snapshots.push(("13_event_illness_long_name".into(), ev_ill));

        let mut ev_alkali = GameState::new_title();
        ev_alkali.mode = Mode::Event;
        ev_alkali.active_event = Some(TrailEvent::AlkaliWater);
        snapshots.push(("14_event_alkali".into(), ev_alkali));

        let mut ev_berries = GameState::new_title();
        ev_berries.mode = Mode::Event;
        ev_berries.active_event = Some(TrailEvent::WildBerries);
        snapshots.push(("15_event_berries".into(), ev_berries));

        let mut ev_trader_ok = GameState::new_title();
        ev_trader_ok.mode = Mode::Event;
        ev_trader_ok.clothes = 4;
        ev_trader_ok.active_event = Some(TrailEvent::PassingTrader {
            offer_item: "food".into(),
            offer_qty: 90,
            ask_item: "clothes".into(),
            ask_qty: 1,
        });
        snapshots.push(("16_event_trader_enabled".into(), ev_trader_ok.clone()));

        let mut ev_trader_no = ev_trader_ok;
        ev_trader_no.clothes = 0;
        snapshots.push(("17_event_trader_disabled".into(), ev_trader_no));

        let mut ev_thief_ok = GameState::new_title();
        ev_thief_ok.mode = Mode::Event;
        ev_thief_ok.ammo = 20;
        ev_thief_ok.active_event = Some(TrailEvent::MidnightThief);
        snapshots.push(("18_event_thief_enabled".into(), ev_thief_ok.clone()));

        let mut ev_thief_no = ev_thief_ok;
        ev_thief_no.ammo = 2;
        snapshots.push(("19_event_thief_disabled".into(), ev_thief_no));

        let mut ev_grave = GameState::new_title();
        ev_grave.mode = Mode::Event;
        ev_grave.active_event = Some(TrailEvent::RoadsideGrave {
            name: "Bartholomew J. Fox".into(),
            epitaph: "Rest easy beneath the prairie stars; we carried your wagon west to Oregon.".into(),
            date: "Sep 15, 1848".into(),
        });
        snapshots.push(("20_event_roadside_grave".into(), ev_grave));

        let mut ev_none = GameState::new_title();
        ev_none.mode = Mode::Event;
        ev_none.active_event = None;
        snapshots.push(("20b_event_none".into(), ev_none));

        let mut river_ok = GameState::new_title();
        river_ok.mode = Mode::River { landmark_idx: 1, depth_tenths: 28, width_ft: 620, ferry_cost: 5 };
        river_ok.cash = 500;
        snapshots.push(("21_river_shallow_can_ferry".into(), river_ok));

        let mut river_broke = GameState::new_title();
        river_broke.mode = Mode::River { landmark_idx: 12, depth_tenths: 54, width_ft: 980, ferry_cost: 6 };
        river_broke.cash = 2;
        snapshots.push(("22_river_deep_broke".into(), river_broke));

        let mut fork_sp = GameState::new_title();
        fork_sp.miles = 932;
        fork_sp.mode = Mode::Fork { landmark_idx: 7 };
        snapshots.push(("23_fork_south_pass".into(), fork_sp));

        let mut fork_bm = GameState::new_title();
        fork_bm.miles = 1_808;
        fork_bm.mode = Mode::Fork { landmark_idx: 14 };
        snapshots.push(("24_fork_blue_mountains".into(), fork_bm));

        let mut ffork_ok = GameState::new_title();
        ffork_ok.miles = 1_933;
        ffork_ok.cash = 50;
        ffork_ok.mode = Mode::FinalFork;
        snapshots.push(("25_final_fork_can_toll".into(), ffork_ok.clone()));

        let mut ffork_no = ffork_ok;
        ffork_no.cash = 5;
        snapshots.push(("26_final_fork_broke".into(), ffork_no));

        let mut camp = GameState::new_title();
        camp.mode = Mode::Camp;
        camp.party[0].name = "Bartholomew J. Fox".into();
        camp.party[1].illness = Some("Broken Leg".into());
        camp.party[1].hp = 32;
        camp.party[2].alive = false;
        camp.party[2].hp = 0;
        camp.party[3].hp = 20;
        snapshots.push(("27_camp_healthy_and_sick".into(), camp));

        let mut hunt_plains = GameState::new_title();
        hunt_plains.miles = 320;
        hunt_plains.ammo = 60;
        hunt_plains.open_hunt();
        snapshots.push(("28_hunt_plains_all_alive".into(), hunt_plains));

        let mut hunt_mtn = GameState::new_title();
        hunt_mtn.miles = 1_100;
        hunt_mtn.ammo = 3;
        hunt_mtn.open_hunt();
        hunt_mtn.hunt_targets[0].alive = false;
        hunt_mtn.mode = Mode::Hunt {
            shots_left: 2,
            meat_hauled: 65,
            last_msg: "CRACK! Clean shot on Rocky Mountain Elk! Packed +65 lb of fresh meat.".into(),
        };
        snapshots.push(("29_hunt_mountains_mixed".into(), hunt_mtn.clone()));

        let mut hunt_done = hunt_mtn;
        hunt_done.mode = Mode::Hunt {
            shots_left: 0,
            meat_hauled: 100,
            last_msg: "All shots spent. Pack your meat back to the wagon.".into(),
        };
        snapshots.push(("30_hunt_no_shots".into(), hunt_done));

        let mut sup_single = GameState::new_title();
        sup_single.mode = Mode::Supplies;
        sup_single.cash = 1_600;
        snapshots.push(("31_supplies_single_team".into(), sup_single.clone()));

        let mut sup_max = sup_single;
        sup_max.oxen = 12;
        sup_max.horses = 12;
        sup_max.food = 2_500;
        sup_max.clothes = 20;
        sup_max.ammo = 600;
        snapshots.push(("32_supplies_dual_team_max".into(), sup_max));

        let mut grave_unsaved = GameState::new_title();
        grave_unsaved.miles = 740;
        grave_unsaved.mode = Mode::Grave {
            member_name: "Bartholomew J. Fox".into(),
            cause: "Dysentery".into(),
            epitaph_saved: false,
        };
        snapshots.push(("33_grave_unsaved".into(), grave_unsaved.clone()));

        let mut grave_saved = grave_unsaved;
        grave_saved.mode = Mode::Grave {
            member_name: "Bartholomew J. Fox".into(),
            cause: "Dysentery".into(),
            epitaph_saved: true,
        };
        snapshots.push(("34_grave_saved".into(), grave_saved));

        let mut victory = GameState::new_title();
        victory.profession = Profession::Farmer;
        victory.miles = TOTAL_MILES;
        victory.oxen = 6;
        victory.horses = 4;
        victory.mode = Mode::Victory { final_score: 11_850 };
        snapshots.push(("35_victory".into(), victory));

        let mut gameover = GameState::new_title();
        gameover.miles = 1_648;
        gameover.mode = Mode::GameOver {
            reason: "Tobias perished of Exhaustion at mile 1648. None of your wagon party survived the trail.".into(),
        };
        snapshots.push(("36_gameover".into(), gameover));

        let mut scores_empty = GameState::new_title();
        scores_empty.mode = Mode::Scores;
        audit_snapshot("37_scores_empty", &scores_empty);

        for &(gm, nm) in &[
            (102u32, "Ezra"),
            (554, "Clara"),
            (932, "Silas"),
            (1_534, "Martha"),
            (1_933, "Tobias"),
        ] {
            save_grave(GraveRecord {
                miles: gm,
                name: nm.into(),
                cause: "Cholera".into(),
                date: "Jul 4, 1848".into(),
                epitaph: "Gone west.".into(),
            });
        }

        for &(page, mi, label) in &[
            (0usize, 0u32, "38_map_page0_start"),
            (0usize, 932u32, "39_map_page0_south_pass"),
            (1usize, 1_200u32, "40_map_page1_mid"),
            (2usize, TOTAL_MILES, "41_map_page2_oregon_city"),
        ] {
            let mut mp = GameState::new_title();
            mp.mode = Mode::Map;
            mp.map_page = page;
            mp.miles = mi;
            snapshots.push((label.into(), mp));
        }

        for i in 0..6u32 {
            save_score(ScoreEntry {
                leader: format!("Bartholomew Fox #{i}"),
                profession: Profession::Farmer.label().into(),
                score: 11_850 - i * 420,
                date: "Oct 15, 1848".into(),
                survivors: 5,
            });
        }
        let mut scores_pop = GameState::new_title();
        scores_pop.mode = Mode::Scores;
        snapshots.push(("42_scores_populated".into(), scores_pop));

        for (label, st) in &snapshots {
            audit_snapshot(label, st);
        }
    }

    #[test]
    fn arena_cache_and_compact_json_invariants() {
        MOCK_KV.with(|m| m.borrow_mut().clear());
        CACHED_STATE.with(|s| *s.borrow_mut() = None);
        calico_reset_scratch();

        let first_ptr = calico_alloc(64);
        assert!(first_ptr != 0);
        SCRATCH.with(|cell| {
            assert_eq!(cell.borrow().len(), 64);
        });
        let second_ptr = calico_alloc(13);
        assert!(second_ptr != 0);
        SCRATCH.with(|cell| {
            assert_eq!(cell.borrow().len(), 80);
        });
        calico_reset_scratch();
        for _ in 0..50 {
            let p = calico_alloc(128);
            assert!(p != 0);
            calico_reset_scratch();
        }
        SCRATCH.with(|cell| {
            let arena = cell.borrow();
            assert_eq!(arena.len(), 0);
            assert_eq!(arena.capacity(), 65_536);
        });

        let init_json = dispatch_event(PluginEvent::Init);
        let init_str = String::from_utf8(init_json).expect("utf8 json");
        assert!(!init_str.contains("\"flip_x\":false"));
        assert!(!init_str.contains("\"tile\":false"));
        assert!(!init_str.contains("\"bob_y_px\":0"));
        assert!(!init_str.contains("\"scroll_x_per_frame\":0"));
        assert!(!init_str.contains("\"frame_count\":0"));
        assert!(init_str.contains("\"tex_birch.png\""));
        assert_eq!(init_str.matches("\"tex_birch.png\"").count(), 7);

        let _ = dispatch_event(PluginEvent::Action { id: "prof:carpenter".into() });
        let saved_after_prof = kv_get(KV_SAVE_KEY).expect("saved after prof");

        let _ = dispatch_event(PluginEvent::Init);
        assert_eq!(kv_get(KV_SAVE_KEY).as_deref(), Some(saved_after_prof.as_str()));

        let _ = dispatch_event(PluginEvent::ConfigChanged);
        assert_eq!(kv_get(KV_SAVE_KEY).as_deref(), Some(saved_after_prof.as_str()));

        let _ = dispatch_event(PluginEvent::Action { id: "open_scores".into() });
        assert_eq!(kv_get(KV_SAVE_KEY).as_deref(), Some(saved_after_prof.as_str()));

        let _ = dispatch_event(PluginEvent::Action { id: "map_next".into() });
        assert_eq!(kv_get(KV_SAVE_KEY).as_deref(), Some(saved_after_prof.as_str()));

        let _ = dispatch_event(PluginEvent::Action { id: "map_prev".into() });
        assert_eq!(kv_get(KV_SAVE_KEY).as_deref(), Some(saved_after_prof.as_str()));

        let _ = dispatch_event(PluginEvent::CanvasTap { x: 10, y: 10 });
        assert_eq!(kv_get(KV_SAVE_KEY).as_deref(), Some(saved_after_prof.as_str()));

        let _ = calico_alloc(32);
        let packed = calico_handle_event(0, 0);
        let out_len = ((packed as u64) & 0xFFFF_FFFF) as usize;
        assert!(out_len > 100);
        LAST_OUT.with(|slot| {
            let bytes = slot.borrow();
            assert_eq!(bytes.len(), out_len);
            let parsed: serde_json::Value = serde_json::from_slice(&bytes).expect("valid view json");
            assert_eq!(parsed["title"], "Oregon Trail");
        });
        SCRATCH.with(|cell| {
            assert_eq!(cell.borrow().len(), 0);
        });
    }
}
