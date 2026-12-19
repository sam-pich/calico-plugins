//! Rich offline demo catalog & curated reading mood presets.
//! Every player, library, lyrics, device, queue, and search control works interactively in Demo Mode.

use crate::lyrics::{parse_lrc, TrackLyrics};
use crate::state::{
    AlbumSummary, ArtistSummary, AudioFeatures, ConnectDevice, EpisodeSummary, PlaylistSummary,
    PodcastShow, QueueItem, ReadingMood, RecentItem, RepeatMode, TrackInfo, UserProfile,
};

pub fn reading_moods() -> Vec<ReadingMood> {
    vec![
        ReadingMood {
            id: "classical_piano".into(),
            title: "Classical Piano".into(),
            subtitle: "Satie, Chopin & Debussy nocturnes".into(),
            query: "classical piano nocturne".into(),
            tag: "SOFT · 66 BPM".into(),
        },
        ReadingMood {
            id: "ambient_study".into(),
            title: "Ambient Study".into(),
            subtitle: "Long analog tape loops & warm drones".into(),
            query: "ambient study tape".into(),
            tag: "CALM · 72 BPM".into(),
        },
        ReadingMood {
            id: "deep_focus_lofi".into(),
            title: "Deep Focus Lo-Fi".into(),
            subtitle: "Dusty Rhodes chords & brushed vinyl".into(),
            query: "lofi focus beats".into(),
            tag: "FLOW · 82 BPM".into(),
        },
        ReadingMood {
            id: "midnight_jazz".into(),
            title: "Midnight Jazz".into(),
            subtitle: "Blue Note trios & muted trumpet".into(),
            query: "midnight jazz trio".into(),
            tag: "WARM · 94 BPM".into(),
        },
        ReadingMood {
            id: "rain_and_vinyl".into(),
            title: "Rain & Vinyl".into(),
            subtitle: "Soft rain patter over acoustic sketches".into(),
            query: "rain vinyl acoustic".into(),
            tag: "COZY · 76 BPM".into(),
        },
        ReadingMood {
            id: "baroque_strings".into(),
            title: "Baroque Strings".into(),
            subtitle: "Cello suites & chamber harpsichord".into(),
            query: "baroque cello suite".into(),
            tag: "CRISP · 88 BPM".into(),
        },
    ]
}

pub fn demo_profile() -> UserProfile {
    UserProfile {
        id: "demo_reader".into(),
        display_name: "Calico Reader".into(),
        product: "premium".into(),
        country: "US".into(),
    }
}

