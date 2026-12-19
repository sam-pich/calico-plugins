//! Calico OS Spotify WASM Plugin (`calico.spotify` v0.2.0).
//!
//! Exports `calico_alloc`, `calico_handle_event`, and `calico_reset_scratch`
//! using the zero-leak scratch arena pattern from `oregon-trail`.

pub mod api;
pub mod auth;
pub mod canvas;
pub mod demo;
pub mod lyrics;
pub mod state;

#[cfg(test)]
mod tests;

use api::{ApiConfig, HttpReq, HttpResp};
use serde::Deserialize;
use state::AppState;

// ---------------- Host Imports (WASM) & Thread-Local Mocks (Host Tests) ----------------

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "calico")]
extern "C" {
    fn host_http_fetch(req_ptr: i32, req_len: i32) -> i64;
    fn host_kv_get(key_ptr: i32, key_len: i32) -> i64;
    fn host_kv_set(key_ptr: i32, key_len: i32, val_ptr: i32, val_len: i32) -> i32;
    fn host_get_config(key_ptr: i32, key_len: i32) -> i64;
    fn host_get_secret(key_ptr: i32, key_len: i32) -> i64;
    fn host_log(msg_ptr: i32, msg_len: i32);
    fn host_now_epoch_ms() -> i64;
    fn host_random_u64() -> u64;
}

#[cfg(target_arch = "wasm32")]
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

#[cfg(not(target_arch = "wasm32"))]
pub mod mock_host {
    use super::{HttpReq, HttpResp};
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    type HttpHandler = Box<dyn FnMut(&HttpReq) -> HttpResp>;

    thread_local! {
        pub static KV: RefCell<BTreeMap<String, String>> = const { RefCell::new(BTreeMap::new()) };
        pub static CONFIG: RefCell<BTreeMap<String, String>> = const { RefCell::new(BTreeMap::new()) };
        pub static SECRETS: RefCell<BTreeMap<String, String>> = const { RefCell::new(BTreeMap::new()) };
        pub static LOGS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        pub static NOW_MS: RefCell<i64> = const { RefCell::new(1_700_000_000_000) };
        pub static RNG_SEED: RefCell<u64> = const { RefCell::new(0xC0FF_EE42_1234_5678) };
        pub static HTTP_HANDLER: RefCell<Option<HttpHandler>> = RefCell::new(None);
        pub static RECORDED_REQS: RefCell<Vec<HttpReq>> = const { RefCell::new(Vec::new()) };
    }

    pub fn reset_all() {
        KV.with(|m| m.borrow_mut().clear());
        CONFIG.with(|m| m.borrow_mut().clear());
        SECRETS.with(|m| m.borrow_mut().clear());
        LOGS.with(|l| l.borrow_mut().clear());
        NOW_MS.with(|t| *t.borrow_mut() = 1_700_000_000_000);
        RNG_SEED.with(|s| *s.borrow_mut() = 0xC0FF_EE42_1234_5678);
        HTTP_HANDLER.with(|h| *h.borrow_mut() = None);
        RECORDED_REQS.with(|r| r.borrow_mut().clear());
    }

    pub fn set_http_handler(f: impl FnMut(&HttpReq) -> HttpResp + 'static) {
        HTTP_HANDLER.with(|h| *h.borrow_mut() = Some(Box::new(f)));
    }
}

pub fn kv_get(key: &str) -> Option<String> {
    #[cfg(target_arch = "wasm32")]
    {
        read_packed_string(unsafe { host_kv_get(key.as_ptr() as i32, key.len() as i32) })
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        mock_host::KV.with(|m| m.borrow().get(key).cloned())
    }
}

pub fn kv_set(key: &str, val: &str) {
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
        mock_host::KV.with(|m| {
            if val.is_empty() {
                m.borrow_mut().remove(key);
            } else {
                m.borrow_mut().insert(key.to_string(), val.to_string());
            }
        });
    }
}

pub fn get_config(key: &str) -> String {
    #[cfg(target_arch = "wasm32")]
    {
        read_packed_string(unsafe { host_get_config(key.as_ptr() as i32, key.len() as i32) })
            .unwrap_or_default()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        mock_host::CONFIG.with(|m| m.borrow().get(key).cloned().unwrap_or_default())
    }
}

pub fn get_secret(key: &str) -> String {
    #[cfg(target_arch = "wasm32")]
    {
        read_packed_string(unsafe { host_get_secret(key.as_ptr() as i32, key.len() as i32) })
            .unwrap_or_default()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        mock_host::SECRETS.with(|m| m.borrow().get(key).cloned().unwrap_or_default())
    }
}

#[allow(dead_code)]
pub fn host_log_safe(msg: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        unsafe { host_log(msg.as_ptr() as i32, msg.len() as i32) };
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        mock_host::LOGS.with(|l| l.borrow_mut().push(msg.to_string()));
    }
}

