pub const TOTAL_MILES: u32 = 2_040;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LandmarkKind {
    Town,
    River {
        base_depth_tenths: u32,
        width_ft: u32,
        ferry_cost: u32,
    },
    Fort {
        price_pct: u32,
    },
    Monument,
    Fork {
        opt_a_label: &'static str,
        opt_a_desc: &'static str,
        opt_a_next_idx: usize,
        opt_b_label: &'static str,
        opt_b_desc: &'static str,
        opt_b_next_idx: usize,
    },
    FinalFork,
    Goal,
}

#[derive(Clone, Copy)]
pub struct Landmark {
    pub miles: u32,
    pub name: &'static str,
    pub biome: &'static str,
    pub kind: LandmarkKind,
    pub note: &'static str,
    pub local_tip: &'static str,
}

pub const LANDMARKS: &[Landmark] = &[
    Landmark {
        miles: 0,
        name: "Independence, MO",
        biome: "prairie",
        kind: LandmarkKind::Town,
        note: "Outfit your covered wagon before leaving the Missouri frontier.",
        local_tip: "Matt says: Buy at least 2 yokes of oxen, 400 lb of food, and spare axles.",
    },
    Landmark {
        miles: 102,
        name: "Kansas River Crossing",
        biome: "prairie",
        kind: LandmarkKind::River {
            base_depth_tenths: 34,
            width_ft: 620,
            ferry_cost: 5,
        },
        note: "Broad muddy waters fed by spring prairie runoff.",
        local_tip: "Ferryman: Never ford water over 3 feet deep unless you wish to swim.",
    },
    Landmark {
        miles: 185,
        name: "Big Blue River",
        biome: "prairie",
        kind: LandmarkKind::River {
            base_depth_tenths: 27,
            width_ft: 240,
            ferry_cost: 5,
        },
        note: "Clear sandy ford bordered by cottonwood groves.",
        local_tip: "Scout: Caulking works well on calm water, but swift currents tip wagons.",
    },
    Landmark {
        miles: 304,
        name: "Fort Kearney",
        biome: "prairie",
        kind: LandmarkKind::Fort { price_pct: 125 },
        note: "Adobe army post guarding the Platte River valley road.",
        local_tip: "Corporal: Fill rations keep cholera and dysentery at bay on long stretches.",
    },
    Landmark {
        miles: 554,
        name: "Chimney Rock",
        biome: "plains",
        kind: LandmarkKind::Monument,
        note: "A 300-foot sandstone spire visible for forty miles across the plains.",
        local_tip: "Pioneer: Bison herds roam thick here. Save bullets for big game.",
    },
    Landmark {
        miles: 640,
        name: "Fort Laramie",
        biome: "plains",
        kind: LandmarkKind::Fort { price_pct: 150 },
        note: "Busy fur-trading stockade where the plains meet the Laramie foothills.",
        local_tip: "Trader: Prices double past the Rockies. Stock clothing before mountain frost.",
    },
    Landmark {
        miles: 830,
        name: "Independence Rock",
        biome: "plains",
        kind: LandmarkKind::Monument,
        note: "Great granite whaleback carved with thousands of pioneer names.",
        local_tip: "Old-timer: Reach this rock by July 4 or risk autumn blizzards ahead.",
    },
    Landmark {
        miles: 932,
        name: "South Pass",
        biome: "mountains",
        kind: LandmarkKind::Fork {
            opt_a_label: "Head to Fort Bridger",
            opt_a_desc: "125 miles southwest to resupply at Jim Bridger's trading post.",
            opt_a_next_idx: 8,
            opt_b_label: "Take Sublette Cutoff",
            opt_b_desc: "Skip Fort Bridger and push directly toward the Green River.",
            opt_b_next_idx: 9,
        },
        note: "Wide grassy saddle across the Continental Divide at 7,550 feet.",
        local_tip: "Guide: Fort Bridger costs extra miles but saves wagons low on wheels or food.",
    },
    Landmark {
        miles: 1_057,
        name: "Fort Bridger",
        biome: "mountains",
        kind: LandmarkKind::Fort { price_pct: 175 },
        note: "Log trading post and blacksmith shop run by mountain man Jim Bridger.",
        local_tip: "Blacksmith: Check your axles and tongues before the steep western descents.",
    },
    Landmark {
        miles: 1_151,
        name: "Green River Crossing",
        biome: "mountains",
        kind: LandmarkKind::River {
            base_depth_tenths: 48,
            width_ft: 410,
            ferry_cost: 5,
        },
        note: "Cold, swift mountain river rushing south from the Wind River range.",
        local_tip: "Ferryman: Snowmelt swells this channel fast. Five dollars buys dry flour.",
    },
    Landmark {
        miles: 1_295,
        name: "Soda Springs",
        biome: "mountains",
        kind: LandmarkKind::Monument,
        note: "Effervescent natural mineral springs hissing out of limestone vents.",
        local_tip: "Traveler: Let your oxen drink and rest a day before the lava plains.",
    },
    Landmark {
        miles: 1_352,
        name: "Fort Hall",
        biome: "canyon",
        kind: LandmarkKind::Fort { price_pct: 200 },
        note: "Hudson's Bay Company outpost beside the Snake River plains.",
        local_tip: "Factor: The Snake River crossing ahead is the widest water on the trail.",
    },
    Landmark {
        miles: 1_534,
        name: "Snake River Crossing",
        biome: "canyon",
        kind: LandmarkKind::River {
            base_depth_tenths: 54,
            width_ft: 980,
            ferry_cost: 6,
        },
        note: "Nearly a thousand feet of deep canyon current swirling past islands.",
        local_tip: "Shoshone guide: Hire a guide or wait out high water; never ford blindly.",
    },
    Landmark {
        miles: 1_648,
        name: "Fort Boise",
        biome: "canyon",
        kind: LandmarkKind::Fort { price_pct: 225 },
        note: "Adobe outpost on the Boise River before the climb into the Blue Mountains.",
        local_tip: "Merchant: Last fair chance for warm coats before the Blue Mountain snows.",
    },
    Landmark {
        miles: 1_808,
        name: "Blue Mountains",
        biome: "mountains",
        kind: LandmarkKind::Fork {
            opt_a_label: "Descend to Fort Walla Walla",
            opt_a_desc: "55 miles to trade for food and parts at the Columbia post.",
            opt_a_next_idx: 15,
            opt_b_label: "Push straight to The Dalles",
            opt_b_desc: "125 miles along the rugged high ridge toward the Columbia gorge.",
            opt_b_next_idx: 16,
        },
        note: "Steep pine-timbered peaks where early snowstorms trap late wagons.",
        local_tip: "Scout: Steady pace and warm clothing save limbs on these icy slopes.",
    },
    Landmark {
        miles: 1_863,
        name: "Fort Walla Walla",
        biome: "canyon",
        kind: LandmarkKind::Fort { price_pct: 250 },
        note: "Stockade overlooking the junction of the Walla Walla and Columbia rivers.",
        local_tip: "Trader: Keep $10 handy if you want to take Sam Barlow's toll road.",
    },
    Landmark {
        miles: 1_933,
        name: "The Dalles",
        biome: "valley",
        kind: LandmarkKind::FinalFork,
        note: "End of the open wagon road. Choose the Barlow Toll Road or raft the Columbia.",
        local_tip: "Boatman: Rafting is free and fast, but submerged boulders split wooden hulls.",
    },
    Landmark {
        miles: TOTAL_MILES,
        name: "Willamette Valley, Oregon",
        biome: "valley",
        kind: LandmarkKind::Goal,
        note: "Green valley of Oregon City beneath Mount Hood. You made it!",
        local_tip: "Welcome to Oregon! Your farmstead awaits along the Willamette River.",
    },
];