pub fn demo_tracks() -> Vec<TrackInfo> {
    vec![
        TrackInfo {
            id: "demo_t1".into(),
            uri: "spotify:track:demo_t1".into(),
            name: "Nocturne in E-Ink".into(),
            artists: "Nils Lindholm".into(),
            album: "Paper & Resonance".into(),
            year: "2024".into(),
            duration_ms: 258_000,
            explicit: false,
            is_episode: false,
            show_name: String::new(),
            artist_id: String::new(),
            image_url: String::new(),
            features: Some(AudioFeatures {
                tempo: 72.0,
                key: 3, // D# / Eb
                mode: 0, // Minor
                energy: 0.28,
                acousticness: 0.91,
            }),
        },
        TrackInfo {
            id: "demo_t2".into(),
            uri: "spotify:track:demo_t2".into(),
            name: "Blue Train to Kyoto".into(),
            artists: "Haruki Trio".into(),
            album: "Midnight Espresso".into(),
            year: "2023".into(),
            duration_ms: 294_000,
            explicit: false,
            is_episode: false,
            show_name: String::new(),
            artist_id: String::new(),
            image_url: String::new(),
            features: Some(AudioFeatures {
                tempo: 96.0,
                key: 5, // F
                mode: 0,
                energy: 0.44,
                acousticness: 0.78,
            }),
        },
        TrackInfo {
            id: "demo_t3".into(),
            uri: "spotify:track:demo_t3".into(),
            name: "Gymnopedie No. 1".into(),
            artists: "Erik Satie, Clara Morel".into(),
            album: "Parisian Mornings".into(),
            year: "2021".into(),
            duration_ms: 210_000,
            explicit: false,
            is_episode: false,
            show_name: String::new(),
            artist_id: String::new(),
            image_url: String::new(),
            features: Some(AudioFeatures {
                tempo: 66.0,
                key: 2, // D
                mode: 1, // Major
                energy: 0.14,
                acousticness: 0.98,
            }),
        },
        TrackInfo {
            id: "demo_t4".into(),
            uri: "spotify:track:demo_t4".into(),
            name: "Library After Rain".into(),
            artists: "Tape Deck Collective".into(),
            album: "Stacks & Static".into(),
            year: "2025".into(),
            duration_ms: 196_000,
            explicit: false,
            is_episode: false,
            show_name: String::new(),
            artist_id: String::new(),
            image_url: String::new(),
            features: Some(AudioFeatures {
                tempo: 82.0,
                key: 9, // A
                mode: 0,
                energy: 0.36,
                acousticness: 0.64,
            }),
        },
        TrackInfo {
            id: "demo_t5".into(),
            uri: "spotify:track:demo_t5".into(),
            name: "Cello Suite No. 1 (Prelude)".into(),
            artists: "J.S. Bach, Tomas Novak".into(),
            album: "Six Unaccompanied Suites".into(),
            year: "2019".into(),
            duration_ms: 168_000,
            explicit: false,
            is_episode: false,
            show_name: String::new(),
            artist_id: String::new(),
            image_url: String::new(),
            features: Some(AudioFeatures {
                tempo: 88.0,
                key: 7, // G
                mode: 1,
                energy: 0.23,
                acousticness: 0.97,
            }),
        },
        TrackInfo {
            id: "demo_t6".into(),
            uri: "spotify:track:demo_t6".into(),
            name: "Braun Turntable Waltz".into(),
            artists: "Dieter & Friends".into(),
            album: "Good Design Sessions".into(),
            year: "2022".into(),
            duration_ms: 224_000,
            explicit: false,
            is_episode: false,
            show_name: String::new(),
            artist_id: String::new(),
            image_url: String::new(),
            features: Some(AudioFeatures {
                tempo: 108.0,
                key: 0, // C
                mode: 1,
                energy: 0.52,
                acousticness: 0.71,
            }),
        },
        TrackInfo {
            id: "demo_t7".into(),
            uri: "spotify:track:demo_t7".into(),
            name: "Autumn Bookshop".into(),
            artists: "Maren Solberg".into(),
            album: "Quiet Chapters".into(),
            year: "2024".into(),
            duration_ms: 242_000,
            explicit: true,
            is_episode: false,
            show_name: String::new(),
            artist_id: String::new(),
            image_url: String::new(),
            features: Some(AudioFeatures {
                tempo: 76.0,
                key: 4, // E
                mode: 1,
                energy: 0.31,
                acousticness: 0.89,
            }),
        },
        TrackInfo {
            id: "demo_t8".into(),
            uri: "spotify:track:demo_t8".into(),
            name: "Slow Signal (Ambient Tape)".into(),
            artists: "Kaito Watanabe".into(),
            album: "Magnetic Field Notes".into(),
            year: "2025".into(),
            duration_ms: 315_000,
            explicit: false,
            is_episode: false,
            show_name: String::new(),
            artist_id: String::new(),
            image_url: String::new(),
            features: Some(AudioFeatures {
                tempo: 68.0,
                key: 11, // B
                mode: 0,
                energy: 0.19,
                acousticness: 0.83,
            }),
        },
    ]
}

