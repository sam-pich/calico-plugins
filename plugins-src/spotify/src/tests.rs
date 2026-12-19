//! Extensive unit, invariant, typography, live-poll, artwork, swipe, and UX tests for calico.spotify v0.4.0.

use crate::api::{pick_spotify_image, ApiConfig, HttpResp};
use crate::auth::{
    base64url_encode, extract_oauth_code, pkce_challenge_s256, sha256_hex, PkceSession,
};
use crate::canvas::{render_view, CANVAS_H, CANVAS_W, MIN_FONT_PX};
use crate::lyrics::{active_line_index, parse_lrc, parse_lrclib_response, LyricsCache, TrackLyrics};
use crate::state::{
    AppState, DrillKind, InputTarget, LibraryTab, QueueTab, RepeatMode, Screen, SearchFilter,
    SleepTimer, DEFAULT_REDIRECT_URI, KV_LYRICS_KEY, KV_STATE_KEY, KV_TOKEN_KEY,
    LIVE_POLL_ACTION, LIVE_POLL_INTERVAL_MS, PROGRESS_BAR_W, PROGRESS_BAR_X, PROGRESS_BAR_Y,
    VOLUME_BAR_W, VOLUME_BAR_X, VOLUME_BAR_Y,
};
use crate::{
    calico_alloc, calico_handle_event, calico_reset_scratch, dispatch_event, mock_host,
    reset_cached_state, PluginEvent, LAST_OUT, SCRATCH,
};

fn setup_mock() {
    mock_host::reset_all();
    reset_cached_state();
    calico_reset_scratch();
}

