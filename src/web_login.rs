// Seamless sign-in through an embedded WebView (wry + tao).
//
// Each sign-in opens its own small native window on a separate thread, pointing at the provider's
// login page. The window is polled for the provider's session cookie (`oauth_token` for
// SoundCloud, `sp_dc` for Spotify); the moment it appears the cookie is verified through the
// provider API, the window closes and the linked account travels back through the channel.

use crate::accounts::{self, Link, Provider};
#[cfg(windows)]
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};

/// Give up after five minutes of waiting for the user to finish signing in.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);
/// How often the WebView cookie jar is inspected.
const COOKIE_POLL: Duration = Duration::from_millis(250);

/// Open the provider's WebView sign-in window and block until a fresh session cookie is captured
/// (or the user closes the window / the timeout expires), then verify it against the provider.
/// Old provider cookies are cleared first; `stale_session` is the previously saved value, which is
/// never accepted as a new login.
pub fn login(provider: Provider, stale_session: Option<String>) -> Result<Link, String> {
    let session = open_login_window(provider, stale_session)?;
    accounts::link_from_session(provider, &session)
}

/// Centers provider popups ("Continue with Google", Apple, Facebook) over the login window and
/// keeps their requested size. Google sign-in needs a real popup window with the login window as
/// `window.opener`: after the password step it redirects to the provider callback, which hands the
/// result to the opener and closes itself. Letting WebView2 create that popup natively keeps the
/// opener relationship and rendering intact; this script only overrides the geometry features so
/// the popup cannot end up off-screen or tiny.
#[cfg(windows)]
const POPUP_POSITION_SCRIPT: &str = r#"
(function () {
  var originalOpen = window.open;
  if (!originalOpen) return;
  window.open = function (url, name, features) {
    var width = 480;
    var height = 640;
    var kept = [];
    String(features || "").split(",").forEach(function (part) {
      part = part.trim();
      if (!part) return;
      var eq = part.indexOf("=");
      var key = (eq >= 0 ? part.slice(0, eq) : part).trim().toLowerCase();
      var val = eq >= 0 ? parseInt(part.slice(eq + 1), 10) : NaN;
      if (key === "width" && !isNaN(val)) {
        width = val;
      } else if (key === "height" && !isNaN(val)) {
        height = val;
      } else if (key !== "left" && key !== "top" && key !== "width" && key !== "height") {
        kept.push(part);
      }
    });
    var availWidth = screen.availWidth || 1280;
    var availHeight = screen.availHeight || 720;
    var availLeft = typeof screen.availLeft === "number" ? screen.availLeft : 0;
    var availTop = typeof screen.availTop === "number" ? screen.availTop : 0;
    width = Math.max(380, Math.min(width, availWidth - 20));
    height = Math.max(500, Math.min(height, availHeight - 40));
    var sx = typeof window.screenX === "number" ? window.screenX : availLeft;
    var sy = typeof window.screenY === "number" ? window.screenY : availTop;
    var ow = window.outerWidth || width;
    var oh = window.outerHeight || height;
    var left = Math.round(sx + (ow - width) / 2);
    var top = Math.round(sy + (oh - height) / 2 - 10);
    left = Math.max(availLeft, Math.min(left, availLeft + availWidth - width));
    top = Math.max(availTop, Math.min(top, availTop + availHeight - height));
    kept.push("left=" + left, "top=" + top, "width=" + width, "height=" + height);
    return originalOpen.call(window, url, name, kept.join(","));
  };
})();
"#;

/// WebView2 profile shared by the sign-in window and the persistent fetch worker: the same
/// `PIXELPLAYER_WEBVIEW_DIR` (tests) or `<exe>.WebView2` (normal runs) so cookies set during
/// sign-in are visible to later background requests.
#[cfg(windows)]
fn shared_web_context() -> wry::WebContext {
    let dir = std::env::var_os("PIXELPLAYER_WEBVIEW_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::current_exe().ok().map(|exe| {
                let mut dir = exe.into_os_string();
                dir.push(".WebView2");
                std::path::PathBuf::from(dir)
            })
        });
    match dir {
        Some(dir) => wry::WebContext::new(Some(dir)),
        None => wry::WebContext::default(),
    }
}

