//! Comprehensive unit, wire-protocol, layout-invariant, and ABI tests for `calico.hinge`.
//!
//! Zero fake cast or demo fixtures exist inside the plugin; these tests supply
//! mock wire responses strictly inside `#[cfg(test)]` to verify real
//! `prod-api.hingeaws.net` + SendBird protocol fidelity and 1264x1680 E-Ink invariants.

use crate::api::{
    iso_no_millis, optimize_hinge_photo_url, random_uuid, unoptimize_hinge_photo_url, ApiConfig,
    HttpReq, HttpResp, HINGE_IMG_TRANSFORM,
};
use crate::canvas::render_view;
use crate::model::{
    AuthFlowState, BoundingBox, ChatMessage, Coordinate, IncomingLike, LikeDraft, LikeLimit,
    LikeTargetKind, MatchChannel, PhotoAsset, ProfileEditField, ProfileSubTab, PromptAnswer,
    PublicProfile, Screen, SessionCredentials, UserProfile, VideoOrVoicePrompt,
};
use crate::state::{AppState, KV_PROMPTS_KEY, KV_SESSION_KEY, KV_STATE_KEY};
use crate::{
    calico_alloc, calico_handle_event, calico_reset_scratch, dispatch_event, mock_host,
    reset_cached_state, PluginEvent, LAST_OUT, SCRATCH,
};
use serde_json::{json, Value};
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

const CANVAS_W: i64 = 1264;
const CANVAS_H: i64 = 1680;

const TEST_HINGE_SECRET: &str = "SECRET_HINGE_TOKEN_XYZ_987654";
const TEST_SENDBIRD_SECRET: &str = "SECRET_SENDBIRD_TOKEN_ABC_123456";
const TEST_SELF_ID: &str = "900001";

const BANNED_SUBSTRINGS: &[&str] = &[
    "wasm",
    "json",
    "http",
    "401",
    "403",
    "412",
    "bearer",
    "endpoint",
    "payload",
    "sendbird",
    "prod-api",
    "hingeaws",
    "hcmrunid",
    "kv_",
];

const BANNED_TOKENS: &[&str] = &["kv", "rest", "api", "oauth", "pkce", "jwt"];

fn setup_mock() {
    mock_host::reset_all();
    reset_cached_state();
    calico_reset_scratch();
}

fn assert_no_jargon(label: &str, text: &str) {
    let lower = text.to_ascii_lowercase();
    for term in BANNED_SUBSTRINGS {
        assert!(
            !lower.contains(term),
            "{label}: banned developer jargon substring '{term}' in user-facing text: {text:?}"
        );
    }
    for token in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        if BANNED_TOKENS.contains(&token) {
            assert!(
                false,
                "{label}: banned developer jargon token '{token}' in user-facing text: {text:?}"
            );
        }
    }
}

fn read_png_dimensions(asset_name: &str) -> (i64, i64) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join(asset_name);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| {
        panic!(
            "bundled asset '{}' missing at {}: {e}",
            asset_name,
            path.display()
        )
    });
    assert!(
        bytes.len() >= 24 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n",
        "asset '{}' is not a valid PNG",
        asset_name
    );
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]) as i64;
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]) as i64;
    (w, h)
}