pub fn demo_lyrics(track_id: &str, track_name: &str, artists: &str) -> TrackLyrics {
    let lrc = match track_id {
        "demo_t1" => {
            "[00:00.00]Turn the lamp down low tonight\n\
             [00:09.50]Margins quiet, paper bright\n\
             [00:18.00]Every chord hangs in the room\n\
             [00:28.20]Softly sweeping out the gloom\n\
             [00:38.40]Pages drift like falling snow\n\
             [00:49.00]Where the midnight footsteps go\n\
             [00:59.50]Ivory whispers through the dark\n\
             [01:10.00]Leaving neither dust nor mark\n\
             [01:21.50]Hold the note until it fades\n\
             [01:33.00]Silver ink and quiet shades\n\
             [01:44.00]Needle riding gently on\n\
             [01:55.20]Spinning vinyl until dawn\n\
             [02:06.80]Keep the chapter folded here\n\
             [02:18.40]Every distant voice feels near\n\
             [02:30.00]Wait inside the steady groove\n\
             [02:41.50]Nothing hurried needs to move\n\
             [02:53.00]Rain taps lightly on the pane\n\
             [03:04.50]Warmth returning once again\n\
             [03:16.00]Close the cover, keep the light\n\
             [03:28.00]Nocturne fading into night\n\
             [03:42.00](Soft piano coda fades out)"
        }
        "demo_t2" => {
            "[00:00.00]Platform three at half past ten\n\
             [00:14.00]Steam clouds curl and break again\n\
             [00:28.50]Double bass begins to walk\n\
             [00:42.00]Quieter than midnight talk\n\
             [00:56.00]Brushed snare tracing neon rain\n\
             [01:10.50]Windows frame the sleeper train\n\
             [01:25.00]Cedar lanterns slipping past\n\
             [01:40.00]Every station built to last\n\
             [01:56.00]Warm brass notes in narrow lanes\n\
             [02:12.00]Coffee cooling in the rains\n\
             [02:28.00]Turn the corner toward the river\n\
             [02:44.00]Gentle chords that never shiver\n\
             [03:00.00]Bridge lights echo off the track\n\
             [03:18.00]Halfway forward, looking back\n\
             [03:36.00]Last train humming down the line\n\
             [03:54.00]Kyoto morning, calm and fine"
        }
        "demo_t4" => {
            "[00:00.00]Cardigan weather in aisle four\n\
             [00:12.00]Thunder rolls beyond the door\n\
             [00:24.00]Paper scent and cedar shelves\n\
             [00:36.00]Books keep secrets to themselves\n\
             [00:48.00]Rhodes chords shimmer on the tape\n\
             [01:00.00]Soft vinyl hiss takes gentle shape\n\
             [01:12.00]Underline a line in pencil\n\
             [01:24.00]Shadow patterns like a stencil\n\
             [01:36.00]Tea mug rings on oak veneer\n\
             [01:48.00]Everything I need is here\n\
             [02:00.00]Turn the reel and let it drift\n\
             [02:14.00]Rain slows down and clouds begin to lift\n\
             [02:28.00]One more chapter, one more loop\n\
             [02:44.00]Quiet evening on the stoop"
        }
        "demo_t7" => {
            "[00:00.00]Bell chimes over creaking pine\n\
             [00:15.00]First editions stand in line\n\
             [00:30.00]Amber wool and folded coats\n\
             [00:45.00]Margin dust and pencil notes\n\
             [01:00.00]Cinnamon in stoneware cups\n\
             [01:16.00]As the autumn wind picks up\n\
             [01:32.00]Every spine has held a season\n\
             [01:48.00]Stories rarely ask a reason\n\
             [02:04.00]Take the poem from the shelf\n\
             [02:20.00]Hear it hum softly to itself\n\
             [02:38.00]Lanterns glowing in the street\n\
             [02:56.00]Worn floorboards beneath my feet\n\
             [03:14.00]Slip the ribbon past page nine\n\
             [03:32.00]Rain and silence intertwine"
        }
        _ => {
            return TrackLyrics {
                track_key: track_id.to_string(),
                track_name: track_name.to_string(),
                artist_name: artists.to_string(),
                synced: false,
                instrumental: true,
                source: "DEMO".into(),
                lines: vec![
                    crate::lyrics::LyricLine {
                        time_ms: None,
                        text: "Instrumental performance — no vocal lyrics.".into(),
                    },
                    crate::lyrics::LyricLine {
                        time_ms: None,
                        text: format!("Enjoy \"{track_name}\" by {artists}."),
                    },
                ],
            };
        }
    };
    TrackLyrics {
        track_key: track_id.to_string(),
        track_name: track_name.to_string(),
        artist_name: artists.to_string(),
        synced: true,
        instrumental: false,
        source: "DEMO LRC".into(),
        lines: parse_lrc(lrc),
    }
}

pub fn demo_playlists() -> Vec<PlaylistSummary> {
    vec![
        PlaylistSummary {
            id: "demo_pl_1".into(),
            uri: "spotify:playlist:demo_pl_1".into(),
            name: "Late Night Reading".into(),
            owner: "Calico Reader".into(),
            track_count: 5,
            description: "Quiet piano, tape drones, and slow jazz for long chapters.".into(),
            image_url: String::new(),
        },
        PlaylistSummary {
            id: "demo_pl_2".into(),
            uri: "spotify:playlist:demo_pl_2".into(),
            name: "Swiss Grid Studio".into(),
            owner: "Calico Reader".into(),
            track_count: 4,
            description: "Minimalist instrumentals inspired by Ulm & Braun design.".into(),
            image_url: String::new(),
        },
        PlaylistSummary {
            id: "demo_pl_3".into(),
            uri: "spotify:playlist:demo_pl_3".into(),
            name: "Rainy Bookshop Vinyl".into(),
            owner: "Curated".into(),
            track_count: 3,
            description: "Soft acoustic warmth for overcast afternoons.".into(),
            image_url: String::new(),
        },
        PlaylistSummary {
            id: "demo_pl_4".into(),
            uri: "spotify:playlist:demo_pl_4".into(),
            name: "Baroque & Cello Focus".into(),
            owner: "Curated".into(),
            track_count: 3,
            description: "Clear counterpoint for deep concentration.".into(),
            image_url: String::new(),
        },
    ]
}