pub fn host_now_ms() -> i64 {
    #[cfg(target_arch = "wasm32")]
    {
        unsafe { host_now_epoch_ms() }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        mock_host::NOW_MS.with(|t| *t.borrow())
    }
}

pub fn host_rand_u64() -> u64 {
    #[cfg(target_arch = "wasm32")]
    {
        unsafe { host_random_u64() }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        mock_host::RNG_SEED.with(|s| {
            let mut x = *s.borrow();
            // SplitMix64 deterministic step for host tests
            x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
            *s.borrow_mut() = x;
            let mut z = x;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        })
    }
}

pub fn host_http(req: &HttpReq) -> HttpResp {
    #[cfg(target_arch = "wasm32")]
    {
        let Ok(bytes) = serde_json::to_vec(req) else {
            return HttpResp {
                ok: false,
                status: 0,
                content_type: None,
                body: String::new(),
                error: Some("Failed to serialize HTTP request".into()),
            };
        };
        let packed = unsafe { host_http_fetch(bytes.as_ptr() as i32, bytes.len() as i32) };
        read_packed_string(packed)
            .and_then(|s| serde_json::from_str::<HttpResp>(&s).ok())
            .unwrap_or_else(|| HttpResp {
                ok: false,
                status: 0,
                content_type: None,
                body: String::new(),
                error: Some("Host HTTP response unreadable".into()),
            })
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        mock_host::RECORDED_REQS.with(|r| r.borrow_mut().push(req.clone()));
        mock_host::HTTP_HANDLER.with(|h| {
            let mut slot = h.borrow_mut();
            match slot.as_mut() {
                Some(f) => f(req),
                None => HttpResp {
                    ok: false,
                    status: 0,
                    content_type: None,
                    body: String::new(),
                    error: Some("No mock HTTP handler installed".into()),
                },
            }
        })
    }
}

fn load_api_config() -> ApiConfig {
    let redirect = get_config("redirect_uri");
    let market = get_config("default_market");
    ApiConfig {
        client_id: get_config("client_id"),
        client_secret: get_secret("client_secret"),
        redirect_uri: if redirect.trim().is_empty() {
            "http://127.0.0.1:8888/callback".into()
        } else {
            redirect
        },
        access_token_secret: get_secret("access_token"),
        refresh_token_secret: get_secret("refresh_token"),
        api_base_url: get_config("api_base_url"),
        lyrics_base_url: get_config("lyrics_base_url"),
        market: if market.trim().is_empty() {
            "US".into()
        } else {
            market
        },
    }
}

// ---------------- Plugin Event Dispatch & Zero-Leak Scratch Arena ----------------

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PluginEvent {
    Init,
    Action { id: String },
    SearchSubmit { query: String },
    PageChange { page: usize },
    CanvasTap { x: u16, y: u16 },
    ConfigChanged,
}

std::thread_local! {
    static SCRATCH: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static CACHED_STATE: std::cell::RefCell<Option<AppState>> = const { std::cell::RefCell::new(None) };
    static LAST_OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn dispatch_event(event: PluginEvent) -> Vec<u8> {
    let cfg = load_api_config();
    let now_ms = host_now_ms();
    CACHED_STATE.with(|slot| {
        let mut guard = slot.borrow_mut();
        let force_reload = matches!(event, PluginEvent::Init | PluginEvent::ConfigChanged);
        if force_reload || guard.is_none() {
            *guard = Some(AppState::load(now_ms, &cfg));
        }
        let st = guard.get_or_insert_with(|| AppState::new_demo(now_ms));
        match event {
            PluginEvent::Init => st.handle_init(&cfg, now_ms),
            PluginEvent::ConfigChanged => st.handle_config_changed(&cfg, now_ms),
            PluginEvent::Action { id } => st.handle_action(&id, &cfg, now_ms),
            PluginEvent::SearchSubmit { query } => st.handle_search_submit(&query, &cfg, now_ms),
            PluginEvent::PageChange { page } => st.handle_page_change(page, &cfg, now_ms),
            PluginEvent::CanvasTap { x, y } => st.handle_canvas_tap(x, y, &cfg, now_ms),
        }
        let view = canvas::render_view(st, &cfg, now_ms);
        serde_json::to_vec(&view).unwrap_or_else(|_| br#"{"title":"Spotify","items":[],"actions":[]}"#.to_vec())
    })
}

#[cfg(test)]
pub fn reset_cached_state() {
    CACHED_STATE.with(|s| *s.borrow_mut() = None);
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
        let mut arena = cell.borrow_mut();
        arena.clear();
        if arena.capacity() > 262_144 {
            arena.shrink_to(65_536);
        }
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
