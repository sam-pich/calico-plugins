use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const PAGE_SIZE: usize = 4;

#[link(wasm_import_module = "calico")]
extern "C" {
    fn host_http_fetch(req_ptr: i32, req_len: i32) -> i64;
    fn host_download_book(req_ptr: i32, req_len: i32) -> i64;
    fn host_kv_get(key_ptr: i32, key_len: i32) -> i64;
    fn host_kv_set(key_ptr: i32, key_len: i32, val_ptr: i32, val_len: i32) -> i32;
    fn host_get_config(key_ptr: i32, key_len: i32) -> i64;
    fn host_get_secret(key_ptr: i32, key_len: i32) -> i64;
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

fn get_config(key: &str) -> String {
    read_packed_string(unsafe { host_get_config(key.as_ptr() as i32, key.len() as i32) })
        .unwrap_or_default()
}

fn get_secret(key: &str) -> String {
    read_packed_string(unsafe { host_get_secret(key.as_ptr() as i32, key.len() as i32) })
        .unwrap_or_default()
}

#[derive(Serialize)]
struct HttpReq {
    method: String,
    url: String,
    headers: BTreeMap<String, String>,
    timeout_ms: Option<u64>,
}

#[derive(Deserialize, Default)]
struct HttpResp {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    body: String,
}

#[derive(Serialize)]
struct BookDlReq {
    url: String,
    filename_hint: String,
    title_hint: String,
    author_hint: String,
}

#[derive(Deserialize, Default)]
struct BookDlResp {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    duplicate: bool,
    #[serde(default)]
    gated_challenge: bool,
    #[serde(default)]
    error: Option<String>,
}

fn http_get_with_auth(url: &str, bearer: Option<&str>, timeout_ms: u64) -> HttpResp {
    let mut headers = BTreeMap::new();
    headers.insert("Accept".into(), "application/json".into());
    if let Some(tok) = bearer.filter(|s| !s.is_empty()) {
        headers.insert("Authorization".into(), format!("Bearer {tok}"));
    }
    let req = HttpReq {
        method: "GET".into(),
        url: url.into(),
        headers,
        timeout_ms: Some(timeout_ms),
    };
    let bytes = serde_json::to_vec(&req).unwrap_or_default();
    let packed = unsafe { host_http_fetch(bytes.as_ptr() as i32, bytes.len() as i32) };
    read_packed_string(packed)
        .and_then(|s| serde_json::from_str::<HttpResp>(&s).ok())
        .unwrap_or_default()
}

fn download_book(url: &str, title: &str, author: &str, ext: &str) -> BookDlResp {
    let clean_ext = if ext.eq_ignore_ascii_case("pdf") {
        "pdf"
    } else {
        "epub"
    };
    let filename_hint = if author.is_empty() {
        format!("{title}.{clean_ext}")
    } else {
        format!("{title} - {author}.{clean_ext}")
    };
    let req = BookDlReq {
        url: url.into(),
        filename_hint,
        title_hint: title.into(),
        author_hint: author.into(),
    };
    let bytes = serde_json::to_vec(&req).unwrap_or_default();
    let packed = unsafe { host_download_book(bytes.as_ptr() as i32, bytes.len() as i32) };
    read_packed_string(packed)
        .and_then(|s| serde_json::from_str::<BookDlResp>(&s).ok())
        .unwrap_or_default()
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum PluginEvent {
    Init,
    Action { id: String },
    SearchSubmit { query: String },
    PageChange { page: usize },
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
    secondary_action_id: Option<String>,
    secondary_label: Option<String>,
}

#[derive(Serialize)]
struct ActionBtn {
    id: String,
    label: String,
    primary: bool,
}

#[derive(Serialize, Deserialize, Clone)]
struct QrHandoff {
    title: String,
    caption: String,
    url: String,
    dismiss_action: String,
}

#[derive(Serialize, Default)]
struct ScreenView {
    title: String,
    subtitle: Option<String>,
    search_bar: Option<SearchBar>,
    status_banner: Option<String>,
    qr_handoff: Option<QrHandoff>,
    items: Vec<ListItem>,
    actions: Vec<ActionBtn>,
    page: usize,
    total_pages: usize,
}

#[derive(Serialize, Deserialize, Clone)]
struct CatalogHit {
    id: String,
    title: String,
    author: String,
    source: String,
    format: String,
    download_url: String,
    info_url: Option<String>,
}

#[derive(Serialize, Deserialize, Default)]
struct SavedState {
    query: String,
    source_mode: String,
    page: usize,
    results: Vec<CatalogHit>,
    banner: Option<String>,
    qr: Option<QrHandoff>,
}

fn load_state() -> SavedState {
    kv_get("state")
        .and_then(|raw| serde_json::from_str::<SavedState>(&raw).ok())
        .unwrap_or_default()
}

fn save_state(st: &SavedState) {
    if let Ok(json) = serde_json::to_string(st) {
        kv_set("state", &json);
    }
}

fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            other => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push('%');
                out.push(HEX[(other >> 4) as usize] as char);
                out.push(HEX[(other & 0x0F) as usize] as char);
            }
        }
    }
    out
}