pub fn demo_playlist_tracks(pl_id: &str) -> Vec<TrackInfo> {
    let all = demo_tracks();
    match pl_id {
        "demo_pl_1" => vec![all[0].clone(), all[2].clone(), all[3].clone(), all[6].clone(), all[7].clone()],
        "demo_pl_2" => vec![all[5].clone(), all[1].clone(), all[7].clone(), all[3].clone()],
        "demo_pl_3" => vec![all[6].clone(), all[3].clone(), all[0].clone()],
        "demo_pl_4" => vec![all[4].clone(), all[2].clone(), all[0].clone()],
        _ => vec![all[0].clone(), all[1].clone()],
    }
}

pub fn demo_albums() -> Vec<AlbumSummary> {
    vec![
        AlbumSummary {
            id: "demo_alb_1".into(),
            uri: "spotify:album:demo_alb_1".into(),
            name: "Paper & Resonance".into(),
            artist: "Nils Lindholm".into(),
            year: "2024".into(),
            track_count: 3,
            image_url: String::new(),
        },
        AlbumSummary {
            id: "demo_alb_2".into(),
            uri: "spotify:album:demo_alb_2".into(),
            name: "Midnight Espresso".into(),
            artist: "Haruki Trio".into(),
            year: "2023".into(),
            track_count: 3,
            image_url: String::new(),
        },
        AlbumSummary {
            id: "demo_alb_3".into(),
            uri: "spotify:album:demo_alb_3".into(),
            name: "Stacks & Static".into(),
            artist: "Tape Deck Collective".into(),
            year: "2025".into(),
            track_count: 2,
            image_url: String::new(),
        },
    ]
}

pub fn demo_album_tracks(album_id: &str) -> Vec<TrackInfo> {
    let all = demo_tracks();
    match album_id {
        "demo_alb_1" => vec![all[0].clone(), all[6].clone(), all[7].clone()],
        "demo_alb_2" => vec![all[1].clone(), all[5].clone(), all[3].clone()],
        _ => vec![all[3].clone(), all[7].clone()],
    }
}

pub fn demo_shows() -> Vec<PodcastShow> {
    vec![
        PodcastShow {
            id: "demo_show_1".into(),
            uri: "spotify:show:demo_show_1".into(),
            name: "Objects of Quiet Design".into(),
            publisher: "Paper Press Audio".into(),
            episode_count: 3,
            image_url: String::new(),
        },
        PodcastShow {
            id: "demo_show_2".into(),
            uri: "spotify:show:demo_show_2".into(),
            name: "Deep Reading Notes".into(),
            publisher: "Calico Essays".into(),
            episode_count: 2,
            image_url: String::new(),
        },
    ]
}

