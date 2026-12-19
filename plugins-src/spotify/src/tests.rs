//! Extensive unit & invariant tests for calico.spotify.

use crate::api::{ApiConfig, HttpResp};
use crate::auth::{
    base64url_encode, extract_oauth_code, pkce_challenge_s256, sha256_hex, PkceSession,
};
use crate::canvas::{render_view, CANVAS_H, CANVAS_W};
use crate::lyrics::{active_line_index, parse_lrc, parse_lrclib_response, LyricsCache, TrackLyrics};
use crate::state::{
    AppState, DrillKind, InputTarget, LibraryTab, QueueTab, RepeatMode, Screen, SearchFilter,
    SleepTimer, KV_LYRICS_KEY, KV_STATE_KEY, KV_TOKEN_KEY, PROGRESS_BAR_W, PROGRESS_BAR_X,
    PROGRESS_BAR_Y, VOLUME_BAR_W, VOLUME_BAR_X, VOLUME_BAR_Y,
};
use crate::{
    calico_alloc, calico_handle_event, calico_reset_scratch, dispatch_event, mock_host,
    reset_cached_state, PluginEvent, LAST_OUT, SCRATCH,
};
use std::collections::BTreeSet;

fn setup_mock() {
    mock_host::reset_all();
    reset_cached_state();
    calico_reset_scratch();
}

fn live_cfg() -> ApiConfig {
    mock_host::CONFIG.with(|m| {
        let mut map = m.borrow_mut();
        map.insert("client_id".into(), "test_client_123".into());
        map.insert("redirect_uri".into(), "http://127.0.0.1:8888/callback".into());
        map.insert("api_base_url".into(), "http://127.0.0.1:9999".into());
        map.insert("lyrics_base_url".into(), "http://127.0.0.1:9998".into());
        map.insert("default_market".into(), "US".into());
    });
    mock_host::SECRETS.with(|m| {
        let mut map = m.borrow_mut();
        map.insert("access_token".into(), "SUPER_SECRET_ACCESS_987".into());
        map.insert("refresh_token".into(), "SUPER_SECRET_REFRESH_654".into());
        map.insert("client_secret".into(), "SUPER_SECRET_CLIENT_321".into());
    });
    ApiConfig {
        client_id: "test_client_123".into(),
        client_secret: "SUPER_SECRET_CLIENT_321".into(),
        redirect_uri: "http://127.0.0.1:8888/callback".into(),
        access_token_secret: "SUPER_SECRET_ACCESS_987".into(),
        refresh_token_secret: "SUPER_SECRET_REFRESH_654".into(),
        api_base_url: "http://127.0.0.1:9999".into(),
        lyrics_base_url: "http://127.0.0.1:9998".into(),
        market: "US".into(),
    }
}

const BANNED_USER_JARGON: &[&str] = &[
    "access_token",
    "refresh_token",
    "client_secret",
    "client_id",
    "redirect_uri",
    "pkce",
    "s256",
    "oauth",
    "http 204",
    "(204)",
    "json",
];

fn assert_no_jargon(label: &str, text: &str) {
    let lower = text.to_ascii_lowercase();
    for term in BANNED_USER_JARGON {
        assert!(
            !lower.contains(term),
            "{label}: banned developer jargon '{term}' found in user-facing text: {text}"
        );
    }
}

fn audit_view_json(label: &str, json_bytes: &[u8]) -> serde_json::Value {
    assert!(
        json_bytes.len() <= 1024 * 1024,
        "{label}: view JSON {} exceeds 1 MiB",
        json_bytes.len()
    );
    let val: serde_json::Value = serde_json::from_slice(json_bytes).expect("valid JSON view");

    // Check zero secret leaks anywhere in rendered view!
    let raw = std::str::from_utf8(json_bytes).expect("utf8");
    for sec in [
        "SUPER_SECRET_ACCESS_987",
        "SUPER_SECRET_REFRESH_654",
        "SUPER_SECRET_CLIENT_321",
    ] {
        assert!(!raw.contains(sec), "{label}: secret leaked into rendered view!");
    }

    // Check zero developer jargon in all user-facing screen strings!
    for field in ["title", "subtitle", "status_banner"] {
        if let Some(s) = val.get(field).and_then(|v| v.as_str()) {
            assert_no_jargon(label, s);
        }
    }
    if let Some(qr) = val.get("qr_handoff").filter(|v| v.is_object()) {
        for field in ["title", "caption"] {
            if let Some(s) = qr.get(field).and_then(|v| v.as_str()) {
                assert_no_jargon(label, s);
            }
        }
    }
    if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
        for it in items {
            for field in ["title", "subtitle", "badge", "primary_label", "secondary_label"] {
                if let Some(s) = it.get(field).and_then(|v| v.as_str()) {
                    assert_no_jargon(label, s);
                }
            }
        }
    }
    if let Some(actions) = val.get("actions").and_then(|v| v.as_array()) {
        for act in actions {
            if let Some(s) = act.get("label").and_then(|v| v.as_str()) {
                assert_no_jargon(label, s);
            }
        }
    }

    if let Some(canvas) = val.get("canvas").filter(|c| !c.is_null()) {
        assert_eq!(canvas["width"].as_u64(), Some(u64::from(CANVAS_W)), "{label}: width");
        assert_eq!(canvas["height"].as_u64(), Some(u64::from(CANVAS_H)), "{label}: height");
        assert_eq!(
            canvas["anim_frames"].as_u64(),
            Some(0),
            "{label}: calm E-Ink requires anim_frames == 0 everywhere!"
        );
        let cmds = canvas["commands"].as_array().expect("commands array");
        assert!(
            cmds.len() <= 2048,
            "{label}: {} commands exceeds MAX_CANVAS_COMMANDS",
            cmds.len()
        );

        let mut hits: Vec<(String, i64, i64, i64, i64)> = Vec::new();
        let valid_assets: BTreeSet<&str> = [
            "podcast.png",
            "icons.png",
            "icons_nav.png",
            "icons_light.png",
        ]
        .into_iter()
        .collect();

        for (ci, cmd) in cmds.iter().enumerate() {
            let op = cmd["op"].as_str().unwrap_or("");
            match op {
                "fill_rect" | "stroke_rect" | "text" | "text_wrap" => {
                    let x = cmd["x"].as_i64().unwrap();
                    let y = cmd["y"].as_i64().unwrap();
                    let w = cmd["w"].as_i64().unwrap();
                    let h = cmd["h"].as_i64().unwrap();
                    assert!(
                        x >= 0 && y >= 0 && w >= 0 && h >= 0 && x + w <= 1264 && y + h <= 1680,
                        "{label}: cmd #{ci} ({op}) out of bounds: x={x} y={y} w={w} h={h}"
                    );
                    if let Some(t) = cmd.get("text").and_then(|v| v.as_str()) {
                        assert_no_jargon(label, t);
                    }
                }
                "line" => {
                    let x0 = cmd["x0"].as_i64().unwrap();
                    let y0 = cmd["y0"].as_i64().unwrap();
                    let x1 = cmd["x1"].as_i64().unwrap();
                    let y1 = cmd["y1"].as_i64().unwrap();
                    assert!(
                        (0..=1264).contains(&x0)
                            && (0..=1264).contains(&x1)
                            && (0..=1680).contains(&y0)
                            && (0..=1680).contains(&y1),
                        "{label}: line #{ci} out of bounds"
                    );
                }
                "circle" => {
                    let cx = cmd["cx"].as_i64().unwrap();
                    let cy = cmd["cy"].as_i64().unwrap();
                    let r = cmd["r"].as_i64().unwrap();
                    assert!(
                        (0..=1264).contains(&cx) && (0..=1680).contains(&cy) && r >= 0,
                        "{label}: circle #{ci} out of bounds: {cx},{cy} r={r}"
                    );
                }
                "polygon" => {
                    let pts = cmd["points"].as_array().expect("polygon points");
                    assert!(pts.len() >= 3, "{label}: polygon #{ci} needs >= 3 points");
                    for pt in pts {
                        let px = pt[0].as_i64().unwrap();
                        let py = pt[1].as_i64().unwrap();
                        assert!(
                            (0..=1264).contains(&px) && (0..=1680).contains(&py),
                            "{label}: polygon #{ci} point out of bounds: {px},{py}"
                        );
                    }
                }
                "blit_asset" => {
                    let asset = cmd["asset"].as_str().unwrap();
                    assert!(valid_assets.contains(asset), "{label}: scratchy/unknown asset {asset}");
                    let dx = cmd["dst_x"].as_i64().unwrap();
                    let dy = cmd["dst_y"].as_i64().unwrap();
                    let dw = cmd["dst_w"].as_i64().unwrap_or(0);
                    let dh = cmd["dst_h"].as_i64().unwrap_or(0);
                    assert!(
                        dx >= 0 && dy >= 0 && dx + dw <= 1264 && dy + dh <= 1680,
                        "{label}: blit #{ci} ({asset}) out of bounds: {dx},{dy} {dw}x{dh}"
                    );
                }
                "hit_region" => {
                    let id = cmd["id"].as_str().unwrap().to_string();
                    let x = cmd["x"].as_i64().unwrap();
                    let y = cmd["y"].as_i64().unwrap();
                    let w = cmd["w"].as_i64().unwrap();
                    let h = cmd["h"].as_i64().unwrap();
                    assert!(
                        x >= 0 && y >= 0 && x + w <= 1264 && y + h <= 1680,
                        "{label}: HitRegion '{id}' out of bounds: {x},{y} {w}x{h}"
                    );
                    assert!(
                        w >= 48 && h >= 48,
                        "{label}: HitRegion '{id}' too small: {w}x{h} (min 48x48)"
                    );
                    hits.push((id, x, y, x + w, y + h));
                }
                _ => {}
            }
        }

        // Strict pairwise AABB overlap check across all HitRegions
        for i in 0..hits.len() {
            for j in (i + 1)..hits.len() {
                let (ref id_a, ax0, ay0, ax1, ay1) = hits[i];
                let (ref id_b, bx0, by0, bx1, by1) = hits[j];
                let overlap = ax0 < bx1 && bx0 < ax1 && ay0 < by1 && by0 < ay1;
                assert!(
                    !overlap,
                    "{label}: OVERLAPPING HitRegions '{id_a}' ({ax0},{ay0})-({ax1},{ay1}) and '{id_b}' ({bx0},{by0})-({bx1},{by1})"
                );
            }
        }

        // Verify required special HitRegions exist on full_canvas screens
        if val["full_canvas"].as_bool() == Some(true) {
            assert!(
                hits.iter().any(|h| h.0 == "__close_plugin__"),
                "{label}: missing __close_plugin__"
            );
            assert!(
                hits.iter().any(|h| h.0 == "__quick_settings__"),
                "{label}: missing __quick_settings__"
            );
        }
    }
    val
}

