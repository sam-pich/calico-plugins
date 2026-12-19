use crate::cloze::extract_cloze_ordinals;
use crate::model::{
    AppMeta, Card, CardState, DeckMeta, DeckOptions, Note, NoteType, RevLogEntry, SchedulerKind,
    SECONDS_PER_DAY,
};

pub fn seed_starter_collection(
    meta: &mut AppMeta,
    notes: &mut Vec<Note>,
    cards: &mut Vec<Card>,
    revlog: &mut Vec<RevLogEntry>,
    now_epoch: i64,
) {
    notes.clear();
    cards.clear();
    revlog.clear();
    meta.decks.clear();
    meta.next_note_id = 1;
    meta.next_card_id = 1;
    meta.next_revlog_id = 1;
    meta.forgotten_today_ids.clear();

    let today_day = now_epoch / SECONDS_PER_DAY;
    meta.daily.day = today_day;
    meta.daily.reviewed = 14;
    meta.daily.passed = 12;
    meta.daily.new_by_deck.clear();
    meta.daily.rev_by_deck.clear();

    let fsrs_opts = DeckOptions {
        scheduler: SchedulerKind::Fsrs5,
        desired_retention: meta.default_retention.clamp(0.70, 0.97),
        ..DeckOptions::default()
    };
    let sm2_opts = DeckOptions {
        scheduler: SchedulerKind::Sm2,
        ..DeckOptions::default()
    };

    // Hierarchical decks showing nested `::` tree structure
    meta.decks.push(DeckMeta::new("World::Capitals", fsrs_opts.clone()));
    meta.decks.push(DeckMeta::new("Japanese::JLPT N5::Vocab", fsrs_opts.clone()));
    meta.decks.push(DeckMeta::new("CS::Rust & Systems", fsrs_opts.clone()));
    meta.decks.push(DeckMeta::new("Medicine::Cell Biology", sm2_opts));

    let mut add = |deck: &str,
                   nt: NoteType,
                   front: &str,
                   back: &str,
                   extra: &str,
                   tags: &[&str],
                   marked: bool,
                   setup: &mut dyn FnMut(&mut Card, usize)| {
        let nid = meta.next_note_id;
        meta.next_note_id += 1;
        notes.push(Note {
            id: nid,
            note_type: nt,
            deck: deck.to_string(),
            front: front.to_string(),
            back: back.to_string(),
            extra: extra.to_string(),
            tags: tags.iter().map(|s| (*s).to_string()).collect(),
            marked,
            remote_note_id: None,
            created_epoch: now_epoch - 35 * SECONDS_PER_DAY + (nid as i64 * 3600),
        });
        let ords: Vec<u16> = match nt {
            NoteType::Basic | NoteType::TypeIn => vec![0],
            NoteType::BasicReversed => vec![0, 1],
            NoteType::Cloze => {
                let found = extract_cloze_ordinals(front);
                if found.is_empty() {
                    vec![1]
                } else {
                    found
                }
            }
        };
        for (idx, ord) in ords.into_iter().enumerate() {
            let cid = meta.next_card_id;
            meta.next_card_id += 1;
            let mut c = Card::new(cid, nid, deck, ord, now_epoch);
            setup(&mut c, idx);
            cards.push(c);
        }
    };

    // -------------------------------------------------------------------------
    // 1. World::Capitals (Basic + BasicReversed) -> 12 cards
    // -------------------------------------------------------------------------
    let rev_pairs: [(&str, &str, &str, u32); 6] = [
        ("Capital of <b>Japan</b>", "Tokyo", "Largest metropolitan area in the world.", 28),
        ("Capital of <b>Portugal</b>", "Lisbon", "Westernmost capital on mainland Europe.", 0),
        ("Capital of <b>Ethiopia</b>", "Addis Ababa", "Hosts the African Union headquarters.", 12),
        ("Capital of <b>Canada</b>", "Ottawa", "Located along the Ottawa River in Ontario.", 34),
        ("Capital of <b>New Zealand</b>", "Wellington", "Southernmost capital of a sovereign state.", 5),
        ("Capital of <b>Argentina</b>", "Buenos Aires", "Known for Plaza de Mayo & tango heritage.", 0),
    ];
    for (i, (f, b, e, ivl)) in rev_pairs.iter().enumerate() {
        let mut s = |c: &mut Card, idx: usize| {
            if *ivl >= 21 && idx == 0 {
                c.state = CardState::Review;
                c.interval_days = *ivl;
                c.stability = *ivl as f64 * 1.05;
                c.difficulty = 4.2;
                c.reps = 5;
                c.last_review_epoch = Some(now_epoch - (*ivl as i64) * SECONDS_PER_DAY);
                c.due_epoch = if i == 0 {
                    now_epoch - 3600
                } else {
                    now_epoch + ((i as i64) + 2) * SECONDS_PER_DAY
                };
            } else if *ivl > 0 && idx == 0 {
                c.state = CardState::Review;
                c.interval_days = *ivl;
                c.stability = *ivl as f64;
                c.difficulty = 5.4;
                c.reps = 3;
                c.last_review_epoch = Some(now_epoch - (*ivl as i64) * SECONDS_PER_DAY);
                c.due_epoch = now_epoch - 1800;
            } else if i == 1 && idx == 1 {
                c.state = CardState::Learning;
                c.step_index = 0;
                c.stability = 0.8;
                c.difficulty = 5.8;
                c.reps = 1;
                c.due_epoch = now_epoch - 300;
            } else {
                c.state = CardState::New;
                c.due_epoch = now_epoch + (i as i64);
            }
            if i == 2 && idx == 0 {
                c.flag = 3; // Green flag
            }
        };
        add("World::Capitals", NoteType::BasicReversed, f, b, e, &["geography", "capitals"], i == 4, &mut s);
    }

    // -------------------------------------------------------------------------
    // 2. Japanese::JLPT N5::Vocab (Furigana + Audio + Hints) -> 12 cards
    // -------------------------------------------------------------------------
    let jp_cards: [(&str, &str, &str, &str); 12] = [
        ("<ruby>yomu<rt>yo·mu</rt></ruby> [sound:yomu.mp3]<br>{{hint:Hon o ____ (verb, u-verb)}}", "to read", "Example: Hon o yomu — to read a book", "verb"),
        ("<ruby>kaku<rt>ka·ku</rt></ruby> [sound:kaku.mp3]", "to write; to draw", "Example: Tegami o kaku — to write a letter", "verb"),
        ("<ruby>toshokan<rt>to·sho·kan</rt></ruby> [sound:toshokan.mp3]<br>{{hint:Quiet building where books live}}", "library", "Example: Toshokan de benkyou shimasu.", "noun"),
        ("<ruby>shinbun<rt>shi·n·bu·n</rt></ruby> [sound:shinbun.mp3]", "newspaper", "Example: Maiasa shinbun o yomimasu.", "noun"),
        ("<ruby>densha<rt>de·n·sha</rt></ruby> [sound:densha.mp3]", "electric train", "Example: Densha de Tokyo e ikimasu.", "noun"),
        ("<ruby>shizuka<rt>shi·zu·ka</rt></ruby> [sound:shizuka.mp3]", "quiet; peaceful", "na-adjective · shizuka na heya (a quiet room)", "adj"),
        ("<ruby>kirei<rt>ki·re·i</rt></ruby> [sound:kirei.mp3]", "pretty; clean", "na-adjective (deceptively ends in -ei!)", "adj"),
        ("<ruby>asagohan<rt>a·sa·go·ha·n</rt></ruby> [sound:asagohan.mp3]", "breakfast", "Literal breakdown: asa (morning) + gohan (rice)", "noun"),
        ("<ruby>jikan<rt>ji·ka·n</rt></ruby> [sound:jikan.mp3]", "time; hour", "Example: Jikan ga arimasen — I have no time.", "noun"),
        ("<ruby>ongaku<rt>o·n·ga·ku</rt></ruby> [sound:ongaku.mp3]", "music", "Example: Kurashikku ongaku ga suki desu.", "noun"),
        ("<ruby>hikouki<rt>hi·ko·u·ki</rt></ruby> [sound:hikouki.mp3]<br>{{hint:Flies across the sky}}", "airplane", "Example: Hikouki de Kyoto e iku.", "noun"),
        ("<ruby>mainichi<rt>ma·i·ni·chi</rt></ruby> [sound:mainichi.mp3]", "every day", "Example: Mainichi kanji o renshuu suru.", "adv"),
    ];
    for (i, (f, b, e, tag)) in jp_cards.iter().enumerate() {
        let mut s = |c: &mut Card, _| match i {
            0 | 1 => {
                c.state = CardState::Learning;
                c.step_index = 0;
                c.stability = 1.1;
                c.difficulty = 5.2;
                c.reps = 1;
                c.due_epoch = now_epoch - 120;
                if i == 0 {
                    c.flag = 1; // Red flag
                }
            }
            2..=4 => {
                let ivl = [7u32, 24, 15][i - 2];
                c.state = CardState::Review;
                c.interval_days = ivl;
                c.stability = f64::from(ivl) * 1.1;
                c.difficulty = 4.9;
                c.reps = 4;
                c.last_review_epoch = Some(now_epoch - i64::from(ivl) * SECONDS_PER_DAY);
                c.due_epoch = if i == 2 {
                    now_epoch - 600
                } else {
                    now_epoch + (i as i64 - 2) * 3 * SECONDS_PER_DAY
                };
            }
            _ => {
                c.state = CardState::New;
                c.due_epoch = now_epoch + (i as i64);
            }
        };
        add(
            "Japanese::JLPT N5::Vocab",
            NoteType::Basic,
            f,
            b,
            e,
            &["japanese", "jlpt-n5", tag],
            i == 3,
            &mut s,
        );
    }

    // -------------------------------------------------------------------------
    // 3. CS::Rust & Systems (Multi-Cloze + Type-In) -> 14 cards
    // -------------------------------------------------------------------------
    let cs_cloze: [(&str, &str); 5] = [
        ("In Rust, every value has exactly one {{c1::owner}}, and references are either many {{c2::shared (&T)}} or one {{c3::exclusive (&mut T)}}.", "Borrow checker prevents data races at compile time."),
        ("{{c1::Zero-cost abstractions}} guarantee that high-level code compiles down with {{c2::no runtime overhead}}.", "Attributed to Bjarne Stroustrup and embraced by Rust."),
        ("An E-Ink controller updates via {{c1::electrophoretic microcapsules}} containing charged {{c2::black and white}} pigment.", "Retains image with zero power when idle."),
        ("FSRS-5 models memory with {{c1::stability}} (days until R=90%) and {{c2::difficulty}} (1.0 to 10.0).", "Uses 19 trainable weights plus short-term same-day update."),
        ("In SQLite, {{c1::WAL mode}} allows concurrent {{c2::readers}} alongside a single writer.", "Write-Ahead Logging appends commits before checkpointing."),
    ];
    for (i, (f, e)) in cs_cloze.iter().enumerate() {
        let mut s = |c: &mut Card, idx: usize| {
            if i == 0 && idx == 0 {
                c.state = CardState::Review;
                c.interval_days = 18;
                c.stability = 19.2;
                c.difficulty = 3.8;
                c.reps = 5;
                c.last_review_epoch = Some(now_epoch - 18 * SECONDS_PER_DAY);
                c.due_epoch = now_epoch - 900;
            } else if i == 1 && idx == 0 {
                c.state = CardState::Review;
                c.interval_days = 32;
                c.stability = 34.0;
                c.difficulty = 3.4;
                c.reps = 6;
                c.last_review_epoch = Some(now_epoch - 32 * SECONDS_PER_DAY);
                c.due_epoch = now_epoch + 5 * SECONDS_PER_DAY;
            } else if i == 2 && idx == 0 {
                c.state = CardState::Relearning;
                c.step_index = 0;
                c.stability = 2.1;
                c.difficulty = 6.9;
                c.reps = 4;
                c.lapses = 2;
                c.due_epoch = now_epoch - 180;
            } else {
                c.state = CardState::New;
                c.due_epoch = now_epoch + (i as i64 * 10 + idx as i64);
            }
        };
        add("CS::Rust & Systems", NoteType::Cloze, f, "", e, &["cs", "rust"], false, &mut s);
    }

    let cs_type: [(&str, &str, &str); 3] = [
        ("Type the Rust trait that allows transferring values safely across thread boundaries:\n{{type:Send}}", "Send", "Compare with Sync (&T safe across threads)."),
        ("Type the HTTP status code meaning \"No Content\":\n{{type:204}}", "204", "Commonly returned by REST PUT/DELETE endpoints."),
        ("Type the asymptotic time complexity of binary search:\n{{type:O(log n)}}", "O(log n)", "Requires sorted random-access storage."),
    ];
    for (i, (f, b, e)) in cs_type.iter().enumerate() {
        let mut s = |c: &mut Card, _| {
            if i == 0 {
                c.state = CardState::New;
                c.flag = 4; // Blue flag
                c.due_epoch = now_epoch;
            } else {
                c.state = CardState::Review;
                c.interval_days = 9 + i as u32 * 7;
                c.stability = c.interval_days as f64;
                c.difficulty = 4.6;
                c.reps = 3;
                c.last_review_epoch = Some(now_epoch - i64::from(c.interval_days) * SECONDS_PER_DAY);
                c.due_epoch = now_epoch + (i as i64) * SECONDS_PER_DAY;
            }
        };
        add("CS::Rust & Systems", NoteType::TypeIn, f, b, e, &["cs", "type-in"], false, &mut s);
    }

    // -------------------------------------------------------------------------
    // 4. Medicine::Cell Biology (Cloze + Leech + Flag + Suspended) -> 10 cards
    // -------------------------------------------------------------------------
    let bio_cards: [(&str, NoteType, &str, &str, &[&str], bool); 9] = [
        ("The {{c1::mitochondrion}} generates most cellular ATP via {{c2::oxidative phosphorylation}}.", NoteType::Cloze, "", "Inner membrane cristae house the ETC.", &["bio", "atp"], false),
        ("What phase of mitosis aligns sister chromatids along the metaphase plate?", NoteType::Basic, "Metaphase", "Checkpoint ensures kinetochore spindle attachment.", &["bio", "mitosis"], false),
        ("Name the enzyme that unwinds DNA double helix at the replication fork.", NoteType::Basic, "DNA helicase", "Uses ATP hydrolysis; topoisomerase relieves supercoiling.", &["bio", "dna", "leech"], true),
        ("{{c1::Ribosomes}} translate mRNA codons into polypeptide chains in the {{c2::cytoplasm}} or rough ER.", NoteType::Cloze, "", "Eukaryotes: 80S; Prokaryotes: 70S.", &["bio", "rna"], false),
        ("Which organelle modifies, sorts, and packages secreted proteins?", NoteType::Basic, "Golgi apparatus", "cis face receives from ER; trans face buds vesicles.", &["bio", "organelle"], false),
        ("Resting membrane potential in a typical neuron is approximately:", NoteType::Basic, "-70 mV", "Maintained by Na+/K+-ATPase (3 Na+ out, 2 K+ in).", &["bio", "neuro"], false),
        ("Name the process by which cells degrade damaged organelles via double-membrane vesicles.", NoteType::Basic, "Autophagy", "Driven by mTOR inhibition & ATG proteins.", &["bio", "cell"], false),
        ("The {{c1::Krebs cycle}} occurs in the mitochondrial matrix and yields {{c2::NADH and FADH2}}.", NoteType::Cloze, "", "Also produces 1 GTP per turn (2 turns per glucose).", &["bio", "metabolism"], false),
        ("Obsolete legacy card: count of ATP yield under 1990s textbook estimate.", NoteType::Basic, "38 ATP (modern estimate: ~30-32 ATP)", "Suspended example card.", &["bio", "archived"], false),
    ];
    for (i, (f, nt, b, e, tags, marked)) in bio_cards.iter().enumerate() {
        let mut s = |c: &mut Card, idx: usize| {
            c.ease = 2.5;
            match i {
                2 => {
                    // Leech example card!
                    c.state = CardState::Relearning;
                    c.lapses = 9;
                    c.reps = 18;
                    c.ease = 1.45;
                    c.stability = 0.7;
                    c.difficulty = 8.9;
                    c.flag = 2; // Orange flag
                    c.due_epoch = now_epoch - 500;
                }
                8 => {
                    c.state = CardState::Review;
                    c.interval_days = 45;
                    c.suspended = true;
                    c.reps = 4;
                    c.due_epoch = now_epoch + 15 * SECONDS_PER_DAY;
                }
                0 | 3 if idx == 0 => {
                    c.state = CardState::Review;
                    c.interval_days = 22 + i as u32 * 4;
                    c.stability = c.interval_days as f64;
                    c.difficulty = 4.1;
                    c.reps = 5;
                    c.last_review_epoch = Some(now_epoch - i64::from(c.interval_days) * SECONDS_PER_DAY);
                    c.due_epoch = now_epoch + (i as i64 + 1) * SECONDS_PER_DAY;
                }
                1 | 4 => {
                    c.state = CardState::Review;
                    c.interval_days = 6;
                    c.stability = 6.2;
                    c.difficulty = 5.3;
                    c.reps = 3;
                    c.last_review_epoch = Some(now_epoch - 6 * SECONDS_PER_DAY);
                    c.due_epoch = now_epoch - 1000;
                }
                _ => {
                    c.state = CardState::New;
                    c.due_epoch = now_epoch + (i as i64);
                }
            }
        };
        add("Medicine::Cell Biology", *nt, f, b, e, tags, *marked, &mut s);
    }

    // -------------------------------------------------------------------------
    // Realistic 30-day review history for Heatmap, Answer Buttons, Retention %
    // -------------------------------------------------------------------------
    let deck_names = [
        "World::Capitals",
        "Japanese::JLPT N5::Vocab",
        "CS::Rust & Systems",
        "Medicine::Cell Biology",
    ];
    let counts: [u32; 30] = [
        14, 18, 22, 9, 25, 31, 16, 12, 20, 28, 15, 6, 24, 19, 27,
        35, 11, 17, 23, 29, 8, 21, 30, 16, 26, 33, 19, 12, 22, 14,
    ];
    for (days_ago, &n) in counts.iter().rev().enumerate() {
        let day = today_day - days_ago as i64;
        for k in 0..n {
            let rid = meta.next_revlog_id;
            meta.next_revlog_id += 1;
            let seed = (rid.wrapping_mul(2_654_435_761)) ^ (day as u64).wrapping_mul(40_503);
            let rating = match seed % 20 {
                0..=2 => 1,   // ~15% Again
                3..=5 => 2,   // ~15% Hard
                6..=15 => 3,  // ~50% Good
                _ => 4,       // ~20% Easy
            };
            let deck = deck_names[(seed as usize) % deck_names.len()];
            let dur_ms = 4_200 + ((seed % 11_000) as u32);
            let cid = cards[(seed as usize) % cards.len()].id;
            revlog.push(RevLogEntry {
                id: rid,
                card_id: cid,
                deck: deck.to_string(),
                ts_epoch: day * SECONDS_PER_DAY + 36_000 + (k as i64 * 45),
                day,
                rating,
                state_before: if k % 4 == 0 {
                    CardState::New
                } else {
                    CardState::Review
                },
                interval_days: if rating == 1 { 0 } else { 1 + (seed % 40) as u32 },
                duration_ms: dur_ms,
                ease_or_stability: if rating == 1 { 1.4 } else { 8.0 + (seed % 20) as f64 },
                was_cram: false,
            });
        }
    }

    meta.seeded = true;
    meta.import_deck = "World::Capitals".into();
    meta.sync.last_status = "Starter collection loaded (offline mode)".into();
}