#[derive(Deserialize)]
struct GutendexResp {
    #[serde(default)]
    results: Vec<GutendexBook>,
}

#[derive(Deserialize)]
struct GutendexBook {
    id: u64,
    title: String,
    #[serde(default)]
    authors: Vec<GutendexAuthor>,
    #[serde(default)]
    formats: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct GutendexAuthor {
    name: String,
}

fn search_gutendex(query: &str) -> Vec<CatalogHit> {
    let url = if query.trim().is_empty() {
        "https://gutendex.com/books?sort=popular".to_owned()
    } else {
        format!("https://gutendex.com/books?search={}", url_encode(query.trim()))
    };
    let resp = http_get_with_auth(&url, None, 15_000);
    if !resp.ok {
        return Vec::new();
    }
    let Ok(parsed) = serde_json::from_str::<GutendexResp>(&resp.body) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for book in parsed.results.into_iter().take(12) {
        let epub_url = book
            .formats
            .get("application/epub+zip")
            .cloned()
            .or_else(|| {
                Some(format!(
                    "https://www.gutenberg.org/ebooks/{}.epub3.images",
                    book.id
                ))
            });
        let Some(dl) = epub_url else {
            continue;
        };
        let author = book
            .authors
            .into_iter()
            .map(|a| a.name)
            .collect::<Vec<_>>()
            .join(", ");
        out.push(CatalogHit {
            id: format!("gut-{}", book.id),
            title: book.title,
            author: if author.is_empty() {
                "Project Gutenberg".into()
            } else {
                author
            },
            source: "Gutenberg".into(),
            format: "EPUB".into(),
            download_url: dl,
            info_url: Some(format!("https://www.gutenberg.org/ebooks/{}", book.id)),
        });
    }
    out
}

#[derive(Deserialize)]
struct OpenLibResp {
    #[serde(default)]
    docs: Vec<OpenLibDoc>,
}

#[derive(Deserialize)]
struct OpenLibDoc {
    #[serde(default)]
    title: String,
    #[serde(default)]
    author_name: Vec<String>,
    #[serde(default)]
    ia: Vec<String>,
    #[serde(default)]
    public_scan_b: bool,
    #[serde(default)]
    key: String,
}

fn search_open_library(query: &str) -> Vec<CatalogHit> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    let url = format!(
        "https://openlibrary.org/search.json?q={}&has_fulltext=true&limit=10",
        url_encode(query.trim())
    );
    let resp = http_get_with_auth(&url, None, 15_000);
    if !resp.ok {
        return Vec::new();
    }
    let Ok(parsed) = serde_json::from_str::<OpenLibResp>(&resp.body) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for doc in parsed.docs {
        if !doc.public_scan_b || doc.title.trim().is_empty() {
            continue;
        }
        let Some(ia_id) = doc.ia.first() else {
            continue;
        };
        let author = doc.author_name.join(", ");
        out.push(CatalogHit {
            id: format!("ol-{ia_id}"),
            title: doc.title,
            author: if author.is_empty() {
                "Open Library".into()
            } else {
                author
            },
            source: "OpenLibrary".into(),
            format: "EPUB".into(),
            download_url: format!("https://archive.org/download/{ia_id}/{ia_id}.epub"),
            info_url: Some(format!("https://openlibrary.org{}", doc.key)),
        });
        if out.len() >= 8 {
            break;
        }
    }
    out
}

