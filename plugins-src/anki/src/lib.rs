mod anki_connect;
mod canvas;
mod cloze;
mod model;
mod query;
mod scheduler;
mod starter;
mod state;
mod storage;

#[cfg(test)]
mod tests;

use anki_connect::{HttpRequest, HttpResponse};
use canvas::render_screen;
use serde::Deserialize;
use state::AnkiRuntime;
use std::cell::RefCell;
use storage::{load_collection, save_all};

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "calico")]
extern "C" {
    fn host_http_fetch(req_ptr: i32, req_len: i32) -> i64;
    fn host_kv_get(key_ptr: i32, key_len: i32) -> i64;
    fn host_kv_set(key_ptr: i32, key_len: i32, val_ptr: i32, val_len: i32) -> i32;
    fn host_get_config(key_ptr: i32, key_len: i32) -> i64;
    fn host_get_secret(key_ptr: i32, key_len: i32) -> i64;
    fn host_now_epoch_ms() -> i64;
    fn host_log(ptr: i32, len: i32);
}

thread_local! {
    static SCRATCH: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static LAST_OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static CACHED_RT: RefCell<Option<AnkiRuntime>> = const { RefCell::new(None) };
}

#[cfg(not(target_arch = "wasm32"))]
thread_local! {
    static MOCK_KV: RefCell<std::collections::BTreeMap<String, String>> =
        const { RefCell::new(std::collections::BTreeMap::new()) };
    static MOCK_CONFIG: RefCell<std::collections::BTreeMap<String, String>> =
        const { RefCell::new(std::collections::BTreeMap::new()) };
    static MOCK_SECRETS: RefCell<std::collections::BTreeMap<String, String>> =
        const { RefCell::new(std::collections::BTreeMap::new()) };
    static MOCK_NOW_MS: RefCell<i64> = const { RefCell::new(1_766_000_000_000) };
}

#[cfg(target_arch = "wasm32")]
fn scratch_len() -> usize {
    SCRATCH.with(|cell| cell.borrow().len())
}

#[cfg(target_arch = "wasm32")]
fn scratch_truncate(len: usize) {
    SCRATCH.with(|cell| {
        let mut arena = cell.borrow_mut();
        if len < arena.len() {
            arena.truncate(len);
        }
    });
}

/// Read a host-allocated packed `(ptr << 32) | len` UTF-8 string and immediately reclaim
/// the scratch slice allocated by the host callback so large KV chunks never bloat WASM RAM.
#[cfg(target_arch = "wasm32")]
fn read_packed_and_reclaim(packed: i64, mark: usize) -> Option<String> {
    if packed == 0 {
        scratch_truncate(mark);
        return None;
    }
    let raw = packed as u64;
    let ptr = (raw >> 32) as u32 as usize;
    let len = (raw & 0xFFFF_FFFF) as u32 as usize;
    let out = if ptr == 0 || len == 0 {
        None
    } else {
        let slice = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
        String::from_utf8(slice.to_vec()).ok()
    };
    scratch_truncate(mark);
    out
}

fn kv_get(key: &str) -> Option<String> {
    #[cfg(target_arch = "wasm32")]
    {
        let mark = scratch_len();
        let packed = unsafe { host_kv_get(key.as_ptr() as i32, key.len() as i32) };
        read_packed_and_reclaim(packed, mark)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        MOCK_KV.with(|m| m.borrow().get(key).cloned())
    }
}