/// Cookie domains owned by the provider (subdomains included) that must be wiped before sign-in.
#[cfg(windows)]
fn provider_domains(provider: Provider) -> &'static [&'static str] {
    match provider {
        Provider::SoundCloud => &["soundcloud.com"],
        Provider::Spotify => &["spotify.com"],
    }
}

/// Auth cookie names for the provider; removed by name too in case a cookie sits on an odd domain.
#[cfg(windows)]
fn provider_auth_names(provider: Provider) -> &'static [&'static str] {
    match provider {
        Provider::SoundCloud => &["oauth_token", "_soundcloud_session"],
        Provider::Spotify => &["sp_dc", "sp_key", "sp_t"],
    }
}

/// True while `url` is still one of the provider's sign-in pages (not yet a signed-in page).
#[cfg(windows)]
fn is_login_page(provider: Provider, url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    match provider {
        Provider::SoundCloud => {
            lower.starts_with("https://soundcloud.com/signin")
                || lower.starts_with("https://soundcloud.com/login")
                || lower.starts_with("https://soundcloud.com/connect")
                || lower.starts_with("https://soundcloud.com/you/signin")
        }
        Provider::Spotify => {
            lower.starts_with("https://accounts.spotify.com/")
                || lower.starts_with("https://open.spotify.com/login")
                || lower.starts_with("https://open.spotify.com/signup")
        }
    }
}

/// Deletes every provider cookie from the WebView2 cookie jar via wry's `delete_cookie`
/// (`ICoreWebView2CookieManager` under the hood, so HttpOnly cookies are removed too).
#[cfg(windows)]
fn clear_provider_cookies_in(webview: &wry::WebView, provider: Provider) -> Result<(), String> {
    let domains = provider_domains(provider);
    let auth_names = provider_auth_names(provider);
    let cookies = webview.cookies().map_err(|e| clean_browser_error(&e.to_string()))?;
    for c in &cookies {
        let domain = c.domain().unwrap_or("").trim_start_matches('.').to_ascii_lowercase();
        let domain_hit = domains
            .iter()
            .any(|d| domain == *d || domain.ends_with(&format!(".{d}")));
        let name_hit = auth_names.iter().any(|n| *n == c.name());
        if domain_hit || name_hit {
            let _ = webview.delete_cookie(c);
        }
    }
    // Cookies applicable to the session URL may need their exact domain/path from this query.
    if let Ok(url_cookies) = webview.cookies_for_url(provider.cookie_url()) {
        for c in &url_cookies {
            if auth_names.iter().any(|n| *n == c.name()) {
                let _ = webview.delete_cookie(c);
            }
        }
    }
    Ok(())
}

/// If an auth cookie survived the cleanup, returns its value; sign-in must not accept it.
#[cfg(windows)]
fn leftover_auth_cookie(webview: &wry::WebView, provider: Provider) -> Option<String> {
    let cookies = webview.cookies().ok()?;
    let primary = accounts::pick_cookie(provider, cookies.iter().map(|c| (c.name(), c.value())));
    if primary.is_some() {
        return primary;
    }
    for name in provider_auth_names(provider) {
        if let Some(c) = cookies.iter().find(|c| c.name() == *name && !c.value().is_empty()) {
            return Some(c.value().to_owned());
        }
    }
    None
}