#[derive(Deserialize)]
struct BridgeResp {
    #[serde(default)]
    items: Vec<BridgeItem>,
}

#[derive(Deserialize)]
struct BridgeItem {
    #[serde(default)]
    id: String,
    title: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    format: String,
    download_url: String,
    #[serde(default)]
    info_url: Option<String>,
}

fn search_custom_bridge(base: &str, token: &str, query: &str) -> Vec<CatalogHit> {
    let trimmed = base.trim_end_matches('/');
    let url = format!("{trimmed}/search?q={}", url_encode(query.trim()));
    let resp = http_get_with_auth(&url, (!token.is_empty()).then_some(token), 15_000);
    if !resp.ok {
        return Vec::new();
    }
    let Ok(parsed) = serde_json::from_str::<BridgeResp>(&resp.body) else {
        return Vec::new();
    };
    parsed
        .items
        .into_iter()
        .take(20)
        .enumerate()
        .map(|(i, item)| {
            let fmt = if item.format.eq_ignore_ascii_case("pdf") {
                "PDF".into()
            } else {
                "EPUB".into()
            };
            CatalogHit {
                id: if item.id.is_empty() {
                    format!("bridge-{i}")
                } else {
                    item.id
                },
                title: item.title,
                author: item.author,
                source: "Bridge".into(),
                format: fmt,
                download_url: item.download_url,
                info_url: item.info_url,
            }
        })
        .collect()
}

fn run_search(st: &mut SavedState, query: &str) {
    st.query = query.trim().to_owned();
    st.page = 0;
    st.qr = None;
    let bridge_url = get_config("bridge_url");
    let bridge_token = get_secret("bridge_token");
    if !bridge_url.trim().is_empty() && st.source_mode == "bridge" {
        let hits = search_custom_bridge(&bridge_url, &bridge_token, &st.query);
        st.banner = Some(if hits.is_empty() {
            "Custom bridge returned 0 results".into()
        } else {
            format!("{} results from Custom Bridge", hits.len())
        });
        st.results = hits;
        return;
    }

    let mut combined = search_gutendex(&st.query);
    if !st.query.is_empty() {
        combined.extend(search_open_library(&st.query));
    }
    st.banner = Some(if combined.is_empty() {
        if st.query.is_empty() {
            "Connect Wi-Fi or search to browse open books".into()
        } else {
            format!("No open-access results for \"{}\"", st.query)
        }
    } else {
        format!("Found {} direct EPUB/PDF books", combined.len())
    });
    st.results = combined;
}

fn render_view(st: &SavedState) -> ScreenView {
    let bridge_configured = !get_config("bridge_url").trim().is_empty();
    let total_pages = st.results.len().div_ceil(PAGE_SIZE).max(1);
    let page = st.page.min(total_pages - 1);
    let start = page * PAGE_SIZE;
    let items = st
        .results
        .iter()
        .enumerate()
        .skip(start)
        .take(PAGE_SIZE)
        .map(|(idx, hit)| ListItem {
            id: hit.id.clone(),
            title: hit.title.clone(),
            subtitle: format!("{} · {}", hit.author, hit.source),
            badge: Some(hit.format.clone()),
            action_id: format!("dl:{idx}"),
            secondary_action_id: hit.info_url.as_ref().map(|_| format!("qr:{idx}")),
            secondary_label: hit.info_url.as_ref().map(|_| "Phone QR".into()),
        })
        .collect();

    let mut actions = vec![ActionBtn {
        id: "popular".into(),
        label: "Popular Classics".into(),
        primary: st.results.is_empty(),
    }];
    if bridge_configured {
        actions.push(ActionBtn {
            id: "toggle_source".into(),
            label: if st.source_mode == "bridge" {
                "Source: Custom Bridge".into()
            } else {
                "Source: Open Catalogs".into()
            },
            primary: false,
        });
    }

    let subtitle = if bridge_configured && st.source_mode == "bridge" {
        "Self-Hosted JSON Bridge · Direct Download"
    } else {
        "Gutendex + Open Library · Zero CAPTCHA"
    };

    ScreenView {
        title: "Open Books & Bridge".into(),
        subtitle: Some(subtitle.into()),
        search_bar: Some(SearchBar {
            placeholder: "Search title or author...".into(),
            query: st.query.clone(),
            submit_action: "search".into(),
        }),
        status_banner: st.banner.clone(),
        qr_handoff: st.qr.clone(),
        items,
        actions,
        page,
        total_pages,
    }
}