fn kv_set(key: &str, val: &str) -> i32 {
    #[cfg(target_arch = "wasm32")]
    {
        unsafe {
            host_kv_set(
                key.as_ptr() as i32,
                key.len() as i32,
                val.as_ptr() as i32,
                val.len() as i32,
            )
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if val.len() > 256 * 1024 {
            return -1;
        }
        MOCK_KV.with(|m| {
            if val.is_empty() {
                m.borrow_mut().remove(key);
            } else {
                m.borrow_mut().insert(key.to_string(), val.to_string());
            }
        });
        0
    }
}

fn get_config(key: &str) -> String {
    #[cfg(target_arch = "wasm32")]
    {
        let mark = scratch_len();
        let packed = unsafe { host_get_config(key.as_ptr() as i32, key.len() as i32) };
        read_packed_and_reclaim(packed, mark).unwrap_or_default()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        MOCK_CONFIG.with(|m| m.borrow().get(key).cloned().unwrap_or_default())
    }
}

fn get_secret(key: &str) -> String {
    #[cfg(target_arch = "wasm32")]
    {
        let mark = scratch_len();
        let packed = unsafe { host_get_secret(key.as_ptr() as i32, key.len() as i32) };
        read_packed_and_reclaim(packed, mark).unwrap_or_default()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        MOCK_SECRETS.with(|m| m.borrow().get(key).cloned().unwrap_or_default())
    }
}

fn now_epoch_ms() -> i64 {
    #[cfg(target_arch = "wasm32")]
    {
        let ms = unsafe { host_now_epoch_ms() };
        if ms > 0 { ms } else { 1_766_000_000_000 }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        MOCK_NOW_MS.with(|c| *c.borrow())
    }
}

fn log_msg(msg: &str) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        host_log(msg.as_ptr() as i32, msg.len() as i32);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = msg;
    }
}