pub const DEFAULT_NAMES: [&str; 5] = ["Ezra", "Clara", "Silas", "Martha", "Tobias"];

pub const ILLNESSES: [&str; 7] = [
    "Dysentery",
    "Cholera",
    "Typhoid",
    "Measles",
    "Exhaustion",
    "Snakebite",
    "Broken Leg",
];

pub const STORE_ITEMS: &[(&str, &str, &str, u32, u32)] = &[
    ("oxen", "Oxen Yoke (+2)", "Tough pullers for rivers and passes", 40, 2),
    ("horses", "Draft Horses (+2)", "Faster daily miles across the plains", 65, 2),
    ("food", "Food (+100 lb)", "Flour, salt pork, and dried beans", 20, 100),
    ("clothes", "Winter Clothes (+2)", "Protects party in mountain frost", 20, 2),
    ("ammo", "Rifle Ammo (+40)", "Black powder and lead for hunting", 4, 40),
    ("wheel", "Spare Wheel (+1)", "Replaces snapped wooden spokes", 10, 1),
    ("axle", "Spare Axle (+1)", "Fixes cracked iron-shod axles", 10, 1),
    ("tongue", "Spare Tongue (+1)", "Rebuilds a shattered hitch tongue", 10, 1),
];

pub fn biome_for_miles(miles: u32) -> &'static str {
    match miles {
        0..=449 => "prairie",
        450..=899 => "plains",
        900..=1_449 => "mountains",
        1_450..=1_849 => "canyon",
        _ => "valley",
    }
}

pub fn format_1848_date(day_of_year: u32) -> String {
    const MONTHS: [(&str, u32); 12] = [
        ("Jan", 31),
        ("Feb", 29),
        ("Mar", 31),
        ("Apr", 30),
        ("May", 31),
        ("Jun", 30),
        ("Jul", 31),
        ("Aug", 31),
        ("Sep", 30),
        ("Oct", 31),
        ("Nov", 30),
        ("Dec", 31),
    ];
    let mut rem = day_of_year;
    let mut year = 1848u32;
    while rem >= 366 {
        rem -= 366;
        year += 1;
    }
    for (name, days) in MONTHS {
        if rem < days {
            return format!("{name} {}, {year}", rem + 1);
        }
        rem -= days;
    }
    format!("Dec 31, {year}")
}