#[test]
fn sha256_base64url_and_pkce_rfc_vectors() {
    // FIPS 180-4 / RFC 6234 test vectors
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    // RFC 7636 Appendix B official PKCE S256 test vector!
    let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    assert_eq!(
        pkce_challenge_s256(verifier),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
    assert_eq!(base64url_encode(b"f"), "Zg");
    assert_eq!(base64url_encode(b"fo"), "Zm8");
    assert_eq!(base64url_encode(b"foo"), "Zm9v");

    // Extract OAuth code variations
    assert_eq!(
        extract_oauth_code("http://127.0.0.1:8888/callback?code=AQD123456&state=xyz").unwrap(),
        ("AQD123456".into(), Some("xyz".into()))
    );
    assert_eq!(
        extract_oauth_code("RAW_CODE_987654321").unwrap(),
        ("RAW_CODE_987654321".into(), None)
    );
    assert!(extract_oauth_code("http://127.0.0.1:8888/callback?error=access_denied").is_err());
    assert!(extract_oauth_code("http://127.0.0.1:8888/callback").is_err());
    assert!(extract_oauth_code("   ").is_err());

    let mut seed = 42u64;
    let pkce = PkceSession::generate("my_client_id", "http://127.0.0.1:8888/callback", &mut || {
        seed = seed.wrapping_add(1337);
        seed
    });
    assert!(pkce.authorize_url.starts_with("https://accounts.spotify.com/authorize?"));
    assert!(pkce.authorize_url.contains("code_challenge_method=S256"));
    assert_eq!(pkce.verifier.len(), 64);
}

#[test]
fn lrc_parser_multi_timestamp_offset_and_seek_mapping() {
    let lrc = "\
[ti:Test Song]
[ar:Tester]
[offset:500]
[00:01.50]First line
[00:05.00][00:15.25]Chorus line
[00:09.123]Three digit ms
[01:02]No fractions
";
    let lines = parse_lrc(lrc);
    assert_eq!(lines.len(), 5);
    assert_eq!(lines[0].time_ms, Some(2_000));
    assert_eq!(lines[1].time_ms, Some(5_500));
    assert_eq!(lines[1].text, "Chorus line");
    assert_eq!(lines[2].time_ms, Some(9_623));
    assert_eq!(lines[3].time_ms, Some(15_750));
    assert_eq!(lines[3].text, "Chorus line");
    assert_eq!(lines[4].time_ms, Some(62_500));

    assert_eq!(active_line_index(&lines, 1_000), None);
    assert_eq!(active_line_index(&lines, 2_000), Some(0));
    assert_eq!(active_line_index(&lines, 8_000), Some(1));
    assert_eq!(active_line_index(&lines, 99_000), Some(4));

    // LRCLIB JSON response fallback to plain lyrics
    let plain_json = r#"{"instrumental":false,"plainLyrics":"Line A\nLine B\n"}"#;
    let parsed = parse_lrclib_response("t1", "Song", "Artist", plain_json).unwrap();
    assert!(!parsed.synced);
    assert_eq!(parsed.lines.len(), 2);

    // Cache bounding
    let mut cache = LyricsCache::default();
    for i in 0..30 {
        cache.insert(TrackLyrics {
            track_key: format!("k{i}"),
            track_name: format!("Track {i}"),
            artist_name: "Artist".into(),
            synced: false,
            instrumental: false,
            source: "TEST".into(),
            lines: Vec::new(),
        });
    }
    assert!(cache.entries.len() <= 20);
}

#[test]
fn oauth_401_auto_refresh_retry_and_empty_body_put_post() {
    setup_mock();
    let _cfg = live_cfg();
    let call_count = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let cc = call_count.clone();
    mock_host::set_http_handler(move |req| {
        cc.set(cc.get() + 1);
        if req.url.ends_with("/api/token") {
            assert_eq!(req.method, "POST");
            assert!(req.body.as_deref().unwrap_or("").contains("grant_type=refresh_token"));
            return HttpResp {
                ok: true,
                status: 200,
                body: r#"{"access_token":"FRESH_SHORT_LIVED_TOK","expires_in":3600}"#.into(),
                ..Default::default()
            };
        }
        if req.url.contains("/v1/me/player/pause") {
            // Must send explicit empty body for Content-Length: 0!
            assert_eq!(req.body.as_deref(), Some(""));
            if !req
                .headers
                .get("Authorization")
                .is_some_and(|h| h.contains("FRESH_SHORT_LIVED_TOK"))
            {
                return HttpResp {
                    ok: false,
                    status: 401,
                    body: r#"{"error":{"status":401,"message":"expired"}}"#.into(),
                    ..Default::default()
                };
            }
            return HttpResp {
                ok: true,
                status: 204,
                body: String::new(),
                ..Default::default()
            };
        }
        if req.url.ends_with("/v1/me") {
            return HttpResp {
                ok: true,
                status: 200,
                body: r#"{"id":"u1","display_name":"Alice","product":"premium","country":"US"}"#.into(),
                ..Default::default()
            };
        }
        if req.url.contains("/v1/me/player") {
            return HttpResp {
                ok: true,
                status: 200,
                body: r#"{"is_playing":true,"progress_ms":42000,"shuffle_state":false,"repeat_state":"off","device":{"id":"d1","name":"Sonos","type":"Speaker","is_active":true,"volume_percent":55},"item":{"id":"t1","uri":"spotify:track:t1","name":"Test Track","duration_ms":200000,"artists":[{"name":"Artist A"}],"album":{"name":"Alb","release_date":"2025-01-01"}}}"#.into(),
                ..Default::default()
            };
        }
        if req.url.contains("/v1/me/tracks/contains") {
            return HttpResp { ok: true, status: 200, body: "[true]".into(), ..Default::default() };
        }
        if req.url.contains("/v1/audio-features/") {
            return HttpResp {
                ok: true,
                status: 200,
                body: r#"{"tempo":120.0,"key":0,"mode":1,"energy":0.6,"acousticness":0.2}"#.into(),
                ..Default::default()
            };
        }
        HttpResp { ok: true, status: 204, ..Default::default() }
    });

    let v_init = dispatch_event(PluginEvent::Init);
    audit_view_json("live_init", &v_init);

    // Pause hits 401 -> refreshes token -> retries with FRESH_SHORT_LIVED_TOK -> succeeds (204)!
    let v_pause = dispatch_event(PluginEvent::Action { id: "ctl:toggle".into() });
    let parsed = audit_view_json("live_pause_after_401", &v_pause);
    let raw = serde_json::to_string(&parsed).unwrap();
    assert!(!raw.contains("FRESH_SHORT_LIVED_TOK"), "refreshed token leaked into view!");
    assert!(!raw.contains("Unauthorized"), "should have auto-recovered from 401!");

    // Check recorded HTTP requests had explicit empty body on PUT pause
    let pause_reqs: Vec<_> = mock_host::RECORDED_REQS.with(|r| {
        r.borrow()
            .iter()
            .filter(|q| q.url.contains("/v1/me/player/pause"))
            .cloned()
            .collect()
    });
    assert_eq!(pause_reqs.len(), 2, "expected initial 401 + single retry");
    assert_eq!(pause_reqs[0].body.as_deref(), Some(""));
    assert_eq!(pause_reqs[1].body.as_deref(), Some(""));

    // Check KV never stores client_secret or refresh_token from config secrets!
    let state_kv = crate::kv_get(KV_STATE_KEY).unwrap_or_default();
    assert!(!state_kv.contains("SUPER_SECRET_CLIENT_321"));
    assert!(!state_kv.contains("SUPER_SECRET_REFRESH_654"));
    assert!(!state_kv.contains("SUPER_SECRET_ACCESS_987"));
}

#[test]
fn http_error_codes_403_404_429_and_malformed_json_graceful() {
    setup_mock();
    let _cfg = live_cfg();

    // 403 Premium required
    mock_host::set_http_handler(|_| HttpResp {
        ok: false,
        status: 403,
        body: r#"{"error":{"message":"Player command failed: Premium required"}}"#.into(),
        ..Default::default()
    });
    let v403 = audit_view_json("err_403", &dispatch_event(PluginEvent::Init));
    assert!(serde_json::to_string(&v403).unwrap().contains("Premium required"));

    // 404 No active device
    mock_host::set_http_handler(|_| HttpResp {
        ok: false,
        status: 404,
        body: r#"{"error":{"reason":"NO_ACTIVE_DEVICE"}}"#.into(),
        ..Default::default()
    });
    let v404 = audit_view_json("err_404", &dispatch_event(PluginEvent::Action { id: "sync_now".into() }));
    assert!(serde_json::to_string(&v404).unwrap().contains("No active Spotify device"));

    // 429 Rate limited
    mock_host::set_http_handler(|_| HttpResp {
        ok: false,
        status: 429,
        body: String::new(),
        ..Default::default()
    });
    let v429 = audit_view_json("err_429", &dispatch_event(PluginEvent::Action { id: "sync_now".into() }));
    assert!(serde_json::to_string(&v429).unwrap().contains("Rate limited"));

    // Malformed / truncated JSON
    mock_host::set_http_handler(|_| HttpResp {
        ok: true,
        status: 200,
        body: r#"{"is_playing":true,"item":{"na"#.into(),
        ..Default::default()
    });
    let vbad = audit_view_json("err_bad_json", &dispatch_event(PluginEvent::Action { id: "sync_now".into() }));
    assert!(serde_json::to_string(&vbad).unwrap().contains("Could not read"));
}

#[test]
fn sleep_timer_expiry_auto_pauses_and_canvas_tap_maps_seek_and_volume() {
    setup_mock();
    let cfg = ApiConfig {
        client_id: String::new(),
        client_secret: String::new(),
        redirect_uri: String::new(),
        access_token_secret: String::new(),
        refresh_token_secret: String::new(),
        api_base_url: String::new(),
        lyrics_base_url: String::new(),
        market: "US".into(),
    };
    let mut st = AppState::new_demo(10_000);
    assert!(st.is_playing);
    st.handle_action("ctl:sleep", &cfg, 10_000);
    assert_eq!(st.sleep_timer, SleepTimer::Min15);
    assert_eq!(st.sleep_deadline_ms, 10_000 + 15 * 60_000);

    // Not expired yet
    assert!(!st.check_sleep_timer(&cfg, 10_000 + 60_000));
    assert!(st.is_playing);

    // Expired -> auto pauses!
    assert!(st.check_sleep_timer(&cfg, 10_000 + 15 * 60_000 + 1));
    assert!(!st.is_playing);
    assert_eq!(st.sleep_timer, SleepTimer::Off);

    // CanvasTap midpoint seek on progress bar
    let dur = st.current_track.as_ref().unwrap().duration_ms;
    st.handle_canvas_tap(PROGRESS_BAR_X + PROGRESS_BAR_W / 2, PROGRESS_BAR_Y + 4, &cfg, 20_000);
    assert!((st.progress_ms as i64 - (dur / 2) as i64).abs() < 1000);

    // CanvasTap 75% volume bar
    st.handle_canvas_tap(VOLUME_BAR_X + (VOLUME_BAR_W * 3) / 4, VOLUME_BAR_Y + 4, &cfg, 20_000);
    assert!((st.volume_percent as i16 - 75).abs() <= 1);
}

#[test]
fn all_screens_and_modals_pass_strict_layout_invariants() {
    setup_mock();
    let cfg = live_cfg();
    let mut st = AppState::new_demo(1_700_000_000_000);

    let check = |label: &str, state: &AppState| {
        let view = render_view(state, &cfg, 1_700_000_000_000);
        let bytes = serde_json::to_vec(&view).expect("serialize view");
        audit_view_json(label, &bytes)
    };

    // Now Playing (vinyl playing, vinyl paused, podcast episode)
    check("now_playing_playing", &st);
    st.is_playing = false;
    check("now_playing_paused", &st);
    st.is_playing = true;
    st.shuffle = true;
    st.repeat = RepeatMode::Track;
    st.sleep_timer = SleepTimer::Min30;
    st.sleep_deadline_ms = 1_700_000_000_000 + 30 * 60_000;
    st.current_track.as_mut().unwrap().is_episode = true;
    check("now_playing_podcast_active_toggles", &st);
    st.current_track.as_mut().unwrap().is_episode = false;

    // Add-to-Playlist modal
    st.add_to_playlist_open = true;
    check("modal_add_to_playlist", &st);
    st.add_to_playlist_open = false;

    // Lyrics (S / M / L)
    st.screen = Screen::Lyrics;
    for sz in [crate::state::LyricSize::Small, crate::state::LyricSize::Medium, crate::state::LyricSize::Large] {
        st.lyric_size = sz;
        check(&format!("lyrics_{sz:?}"), &st);
    }

    // Library (all 5 tabs + drill-downs)
    st.screen = Screen::Library;
    for tab in [
        LibraryTab::Playlists,
        LibraryTab::Liked,
        LibraryTab::Albums,
        LibraryTab::Podcasts,
        LibraryTab::Top,
    ] {
        st.library_tab = tab;
        st.drill_kind = DrillKind::None;
        check(&format!("lib_{tab:?}"), &st);
    }
    st.top_show_artists = true;
    check("lib_top_artists", &st);
    st.drill_kind = DrillKind::Playlist;
    st.drill_title = "Late Night Reading".into();
    st.drill_tracks = crate::demo::demo_playlist_tracks("demo_pl_1");
    check("lib_drill_playlist", &st);
    st.drill_kind = DrillKind::Show;
    st.drill_episodes = crate::demo::demo_episodes("demo_show_1");
    check("lib_drill_show", &st);

    // Search (moods + results for all 5 filters)
    st.screen = Screen::Search;
    st.show_moods = true;
    check("search_moods", &st);
    st.show_moods = false;
    st.search_query = "jazz".into();
    st.search_results.tracks = crate::demo::demo_tracks();
    st.search_results.albums = crate::demo::demo_albums();
    st.search_results.artists = crate::demo::demo_top_artists();
    st.search_results.playlists = crate::demo::demo_playlists();
    st.search_results.shows = crate::demo::demo_shows();
    for f in [
        SearchFilter::Track,
        SearchFilter::Album,
        SearchFilter::Artist,
        SearchFilter::Playlist,
        SearchFilter::Show,
    ] {
        st.search_filter = f;
        check(&format!("search_{f:?}"), &st);
    }

    // Queue & Recently Played
    st.screen = Screen::Queue;
    st.queue_tab = QueueTab::UpNext;
    check("queue_up_next", &st);
    st.queue_tab = QueueTab::Recent;
    check("queue_recent", &st);

    // Devices
    st.screen = Screen::Devices;
    check("devices", &st);

    // Setup (`full_canvas: false`!) + PKCE QR handoff (`full_canvas: false`!)
    st.screen = Screen::Setup;
    let v_setup = check("setup_native", &st);
    assert_eq!(v_setup["full_canvas"].as_bool(), Some(false));
    assert!(v_setup["actions"].as_array().unwrap().len() <= 3);

    st.pkce = Some(PkceSession::generate("cid", "http://127.0.0.1:8888/callback", &mut || 999));
    st.qr_handoff_open = true;
    let v_qr = check("setup_qr_handoff", &st);
    assert_eq!(v_qr["full_canvas"].as_bool(), Some(false));
    assert!(v_qr["qr_handoff"]["url"].as_str().unwrap().starts_with("https://accounts.spotify.com/authorize?"));
}

#[test]
fn all_api_endpoints_and_demo_playlist_workflow() {
    setup_mock();
    let cfg = live_cfg();
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let s2 = seen.clone();
    mock_host::set_http_handler(move |req| {
        s2.borrow_mut().push(format!("{} {}", req.method, req.url));
        if req.url.contains("/v1/me/playlists") {
            return HttpResp { ok: true, status: 200, body: r#"{"items":[{"id":"p1","uri":"spotify:playlist:p1","name":"My List","owner":{"display_name":"Me"},"tracks":{"total":2}}]}"#.into(), ..Default::default() };
        }
        if req.url.contains("/v1/users/") && req.method == "POST" {
            return HttpResp { ok: true, status: 201, body: r#"{"id":"p_new","uri":"spotify:playlist:p_new","name":"Focus","owner":{"display_name":"Me"},"tracks":{"total":0}}"#.into(), ..Default::default() };
        }
        if req.url.contains("/v1/playlists/") && req.method == "POST" {
            return HttpResp { ok: true, status: 201, body: r#"{"snapshot_id":"s1"}"#.into(), ..Default::default() };
        }
        if req.url.contains("/v1/me/player/devices") {
            return HttpResp { ok: true, status: 200, body: r#"{"devices":[{"id":"d1","name":"HiFi","type":"Speaker","is_active":false,"volume_percent":40}]}"#.into(), ..Default::default() };
        }
        if req.url.contains("/v1/me/player/queue") && req.method == "GET" {
            return HttpResp { ok: true, status: 200, body: r#"{"currently_playing":null,"queue":[{"id":"qt1","uri":"spotify:track:qt1","name":"Next Up","duration_ms":180000,"artists":[{"name":"B"}],"album":{"name":"A"}}]}"#.into(), ..Default::default() };
        }
        if req.url.contains("/v1/me/player/recently-played") {
            return HttpResp { ok: true, status: 200, body: r#"{"items":[{"played_at":"2026-12-19T14:30:00Z","track":{"id":"rt1","uri":"spotify:track:rt1","name":"Past","duration_ms":150000,"artists":[{"name":"C"}],"album":{"name":"D"}}}]}"#.into(), ..Default::default() };
        }
        if req.url.contains("/v1/search") {
            return HttpResp { ok: true, status: 200, body: r#"{"tracks":{"items":[{"id":"st1","uri":"spotify:track:st1","name":"Found Song","duration_ms":210000,"artists":[{"name":"F"}],"album":{"name":"G"}}]}}"#.into(), ..Default::default() };
        }
        if req.url.contains("/v1/recommendations") {
            return HttpResp { ok: true, status: 200, body: r#"{"tracks":[{"id":"rec1","uri":"spotify:track:rec1","name":"Radio Pick","duration_ms":190000,"artists":[{"name":"R"}],"album":{"name":"RA"}}]}"#.into(), ..Default::default() };
        }
        if req.url.contains("/api/get") {
            return HttpResp { ok: true, status: 200, body: r#"{"syncedLyrics":"[00:00.00]Hello E-Ink\n[00:10.00]Spinning vinyl"}"#.into(), ..Default::default() };
        }
        if req.url.contains("/v1/me/albums") {
            return HttpResp { ok: true, status: 200, body: r#"{"items":[{"album":{"id":"a1","uri":"spotify:album:a1","name":"Disk","artists":[{"name":"Art"}],"release_date":"2020","total_tracks":8}}]}"#.into(), ..Default::default() };
        }
        if req.url.contains("/v1/me/shows") {
            return HttpResp { ok: true, status: 200, body: r#"{"items":[{"show":{"id":"sh1","uri":"spotify:show:sh1","name":"Design Cast","publisher":"Pub","total_episodes":10}}]}"#.into(), ..Default::default() };
        }
        if req.url.contains("/v1/me/top/tracks") {
            return HttpResp { ok: true, status: 200, body: r#"{"items":[{"id":"tt1","uri":"spotify:track:tt1","name":"Top One","duration_ms":200000,"artists":[{"name":"Z"}],"album":{"name":"ZZ"}}]}"#.into(), ..Default::default() };
        }
        if req.url.ends_with("/v1/me") {
            return HttpResp { ok: true, status: 200, body: r#"{"id":"u1","display_name":"Tester","product":"premium","country":"US"}"#.into(), ..Default::default() };
        }
        HttpResp { ok: true, status: 204, ..Default::default() }
    });

    // Exercise Init -> Library -> Create Playlist -> Search -> Queue -> Devices -> Lyrics
    let _ = dispatch_event(PluginEvent::Init);
    let _ = dispatch_event(PluginEvent::Action { id: "nav:library".into() });
    let _ = dispatch_event(PluginEvent::SearchSubmit { query: "Focus".into() });
    let _ = dispatch_event(PluginEvent::Action { id: "lib:tab:albums".into() });
    let _ = dispatch_event(PluginEvent::Action { id: "lib:tab:podcasts".into() });
    let _ = dispatch_event(PluginEvent::Action { id: "lib:tab:top".into() });
    let _ = dispatch_event(PluginEvent::Action { id: "top_tr:radio:0".into() });
    let _ = dispatch_event(PluginEvent::Action { id: "nav:queue".into() });
    let _ = dispatch_event(PluginEvent::Action { id: "q:tab:recent".into() });
    let _ = dispatch_event(PluginEvent::Action { id: "nav:devices".into() });
    let _ = dispatch_event(PluginEvent::Action { id: "dev:transfer:0".into() });
    let _ = dispatch_event(PluginEvent::Action { id: "nav:search".into() });
    let _ = dispatch_event(PluginEvent::SearchSubmit { query: "ambient".into() });
    let _ = dispatch_event(PluginEvent::Action { id: "search:play_tr:0".into() });
    let _ = dispatch_event(PluginEvent::Action { id: "nav:lyrics".into() });
    let _ = dispatch_event(PluginEvent::Action { id: "lyrics:seek:10000".into() });

    let joined = seen.borrow().join("\n");
    for needle in [
        "/v1/me/playlists",
        "/v1/users/u1/playlists",
        "/v1/me/albums",
        "/v1/me/shows",
        "/v1/me/top/tracks",
        "/v1/recommendations",
        "/v1/me/player/queue",
        "/v1/me/player/recently-played",
        "/v1/me/player/devices",
        "PUT http://127.0.0.1:9999/v1/me/player",
        "/v1/search",
        "/api/get",
        "/v1/me/player/seek?position_ms=10000",
    ] {
        assert!(joined.contains(needle), "missing request {needle} in:\n{joined}");
    }

    // Check SearchSubmit routes properly per InputTarget
    let mut st = AppState::new_demo(0);
    st.screen = Screen::Library;
    st.library_tab = LibraryTab::Playlists;
    st.input_target = InputTarget::CreatePlaylist;
    let before = st.playlists.len();
    st.handle_search_submit("Morning Tea", &cfg, 0);
    assert_eq!(st.playlists.len(), before + 1);
    assert_eq!(st.playlists[0].name, "Morning Tea");
}

#[test]
fn adversarial_inputs_corrupted_kv_and_kv_size_caps() {
    setup_mock();
    // Corrupt KV JSON recovers gracefully to Demo Studio!
    crate::kv_set(KV_STATE_KEY, "{{NOT VALID JSON!!!");
    crate::kv_set(KV_LYRICS_KEY, "corrupted");
    crate::kv_set(KV_TOKEN_KEY, "bad");
    audit_view_json("recover_corrupt_kv", &dispatch_event(PluginEvent::Init));

    // Empty / huge / CJK / emoji / HTML SearchSubmit
    for q in [
        "".to_string(),
        "a".repeat(2500),
        "日本語の音楽 🎧 <script>alert(1)</script>".to_string(),
    ] {
        audit_view_json("fuzz_search", &dispatch_event(PluginEvent::SearchSubmit { query: q }));
    }

    // Out-of-bounds CanvasTap and bogus Action IDs
    audit_view_json("oob_tap", &dispatch_event(PluginEvent::CanvasTap { x: 9999, y: 9999 }));
    audit_view_json("bogus_action", &dispatch_event(PluginEvent::Action { id: "bogus:999:zzz".into() }));

    // All KV values strictly <= 256 KiB
    mock_host::KV.with(|m| {
        for (k, v) in m.borrow().iter() {
            assert!(v.len() <= 256 * 1024, "KV key {k} exceeded 256 KiB: {}", v.len());
        }
    });
}

#[test]
fn scratch_arena_zero_leak_and_exported_entry_points() {
    setup_mock();
    let p1 = calico_alloc(64);
    assert!(p1 != 0);
    SCRATCH.with(|c| assert_eq!(c.borrow().len(), 64));
    let p2 = calico_alloc(13);
    assert!(p2 != 0);
    SCRATCH.with(|c| assert_eq!(c.borrow().len(), 80));
    calico_reset_scratch();

    for _ in 0..80 {
        let p = calico_alloc(256);
        assert!(p != 0);
        calico_reset_scratch();
    }
    SCRATCH.with(|c| {
        assert_eq!(c.borrow().len(), 0);
        assert_eq!(c.borrow().capacity(), 65_536);
    });

    let packed = calico_handle_event(0, 0);
    let out_len = ((packed as u64) & 0xFFFF_FFFF) as usize;
    assert!(out_len > 200);
    LAST_OUT.with(|slot| {
        let bytes = slot.borrow();
        assert_eq!(bytes.len(), out_len);
        audit_view_json("abi_init", &bytes);
    });
    SCRATCH.with(|c| assert_eq!(c.borrow().len(), 0));
}

#[test]
fn pkce_qr_roundtrip_state_check_and_track_end_sleep_timer() {
    setup_mock();
    let cfg = live_cfg();
    let got_token_exchange = std::rc::Rc::new(std::cell::Cell::new(false));
    let gte = got_token_exchange.clone();
    mock_host::set_http_handler(move |req| {
        if req.url.ends_with("/api/token") {
            let body = req.body.as_deref().unwrap_or("");
            assert!(body.contains("grant_type=authorization_code"));
            assert!(body.contains("code_verifier="));
            assert!(body.contains("code=AUTH_CODE_777"));
            gte.set(true);
            return HttpResp {
                ok: true,
                status: 200,
                body: r#"{"access_token":"PKCE_ACCESS_TOK","refresh_token":"PKCE_REFRESH_TOK","expires_in":3600}"#.into(),
                ..Default::default()
            };
        }
        if req.url.ends_with("/v1/me") {
            return HttpResp {
                ok: true,
                status: 200,
                body: r#"{"id":"pkce_user","display_name":"PKCE Listener","product":"premium","country":"US"}"#.into(),
                ..Default::default()
            };
        }
        HttpResp { ok: true, status: 204, ..Default::default() }
    });

    // Clear access/refresh secrets so PKCE is primary
    mock_host::SECRETS.with(|m| m.borrow_mut().clear());
    let mut st = AppState::new_demo(50_000);
    st.screen = Screen::Setup;
    st.handle_action("auth:start_pkce", &cfg, 50_000);
    assert!(st.qr_handoff_open);
    let state_param = st.pkce.as_ref().unwrap().state.clone();

    // State mismatch rejected
    st.handle_search_submit(
        "http://127.0.0.1:8888/callback?code=AUTH_CODE_777&state=WRONG_STATE",
        &cfg,
        51_000,
    );
    assert!(st.last_error.contains("mismatch"));
    assert!(!got_token_exchange.get());

    // Matching state completes exchange!
    st.handle_search_submit(
        &format!("http://127.0.0.1:8888/callback?code=AUTH_CODE_777&state={state_param}"),
        &cfg,
        52_000,
    );
    assert!(got_token_exchange.get());
    assert!(!st.qr_handoff_open);
    assert!(!st.demo_mode);
    assert_eq!(st.profile.as_ref().unwrap().display_name, "PKCE Listener");

    // Verify rendered Setup view leaks neither PKCE token
    let setup_json = serde_json::to_string(&render_view(&st, &cfg, 52_000)).unwrap();
    assert!(!setup_json.contains("PKCE_ACCESS_TOK"));
    assert!(!setup_json.contains("PKCE_REFRESH_TOK"));

    // Verify TrackEnd sleep timer pauses when track changes
    st.demo_mode = true;
    st.is_playing = true;
    st.sleep_timer = SleepTimer::TrackEnd;
    st.sleep_track_id = "track_old".into();
    st.current_track.as_mut().unwrap().id = "track_new".into();
    assert!(st.check_sleep_timer(&cfg, 60_000));
    assert!(!st.is_playing);
    assert_eq!(st.sleep_timer, SleepTimer::Off);

    // Verify progress & volume tap bars have NO HitRegion covering their centers
    st.screen = Screen::NowPlaying;
    let np_bytes = serde_json::to_vec(&render_view(&st, &cfg, 60_000)).unwrap();
    let np_val = audit_view_json("tap_bar_clear", &np_bytes);
    for cmd in np_val["canvas"]["commands"].as_array().unwrap() {
        if cmd["op"] == "hit_region" {
            let x = cmd["x"].as_i64().unwrap();
            let y = cmd["y"].as_i64().unwrap();
            let w = cmd["w"].as_i64().unwrap();
            let h = cmd["h"].as_i64().unwrap();
            let px = i64::from(PROGRESS_BAR_X + PROGRESS_BAR_W / 2);
            let py = i64::from(PROGRESS_BAR_Y + 4);
            let vx = i64::from(VOLUME_BAR_X + VOLUME_BAR_W / 2);
            let vy = i64::from(VOLUME_BAR_Y + 4);
            assert!(!(px >= x && px < x + w && py >= y && py < y + h), "progress bar blocked by {}", cmd["id"]);
            assert!(!(vx >= x && vx < x + w && vy >= y && vy < y + h), "volume bar blocked by {}", cmd["id"]);
        }
    }
}

#[test]
fn audit_round2_regressions_utf8_oauth_pagination_bounds_and_ux() {
    setup_mock();
    let cfg = live_cfg();

    // 1. extract_oauth_code ignores unicode=/passcode=/myerror=
    assert_eq!(
        extract_oauth_code("passcode=12345678").unwrap(),
        ("passcode=12345678".into(), None)
    );
    assert_eq!(
        extract_oauth_code("myerror=not_an_oauth_err").unwrap(),
        ("myerror=not_an_oauth_err".into(), None)
    );
    assert!(extract_oauth_code("http://127.0.0.1:8888/callback?unicode=1").is_err());

    // 2. Trailing LRC [offset:...] shifts earlier lines too
    let trailing_offset = parse_lrc("[00:02.00]Start\n[00:10.00]Next\n[offset:1000]\n");
    assert_eq!(trailing_offset[0].time_ms, Some(3_000));
    assert_eq!(trailing_offset[1].time_ms, Some(11_000));

    // 3. UTF-8 played_at, "show": null, HTML description, additional_types, token 400 detail,
    //    ok:true/status:400 rejection, single refresh attempt, and live pagination >20!
    let token_hits = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let th = token_hits.clone();
    mock_host::set_http_handler(move |req| {
        if req.url.ends_with("/api/token") {
            th.set(th.get() + 1);
            return HttpResp {
                ok: true, // intentionally mismatched!
                status: 400,
                body: r#"{"error":"invalid_grant","error_description":"Refresh token expired"}"#.into(),
                ..Default::default()
            };
        }
        if req.url.contains("/v1/me/player/recently-played") {
            return HttpResp {
                ok: true,
                status: 200,
                body: r#"{"items":[{"played_at":"2026-01-01T…x","track":{"id":"t1","uri":"spotify:track:t1","name":"Safe UTF8","show":null,"duration_ms":100000,"artists":[{"name":"A"}],"album":{"name":"B"}}}]}"#.into(),
                ..Default::default()
            };
        }
        if req.url.contains("/v1/me/playlists?") {
            return HttpResp {
                ok: true,
                status: 200,
                body: r#"{"total":1,"items":[{"id":"pl1","uri":"spotify:playlist:pl1","name":"Desc Test","description":"Rock &amp; Roll &#x27;26 <a href=\"https://x\">link</a>","owner":{"display_name":"Me"},"tracks":{"total":1}}]}"#.into(),
                ..Default::default()
            };
        }
        if req.url.contains("/v1/playlists/pl1/tracks") {
            assert!(req.url.contains("additional_types=track,episode"));
            return HttpResp { ok: true, status: 200, body: r#"{"items":[]}"#.into(), ..Default::default() };
        }
        if req.url.contains("/v1/me/tracks?limit=20&offset=0") {
            let items: Vec<String> = (0..20)
                .map(|i| format!(r#"{{"track":{{"id":"lt{i}","uri":"spotify:track:lt{i}","name":"Liked {i}","duration_ms":120000,"artists":[{{"name":"X"}}],"album":{{"name":"Y"}}}}}}"#))
                .collect();
            return HttpResp {
                ok: true,
                status: 200,
                body: format!(r#"{{"total":25,"items":[{}]}}"#, items.join(",")),
                ..Default::default()
            };
        }
        if req.url.contains("/v1/me/tracks?limit=20&offset=18") {
            let items: Vec<String> = (18..25)
                .map(|i| format!(r#"{{"track":{{"id":"lt{i}","uri":"spotify:track:lt{i}","name":"Liked {i}","duration_ms":120000,"artists":[{{"name":"X"}}],"album":{{"name":"Y"}}}}}}"#))
                .collect();
            return HttpResp {
                ok: true,
                status: 200,
                body: format!(r#"{{"total":25,"items":[{}]}}"#, items.join(",")),
                ..Default::default()
            };
        }
        if req.url.contains("/v1/me/player/pause") {
            return HttpResp { ok: false, status: 500, body: String::new(), ..Default::default() };
        }
        HttpResp { ok: true, status: 204, ..Default::default() }
    });

    // Recently played with UTF-8 after 'T' and "show": null -> no panic, classified as track!
    let mut st = AppState::new_demo(100_000);
    st.demo_mode = false;
    st.screen = Screen::Queue;
    st.queue_tab = QueueTab::Recent;
    st.handle_action("q:tab:recent", &cfg, 100_000);
    assert_eq!(st.recent_items.len(), 1);
    assert!(!st.recent_items[0].track.is_episode);

    // Playlist HTML cleanup & additional_types=track,episode
    st.screen = Screen::Library;
    st.library_tab = LibraryTab::Playlists;
    st.handle_action("lib:tab:playlists", &cfg, 100_000);
    assert_eq!(st.playlists[0].description, "Rock & Roll '26 link");
    st.handle_action("pl:open:0", &cfg, 100_000);

    // Live Liked Songs pagination past 20 items!
    st.handle_action("lib:tab:liked", &cfg, 100_000);
    assert_eq!(st.liked_total, 25);
    assert_eq!(st.liked_offset, 0);
    assert_eq!(st.liked_tracks.len(), 20);
    st.handle_action("lib:next", &cfg, 100_000); // page 1 (6..12)
    st.handle_action("lib:next", &cfg, 100_000); // page 2 (12..18)
    st.handle_action("lib:next", &cfg, 100_000); // page 3 (18..24 -> fetches offset=18!)
    assert_eq!(st.liked_offset, 18);
    assert_eq!(st.liked_tracks[0].name, "Liked 18");
    let v_p3 = serde_json::to_string(&render_view(&st, &cfg, 100_000)).unwrap();
    assert!(v_p3.contains("Liked 18"));
    assert!(v_p3.contains("loaded 19"));

    // Sleep timer failure on live pause keeps is_playing = true
    st.is_playing = true;
    st.sleep_timer = SleepTimer::Min15;
    st.sleep_deadline_ms = 100_000;
    assert!(st.check_sleep_timer(&cfg, 100_001));
    assert!(st.is_playing, "failed live pause must not desync is_playing");
    assert!(st.last_error.contains("Sleep timer pause failed"));

    // Single refresh attempt on expired token + 400 error_description surfaced
    st.token_cache.access_token = "EXPIRED".into();
    st.token_cache.expires_at_ms = 50_000;
    st.token_cache.config_fingerprint = crate::auth::TokenCache::fingerprint(
        cfg.client_id.trim(),
        cfg.access_token_secret.trim(),
        cfg.refresh_token_secret.trim(),
    );
    token_hits.set(0);
    let mut c = crate::api::SpotifyClient::new(&cfg, &mut st.token_cache, 100_000);
    let err = c.refresh_access_token().unwrap_err();
    assert!(err.contains("expired") && err.contains("sign in again"));
    assert_eq!(token_hits.get(), 1);

    // Demo zero-hit search returns empty (no fabricated fallback!)
    st.demo_mode = true;
    st.handle_search_submit("zzzznonexistentxyz999", &cfg, 100_000);
    assert!(st.search_results.tracks.is_empty());
    let v_empty = serde_json::to_string(&render_view(&st, &cfg, 100_000)).unwrap();
    assert!(v_empty.contains("No matching results found"));

    // PKCE dismiss & config change clear verifier
    st.screen = Screen::Setup;
    st.handle_action("auth:start_pkce", &cfg, 100_000);
    assert!(st.pkce.is_some());
    st.handle_action("auth:dismiss_qr", &cfg, 100_000);
    assert!(st.pkce.is_none());

    st.handle_action("auth:start_pkce", &cfg, 100_000);
    assert!(st.pkce.is_some());
    let mut changed_cfg = cfg.clone();
    changed_cfg.client_id = "different_client_id".into();
    st.handle_config_changed(&changed_cfg, 100_000);
    assert!(st.pkce.is_none() && !st.qr_handoff_open);

    // Mute restores exact 15% (not jumped to 20%)
    st.demo_mode = true;
    st.volume_percent = 15;
    st.handle_action("ctl:mute", &cfg, 100_000);
    assert_eq!(st.volume_percent, 0);
    st.handle_action("ctl:mute", &cfg, 100_000);
    assert_eq!(st.volume_percent, 15);

    // Empty device.id & empty track.uri guarded
    st.devices = vec![crate::state::ConnectDevice {
        id: String::new(),
        name: "Ghost".into(),
        device_type: "Speaker".into(),
        is_active: false,
        is_restricted: false,
        volume_percent: 50,
    }];
    st.handle_action("dev:transfer:0", &cfg, 100_000);
    assert!(st.status_message.contains("no addressable"));

    // Add-to-Playlist modal pagination with 10 playlists
    st.playlists = (0..10)
        .map(|i| crate::state::PlaylistSummary {
            id: format!("p{i}"),
            uri: format!("spotify:playlist:p{i}"),
            name: format!("List {i}"),
            owner: "Me".into(),
            track_count: i,
            description: "x".repeat(400),
        })
        .collect();
    st.screen = Screen::NowPlaying;
    st.add_to_playlist_open = true;
    st.add_to_playlist_page = 0;
    st.handle_action("modal:next", &cfg, 100_000);
    assert_eq!(st.add_to_playlist_page, 1);
    let modal_json = serde_json::to_vec(&render_view(&st, &cfg, 100_000)).unwrap();
    let mv = audit_view_json("modal_page2", &modal_json);
    assert!(serde_json::to_string(&mv).unwrap().contains("List 9"));
    assert!(st.playlists[0].description.len() <= 160);

    // Scratch arena shrinks after >256 KiB spike
    let _ = calico_alloc(300_000);
    calico_reset_scratch();
    SCRATCH.with(|c| assert!(c.borrow().capacity() <= 65_536));
}

#[test]
fn v020_calm_eink_zero_jargon_and_phone_qr_handoff() {
    use std::cell::Cell;
    use std::rc::Rc;

    // 1. Verify Cargo.toml / plugin.toml parity (0.2.0), <= 280B description, zero jargon labels/descriptions,
    //    and retired scratchy PNGs removed from assets/.
    let cargo_txt = include_str!("../Cargo.toml");
    let plugin_txt = include_str!("../plugin.toml");
    assert!(cargo_txt.contains("version = \"0.2.0\""));
    assert!(plugin_txt.contains("version = \"0.2.0\""));
    for line in plugin_txt.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("description = \"") {
            let desc = rest.trim_end_matches('"');
            assert!(desc.len() <= 280, "description > 280B: {}", desc.len());
            assert_no_jargon("plugin.toml description", desc);
        }
        if let Some(rest) = t.strip_prefix("label = \"") {
            let lbl = rest.trim_end_matches('"');
            assert_no_jargon("plugin.toml label", lbl);
        }
    }
    let assets_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    for retired in ["vinyl.png", "tonearm.png", "eq_bars.png"] {
        assert!(!assets_dir.join(retired).exists(), "retired scratchy asset still present: {retired}");
    }

    setup_mock();
    let me_hits = Rc::new(Cell::new(0usize));
    let player_hits = Rc::new(Cell::new(0usize));
    let me_c = me_hits.clone();
    let pl_c = player_hits.clone();
    mock_host::set_http_handler(move |req| {
        if req.url.ends_with("/v1/me") {
            me_c.set(me_c.get() + 1);
            HttpResp {
                ok: true,
                status: 200,
                content_type: Some("application/json".into()),
                body: r#"{"id":"u_live","display_name":"Ada Lovelace","product":"premium","country":"GB"}"#.into(),
                error: None,
            }
        } else if req.url.contains("/v1/me/player") {
            pl_c.set(pl_c.get() + 1);
            HttpResp {
                ok: true,
                status: 200,
                content_type: Some("application/json".into()),
                body: r#"{"is_playing":true,"progress_ms":12000,"shuffle_state":false,"repeat_state":"off","device":{"id":"d1","name":"Desk Speaker","type":"Speaker","is_active":true,"is_restricted":false,"volume_percent":60},"item":{"id":"t_live","uri":"spotify:track:t_live","name":"Live Track","duration_ms":180000,"artists":[{"name":"Live Artist"}],"album":{"name":"Live LP"}}}"#.into(),
                error: None,
            }
        } else if req.url.contains("/v1/me/tracks/contains") {
            HttpResp {
                ok: true,
                status: 200,
                content_type: Some("application/json".into()),
                body: "[true]".into(),
                error: None,
            }
        } else if req.url.contains("/v1/audio-features/") {
            HttpResp {
                ok: true,
                status: 200,
                content_type: Some("application/json".into()),
                body: r#"{"tempo":118.0,"energy":0.6,"valence":0.7,"danceability":0.5}"#.into(),
                error: None,
            }
        } else {
            HttpResp {
                ok: false,
                status: 404,
                content_type: None,
                body: String::new(),
                error: None,
            }
        }
    });

    // 2. Unconfigured Demo Preview -> Account screen puts zero-jargon Phone QR FIRST!
    mock_host::CONFIG.with(|m| {
        let mut map = m.borrow_mut();
        map.insert("client_id".into(), "cid_abc".into());
        map.insert("redirect_uri".into(), "http://127.0.0.1:8888/callback".into());
        map.insert("api_base_url".into(), "http://127.0.0.1:9999".into());
    });
    let init_bytes = dispatch_event(PluginEvent::Init);
    let init_view = audit_view_json("v020_init_demo", &init_bytes);
    assert_eq!(init_view["canvas"]["anim_frames"].as_u64(), Some(0));

    let setup_bytes = dispatch_event(PluginEvent::Action { id: "nav:setup".into() });
    let setup_view = audit_view_json("v020_setup_signed_out", &setup_bytes);
    assert_eq!(setup_view["full_canvas"].as_bool(), Some(false));
    let items = setup_view["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0]["title"].as_str(), Some("Sign in with your phone"));
    assert_eq!(items[1]["title"].as_str(), Some("Demo Preview"));
    assert_eq!(items[2]["title"].as_str(), Some("App Settings"));
    assert_eq!(items[2]["badge"].as_str(), Some("1 lyric saved"));
    let actions = setup_view["actions"].as_array().unwrap();
    assert_eq!(actions[0]["id"].as_str(), Some("auth:phone_qr"));
    assert_eq!(actions[0]["label"].as_str(), Some("Sign in on Phone (QR)"));

    // 3. Tapping `auth:phone_qr` returns `calico://spotify-signin` QR with zero search bar & zero jargon.
    let qr_bytes = dispatch_event(PluginEvent::Action { id: "auth:phone_qr".into() });
    let qr_view = audit_view_json("v020_phone_qr", &qr_bytes);
    assert_eq!(qr_view["full_canvas"].as_bool(), Some(false));
    assert!(qr_view["search_bar"].is_null(), "1-scan phone QR must not show confusing paste box");
    assert_eq!(qr_view["qr_handoff"]["title"].as_str(), Some("Sign in to Spotify"));
    assert_eq!(qr_view["qr_handoff"]["url"].as_str(), Some("calico://spotify-signin"));
    assert_eq!(qr_view["qr_handoff"]["dismiss_action"].as_str(), Some("auth:dismiss_qr"));

    // Dismiss closes cleanly
    let dismissed = audit_view_json(
        "v020_phone_qr_dismissed",
        &dispatch_event(PluginEvent::Action { id: "auth:dismiss_qr".into() }),
    );
    assert!(dismissed["qr_handoff"].is_null());

    // 4. Re-open phone QR, simulate phone sign-in writing credentials + ConfigChanged -> auto-activates!
    let _ = dispatch_event(PluginEvent::Action { id: "auth:phone_qr".into() });
    mock_host::SECRETS.with(|m| {
        let mut map = m.borrow_mut();
        map.insert("access_token".into(), "SUPER_SECRET_ACCESS_987".into());
        map.insert("refresh_token".into(), "SUPER_SECRET_REFRESH_654".into());
    });
    let live_view = audit_view_json("v020_after_phone_signin", &dispatch_event(PluginEvent::ConfigChanged));
    assert!(live_view["qr_handoff"].is_null(), "phone QR must close automatically after sign-in");
    assert_eq!(live_view["status_banner"].as_str(), Some("Connected to Spotify!"));
    assert!(me_hits.get() >= 1 && player_hits.get() >= 1);
    assert_eq!(live_view["items"][0]["title"].as_str(), Some("Connected as Ada Lovelace"));
    assert_eq!(live_view["items"][0]["subtitle"].as_str(), Some("Account active — playback controls ready."));
    assert_eq!(live_view["actions"][0]["label"].as_str(), Some("Refresh"));
    assert_eq!(live_view["actions"][1]["label"].as_str(), Some("Sign Out"));

    // 5. Legacy PKCE redirect_uri / client_id change clears stale pkce session cleanly.
    let _ = dispatch_event(PluginEvent::Action { id: "auth:start_pkce".into() });
    mock_host::CONFIG.with(|m| {
        m.borrow_mut().insert("redirect_uri".into(), "http://127.0.0.1:9990/callback".into());
    });
    let _ = audit_view_json("v020_redir_changed", &dispatch_event(PluginEvent::ConfigChanged));
    mock_host::SECRETS.with(|m| m.borrow_mut().clear());
    let cleared_view = audit_view_json("v020_signed_out", &dispatch_event(PluginEvent::ConfigChanged));
    let raw_cleared = serde_json::to_string(&cleared_view).unwrap();
    assert!(raw_cleared.contains("Signed out"));
    assert!(!raw_cleared.contains("Ada Lovelace"));
    assert!(raw_cleared.contains("Demo Preview"));
}