fn http_fetch(req: &HttpRequest) -> HttpResponse {
    #[cfg(target_arch = "wasm32")]
    {
        let Ok(body) = serde_json::to_vec(req) else {
            return HttpResponse {
                error: Some("request encode failed".into()),
                ..HttpResponse::default()
            };
        };
        let mark = scratch_len();
        let packed = unsafe { host_http_fetch(body.as_ptr() as i32, body.len() as i32) };
        read_packed_and_reclaim(packed, mark)
            .and_then(|s| serde_json::from_str::<HttpResponse>(&s).ok())
            .unwrap_or_else(|| HttpResponse {
                error: Some("host bridge returned invalid response".into()),
                ..HttpResponse::default()
            })
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = req;
        HttpResponse {
            error: Some("offline host mock".into()),
            ..HttpResponse::default()
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum PluginEvent {
    Init,
    Action { id: String },
    SearchSubmit { query: String },
    PageChange { page: usize },
    CanvasTap { x: u16, y: u16 },
    ConfigChanged,
}

fn dispatch_event(event: PluginEvent) -> Vec<u8> {
    let now_ms = now_epoch_ms();
    let cfg_email = get_config("ankiweb_email");
    let cfg_url = get_config("ankiconnect_url");
    let cfg_filter = get_config("sync_deck_filter");
    let cfg_sched = get_config("default_scheduler");
    let cfg_ret = get_config("desired_retention");
    let secret_key = get_secret("ankiconnect_key");

    CACHED_RT.with(|slot| {
        let mut guard = slot.borrow_mut();
        let mut initial_seed_save = false;
        if guard.is_none() {
            let loaded = load_collection(kv_get);
            let was_seeded = loaded.meta.seeded;
            let mut rt = AnkiRuntime::from_loaded(
                loaded.meta,
                loaded.notes,
                loaded.cards,
                loaded.revlog,
                loaded.outbox,
                now_ms,
            );
            if !loaded.warnings.is_empty() {
                rt.banner = Some(loaded.warnings.join(" · "));
            }
            rt.apply_host_config(&cfg_sched, &cfg_ret);
            if !was_seeded && rt.meta.seeded {
                initial_seed_save = true;
            }
            *guard = Some(rt);
        }

        let dirty = match event {
            PluginEvent::Init => {
                let rt = guard.as_mut().expect("runtime initialized");
                rt.apply_host_config(&cfg_sched, &cfg_ret);
                rt.ensure_daily_rollover(now_ms / 1000);
                initial_seed_save
            }
            PluginEvent::ConfigChanged => {
                let (prev_screen, prev_sync_epoch, prev_sync_status, prev_last_url) = {
                    let prev = guard.as_ref().expect("runtime initialized");
                    (
                        prev.screen.clone(),
                        prev.meta.sync.last_sync_epoch,
                        prev.meta.sync.last_status.clone(),
                        prev.meta.sync.last_configured_url.clone(),
                    )
                };
                // Reload KV so decks imported directly by the host (AnkiWeb / .apkg)
                // appear immediately instead of being overwritten by a warm session cache.
                let loaded = load_collection(kv_get);
                let host_imported = (loaded.meta.sync.last_sync_epoch != prev_sync_epoch
                    || loaded.meta.sync.last_status != prev_sync_status)
                    && (loaded.meta.sync.last_status.starts_with("Synced ")
                        || loaded.meta.sync.last_status.starts_with("Imported "));
                let mut rt = AnkiRuntime::from_loaded(
                    loaded.meta,
                    loaded.notes,
                    loaded.cards,
                    loaded.revlog,
                    loaded.outbox,
                    now_ms,
                );
                if !loaded.warnings.is_empty() {
                    rt.banner = Some(loaded.warnings.join(" · "));
                }
                rt.screen = if host_imported && prev_screen == model::Screen::Study {
                    model::Screen::Decks
                } else {
                    prev_screen
                };
                rt.meta.sync.qr_visible = false;
                let changed_dirty = if host_imported {
                    rt.apply_host_config(&cfg_sched, &cfg_ret);
                    rt.meta.sync.last_error = None;
                    rt.meta.sync.last_configured_url = cfg_url.trim().to_string();
                    let count = if rt.meta.sync.last_pulled_cards > 0 {
                        rt.meta.sync.last_pulled_cards
                    } else {
                        rt.cards.len()
                    };
                    let msg = if rt.meta.sync.last_status.contains("AnkiWeb") {
                        format!("Synced {count} cards from AnkiWeb!")
                    } else if rt.meta.sync.last_status.contains(".apkg") {
                        format!("Imported {count} cards from .apkg!")
                    } else {
                        rt.meta.sync.last_status.clone()
                    };
                    rt.banner = Some(msg);
                    true
                } else {
                    if rt.meta.sync.last_configured_url.is_empty() && !prev_last_url.is_empty() {
                        rt.meta.sync.last_configured_url = prev_last_url;
                    }
                    rt.handle_config_changed(
                        &cfg_sched,
                        &cfg_ret,
                        &cfg_url,
                        &secret_key,
                        &cfg_filter,
                        now_ms,
                        http_fetch,
                    )
                };
                *guard = Some(rt);
                changed_dirty
            }
            PluginEvent::Action { id } => {
                let rt = guard.as_mut().expect("runtime initialized");
                rt.handle_action(
                    &id,
                    now_ms,
                    &cfg_url,
                    &secret_key,
                    &cfg_filter,
                    http_fetch,
                )
            }
            PluginEvent::SearchSubmit { query } => {
                let rt = guard.as_mut().expect("runtime initialized");
                rt.handle_search_submit(query, now_ms)
            }
            PluginEvent::PageChange { page } => {
                let rt = guard.as_mut().expect("runtime initialized");
                match rt.screen {
                    model::Screen::Decks => rt.deck_page = page,
                    model::Screen::Browser => rt.browser_page = page,
                    _ => {}
                }
                false
            }
            PluginEvent::CanvasTap { x, y } => {
                let rt = guard.as_mut().expect("runtime initialized");
                // Fallback tap anywhere on flashcard body reveals answer if not yet shown
                if rt.screen == model::Screen::Study
                    && rt.study_overlay == model::StudyOverlay::None
                    && !rt.answer_revealed
                    && (40..=1224).contains(&x)
                    && (172..=1276).contains(&y)
                {
                    rt.answer_revealed = true;
                }
                false
            }
        };

        let rt = guard.as_mut().expect("runtime initialized");
        if dirty || initial_seed_save {
            match save_all(
                &mut rt.meta,
                &rt.notes,
                &rt.cards,
                &rt.revlog,
                &rt.outbox,
                kv_set,
            ) {
                Ok(skipped) if skipped > 0 => {
                    rt.banner = Some(format!(
                        "Save warning: skipped {skipped} oversized item(s) (>160 KiB)."
                    ));
                }
                Ok(_) => {}
                Err(err) => {
                    log_msg(&format!("anki save error: {err}"));
                    rt.banner = Some(format!("Save warning: {err}"));
                }
            }
        }

        let view = render_screen(
            rt,
            now_ms,
            &cfg_email,
            &cfg_url,
            !secret_key.trim().is_empty(),
            &cfg_filter,
        );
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
    // Release input event scratch slice immediately before host callbacks allocate into SCRATCH.
    calico_reset_scratch();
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