fn live_cfg() -> ApiConfig {
    mock_host::CONFIG.with(|m| {
        let mut map = m.borrow_mut();
        map.insert("client_id".into(), "test_client_123".into());
        map.insert("redirect_uri".into(), DEFAULT_REDIRECT_URI.into());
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
        redirect_uri: DEFAULT_REDIRECT_URI.into(),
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

fn find_hit_at(val: &serde_json::Value, px: i64, py: i64) -> Option<String> {
    let cmds = val["canvas"]["commands"].as_array()?;
    for cmd in cmds {
        if cmd["op"] == "hit_region" {
            let x = cmd["x"].as_i64().unwrap();
            let y = cmd["y"].as_i64().unwrap();
            let w = cmd["w"].as_i64().unwrap();
            let h = cmd["h"].as_i64().unwrap();
            if px >= x && px < x + w && py >= y && py < y + h {
                return cmd["id"].as_str().map(String::from);
            }
        }
    }
    None
}

fn audit_view_json(label: &str, json_bytes: &[u8]) -> serde_json::Value {
    assert!(
        json_bytes.len() <= 1024 * 1024,
        "{label}: view JSON {} exceeds 1 MiB",
        json_bytes.len()
    );
    let val: serde_json::Value = serde_json::from_slice(json_bytes).expect("valid JSON view");

    let raw = std::str::from_utf8(json_bytes).expect("utf8");
    for sec in [
        "SUPER_SECRET_ACCESS_987",
        "SUPER_SECRET_REFRESH_654",
        "SUPER_SECRET_CLIENT_321",
    ] {
        assert!(!raw.contains(sec), "{label}: secret leaked into rendered view!");
    }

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

    let remote_assets = val.get("remote_assets").and_then(|v| v.as_object());
    if let Some(map) = remote_assets {
        assert!(
            map.len() <= 24,
            "{label}: remote_assets has {} entries (max 24)",
            map.len()
        );
        for (k, v) in map {
            let url = v.as_str().unwrap_or("");
            assert!(
                url.starts_with("https://"),
                "{label}: remote_assets[{k}] must be https://, got '{url}'"
            );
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
                    if op == "text" || op == "text_wrap" {
                        let size = cmd["size"].as_u64().expect("text size");
                        assert!(
                            size >= u64::from(MIN_FONT_PX),
                            "{label}: cmd #{ci} ({op}) font size {size}px < {MIN_FONT_PX}px minimum! text={:?}",
                            cmd.get("text").and_then(|v| v.as_str())
                        );
                        assert!(
                            size <= 96,
                            "{label}: cmd #{ci} ({op}) font size {size}px > 96px runtime clamp!"
                        );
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
                    let map = remote_assets.unwrap_or_else(|| {
                        panic!("{label}: blit #{ci} references '{asset}' but remote_assets missing")
                    });
                    assert!(
                        map.contains_key(asset),
                        "{label}: blit #{ci} references '{asset}' missing from remote_assets"
                    );
                    let dx = cmd["dst_x"].as_i64().unwrap();
                    let dy = cmd["dst_y"].as_i64().unwrap();
                    let dw = cmd["dst_w"].as_i64().unwrap_or(0);
                    let dh = cmd["dst_h"].as_i64().unwrap_or(0);
                    assert!(
                        dx >= 0 && dy >= 0 && dw > 0 && dh > 0 && dx + dw <= 1264 && dy + dh <= 1680,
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

        if val["full_canvas"].as_bool() == Some(true) {
            assert!(
                hits.iter().any(|h| h.0 == "__close_plugin__"),
                "{label}: missing __close_plugin__"
            );
        }
    }
    val
}

fn attach_mock_images(st: &mut AppState) {
    if let Some(t) = st.current_track.as_mut() {
        t.image_url = "https://i.scdn.co/image/np_cover".into();
    }
    for (i, q) in st.queue_items.iter_mut().enumerate() {
        q.track.image_url = format!("https://i.scdn.co/image/queue_{i}");
    }
    for (i, r) in st.recent_items.iter_mut().enumerate() {
        r.track.image_url = format!("https://i.scdn.co/image/recent_{i}");
    }
    for (i, pl) in st.playlists.iter_mut().enumerate() {
        pl.image_url = format!("https://mosaic.scdn.co/300/pl_{i}");
    }
    for (i, tr) in st.liked_tracks.iter_mut().enumerate() {
        tr.image_url = format!("https://i.scdn.co/image/liked_{i}");
    }
    for (i, alb) in st.albums.iter_mut().enumerate() {
        alb.image_url = format!("https://i.scdn.co/image/album_{i}");
    }
    for (i, sh) in st.shows.iter_mut().enumerate() {
        sh.image_url = format!("https://i.scdn.co/image/show_{i}");
    }
    for (i, art) in st.top_artists.iter_mut().enumerate() {
        art.image_url = format!("https://i.scdn.co/image/artist_{i}");
    }
    for (i, tr) in st.top_tracks.iter_mut().enumerate() {
        tr.image_url = format!("https://i.scdn.co/image/top_tr_{i}");
    }
}

#[test]
fn sha256_base64url_and_pkce_rfc_vectors() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    assert_eq!(
        pkce_challenge_s256(verifier),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
    assert_eq!(base64url_encode(b"f"), "Zg");
    assert_eq!(base64url_encode(b"fo"), "Zm8");
    assert_eq!(base64url_encode(b"foo"), "Zm9v");

    assert_eq!(
        extract_oauth_code("https://sampich.com/calico-spotify/callback/?code=AQD123456&state=xyz").unwrap(),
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
    let pkce = PkceSession::generate("my_client_id", DEFAULT_REDIRECT_URI, &mut || {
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

    let plain_json = r#"{"instrumental":false,"plainLyrics":"Line A\nLine B\n"}"#;
    let parsed = parse_lrclib_response("t1", "Song", "Artist", plain_json).unwrap();
    assert!(!parsed.synced);
    assert_eq!(parsed.lines.len(), 2);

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
fn oauth_401_auto_refresh_retry_and_no_deprecated_audio_features() {
    setup_mock();
    let _cfg = live_cfg();
    let call_count = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let cc = call_count.clone();
    mock_host::set_http_handler(move |req| {
        cc.set(cc.get() + 1);
        assert!(
            !req.url.contains("/v1/audio-features"),
            "deprecated /v1/audio-features must never be called: {}",
            req.url
        );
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
                body: r#"{"is_playing":true,"progress_ms":42000,"shuffle_state":false,"repeat_state":"off","device":{"id":"d1","name":"Sonos","type":"Speaker","is_active":true,"volume_percent":55},"item":{"id":"t1","uri":"spotify:track:t1","name":"Test Track","duration_ms":200000,"artists":[{"id":"a1","name":"Artist A"}],"album":{"name":"Alb","release_date":"2025-01-01","images":[{"url":"https://i.scdn.co/image/300","width":300}]}}}"#.into(),
                ..Default::default()
            };
        }
        if req.url.contains("/v1/me/tracks/contains") {
            return HttpResp { ok: true, status: 200, body: "[true]".into(), ..Default::default() };
        }
        HttpResp { ok: true, status: 204, ..Default::default() }
    });

    let v_init = dispatch_event(PluginEvent::Init);
    let init_parsed = audit_view_json("live_init", &v_init);
    assert_eq!(
        init_parsed["remote_assets"].as_object().unwrap().values().next().and_then(|v| v.as_str()),
        Some("https://i.scdn.co/image/300")
    );

    let v_pause = dispatch_event(PluginEvent::Action { id: "ctl:toggle".into() });
    let parsed = audit_view_json("live_pause_after_401", &v_pause);
    let raw = serde_json::to_string(&parsed).unwrap();
    assert!(!raw.contains("FRESH_SHORT_LIVED_TOK"), "refreshed token leaked into view!");
    assert!(!raw.contains("Unauthorized"), "should have auto-recovered from 401!");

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

    let state_kv = crate::kv_get(KV_STATE_KEY).unwrap_or_default();
    assert!(!state_kv.contains("SUPER_SECRET_CLIENT_321"));
    assert!(!state_kv.contains("SUPER_SECRET_REFRESH_654"));
    assert!(!state_kv.contains("SUPER_SECRET_ACCESS_987"));
}

#[test]
fn http_error_codes_403_404_429_and_malformed_json_graceful() {
    setup_mock();
    let _cfg = live_cfg();

    mock_host::set_http_handler(|_| HttpResp {
        ok: false,
        status: 403,
        body: r#"{"error":{"message":"Player command failed: Premium required"}}"#.into(),
        ..Default::default()
    });
    let v403 = audit_view_json("err_403", &dispatch_event(PluginEvent::Init));
    assert!(serde_json::to_string(&v403).unwrap().contains("Premium required"));

    mock_host::set_http_handler(|_| HttpResp {
        ok: false,
        status: 404,
        body: r#"{"error":{"reason":"NO_ACTIVE_DEVICE"}}"#.into(),
        ..Default::default()
    });
    let v404 = audit_view_json("err_404", &dispatch_event(PluginEvent::Action { id: "sync_now".into() }));
    assert!(serde_json::to_string(&v404).unwrap().contains("No active Spotify device"));

    mock_host::set_http_handler(|_| HttpResp {
        ok: false,
        status: 429,
        body: String::new(),
        ..Default::default()
    });
    let v429 = audit_view_json("err_429", &dispatch_event(PluginEvent::Action { id: "sync_now".into() }));
    assert!(serde_json::to_string(&v429).unwrap().contains("Rate limited"));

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

    assert!(!st.check_sleep_timer(&cfg, 10_000 + 60_000));
    assert!(st.is_playing);

    assert!(st.check_sleep_timer(&cfg, 10_000 + 15 * 60_000 + 1));
    assert!(!st.is_playing);
    assert_eq!(st.sleep_timer, SleepTimer::Off);

    let dur = st.current_track.as_ref().unwrap().duration_ms;
    st.handle_canvas_tap(PROGRESS_BAR_X + PROGRESS_BAR_W / 2, PROGRESS_BAR_Y + 3, &cfg, 20_000);
    assert!((st.progress_ms as i64 - (dur / 2) as i64).abs() < 1000);

    st.handle_canvas_tap(VOLUME_BAR_X + (VOLUME_BAR_W * 3) / 4, VOLUME_BAR_Y + 3, &cfg, 20_000);
    assert!((st.volume_percent as i16 - 75).abs() <= 1);
}

#[test]
fn all_screens_modals_and_artwork_pass_strict_layout_invariants() {
    setup_mock();
    let cfg = live_cfg();
    let mut st = AppState::new_demo(1_700_000_000_000);

    let check = |label: &str, state: &AppState| {
        let view = render_view(state, &cfg, 1_700_000_000_000);
        let bytes = serde_json::to_vec(&view).expect("serialize view");
        audit_view_json(label, &bytes)
    };

    // Signed-out welcome (`full_canvas: true`, zero dock clutter, crisp QR + demo CTAs)
    let mut empty_cfg = cfg.clone();
    empty_cfg.client_id.clear();
    empty_cfg.access_token_secret.clear();
    empty_cfg.refresh_token_secret.clear();
    let st_signed_out = AppState::new_signed_out();
    let v_welcome = serde_json::to_vec(&render_view(&st_signed_out, &empty_cfg, 1_700_000_000_000)).unwrap();
    let welcome = audit_view_json("welcome_signed_out", &v_welcome);
    assert_eq!(welcome["full_canvas"].as_bool(), Some(true));
    let w_raw = serde_json::to_string(&welcome).unwrap();
    assert!(w_raw.contains("Sign in with Phone (QR)"));
    assert!(w_raw.contains("Preview with Sample Music"));
    assert_eq!(find_hit_at(&welcome, 632, 940).as_deref(), Some("auth:phone_qr"));
    assert_eq!(find_hit_at(&welcome, 632, 1066).as_deref(), Some("auth:enter_demo"));

    // Now Playing without art (editorial sleeve), paused, podcast, and WITH real album art + prefetch
    let np_plain = check("now_playing_playing_sleeve", &st);
    assert!(!serde_json::to_string(&np_plain).unwrap().contains("Vol 70%"), "redundant Vol% must be gone");
    assert!(!serde_json::to_string(&np_plain).unwrap().contains("SIDE A"), "no fake LP gimmick");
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

    // Attach real artwork URLs across tracks, queue, playlists, liked, albums, shows, artists
    attach_mock_images(&mut st);
    // With default demo toast visible, artwork sits cleanly below toast (420x420 at x=422, y=160)
    let np_art_toast = check("now_playing_with_art_and_toast", &st);
    let np_toast_blit = np_art_toast["canvas"]["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["op"] == "blit_asset")
        .expect("Now Playing BlitAsset with toast");
    assert_eq!(np_toast_blit["dst_x"].as_i64(), Some(422));
    assert_eq!(np_toast_blit["dst_y"].as_i64(), Some(160));
    assert_eq!(np_toast_blit["dst_w"].as_i64(), Some(420));
    assert_eq!(np_toast_blit["dst_h"].as_i64(), Some(420));

    // Without toast (calm normal listening!), artwork expands to centered 440x440 at (412, 132)
    st.status_message.clear();
    let np_art = check("now_playing_with_art", &st);
    let np_ra = np_art["remote_assets"].as_object().expect("Now Playing remote_assets");
    assert!(np_ra.len() > 1 && np_ra.len() <= 24, "expected hero art + prefetch, got {}", np_ra.len());
    assert!(np_ra.keys().any(|k| k.starts_with("remote:np_art_")));
    assert!(np_ra.keys().any(|k| k.starts_with("__prefetch__")));
    let np_blit = np_art["canvas"]["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["op"] == "blit_asset")
        .expect("Now Playing BlitAsset");
    assert_eq!(np_blit["dst_x"].as_i64(), Some(412));
    assert_eq!(np_blit["dst_y"].as_i64(), Some(132));
    assert_eq!(np_blit["dst_w"].as_i64(), Some(440));
    assert_eq!(np_blit["dst_h"].as_i64(), Some(440));

    // Whole-row clickable Add-to-Playlist modal
    st.add_to_playlist_open = true;
    let modal = check("modal_add_to_playlist", &st);
    assert_eq!(find_hit_at(&modal, 400, 380).as_deref(), Some("pl:add_cur:0"));
    assert!(modal["remote_assets"].as_object().is_some_and(|m| !m.is_empty()));
    st.add_to_playlist_open = false;

    // Lyrics (S / M / L)
    st.screen = Screen::Lyrics;
    for sz in [
        crate::state::LyricSize::Small,
        crate::state::LyricSize::Medium,
        crate::state::LyricSize::Large,
    ] {
        st.lyric_size = sz;
        check(&format!("lyrics_{sz:?}"), &st);
    }

    // Library (all 5 tabs + drill-downs + whole-row taps + 96x96 artwork)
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
        let v = check(&format!("lib_{tab:?}"), &st);
        let blits = v["canvas"]["commands"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["op"] == "blit_asset")
            .count();
        assert!(blits >= 1, "lib_{tab:?}: expected thumbnail BlitAsset");
        if tab == LibraryTab::Playlists {
            assert_eq!(find_hit_at(&v, 360, 478).as_deref(), Some("pl:open:0"));
            assert_eq!(find_hit_at(&v, 1100, 478).as_deref(), Some("pl:play:0"));
        } else if tab == LibraryTab::Liked {
            assert_eq!(find_hit_at(&v, 360, 478).as_deref(), Some("liked:play:0"));
            assert_eq!(find_hit_at(&v, 1100, 478).as_deref(), Some("liked:unlike:0"));
        } else if tab == LibraryTab::Podcasts {
            assert_eq!(find_hit_at(&v, 1080, 478).as_deref(), Some("show:open:0"));
        }
    }
    st.top_show_artists = true;
    check("lib_top_artists", &st);
    st.drill_kind = DrillKind::Playlist;
    st.drill_title = "Late Night Reading".into();
    st.drill_tracks = crate::demo::demo_playlist_tracks("demo_pl_1");
    for tr in &mut st.drill_tracks {
        tr.image_url = "https://i.scdn.co/image/drill_tr".into();
    }
    check("lib_drill_playlist", &st);
    st.drill_kind = DrillKind::Show;
    st.drill_episodes = crate::demo::demo_episodes("demo_show_1");
    for ep in &mut st.drill_episodes {
        ep.image_url = "https://i.scdn.co/image/drill_ep".into();
    }
    check("lib_drill_show", &st);

    // Search (moods with recent searches + empty recent searches hidden + results for all 5 filters)
    st.screen = Screen::Search;
    st.show_moods = true;
    let v_moods_recent = check("search_moods_with_recent", &st);
    assert!(serde_json::to_string(&v_moods_recent).unwrap().contains("RECENT SEARCHES"));
    let saved_recent = std::mem::take(&mut st.recent_searches);
    let v_moods_empty = check("search_moods_no_recent", &st);
    assert!(!serde_json::to_string(&v_moods_empty).unwrap().contains("RECENT SEARCHES"));
    st.recent_searches = saved_recent;
    st.show_moods = false;
    st.search_query = "jazz".into();
    st.search_results.tracks = crate::demo::demo_tracks();
    for tr in &mut st.search_results.tracks {
        tr.image_url = "https://i.scdn.co/image/s_tr".into();
    }
    st.search_results.albums = crate::demo::demo_albums();
    for a in &mut st.search_results.albums {
        a.image_url = "https://i.scdn.co/image/s_alb".into();
    }
    st.search_results.artists = crate::demo::demo_top_artists();
    for a in &mut st.search_results.artists {
        a.image_url = "https://i.scdn.co/image/s_art".into();
    }
    st.search_results.playlists = crate::demo::demo_playlists();
    for p in &mut st.search_results.playlists {
        p.image_url = "https://i.scdn.co/image/s_pl".into();
    }
    st.search_results.shows = crate::demo::demo_shows();
    for s in &mut st.search_results.shows {
        s.image_url = "https://i.scdn.co/image/s_sh".into();
    }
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

    // Whole-row tappable Devices (left 640px transfers playback, right controls volume!)
    st.screen = Screen::Devices;
    let devs = check("devices", &st);
    assert_eq!(find_hit_at(&devs, 240, 440).as_deref(), Some("dev:transfer:0"));
    assert_eq!(find_hit_at(&devs, 780, 500).as_deref(), Some("dev:vdown:0"));
    assert_eq!(find_hit_at(&devs, 886, 500).as_deref(), Some("dev:vup:0"));
    if st.devices.len() > 1 && !st.devices[1].is_active && !st.devices[1].is_restricted {
        assert_eq!(find_hit_at(&devs, 240, 780).as_deref(), Some("dev:transfer:1"));
        assert_eq!(find_hit_at(&devs, 1070, 840).as_deref(), Some("dev:transfer:1"));
    }

    // Setup Signed-In (`full_canvas: true`!) & Demo-Account (`full_canvas: true`!)
    st.screen = Screen::Setup;
    st.demo_mode = false;
    let v_acct_live = check("setup_account_signed_in", &st);
    assert_eq!(v_acct_live["full_canvas"].as_bool(), Some(true));
    assert!(serde_json::to_string(&v_acct_live).unwrap().contains("Sign Out"));

    st.demo_mode = true;
    let v_acct_demo = serde_json::to_vec(&render_view(&st, &empty_cfg, 1_700_000_000_000)).unwrap();
    let acct_demo = audit_view_json("setup_account_demo", &v_acct_demo);
    assert_eq!(acct_demo["full_canvas"].as_bool(), Some(true));
    assert!(serde_json::to_string(&acct_demo).unwrap().contains("Previewing Sample Music"));

    // QR handoff stays native (`full_canvas: false`!)
    st.phone_qr_open = true;
    let v_phone_qr = check("setup_phone_qr", &st);
    assert_eq!(v_phone_qr["full_canvas"].as_bool(), Some(false));
    assert_eq!(v_phone_qr["qr_handoff"]["url"].as_str(), Some("calico://spotify-signin"));
    st.phone_qr_open = false;

    st.pkce = Some(PkceSession::generate("cid", DEFAULT_REDIRECT_URI, &mut || 999));
    st.qr_handoff_open = true;
    let v_qr = check("setup_qr_handoff", &st);
    assert_eq!(v_qr["full_canvas"].as_bool(), Some(false));
    assert!(v_qr["qr_handoff"]["url"].as_str().unwrap().starts_with("https://accounts.spotify.com/authorize?"));
}

#[test]
fn real_total_pages_and_swipe_page_change_on_every_screen() {
    setup_mock();
    let cfg = live_cfg();
    let mut st = AppState::new_demo(100_000);

    // Now Playing swipe skips next/prev track!
    let first_name = st.current_track.as_ref().unwrap().name.clone();
    assert_eq!(st.active_page_and_total(), (1, 3));
    st.handle_page_change(2, &cfg, 101_000);
    let next_name = st.current_track.as_ref().unwrap().name.clone();
    assert_ne!(first_name, next_name, "swipe left on Now Playing should skip to next track");
    st.handle_page_change(0, &cfg, 102_000);
    assert_eq!(st.current_track.as_ref().unwrap().name, first_name, "swipe right should return prev");

    // Library pagination + View total_pages > 1 + prefetch next page!
    st.playlists = (0..10)
        .map(|i| crate::state::PlaylistSummary {
            id: format!("pl_{i}"),
            uri: format!("spotify:playlist:pl_{i}"),
            name: format!("Playlist {i}"),
            owner: "Me".into(),
            track_count: i + 1,
            description: String::new(),
            image_url: format!("https://mosaic.scdn.co/300/p{i}"),
        })
        .collect();
    st.playlists_total = 10;
    st.screen = Screen::Library;
    st.library_tab = LibraryTab::Playlists;
    let v_lib0 = audit_view_json("lib_page0", &serde_json::to_vec(&render_view(&st, &cfg, 102_000)).unwrap());
    assert_eq!(v_lib0["page"].as_u64(), Some(0));
    assert_eq!(v_lib0["total_pages"].as_u64(), Some(3));
    let lib_ra = v_lib0["remote_assets"].as_object().unwrap();
    assert!(lib_ra.values().any(|u| u.as_str() == Some("https://mosaic.scdn.co/300/p4")));
    st.handle_page_change(2, &cfg, 103_000);
    assert_eq!(st.library_page, 2);
    let v_lib2 = audit_view_json("lib_page2", &serde_json::to_vec(&render_view(&st, &cfg, 103_000)).unwrap());
    assert_eq!(v_lib2["page"].as_u64(), Some(2));
    assert!(serde_json::to_string(&v_lib2).unwrap().contains("Playlist 9"));

    // Lyrics pagination
    st.screen = Screen::Lyrics;
    st.lyric_size = crate::state::LyricSize::Large;
    let (lp, ltp) = st.active_page_and_total();
    assert_eq!(lp, 0);
    assert!(ltp > 1, "expected multi-page lyrics in Large size");
    st.handle_page_change(1, &cfg, 104_000);
    assert_eq!(st.active_page_and_total(), (1, ltp));

    // Search moods (0,1) vs results > 1
    st.screen = Screen::Search;
    st.show_moods = true;
    assert_eq!(st.active_page_and_total(), (0, 1));
    st.show_moods = false;
    st.search_query = "a".into();
    st.search_filter = SearchFilter::Track;
    st.search_results.tracks = crate::demo::demo_tracks();
    let (_, stp) = st.active_page_and_total();
    assert!(stp > 1, "expected >1 search page");
    st.handle_page_change(1, &cfg, 105_000);
    assert_eq!(st.search_page, 1);

    // Queue pagination
    st.screen = Screen::Queue;
    st.queue_tab = QueueTab::UpNext;
    while st.queue_items.len() < 8 {
        st.queue_items.push(st.queue_items[0].clone());
    }
    assert!(st.active_page_and_total().1 > 1);
    st.handle_page_change(1, &cfg, 106_000);
    assert_eq!(st.queue_page, 1);

    // Devices pagination
    st.screen = Screen::Devices;
    while st.devices.len() < 5 {
        st.devices.push(st.devices[0].clone());
    }
    assert!(st.active_page_and_total().1 > 1);
    st.handle_page_change(1, &cfg, 107_000);
    assert_eq!(st.devices_page, 1);

    // Add-to-Playlist modal pagination
    st.screen = Screen::NowPlaying;
    st.add_to_playlist_open = true;
    assert_eq!(st.active_page_and_total(), (0, 2));
    st.handle_page_change(1, &cfg, 108_000);
    assert_eq!(st.add_to_playlist_page, 1);
}

#[test]
fn all_api_endpoints_pick_image_and_radio_fallback() {
    // pick_spotify_image prefers 240..=640 closest to 300, rejects http://
    let imgs = serde_json::json!([
        {"url": "https://i.scdn.co/image/640", "width": 640},
        {"url": "https://i.scdn.co/image/300", "width": 300},
        {"url": "https://i.scdn.co/image/64", "width": 64}
    ]);
    assert_eq!(pick_spotify_image(Some(&imgs)), "https://i.scdn.co/image/300");
    let bad = serde_json::json!([{"url": "http://insecure.example/img.jpg", "width": 300}]);
    assert_eq!(pick_spotify_image(Some(&bad)), "");
    assert_eq!(pick_spotify_image(None), "");

    setup_mock();
    let cfg = live_cfg();
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let s2 = seen.clone();
    mock_host::set_http_handler(move |req| {
        s2.borrow_mut().push(format!("{} {}", req.method, req.url));
        if req.url.contains("/v1/me/playlists") {
            return HttpResp { ok: true, status: 200, body: r#"{"items":[{"id":"p1","uri":"spotify:playlist:p1","name":"My List","owner":{"display_name":"Me"},"tracks":{"total":2},"images":[{"url":"https://mosaic.scdn.co/300/p1","width":300}]}]}"#.into(), ..Default::default() };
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
            return HttpResp { ok: true, status: 200, body: r#"{"currently_playing":null,"queue":[{"id":"qt1","uri":"spotify:track:qt1","name":"Next Up","duration_ms":180000,"artists":[{"id":"art_q","name":"B"}],"album":{"name":"A","images":[{"url":"https://i.scdn.co/image/q1","width":300}]}}]}"#.into(), ..Default::default() };
        }
        if req.url.contains("/v1/me/player/recently-played") {
            return HttpResp { ok: true, status: 200, body: r#"{"items":[{"played_at":"2026-12-19T14:30:00Z","track":{"id":"rt1","uri":"spotify:track:rt1","name":"Past","duration_ms":150000,"artists":[{"name":"C"}],"album":{"name":"D"}}}]}"#.into(), ..Default::default() };
        }
        if req.url.contains("/v1/search") {
            return HttpResp { ok: true, status: 200, body: r#"{"tracks":{"items":[{"id":"st1","uri":"spotify:track:st1","name":"Found Song","duration_ms":210000,"artists":[{"id":"art_f","name":"F"}],"album":{"name":"G"}}]}}"#.into(), ..Default::default() };
        }
        if req.url.contains("/v1/recommendations") {
            // Simulate Nov 2024 deprecation!
            return HttpResp { ok: false, status: 403, body: r#"{"error":{"status":403,"message":"deprecated"}}"#.into(), ..Default::default() };
        }
        if req.url.contains("/v1/artists/") && req.url.contains("/top-tracks") {
            return HttpResp { ok: true, status: 200, body: r#"{"tracks":[{"id":"top1","uri":"spotify:track:top1","name":"Top Pick","duration_ms":190000,"artists":[{"name":"Z"}],"album":{"name":"ZA","images":[{"url":"https://i.scdn.co/image/top1","width":300}]}}]}"#.into(), ..Default::default() };
        }
        if req.url.contains("/api/get") {
            return HttpResp { ok: true, status: 200, body: r#"{"syncedLyrics":"[00:00.00]Hello E-Ink\n[00:10.00]Spinning softly"}"#.into(), ..Default::default() };
        }
        if req.url.contains("/v1/me/albums") {
            return HttpResp { ok: true, status: 200, body: r#"{"items":[{"album":{"id":"a1","uri":"spotify:album:a1","name":"Disk","artists":[{"name":"Art"}],"release_date":"2020","total_tracks":8,"images":[{"url":"https://i.scdn.co/image/alb1","width":300}]}}]}"#.into(), ..Default::default() };
        }
        if req.url.contains("/v1/me/shows") {
            return HttpResp { ok: true, status: 200, body: r#"{"items":[{"show":{"id":"sh1","uri":"spotify:show:sh1","name":"Design Cast","publisher":"Pub","total_episodes":10,"images":[{"url":"https://i.scdn.co/image/sh1","width":300}]}}]}"#.into(), ..Default::default() };
        }
        if req.url.contains("/v1/me/top/tracks") {
            return HttpResp { ok: true, status: 200, body: r#"{"items":[{"id":"tt1","uri":"spotify:track:tt1","name":"Top One","duration_ms":200000,"artists":[{"id":"art_z","name":"Z"}],"album":{"name":"ZZ"}}]}"#.into(), ..Default::default() };
        }
        if req.url.ends_with("/v1/me") {
            return HttpResp { ok: true, status: 200, body: r#"{"id":"u1","display_name":"Tester","product":"premium","country":"US"}"#.into(), ..Default::default() };
        }
        HttpResp { ok: true, status: 204, ..Default::default() }
    });

    let _ = dispatch_event(PluginEvent::Init);
    let _ = dispatch_event(PluginEvent::Action { id: "nav:library".into() });
    let _ = dispatch_event(PluginEvent::SearchSubmit { query: "Focus".into() });
    let _ = dispatch_event(PluginEvent::Action { id: "lib:tab:albums".into() });
    let _ = dispatch_event(PluginEvent::Action { id: "lib:tab:podcasts".into() });
    let _ = dispatch_event(PluginEvent::Action { id: "lib:tab:top".into() });
    let radio_v = audit_view_json("radio_fallback", &dispatch_event(PluginEvent::Action { id: "top_tr:radio:0".into() }));
    assert!(serde_json::to_string(&radio_v).unwrap().contains("Top Pick"), "radio fallback should use artist top-tracks");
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
        "/v1/artists/art_z/top-tracks",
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
    crate::kv_set(KV_STATE_KEY, "{{NOT VALID JSON!!!");
    crate::kv_set(KV_LYRICS_KEY, "corrupted");
    crate::kv_set(KV_TOKEN_KEY, "bad");
    audit_view_json("recover_corrupt_kv", &dispatch_event(PluginEvent::Init));

    // Enter demo so search submits exercise full catalog fuzzing
    audit_view_json("enter_demo", &dispatch_event(PluginEvent::Action { id: "auth:enter_demo".into() }));

    for q in [
        "".to_string(),
        "a".repeat(2500),
        "日本語の音楽 🎧 <script>alert(1)</script>".to_string(),
    ] {
        audit_view_json("fuzz_search", &dispatch_event(PluginEvent::SearchSubmit { query: q }));
    }

    audit_view_json("oob_tap", &dispatch_event(PluginEvent::CanvasTap { x: 9999, y: 9999 }));
    audit_view_json("bogus_action", &dispatch_event(PluginEvent::Action { id: "bogus:999:zzz".into() }));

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

    mock_host::SECRETS.with(|m| m.borrow_mut().clear());
    let mut st = AppState::new_demo(50_000);
    st.screen = Screen::Setup;
    st.handle_action("auth:start_pkce", &cfg, 50_000);
    assert!(st.qr_handoff_open);
    let state_param = st.pkce.as_ref().unwrap().state.clone();

    st.handle_search_submit(
        &format!("{DEFAULT_REDIRECT_URI}?code=AUTH_CODE_777&state=WRONG_STATE"),
        &cfg,
        51_000,
    );
    assert!(st.last_error.contains("mismatch"));
    assert!(!got_token_exchange.get());

    st.handle_search_submit(
        &format!("{DEFAULT_REDIRECT_URI}?code=AUTH_CODE_777&state={state_param}"),
        &cfg,
        52_000,
    );
    assert!(got_token_exchange.get());
    assert!(!st.qr_handoff_open);
    assert!(!st.demo_mode);
    assert_eq!(st.profile.as_ref().unwrap().display_name, "PKCE Listener");

    let setup_json = serde_json::to_string(&render_view(&st, &cfg, 52_000)).unwrap();
    assert!(!setup_json.contains("PKCE_ACCESS_TOK"));
    assert!(!setup_json.contains("PKCE_REFRESH_TOK"));

    st.demo_mode = true;
    st.seed_demo_if_empty();
    st.is_playing = true;
    st.sleep_timer = SleepTimer::TrackEnd;
    st.sleep_track_id = "track_old".into();
    st.current_track.as_mut().unwrap().id = "track_new".into();
    assert!(st.check_sleep_timer(&cfg, 60_000));
    assert!(!st.is_playing);
    assert_eq!(st.sleep_timer, SleepTimer::Off);

    // Progress & volume tap bars have ZERO HitRegion blocking their centers!
    st.screen = Screen::NowPlaying;
    let np_bytes = serde_json::to_vec(&render_view(&st, &cfg, 60_000)).unwrap();
    let np_val = audit_view_json("tap_bar_clear", &np_bytes);
    let px = i64::from(PROGRESS_BAR_X + PROGRESS_BAR_W / 2);
    let py = i64::from(PROGRESS_BAR_Y + 3);
    let vx = i64::from(VOLUME_BAR_X + VOLUME_BAR_W / 2);
    let vy = i64::from(VOLUME_BAR_Y + 3);
    assert_eq!(find_hit_at(&np_val, px, py), None, "progress bar blocked by HitRegion");
    assert_eq!(find_hit_at(&np_val, vx, vy), None, "volume bar blocked by HitRegion");
}

#[test]
fn audit_round2_regressions_utf8_oauth_pagination_bounds_and_ux() {
    setup_mock();
    let cfg = live_cfg();

    assert_eq!(
        extract_oauth_code("passcode=12345678").unwrap(),
        ("passcode=12345678".into(), None)
    );
    assert_eq!(
        extract_oauth_code("myerror=not_an_oauth_err").unwrap(),
        ("myerror=not_an_oauth_err".into(), None)
    );
    assert!(extract_oauth_code("http://127.0.0.1:8888/callback?unicode=1").is_err());

    let trailing_offset = parse_lrc("[00:02.00]Start\n[00:10.00]Next\n[offset:1000]\n");
    assert_eq!(trailing_offset[0].time_ms, Some(3_000));
    assert_eq!(trailing_offset[1].time_ms, Some(11_000));

    let token_hits = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let th = token_hits.clone();
    mock_host::set_http_handler(move |req| {
        if req.url.ends_with("/api/token") {
            th.set(th.get() + 1);
            return HttpResp {
                ok: true,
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
        if req.url.contains("/v1/me/tracks?limit=20&offset=20") {
            let items: Vec<String> = (20..25)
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

    let mut st = AppState::new_demo(100_000);
    st.demo_mode = false;
    st.screen = Screen::Queue;
    st.queue_tab = QueueTab::Recent;
    st.handle_action("q:tab:recent", &cfg, 100_000);
    assert_eq!(st.recent_items.len(), 1);
    assert!(!st.recent_items[0].track.is_episode);

    st.screen = Screen::Library;
    st.library_tab = LibraryTab::Playlists;
    st.handle_action("lib:tab:playlists", &cfg, 100_000);
    assert_eq!(st.playlists[0].description, "Rock & Roll '26 link");
    st.handle_action("pl:open:0", &cfg, 100_000);

    st.handle_action("lib:tab:liked", &cfg, 100_000);
    assert_eq!(st.liked_total, 25);
    assert_eq!(st.liked_offset, 0);
    assert_eq!(st.liked_tracks.len(), 20);
    st.handle_action("lib:next", &cfg, 100_000);
    st.handle_action("lib:next", &cfg, 100_000);
    st.handle_action("lib:next", &cfg, 100_000);
    st.handle_action("lib:next", &cfg, 100_000);
    st.handle_action("lib:next", &cfg, 100_000);
    assert_eq!(st.liked_offset, 20);
    assert_eq!(st.liked_tracks[0].name, "Liked 20");
    let v_p5 = serde_json::to_string(&render_view(&st, &cfg, 100_000)).unwrap();
    assert!(v_p5.contains("Liked 20"));
    assert!(v_p5.contains("loaded 21"));

    st.is_playing = true;
    st.sleep_timer = SleepTimer::Min15;
    st.sleep_deadline_ms = 100_000;
    assert!(st.check_sleep_timer(&cfg, 100_001));
    assert!(st.is_playing, "failed live pause must not desync is_playing");
    assert!(st.last_error.contains("Sleep timer pause failed"));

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

    st.demo_mode = true;
    st.handle_search_submit("zzzznonexistentxyz999", &cfg, 100_000);
    assert!(st.search_results.tracks.is_empty());
    let v_empty = serde_json::to_string(&render_view(&st, &cfg, 100_000)).unwrap();
    assert!(v_empty.contains("No matching results found"));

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

    st.demo_mode = true;
    st.volume_percent = 15;
    st.handle_action("ctl:mute", &cfg, 100_000);
    assert_eq!(st.volume_percent, 0);
    st.handle_action("ctl:mute", &cfg, 100_000);
    assert_eq!(st.volume_percent, 15);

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

    st.playlists = (0..10)
        .map(|i| crate::state::PlaylistSummary {
            id: format!("p{i}"),
            uri: format!("spotify:playlist:p{i}"),
            name: format!("List {i}"),
            owner: "Me".into(),
            track_count: i,
            description: "x".repeat(400),
            image_url: String::new(),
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

    let _ = calico_alloc(300_000);
    calico_reset_scratch();
    SCRATCH.with(|c| assert!(c.borrow().capacity() <= 65_536));
}

#[test]
fn v030_signed_out_welcome_phone_qr_and_manifest_parity() {
    use std::cell::Cell;
    use std::rc::Rc;

    let cargo_txt = include_str!("../Cargo.toml");
    let plugin_txt = include_str!("../plugin.toml");
    assert!(cargo_txt.contains("version = \"0.4.0\""));
    assert!(plugin_txt.contains("version = \"0.4.0\""));
    assert!(plugin_txt.contains("i.scdn.co"));
    assert!(plugin_txt.contains("mosaic.scdn.co"));
    assert!(plugin_txt.contains("https://sampich.com/calico-spotify/callback/"));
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
        assert!(!req.url.contains("/v1/audio-features"));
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
                body: r#"{"is_playing":true,"progress_ms":12000,"shuffle_state":false,"repeat_state":"off","device":{"id":"d1","name":"Desk Speaker","type":"Speaker","is_active":true,"is_restricted":false,"volume_percent":60},"item":{"id":"t_live","uri":"spotify:track:t_live","name":"Live Track","duration_ms":180000,"artists":[{"id":"a_live","name":"Live Artist"}],"album":{"name":"Live LP","images":[{"url":"https://i.scdn.co/image/live_lp","width":300}]}}}"#.into(),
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
        } else {
            HttpResp { ok: false, status: 404, content_type: None, body: String::new(), error: None }
        }
    });

    // Fresh boot with no credentials lands on calm Signed-Out Welcome (`full_canvas: true`)!
    mock_host::CONFIG.with(|m| {
        let mut map = m.borrow_mut();
        map.insert("client_id".into(), "cid_abc".into());
        map.insert("redirect_uri".into(), DEFAULT_REDIRECT_URI.into());
        map.insert("api_base_url".into(), "http://127.0.0.1:9999".into());
    });
    let init_bytes = dispatch_event(PluginEvent::Init);
    let init_view = audit_view_json("v030_init_signed_out", &init_bytes);
    assert_eq!(init_view["full_canvas"].as_bool(), Some(true));
    assert_eq!(init_view["subtitle"].as_str(), Some("Welcome"));
    assert_eq!(init_view["canvas"]["anim_frames"].as_u64(), Some(0));
    assert_eq!(find_hit_at(&init_view, 632, 940).as_deref(), Some("auth:phone_qr"));
    assert_eq!(find_hit_at(&init_view, 632, 1066).as_deref(), Some("auth:enter_demo"));

    // User can opt into sample preview via `auth:enter_demo`
    let demo_view = audit_view_json("v030_enter_demo", &dispatch_event(PluginEvent::Action { id: "auth:enter_demo".into() }));
    assert_eq!(demo_view["subtitle"].as_str(), Some("Sample"));
    assert_eq!(demo_view["page"].as_u64(), Some(1));
    assert_eq!(demo_view["total_pages"].as_u64(), Some(3));

    // Phone QR handoff returns native sharp QR (`full_canvas: false`)
    let _ = dispatch_event(PluginEvent::Action { id: "nav:setup".into() });
    let qr_view = audit_view_json("v030_phone_qr", &dispatch_event(PluginEvent::Action { id: "auth:phone_qr".into() }));
    assert_eq!(qr_view["full_canvas"].as_bool(), Some(false));
    assert!(qr_view["search_bar"].is_null());
    assert_eq!(qr_view["qr_handoff"]["url"].as_str(), Some("calico://spotify-signin"));

    // Dismiss returns to account view
    let dismissed = audit_view_json("v030_phone_qr_dismissed", &dispatch_event(PluginEvent::Action { id: "auth:dismiss_qr".into() }));
    assert!(dismissed["qr_handoff"].is_null());
    assert_eq!(dismissed["full_canvas"].as_bool(), Some(true));

    // Re-open QR, simulate phone sign-in writing tokens + ConfigChanged -> auto-activates Now Playing!
    let _ = dispatch_event(PluginEvent::Action { id: "auth:phone_qr".into() });
    mock_host::SECRETS.with(|m| {
        let mut map = m.borrow_mut();
        map.insert("access_token".into(), "SUPER_SECRET_ACCESS_987".into());
        map.insert("refresh_token".into(), "SUPER_SECRET_REFRESH_654".into());
    });
    let live_view = audit_view_json("v030_after_phone_signin", &dispatch_event(PluginEvent::ConfigChanged));
    assert!(live_view["qr_handoff"].is_null());
    assert_eq!(live_view["full_canvas"].as_bool(), Some(true));
    assert!(me_hits.get() >= 1 && player_hits.get() >= 1);
    let live_raw = serde_json::to_string(&live_view).unwrap();
    assert!(live_raw.contains("Live Track"));
    assert!(live_raw.contains("https://i.scdn.co/image/live_lp"));

    // Account screen while signed in displays Ada Lovelace + Sign Out
    let acct_view = audit_view_json("v030_account_signed_in", &dispatch_event(PluginEvent::Action { id: "nav:setup".into() }));
    assert_eq!(acct_view["full_canvas"].as_bool(), Some(true));
    let acct_raw = serde_json::to_string(&acct_view).unwrap();
    assert!(acct_raw.contains("Connected as Ada Lovelace"));
    assert!(acct_raw.contains("Sign Out"));

    // Legacy PKCE redirect_uri change clears stale pkce session; clearing secrets returns to Signed-Out Welcome
    let _ = dispatch_event(PluginEvent::Action { id: "auth:start_pkce".into() });
    mock_host::CONFIG.with(|m| {
        m.borrow_mut().insert("redirect_uri".into(), "http://127.0.0.1:9990/callback".into());
    });
    let _ = audit_view_json("v030_redir_changed", &dispatch_event(PluginEvent::ConfigChanged));
    mock_host::SECRETS.with(|m| m.borrow_mut().clear());
    let cleared_view = audit_view_json("v030_signed_out", &dispatch_event(PluginEvent::ConfigChanged));
    let raw_cleared = serde_json::to_string(&cleared_view).unwrap();
    assert_eq!(cleared_view["subtitle"].as_str(), Some("Welcome"));
    assert!(raw_cleared.contains("Sign in with Phone (QR)"));
    assert!(!raw_cleared.contains("Ada Lovelace"));
}

#[test]
fn v040_live_poll_interval_track_change_and_quantized_progress() {
    use std::cell::RefCell;
    use std::rc::Rc;

    setup_mock();
    let cfg = live_cfg();
    let empty_cfg = ApiConfig {
        client_id: String::new(),
        client_secret: String::new(),
        redirect_uri: String::new(),
        access_token_secret: String::new(),
        refresh_token_secret: String::new(),
        api_base_url: String::new(),
        lyrics_base_url: String::new(),
        market: "US".into(),
    };

    // Signed-out and demo never poll
    let st_out = AppState::new_signed_out();
    let v_out = audit_view_json("v040_poll_signed_out", &serde_json::to_vec(&render_view(&st_out, &empty_cfg, 1_000)).unwrap());
    assert!(v_out.get("poll_interval_ms").is_none());

    let mut st_demo = AppState::new_demo(1_000);
    for scr in [Screen::NowPlaying, Screen::Lyrics, Screen::Queue, Screen::Devices, Screen::Library, Screen::Search, Screen::Setup] {
        st_demo.screen = scr;
        let v = audit_view_json(&format!("v040_demo_no_poll_{scr:?}"), &serde_json::to_vec(&render_view(&st_demo, &empty_cfg, 1_000)).unwrap());
        assert!(v.get("poll_interval_ms").is_none(), "demo {scr:?} must not request live polling");
    }

    // Demo __live_poll__ is a strict no-op (zero HTTP calls)
    mock_host::RECORDED_REQS.with(|r| r.borrow_mut().clear());
    st_demo.screen = Screen::NowPlaying;
    st_demo.handle_action(LIVE_POLL_ACTION, &empty_cfg, 2_000);
    assert_eq!(mock_host::RECORDED_REQS.with(|r| r.borrow().len()), 0);

    // Live polling intervals per screen & modal state
    let mut st = AppState::new_demo(100_000);
    st.demo_mode = false;
    for scr in [Screen::NowPlaying, Screen::Lyrics, Screen::Queue, Screen::Devices] {
        st.screen = scr;
        let v = audit_view_json(&format!("v040_live_poll_{scr:?}"), &serde_json::to_vec(&render_view(&st, &cfg, 100_000)).unwrap());
        assert_eq!(v["poll_interval_ms"].as_u64(), Some(u64::from(LIVE_POLL_INTERVAL_MS)), "{scr:?} should poll at 4s");
    }
    for scr in [Screen::Library, Screen::Search, Screen::Setup] {
        st.screen = scr;
        let v = audit_view_json(&format!("v040_live_no_poll_{scr:?}"), &serde_json::to_vec(&render_view(&st, &cfg, 100_000)).unwrap());
        assert!(v.get("poll_interval_ms").is_none(), "{scr:?} should not poll");
    }
    st.screen = Screen::NowPlaying;
    st.add_to_playlist_open = true;
    let v_modal = audit_view_json("v040_live_modal_no_poll", &serde_json::to_vec(&render_view(&st, &cfg, 100_000)).unwrap());
    assert!(v_modal.get("poll_interval_ms").is_none(), "modal open must pause live poll");
    st.add_to_playlist_open = false;

    // Live __live_poll__: identical 15s bucket -> byte-identical ScreenView JSON; track change -> updates & clears stale toast!
    let mock_player = Rc::new(RefCell::new((
        "trk_a",
        "First Song",
        "Artist One",
        "Album One",
        60_000u64,
        "https://i.scdn.co/image/song_a",
    )));
    let mp = mock_player.clone();
    mock_host::set_http_handler(move |req| {
        if req.url.ends_with("/v1/me") {
            return HttpResp {
                ok: true,
                status: 200,
                body: r#"{"id":"u_poll","display_name":"Poller","product":"premium","country":"US"}"#.into(),
                ..Default::default()
            };
        }
        if req.url.contains("/v1/me/player/queue") {
            return HttpResp {
                ok: true,
                status: 200,
                body: r#"{"currently_playing":null,"queue":[{"id":"q_next","uri":"spotify:track:q_next","name":"Next Track","duration_ms":190000,"artists":[{"name":"Next Artist"}],"album":{"name":"Next LP"}}]}"#.into(),
                ..Default::default()
            };
        }
        if req.url.contains("/v1/me/player") {
            let (id, name, artist, album, prog, img) = *mp.borrow();
            return HttpResp {
                ok: true,
                status: 200,
                body: format!(
                    r#"{{"is_playing":true,"progress_ms":{prog},"shuffle_state":false,"repeat_state":"off","device":{{"id":"d1","name":"Desk","type":"Speaker","is_active":true,"volume_percent":65}},"item":{{"id":"{id}","uri":"spotify:track:{id}","name":"{name}","duration_ms":240000,"artists":[{{"name":"{artist}"}}],"album":{{"name":"{album}","images":[{{"url":"{img}","width":300}}]}}}}}}"#
                ),
                ..Default::default()
            };
        }
        if req.url.contains("/v1/me/tracks/contains") {
            return HttpResp { ok: true, status: 200, body: "[false]".into(), ..Default::default() };
        }
        HttpResp { ok: true, status: 204, ..Default::default() }
    });

    mock_host::NOW_MS.with(|t| *t.borrow_mut() = 200_000);
    let _ = audit_view_json("v040_poll_init", &dispatch_event(PluginEvent::Init));
    let _ = audit_view_json("v040_poll_clear_nav", &dispatch_event(PluginEvent::Action { id: "nav:now_playing".into() }));

    // Poll at 60s
    let view_a1 = dispatch_event(PluginEvent::Action { id: LIVE_POLL_ACTION.into() });
    let j_a1 = audit_view_json("v040_poll_a1", &view_a1);
    assert!(serde_json::to_string(&j_a1).unwrap().contains("01:00"));

    // Poll 4s later (64s — same 15s bucket [60s..75s)): MUST be byte-identical!
    mock_player.borrow_mut().4 = 64_000;
    mock_host::NOW_MS.with(|t| *t.borrow_mut() = 204_000);
    let view_a2 = dispatch_event(PluginEvent::Action { id: LIVE_POLL_ACTION.into() });
    assert_eq!(view_a1, view_a2, "same 15s progress bucket must produce byte-identical ScreenView JSON");

    // Manual seek (scrubber tap) bypasses 15s quantization immediately for 5s!
    mock_host::NOW_MS.with(|t| *t.borrow_mut() = 205_000);
    let view_seek = audit_view_json(
        "v040_manual_seek",
        &dispatch_event(PluginEvent::CanvasTap {
            x: PROGRESS_BAR_X + PROGRESS_BAR_W / 2,
            y: PROGRESS_BAR_Y + 5,
        }),
    );
    assert!(serde_json::to_string(&view_seek).unwrap().contains("02:00"));

    // Switch song externally on phone + stale error toast -> __live_poll__ updates track & clears toast!
    let _ = dispatch_event(PluginEvent::Action { id: "sync_now".into() });
    *mock_player.borrow_mut() = (
        "trk_b",
        "Second Song",
        "Artist Two",
        "Album Two",
        18_000,
        "https://i.scdn.co/image/song_b",
    );
    mock_host::NOW_MS.with(|t| *t.borrow_mut() = 212_000);
    let view_b = audit_view_json("v040_poll_track_change", &dispatch_event(PluginEvent::Action { id: LIVE_POLL_ACTION.into() }));
    let raw_b = serde_json::to_string(&view_b).unwrap();
    assert!(raw_b.contains("Second Song"), "track change must update Now Playing");
    assert!(raw_b.contains("Artist Two"));
    assert!(raw_b.contains("https://i.scdn.co/image/song_b"));
    assert!(!raw_b.contains("Synced with Spotify."), "track change must clear stale toast");
    assert!(!raw_b.contains("First Song"));
}
