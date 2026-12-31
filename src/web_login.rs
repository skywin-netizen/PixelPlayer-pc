// Seamless sign-in through an embedded WebView (wry + tao).
//
// Each sign-in opens its own small native window on a separate thread, pointing at the provider's
// login page. The window is polled for the provider's session cookie (`oauth_token` for
// SoundCloud, `sp_dc` for Spotify); the moment it appears the cookie is verified through the
// provider API, the window closes and the linked account travels back through the channel.

use crate::accounts::{self, Link, Provider};
use std::time::{Duration, Instant};

/// Give up after five minutes of waiting for the user to finish signing in.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);
/// How often the WebView cookie jar is inspected.
const COOKIE_POLL: Duration = Duration::from_millis(250);

/// Open the provider's WebView sign-in window and block until the session cookie is captured
/// (or the user closes the window / the timeout expires), then verify it against the provider.
pub fn login(provider: Provider) -> Result<Link, String> {
    let session = open_login_window(provider)?;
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

#[cfg(windows)]
fn open_login_window(provider: Provider) -> Result<String, String> {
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
        .map_err(|e| format!("could not open the sign-in window ({e})"))?;

    let webview = WebViewBuilder::new()
        .with_url(provider.login_url())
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
                "the embedded browser is unavailable ({e}); install Microsoft Edge WebView2 Runtime and try again"
            )
        })?;

    let started = Instant::now();
    let mut session: Option<String> = None;
    let mut cancelled = false;
    let mut timed_out = false;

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
                if let Ok(cookies) = webview.cookies_for_url(provider.cookie_url()) {
                    if let Some(value) = accounts::pick_cookie(
                        provider,
                        cookies.iter().map(|c| (c.name(), c.value())),
                    ) {
                        session = Some(value);
                        *control_flow = ControlFlow::Exit;
                        return;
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
fn open_login_window(_provider: Provider) -> Result<String, String> {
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
fn webview_fetch(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Result<(u16, String), String> {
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
    const POLL_JS: &str = r#"
(function () {
  var a = window.__ppAct;
  var out = { origin: String(location.origin || ""), ready: String(document.readyState || ""), act: null };
  if (a && typeof a === "object") {
    out.act = { state: String(a.state || ""), status: Number(a.status) || 0, body: String(a.body || "") };
  }
  return JSON.stringify(out);
})()
"#;

    let js_str = |v: &str| serde_json::to_string(v).unwrap_or_else(|_| "\"\"".to_owned());
    let mut hdr_map = serde_json::Map::new();
    for (k, v) in headers {
        hdr_map.insert((*k).to_owned(), serde_json::Value::String((*v).to_owned()));
    }
    let headers_json = serde_json::Value::Object(hdr_map).to_string();
    let body_js = match body {
        Some(b) => js_str(b),
        None => "null".to_owned(),
    };
    let start_js = format!(
        r#"(function () {{
  if (window.__ppAct && window.__ppAct.state === "pending") {{ return "pending"; }}
  window.__ppAct = {{ state: "pending", status: 0, body: "" }};
  try {{
    fetch({url}, {{
      method: {method},
      credentials: "include",
      headers: {headers},
      body: {body},
      redirect: "follow"
    }}).then(function (r) {{
      r.text().then(function (t) {{
        window.__ppAct = {{ state: "done", status: r.status, body: String(t).slice(0, 400000) }};
      }}).catch(function (e) {{
        window.__ppAct = {{ state: "error", status: 0, body: String(e) }};
      }});
    }}).catch(function (e) {{
      window.__ppAct = {{ state: "error", status: 0, body: String(e) }};
    }});
  }} catch (e) {{
    window.__ppAct = {{ state: "error", status: 0, body: String(e) }};
  }}
  return "started";
}})()"#,
        url = js_str(url),
        method = js_str(method),
        headers = headers_json,
        body = body_js,
    );

    let mut builder = EventLoopBuilder::<()>::new();
    builder.with_any_thread(true);
    let mut event_loop = builder.build();
    let window = WindowBuilder::new()
        .with_window_classname("PixelPlayerActionWindow")
        .with_title("PixelPlayer")
        .with_inner_size(tao::dpi::LogicalSize::new(480.0_f64, 320.0))
        .with_visible(false)
        .build(&event_loop)
        .map_err(|e| format!("could not open the background browser window ({e})"))?;
    // Reuse the sign-in window's WebView2 profile so the fetch carries the same session cookies.
    // `PIXELPLAYER_WEBVIEW_DIR` lets tests point at a scratch profile instead.
    let mut web_context = match std::env::var_os("PIXELPLAYER_WEBVIEW_DIR") {
        Some(dir) => wry::WebContext::new(Some(std::path::PathBuf::from(dir))),
        None => match std::env::current_exe() {
            Ok(exe) => {
                let mut dir = exe.into_os_string();
                dir.push(".WebView2");
                wry::WebContext::new(Some(std::path::PathBuf::from(dir)))
            }
            Err(_) => wry::WebContext::default(),
        },
    };
    let built = WebViewBuilder::new_with_web_context(&mut web_context)
        .with_url(START_URL)
        .with_visible(false)
        .with_navigation_handler(|url| {
            url.starts_with("https://") || url.starts_with("http://") || url.starts_with("about:")
        })
        .build(&window);
    let webview = match built {
        Ok(w) => w,
        Err(e) => return Err(format!("the embedded browser is unavailable ({e})")),
    };

    let started = Instant::now();
    let slot: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let mut inflight = false;
    let mut last_issue: Option<Instant> = None;
    let mut fired = false;
    let mut ready_since: Option<Instant> = None;
    let mut result: Option<(u16, String)> = None;
    let mut failure: Option<String> = None;
    let mut last_seen = String::from("no reply from page yet");

    // `run_return` keeps the player's own event loop alive; this hidden loop closes itself as soon
    // as the fetch settles or the timeout expires.
    let _ = event_loop.run_return(|event, _, control_flow| {
        *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(120));
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                failure.get_or_insert_with(|| "browser window was closed".to_owned());
                *control_flow = ControlFlow::Exit;
            }
            Event::NewEvents(_) => {
                if started.elapsed() > TIMEOUT {
                    failure.get_or_insert_with(|| format!("timed out ({last_seen})"));
                    *control_flow = ControlFlow::Exit;
                    return;
                }
                let mut fresh: Option<String> = None;
                if inflight {
                    if let Ok(mut g) = slot.lock() {
                        if let Some(raw) = g.take() {
                            fresh = Some(raw);
                            inflight = false;
                        }
                    }
                }
                if !inflight && last_issue.is_none_or(|t| t.elapsed() >= Duration::from_millis(140)) {
                    let slot2 = slot.clone();
                    inflight = true;
                    last_issue = Some(Instant::now());
                    let _ = webview.evaluate_script_with_callback(POLL_JS, move |raw| {
                        if let Ok(mut g) = slot2.lock() {
                            *g = Some(raw);
                        }
                    });
                }
                let Some(raw) = fresh else { return };
                // WebView2 hands back the JSON encoding of the script result; the script itself
                // returns a JSON string, so unwrap one layer before reading the status object.
                let decoded: String = serde_json::from_str::<String>(&raw).unwrap_or(raw);
                let Ok(st) = serde_json::from_str::<serde_json::Value>(&decoded) else {
                    last_seen = "page returned an unreadable status".to_owned();
                    return;
                };
                let origin = st.get("origin").and_then(|v| v.as_str()).unwrap_or("");
                let ready = st.get("ready").and_then(|v| v.as_str()).unwrap_or("");
                last_seen = format!(
                    "origin={origin} ready={ready} act={}",
                    st.get("act")
                        .map(|a| a.get("state").and_then(|v| v.as_str()).unwrap_or("-").to_owned())
                        .unwrap_or_else(|| "none".to_owned())
                );
                let on_sc = origin == "https://soundcloud.com";
                if on_sc && ready == "complete" {
                    if ready_since.is_none() {
                        ready_since = Some(Instant::now());
                    }
                    // Small settle window so the page's own DataDome script is live before the
                    // fetch leaves the WebView.
                    if !fired && ready_since.is_some_and(|t| t.elapsed() >= Duration::from_millis(450)) {
                        fired = true;
                        let _ = webview.evaluate_script(&start_js);
                        return;
                    }
                }
                if let Some(act) = st.get("act").filter(|a| a.is_object()) {
                    let state = act.get("state").and_then(|v| v.as_str()).unwrap_or("");
                    if state == "done" {
                        let status = act.get("status").and_then(|v| v.as_u64()).unwrap_or(0) as u16;
                        let body = act.get("body").and_then(|v| v.as_str()).unwrap_or("").to_owned();
                        result = Some((status, body));
                        *control_flow = ControlFlow::Exit;
                    } else if state == "error" {
                        let body = act.get("body").and_then(|v| v.as_str()).unwrap_or("").to_owned();
                        failure = Some(format!("request failed: {body}"));
                        *control_flow = ControlFlow::Exit;
                    }
                }
            }
            _ => {}
        }
    });
    drop(webview);
    drop(window);

    match result {
        Some(r) => Ok(r),
        None => Err(failure.unwrap_or_else(|| "no response from SoundCloud".to_owned())),
    }
}