#[cfg(windows)]
fn open_login_window(provider: Provider, stale_session: Option<String>) -> Result<String, String> {
    use tao::{
        event::{Event, WindowEvent},
        event_loop::{ControlFlow, EventLoopBuilder},
        platform::{
            run_return::EventLoopExtRunReturn,
            windows::{EventLoopBuilderExtWindows, WindowBuilderExtWindows},
        },
        window::WindowBuilder,
    };
    use wry::{NewWindowResponse, WebViewBuilder};

    // The WebView lives on its own thread, not on eframe's main thread; Windows allows that.
    let mut builder = EventLoopBuilder::<()>::new();
    builder.with_any_thread(true);
    let mut event_loop = builder.build();

    // Both providers get the same vertical, centered window: 560 x 860 logical pixels.
    let size = tao::dpi::LogicalSize::new(560.0_f64, 860.0_f64);
    let position = event_loop.primary_monitor().map(|m| {
        let scale = m.scale_factor();
        let msize = m.size();
        let mpos = m.position();
        let w = size.width * scale;
        // Outer height adds the title bar (about 32 logical px).
        let h = (size.height + 40.0) * scale;
        let x = mpos.x as f64 + ((msize.width as f64 - w) / 2.0).max(0.0);
        let y = mpos.y as f64 + ((msize.height as f64 - h) / 2.0).max(0.0);
        tao::dpi::PhysicalPosition::new(x as i32, y as i32)
    });

    // A window class name of its own: eframe's winit registers "Window Class" for the same
    // process/HINSTANCE, and a shared class name would hand our window to winit's window proc.
    let mut builder = WindowBuilder::new()
        .with_window_classname("PixelPlayerLoginWindow")
        .with_title(format!("Sign in to {} — PixelPlayer", provider.label()))
        .with_inner_size(size)
        .with_min_inner_size(tao::dpi::LogicalSize::new(380.0, 560.0));
    if let Some(position) = position {
        builder = builder.with_position(position);
    }
    let window = builder
        .build(&event_loop)
        .map_err(|e| format!("could not open the sign-in window ({})", clean_browser_error(&e.to_string())))?;

    let mut web_context = shared_web_context();
    // Start blank, wipe the provider's old cookies, and only then open the sign-in page.
    let webview = WebViewBuilder::new_with_web_context(&mut web_context)
        .with_url("about:blank")
        .with_initialization_script(POPUP_POSITION_SCRIPT)
        .with_navigation_handler(|url| {
            url.starts_with("https://") || url.starts_with("http://") || url.starts_with("about:")
        })
        // Third-party sign-in opens a real popup with the login window as its opener; WebView2
        // creates and renders it natively, while the script above keeps it centered on screen.
        .with_new_window_req_handler(|_, _| NewWindowResponse::Allow)
        .build(&window)
        .map_err(|e| {
            format!(
                "the embedded browser is unavailable ({}); install Microsoft Edge WebView2 Runtime and try again",
                clean_browser_error(&e.to_string())
            )
        })?;

    // Remove the old provider session while the page is still about:blank. wry's delete_cookie
    // goes through ICoreWebView2CookieManager, so HttpOnly session cookies are removed as well.
    let _ = clear_provider_cookies_in(&webview, provider);
    let blocked_cookie = leftover_auth_cookie(&webview, provider);
    if let Err(e) = webview.load_url(provider.login_url()) {
        return Err(format!(
            "could not open the sign-in page ({})",
            clean_browser_error(&e.to_string())
        ));
    }

    let started = Instant::now();
    let mut session: Option<String> = None;
    let mut cancelled = false;
    let mut timed_out = false;
    let mut first_tick = true;

    // `run` would call process::exit (killing the music player); `run_return` just returns.
    let _ = event_loop.run_return(|event, _, control_flow| {
        *control_flow = ControlFlow::WaitUntil(Instant::now() + COOKIE_POLL);
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                cancelled = true;
                *control_flow = ControlFlow::Exit;
            }
            // Poll on `NewEvents`: tao on Windows only emits `MainEventsCleared` after a WM_PAINT
            // of the host window, which a WebView-covered window may never get — without this
            // tick the cookies are never read and the WebView paints its first frame blank.
            Event::NewEvents(_) => {
                // Never accept a cookie on the first tick, while still on about:blank / the login
                // page, or one equal to the stale session or a cookie that survived cleanup.
                let skip_check = first_tick;
                first_tick = false;
                if !skip_check {
                    let url = webview.url().unwrap_or_default();
                    let on_login = url.is_empty()
                        || url == "about:blank"
                        || is_login_page(provider, &url);
                    if !on_login {
                        if let Ok(cookies) = webview.cookies_for_url(provider.cookie_url()) {
                            if let Some(value) = accounts::pick_cookie(
                                provider,
                                cookies.iter().map(|c| (c.name(), c.value())),
                            ) {
                                let stale = stale_session.as_deref().unwrap_or("");
                                let blocked = blocked_cookie.as_deref().unwrap_or("");
                                if !value.is_empty() && value != stale && value != blocked {
                                    session = Some(value);
                                    *control_flow = ControlFlow::Exit;
                                    return;
                                }
                            }
                        }
                    }
                }
                if started.elapsed() > LOGIN_TIMEOUT {
                    timed_out = true;
                    *control_flow = ControlFlow::Exit;
                }
            }
            _ => {}
        }
    });
    // Close the WebView window before the (blocking) session verification starts.
    drop(webview);
    drop(window);

    if let Some(value) = session {
        Ok(value)
    } else if timed_out {
        Err(format!("{} sign-in timed out — try again", provider.label()))
    } else if cancelled {
        Err("Sign-in was cancelled".to_owned())
    } else {
        Err(format!("{} sign-in did not complete", provider.label()))
    }
}