fn audit_view_json(label: &str, json_bytes: &[u8]) -> Value {
    assert!(
        json_bytes.len() <= 1024 * 1024,
        "{label}: view JSON {} exceeds 1 MiB",
        json_bytes.len()
    );
    let val: Value = serde_json::from_slice(json_bytes).expect("valid PluginScreenView JSON");

    // 1. Zero secret leakage anywhere in rendered JSON
    let raw = std::str::from_utf8(json_bytes).expect("valid UTF-8");
    for secret in [TEST_HINGE_SECRET, TEST_SENDBIRD_SECRET] {
        assert!(
            !raw.contains(secret),
            "{label}: secret '{secret}' leaked into rendered view!"
        );
    }

    // 2. Zero developer jargon across all top-level user-facing text fields
    for field in ["title", "subtitle", "status_banner"] {
        if let Some(s) = val.get(field).and_then(Value::as_str) {
            assert_no_jargon(label, s);
        }
    }
    if let Some(sb) = val.get("search_bar").filter(|v| v.is_object()) {
        if let Some(p) = sb.get("placeholder").and_then(Value::as_str) {
            assert_no_jargon(label, p);
        }
    }
    if let Some(qr) = val.get("qr_handoff").filter(|v| v.is_object()) {
        for field in ["title", "caption"] {
            if let Some(s) = qr.get(field).and_then(Value::as_str) {
                assert_no_jargon(label, s);
            }
        }
    }
    if let Some(items) = val.get("items").and_then(Value::as_array) {
        for it in items {
            for field in [
                "title",
                "subtitle",
                "badge",
                "primary_label",
                "secondary_label",
            ] {
                if let Some(s) = it.get(field).and_then(Value::as_str) {
                    assert_no_jargon(label, s);
                }
            }
        }
    }
    if let Some(actions) = val.get("actions").and_then(Value::as_array) {
        for act in actions {
            if let Some(s) = act.get("label").and_then(Value::as_str) {
                assert_no_jargon(label, s);
            }
        }
    }

    let remote_assets = val.get("remote_assets").and_then(Value::as_object);

    // 3. Strict canvas, geometry, asset, and HitRegion invariants
    if let Some(canvas) = val.get("canvas").filter(|c| c.is_object()) {
        assert_eq!(
            canvas["width"].as_i64(),
            Some(CANVAS_W),
            "{label}: canvas width must be {CANVAS_W}"
        );
        assert_eq!(
            canvas["height"].as_i64(),
            Some(CANVAS_H),
            "{label}: canvas height must be {CANVAS_H}"
        );
        assert_eq!(
            canvas["anim_frames"].as_i64().unwrap_or(0),
            0,
            "{label}: calm E-Ink requires anim_frames == 0 everywhere"
        );
        let cmds = canvas["commands"].as_array().expect("commands array");
        assert!(
            cmds.len() <= 2048,
            "{label}: {} commands exceeds MAX_CANVAS_COMMANDS (2048)",
            cmds.len()
        );

        let mut hits: Vec<(String, i64, i64, i64, i64)> = Vec::new();

        for (ci, cmd) in cmds.iter().enumerate() {
            let op = cmd["op"].as_str().unwrap_or("");
            match op {
                "fill_rect" | "stroke_rect" | "dither_rect" | "text" | "text_wrap" => {
                    let x = cmd["x"].as_i64().unwrap();
                    let y = cmd["y"].as_i64().unwrap();
                    let w = cmd["w"].as_i64().unwrap();
                    let h = cmd["h"].as_i64().unwrap();
                    assert!(
                        x >= 0
                            && y >= 0
                            && w >= 0
                            && h >= 0
                            && x + w <= CANVAS_W
                            && y + h <= CANVAS_H,
                        "{label}: cmd #{ci} ({op}) out of bounds: x={x} y={y} w={w} h={h}"
                    );
                    if let Some(t) = cmd.get("text").and_then(Value::as_str) {
                        assert_no_jargon(label, t);
                    }
                }
                "line" => {
                    let x0 = cmd["x0"].as_i64().unwrap();
                    let y0 = cmd["y0"].as_i64().unwrap();
                    let x1 = cmd["x1"].as_i64().unwrap();
                    let y1 = cmd["y1"].as_i64().unwrap();
                    assert!(
                        (0..=CANVAS_W).contains(&x0)
                            && (0..=CANVAS_W).contains(&x1)
                            && (0..=CANVAS_H).contains(&y0)
                            && (0..=CANVAS_H).contains(&y1),
                        "{label}: line #{ci} out of bounds: ({x0},{y0})->({x1},{y1})"
                    );
                }
                "circle" => {
                    let cx = cmd["cx"].as_i64().unwrap();
                    let cy = cmd["cy"].as_i64().unwrap();
                    let r = cmd["r"].as_i64().unwrap();
                    assert!(
                        r >= 0
                            && cx - r >= 0
                            && cy - r >= 0
                            && cx + r <= CANVAS_W
                            && cy + r <= CANVAS_H,
                        "{label}: circle #{ci} out of bounds: center=({cx},{cy}) r={r}"
                    );
                }
                "polygon" => {
                    let pts = cmd["points"].as_array().expect("polygon points");
                    assert!(pts.len() >= 3, "{label}: polygon #{ci} needs >= 3 points");
                    for pt in pts {
                        let px = pt[0].as_i64().unwrap();
                        let py = pt[1].as_i64().unwrap();
                        assert!(
                            (0..=CANVAS_W).contains(&px) && (0..=CANVAS_H).contains(&py),
                            "{label}: polygon #{ci} point out of bounds: ({px},{py})"
                        );
                    }
                }
                "blit_asset" => {
                    let asset = cmd["asset"].as_str().unwrap();
                    let sx = cmd.get("src_x").and_then(Value::as_i64).unwrap_or(0);
                    let sy = cmd.get("src_y").and_then(Value::as_i64).unwrap_or(0);
                    let sw = cmd.get("src_w").and_then(Value::as_i64).unwrap_or(0);
                    let sh = cmd.get("src_h").and_then(Value::as_i64).unwrap_or(0);
                    let dx = cmd["dst_x"].as_i64().unwrap();
                    let dy = cmd["dst_y"].as_i64().unwrap();
                    let dw = cmd.get("dst_w").and_then(Value::as_i64).unwrap_or(0);
                    let dh = cmd.get("dst_h").and_then(Value::as_i64).unwrap_or(0);
                    assert!(
                        dx >= 0
                            && dy >= 0
                            && dw >= 0
                            && dh >= 0
                            && dx + dw <= CANVAS_W
                            && dy + dh <= CANVAS_H,
                        "{label}: blit #{ci} ({asset}) out of bounds: {dx},{dy} {dw}x{dh}"
                    );
                    if asset.starts_with("remote:") {
                        let map = remote_assets.unwrap_or_else(|| {
                            panic!(
                                "{label}: blit #{ci} references '{asset}' but view has no remote_assets map"
                            )
                        });
                        let url = map
                            .get(asset)
                            .and_then(Value::as_str)
                            .unwrap_or_else(|| {
                                panic!(
                                    "{label}: blit #{ci} references '{asset}' missing from remote_assets"
                                )
                            });
                        assert!(
                            url.starts_with("https://") || url.starts_with("http://"),
                            "{label}: remote asset '{asset}' has invalid URL '{url}'"
                        );
                    } else {
                        let (pw, ph) = read_png_dimensions(asset);
                        let eff_sw = if sw == 0 { pw } else { sw };
                        let eff_sh = if sh == 0 { ph } else { sh };
                        assert!(
                            sx >= 0 && sy >= 0 && sx + eff_sw <= pw && sy + eff_sh <= ph,
                            "{label}: blit #{ci} ({asset}) src rect ({sx},{sy} {eff_sw}x{eff_sh}) exceeds asset {pw}x{ph}"
                        );
                        if dw > 0 && dh > 0 {
                            assert!(
                                dx + dw <= CANVAS_W && dy + dh <= CANVAS_H,
                                "{label}: blit #{ci} ({asset}) dst exceeds canvas"
                            );
                        }
                    }
                }
                "hit_region" => {
                    let id = cmd["id"].as_str().unwrap().to_string();
                    let x = cmd["x"].as_i64().unwrap();
                    let y = cmd["y"].as_i64().unwrap();
                    let w = cmd["w"].as_i64().unwrap();
                    let h = cmd["h"].as_i64().unwrap();
                    assert!(
                        x >= 0
                            && y >= 0
                            && w >= 0
                            && h >= 0
                            && x + w <= CANVAS_W
                            && y + h <= CANVAS_H,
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

        // Required host chrome HitRegions on full_canvas screens
        if val["full_canvas"].as_bool() == Some(true) {
            assert!(
                hits.iter().any(|h| h.0 == "__close_plugin__"),
                "{label}: missing __close_plugin__ HitRegion"
            );
            assert!(
                hits.iter().any(|h| h.0 == "__quick_settings__"),
                "{label}: missing __quick_settings__ HitRegion"
            );
        }
    }

    val
}

fn ok_json(val: Value) -> HttpResp {
    HttpResp {
        ok: true,
        status: 200,
        content_type: Some("application/json".into()),
        body: val.to_string(),
        error: None,
    }
}

/// Full real-protocol mock server matching `/tmp/hinge_client.ts` wire schemas.
fn install_full_hinge_mock(require_email_2fa: bool, fail_hinge_send_404: bool) {
    let sent_counter = Rc::new(Cell::new(100u64));
    let sc = sent_counter.clone();

    mock_host::set_http_handler(move |req: &HttpReq| {
        let url = req.url.as_str();
        let method = req.method.as_str();

        // Enforce required Hinge mobile headers on Hinge endpoints
        if url.contains("hingeaws.net") || url.contains("mock-hinge.local") {
            assert_eq!(
                req.headers.get("x-device-platform").map(String::as_str),
                Some("iOS"),
                "missing x-device-platform on {method} {url}"
            );
            assert!(
                req.headers.contains_key("x-app-version")
                    && req.headers.contains_key("x-build-number")
                    && req.headers.contains_key("x-os-version")
                    && req.headers.contains_key("x-device-id")
                    && req.headers.contains_key("x-install-id")
                    && req.headers.contains_key("x-session-id")
                    && req.headers.contains_key("user-agent"),
                "missing required Hinge headers on {method} {url}: {:?}",
                req.headers.keys().collect::<Vec<_>>()
            );
        }

        // Enforce required SendBird headers on SendBird endpoints
        if url.contains("sendbird.com") || url.contains("mock-sendbird.local") {
            assert!(
                req.headers.contains_key("sb-user-id")
                    && req.headers.contains_key("sb-access-token")
                    && req.headers.contains_key("sendbird")
                    && req.headers.contains_key("sb-user-agent")
                    && req.headers.contains_key("sb-sdk-user-agent")
                    && req.headers.contains_key("request-sent-timestamp"),
                "missing required SendBird headers on {method} {url}: {:?}",
                req.headers.keys().collect::<Vec<_>>()
            );
        }

        // 1. Auth endpoints
        if method == "POST" && url.ends_with("/identity/install") {
            return ok_json(json!({"installed": true}));
        }
        if method == "POST" && url.ends_with("/auth/sms/v2/initiate") {
            return ok_json(json!({"sent": true}));
        }
        if method == "POST" && url.ends_with("/auth/sms/v2") {
            if require_email_2fa {
                return HttpResp {
                    ok: false,
                    status: 412,
                    content_type: Some("application/json".into()),
                    body: json!({
                        "caseId": "case-email-2fa-77",
                        "email": "m***@example.com"
                    })
                    .to_string(),
                    error: None,
                };
            }
            return ok_json(json!({
                "hingeAuthToken": {
                    "identityId": TEST_SELF_ID,
                    "token": TEST_HINGE_SECRET,
                    "expires": "2099-01-01T00:00:00Z"
                },
                "sendbirdAuthToken": {
                    "token": TEST_SENDBIRD_SECRET,
                    "expires": "2099-01-01T00:00:00Z"
                }
            }));
        }
        if method == "POST" && url.ends_with("/auth/device/validate") {
            return ok_json(json!({
                "identityId": TEST_SELF_ID,
                "token": TEST_HINGE_SECRET,
                "expires": "2099-01-01T00:00:00Z"
            }));
        }
        if method == "POST" && url.ends_with("/message/authenticate") {
            return ok_json(json!({
                "token": TEST_SENDBIRD_SECRET,
                "expires": "2099-01-01T00:00:00Z"
            }));
        }

        // 2. Prompts & Like Limit
        if method == "POST" && url.ends_with("/prompts") {
            return ok_json(json!({
                "prompts": [
                    { "id": "p_1", "prompt": "A life goal of mine", "placeholder": "", "categories": [], "isSelectable": true, "isNew": false },
                    { "id": "p_2", "prompt": "My simple pleasures", "placeholder": "", "categories": [], "isSelectable": true, "isNew": false },
                    { "id": "p_3", "prompt": "I'm weirdly attracted to", "placeholder": "", "categories": [], "isSelectable": true, "isNew": false }
                ],
                "categories": []
            }));
        }
        if method == "GET" && url.ends_with("/likelimit") {
            return ok_json(json!({ "likes": 8, "superlikes": 2 }));
        }

        // 3. Discover Recommendations & Repeat
        if method == "POST" && url.ends_with("/rec/v2") {
            return ok_json(json!({
                "feeds": [
                    {
                        "id": 1,
                        "origin": "compatibles",
                        "subjects": [
                            { "subjectId": "100001", "ratingToken": "rt-100001", "origin": "compatibles" },
                            { "subjectId": "100002", "ratingToken": "rt-100002", "origin": "compatibles" }
                        ]
                    }
                ]
            }));
        }
        if method == "GET" && url.ends_with("/user/repeat") {
            return ok_json(json!({ "repeated": true }));
        }

        // 4. Standouts
        if method == "GET" && url.ends_with("/standouts/v3") {
            return ok_json(json!({
                "standouts": [
                    { "subjectId": "200001", "ratingToken": "rt-st-200001", "origin": "standouts", "reason": "Popular prompt" },
                    { "subjectId": "200002", "ratingToken": "rt-st-200002", "origin": "standouts", "reason": "Great photos" }
                ]
            }));
        }

        // 5. Public Profiles & Content Hydration
        if method == "GET" && url.contains("/user/v3/public?ids=") {
            return ok_json(json!([
                {
                    "userId": "100001",
                    "profile": {
                        "firstName": "Avery",
                        "age": 29,
                        "height": 170,
                        "location": { "name": "Brooklyn" },
                        "hometown": { "value": "Portland", "visible": true },
                        "jobTitle": { "value": "Bookbinder", "visible": true },
                        "schools": { "value": ["RISD"], "visible": true },
                        "datingIntention": { "value": "long_term_relationship", "visible": true },
                        "drinking": { "value": "sometimes", "visible": true },
                        "selfieVerified": true
                    }
                },
                {
                    "userId": "100002",
                    "profile": {
                        "firstName": "Jordan",
                        "age": 31,
                        "height": 180,
                        "location": { "name": "Fort Greene" },
                        "jobTitle": { "value": "Architect", "visible": true },
                        "datingIntention": { "value": "life_partner", "visible": true }
                    }
                },
                {
                    "userId": "200001",
                    "profile": {
                        "firstName": "Quinn",
                        "age": 28,
                        "height": 168,
                        "location": { "name": "SoHo" },
                        "jobTitle": { "value": "Curator", "visible": true },
                        "selfieVerified": true
                    }
                },
                {
                    "userId": "200002",
                    "profile": {
                        "firstName": "Rowan",
                        "age": 30,
                        "height": 177,
                        "location": { "name": "Greenpoint" },
                        "jobTitle": { "value": "Composer", "visible": true }
                    }
                },
                {
                    "userId": "300001",
                    "profile": {
                        "firstName": "Sage",
                        "age": 27,
                        "height": 166,
                        "location": { "name": "Park Slope" },
                        "jobTitle": { "value": "Illustrator", "visible": true },
                        "selfieVerified": true
                    }
                },
                {
                    "userId": "400001",
                    "profile": {
                        "firstName": "Morgan",
                        "age": 30,
                        "height": 175,
                        "location": { "name": "West Village" },
                        "jobTitle": { "value": "Editor", "visible": true }
                    }
                }
            ]));
        }
        if method == "GET" && url.contains("/content/v2/public?ids=") {
            return ok_json(json!([
                {
                    "userId": "100001",
                    "content": {
                        "photos": [
                            {
                                "url": "https://cdn.hingenexus.com/test/100001_0.jpg",
                                "contentId": "ph_100001_0",
                                "cdnId": "cdn_100001_0",
                                "caption": "Sunday morning coffee walk",
                                "promptId": "p_2",
                                "selfieVerified": true,
                                "boundingBox": {
                                    "topLeft": { "x": 0.1, "y": 0.1 },
                                    "bottomRight": { "x": 0.9, "y": 0.9 }
                                }
                            },
                            {
                                "url": "https://cdn.hingenexus.com/test/100001_1.jpg",
                                "contentId": "ph_100001_1",
                                "cdnId": "cdn_100001_1",
                                "caption": "Bookshop afternoon"
                            }
                        ],
                        "answers": [
                            { "contentId": "ans_100001_0", "promptId": "p_1", "answer": "Finish binding a short story anthology by hand." },
                            { "contentId": "ans_100001_1", "promptId": "p_2", "answer": "Warm bread, quiet train rides, and crisp paper." }
                        ],
                        "promptPolls": [
                            { "id": "poll_1", "question": "Pick our first outing", "options": ["Used bookstore", "Botanical garden", "Espresso walk"] }
                        ]
                    }
                },
                {
                    "userId": "100002",
                    "content": {
                        "photos": [
                            { "url": "https://cdn.hingenexus.com/test/100002_0.jpg", "contentId": "ph_100002_0", "caption": "Studio sunlight" }
                        ],
                        "answers": [
                            { "contentId": "ans_100002_0", "promptId": "p_2", "answer": "Sketching bridges at golden hour." }
                        ]
                    }
                },
                {
                    "userId": "200001",
                    "content": {
                        "photos": [
                            { "url": "https://cdn.hingenexus.com/test/200001_0.jpg", "contentId": "ph_200001_0", "caption": "Gallery opening" }
                        ],
                        "answers": [
                            { "contentId": "ans_200001_0", "promptId": "p_1", "answer": "Curate a show on typographic maps." }
                        ]
                    }
                },
                {
                    "userId": "200002",
                    "content": {
                        "photos": [
                            { "url": "https://cdn.hingenexus.com/test/200002_0.jpg", "contentId": "ph_200002_0" }
                        ],
                        "answers": [
                            { "contentId": "ans_200002_0", "promptId": "p_3", "answer": "People who annotate margins in pencil." }
                        ]
                    }
                },
                {
                    "userId": "300001",
                    "content": {
                        "photos": [
                            { "url": "https://cdn.hingenexus.com/test/300001_0.jpg", "contentId": "ph_300001_0", "caption": "Park bench sketches" }
                        ],
                        "answers": [
                            { "contentId": "ans_300001_0", "promptId": "p_2", "answer": "Rainy afternoons with tea." }
                        ]
                    }
                },
                {
                    "userId": "400001",
                    "content": {
                        "photos": [
                            { "url": "https://cdn.hingenexus.com/test/400001_0.jpg", "contentId": "ph_400001_0" }
                        ],
                        "answers": []
                    }
                }
            ]));
        }

        // 6. Rating / Flag / Respond
        if method == "POST" && url.ends_with("/flag/textreview") {
            return ok_json(json!({ "hcmRunId": "hcm-run-42" }));
        }
        if method == "POST" && url.ends_with("/rate/v2/initiate") {
            return ok_json(json!({ "matched": false }));
        }
        if method == "GET" && url.ends_with("/like/v2") {
            return ok_json(json!({
                "likes": [
                    {
                        "subjectId": "300001",
                        "rating": {
                            "ratingId": "in-like-1",
                            "ratingToken": "rt-in-300001",
                            "origin": "likes",
                            "initiatedWith": "superlike",
                            "created": "2026-12-19T12:00:00Z",
                            "content": {
                                "comment": "Love that bookshop recommendation!",
                                "prompt": {
                                    "promptId": "p_2",
                                    "answer": "Quiet mornings with coffee and essays"
                                }
                            }
                        }
                    }
                ]
            }));
        }
        if method == "POST" && url.ends_with("/rate/v2/respond") {
            return ok_json(json!({ "matched": true }));
        }

        // 7. Matches & SendBird Chat
        if method == "GET" && url.ends_with("/connection/v2") {
            return ok_json(json!({
                "connections": [
                    { "initiatorId": "400001", "subjectId": "400001", "created": "2026-12-19T10:00:00Z" },
                    { "initiatorId": TEST_SELF_ID, "subjectId": "300001", "created": "2026-12-19T11:00:00Z" }
                ]
            }));
        }
        if method == "GET" && url.contains("/my_group_channels") {
            return ok_json(json!({
                "channels": [
                    {
                        "channel_url": "sendbird_group_channel_400001",
                        "members": [
                            { "user_id": TEST_SELF_ID, "nickname": "Me" },
                            { "user_id": "400001", "nickname": "Morgan", "profile_url": "https://cdn.hingenexus.com/test/400001_0.jpg" }
                        ],
                        "unread_message_count": 1,
                        "last_message": {
                            "message_id": 501,
                            "message": "Have you visited the bookshop on Montague St?",
                            "created_at": 1735000005000i64,
                            "user": { "user_id": "400001", "nickname": "Morgan" }
                        }
                    },
                    {
                        "channel_url": "sendbird_group_channel_300001",
                        "members": [
                            { "user_id": TEST_SELF_ID, "nickname": "Me" },
                            { "user_id": "300001", "nickname": "Sage", "profile_url": "https://cdn.hingenexus.com/test/300001_0.jpg" }
                        ],
                        "unread_message_count": 0,
                        "last_message": {
                            "message_id": 502,
                            "message": "Looking forward to Saturday!",
                            "created_at": 1735000004000i64,
                            "user": { "user_id": TEST_SELF_ID, "nickname": "Me" }
                        }
                    }
                ]
            }));
        }
        if method == "GET" && url.contains("/group_channels/") && url.contains("/messages") {
            return ok_json(json!({
                "messages": [
                    {
                        "message_id": 501,
                        "message": "Have you visited the bookshop on Montague St?",
                        "created_at": 1735000005000i64,
                        "user": { "user_id": "400001", "nickname": "Morgan" }
                    },
                    {
                        "message_id": 500,
                        "message": "Hey Morgan! Great prompt about paperbacks.",
                        "created_at": 1735000001000i64,
                        "user": { "user_id": TEST_SELF_ID, "nickname": "Me" }
                    }
                ]
            }));
        }
        if method == "POST" && url.ends_with("/message/send") {
            if fail_hinge_send_404 {
                return HttpResp {
                    ok: false,
                    status: 404,
                    content_type: Some("application/json".into()),
                    body: r#"{"error":"not found"}"#.into(),
                    error: None,
                };
            }
            let n = sc.get() + 1;
            sc.set(n);
            return ok_json(json!({ "messageId": format!("hinge-msg-{n}") }));
        }
        if method == "POST" && url.contains("/group_channels/") && url.ends_with("/messages") {
            let n = sc.get() + 1;
            sc.set(n);
            return ok_json(json!({ "message_id": n, "created_at": 1735000099000i64 }));
        }

        // 8. Self Profile, Preferences & Settings
        if method == "GET" && url.ends_with("/user/v3") {
            return ok_json(json!({
                "userId": TEST_SELF_ID,
                "profile": {
                    "firstName": "Taylor",
                    "age": 29,
                    "height": 176,
                    "location": { "name": "Brooklyn Heights" },
                    "hometown": { "value": "Seattle", "visible": true },
                    "jobTitle": { "value": "Designer", "visible": true },
                    "schools": { "value": ["UW"], "visible": true },
                    "datingIntention": { "value": "Long-term relationship", "visible": true }
                }
            }));
        }
        if method == "GET" && url.ends_with("/content/v2") {
            return ok_json(json!({
                "content": {
                    "photos": [
                        { "url": "https://cdn.hingenexus.com/test/self_0.jpg", "contentId": "self_ph_0" }
                    ],
                    "answers": [
                        { "contentId": "self_ans_0", "promptId": "p_1", "answer": "Read every book on my shelf before buying more." },
                        { "contentId": "self_ans_1", "promptId": "p_2", "answer": "Long walks and strong espresso." },
                        { "contentId": "self_ans_2", "promptId": "p_3", "answer": "Handwritten notes." }
                    ]
                }
            }));
        }
        if method == "GET" && url.ends_with("/preference/v2/selected") {
            return ok_json(json!({
                "preferences": {
                    "genderedAgeRanges": { "all": { "min": 24, "max": 36 } },
                    "maxDistance": 15,
                    "genderPreferences": ["woman", "man"],
                    "dealbreakers": { "age": true, "distance": false }
                }
            }));
        }
        if method == "GET" && url.ends_with("/content/v1/settings") {
            return ok_json(json!({ "paused": false }));
        }
        if (method == "PATCH" && url.ends_with("/user/v3"))
            || (method == "PUT" && url.ends_with("/content/v1/answers"))
            || (method == "PATCH" && url.ends_with("/preference/v2/selected"))
            || (method == "PATCH" && url.ends_with("/content/v1/settings"))
        {
            return ok_json(json!({ "ok": true }));
        }

        HttpResp {
            ok: false,
            status: 404,
            content_type: Some("application/json".into()),
            body: format!(r#"{{"unhandled":"{method} {url}"}}"#),
            error: None,
        }
    });
}

fn configure_signed_in_secrets() {
    mock_host::CONFIG.with(|c| {
        let mut m = c.borrow_mut();
        m.insert("hinge_phone".into(), "+15551234567".into());
        m.insert("hinge_identity_id".into(), TEST_SELF_ID.into());
        m.insert(
            "hinge_device_id".into(),
            "11111111-1111-4111-8111-111111111111".into(),
        );
        m.insert(
            "hinge_install_id".into(),
            "22222222-2222-4222-8222-222222222222".into(),
        );
        m.insert(
            "hinge_session_id".into(),
            "33333333-3333-4333-8333-333333333333".into(),
        );
    });
    mock_host::SECRETS.with(|s| {
        let mut m = s.borrow_mut();
        m.insert("hinge_auth_token".into(), TEST_HINGE_SECRET.into());
        m.insert("sendbird_auth_token".into(), TEST_SENDBIRD_SECRET.into());
    });
}

// ---------------- 1. Zero Fake Cast & Unauthenticated Sign-In ----------------

#[test]
fn zero_fake_cast_signed_out_default_and_qr_handoff() {
    setup_mock();

    // Ensure no legacy demo module exists in src/
    assert!(
        !Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/demo.rs")
            .exists(),
        "src/demo.rs must NOT exist in real Hinge plugin"
    );

    let cfg = ApiConfig::default();
    let st = AppState::new_signed_out();
    assert_eq!(st.screen, Screen::SignIn);
    assert_eq!(st.auth_flow, AuthFlowState::SignedOutPhone);
    assert!(st.discover_profiles.is_empty());
    assert!(st.standouts.is_empty());
    assert!(st.incoming_likes.is_empty());
    assert!(st.matches.is_empty());
    assert!(st.user_profile.is_none());

    // Init with no credentials -> stays on SignIn with zero network requests!
    let v_init = dispatch_event(PluginEvent::Init);
    let parsed = audit_view_json("signed_out_init", &v_init);
    assert_eq!(parsed["full_canvas"].as_bool(), Some(true));
    assert!(
        mock_host::RECORDED_REQS.with(|r| r.borrow().is_empty()),
        "signed-out Init must not make unauthenticated network calls"
    );

    // Open Phone QR Handoff -> full_canvas: false, calico://hinge-signin
    let v_qr = dispatch_event(PluginEvent::Action {
        id: "auth:open_qr".into(),
    });
    let qr_parsed = audit_view_json("signin_qr_handoff", &v_qr);
    assert_eq!(qr_parsed["full_canvas"].as_bool(), Some(false));
    assert_eq!(
        qr_parsed["qr_handoff"]["url"].as_str(),
        Some("calico://hinge-signin")
    );
    assert_eq!(
        qr_parsed["qr_handoff"]["dismiss_action"].as_str(),
        Some("auth:dismiss_qr")
    );

    // Dismiss QR -> returns to full_canvas SignIn
    let v_back = dispatch_event(PluginEvent::Action {
        id: "auth:dismiss_qr".into(),
    });
    let back_parsed = audit_view_json("signin_qr_dismissed", &v_back);
    assert_eq!(back_parsed["full_canvas"].as_bool(), Some(true));
    assert!(back_parsed["qr_handoff"].is_null());

    // Signed-out authenticated tabs must be ignored safely
    let _ = dispatch_event(PluginEvent::Action {
        id: "tab:discover".into(),
    });
    let loaded = AppState::load(&cfg);
    assert_eq!(loaded.screen, Screen::SignIn);
}

// ---------------- 2. Real SMS Auth + HTTP 412 Email 2FA + SendBird ----------------

#[test]
fn real_sms_auth_412_email_2fa_and_sendbird_flow() {
    setup_mock();
    install_full_hinge_mock(true, false);

    let _ = dispatch_event(PluginEvent::Init);
    let _ = dispatch_event(PluginEvent::SearchSubmit {
        query: "+1 (555) 123-4567".into(),
    });
    let v_otp = dispatch_event(PluginEvent::Action {
        id: "auth:send_sms".into(),
    });
    audit_view_json("auth_awaiting_sms_otp", &v_otp);

    // Submit SMS OTP -> server returns 412 with caseId & email -> Email 2FA step!
    let _ = dispatch_event(PluginEvent::SearchSubmit {
        query: "123456".into(),
    });
    let v_email = dispatch_event(PluginEvent::Action {
        id: "auth:verify_otp".into(),
    });
    audit_view_json("auth_awaiting_email_2fa", &v_email);

    // Submit Email 2FA code -> validates device, authenticates SendBird, loads Discover!
    let _ = dispatch_event(PluginEvent::SearchSubmit {
        query: "654321".into(),
    });
    let v_disc = dispatch_event(PluginEvent::Action {
        id: "auth:verify_email".into(),
    });
    let disc_parsed = audit_view_json("auth_signed_in_discover", &v_disc);
    let remote = disc_parsed["remote_assets"]
        .as_object()
        .expect("Discover should register remote profile photo asset");
    assert!(
        remote
            .values()
            .any(|v| v.as_str() == Some("https://cdn.hingenexus.com/test/100001_0.jpg")),
        "missing real hydrated photo URL in remote_assets: {remote:?}"
    );

    // Verify exact wire call sequence
    let urls: Vec<String> = mock_host::RECORDED_REQS
        .with(|r| r.borrow().iter().map(|q| format!("{} {}", q.method, q.url)).collect());
    let joined = urls.join("\n");
    for expected in [
        "POST https://prod-api.hingeaws.net/identity/install",
        "POST https://prod-api.hingeaws.net/auth/sms/v2/initiate",
        "POST https://prod-api.hingeaws.net/auth/sms/v2",
        "POST https://prod-api.hingeaws.net/auth/device/validate",
        "POST https://prod-api.hingeaws.net/message/authenticate",
        "POST https://prod-api.hingeaws.net/prompts",
        "GET https://prod-api.hingeaws.net/likelimit",
        "POST https://prod-api.hingeaws.net/rec/v2",
        "GET https://prod-api.hingeaws.net/user/v3/public?ids=100001,100002",
        "GET https://prod-api.hingeaws.net/content/v2/public?ids=100001,100002",
    ] {
        assert!(
            joined.contains(expected),
            "missing expected wire request '{expected}' in:\n{joined}"
        );
    }

    // Verify secrets are NOT persisted in KV_STATE_KEY
    let kv_state = crate::kv_get(KV_STATE_KEY).unwrap_or_default();
    assert!(!kv_state.contains(TEST_HINGE_SECRET));
    assert!(!kv_state.contains(TEST_SENDBIRD_SECRET));
}

#[test]
fn config_changed_from_phone_qr_auto_signs_in() {
    setup_mock();
    install_full_hinge_mock(false, false);

    let _ = dispatch_event(PluginEvent::Init);
    let _ = dispatch_event(PluginEvent::Action {
        id: "auth:open_qr".into(),
    });

    // Simulate /hinge-signin saving credentials into plugin config/secrets
    configure_signed_in_secrets();
    let v = dispatch_event(PluginEvent::ConfigChanged);
    let parsed = audit_view_json("config_changed_auto_signin", &v);
    assert_eq!(parsed["full_canvas"].as_bool(), Some(true));
    assert!(parsed["qr_handoff"].is_null());
    assert!(
        parsed["remote_assets"]
            .as_object()
            .is_some_and(|m| !m.is_empty()),
        "ConfigChanged should auto-load Discover with live remote photos"
    );
}

// ---------------- 3. Discover, Filters, Like/Comment/Rose, Skip, Repeat ----------------

#[test]
fn discover_filters_paging_like_comment_rose_skip_and_repeat() {
    setup_mock();
    configure_signed_in_secrets();
    install_full_hinge_mock(false, false);

    audit_view_json("disc_init", &dispatch_event(PluginEvent::Init));

    // Filter pills send exact newHere / activeToday flags on /rec/v2
    audit_view_json(
        "disc_new_here",
        &dispatch_event(PluginEvent::Action {
            id: "discover:filter:new_here".into(),
        }),
    );
    audit_view_json(
        "disc_active_today",
        &dispatch_event(PluginEvent::Action {
            id: "discover:filter:active_today".into(),
        }),
    );
    let rec_bodies: Vec<String> = mock_host::RECORDED_REQS.with(|r| {
        r.borrow()
            .iter()
            .filter(|q| q.url.ends_with("/rec/v2"))
            .filter_map(|q| q.body.clone())
            .collect()
    });
    assert!(rec_bodies.iter().any(|b| b.contains(r#""newHere":true"#)));
    assert!(rec_bodies.iter().any(|b| b.contains(r#""activeToday":true"#)));

    // Multi-page pagination across profile photos & prompts
    audit_view_json(
        "disc_page_1",
        &dispatch_event(PluginEvent::Action {
            id: "discover:page:next".into(),
        }),
    );
    audit_view_json(
        "disc_page_0",
        &dispatch_event(PluginEvent::Action {
            id: "discover:page:prev".into(),
        }),
    );

    // Open Like Composer on Prompt 0, attach comment, toggle Rose, send!
    audit_view_json(
        "composer_prompt_open",
        &dispatch_event(PluginEvent::Action {
            id: "discover:like:prompt:0".into(),
        }),
    );
    audit_view_json(
        "composer_commented",
        &dispatch_event(PluginEvent::SearchSubmit {
            query: "Hand-bound anthology sounds wonderful!".into(),
        }),
    );
    audit_view_json(
        "composer_rose_toggled",
        &dispatch_event(PluginEvent::Action {
            id: "composer:toggle_rose".into(),
        }),
    );
    audit_view_json(
        "composer_sent",
        &dispatch_event(PluginEvent::Action {
            id: "composer:send".into(),
        }),
    );

    // Verify /flag/textreview + /rate/v2/initiate payload fields!
    mock_host::RECORDED_REQS.with(|r| {
        let reqs = r.borrow();
        let review = reqs
            .iter()
            .find(|q| q.url.ends_with("/flag/textreview"))
            .expect("expected /flag/textreview when sending comment");
        let review_val: Value = serde_json::from_str(review.body.as_deref().unwrap()).unwrap();
        assert_eq!(
            review_val["text"].as_str(),
            Some("Hand-bound anthology sounds wonderful!")
        );
        assert_eq!(review_val["receiverId"].as_str(), Some("100001"));

        let rate = reqs
            .iter()
            .find(|q| q.url.ends_with("/rate/v2/initiate"))
            .expect("expected /rate/v2/initiate");
        let rate_val: Value = serde_json::from_str(rate.body.as_deref().unwrap()).unwrap();
        assert_eq!(rate_val["subjectId"].as_str(), Some("100001"));
        assert_eq!(rate_val["ratingToken"].as_str(), Some("rt-100001"));
        assert_eq!(rate_val["hcmRunId"].as_str(), Some("hcm-run-42"));
        assert_eq!(rate_val["rating"].as_str(), Some("note"));
        assert_eq!(rate_val["initiatedWith"].as_str(), Some("superlike"));
        assert_eq!(rate_val["hasPairing"].as_bool(), Some(false));
        assert_eq!(
            rate_val["content"]["prompt"]["question"].as_str(),
            Some("A life goal of mine")
        );
        assert_eq!(
            rate_val["content"]["comment"].as_str(),
            Some("Hand-bound anthology sounds wonderful!")
        );
        let created = rate_val["created"].as_str().unwrap();
        assert!(created.ends_with('Z') && !created.contains('.'));
    });

    // Skip next profile (100002) -> rating: "skip", content: null, initiatedWith: null
    audit_view_json(
        "disc_skip",
        &dispatch_event(PluginEvent::Action {
            id: "discover:skip".into(),
        }),
    );
    mock_host::RECORDED_REQS.with(|r| {
        let reqs = r.borrow();
        let skip = reqs
            .iter()
            .rev()
            .find(|q| q.url.ends_with("/rate/v2/initiate"))
            .expect("skip rate request");
        let val: Value = serde_json::from_str(skip.body.as_deref().unwrap()).unwrap();
        assert_eq!(val["subjectId"].as_str(), Some("100002"));
        assert_eq!(val["rating"].as_str(), Some("skip"));
        assert!(val["content"].is_null());
        assert!(val["initiatedWith"].is_null());
    });

    // Repeat skipped -> calls GET /user/repeat + reloads /rec/v2
    audit_view_json(
        "disc_repeat_skipped",
        &dispatch_event(PluginEvent::Action {
            id: "discover:repeat_skipped".into(),
        }),
    );
    assert!(mock_host::RECORDED_REQS.with(|r| {
        r.borrow()
            .iter()
            .any(|q| q.method == "GET" && q.url.ends_with("/user/repeat"))
    }));

    // Like photo without comment -> skips /flag/textreview, sends rating: "like", content.photo
    let review_count_before = mock_host::RECORDED_REQS.with(|r| {
        r.borrow()
            .iter()
            .filter(|q| q.url.ends_with("/flag/textreview"))
            .count()
    });
    audit_view_json(
        "composer_photo_open",
        &dispatch_event(PluginEvent::Action {
            id: "discover:like:photo:0".into(),
        }),
    );
    audit_view_json(
        "composer_photo_sent",
        &dispatch_event(PluginEvent::Action {
            id: "composer:send".into(),
        }),
    );
    mock_host::RECORDED_REQS.with(|r| {
        let reqs = r.borrow();
        let review_count_after = reqs
            .iter()
            .filter(|q| q.url.ends_with("/flag/textreview"))
            .count();
        assert_eq!(
            review_count_before, review_count_after,
            "photo like without comment must not call /flag/textreview"
        );
        let rate = reqs
            .iter()
            .rev()
            .find(|q| q.url.ends_with("/rate/v2/initiate"))
            .unwrap();
        let val: Value = serde_json::from_str(rate.body.as_deref().unwrap()).unwrap();
        assert_eq!(val["rating"].as_str(), Some("like"));
        assert_eq!(val["initiatedWith"].as_str(), Some("standard"));
        assert_eq!(
            val["content"]["photo"]["url"].as_str(),
            Some("https://cdn.hingenexus.com/test/100001_0.jpg")
        );
    });
}

// ---------------- 4. Standouts & Likes You ----------------

#[test]
fn standouts_and_likes_you_wire_protocol() {
    setup_mock();
    configure_signed_in_secrets();
    install_full_hinge_mock(false, false);

    let _ = dispatch_event(PluginEvent::Init);

    // Standouts load, navigate, and open Rose composer
    audit_view_json(
        "standouts_tab",
        &dispatch_event(PluginEvent::Action {
            id: "tab:standouts".into(),
        }),
    );
    audit_view_json(
        "standouts_next",
        &dispatch_event(PluginEvent::Action {
            id: "standouts:next".into(),
        }),
    );
    audit_view_json(
        "standouts_prev",
        &dispatch_event(PluginEvent::Action {
            id: "standouts:prev".into(),
        }),
    );
    audit_view_json(
        "standouts_rose_composer",
        &dispatch_event(PluginEvent::Action {
            id: "standouts:send_rose".into(),
        }),
    );
    audit_view_json(
        "standouts_rose_send",
        &dispatch_event(PluginEvent::Action {
            id: "composer:send".into(),
        }),
    );

    // Likes You load & accept -> POST /rate/v2/respond + opens chat!
    audit_view_json(
        "likes_you_tab",
        &dispatch_event(PluginEvent::Action {
            id: "tab:likes".into(),
        }),
    );
    audit_view_json(
        "likes_you_match",
        &dispatch_event(PluginEvent::Action {
            id: "likes:match".into(),
        }),
    );

    mock_host::RECORDED_REQS.with(|r| {
        let reqs = r.borrow();
        assert!(reqs.iter().any(|q| q.url.ends_with("/standouts/v3")));
        assert!(reqs.iter().any(|q| q.url.ends_with("/like/v2")));
        let resp_req = reqs
            .iter()
            .find(|q| q.url.ends_with("/rate/v2/respond"))
            .expect("expected /rate/v2/respond");
        let val: Value = serde_json::from_str(resp_req.body.as_deref().unwrap()).unwrap();
        assert_eq!(val["subjectId"].as_str(), Some("300001"));
        assert_eq!(val["rating"].as_str(), Some("like"));
    });
}

// ---------------- 5. Matches, SendBird Chat & Send Fallback ----------------

#[test]
fn matches_sendbird_chat_and_sendbird_send_fallback() {
    setup_mock();
    configure_signed_in_secrets();
    install_full_hinge_mock(false, false);

    let _ = dispatch_event(PluginEvent::Init);

    // Matches inbox (GET /connection/v2 + SendBird my_group_channels + public hydration)
    audit_view_json(
        "matches_inbox",
        &dispatch_event(PluginEvent::Action {
            id: "tab:matches".into(),
        }),
    );

    // Open chat with Morgan
    audit_view_json(
        "chat_open",
        &dispatch_event(PluginEvent::Action {
            id: "matches:open:sendbird_group_channel_400001".into(),
        }),
    );

    // Send message via POST /message/send
    audit_view_json(
        "chat_sent_hinge",
        &dispatch_event(PluginEvent::SearchSubmit {
            query: "Yes! Their poetry alcove is my favorite.".into(),
        }),
    );

    mock_host::RECORDED_REQS.with(|r| {
        let reqs = r.borrow();
        assert!(reqs.iter().any(|q| q.url.ends_with("/connection/v2")));
        assert!(reqs.iter().any(|q| q.url.contains("/my_group_channels")));
        assert!(reqs
            .iter()
            .any(|q| q.method == "GET" && q.url.contains("/group_channels/") && q.url.contains("/messages")));
        let send = reqs
            .iter()
            .find(|q| q.url.ends_with("/message/send"))
            .expect("expected POST /message/send");
        let val: Value = serde_json::from_str(send.body.as_deref().unwrap()).unwrap();
        assert_eq!(val["ays"].as_bool(), Some(false));
        assert_eq!(val["matchMessage"].as_bool(), Some(true));
        assert_eq!(val["messageType"].as_str(), Some("text"));
        assert_eq!(
            val["messageData"]["message"].as_str(),
            Some("Yes! Their poetry alcove is my favorite.")
        );
        assert_eq!(val["subjectId"].as_str(), Some("400001"));
        assert_eq!(val["origin"].as_str(), Some("connection"));
    });

    // Now simulate Hinge /message/send returning 404 -> must fall back to SendBird POST /messages!
    install_full_hinge_mock(false, true);
    audit_view_json(
        "chat_sent_sendbird_fallback",
        &dispatch_event(PluginEvent::SearchSubmit {
            query: "Looking forward to meeting at the bookstore!".into(),
        }),
    );
    mock_host::RECORDED_REQS.with(|r| {
        let reqs = r.borrow();
        let sb_post = reqs
            .iter()
            .find(|q| {
                q.method == "POST"
                    && q.url.contains("sendbird.com")
                    && q.url.ends_with("/messages")
            })
            .expect("expected SendBird POST /messages fallback after Hinge 404");
        let val: Value = serde_json::from_str(sb_post.body.as_deref().unwrap()).unwrap();
        assert_eq!(val["message_type"].as_str(), Some("MESG"));
        assert_eq!(val["user_id"].as_str(), Some(TEST_SELF_ID));
        assert_eq!(
            val["message"].as_str(),
            Some("Looking forward to meeting at the bookstore!")
        );
    });
}

// ---------------- 6. Profile, Preferences, Pause & Sign Out ----------------

#[test]
fn profile_preferences_edits_pause_and_sign_out() {
    setup_mock();
    configure_signed_in_secrets();
    install_full_hinge_mock(false, false);

    let _ = dispatch_event(PluginEvent::Init);
    audit_view_json(
        "profile_my",
        &dispatch_event(PluginEvent::Action {
            id: "tab:profile".into(),
        }),
    );

    // Edit Prompt 0 -> PUT /content/v1/answers
    audit_view_json(
        "profile_edit_prompt_open",
        &dispatch_event(PluginEvent::Action {
            id: "profile:edit:prompt:0".into(),
        }),
    );
    audit_view_json(
        "profile_edit_prompt_save",
        &dispatch_event(PluginEvent::SearchSubmit {
            query: "Write a novel on a train across Japan.".into(),
        }),
    );

    // Edit Hometown + Cycle Intention -> PATCH /user/v3
    audit_view_json(
        "profile_edit_hometown_open",
        &dispatch_event(PluginEvent::Action {
            id: "profile:edit:hometown".into(),
        }),
    );
    audit_view_json(
        "profile_edit_hometown_save",
        &dispatch_event(PluginEvent::SearchSubmit {
            query: "Boston".into(),
        }),
    );
    audit_view_json(
        "profile_cycle_intention",
        &dispatch_event(PluginEvent::Action {
            id: "profile:cycle_intention".into(),
        }),
    );

    // Pause Account -> PATCH /content/v1/settings
    audit_view_json(
        "profile_toggle_pause",
        &dispatch_event(PluginEvent::Action {
            id: "profile:toggle_pause".into(),
        }),
    );

    // Preferences sub-tab -> adjust age/dist/gender/dealbreakers -> PATCH /preference/v2/selected
    audit_view_json(
        "profile_prefs",
        &dispatch_event(PluginEvent::Action {
            id: "profile:sub:prefs".into(),
        }),
    );
    for act in [
        "prefs:age_min:inc",
        "prefs:age_max:dec",
        "prefs:dist:inc",
        "prefs:gender:cycle",
        "prefs:toggle:age_dealbreaker",
        "prefs:toggle:distance_dealbreaker",
        "prefs:save",
    ] {
        audit_view_json(
            act,
            &dispatch_event(PluginEvent::Action { id: act.into() }),
        );
    }

    // Account sub-tab & Sign Out
    audit_view_json(
        "profile_account",
        &dispatch_event(PluginEvent::Action {
            id: "profile:sub:account".into(),
        }),
    );
    audit_view_json(
        "profile_sign_out",
        &dispatch_event(PluginEvent::Action {
            id: "auth:sign_out".into(),
        }),
    );

    mock_host::RECORDED_REQS.with(|r| {
        let reqs = r.borrow();
        assert!(reqs.iter().any(|q| q.method == "PUT" && q.url.ends_with("/content/v1/answers")));
        assert!(reqs.iter().any(|q| q.method == "PATCH" && q.url.ends_with("/user/v3")));
        assert!(reqs.iter().any(|q| q.method == "PATCH" && q.url.ends_with("/content/v1/settings")));
        assert!(reqs.iter().any(|q| q.method == "PATCH" && q.url.ends_with("/preference/v2/selected")));
    });
}

// ---------------- 7. HTTP Errors, WAF Challenge & Zero Jargon ----------------

#[test]
fn http_errors_waf_and_malformed_json_stay_calm_and_zero_jargon() {
    setup_mock();
    configure_signed_in_secrets();

    let cases: &[(&str, HttpResp)] = &[
        (
            "err_401",
            HttpResp {
                ok: false,
                status: 401,
                body: r#"{"error":"unauthorized"}"#.into(),
                ..Default::default()
            },
        ),
        (
            "err_403",
            HttpResp {
                ok: false,
                status: 403,
                body: r#"{"error":"forbidden"}"#.into(),
                ..Default::default()
            },
        ),
        (
            "err_429",
            HttpResp {
                ok: false,
                status: 429,
                body: String::new(),
                ..Default::default()
            },
        ),
        (
            "err_503",
            HttpResp {
                ok: false,
                status: 503,
                body: "service unavailable".into(),
                ..Default::default()
            },
        ),
        (
            "err_waf_html",
            HttpResp {
                ok: false,
                status: 403,
                body: "<!DOCTYPE html><html><body>Cloudflare - Verify you are human</body></html>"
                    .into(),
                ..Default::default()
            },
        ),
        (
            "err_truncated_json",
            HttpResp {
                ok: true,
                status: 200,
                body: r#"{"feeds":[{"subjects":[{"subjectId":"1"#.into(),
                ..Default::default()
            },
        ),
        (
            "err_network_down",
            HttpResp {
                ok: false,
                status: 0,
                body: String::new(),
                error: Some("connection refused".into()),
                ..Default::default()
            },
        ),
    ];

    for (label, resp) in cases {
        let cloned = resp.clone();
        mock_host::set_http_handler(move |_| cloned.clone());
        let bytes = dispatch_event(PluginEvent::Action {
            id: "discover:refresh".into(),
        });
        audit_view_json(label, &bytes);
    }
}

// ---------------- 8. Exhaustive Layout Invariants Across Every Screen & Modal ----------------

fn sample_test_profile(id: &str, name: &str, is_standout: bool) -> PublicProfile {
    PublicProfile {
        subject_id: id.into(),
        rating_token: format!("rt-{id}"),
        origin: if is_standout {
            "standouts".into()
        } else {
            "compatibles".into()
        },
        first_name: name.into(),
        age: 28,
        height_cm: Some(172),
        height_display: "5'8\"".into(),
        location: "Brooklyn Heights".into(),
        hometown: "Portland, OR".into(),
        job_title: "Editorial Designer".into(),
        work: "Independent Press".into(),
        school: "RISD".into(),
        dating_intention: "Long-term relationship".into(),
        drinking: "Sometimes".into(),
        smoking: "No".into(),
        religion: String::new(),
        politics: String::new(),
        selfie_verified: true,
        photos: vec![
            PhotoAsset {
                url: format!("https://cdn.hingenexus.com/test/{id}_0.jpg"),
                content_id: format!("ph_{id}_0"),
                cdn_id: format!("cdn_{id}_0"),
                caption: "Morning light through the studio window".into(),
                prompt_id: "p_2".into(),
                prompt_text: "My simple pleasures".into(),
                selfie_verified: true,
                bounding_box: Some(BoundingBox {
                    top_left: Some(Coordinate { x: 0.1, y: 0.1 }),
                    bottom_right: Some(Coordinate { x: 0.9, y: 0.9 }),
                }),
                location: "Brooklyn".into(),
            },
            PhotoAsset {
                url: format!("https://cdn.hingenexus.com/test/{id}_1.jpg"),
                content_id: format!("ph_{id}_1"),
                cdn_id: format!("cdn_{id}_1"),
                caption: "Afternoon bookshop browsing".into(),
                prompt_id: String::new(),
                prompt_text: String::new(),
                selfie_verified: false,
                bounding_box: None,
                location: String::new(),
            },
        ],
        answers: vec![
            PromptAnswer {
                content_id: format!("a_{id}_0"),
                prompt_id: "p_1".into(),
                question: "A life goal of mine".into(),
                answer: "Design and hand-bind a small edition of essays about coastal lighthouses."
                    .into(),
            },
            PromptAnswer {
                content_id: format!("a_{id}_1"),
                prompt_id: "p_2".into(),
                question: "My simple pleasures".into(),
                answer: "Fresh sourdough, crisp autumn air, and a quiet train car with a good novel."
                    .into(),
            },
            PromptAnswer {
                content_id: format!("a_{id}_2"),
                prompt_id: "p_3".into(),
                question: "I'm weirdly attracted to".into(),
                answer: "People who know their favorite typeface and carry a pencil.".into(),
            },
        ],
        extras: vec![VideoOrVoicePrompt {
            id: "poll_1".into(),
            prompt_id: "pp_1".into(),
            question: "Pick our Sunday plan".into(),
            url: String::new(),
            transcript: String::new(),
            is_poll: true,
            poll_options: vec![
                "Used bookstore".into(),
                "Museum sketch walk".into(),
                "Pour-over coffee".into(),
            ],
        }],
        is_standout,
        standout_reason: if is_standout {
            "Popular prompt".into()
        } else {
            String::new()
        },
    }
}

#[test]
fn all_screens_states_and_modals_pass_strict_layout_invariants() {
    setup_mock();
    let cfg = ApiConfig::default();
    let now_ms = 1_735_000_000_000;

    let audit_state = |label: &str, st: &AppState| {
        let view = render_view(st, &cfg, now_ms);
        let bytes = serde_json::to_vec(&view).expect("serialize ScreenView");
        audit_view_json(label, &bytes)
    };

    // 1. Sign-In states (Phone, SMS OTP, Email 2FA, QR Handoff, Error banner)
    let mut st = AppState::new_signed_out();
    audit_state("layout_signin_phone_empty", &st);
    st.phone_draft = "+15551234567".into();
    st.last_error = "Could not reach Hinge. Check your Wi-Fi connection and try again.".into();
    audit_state("layout_signin_phone_filled_error", &st);
    st.last_error.clear();

    st.auth_flow = AuthFlowState::AwaitingSmsOtp;
    st.otp_draft = "123456".into();
    audit_state("layout_signin_sms_otp", &st);

    st.auth_flow = AuthFlowState::AwaitingEmail2Fa {
        case_id: "case-1".into(),
        email: "m***@example.com".into(),
    };
    st.email_code_draft = "654321".into();
    audit_state("layout_signin_email_2fa", &st);

    st.qr_handoff_open = true;
    let qr_v = audit_state("layout_signin_qr", &st);
    assert_eq!(qr_v["full_canvas"].as_bool(), Some(false));
    st.qr_handoff_open = false;

    // 2. Signed-in Discover (Empty + Pages 0/1/2 + Like Composer Photo & Prompt)
    st.session = SessionCredentials {
        identity_id: TEST_SELF_ID.into(),
        hinge_token: TEST_HINGE_SECRET.into(),
        sendbird_token: TEST_SENDBIRD_SECRET.into(),
        phone_number: "+15551234567".into(),
        ..Default::default()
    };
    st.auth_flow = AuthFlowState::SignedIn;
    st.screen = Screen::Discover;
    st.discover_loaded = true;
    st.like_limit = LikeLimit {
        likes: 6,
        superlikes: 2,
    };
    st.like_limit_loaded = true;
    audit_state("layout_discover_empty", &st);

    let prof = sample_test_profile("100001", "Avery", false);
    st.discover_profiles = vec![prof.clone()];
    for page in 0..prof.total_pages() {
        st.card_page = page;
        audit_state(&format!("layout_discover_page_{page}"), &st);
    }

    st.like_composer = Some(LikeDraft {
        subject_id: "100001".into(),
        rating_token: "rt-100001".into(),
        origin: "compatibles".into(),
        profile_name: "Avery".into(),
        profile_age: 28,
        target_kind: LikeTargetKind::Prompt,
        target_index: 0,
        target_heading: "A life goal of mine".into(),
        target_excerpt: prof.answers[0].answer.clone(),
        photo: None,
        prompt: Some(prof.answers[0].clone()),
        comment: "I'd love to see the finished edition!".into(),
        use_rose: true,
        from_standouts: false,
    });
    audit_state("layout_like_composer_prompt_rose", &st);

    st.like_composer = Some(LikeDraft {
        subject_id: "100001".into(),
        rating_token: "rt-100001".into(),
        origin: "compatibles".into(),
        profile_name: "Avery".into(),
        profile_age: 28,
        target_kind: LikeTargetKind::Photo,
        target_index: 0,
        target_heading: "My simple pleasures".into(),
        target_excerpt: "Morning light through the studio window".into(),
        photo: Some(prof.photos[0].clone()),
        prompt: None,
        comment: String::new(),
        use_rose: false,
        from_standouts: false,
    });
    audit_state("layout_like_composer_photo", &st);
    st.like_composer = None;

    // 3. Standouts (Empty + Populated Deck + Expanded Full Profile pages)
    st.screen = Screen::Standouts;
    st.standouts_loaded = true;
    audit_state("layout_standouts_empty", &st);
    st.standouts = vec![
        sample_test_profile("200001", "Quinn", true),
        sample_test_profile("200002", "Rowan", true),
    ];
    let st_deck = audit_state("layout_standouts_populated", &st);
    assert_eq!(st_deck["total_pages"].as_u64(), Some(2));
    st.standout_detail_open = true;
    for pg in 0..st.standouts[0].total_pages() {
        st.standout_card_page = pg;
        let det = audit_state(&format!("layout_standouts_detail_page_{pg}"), &st);
        assert_eq!(det["page"].as_u64(), Some(pg as u64));
        assert_eq!(
            det["total_pages"].as_u64(),
            Some(st.standouts[0].total_pages() as u64)
        );
    }
    st.standout_detail_open = false;
    st.standout_card_page = 0;

    // 4. Likes You (Empty + Populated Deck + Expanded Full Profile pages + Profile=None fallback)
    st.screen = Screen::LikesYou;
    st.likes_loaded = true;
    audit_state("layout_likes_empty", &st);
    st.incoming_likes = vec![
        IncomingLike {
            subject_id: "300001".into(),
            rating_id: "r-1".into(),
            rating_token: "rt-300001".into(),
            origin: "likes".into(),
            comment: "That lighthouse essay collection sounds brilliant.".into(),
            liked_item_label: "A life goal of mine".into(),
            liked_item_excerpt: "Read every book on my shelf before buying more.".into(),
            is_rose: true,
            created: "2026-12-19T12:00:00Z".into(),
            profile: Some(sample_test_profile("300001", "Sage", false)),
        },
        IncomingLike {
            subject_id: "300002".into(),
            rating_id: "r-2".into(),
            rating_token: "rt-300002".into(),
            origin: "likes".into(),
            comment: String::new(),
            liked_item_label: "Photo".into(),
            liked_item_excerpt: String::new(),
            is_rose: false,
            created: "2026-12-19T13:00:00Z".into(),
            profile: None,
        },
    ];
    let ld = audit_state("layout_likes_populated", &st);
    assert_eq!(ld["total_pages"].as_u64(), Some(2));
    st.likes_detail_open = true;
    let l0_pages = st.incoming_likes[0].profile.as_ref().unwrap().total_pages();
    assert_eq!(l0_pages, 4, "2 photos, 3 answers + 1 extra poll must yield 4 pages");
    for pg in 0..l0_pages {
        st.likes_card_page = pg;
        let det = audit_state(&format!("layout_likes_detail_page_{pg}"), &st);
        assert_eq!(det["page"].as_u64(), Some(pg as u64));
        assert_eq!(det["total_pages"].as_u64(), Some(l0_pages as u64));
    }
    // Also test expanded fallback when profile is None
    st.likes_idx = 1;
    st.likes_card_page = 0;
    let det_none = audit_state("layout_likes_detail_no_profile", &st);
    assert_eq!(det_none["total_pages"].as_u64(), Some(1));
    st.likes_idx = 0;
    st.likes_detail_open = false;
    st.likes_card_page = 0;

    // 5. Matches Inbox (Empty + Multi-page Your Turn & Their Turn)
    st.screen = Screen::Matches;
    st.matches_loaded = true;
    audit_state("layout_matches_empty", &st);
    st.matches = (0..7)
        .map(|i| MatchChannel {
            channel_url: format!("ch_{i}"),
            peer_id: format!("40000{i}"),
            peer_name: format!("Member {i}"),
            peer_age: 27 + (i as u8),
            peer_photo_url: format!("https://cdn.hingenexus.com/test/40000{i}.jpg"),
            peer_location: "Brooklyn".into(),
            initiator_id: format!("40000{i}"),
            match_note: "Liked your prompt".into(),
            last_message: format!("Hello from thread {i} — want to grab coffee this week?"),
            last_sender_id: if i < 3 {
                format!("40000{i}")
            } else {
                TEST_SELF_ID.into()
            },
            last_message_at_ms: now_ms - (i as i64) * 60_000,
            your_turn: i < 3,
            unread_count: if i < 3 { 1 } else { 0 },
        })
        .collect();
    audit_state("layout_matches_page_0", &st);
    st.matches_page = 1;
    audit_state("layout_matches_page_1", &st);

    // 6. Chat Thread (Empty + Multi-page Messages)
    st.screen = Screen::Chat("ch_0".into());
    audit_state("layout_chat_empty", &st);
    st.active_chat_messages = (0..9)
        .map(|i| ChatMessage {
            message_id: format!("m_{i}"),
            sender_id: if i % 2 == 0 {
                "400000".into()
            } else {
                TEST_SELF_ID.into()
            },
            sender_name: if i % 2 == 0 {
                "Member 0".into()
            } else {
                "You".into()
            },
            text: format!("Message number {i} in our conversation about favorite essays."),
            created_at_ms: now_ms - (10 - i as i64) * 60_000,
            from_me: i % 2 == 1,
        })
        .collect();
    st.chat_page = 0;
    audit_state("layout_chat_page_0", &st);
    st.chat_page = 1;
    audit_state("layout_chat_page_1", &st);

    // 7. Profile / Preferences / Account + Edit Modals
    st.screen = Screen::Profile;
    st.profile_loaded = true;
    st.user_profile = Some(UserProfile {
        user_id: TEST_SELF_ID.into(),
        first_name: "Taylor".into(),
        last_name: String::new(),
        age: 29,
        height_cm: Some(176),
        height_display: "5'9\"".into(),
        location: "Brooklyn Heights".into(),
        hometown: "Seattle".into(),
        job_title: "Designer".into(),
        school: "UW".into(),
        dating_intention: "Long-term relationship".into(),
        drinking: "Sometimes".into(),
        smoking: "No".into(),
        paused: false,
        photos: vec![PhotoAsset {
            url: "https://cdn.hingenexus.com/test/self_0.jpg".into(),
            content_id: "self_ph_0".into(),
            ..Default::default()
        }],
        answers: vec![
            PromptAnswer {
                content_id: "a0".into(),
                prompt_id: "p_1".into(),
                question: "A life goal of mine".into(),
                answer: "Read every book on my shelf.".into(),
            },
            PromptAnswer {
                content_id: "a1".into(),
                prompt_id: "p_2".into(),
                question: "My simple pleasures".into(),
                answer: "Strong espresso and quiet mornings.".into(),
            },
            PromptAnswer {
                content_id: "a2".into(),
                prompt_id: "p_3".into(),
                question: "I'm weirdly attracted to".into(),
                answer: "Handwritten notes.".into(),
            },
        ],
    });
    st.profile_sub_tab = ProfileSubTab::MyProfile;
    audit_state("layout_profile_my", &st);

    st.editing_field = Some(ProfileEditField::Prompt(0));
    audit_state("layout_profile_edit_prompt_modal", &st);
    st.editing_field = Some(ProfileEditField::Hometown);
    audit_state("layout_profile_edit_hometown_modal", &st);
    st.editing_field = None;

    st.profile_sub_tab = ProfileSubTab::Preferences;
    st.prefs_dirty = true;
    audit_state("layout_profile_prefs", &st);

    st.profile_sub_tab = ProfileSubTab::Account;
    audit_state("layout_profile_account", &st);
}

// ---------------- 9. Wire Helpers, Corrupted KV Recovery & WASM ABI ----------------

#[test]
fn uuid_and_iso8601_wire_formatters() {
    setup_mock();
    let u1 = random_uuid();
    let u2 = random_uuid();
    assert_ne!(u1, u2);
    assert_eq!(u1.len(), 36);
    assert_eq!(&u1[14..15], "4", "UUID must be version 4: {u1}");
    assert!(
        matches!(&u1[19..20], "8" | "9" | "A" | "B"),
        "UUID must be RFC 4122 variant: {u1}"
    );

    assert_eq!(iso_no_millis(0), "1970-01-01T00:00:00Z");
    assert_eq!(iso_no_millis(1_735_000_000_999), "2024-12-24T00:26:40Z");
}

#[test]
fn adversarial_inputs_corrupted_kv_and_wasm_abi_scratch_arena() {
    setup_mock();

    // Corrupted KV recovers cleanly to SignIn
    crate::kv_set(KV_STATE_KEY, "{{{NOT JSON");
    crate::kv_set(KV_SESSION_KEY, "corrupted");
    crate::kv_set(KV_PROMPTS_KEY, "bad");
    audit_view_json("recover_corrupted_kv", &dispatch_event(PluginEvent::Init));

    // Fuzz SearchSubmit, CanvasTap, bogus Action
    for q in [
        String::new(),
        "x".repeat(2500),
        "日本語 💌 <script>alert(1)</script>".into(),
    ] {
        audit_view_json("fuzz_search", &dispatch_event(PluginEvent::SearchSubmit { query: q }));
    }
    audit_view_json(
        "oob_tap",
        &dispatch_event(PluginEvent::CanvasTap { x: 9999, y: 9999 }),
    );
    audit_view_json(
        "bogus_action",
        &dispatch_event(PluginEvent::Action {
            id: "unknown:999:zzz".into(),
        }),
    );

    // Scratch arena zero-leak & exported ABI determinism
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

    let packed1 = calico_handle_event(0, 0);
    let len1 = ((packed1 as u64) & 0xFFFF_FFFF) as usize;
    assert!(len1 > 200);
    let out1 = LAST_OUT.with(|slot| slot.borrow().clone());
    assert_eq!(out1.len(), len1);
    audit_view_json("abi_init_1", &out1);

    let packed2 = calico_handle_event(0, 0);
    let len2 = ((packed2 as u64) & 0xFFFF_FFFF) as usize;
    let out2 = LAST_OUT.with(|slot| slot.borrow().clone());
    assert_eq!(len1, len2);
    assert_eq!(out1, out2, "repeated ABI Init must be deterministic");
    SCRATCH.with(|c| assert_eq!(c.borrow().len(), 0));

    // Verify KV values stay bounded
    mock_host::KV.with(|m| {
        for (k, v) in m.borrow().iter() {
            assert!(v.len() <= 256 * 1024, "KV key {k} exceeded 256 KiB");
        }
    });
}

#[test]
fn sendbird_401_auto_refreshes_token_and_likes_skip_responds_skip() {
    setup_mock();
    configure_signed_in_secrets();

    let sb_attempts = Rc::new(Cell::new(0u32));
    let sba = sb_attempts.clone();
    mock_host::set_http_handler(move |req: &HttpReq| {
        let url = req.url.as_str();
        let method = req.method.as_str();
        if method == "POST" && url.ends_with("/prompts") {
            return ok_json(json!({ "prompts": [] }));
        }
        if method == "GET" && url.ends_with("/likelimit") {
            return ok_json(json!({ "likes": 5, "superlikes": 1 }));
        }
        if method == "POST" && url.ends_with("/rec/v2") {
            return ok_json(json!({ "feeds": [] }));
        }
        if method == "GET" && url.ends_with("/like/v2") {
            return ok_json(json!({
                "likes": [{
                    "subjectId": "500001",
                    "rating": {
                        "ratingId": "r-skip-1",
                        "ratingToken": "rt-skip-1",
                        "origin": "likes",
                        "content": { "comment": "Hello!" }
                    }
                }]
            }));
        }
        if method == "GET" && url.contains("/user/v3/public") {
            return ok_json(json!([{ "userId": "500001", "profile": { "firstName": "Casey", "age": 27 } }]));
        }
        if method == "GET" && url.contains("/content/v2/public") {
            return ok_json(json!([{ "userId": "500001", "content": { "photos": [], "answers": [] } }]));
        }
        if method == "POST" && url.ends_with("/rate/v2/respond") {
            return ok_json(json!({ "matched": false }));
        }
        if method == "GET" && url.ends_with("/connection/v2") {
            return ok_json(json!({ "connections": [{ "initiatorId": "500001", "subjectId": "500001" }] }));
        }
        if method == "POST" && url.ends_with("/message/authenticate") {
            return ok_json(json!({ "token": "FRESH_SB_TOKEN_777", "expires": "2099-01-01T00:00:00Z" }));
        }
        if method == "GET" && url.contains("/my_group_channels") {
            let n = sba.get() + 1;
            sba.set(n);
            if n == 1 {
                return HttpResp { ok: false, status: 401, body: r#"{"error":"expired"}"#.into(), ..Default::default() };
            }
            assert_eq!(
                req.headers.get("sb-access-token").map(String::as_str),
                Some("FRESH_SB_TOKEN_777")
            );
            return ok_json(json!({
                "channels": [{
                    "channel_url": "ch_refreshed",
                    "members": [
                        { "user_id": TEST_SELF_ID },
                        { "user_id": "500001", "nickname": "Casey" }
                    ]
                }]
            }));
        }
        ok_json(json!({}))
    });

    let _ = dispatch_event(PluginEvent::Init);
    let _ = dispatch_event(PluginEvent::Action { id: "tab:likes".into() });
    audit_view_json("likes_skip_action", &dispatch_event(PluginEvent::Action { id: "likes:skip".into() }));

    let v_matches = dispatch_event(PluginEvent::Action { id: "tab:matches".into() });
    let raw = std::str::from_utf8(&v_matches).unwrap();
    assert!(!raw.contains("FRESH_SB_TOKEN_777"), "refreshed SendBird token leaked into view");
    audit_view_json("matches_after_sb_refresh", &v_matches);
    assert_eq!(sb_attempts.get(), 2, "expected initial 401 + single retry after SendBird refresh");

    mock_host::RECORDED_REQS.with(|r| {
        let reqs = r.borrow();
        let respond = reqs
            .iter()
            .find(|q| q.url.ends_with("/rate/v2/respond"))
            .expect("expected /rate/v2/respond on likes:skip");
        let val: Value = serde_json::from_str(respond.body.as_deref().unwrap()).unwrap();
        assert_eq!(val["rating"].as_str(), Some("skip"));
    });
}

#[test]
fn hinge_v10_view_token_post_hydration_likes_left_question_id_and_409_426() {
    setup_mock();
    configure_signed_in_secrets();

    let saw_post_users = Rc::new(Cell::new(false));
    let saw_post_content = Rc::new(Cell::new(false));
    let pu = saw_post_users.clone();
    let pc = saw_post_content.clone();

    mock_host::set_http_handler(move |req: &HttpReq| {
        assert_eq!(
            req.headers.get("x-app-version").map(String::as_str),
            Some("10.16.0")
        );
        assert_eq!(
            req.headers.get("x-build-number").map(String::as_str),
            Some("12400")
        );
        if req.method == "POST" && req.url.ends_with("/prompts") {
            return ok_json(json!({
                "prompts": [
                    { "id": "q-real-1", "prompt": "My simple pleasures" }
                ]
            }));
        }
        if req.method == "GET" && req.url.ends_with("/likelimit") {
            return ok_json(json!({
                "likesLeft": 7,
                "superlikesLeft": 2,
                "freeSuperlikesLeft": 1
            }));
        }
        if req.method == "POST" && req.url.ends_with("/rec/v2") {
            return ok_json(json!({
                "feeds": [{
                    "origin": "compatibles",
                    "viewToken": "vt-live-abc123",
                    "subjects": [
                        { "subjectId": "900001", "ratingToken": "rt-900001" }
                    ]
                }]
            }));
        }
        if req.method == "POST" && req.url.ends_with("/user/v3/public") {
            let body: Value = serde_json::from_str(req.body.as_deref().unwrap()).unwrap();
            assert_eq!(body["viewToken"].as_str(), Some("vt-live-abc123"));
            assert_eq!(body["ids"][0].as_str(), Some("900001"));
            pu.set(true);
            return ok_json(json!([
                { "userId": "900001", "profile": { "firstName": "Elena", "age": 27 } }
            ]));
        }
        if req.method == "POST" && req.url.ends_with("/content/v2/public") {
            let body: Value = serde_json::from_str(req.body.as_deref().unwrap()).unwrap();
            assert_eq!(body["viewToken"].as_str(), Some("vt-live-abc123"));
            assert_eq!(body["ids"][0].as_str(), Some("900001"));
            pc.set(true);
            return ok_json(json!([
                {
                    "userId": "900001",
                    "content": {
                        "photos": [{ "url": "https://media.hingenexus.com/test/900001.jpg", "contentId": "p1" }],
                        "answers": [{ "contentId": "a1", "questionId": "q-real-1", "response": "Morning espresso" }]
                    }
                }
            ]));
        }
        if req.method == "GET" && req.url.contains("/public?ids=") {
            return HttpResp { ok: false, status: 405, ..Default::default() };
        }
        ok_json(json!({}))
    });

    let v = dispatch_event(PluginEvent::Init);
    let parsed = audit_view_json("hinge_v10_discover", &v);
    assert!(saw_post_users.get(), "must use POST /user/v3/public with viewToken");
    assert!(saw_post_content.get(), "must use POST /content/v2/public with viewToken");
    let raw = std::str::from_utf8(&v).unwrap();
    assert!(raw.contains("Elena"), "hydrated profile name missing");
    assert!(
        raw.to_ascii_lowercase().contains("my simple pleasures"),
        "questionId lookup failed"
    );
    assert!(raw.contains("Morning espresso"), "response text missing");
    assert!(raw.contains("7"), "likesLeft not parsed");
    assert!(
        parsed["remote_assets"]
            .as_object()
            .is_some_and(|m| m.values().any(|u| u.as_str() == Some("https://media.hingenexus.com/test/900001.jpg")))
    );

    let cfg = crate::api::ApiConfig::default();
    let mut sess = crate::model::SessionCredentials::default();
    let mut client = crate::api::HingeClient::new(&cfg, &mut sess, 1_900_000_000_000);
    mock_host::set_http_handler(|req: &HttpReq| {
        if req.url.ends_with("/identity/install") {
            return HttpResp { ok: false, status: 409, body: r#"{"message":"Error"}"#.into(), ..Default::default() };
        }
        if req.url.ends_with("/auth/sms/v2/initiate") {
            return HttpResp { ok: false, status: 426, body: r#"{"title":"Update now!"}"#.into(), ..Default::default() };
        }
        ok_json(json!({}))
    });
    let err = client.initiate_sms("+15551234567").unwrap_err();
    assert!(err.contains("newer app version"), "expected 426 message, got: {err}");
    assert!(sess.installed, "409 on /identity/install should mark installed=true");
}

// ---------------- 10. v0.2.1 Upgrades: w_520,q_70 Photo Transform, 24-Slot Prefetch, Standouts Full Profile ----------------

#[test]
fn optimize_hinge_photo_url_rewrites_raw_and_upgrades_legacy_media_hingenexus_uploads() {
    assert_eq!(HINGE_IMG_TRANSFORM, "w_520,q_70");
    let raw = "https://media.hingenexus.com/image/upload/v1700000000/abc/portrait.jpg";
    let legacy = "https://media.hingenexus.com/image/upload/c_fill,w_520,h_520,g_face,e_grayscale,f_jpg,q_75/v1700000000/abc/portrait.jpg";
    let expected = "https://media.hingenexus.com/image/upload/w_520,q_70/v1700000000/abc/portrait.jpg";

    let once = optimize_hinge_photo_url(raw);
    assert_eq!(once, expected);
    // Idempotent
    assert_eq!(optimize_hinge_photo_url(&once), expected);
    // Upgrades legacy v0.2.0 transform
    assert_eq!(optimize_hinge_photo_url(legacy), expected);
    // unoptimize strips BOTH current w_520,q_70/ and legacy c_fill,.../
    assert_eq!(unoptimize_hinge_photo_url(expected), raw);
    assert_eq!(unoptimize_hinge_photo_url(legacy), raw);
    assert_eq!(unoptimize_hinge_photo_url(raw), raw);

    // Already has another custom transform segment (comma or known Cloudinary prefix)
    for already in [
        "https://media.hingenexus.com/image/upload/c_fill,w_320,h_320/v1/p.jpg",
        "https://media.hingenexus.com/image/upload/c_thumb/v1/p.jpg",
        "https://media.hingenexus.com/image/upload/w_640/v1/p.jpg",
        "https://media.hingenexus.com/image/upload/h_640/v1/p.jpg",
        "https://media.hingenexus.com/image/upload/f_auto/v1/p.jpg",
        "https://media.hingenexus.com/image/upload/q_80/v1/p.jpg",
        "https://media.hingenexus.com/image/upload/e_grayscale/v1/p.jpg",
    ] {
        assert_eq!(optimize_hinge_photo_url(already), already);
    }

    // Video poster URLs, other hosts, and non-/image/upload/ paths remain strictly untouched
    for untouched in [
        "https://media.hingenexus.com/video/upload/so_0p/abc123.jpeg",
        "https://cdn.hingenexus.com/test/100001_0.jpg",
        "https://cdn.hingenexus.com/image/upload/v1/100001.jpg",
        "https://media.hingenexus.com/test/900001.jpg",
        "https://example.com/image/upload/v1/photo.jpg",
        "https://media.hingenexus.com/image/upload/",
    ] {
        assert_eq!(optimize_hinge_photo_url(untouched), untouched);
        assert_eq!(unoptimize_hinge_photo_url(untouched), untouched);
    }

    // AppState::load() normalizes stale cached raw & legacy URLs in-memory WITHOUT writing KV
    setup_mock();
    let cfg = ApiConfig::default();
    let mut cached = AppState::new_signed_out();
    cached.discover_profiles = vec![PublicProfile {
        subject_id: "d1".into(),
        photos: vec![
            PhotoAsset { url: raw.into(), ..Default::default() },
            PhotoAsset {
                url: "https://media.hingenexus.com/video/upload/so_0p/v1.jpeg".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    }];
    cached.standouts = vec![PublicProfile {
        subject_id: "s1".into(),
        photos: vec![PhotoAsset { url: legacy.into(), ..Default::default() }],
        ..Default::default()
    }];
    cached.incoming_likes = vec![IncomingLike {
        subject_id: "l1".into(),
        profile: Some(PublicProfile {
            subject_id: "l1".into(),
            photos: vec![PhotoAsset { url: legacy.into(), ..Default::default() }],
            ..Default::default()
        }),
        ..Default::default()
    }];
    cached.matches = vec![MatchChannel {
        channel_url: "ch1".into(),
        peer_id: "m1".into(),
        peer_photo_url: raw.into(),
        ..Default::default()
    }];
    let stale_state_json = serde_json::to_string(&cached).unwrap();
    let stale_session_json = serde_json::to_string(&SessionCredentials::default()).unwrap();
    crate::kv_set(KV_STATE_KEY, &stale_state_json);
    crate::kv_set(KV_SESSION_KEY, &stale_session_json);

    let loaded = AppState::load(&cfg);
    assert_eq!(loaded.discover_profiles[0].photos[0].url, expected);
    assert_eq!(
        loaded.discover_profiles[0].photos[1].url,
        "https://media.hingenexus.com/video/upload/so_0p/v1.jpeg"
    );
    assert_eq!(loaded.standouts[0].photos[0].url, expected);
    assert_eq!(
        loaded.incoming_likes[0].profile.as_ref().unwrap().photos[0].url,
        expected
    );
    assert_eq!(loaded.matches[0].peer_photo_url, expected);
    // Must NOT rewrite KV_STATE_KEY or KV_SESSION_KEY during load()
    assert_eq!(crate::kv_get(KV_STATE_KEY).as_deref(), Some(stale_state_json.as_str()));
    assert_eq!(crate::kv_get(KV_SESSION_KEY).as_deref(), Some(stale_session_json.as_str()));

    // Verify send_like strips BOTH new w_520,q_70/ and legacy c_fill,.../ before sending back to Hinge
    setup_mock();
    configure_signed_in_secrets();
    let cfg = crate::load_api_config();
    let mut sess = SessionCredentials {
        identity_id: TEST_SELF_ID.into(),
        hinge_token: TEST_HINGE_SECRET.into(),
        ..Default::default()
    };
    mock_host::set_http_handler(|req: &HttpReq| {
        if req.url.ends_with("/rate/v2/initiate") {
            return ok_json(json!({ "match": false }));
        }
        ok_json(json!({}))
    });
    let mut client = crate::api::HingeClient::new(&cfg, &mut sess, 1_900_000_000_000);
    for (url, use_rose) in [(expected, false), (legacy, true)] {
        let draft = LikeDraft {
            subject_id: "12345".into(),
            rating_token: "rt-1".into(),
            origin: if use_rose { "standouts".into() } else { "compatibles".into() },
            profile_name: "Elena".into(),
            profile_age: 28,
            target_kind: LikeTargetKind::Photo,
            target_index: 0,
            target_heading: "Photo 1".into(),
            target_excerpt: String::new(),
            photo: Some(PhotoAsset {
                url: url.into(),
                ..Default::default()
            }),
            prompt: None,
            comment: String::new(),
            use_rose,
            from_standouts: use_rose,
        };
        let _ = client.send_like(&draft).unwrap();
    }
    mock_host::RECORDED_REQS.with(|r| {
        let reqs = r.borrow();
        let rates: Vec<&HttpReq> = reqs
            .iter()
            .filter(|q| q.url.ends_with("/rate/v2/initiate"))
            .collect();
        assert_eq!(rates.len(), 2);
        for rate in rates {
            let body: Value = serde_json::from_str(rate.body.as_deref().unwrap()).unwrap();
            assert_eq!(body["content"]["photo"]["url"].as_str(), Some(raw));
        }
    });

    // Also verify canvas render shrinks stale un-normalized URLs in-place during render_view()
    let mut raw_st = cached;
    raw_st.session = SessionCredentials {
        identity_id: TEST_SELF_ID.into(),
        hinge_token: TEST_HINGE_SECRET.into(),
        ..Default::default()
    };
    raw_st.auth_flow = AuthFlowState::SignedIn;
    raw_st.screen = Screen::Discover;
    raw_st.discover_loaded = true;
    let rv = render_view(&raw_st, &cfg, 1_900_000_000_000);
    assert!(rv.remote_assets.values().any(|u| u == expected));
    assert!(!rv.remote_assets.values().any(|u| u == raw || u == legacy));
}

#[test]
fn discover_standouts_and_likes_emit_visible_plus_prefetch_assets() {
    let make_prof = |id: &str, name: &str, photos: &[&str]| PublicProfile {
        subject_id: id.into(),
        first_name: name.into(),
        age: 27,
        photos: photos
            .iter()
            .map(|u| PhotoAsset {
                url: (*u).into(),
                ..Default::default()
            })
            .collect(),
        answers: vec![PromptAnswer {
            question: "Simple pleasures".into(),
            answer: "Coffee and rain".into(),
            ..Default::default()
        }],
        ..Default::default()
    };

    let cfg = ApiConfig::default();
    let mut st = AppState::new_signed_out();
    st.session = SessionCredentials {
        identity_id: TEST_SELF_ID.into(),
        hinge_token: TEST_HINGE_SECRET.into(),
        ..Default::default()
    };
    st.auth_flow = AuthFlowState::SignedIn;
    st.screen = Screen::Discover;
    st.discover_loaded = true;
    st.discover_profiles = vec![
        make_prof(
            "p0",
            "Alice",
            &[
                "https://media.hingenexus.com/p0_0.jpg",
                "https://media.hingenexus.com/p0_1.jpg",
            ],
        ),
        make_prof("p1", "Bea", &["https://media.hingenexus.com/p1_0.jpg"]),
        make_prof("p2", "Cara", &["https://media.hingenexus.com/p2_0.jpg"]),
    ];
    st.discover_idx = 0;
    st.card_page = 0;

    let view = render_view(&st, &cfg, 1_900_000_000_000);
    let visible_keys: Vec<&String> = view
        .remote_assets
        .keys()
        .filter(|k| !k.starts_with("__prefetch__"))
        .collect();
    assert_eq!(visible_keys.len(), 1);
    assert_eq!(
        view.remote_assets.get(visible_keys[0]).map(String::as_str),
        Some("https://media.hingenexus.com/p0_0.jpg")
    );
    assert_eq!(
        view.remote_assets.get("__prefetch__0").map(String::as_str),
        Some("https://media.hingenexus.com/p0_1.jpg")
    );
    assert_eq!(
        view.remote_assets.get("__prefetch__1").map(String::as_str),
        Some("https://media.hingenexus.com/p1_0.jpg")
    );
    assert_eq!(
        view.remote_assets.get("__prefetch__2").map(String::as_str),
        Some("https://media.hingenexus.com/p2_0.jpg")
    );
    audit_view_json("discover_prefetch", &serde_json::to_vec(&view).unwrap());

    // Standouts: visible primary + remaining photos of current card + next card primary
    st.screen = Screen::Standouts;
    st.standouts = vec![
        make_prof(
            "s0",
            "Dana",
            &[
                "https://media.hingenexus.com/s0_0.jpg",
                "https://media.hingenexus.com/s0_1.jpg",
            ],
        ),
        make_prof("s1", "Eva", &["https://media.hingenexus.com/s1_0.jpg"]),
    ];
    st.standout_idx = 0;
    let s_view = render_view(&st, &cfg, 1_900_000_000_000);
    assert_eq!(
        s_view.remote_assets.get("__prefetch__0").map(String::as_str),
        Some("https://media.hingenexus.com/s0_1.jpg")
    );
    assert_eq!(
        s_view.remote_assets.get("__prefetch__1").map(String::as_str),
        Some("https://media.hingenexus.com/s1_0.jpg")
    );
    audit_view_json("standouts_prefetch", &serde_json::to_vec(&s_view).unwrap());

    // Likes You: visible primary + remaining photos of active like + next card primary
    st.screen = Screen::LikesYou;
    st.incoming_likes = vec![
        IncomingLike {
            subject_id: "l0".into(),
            profile: Some(make_prof(
                "l0",
                "Fay",
                &[
                    "https://media.hingenexus.com/l0_0.jpg",
                    "https://media.hingenexus.com/l0_1.jpg",
                ],
            )),
            ..Default::default()
        },
        IncomingLike {
            subject_id: "l1".into(),
            profile: Some(make_prof("l1", "Gina", &["https://media.hingenexus.com/l1_0.jpg"])),
            ..Default::default()
        },
    ];
    st.likes_idx = 0;
    let l_view = render_view(&st, &cfg, 1_900_000_000_000);
    assert_eq!(
        l_view.remote_assets.get("__prefetch__0").map(String::as_str),
        Some("https://media.hingenexus.com/l0_1.jpg")
    );
    assert_eq!(
        l_view.remote_assets.get("__prefetch__1").map(String::as_str),
        Some("https://media.hingenexus.com/l1_0.jpg")
    );
    audit_view_json("likes_prefetch", &serde_json::to_vec(&l_view).unwrap());
}

#[test]
fn aggressive_24_slot_prefetch_on_discover_standouts_likes_and_matches() {
    let raw_url = |id: &str, idx: usize| {
        format!("https://media.hingenexus.com/image/upload/v1700000/{id}_{idx}.jpg")
    };
    let opt_url = |id: &str, idx: usize| {
        format!("https://media.hingenexus.com/image/upload/w_520,q_70/v1700000/{id}_{idx}.jpg")
    };
    let make_prof = |id: &str, n_photos: usize| PublicProfile {
        subject_id: id.into(),
        first_name: id.into(),
        age: 27,
        photos: (0..n_photos)
            .map(|i| PhotoAsset {
                url: raw_url(id, i),
                ..Default::default()
            })
            .collect(),
        answers: vec![PromptAnswer {
            question: "Simple pleasures".into(),
            answer: "Coffee and rain".into(),
            ..Default::default()
        }],
        ..Default::default()
    };

    let cfg = ApiConfig::default();
    let mut st = AppState::new_signed_out();
    st.session = SessionCredentials {
        identity_id: TEST_SELF_ID.into(),
        hinge_token: TEST_HINGE_SECRET.into(),
        ..Default::default()
    };
    st.auth_flow = AuthFlowState::SignedIn;
    st.discover_loaded = true;

    // 1. Discover: 8 profiles, current profile has 6 photos, starting at page 2
    st.screen = Screen::Discover;
    st.discover_profiles = (0..8).map(|i| make_prof(&format!("d{i}"), 6)).collect();
    st.discover_idx = 0;
    st.card_page = 2;

    let d_view = render_view(&st, &cfg, 1_900_000_000_000);
    assert!(d_view.remote_assets.len() <= 24);
    assert_eq!(d_view.page, 2);
    assert_eq!(d_view.total_pages, 6);
    // Expected prefetch order: d0_{3,4,5,0,1}, d{1..=6}_0, d{1..=4}_1 -> 15 prefetches + 1 visible = 16
    let expected_d_prefetch: Vec<String> = vec![
        opt_url("d0", 3),
        opt_url("d0", 4),
        opt_url("d0", 5),
        opt_url("d0", 0),
        opt_url("d0", 1),
        opt_url("d1", 0),
        opt_url("d2", 0),
        opt_url("d3", 0),
        opt_url("d4", 0),
        opt_url("d5", 0),
        opt_url("d6", 0),
        opt_url("d1", 1),
        opt_url("d2", 1),
        opt_url("d3", 1),
        opt_url("d4", 1),
    ];
    for (slot, want) in expected_d_prefetch.iter().enumerate() {
        assert_eq!(
            d_view.remote_assets.get(&format!("__prefetch__{slot}")),
            Some(want),
            "discover prefetch slot {slot} mismatch"
        );
    }
    assert!(d_view
        .remote_assets
        .values()
        .all(|u| u.contains("/w_520,q_70/")));

    // 2. Standouts deck: 10 profiles with 6 photos each, starting at standout_idx = 3 -> caps at 20 prefetch + 1 visible = 21
    st.screen = Screen::Standouts;
    st.standout_detail_open = false;
    st.standouts = (0..10).map(|i| make_prof(&format!("s{i}"), 6)).collect();
    st.standout_idx = 3;

    let sd_view = render_view(&st, &cfg, 1_900_000_000_000);
    let sd_prefetches = sd_view
        .remote_assets
        .keys()
        .filter(|k| k.starts_with("__prefetch__"))
        .count();
    assert_eq!(sd_prefetches, 20);
    assert_eq!(sd_view.remote_assets.len(), 21);
    let expected_sd: Vec<String> = vec![
        // All remaining photos of current standout s3
        opt_url("s3", 1),
        opt_url("s3", 2),
        opt_url("s3", 3),
        opt_url("s3", 4),
        opt_url("s3", 5),
        // photos[0] of all other standouts wrapping around from 4
        opt_url("s4", 0),
        opt_url("s5", 0),
        opt_url("s6", 0),
        opt_url("s7", 0),
        opt_url("s8", 0),
        opt_url("s9", 0),
        opt_url("s0", 0),
        opt_url("s1", 0),
        opt_url("s2", 0),
        // photos[1] of next standouts filling up to 20 prefetch slots
        opt_url("s4", 1),
        opt_url("s5", 1),
        opt_url("s6", 1),
        opt_url("s7", 1),
        opt_url("s8", 1),
        opt_url("s9", 1),
    ];
    for (slot, want) in expected_sd.iter().enumerate() {
        assert_eq!(
            sd_view.remote_assets.get(&format!("__prefetch__{slot}")),
            Some(want),
            "standouts deck prefetch slot {slot} mismatch"
        );
    }

    // 3. Standouts expanded full profile on page 1: prefetches s3_{2,3,4,5,0} then wrap-around s4..s2 primaries
    st.standout_detail_open = true;
    st.standout_card_page = 1;
    let se_view = render_view(&st, &cfg, 1_900_000_000_000);
    let se_prefetches = se_view
        .remote_assets
        .keys()
        .filter(|k| k.starts_with("__prefetch__"))
        .count();
    assert_eq!(se_prefetches, 20);
    assert_eq!(se_view.remote_assets.len(), 21);
    assert_eq!(se_view.remote_assets.get("__prefetch__0"), Some(&opt_url("s3", 2)));
    assert_eq!(se_view.remote_assets.get("__prefetch__4"), Some(&opt_url("s3", 0)));
    assert_eq!(se_view.remote_assets.get("__prefetch__5"), Some(&opt_url("s4", 0)));
    assert_eq!(se_view.remote_assets.get("__prefetch__13"), Some(&opt_url("s2", 0)));

    // 4. Matches: 25 matches -> 5 visible + 19 prefetches = 24 total asset budget
    st.standout_detail_open = false;
    st.screen = Screen::Matches;
    st.matches_page = 0;
    st.matches = (0..25)
        .map(|i| MatchChannel {
            channel_url: format!("ch_{i}"),
            peer_id: format!("m{i}"),
            peer_name: format!("M{i}"),
            peer_photo_url: raw_url(&format!("m{i}"), 0),
            last_message_at_ms: 1_900_000_000_000 - (i as i64) * 1000,
            your_turn: i < 10,
            ..Default::default()
        })
        .collect();
    let m_view = render_view(&st, &cfg, 1_900_000_000_000);
    assert_eq!(m_view.remote_assets.len(), 24);
    assert_eq!(
        m_view
            .remote_assets
            .keys()
            .filter(|k| k.starts_with("__prefetch__"))
            .count(),
        19
    );
    assert!(m_view
        .remote_assets
        .values()
        .all(|u| u.contains("/w_520,q_70/")));
}

#[test]
fn standouts_full_profile_open_close_swipe_and_rose_plus_likes_swipe() {
    setup_mock();
    configure_signed_in_secrets();

    mock_host::set_http_handler(|req: &HttpReq| {
        let url = req.url.as_str();
        let method = req.method.as_str();
        if method == "POST" && url.ends_with("/prompts") {
            return ok_json(json!({ "prompts": [{ "id": "p_1", "prompt": "Simple pleasures" }] }));
        }
        if method == "GET" && url.ends_with("/likelimit") {
            return ok_json(json!({ "likes": 8, "superlikes": 3 }));
        }
        if method == "POST" && url.ends_with("/rec/v2") {
            return ok_json(json!({ "feeds": [] }));
        }
        if method == "GET" && url.ends_with("/standouts/v3") {
            return ok_json(json!({
                "standouts": [
                    { "subjectId": "st0", "ratingToken": "rt-st0", "origin": "standouts", "reason": "Popular prompt" },
                    { "subjectId": "st1", "ratingToken": "rt-st1", "origin": "standouts", "reason": "Great photos" },
                    { "subjectId": "st2", "ratingToken": "rt-st2", "origin": "standouts", "reason": "Top pick" }
                ]
            }));
        }
        if method == "GET" && url.ends_with("/like/v2") {
            return ok_json(json!({
                "likes": [
                    { "subjectId": "lk0", "rating": { "ratingId": "r0", "ratingToken": "rt-lk0" } },
                    { "subjectId": "lk1", "rating": { "ratingId": "r1", "ratingToken": "rt-lk1" } }
                ]
            }));
        }
        if method == "GET" && url.contains("/user/v3/public?ids=") {
            return ok_json(json!([
                { "userId": "st0", "profile": { "firstName": "Quinn", "age": 28, "location": { "name": "SoHo" }, "selfieVerified": true } },
                { "userId": "st1", "profile": { "firstName": "Rowan", "age": 29, "location": { "name": "Chelsea" } } },
                { "userId": "st2", "profile": { "firstName": "Iris", "age": 27, "location": { "name": "Brooklyn" } } },
                { "userId": "lk0", "profile": { "firstName": "Sage", "age": 26 } },
                { "userId": "lk1", "profile": { "firstName": "Nora", "age": 30 } }
            ]));
        }
        if method == "GET" && url.contains("/content/v2/public?ids=") {
            return ok_json(json!([
                {
                    "userId": "st0",
                    "content": {
                        "photos": [
                            { "url": "https://media.hingenexus.com/image/upload/v1/st0_0.jpg", "contentId": "p0" },
                            { "url": "https://media.hingenexus.com/image/upload/v1/st0_1.jpg", "contentId": "p1" },
                            { "url": "https://media.hingenexus.com/image/upload/v1/st0_2.jpg", "contentId": "p2" },
                            { "url": "https://media.hingenexus.com/image/upload/v1/st0_3.jpg", "contentId": "p3" }
                        ],
                        "answers": [
                            { "contentId": "a0", "promptId": "p_1", "answer": "Morning walks" },
                            { "contentId": "a1", "promptId": "p_1", "answer": "Vinyl records" }
                        ]
                    }
                },
                {
                    "userId": "st1",
                    "content": {
                        "photos": [
                            { "url": "https://media.hingenexus.com/image/upload/v1/st1_0.jpg", "contentId": "q0" },
                            { "url": "https://media.hingenexus.com/image/upload/v1/st1_1.jpg", "contentId": "q1" },
                            { "url": "https://media.hingenexus.com/image/upload/v1/st1_2.jpg", "contentId": "q2" }
                        ],
                        "answers": [
                            { "contentId": "b0", "promptId": "p_1", "answer": "Fresh espresso" },
                            { "contentId": "b1", "promptId": "p_1", "answer": "Paperbacks" },
                            { "contentId": "b2", "promptId": "p_1", "answer": "Weekend trains" }
                        ]
                    }
                },
                {
                    "userId": "st2",
                    "content": {
                        "photos": [{ "url": "https://media.hingenexus.com/image/upload/v1/st2_0.jpg", "contentId": "z0" }],
                        "answers": [{ "contentId": "c0", "promptId": "p_1", "answer": "Rainy bookstores" }]
                    }
                },
                {
                    "userId": "lk0",
                    "content": {
                        "photos": [{ "url": "https://media.hingenexus.com/image/upload/v1/lk0_0.jpg", "contentId": "l0" }],
                        "answers": []
                    }
                },
                {
                    "userId": "lk1",
                    "content": {
                        "photos": [{ "url": "https://media.hingenexus.com/image/upload/v1/lk1_0.jpg", "contentId": "l1" }],
                        "answers": []
                    }
                }
            ]));
        }
        if method == "POST" && url.ends_with("/rate/v2/initiate") {
            return ok_json(json!({ "matched": false }));
        }
        ok_json(json!({}))
    });

    let _ = dispatch_event(PluginEvent::Init);

    // 1. Open Standouts deck -> total_pages == standouts.len() (3), page == 0
    let deck_v = audit_view_json(
        "standouts_deck_open",
        &dispatch_event(PluginEvent::Action { id: "tab:standouts".into() }),
    );
    assert_eq!(deck_v["page"].as_u64(), Some(0));
    assert_eq!(deck_v["total_pages"].as_u64(), Some(3));
    let deck_cmds = deck_v["canvas"]["commands"].as_array().unwrap();
    let open_hits = deck_cmds
        .iter()
        .filter(|c| c["op"] == "hit_region" && c["id"] == "standouts:open_profile")
        .count();
    assert_eq!(open_hits, 3, "portrait, header, and View Full Profile button must open profile");

    // Lock session value to confirm read-only navigation never rewrites KV_SESSION_KEY
    let cur_session = crate::kv_get(KV_SESSION_KEY).unwrap();
    let spaced_session = format!(" {cur_session} ");
    crate::kv_set(KV_SESSION_KEY, &spaced_session);
    reset_cached_state();
    let req_count_before_nav = mock_host::RECORDED_REQS.with(|r| r.borrow().len());

    // 2. Swipe through Standouts deck via PageChange
    let deck_p1 = audit_view_json(
        "standouts_deck_swipe_1",
        &dispatch_event(PluginEvent::PageChange { page: 1 }),
    );
    assert_eq!(deck_p1["page"].as_u64(), Some(1));
    assert_eq!(deck_p1["total_pages"].as_u64(), Some(3));
    assert!(std::str::from_utf8(&serde_json::to_vec(&deck_p1).unwrap())
        .unwrap()
        .contains("Rowan"));

    // 3. Open full profile on Rowan (3 photos, 3 prompts -> total_pages == 3)
    let full_0 = audit_view_json(
        "standouts_full_open",
        &dispatch_event(PluginEvent::Action { id: "standouts:open_profile".into() }),
    );
    assert_eq!(full_0["page"].as_u64(), Some(0));
    assert_eq!(full_0["total_pages"].as_u64(), Some(3));
    let full_0_cmds = full_0["canvas"]["commands"].as_array().unwrap();
    assert!(full_0_cmds.iter().any(|c| c["op"] == "hit_region" && c["id"] == "standouts:close_profile"));
    assert!(full_0_cmds.iter().any(|c| c["op"] == "hit_region" && c["id"] == "standouts:rose"));
    assert!(full_0_cmds.iter().any(|c| c["op"] == "hit_region" && c["id"] == "standouts:page_next"));

    // 4. Swipe through photos/prompts inside Rowan's full profile
    let full_2 = audit_view_json(
        "standouts_full_swipe_2",
        &dispatch_event(PluginEvent::PageChange { page: 2 }),
    );
    assert_eq!(full_2["page"].as_u64(), Some(2));
    assert_eq!(full_2["total_pages"].as_u64(), Some(3));

    let full_1 = audit_view_json(
        "standouts_full_page_prev",
        &dispatch_event(PluginEvent::Action { id: "standouts:page_prev".into() }),
    );
    assert_eq!(full_1["page"].as_u64(), Some(1));

    let full_2_btn = audit_view_json(
        "standouts_full_page_next",
        &dispatch_event(PluginEvent::Action { id: "standouts:page_next".into() }),
    );
    assert_eq!(full_2_btn["page"].as_u64(), Some(2));

    // Close back to deck
    let back_deck = audit_view_json(
        "standouts_full_close",
        &dispatch_event(PluginEvent::Action { id: "standouts:close_profile".into() }),
    );
    assert_eq!(back_deck["page"].as_u64(), Some(1));
    assert_eq!(back_deck["total_pages"].as_u64(), Some(3));

    // Verify zero HTTP requests and zero KV_SESSION_KEY rewrites during navigation
    assert_eq!(
        mock_host::RECORDED_REQS.with(|r| r.borrow().len()),
        req_count_before_nav
    );
    assert_eq!(crate::kv_get(KV_SESSION_KEY).as_deref(), Some(spaced_session.as_str()));

    // 5. Open profile again, go to page 1, and send Rose on Rowan's page 1 prompt
    let _ = dispatch_event(PluginEvent::Action { id: "standouts:open_profile".into() });
    let _ = dispatch_event(PluginEvent::PageChange { page: 1 });
    let rose_comp = audit_view_json(
        "standouts_full_rose_composer",
        &dispatch_event(PluginEvent::Action { id: "standouts:rose".into() }),
    );
    assert!(std::str::from_utf8(&serde_json::to_vec(&rose_comp).unwrap())
        .unwrap()
        .contains("Paperbacks"));
    let after_rose = audit_view_json(
        "standouts_full_rose_sent",
        &dispatch_event(PluginEvent::Action { id: "composer:send".into() }),
    );
    // Returns cleanly to Standouts deck with Rowan removed (2 left)
    assert_eq!(after_rose["total_pages"].as_u64(), Some(2));
    mock_host::RECORDED_REQS.with(|r| {
        let reqs = r.borrow();
        let rate = reqs
            .iter()
            .rev()
            .find(|q| q.url.ends_with("/rate/v2/initiate"))
            .expect("expected rose rate request");
        let body: Value = serde_json::from_str(rate.body.as_deref().unwrap()).unwrap();
        assert_eq!(body["subjectId"].as_str(), Some("st1"));
        assert_eq!(body["initiatedWith"].as_str(), Some("superlike"));
        assert_eq!(body["content"]["prompt"]["answer"].as_str(), Some("Paperbacks"));
    });

    // 6. Likes You swiping via PageChange
    let likes_0 = audit_view_json(
        "likes_deck_0",
        &dispatch_event(PluginEvent::Action { id: "tab:likes".into() }),
    );
    assert_eq!(likes_0["page"].as_u64(), Some(0));
    assert_eq!(likes_0["total_pages"].as_u64(), Some(2));
    let likes_1 = audit_view_json(
        "likes_deck_swipe_1",
        &dispatch_event(PluginEvent::PageChange { page: 1 }),
    );
    assert_eq!(likes_1["page"].as_u64(), Some(1));
    assert_eq!(likes_1["total_pages"].as_u64(), Some(2));
    assert!(std::str::from_utf8(&serde_json::to_vec(&likes_1).unwrap())
        .unwrap()
        .contains("Nora"));
}

#[test]
fn full_ux_qa_all_5_tabs_swipe_open_close_actions_and_prefetch() {
    setup_mock();
    configure_signed_in_secrets();

    let assert_all_media_optimized = |label: &str, v: &Value| {
        if let Some(ra) = v.get("remote_assets").and_then(Value::as_object) {
            assert!(ra.len() <= 24, "{label}: remote_assets len {} > 24", ra.len());
            for (k, url_v) in ra {
                let u = url_v.as_str().unwrap_or("");
                if u.starts_with("https://media.hingenexus.com/image/upload/") {
                    assert!(
                        u.contains("/w_520,q_70/"),
                        "{label}: asset {k} missing w_520,q_70 transform: {u}"
                    );
                }
            }
        }
    };

    let hydrated_l2 = Rc::new(Cell::new(false));
    let hl2 = hydrated_l2.clone();

    mock_host::set_http_handler(move |req: &HttpReq| {
        let url = req.url.as_str();
        let method = req.method.as_str();
        if method == "POST" && url.ends_with("/prompts") {
            return ok_json(json!({ "prompts": [{ "id": "p_1", "prompt": "Simple pleasures" }] }));
        }
        if method == "GET" && url.ends_with("/likelimit") {
            return ok_json(json!({ "likes": 8, "superlikes": 3 }));
        }
        if method == "POST" && url.ends_with("/rec/v2") {
            return ok_json(json!({
                "feeds": [{
                    "origin": "compatibles",
                    "subjects": [
                        { "subjectId": "d0", "ratingToken": "rt-d0" },
                        { "subjectId": "d1", "ratingToken": "rt-d1" }
                    ]
                }]
            }));
        }
        if method == "GET" && url.ends_with("/standouts/v3") {
            return ok_json(json!({
                "standouts": [
                    { "subjectId": "s0", "ratingToken": "rt-s0", "reason": "Popular prompt" },
                    { "subjectId": "s1", "ratingToken": "rt-s1", "reason": "Great photos" }
                ]
            }));
        }
        if method == "GET" && url.ends_with("/like/v2") {
            // Return 3 likes; only first 2 come back hydrated initially to test on-demand hydration of l2
            return ok_json(json!({
                "likes": [
                    {
                        "subjectId": "l0",
                        "rating": {
                            "ratingId": "rl0", "ratingToken": "rt-l0", "initiatedWith": "superlike",
                            "created": "2026-12-19T10:00:00Z",
                            "content": { "comment": "Loved your bookstore note!", "prompt": { "promptId": "p_1", "answer": "Rainy bookstores" } }
                        }
                    },
                    {
                        "subjectId": "l1",
                        "rating": {
                            "ratingId": "rl1", "ratingToken": "rt-l1",
                            "created": "2026-12-19T11:00:00Z",
                            "content": { "comment": "Great espresso shot" }
                        }
                    },
                    {
                        "subjectId": "l2",
                        "rating": {
                            "ratingId": "rl2", "ratingToken": "rt-l2",
                            "created": "2026-12-19T12:00:00Z",
                            "content": { "comment": "Fellow hiker!" }
                        }
                    }
                ]
            }));
        }
        if method == "GET" && url.contains("/user/v3/public?ids=") {
            if url.contains("ids=l2") {
                hl2.set(true);
                return ok_json(json!([
                    { "userId": "l2", "profile": { "firstName": "Tessa", "age": 29, "location": { "name": "DUMBO" } } }
                ]));
            }
            return ok_json(json!([
                { "userId": "d0", "profile": { "firstName": "Avery", "age": 28, "selfieVerified": true } },
                { "userId": "d1", "profile": { "firstName": "Jordan", "age": 30 } },
                { "userId": "s0", "profile": { "firstName": "Quinn", "age": 27, "selfieVerified": true } },
                { "userId": "s1", "profile": { "firstName": "Rowan", "age": 29 } },
                { "userId": "l0", "profile": { "firstName": "Sage", "age": 26, "selfieVerified": true, "location": { "name": "Park Slope" } } },
                { "userId": "l1", "profile": { "firstName": "Nora", "age": 31, "location": { "name": "West Village" } } }
            ]));
        }
        if method == "GET" && url.contains("/content/v2/public?ids=") {
            if url.contains("ids=l2") {
                return ok_json(json!([{
                    "userId": "l2",
                    "content": {
                        "photos": [
                            { "url": "https://media.hingenexus.com/image/upload/v1/l2_0.jpg", "contentId": "l2p0" },
                            { "url": "https://media.hingenexus.com/image/upload/v1/l2_1.jpg", "contentId": "l2p1" }
                        ],
                        "answers": [{ "contentId": "l2a0", "promptId": "p_1", "answer": "Trail sunrise coffee" }]
                    }
                }]));
            }
            return ok_json(json!([
                {
                    "userId": "d0",
                    "content": {
                        "photos": [
                            { "url": "https://media.hingenexus.com/image/upload/v1/d0_0.jpg" },
                            { "url": "https://media.hingenexus.com/image/upload/v1/d0_1.jpg" }
                        ],
                        "answers": [
                            { "promptId": "p_1", "answer": "First" },
                            { "promptId": "p_1", "answer": "Second" }
                        ],
                        "promptPolls": [{ "id": "dp1", "question": "Sunday?", "options": ["Books", "Tea", "Walk"] }]
                    }
                },
                {
                    "userId": "d1",
                    "content": {
                        "photos": [{ "url": "https://media.hingenexus.com/image/upload/v1/d1_0.jpg" }],
                        "answers": [{ "promptId": "p_1", "answer": "Music" }]
                    }
                },
                {
                    "userId": "s0",
                    "content": {
                        "photos": [
                            { "url": "https://media.hingenexus.com/image/upload/v1/s0_0.jpg" },
                            { "url": "https://media.hingenexus.com/image/upload/v1/s0_1.jpg" },
                            { "url": "https://media.hingenexus.com/image/upload/v1/s0_2.jpg" }
                        ],
                        "answers": [{ "promptId": "p_1", "answer": "Maps" }],
                        "voicePrompts": [{ "id": "vp1", "question": "Story", "transcript": "A quiet train ride." }]
                    }
                },
                {
                    "userId": "s1",
                    "content": {
                        "photos": [
                            { "url": "https://media.hingenexus.com/image/upload/v1/s1_0.jpg" },
                            { "url": "https://media.hingenexus.com/image/upload/v1/s1_1.jpg" }
                        ],
                        "answers": [
                            { "promptId": "p_1", "answer": "Jazz" },
                            { "promptId": "p_1", "answer": "Poetry" }
                        ],
                        "promptPolls": [{ "id": "sp1", "question": "Pick one", "options": ["Film", "Opera"] }]
                    }
                },
                {
                    "userId": "l0",
                    "content": {
                        "photos": [
                            { "url": "https://media.hingenexus.com/image/upload/v1/l0_0.jpg" },
                            { "url": "https://media.hingenexus.com/image/upload/v1/l0_1.jpg" },
                            { "url": "https://media.hingenexus.com/image/upload/v1/l0_2.jpg" }
                        ],
                        "answers": [
                            { "promptId": "p_1", "answer": "Sourdough" },
                            { "promptId": "p_1", "answer": "Bookshops" }
                        ],
                        "promptPolls": [{ "id": "lp1", "question": "First date", "options": ["Coffee", "Gallery", "Walk"] }]
                    }
                },
                {
                    "userId": "l1",
                    "content": {
                        "photos": [
                            { "url": "https://media.hingenexus.com/image/upload/v1/l1_0.jpg" },
                            { "url": "https://media.hingenexus.com/image/upload/v1/l1_1.jpg" }
                        ],
                        "answers": [{ "promptId": "p_1", "answer": "Vinyl" }]
                    }
                }
            ]));
        }
        if method == "POST" && url.ends_with("/rate/v2/initiate") {
            return ok_json(json!({ "matched": false }));
        }
        if method == "POST" && url.ends_with("/rate/v2/respond") {
            return ok_json(json!({ "matched": true }));
        }
        if method == "GET" && url.ends_with("/connection/v2") {
            let conns: Vec<Value> = (0..8)
                .map(|i| json!({ "initiatorId": format!("m{i}"), "subjectId": format!("m{i}"), "created": "2026-12-19T09:00:00Z" }))
                .collect();
            return ok_json(json!({ "connections": conns }));
        }
        if method == "GET" && url.contains("/my_group_channels") {
            let chs: Vec<Value> = (0..8)
                .map(|i| json!({
                    "channel_url": format!("ch_qa_{i}"),
                    "members": [
                        { "user_id": TEST_SELF_ID },
                        { "user_id": format!("m{i}"), "nickname": format!("Match{i}"), "profile_url": format!("https://media.hingenexus.com/image/upload/v1/m{i}.jpg") }
                    ],
                    "last_message": { "message_id": 100 + i, "message": format!("Hi {i}"), "created_at": 1735000000000i64 + i as i64 * 1000, "user": { "user_id": format!("m{i}") } }
                }))
                .collect();
            return ok_json(json!({ "channels": chs }));
        }
        if method == "GET" && url.contains("/group_channels/") && url.contains("/messages") {
            let msgs: Vec<Value> = (0..9)
                .map(|i| json!({
                    "message_id": 200 + i,
                    "message": format!("Msg {i}"),
                    "created_at": 1735000000000i64 + i as i64 * 1000,
                    "user": { "user_id": if i % 2 == 0 { "m0" } else { TEST_SELF_ID } }
                }))
                .collect();
            return ok_json(json!({ "messages": msgs }));
        }
        if method == "POST" && url.ends_with("/message/send") {
            return ok_json(json!({ "messageId": "sent-qa-1" }));
        }
        if method == "GET" && url.ends_with("/user/v3") {
            return ok_json(json!({ "userId": TEST_SELF_ID, "profile": { "firstName": "Taylor", "age": 29 } }));
        }
        if method == "GET" && url.ends_with("/content/v2") {
            // Only 2 answers -> Prompt 3 must NOT render a dead Edit button!
            return ok_json(json!({
                "content": {
                    "photos": [{ "url": "https://media.hingenexus.com/image/upload/v1/self.jpg" }],
                    "answers": [
                        { "contentId": "a0", "promptId": "p_1", "answer": "One" },
                        { "contentId": "a1", "promptId": "p_1", "answer": "Two" }
                    ]
                }
            }));
        }
        ok_json(json!({}))
    });

    // 1. Discover: 2 photos, 2 answers + 1 poll -> 3 reachable pages!
    let disc_0 = audit_view_json("qa_disc_0", &dispatch_event(PluginEvent::Init));
    assert_all_media_optimized("qa_disc_0", &disc_0);
    assert_eq!(disc_0["total_pages"].as_u64(), Some(3));
    let disc_2 = audit_view_json("qa_disc_2", &dispatch_event(PluginEvent::PageChange { page: 2 }));
    assert_eq!(disc_2["page"].as_u64(), Some(2));
    assert!(serde_json::to_string(&disc_2).unwrap().contains("PROMPT POLL"));
    let _ = dispatch_event(PluginEvent::Action { id: "discover:skip".into() });

    // 2. Standouts: deck swipe + open full profile + swipe all pages (including voice prompt) + close
    let st_deck = audit_view_json("qa_standouts_deck", &dispatch_event(PluginEvent::Action { id: "tab:standouts".into() }));
    assert_all_media_optimized("qa_standouts_deck", &st_deck);
    assert_eq!(st_deck["total_pages"].as_u64(), Some(2));
    let st_open = audit_view_json("qa_standouts_full_0", &dispatch_event(PluginEvent::Action { id: "standouts:open_profile".into() }));
    assert_all_media_optimized("qa_standouts_full_0", &st_open);
    assert_eq!(st_open["total_pages"].as_u64(), Some(3));
    let st_p1 = audit_view_json("qa_standouts_full_1", &dispatch_event(PluginEvent::PageChange { page: 1 }));
    assert_eq!(st_p1["page"].as_u64(), Some(1));
    assert!(serde_json::to_string(&st_p1).unwrap().contains("VOICE / VIDEO PROMPT"));
    let st_close = audit_view_json("qa_standouts_close", &dispatch_event(PluginEvent::Action { id: "standouts:close_profile".into() }));
    assert_eq!(st_close["total_pages"].as_u64(), Some(2));

    // 3. Likes You: deck swipe + prefetch order + open full profile + swipe photos/prompts/poll + pass + on-demand hydrate l2 + match
    let lk_deck = audit_view_json("qa_likes_deck", &dispatch_event(PluginEvent::Action { id: "tab:likes".into() }));
    assert_all_media_optimized("qa_likes_deck", &lk_deck);
    assert_eq!(lk_deck["total_pages"].as_u64(), Some(3));
    let lk_cmds = lk_deck["canvas"]["commands"].as_array().unwrap();
    assert_eq!(
        lk_cmds.iter().filter(|c| c["op"] == "hit_region" && c["id"] == "likes:open_profile").count(),
        3,
        "portrait, header, and View Full Profile button must all trigger likes:open_profile"
    );
    assert!(lk_cmds.iter().any(|c| c["op"] == "hit_region" && c["id"] == "likes:match"));
    assert!(lk_cmds.iter().any(|c| c["op"] == "hit_region" && c["id"] == "likes:pass"));
    assert_eq!(
        lk_deck["remote_assets"]["__prefetch__0"].as_str(),
        Some("https://media.hingenexus.com/image/upload/w_520,q_70/v1/l0_1.jpg")
    );
    assert_eq!(
        lk_deck["remote_assets"]["__prefetch__1"].as_str(),
        Some("https://media.hingenexus.com/image/upload/w_520,q_70/v1/l0_2.jpg")
    );
    assert_eq!(
        lk_deck["remote_assets"]["__prefetch__2"].as_str(),
        Some("https://media.hingenexus.com/image/upload/w_520,q_70/v1/l1_0.jpg")
    );

    // Open l0 full profile (3 photos, 2 answers + 1 poll -> total_pages == 3)
    let lk_full_0 = audit_view_json("qa_likes_full_0", &dispatch_event(PluginEvent::Action { id: "likes:open_profile".into() }));
    assert_all_media_optimized("qa_likes_full_0", &lk_full_0);
    assert_eq!(lk_full_0["total_pages"].as_u64(), Some(3));
    let lk_full_0_str = serde_json::to_string(&lk_full_0).unwrap();
    assert!(lk_full_0_str.contains("Loved your bookstore note!"));
    assert!(lk_full_0["canvas"]["commands"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["op"] == "hit_region" && c["id"] == "likes:close_profile"));
    assert!(!lk_full_0_str.contains("discover:like:"));
    assert!(!lk_full_0_str.contains("standouts:like:"));

    let lk_full_2 = audit_view_json("qa_likes_full_2", &dispatch_event(PluginEvent::PageChange { page: 2 }));
    assert_eq!(lk_full_2["page"].as_u64(), Some(2));
    assert!(serde_json::to_string(&lk_full_2).unwrap().contains("PROMPT POLL"));
    let lk_full_1 = audit_view_json("qa_likes_full_1", &dispatch_event(PluginEvent::Action { id: "likes:page_prev".into() }));
    assert_eq!(lk_full_1["page"].as_u64(), Some(1));
    let lk_full_2b = audit_view_json("qa_likes_full_2b", &dispatch_event(PluginEvent::Action { id: "likes:page_next".into() }));
    assert_eq!(lk_full_2b["page"].as_u64(), Some(2));

    // Pass from inside l0 full profile -> returns cleanly to deck (2 left)
    let lk_after_pass = audit_view_json("qa_likes_after_pass", &dispatch_event(PluginEvent::Action { id: "likes:pass".into() }));
    assert_eq!(lk_after_pass["total_pages"].as_u64(), Some(2));

    // Swipe deck to l2 (initially unhydrated), open full profile -> triggers on-demand hydration!
    let _ = dispatch_event(PluginEvent::PageChange { page: 1 });
    let lk_l2_full = audit_view_json("qa_likes_l2_hydrated", &dispatch_event(PluginEvent::Action { id: "likes:open_profile".into() }));
    assert!(hydrated_l2.get(), "opening unhydrated like must hydrate full PublicProfile");
    assert_eq!(lk_l2_full["total_pages"].as_u64(), Some(2));
    assert!(serde_json::to_string(&lk_l2_full).unwrap().contains("Tessa"));
    let _ = dispatch_event(PluginEvent::Action { id: "likes:close_profile".into() });

    // 4. Matches: 8 matches -> 2 pages, swipe page 0 -> 1 -> 0, open chat
    let m0 = audit_view_json("qa_matches_0", &dispatch_event(PluginEvent::Action { id: "tab:matches".into() }));
    assert_all_media_optimized("qa_matches_0", &m0);
    assert_eq!(m0["page"].as_u64(), Some(0));
    assert_eq!(m0["total_pages"].as_u64(), Some(2));
    let m1 = audit_view_json("qa_matches_1", &dispatch_event(PluginEvent::PageChange { page: 1 }));
    assert_eq!(m1["page"].as_u64(), Some(1));
    let _ = dispatch_event(PluginEvent::PageChange { page: 0 });

    // 5. Chat: 9 messages -> 2 pages, swipe older/newer, send message, back to matches
    let c0 = audit_view_json("qa_chat_0", &dispatch_event(PluginEvent::Action { id: "matches:open:ch_qa_0".into() }));
    assert_all_media_optimized("qa_chat_0", &c0);
    assert_eq!(c0["page"].as_u64(), Some(0));
    assert_eq!(c0["total_pages"].as_u64(), Some(2));
    let c1 = audit_view_json("qa_chat_1", &dispatch_event(PluginEvent::PageChange { page: 1 }));
    assert_eq!(c1["page"].as_u64(), Some(1));
    let c0_back = audit_view_json("qa_chat_newer", &dispatch_event(PluginEvent::Action { id: "chat:page:next".into() }));
    assert_eq!(c0_back["page"].as_u64(), Some(0));
    audit_view_json("qa_chat_send", &dispatch_event(PluginEvent::SearchSubmit { query: "Hello!".into() }));
    audit_view_json("qa_chat_back", &dispatch_event(PluginEvent::Action { id: "chat:back".into() }));

    // 6. Profile: with only 2 saved answers, prompt:2 Edit button must NOT be rendered
    let prof_v = audit_view_json("qa_profile", &dispatch_event(PluginEvent::Action { id: "tab:profile".into() }));
    let prof_cmds = prof_v["canvas"]["commands"].as_array().unwrap();
    assert!(prof_cmds.iter().any(|c| c["op"] == "hit_region" && c["id"] == "profile:edit:prompt:0"));
    assert!(prof_cmds.iter().any(|c| c["op"] == "hit_region" && c["id"] == "profile:edit:prompt:1"));
    assert!(!prof_cmds.iter().any(|c| c["op"] == "hit_region" && c["id"] == "profile:edit:prompt:2"));
}

#[test]
fn slim_model_serialization_omits_defaults_and_round_trips() {
    let minimal_profile = PublicProfile {
        subject_id: "u1".into(),
        ..Default::default()
    };
    let min_json = serde_json::to_string(&minimal_profile).unwrap();
    assert_eq!(min_json, r#"{"subject_id":"u1"}"#);
    assert_eq!(
        serde_json::from_str::<PublicProfile>(&min_json).unwrap(),
        minimal_profile
    );

    let full_profile = PublicProfile {
        subject_id: "u2".into(),
        rating_token: "rt".into(),
        origin: "compatibles".into(),
        first_name: "Maya".into(),
        age: 29,
        height_cm: Some(170),
        height_display: "5'7\"".into(),
        location: "Brooklyn".into(),
        hometown: "Portland".into(),
        job_title: "Editor".into(),
        work: "Press".into(),
        school: "Reed".into(),
        dating_intention: "Long-term".into(),
        drinking: "Sometimes".into(),
        smoking: "No".into(),
        religion: "None".into(),
        politics: "Moderate".into(),
        selfie_verified: true,
        photos: vec![
            PhotoAsset {
                url: "https://media.hingenexus.com/a.jpg".into(),
                ..Default::default()
            },
            PhotoAsset {
                url: "https://media.hingenexus.com/b.jpg".into(),
                content_id: "c1".into(),
                cdn_id: "cdn1".into(),
                caption: "Park".into(),
                prompt_id: "pr1".into(),
                prompt_text: "Favorite spot".into(),
                selfie_verified: true,
                bounding_box: Some(BoundingBox {
                    top_left: Some(Coordinate { x: 0.1, y: 0.2 }),
                    bottom_right: Some(Coordinate { x: 0.9, y: 0.8 }),
                }),
                location: "NYC".into(),
            },
        ],
        answers: vec![PromptAnswer {
            content_id: "a1".into(),
            prompt_id: "q1".into(),
            question: "Q".into(),
            answer: "A".into(),
        }],
        extras: vec![VideoOrVoicePrompt {
            id: "e1".into(),
            prompt_id: "ep1".into(),
            question: "Voice".into(),
            url: "https://example.com/v.mp3".into(),
            transcript: "Hi".into(),
            is_poll: true,
            poll_options: vec!["Tea".into(), "Coffee".into()],
        }],
        is_standout: true,
        standout_reason: "Great prompt".into(),
    };
    let full_json = serde_json::to_string(&full_profile).unwrap();
    assert_eq!(
        serde_json::from_str::<PublicProfile>(&full_json).unwrap(),
        full_profile
    );

    let minimal_photo_json = serde_json::to_string(&full_profile.photos[0]).unwrap();
    assert_eq!(
        minimal_photo_json,
        r#"{"url":"https://media.hingenexus.com/a.jpg"}"#
    );

    let minimal_like = IncomingLike {
        subject_id: "l1".into(),
        ..Default::default()
    };
    let like_json = serde_json::to_string(&minimal_like).unwrap();
    assert_eq!(like_json, r#"{"subject_id":"l1"}"#);
    assert_eq!(
        serde_json::from_str::<IncomingLike>(&like_json).unwrap(),
        minimal_like
    );

    let minimal_match = MatchChannel {
        channel_url: "ch1".into(),
        peer_id: "p1".into(),
        ..Default::default()
    };
    let match_json = serde_json::to_string(&minimal_match).unwrap();
    assert_eq!(match_json, r#"{"channel_url":"ch1","peer_id":"p1"}"#);
    assert_eq!(
        serde_json::from_str::<MatchChannel>(&match_json).unwrap(),
        minimal_match
    );

    let full_match = MatchChannel {
        channel_url: "ch2".into(),
        peer_id: "p2".into(),
        peer_name: "Sam".into(),
        peer_age: 30,
        peer_photo_url: "https://media.hingenexus.com/p2.jpg".into(),
        peer_location: "Manhattan".into(),
        initiator_id: "p2".into(),
        match_note: "Hello".into(),
        last_message: "Hey!".into(),
        last_sender_id: "p2".into(),
        last_message_at_ms: 1_700_000_000_000,
        your_turn: true,
        unread_count: 2,
    };
    let full_match_json = serde_json::to_string(&full_match).unwrap();
    assert_eq!(
        serde_json::from_str::<MatchChannel>(&full_match_json).unwrap(),
        full_match
    );

    let minimal_extra = VideoOrVoicePrompt::default();
    assert_eq!(serde_json::to_string(&minimal_extra).unwrap(), "{}");
    let minimal_answer = PromptAnswer::default();
    assert_eq!(serde_json::to_string(&minimal_answer).unwrap(), "{}");
}

#[test]
fn state_bounds_cap_discover_at_12_skips_redundant_session_save_and_caches_like_limit() {
    setup_mock();
    configure_signed_in_secrets();
    install_full_hinge_mock(false, false);

    // 1. Initial load fetches /likelimit once
    let _ = dispatch_event(PluginEvent::Init);
    let limit_calls_after_init = mock_host::RECORDED_REQS.with(|r| {
        r.borrow()
            .iter()
            .filter(|q| q.url.ends_with("/likelimit"))
            .count()
    });
    assert_eq!(limit_calls_after_init, 1);

    // 2. Read-only taps do not rewrite KV_SESSION_KEY
    let cur_session = crate::kv_get(KV_SESSION_KEY).unwrap();
    let spaced_session = format!(" {cur_session} ");
    crate::kv_set(KV_SESSION_KEY, &spaced_session);
    reset_cached_state();
    let _ = dispatch_event(PluginEvent::Action {
        id: "banner:dismiss".into(),
    });
    assert_eq!(crate::kv_get(KV_SESSION_KEY).as_deref(), Some(spaced_session.as_str()));
    let _ = dispatch_event(PluginEvent::Action {
        id: "tab:discover".into(),
    });
    assert_eq!(crate::kv_get(KV_SESSION_KEY).as_deref(), Some(spaced_session.as_str()));
    let _ = dispatch_event(PluginEvent::PageChange { page: 0 });
    assert_eq!(crate::kv_get(KV_SESSION_KEY).as_deref(), Some(spaced_session.as_str()));

    // 3. Auto-load via filter skips /likelimit because like_limit_loaded == true
    let _ = dispatch_event(PluginEvent::Action {
        id: "discover:filter:new_here".into(),
    });
    let limit_calls_after_filter = mock_host::RECORDED_REQS.with(|r| {
        r.borrow()
            .iter()
            .filter(|q| q.url.ends_with("/likelimit"))
            .count()
    });
    assert_eq!(limit_calls_after_filter, 1);

    // 4. Explicit discover:refresh DOES refresh /likelimit
    let _ = dispatch_event(PluginEvent::Action {
        id: "discover:refresh".into(),
    });
    let limit_calls_after_refresh = mock_host::RECORDED_REQS.with(|r| {
        r.borrow()
            .iter()
            .filter(|q| q.url.ends_with("/likelimit"))
            .count()
    });
    assert_eq!(limit_calls_after_refresh, 2);

    // 5. action_send_like refreshes /likelimit
    let _ = dispatch_event(PluginEvent::Action {
        id: "discover:like:photo:0".into(),
    });
    let _ = dispatch_event(PluginEvent::Action {
        id: "composer:send".into(),
    });
    let limit_calls_after_like = mock_host::RECORDED_REQS.with(|r| {
        r.borrow()
            .iter()
            .filter(|q| q.url.ends_with("/likelimit"))
            .count()
    });
    assert_eq!(limit_calls_after_like, 3);

    // 5. discover_profiles is capped at 12 on save_state()
    let mut st = AppState::new_signed_out();
    st.discover_profiles = (0..20)
        .map(|i| PublicProfile {
            subject_id: format!("p{i}"),
            ..Default::default()
        })
        .collect();
    st.save_state();
    assert_eq!(st.discover_profiles.len(), 12);
}