pub fn demo_episodes(show_id: &str) -> Vec<EpisodeSummary> {
    match show_id {
        "demo_show_1" => vec![
            EpisodeSummary {
                id: "demo_ep_1".into(),
                uri: "spotify:episode:demo_ep_1".into(),
                name: "Ep. 42: Dieter Rams & the SK-4 Phonosuper".into(),
                show_name: "Objects of Quiet Design".into(),
                release_date: "2026-11-18".into(),
                duration_ms: 2_280_000,
                resume_position_ms: 912_000,
                fully_played: false,
                image_url: String::new(),
            },
            EpisodeSummary {
                id: "demo_ep_2".into(),
                uri: "spotify:episode:demo_ep_2".into(),
                name: "Ep. 41: Why E-Ink Changes How We Listen".into(),
                show_name: "Objects of Quiet Design".into(),
                release_date: "2026-11-04".into(),
                duration_ms: 1_940_000,
                resume_position_ms: 340_000,
                fully_played: false,
                image_url: String::new(),
            },
            EpisodeSummary {
                id: "demo_ep_3".into(),
                uri: "spotify:episode:demo_ep_3".into(),
                name: "Ep. 40: Typography of Blue Note Sleeves".into(),
                show_name: "Objects of Quiet Design".into(),
                release_date: "2026-10-21".into(),
                duration_ms: 2_460_000,
                resume_position_ms: 2_460_000,
                fully_played: true,
                image_url: String::new(),
            },
        ],
        _ => vec![
            EpisodeSummary {
                id: "demo_ep_4".into(),
                uri: "spotify:episode:demo_ep_4".into(),
                name: "Ep. 12: Marginalia & Memory Palaces".into(),
                show_name: "Deep Reading Notes".into(),
                release_date: "2026-12-01".into(),
                duration_ms: 1_620_000,
                resume_position_ms: 480_000,
                fully_played: false,
                image_url: String::new(),
            },
            EpisodeSummary {
                id: "demo_ep_5".into(),
                uri: "spotify:episode:demo_ep_5".into(),
                name: "Ep. 11: Pairing Albums with Classic Novels".into(),
                show_name: "Deep Reading Notes".into(),
                release_date: "2026-11-15".into(),
                duration_ms: 1_890_000,
                resume_position_ms: 0,
                fully_played: false,
                image_url: String::new(),
            },
        ],
    }
}

pub fn demo_devices() -> Vec<ConnectDevice> {
    vec![
        ConnectDevice {
            id: "dev_sonos".into(),
            name: "Living Room Bookshelf".into(),
            device_type: "Speaker".into(),
            is_active: true,
            is_restricted: false,
            volume_percent: 62,
        },
        ConnectDevice {
            id: "dev_desk".into(),
            name: "Studio MacBook Pro".into(),
            device_type: "Computer".into(),
            is_active: false,
            is_restricted: false,
            volume_percent: 48,
        },
        ConnectDevice {
            id: "dev_avr".into(),
            name: "Turntable Receiver AVR".into(),
            device_type: "AVR".into(),
            is_active: false,
            is_restricted: false,
            volume_percent: 55,
        },
        ConnectDevice {
            id: "dev_tv".into(),
            name: "Library Display TV".into(),
            device_type: "TV".into(),
            is_active: false,
            is_restricted: true,
            volume_percent: 30,
        },
    ]
}

pub fn demo_top_artists() -> Vec<ArtistSummary> {
    vec![
        ArtistSummary {
            id: "art_1".into(),
            uri: "spotify:artist:art_1".into(),
            name: "Nils Lindholm".into(),
            genres: "modern classical · ambient".into(),
            followers: 142_800,
            image_url: String::new(),
        },
        ArtistSummary {
            id: "art_2".into(),
            uri: "spotify:artist:art_2".into(),
            name: "Haruki Trio".into(),
            genres: "modal jazz · piano trio".into(),
            followers: 98_420,
            image_url: String::new(),
        },
        ArtistSummary {
            id: "art_3".into(),
            uri: "spotify:artist:art_3".into(),
            name: "Tape Deck Collective".into(),
            genres: "lo-fi beats · instrumental".into(),
            followers: 215_300,
            image_url: String::new(),
        },
        ArtistSummary {
            id: "art_4".into(),
            uri: "spotify:artist:art_4".into(),
            name: "Maren Solberg".into(),
            genres: "nordic folk · acoustic".into(),
            followers: 64_150,
            image_url: String::new(),
        },
    ]
}

pub fn demo_queue() -> Vec<QueueItem> {
    let all = demo_tracks();
    vec![
        QueueItem { track: all[1].clone() },
        QueueItem { track: all[2].clone() },
        QueueItem { track: all[3].clone() },
        QueueItem { track: all[4].clone() },
        QueueItem { track: all[6].clone() },
    ]
}

pub fn demo_recent() -> Vec<RecentItem> {
    let all = demo_tracks();
    vec![
        RecentItem {
            track: all[5].clone(),
            played_at: "14:22".into(),
        },
        RecentItem {
            track: all[7].clone(),
            played_at: "13:58".into(),
        },
        RecentItem {
            track: all[2].clone(),
            played_at: "13:14".into(),
        },
        RecentItem {
            track: all[4].clone(),
            played_at: "12:41".into(),
        },
    ]
}

pub fn demo_initial_playback() -> (TrackInfo, bool, u64, bool, RepeatMode, u8) {
    let tracks = demo_tracks();
    (tracks[0].clone(), true, 68_000, false, RepeatMode::Off, 62)
}