#[cfg(not(windows))]
fn open_login_window(_provider: Provider, _stale_session: Option<String>) -> Result<String, String> {
    Err("WebView sign-in is currently implemented for Windows only".to_owned())
}

/// Run an authenticated `fetch` from a hidden WebView sitting on soundcloud.com and return
/// `(status, body)`. Write requests to api-v2.soundcloud.com are guarded by DataDome, which turns
/// away plain HTTP clients even when they carry a valid OAuth token; reusing the WebView2 profile
/// that signed in keeps the browser cookies and the DataDome client fingerprint intact.
pub fn soundcloud_web_fetch(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Result<(u16, String), String> {
    #[cfg(windows)]
    {
        webview_fetch(method, url, headers, body)
    }
    #[cfg(not(windows))]
    {
        let _ = (method, url, headers, body);
        Err("In-app SoundCloud writes are currently implemented for Windows only".to_owned())
    }
}

#[cfg(windows)]
enum FetchOp {
    Http {
        method: String,
        url: String,
        headers: Vec<(String, String)>,
        body: Option<String>,
    },
    /// Wipe all cookies of a provider from the shared WebView2 profile.
    ClearCookies { provider: Provider },
}

#[cfg(windows)]
struct FetchJob {
    op: FetchOp,
    reply: mpsc::Sender<Result<(u16, String), String>>,
}

#[cfg(windows)]
enum FetchWorker {
    Ready(mpsc::Sender<FetchJob>),
    Failed(String),
}

#[cfg(windows)]
static FETCH_WORKER: OnceLock<FetchWorker> = OnceLock::new();

/// Returns the single persistent WebView worker, starting it on first use. Creation failures are
/// cached too, so a broken environment never spawns hidden windows in a loop.
#[cfg(windows)]
fn fetch_worker() -> Result<&'static mpsc::Sender<FetchJob>, String> {
    let worker = FETCH_WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<FetchJob>();
        let (init_tx, init_rx) = mpsc::channel::<Result<(), String>>();
        let spawned = std::thread::Builder::new()
            .name("pp-webview-fetch".to_owned())
            .spawn(move || webview_worker_main(rx, init_tx));
        match spawned {
            Ok(_) => match init_rx.recv_timeout(Duration::from_secs(25)) {
                Ok(Ok(())) => FetchWorker::Ready(tx),
                Ok(Err(e)) => FetchWorker::Failed(e),
                Err(_) => FetchWorker::Failed("the background browser worker did not start in time".to_owned()),
            },
            Err(e) => FetchWorker::Failed(format!("could not start the background browser worker ({e})")),
        }
    });
    match worker {
        FetchWorker::Ready(tx) => Ok(tx),
        FetchWorker::Failed(e) => Err(e.clone()),
    }
}