#[no_mangle]
pub extern "C" fn calico_handle_event(ptr: i32, len: i32) -> i64 {
    let raw = if ptr != 0 && len > 0 {
        let slice = unsafe { std::slice::from_raw_parts(ptr as usize as *const u8, len as usize) };
        String::from_utf8_lossy(slice).into_owned()
    } else {
        String::new()
    };
    let event = serde_json::from_str::<PluginEvent>(&raw).unwrap_or(PluginEvent::Init);
    let mut st = load_state();

    match event {
        PluginEvent::Init => {
            if st.results.is_empty() {
                run_search(&mut st, "");
            }
        }
        PluginEvent::ConfigChanged => {
            if !get_config("bridge_url").trim().is_empty() {
                st.source_mode = "bridge".into();
                st.banner = Some("Custom JSON catalog bridge configured".into());
            } else {
                st.source_mode.clear();
            }
        }
        PluginEvent::SearchSubmit { query } => {
            run_search(&mut st, &query);
        }
        PluginEvent::PageChange { page } => {
            st.page = page;
        }
        PluginEvent::Action { id } => {
            if id == "popular" {
                st.source_mode.clear();
                run_search(&mut st, "");
            } else if id == "toggle_source" {
                st.source_mode = if st.source_mode == "bridge" {
                    String::new()
                } else {
                    "bridge".into()
                };
                let q = st.query.clone();
                run_search(&mut st, &q);
            } else if id == "dismiss_qr" {
                st.qr = None;
            } else if let Some(idx_str) = id.strip_prefix("qr:") {
                if let Ok(idx) = idx_str.parse::<usize>() {
                    if let Some(hit) = st.results.get(idx) {
                        let url = hit
                            .info_url
                            .clone()
                            .unwrap_or_else(|| hit.download_url.clone());
                        st.qr = Some(QrHandoff {
                            title: hit.title.clone(),
                            caption: "Open on phone or send via Calico Wi-Fi Upload".into(),
                            url,
                            dismiss_action: "dismiss_qr".into(),
                        });
                    }
                }
            } else if let Some(idx_str) = id.strip_prefix("dl:") {
                if let Ok(idx) = idx_str.parse::<usize>() {
                    if let Some(hit) = st.results.get(idx).cloned() {
                        let res = download_book(&hit.download_url, &hit.title, &hit.author, &hit.format);
                        if res.ok {
                            st.banner = Some(if res.duplicate {
                                format!("Already in Library: {}", hit.title)
                            } else {
                                format!("Downloaded to Library: {}", hit.title)
                            });
                        } else if res.gated_challenge {
                            st.qr = Some(QrHandoff {
                                title: format!("Phone Download: {}", hit.title),
                                caption: "Host presented a browser check. Scan on phone then use Wi-Fi Upload.".into(),
                                url: hit.info_url.unwrap_or(hit.download_url),
                                dismiss_action: "dismiss_qr".into(),
                            });
                            st.banner = Some("Browser check detected; showing phone QR handoff".into());
                        } else {
                            st.banner = Some(format!(
                                "Download failed: {}",
                                res.error.unwrap_or_else(|| "network error".into())
                            ));
                        }
                    }
                }
            }
        }
    }

    save_state(&st);
    let view = render_view(&st);
    let out = serde_json::to_vec(&view).unwrap_or_default();
    pack_output(out)
}