#[cfg(windows)]
fn webview_fetch(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Result<(u16, String), String> {
    let tx = fetch_worker()?;
    let (reply_tx, reply_rx) = mpsc::channel();
    let job = FetchJob {
        op: FetchOp::Http {
            method: method.to_owned(),
            url: url.to_owned(),
            headers: headers.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect(),
            body: body.map(str::to_owned),
        },
        reply: reply_tx,
    };
    tx.send(job).map_err(|_| "the background browser worker stopped".to_owned())?;
    reply_rx
        .recv_timeout(Duration::from_secs(50))
        .unwrap_or_else(|_| Err("the background browser did not answer".to_owned()))
}

/// Clear a provider's cookies in the shared persistent WebView2 profile through the existing
/// background worker (no new windows). Used on disconnect and before a fresh sign-in.
pub fn clear_provider_cookies(provider: Provider) -> Result<(), String> {
    #[cfg(windows)]
    {
        let tx = fetch_worker()?;
        let (reply_tx, reply_rx) = mpsc::channel();
        let job = FetchJob {
            op: FetchOp::ClearCookies { provider },
            reply: reply_tx,
        };
        tx.send(job).map_err(|_| "the background browser worker stopped".to_owned())?;
        match reply_rx.recv_timeout(Duration::from_secs(50)) {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("the background browser did not answer".to_owned()),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = provider;
        Ok(())
    }
}

/// Drops `tao`/`wry` internals (source paths like `C:\...\tao-0.38.0\...\file.rs:line:col`
/// and the `.cargo\registry` suffix) from an error, keeping only the actual message.
#[cfg(windows)]
fn clean_browser_error(raw: &str) -> String {
    // 1) Remove absolute Windows path tokens; tao/wry embed them in their Display output.
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < bytes.len() {
        let drive = bytes[i].is_ascii_alphabetic()
            && i + 2 < bytes.len()
            && bytes[i + 1] == b':'
            && (bytes[i + 2] == b'\\' || bytes[i + 2] == b'/')
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric());
        if drive {
            let mut j = i + 3;
            while j < bytes.len()
                && !bytes[j].is_ascii_whitespace()
                && !matches!(bytes[j], b')' | b'(' | b'"' | b'\'' | b',' | b';')
            {
                j += 1;
            }
            i = j;
            if i < bytes.len() && bytes[i] == b':' {
                i += 1;
            }
            continue;
        }
        let ch = raw[i..].chars().next().unwrap_or('\u{FFFD}');
        out.push(ch);
        i += ch.len_utf8();
    }
    // 2) Relative source suffix: ` at path/file.rs:12: ` -> `: `.
    while let Some(pos) = out.find(" at ") {
        let rest = &out[pos + 4..];
        let Some(rs) = rest.find(".rs:") else { break };
        let after = &rest[rs + 4..];
        let digits = after.len() - after.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits == 0 || !after[digits..].starts_with(": ") {
            break;
        }
        out = format!("{}: {}", &out[..pos], &after[digits + 2..]);
    }
    // 3) Collapse whitespace and drop a dangling "at" left where the path was removed.
    let mut cleaned = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.ends_with(" at") {
        cleaned.truncate(cleaned.len() - 3);
    }
    let cleaned = cleaned.trim_end_matches([' ', ':', ',']).trim().to_owned();
    if cleaned.is_empty() { raw.trim().to_owned() } else { cleaned }
}

/// One hidden WebView (its own EventLoop, window, WebView2 profile and SoundCloud page) lives for
/// the whole process lifetime and serves every `soundcloud_web_fetch` request one at a time.
#[cfg(windows)]
fn webview_worker_main(rx: mpsc::Receiver<FetchJob>, init: mpsc::Sender<Result<(), String>>) {
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};
    use tao::{
        event::{Event, WindowEvent},
        event_loop::{ControlFlow, EventLoopBuilder},
        platform::{
            run_return::EventLoopExtRunReturn,
            windows::{EventLoopBuilderExtWindows, WindowBuilderExtWindows},
        },
        window::WindowBuilder,
    };
    use wry::WebViewBuilder;

    const START_URL: &str = "https://soundcloud.com/you/library";
    const TIMEOUT: Duration = Duration::from_secs(40);
    const READY_SETTLE: Duration = Duration::from_millis(450);
    const POLL_JS: &str = r#"
(function () {
  var a = window.__ppAct;
  var out = { origin: String(location.origin || ""), ready: String(document.readyState || ""), act: null };
  if (a && typeof a === "object") {
    out.act = { id: Number(a.id) || 0, state: String(a.state || ""), status: Number(a.status) || 0, body: String(a.body || "") };
  }
  return JSON.stringify(out);
})()
"#;

    fn js_str(v: &str) -> String {
        serde_json::to_string(v).unwrap_or_else(|_| "\"\"".to_owned())
    }

    fn begin_job(
        method: String,
        url: String,
        headers: Vec<(String, String)>,
        body: Option<String>,
        reply: mpsc::Sender<Result<(u16, String), String>>,
        id: u64,
    ) -> (Active, String) {
        let mut hdr_map = serde_json::Map::new();
        for (k, v) in &headers {
            hdr_map.insert(k.clone(), serde_json::Value::String(v.clone()));
        }
        let headers_json = serde_json::Value::Object(hdr_map).to_string();
        let body_js = match &body {
            Some(b) => js_str(b),
            None => "null".to_owned(),
        };
        // Each request gets its own `__ppAct.id`; the poll only accepts the matching id, so a late
        // reply from a previous job can never be mistaken for the current one.
        let start_js = format!(
            r#"(function () {{
  window.__ppAct = {{ id: {id}, state: "pending", status: 0, body: "" }};
  try {{
    fetch({url}, {{
      method: {method},
      credentials: "include",
      headers: {headers},
      body: {body},
      redirect: "follow"
    }}).then(function (r) {{
      r.text().then(function (t) {{
        window.__ppAct = {{ id: {id}, state: "done", status: r.status, body: String(t).slice(0, 400000) }};
      }}).catch(function (e) {{
        window.__ppAct = {{ id: {id}, state: "error", status: 0, body: String(e) }};
      }});
    }}).catch(function (e) {{
      window.__ppAct = {{ id: {id}, state: "error", status: 0, body: String(e) }};
    }});
  }} catch (e) {{
    window.__ppAct = {{ id: {id}, state: "error", status: 0, body: String(e) }};
  }}
  return "started";
}})()"#,
            id = id,
            url = js_str(&url),
            method = js_str(&method),
            headers = headers_json,
            body = body_js,
        );
        (
            Active {
                reply,
                started: Instant::now(),
                id,
                fired: false,
                ready_since: None,
                last_seen: String::from("no reply from page yet"),
            },
            start_js,
        )
    }

    struct Active {
        reply: mpsc::Sender<Result<(u16, String), String>>,
        started: Instant,
        id: u64,
        fired: bool,
        ready_since: Option<Instant>,
        last_seen: String,
    }

    let mut builder = EventLoopBuilder::<()>::new();
    builder.with_any_thread(true);
    let mut event_loop = builder.build();
    let window = match WindowBuilder::new()
        .with_window_classname("PixelPlayerActionWindow")
        .with_title("PixelPlayer")
        .with_inner_size(tao::dpi::LogicalSize::new(480.0_f64, 320.0))
        .with_visible(false)
        .build(&event_loop)
    {
        Ok(w) => w,
        Err(e) => {
            let _ = init.send(Err(format!(
                "could not open the background browser window ({})",
                clean_browser_error(&e.to_string())
            )));
            return;
        }
    };
    // Same WebView2 profile as the sign-in window: the fetch carries its session cookies.
    let mut web_context = shared_web_context();
    let webview = match WebViewBuilder::new_with_web_context(&mut web_context)
        .with_url(START_URL)
        .with_visible(false)
        .with_navigation_handler(|url| {
            url.starts_with("https://") || url.starts_with("http://") || url.starts_with("about:")
        })
        .build(&window)
    {
        Ok(w) => w,
        Err(e) => {
            let _ = init.send(Err(format!(
                "the embedded browser is unavailable ({})",
                clean_browser_error(&e.to_string())
            )));
            return;
        }
    };
    if init.send(Ok(())).is_err() {
        return;
    }

    let mut active: Option<Active> = None;
    let mut active_js = String::new();
    let mut queue: VecDeque<FetchJob> = VecDeque::new();
    let mut seq: u64 = 0;
    let slot: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let mut poll_inflight = false;
    let mut last_poll: Option<Instant> = None;

    let _ = event_loop.run_return(|event, _, control_flow| {
        *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(60));
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if let Some(a) = active.take() {
                    let _ = a.reply.send(Err("browser window was closed".to_owned()));
                }
                for job in queue.drain(..) {
                    let _ = job.reply.send(Err("browser window was closed".to_owned()));
                }
            }
            Event::NewEvents(_) => {
                while let Ok(job) = rx.try_recv() {
                    queue.push_back(job);
                }
                if active.is_none() {
                    while let Some(job) = queue.pop_front() {
                        match job.op {
                            FetchOp::ClearCookies { provider } => {
                                let res = clear_provider_cookies_in(&webview, provider)
                                    .map(|_| (204u16, String::new()));
                                let _ = job.reply.send(res);
                            }
                            FetchOp::Http { method, url, headers, body } => {
                                seq += 1;
                                let (a, js) = begin_job(method, url, headers, body, job.reply, seq);
                                active = Some(a);
                                active_js = js;
                                poll_inflight = false;
                                *slot.lock().unwrap_or_else(|e| e.into_inner()) = None;
                                break;
                            }
                        }
                    }
                }
                let Some(a) = active.as_mut() else { return };
                let now = Instant::now();
                if now.duration_since(a.started) > TIMEOUT {
                    let seen = a.last_seen.clone();
                    if let Some(done) = active.take() {
                        let _ = done.reply.send(Err(format!("timed out ({seen})")));
                    }
                    return;
                }
                if !poll_inflight && last_poll.is_none_or(|t| t.elapsed() >= Duration::from_millis(120)) {
                    let s2 = slot.clone();
                    poll_inflight = true;
                    last_poll = Some(now);
                    let _ = webview.evaluate_script_with_callback(POLL_JS, move |raw| {
                        if let Ok(mut g) = s2.lock() {
                            *g = Some(raw);
                        }
                    });
                }
                let fresh = if poll_inflight {
                    slot.lock().unwrap_or_else(|e| e.into_inner()).take()
                } else {
                    None
                };
                let Some(raw) = fresh else { return };
                poll_inflight = false;
                // WebView2 hands back the JSON encoding of the script result; the script itself
                // returns a JSON string, so unwrap one layer before reading the status object.
                let decoded: String = serde_json::from_str::<String>(&raw).unwrap_or(raw);
                let Ok(st) = serde_json::from_str::<serde_json::Value>(&decoded) else {
                    a.last_seen = "page returned an unreadable status".to_owned();
                    return;
                };
                let origin = st.get("origin").and_then(|v| v.as_str()).unwrap_or("");
                let ready = st.get("ready").and_then(|v| v.as_str()).unwrap_or("");
                let act = st.get("act").filter(|v| v.is_object());
                a.last_seen = format!(
                    "origin={origin} ready={ready} act={}",
                    act.map(|v| v.get("state").and_then(|s| s.as_str()).unwrap_or("-").to_owned())
                        .unwrap_or_else(|| "none".to_owned())
                );
                if !a.fired && origin == "https://soundcloud.com" && ready == "complete" {
                    let since = *a.ready_since.get_or_insert_with(Instant::now);
                    // Small settle window so the page's own DataDome script is live before the
                    // fetch leaves the WebView.
                    if since.elapsed() >= READY_SETTLE {
                        a.fired = true;
                        poll_inflight = false;
                        let _ = webview.evaluate_script(&active_js);
                        return;
                    }
                }
                let mut finish: Option<Result<(u16, String), String>> = None;
                if let Some(act) = act {
                    let id = act.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
                    if a.fired && id == a.id {
                        match act.get("state").and_then(|v| v.as_str()).unwrap_or("") {
                            "done" => {
                                let status = act.get("status").and_then(|v| v.as_u64()).unwrap_or(0) as u16;
                                let body = act.get("body").and_then(|v| v.as_str()).unwrap_or("").to_owned();
                                finish = Some(Ok((status, body)));
                            }
                            "error" => {
                                let body = act.get("body").and_then(|v| v.as_str()).unwrap_or("");
                                finish = Some(Err(format!("request failed: {}", clean_browser_error(body))));
                            }
                            _ => {}
                        }
                    }
                }
                if let Some(res) = finish {
                    if let Some(done) = active.take() {
                        let _ = done.reply.send(res);
                    }
                }
            }
            _ => {}
        }
    });
}

#[cfg(all(test, windows))]
mod tests {
    use super::clean_browser_error;

    #[test]
    fn strips_tao_and_cargo_paths_from_browser_errors() {
        let raw = "failed to create webview at C:\\Users\\skywin\\.cargo\\registry\\src\\tao-0.38.0\\src\\platform_impl\\windows\\webview2.rs:120:9";
        assert_eq!(clean_browser_error(raw), "failed to create webview");
        let raw2 = "WebView2 error: The operation completed successfully. (os error -2147023738) at C:\\Users\\skywin\\.cargo\\registry\\src\\wry-0.58.2\\src\\webview2\\mod.rs:850:5";
        assert_eq!(
            clean_browser_error(raw2),
            "WebView2 error: The operation completed successfully. (os error -2147023738)"
        );
        assert_eq!(clean_browser_error("plain error"), "plain error");
    }
}
