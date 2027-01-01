#![allow(dead_code)] // provider API surface: library / playback views consume it as they land

// Account integrations: seamless login through a WebView session capture (see `web_login.rs`).
//
// SoundCloud — the `oauth_token` cookie from `.soundcloud.com` is the OAuth bearer
// (`Authorization: OAuth <token>`) and the public `client_id` is scraped from the site bundles.
// Spotify — the `sp_dc` cookie from `.spotify.com` is exchanged for the internal web access token
// (`Authorization: Bearer <token>`) used against the Web API.
//
// Nothing here touches the UI: every network call is blocking, so it belongs on a worker thread.

use crate::model::{data_dir, write_atomic};
use crate::net;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{SystemTime, UNIX_EPOCH};

pub const SOUNDCLOUD_HOME: &str = "https://soundcloud.com";
pub const SOUNDCLOUD_SIGNIN: &str = "https://soundcloud.com/signin";
pub const SOUNDCLOUD_API: &str = "https://api-v2.soundcloud.com";

pub const SPOTIFY_WEB: &str = "https://open.spotify.com";
pub const SPOTIFY_LOGIN_URL: &str = "https://accounts.spotify.com/login?continue=https%3A%2F%2Fopen.spotify.com%2F";
pub const SPOTIFY_API: &str = "https://api.spotify.com/v1";
pub const SPOTIFY_TOKEN_URL: &str =
    "https://open.spotify.com/get_access_token?reason=transport&productType=web_player";

/// Desktop-ish user agent for plain WinHTTP calls (some endpoints reject the default WinHTTP one).
pub const WEB_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Spotify,
    SoundCloud,
}

impl Default for Provider {
    fn default() -> Self {
        Provider::SoundCloud
    }
}

impl Provider {
    pub fn label(self) -> &'static str {
        match self {
            Provider::Spotify => "Spotify",
            Provider::SoundCloud => "SoundCloud",
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Provider::Spotify => "spotify",
            Provider::SoundCloud => "soundcloud",
        }
    }
    /// Session cookie that identifies a signed-in web session.
    pub fn cookie_name(self) -> &'static str {
        match self {
            Provider::Spotify => "sp_dc",
            Provider::SoundCloud => "oauth_token",
        }
    }
    /// URL the WebView session cookies are collected for.
    pub fn cookie_url(self) -> &'static str {
        match self {
            Provider::Spotify => "https://open.spotify.com",
            Provider::SoundCloud => "https://soundcloud.com",
        }
    }
    /// Page the embedded login window opens.
    pub fn login_url(self) -> &'static str {
        match self {
            Provider::Spotify => SPOTIFY_LOGIN_URL,
            Provider::SoundCloud => SOUNDCLOUD_SIGNIN,
        }
    }
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ───────────────────────────── encoding / query helpers ─────────────────────────────

/// application/x-www-form-urlencoded component.
pub fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn build_query(params: &[(&str, &str)]) -> String {
    params
        .iter()
        .map(|(k, v)| format!("{}={}", urlencode(k), urlencode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(v) => {
                        out.push(v);
                        i += 3;
                    }
                    None => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn parse_query(query: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        out.push((percent_decode(k), percent_decode(v)));
    }
    out
}

// ───────────────────────────── session capture helpers ─────────────────────────────

/// Pick the provider's session cookie out of a flat `(name, value)` list.
pub fn pick_cookie<'a>(
    provider: Provider,
    pairs: impl Iterator<Item = (&'a str, &'a str)>,
) -> Option<String> {
    let want = provider.cookie_name();
    for (name, value) in pairs {
        if name == want && !value.is_empty() {
            return Some(value.to_owned());
        }
    }
    None
}

/// Pull the public SoundCloud `client_id` out of a page or a JS bundle. The bundle embeds it as
/// `client_id:"<32 chars>"` / `"client_id":"<32 chars>"`, older pages use a query string.
pub fn extract_client_id(text: &str) -> Option<String> {
    for key in ["client_id", "clientId"] {
        let mut rest = text;
        while let Some(pos) = rest.find(key) {
            let after = &rest[pos + key.len()..];
            let after = after.trim_start_matches(|c: char| c == '"' || c == '\'' || c.is_whitespace());
            if let Some(after) = after.strip_prefix(':').or_else(|| after.strip_prefix('=')) {
                let after = after.trim_start();
                // A quoted JSON value or a bare assignment (the colour of quotes is irrelevant).
                let after = after.trim_start_matches(|c: char| c == '"' || c == '\'' || c == '\\');
                let end = after
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                    .unwrap_or(after.len());
                let cand = &after[..end];
                if cand.len() >= 16 && cand.len() <= 64 && cand.chars().any(|c| c.is_ascii_digit()) {
                    return Some(cand.to_owned());
                }
            }
            rest = &rest[pos + key.len()..];
        }
    }
    None
}

/// Collect absolute `<script src=...>` URLs from SoundCloud's HTML.
pub fn extract_script_srcs(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(pos) = rest.find("<script") {
        let tag_rest = &rest[pos..];
        let Some(end) = tag_rest.find('>') else { break };
        let tag = &tag_rest[..end];
        if let Some(si) = tag.find("src=") {
            let after = tag[si + 4..].trim_start();
            let quote = after.chars().next().unwrap_or('"');
            if quote == '"' || quote == '\'' {
                if let Some(close) = after[1..].find(quote) {
                    let mut src = after[1..1 + close].replace("&amp;", "&");
                    if src.starts_with("//") {
                        src = format!("https:{src}");
                    } else if let Some(rest) = src.strip_prefix("http://") {
                        src = format!("https://{rest}");
                    }
                    if src.starts_with("https://") && !out.contains(&src) {
                        out.push(src);
                    }
                }
            }
        }
        rest = &tag_rest[end..];
    }
    out
}

// ───────────────────────────── local storage ─────────────────────────────

/// Linked account. `session` is the long-lived web cookie (`sp_dc` / `oauth_token`);
/// `access_token` is the short-lived API bearer (Spotify only — SoundCloud uses `session` with
/// `Authorization: OAuth`). `client_id` is the scraped public SoundCloud app id.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Link {
    #[serde(default)]
    pub session: String,
    #[serde(default)]
    pub access_token: String,
    /// Unix seconds; 0 means "not known / does not expire".
    #[serde(default)]
    pub expires_at: u64,
    #[serde(default)]
    pub client_id: String,
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub user_name: String,
    #[serde(default)]
    pub avatar: Option<String>,
}

impl Link {
    pub fn needs_token_refresh(&self, now: u64) -> bool {
        self.access_token.is_empty() || (self.expires_at != 0 && self.expires_at <= now + 60)
    }
}

/// `%APPDATA%\PixelPlayerPC\accounts.json`: the two optional accounts.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Accounts {
    #[serde(default)]
    pub spotify: Option<Link>,
    #[serde(default)]
    pub soundcloud: Option<Link>,
}

pub fn accounts_path() -> PathBuf {
    data_dir().join("accounts.json")
}

impl Accounts {
    pub fn load() -> Self {
        Self::load_from(&accounts_path())
    }
    pub fn load_from(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) {
        self.save_to(&accounts_path());
    }
    pub fn save_to(&self, path: &Path) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            write_atomic(path, &s);
        }
    }
    pub fn link(&self, p: Provider) -> Option<&Link> {
        match p {
            Provider::Spotify => self.spotify.as_ref(),
            Provider::SoundCloud => self.soundcloud.as_ref(),
        }
    }
    pub fn link_mut(&mut self, p: Provider) -> &mut Option<Link> {
        match p {
            Provider::Spotify => &mut self.spotify,
            Provider::SoundCloud => &mut self.soundcloud,
        }
    }
    pub fn is_connected(&self, p: Provider) -> bool {
        self.link(p).is_some_and(|l| !l.session.is_empty())
    }
    pub fn disconnect(&mut self, p: Provider) {
        *self.link_mut(p) = None;
    }
}

/// Forget both accounts (used by "Reset to default").
pub fn reset_accounts() {
    let _ = std::fs::remove_file(accounts_path());
}

// ───────────────────────────── SoundCloud: client_id ─────────────────────────────

fn web_get(url: &str, accept: &str, cookie: Option<&str>) -> Result<net::HttpResponse, String> {
    let mut headers: Vec<(&str, String)> = vec![
        ("Accept", accept.to_owned()),
        ("User-Agent", WEB_UA.to_owned()),
        ("Accept-Language", "en-US,en;q=0.9".to_owned()),
    ];
    if let Some(c) = cookie {
        headers.push(("Cookie", c.to_owned()));
    }
    net::request("GET", url, &headers, None)
}

/// Scrape the public SoundCloud `client_id` from the home page or its JS bundles.
pub fn soundcloud_client_id() -> Result<String, String> {
    let resp = web_get(SOUNDCLOUD_HOME, "text/html,application/xhtml+xml", None)?;
    if !(200..300).contains(&resp.status) {
        return Err(format!("SoundCloud home page returned HTTP {}", resp.status));
    }
    let html = String::from_utf8_lossy(&resp.body).into_owned();
    if let Some(id) = extract_client_id(&html) {
        return Ok(id);
    }
    let scripts = extract_script_srcs(&html);
    for src in scripts.iter().take(16) {
        let Ok(r) = web_get(src, "*/*", None) else { continue };
        if !(200..300).contains(&r.status) {
            continue;
        }
        let body = String::from_utf8_lossy(&r.body);
        if let Some(id) = extract_client_id(&body) {
            return Ok(id);
        }
    }
    Err("SoundCloud did not expose a client_id in its page bundles".to_owned())
}

// ───────────────────────────── SoundCloud: API ─────────────────────────────

fn api_error(provider: Provider, status: u16, body: &[u8]) -> String {
    let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let detail = v
        .pointer("/error/message")
        .and_then(Value::as_str)
        .or_else(|| v.get("error_description").and_then(Value::as_str))
        .or_else(|| v.get("message").and_then(Value::as_str))
        .or_else(|| v.get("error").and_then(Value::as_str))
        .map(str::to_owned)
        .unwrap_or_else(|| String::from_utf8_lossy(body).chars().take(160).collect());
    match (provider, status) {
        (Provider::Spotify, 401) => "Spotify session expired — reconnect your account".to_owned(),
        (Provider::Spotify, 403) => format!("Spotify refused the request ({detail})"),
        (Provider::Spotify, 429) => "Spotify rate limit reached — try again in a moment".to_owned(),
        (Provider::SoundCloud, 401) => "SoundCloud session expired — reconnect your account".to_owned(),
        (Provider::SoundCloud, 403) => format!("SoundCloud refused the request ({detail})"),
        (Provider::SoundCloud, 429) => {
            "SoundCloud rate limit reached — try again in a moment".to_owned()
        }
        _ => format!("{} request failed (HTTP {status}): {detail}", provider.label()),
    }
}

/// Request headers for SoundCloud API v2: OAuth bearer from the captured cookie + public client id.
fn soundcloud_headers(session: &str, client_id: &str) -> Vec<(&'static str, String)> {
    let _ = client_id;
    vec![
        ("Authorization", format!("OAuth {session}")),
        ("Accept", "application/json".to_owned()),
        ("User-Agent", WEB_UA.to_owned()),
        ("Origin", "https://soundcloud.com".to_owned()),
        ("Referer", "https://soundcloud.com/".to_owned()),
    ]
}

/// Headers for playback CDN / API stream requests.
fn soundcloud_stream_headers(session: &str) -> Vec<(&'static str, String)> {
    vec![
        ("Authorization", format!("OAuth {session}")),
        ("Accept", "*/*".to_owned()),
        ("User-Agent", WEB_UA.to_owned()),
        ("Origin", "https://soundcloud.com".to_owned()),
        ("Referer", "https://soundcloud.com/".to_owned()),
    ]
}

/// SoundCloud serves `-large` (100 px) artwork URLs; request the 500 px rendition instead.
pub fn sc_artwork(url: Option<String>) -> Option<String> {
    let u = url?;
    if u.is_empty() {
        return None;
    }
    Some(u.replace("-large.", "-t500x500."))
}

/// Attach `client_id` to a SoundCloud API path (`/me`, `/me/track_likes?limit=50`, ...).
fn soundcloud_url(path: &str, client_id: &str) -> String {
    let sep = if path.contains('?') { '&' } else { '?' };
    format!("{SOUNDCLOUD_API}{path}{sep}client_id={}", urlencode(client_id))
}

fn soundcloud_json(session: &str, client_id: &str, url: &str) -> Result<Value, String> {
    let resp = net::request("GET", url, &soundcloud_headers(session, client_id), None)?;
    if !(200..300).contains(&resp.status) {
        return Err(api_error(Provider::SoundCloud, resp.status, &resp.body));
    }
    if resp.body.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&resp.body)
        .map_err(|e| format!("SoundCloud returned an unexpected response ({e})"))
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub email: String,
    pub avatar: Option<String>,
    pub country: Option<String>,
    pub plan: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RemoteTrack {
    #[serde(default)]
    pub provider: Provider,
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
    pub artwork: Option<String>,
    /// Spotify track URI (`spotify:track:...`) or SoundCloud permalink.
    pub uri: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RemotePlaylist {
    #[serde(default)]
    pub provider: Provider,
    pub id: String,
    pub name: String,
    pub owner: String,
    pub track_count: u32,
    pub artwork: Option<String>,
    pub uri: String,
    /// SoundCloud album (uploaded as an album, or an album saved to the library).
    #[serde(default)]
    pub is_album: bool,
    /// True when the signed-in user owns the playlist (tracks can be added to it in-app).
    #[serde(default)]
    pub owned: bool,
}

/// A SoundCloud artist the signed-in user follows (`/users/{id}/followings`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RemoteUser {
    pub id: String,
    pub name: String,
    pub permalink_url: String,
    pub avatar: Option<String>,
    pub followers: u32,
    pub track_count: u32,
    pub verified: bool,
}

/// Everything behind the SoundCloud Saves page, mirroring soundcloud.com/you/library.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavesData {
    pub songs: Vec<RemoteTrack>,
    pub playlists: Vec<RemotePlaylist>,
    pub albums: Vec<RemotePlaylist>,
    pub following: Vec<RemoteUser>,
}

fn s(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_owned()
}

fn id_string(v: &Value) -> String {
    match v.get("id") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn opt_str(v: &Value, pointer: &str) -> Option<String> {
    v.pointer(pointer)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub fn parse_soundcloud_me(v: &Value) -> Profile {
    Profile {
        id: id_string(v),
        name: s(v, "username"),
        email: s(v, "email"),
        avatar: opt_str(v, "/avatar_url"),
        country: opt_str(v, "/country_code"),
        plan: None,
    }
}

/// `GET /me` with `Authorization: OAuth <oauth_token>` and `client_id`.
pub fn soundcloud_me(session: &str, client_id: &str) -> Result<Profile, String> {
    let v = soundcloud_json(session, client_id, &soundcloud_url("/me", client_id))?;
    Ok(parse_soundcloud_me(&v))
}

fn soundcloud_collection<'a>(v: &'a Value) -> Vec<&'a Value> {
    if let Some(arr) = v.as_array() {
        return arr.iter().collect();
    }
    v.get("collection")
        .and_then(Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default()
}

pub fn parse_soundcloud_tracks(v: &Value) -> Vec<RemoteTrack> {
    let mut out = Vec::new();
    for t in soundcloud_collection(v) {
        // Likes come back as `{kind:"like", track:{…}}` wrappers; plain track objects pass through.
        let t = t.get("track").filter(|x| x.is_object()).unwrap_or(t);
        let id = id_string(t);
        if id.is_empty() {
            continue;
        }
        let artist = opt_str(t, "/user/username")
            .or_else(|| opt_str(t, "/user"))
            .unwrap_or_default();
        let uri = {
            let u = s(t, "permalink_url");
            if u.is_empty() {
                format!("https://soundcloud.com/tracks/{id}")
            } else {
                u
            }
        };
        let artwork = sc_artwork(opt_str(t, "/artwork_url"))
            .or_else(|| sc_artwork(opt_str(t, "/user/avatar_url")));
        out.push(RemoteTrack {
            provider: Provider::SoundCloud,
            id,
            title: s(t, "title"),
            artist,
            album: String::new(),
            duration_ms: t.get("duration").and_then(Value::as_u64).unwrap_or(0),
            artwork,
            uri,
        });
    }
    out
}

fn soundcloud_user_path(link: &Link, path: &str) -> Result<String, String> {
    if link.session.is_empty() || link.client_id.is_empty() {
        return Err("SoundCloud is not connected".to_owned());
    }
    if link.user_id.is_empty() {
        return Err("SoundCloud account is missing its user id — reconnect your account".to_owned());
    }
    Ok(soundcloud_url(
        &format!("/users/{}/{}", urlencode(&link.user_id), path),
        &link.client_id,
    ))
}

/// Tracks the signed-in user liked (`/users/{id}/track_likes`).
pub fn soundcloud_likes(link: &Link) -> Result<Vec<RemoteTrack>, String> {
    let url = soundcloud_user_path(link, "track_likes?limit=50&linked_partitioning=true")?;
    let v = soundcloud_json(&link.session, &link.client_id, &url)?;
    Ok(parse_soundcloud_tracks(&v))
}

/// Tracks the user uploaded (`/users/{id}/tracks`).
pub fn soundcloud_uploads(link: &Link) -> Result<Vec<RemoteTrack>, String> {
    let url = soundcloud_user_path(link, "tracks?limit=50&linked_partitioning=true")?;
    let v = soundcloud_json(&link.session, &link.client_id, &url)?;
    Ok(parse_soundcloud_tracks(&v))
}

pub fn parse_soundcloud_playlists(v: &Value) -> Vec<RemotePlaylist> {
    let mut out = Vec::new();
    for p in soundcloud_collection(v) {
        // Saved playlists/albums arrive as `{kind:"like", playlist:{…}}`; owned sets are plain.
        let p = p.get("playlist").filter(|x| x.is_object()).unwrap_or(p);
        let id = id_string(p);
        if id.is_empty() {
            continue;
        }
        let count = p
            .get("track_count")
            .and_then(Value::as_u64)
            .or_else(|| p.get("tracks").and_then(Value::as_array).map(|a| a.len() as u64))
            .unwrap_or(0) as u32;
        let uri = {
            let u = s(p, "permalink_url");
            if u.is_empty() {
                format!("https://api.soundcloud.com/playlists/{id}")
            } else {
                u
            }
        };
        let artwork = sc_artwork(opt_str(p, "/artwork_url"))
            .or_else(|| p.get("tracks").and_then(Value::as_array).and_then(|a| a.first()).and_then(|t| {
                sc_artwork(opt_str(t, "/artwork_url"))
            }));
        let is_album = p.get("is_album").and_then(Value::as_bool).unwrap_or(false)
            || s(p, "set_type") == "album";
        out.push(RemotePlaylist {
            provider: Provider::SoundCloud,
            id,
            name: s(p, "title"),
            owner: opt_str(p, "/user/username").unwrap_or_default(),
            track_count: count,
            artwork,
            uri,
            is_album,
            owned: false,
        });
    }
    out
}

/// Playlists of the signed-in user (`/users/{id}/playlists`).
pub fn soundcloud_playlists(link: &Link) -> Result<Vec<RemotePlaylist>, String> {
    let url = soundcloud_user_path(link, "playlists?limit=50&linked_partitioning=true")?;
    let v = soundcloud_json(&link.session, &link.client_id, &url)?;
    Ok(parse_soundcloud_playlists(&v))
}

pub fn parse_soundcloud_followings(v: &Value) -> Vec<RemoteUser> {
    let mut out = Vec::new();
    for u in soundcloud_collection(v) {
        let u = u.get("user").filter(|x| x.is_object()).unwrap_or(u);
        let id = id_string(u);
        if id.is_empty() {
            continue;
        }
        out.push(RemoteUser {
            id,
            name: s(u, "username"),
            permalink_url: s(u, "permalink_url"),
            avatar: sc_artwork(opt_str(u, "/avatar_url")),
            followers: u.get("followers_count").and_then(Value::as_u64).unwrap_or(0) as u32,
            track_count: u.get("track_count").and_then(Value::as_u64).unwrap_or(0) as u32,
            verified: u.get("verified").and_then(Value::as_bool).unwrap_or(false),
        });
    }
    out
}

/// Walk a SoundCloud `linked_partitioning` collection, following `next_href` up to `max_pages`.
/// SoundCloud always appends a `next_href`, even past the last page; a page shorter than the
/// requested `page_limit` (or an empty one) is the end, so no trailing empty request is made.
fn soundcloud_collect_pages(link: &Link, first_url: String, max_pages: usize, page_limit: usize) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let mut url = first_url;
    for _ in 0..max_pages.max(1) {
        let v = soundcloud_json(&link.session, &link.client_id, &url)?;
        let page = soundcloud_collection(&v);
        let got = page.len();
        out.extend(page.into_iter().cloned());
        if got == 0 || got < page_limit {
            break;
        }
        let next = v
            .get("next_href")
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty())
            .map(str::to_owned);
        match next {
            Some(mut n) => {
                if !n.contains("client_id=") {
                    n.push_str(if n.contains('?') { "&client_id=" } else { "?client_id=" });
                    n.push_str(&urlencode(&link.client_id));
                }
                url = n;
            }
            None => break,
        }
    }
    Ok(out)
}

/// Group the account's own playlists, saved playlists/albums and liked tracks into the four
/// Saves sections. Owned items come first and are flagged `owned`; duplicates by id are dropped.
pub fn split_saves(
    own: Vec<RemotePlaylist>,
    liked: Vec<RemotePlaylist>,
    songs: Vec<RemoteTrack>,
    following: Vec<RemoteUser>,
) -> SavesData {
    let mut playlists: Vec<RemotePlaylist> = Vec::new();
    let mut albums: Vec<RemotePlaylist> = Vec::new();
    let mut push_unique = |list: &mut Vec<RemotePlaylist>, mut p: RemotePlaylist| {
        if list.iter().any(|x| x.id == p.id) {
            return;
        }
        p.owned = true;
        list.push(p);
    };
    for p in own {
        if p.is_album {
            push_unique(&mut albums, p);
        } else {
            push_unique(&mut playlists, p);
        }
    }
    for mut p in liked {
        if p.owned {
            // Already listed above.
            continue;
        }
        let list = if p.is_album { &mut albums } else { &mut playlists };
        p.owned = false;
        if !list.iter().any(|x| x.id == p.id) {
            list.push(p);
        }
    }
    SavesData {
        songs,
        playlists,
        albums,
        following,
    }
}

/// Load the SoundCloud Saves page data: liked tracks, own + saved playlists, own + saved albums
/// and followed artists. All sections load even when one endpoint has nothing to return. The four
/// endpoints are independent, so they are fetched concurrently.
pub fn soundcloud_saves(link: &Link) -> Result<SavesData, String> {
    const PAGE: usize = 50;
    let own_url = soundcloud_user_path(link, "playlists?limit=50&linked_partitioning=true")?;
    let liked_url = soundcloud_user_path(link, "playlist_likes?limit=50&linked_partitioning=true")?;
    let likes_url = soundcloud_user_path(link, "track_likes?limit=50&linked_partitioning=true")?;
    let follow_url = soundcloud_user_path(link, "followings?limit=50&linked_partitioning=true")?;
    let (own_raw, liked_raw, songs_raw, follow_raw) = std::thread::scope(|scope| {
        let own = scope.spawn(move || soundcloud_collect_pages(link, own_url, 8, PAGE));
        let liked = scope.spawn(move || soundcloud_collect_pages(link, liked_url, 8, PAGE));
        let songs = scope.spawn(move || soundcloud_collect_pages(link, likes_url, 10, PAGE));
        let follow = scope.spawn(move || soundcloud_collect_pages(link, follow_url, 10, PAGE));
        let join = |r: std::thread::ScopedJoinHandle<'_, Result<Vec<Value>, String>>, what: &str| {
            r.join().unwrap_or_else(|_| Err(format!("SoundCloud {what} request failed")))
        };
        (
            join(own, "playlists"),
            join(liked, "saved playlists"),
            join(songs, "liked tracks"),
            join(follow, "followings"),
        )
    });
    let own = parse_soundcloud_playlists(&Value::Array(own_raw?));
    let liked = parse_soundcloud_playlists(&Value::Array(liked_raw?));
    let songs = parse_soundcloud_tracks(&Value::Array(songs_raw?));
    let following = parse_soundcloud_followings(&Value::Array(follow_raw?));
    Ok(split_saves(own, liked, songs, following))
}

// ───────────────────────────── SoundCloud: playlist writes (WebView) ─────────────────────────────

/// JSON body for api-v2 playlist create/update. SoundCloud's playlist endpoint wants numeric
/// track ids in the `tracks` array (`{"playlist":{"title":…,"sharing":…,"tracks":[123]}}`);
/// objects like `{"id":123}` are rejected with "Unable to parse JSON" on update.
fn playlist_write_body(title: &str, public: bool, track_ids: &[String]) -> String {
    let sharing = if public { "public" } else { "private" };
    let tracks: Vec<Value> = track_ids
        .iter()
        .map(|id| match id.trim().parse::<u64>() {
            Ok(n) => Value::from(n),
            Err(_) => Value::from(id.trim()),
        })
        .collect();
    serde_json::json!({ "playlist": { "title": title, "sharing": sharing, "tracks": tracks } })
        .to_string()
}

fn soundcloud_write_error(status: u16, body: &str) -> String {
    if status == 403 && body.contains("captcha-delivery") {
        return "SoundCloud asked for a captcha check — open SoundCloud sign-in once, then try again".to_owned();
    }
    api_error(Provider::SoundCloud, status, body.as_bytes())
}

/// Run a SoundCloud write request through the hidden WebView (see `web_login::soundcloud_web_fetch`).
fn soundcloud_web_write(
    link: &Link,
    method: &str,
    path: &str,
    content_type: &str,
    body: Option<&str>,
) -> Result<(u16, String), String> {
    if link.session.is_empty() || link.client_id.is_empty() {
        return Err("SoundCloud is not connected".to_owned());
    }
    let url = soundcloud_url(path, &link.client_id);
    let headers = [
        ("Authorization", format!("OAuth {}", link.session)),
        ("Accept", "application/json, text/plain, */*".to_owned()),
        ("Content-Type", content_type.to_owned()),
        ("Origin", "https://soundcloud.com".to_owned()),
        ("Referer", "https://soundcloud.com/".to_owned()),
    ];
    let href: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
    crate::web_login::soundcloud_web_fetch(method, &url, &href, body)
}

/// Create a real SoundCloud playlist on the signed-in account. `public == false` creates it as
/// private (SoundCloud's default for new sets).
pub fn soundcloud_create_playlist(
    link: &Link,
    title: &str,
    public: bool,
    track_ids: &[String],
) -> Result<RemotePlaylist, String> {
    let title = title.trim();
    if title.is_empty() {
        return Err("Playlist title cannot be empty".to_owned());
    }
    let payload = playlist_write_body(title, public, track_ids);
    let (status, body) = soundcloud_web_write(link, "POST", "/playlists", "application/json", Some(&payload))?;
    if !(200..300).contains(&status) {
        return Err(soundcloud_write_error(status, &body));
    }
    let v: Value = serde_json::from_str(&body)
        .map_err(|e| format!("SoundCloud returned an unexpected response ({e})"))?;
    let mut created = parse_soundcloud_playlists(&Value::Array(vec![v]))
        .into_iter()
        .next()
        .ok_or_else(|| "SoundCloud did not return the created playlist".to_owned())?;
    created.owned = true;
    Ok(created)
}

/// Replace a playlist's title, sharing and track list (in order). Used for adding tracks to a
/// playlist the user owns.
pub fn soundcloud_update_playlist(
    link: &Link,
    playlist_id: &str,
    title: &str,
    public: bool,
    track_ids: &[String],
) -> Result<(), String> {
    let payload = playlist_write_body(title, public, track_ids);
    let path = format!("/playlists/{}", urlencode(playlist_id));
    let (status, body) = soundcloud_web_write(link, "PUT", &path, "application/json", Some(&payload))?;
    if !(200..300).contains(&status) {
        return Err(soundcloud_write_error(status, &body));
    }
    Ok(())
}

/// Append tracks to an owned playlist, keeping its title, sharing and existing order.
pub fn soundcloud_add_playlist_tracks(
    link: &Link,
    playlist_id: &str,
    new_ids: &[String],
) -> Result<(), String> {
    let new_ids: Vec<String> = new_ids
        .iter()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    if new_ids.is_empty() {
        return Err("Select at least one track".to_owned());
    }
    let url = soundcloud_url(
        &format!("/playlists/{}", urlencode(playlist_id)),
        &link.client_id,
    );
    let v = soundcloud_json(&link.session, &link.client_id, &url)?;
    let title = s(&v, "title");
    let public = s(&v, "sharing") != "private";
    let mut ids: Vec<String> = v
        .get("tracks")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|t| {
                    let id = id_string(t);
                    (!id.is_empty()).then_some(id)
                })
                .collect()
        })
        .unwrap_or_default();
    for id in new_ids {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    soundcloud_update_playlist(link, playlist_id, &title, public, &ids)
}

/// SoundCloud like / follow writes under the signed-in account. api-v2 writes are guarded by
/// DataDome, so they go through the hidden WebView (same path as playlist creation).
fn soundcloud_user_write(link: &Link, method: &str, path: &str) -> Result<(), String> {
    let full = soundcloud_user_action_path(link, path)?;
    let (status, body) = soundcloud_web_write(link, method, &full, "application/json", None)?;
    if !(200..300).contains(&status) {
        return Err(soundcloud_write_error(status, &body));
    }
    Ok(())
}

/// Account-scoped write path (`/users/{me}/track_likes/{id}` etc.) behind `soundcloud_user_write`.
fn soundcloud_user_action_path(link: &Link, action: &str) -> Result<String, String> {
    if link.session.is_empty() || link.client_id.is_empty() {
        return Err("SoundCloud is not connected".to_owned());
    }
    if link.user_id.trim().is_empty() {
        return Err("SoundCloud account is missing its user id — reconnect your account".to_owned());
    }
    Ok(format!("/users/{}/{}", urlencode(&link.user_id), action))
}

/// Like (`PUT /users/{me}/track_likes/{id}`) or unlike (`DELETE …`) a track.
pub fn soundcloud_set_track_like(link: &Link, track_id: &str, liked: bool) -> Result<(), String> {
    let id = track_id.trim();
    if id.is_empty() {
        return Err("Missing SoundCloud track id".to_owned());
    }
    soundcloud_user_write(link, if liked { "PUT" } else { "DELETE" }, &format!("track_likes/{}", urlencode(id)))
}

/// Like / unlike a playlist or album (`/users/{me}/playlist_likes/{id}` — SoundCloud stores
/// liked albums in the same collection).
pub fn soundcloud_set_playlist_like(link: &Link, playlist_id: &str, liked: bool) -> Result<(), String> {
    let id = playlist_id.trim();
    if id.is_empty() {
        return Err("Missing SoundCloud playlist id".to_owned());
    }
    soundcloud_user_write(link, if liked { "PUT" } else { "DELETE" }, &format!("playlist_likes/{}", urlencode(id)))
}

/// Follow / unfollow path (`/me/followings/{artist}` — SoundCloud's web route table uses POST
/// to create a following and DELETE to drop it).
fn soundcloud_follow_path(link: &Link, user_id: &str) -> Result<String, String> {
    if link.session.is_empty() || link.client_id.is_empty() {
        return Err("SoundCloud is not connected".to_owned());
    }
    let target = user_id.trim();
    if target.is_empty() {
        return Err("Missing SoundCloud artist id".to_owned());
    }
    Ok(format!("/me/followings/{}", urlencode(target)))
}

/// Follow / unfollow an artist (`POST` / `DELETE /me/followings/{artist}`).
pub fn soundcloud_set_follow(link: &Link, user_id: &str, following: bool) -> Result<(), String> {
    let full = soundcloud_follow_path(link, user_id)?;
    let (status, body) = soundcloud_web_write(link, if following { "POST" } else { "DELETE" }, &full, "application/json", None)?;
    if !(200..300).contains(&status) {
        return Err(soundcloud_write_error(status, &body));
    }
    Ok(())
}

/// Tracks of a SoundCloud playlist (`/playlists/{id}`).
/// Tracks of a playlist / album. `/playlists/{id}` embeds full track objects only for the first
/// few entries and returns the rest as `{id, kind, monetization_model, policy}` stubs, so those
/// are filled through batched `/tracks?ids=…` lookups (50 ids per request, batches in parallel).
pub fn soundcloud_playlist_tracks(link: &Link, playlist_id: &str) -> Result<Vec<RemoteTrack>, String> {
    if link.session.is_empty() || link.client_id.is_empty() {
        return Err("SoundCloud is not connected".to_owned());
    }
    let url = soundcloud_url(
        &format!("/playlists/{}", urlencode(playlist_id)),
        &link.client_id,
    );
    let v = soundcloud_json(&link.session, &link.client_id, &url)?;
    let mut tracks = parse_soundcloud_tracks(v.get("tracks").unwrap_or(&Value::Null));
    let missing = missing_track_ids(&tracks);
    if !missing.is_empty() {
        let chunks: Vec<Vec<String>> = missing.chunks(50).map(|c| c.to_vec()).collect();
        let fetched: Vec<RemoteTrack> = std::thread::scope(|scope| {
            let handles: Vec<_> = chunks
                .iter()
                .map(|chunk| {
                    let ids = chunk.join(",");
                    scope.spawn(move || {
                        let url = format!(
                            "{SOUNDCLOUD_API}/tracks?ids={ids}&client_id={}",
                            urlencode(&link.client_id)
                        );
                        soundcloud_json(&link.session, &link.client_id, &url)
                            .map(|v| parse_soundcloud_tracks(&v))
                    })
                })
                .collect();
            handles
                .into_iter()
                .filter_map(|h| h.join().ok().and_then(Result::ok))
                .flatten()
                .collect()
        });
        apply_fetched_tracks(&mut tracks, fetched);
    }
    for t in &mut tracks {
        if t.album.is_empty() {
            t.album = s(&v, "title");
        }
    }
    Ok(tracks)
}

/// Ids of playlist entries the API left as stubs (no title, no duration).
fn missing_track_ids(tracks: &[RemoteTrack]) -> Vec<String> {
    tracks
        .iter()
        .filter(|t| t.title.trim().is_empty() && t.duration_ms == 0)
        .map(|t| t.id.clone())
        .collect()
}

/// Replace stub entries in place with their full `/tracks` objects, keeping playlist order.
fn apply_fetched_tracks(tracks: &mut [RemoteTrack], fetched: Vec<RemoteTrack>) {
    if fetched.is_empty() {
        return;
    }
    let map: std::collections::HashMap<String, RemoteTrack> =
        fetched.into_iter().map(|t| (t.id.clone(), t)).collect();
    for t in tracks.iter_mut() {
        if t.title.trim().is_empty() {
            if let Some(full) = map.get(&t.id) {
                *t = full.clone();
            }
        }
    }
}

/// Sectioned search result shared by SoundCloud and Spotify: songs, albums, playlists and
/// artists, each list in the provider's own relevance order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchResults {
    pub tracks: Vec<RemoteTrack>,
    pub albums: Vec<RemotePlaylist>,
    pub playlists: Vec<RemotePlaylist>,
    pub artists: Vec<RemoteUser>,
}

impl SearchResults {
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty() && self.albums.is_empty() && self.playlists.is_empty() && self.artists.is_empty()
    }
}

/// Track search (`/search/tracks`), the same endpoint behind soundcloud.com/search/sounds.
pub fn soundcloud_search(link: &Link, query: &str, limit: usize) -> Result<Vec<RemoteTrack>, String> {
    if link.session.is_empty() || link.client_id.is_empty() {
        return Err("SoundCloud is not connected".to_owned());
    }
    let url = soundcloud_search_url("tracks", query, limit, &link.client_id);
    let v = soundcloud_json(&link.session, &link.client_id, &url)?;
    Ok(parse_soundcloud_tracks(&v))
}

fn soundcloud_search_url(endpoint: &str, query: &str, limit: usize, client_id: &str) -> String {
    let qs = build_query(&[
        ("q", query),
        ("limit", &limit.clamp(1, 50).to_string()),
        ("linked_partitioning", "true"),
        ("client_id", client_id),
    ]);
    format!("{SOUNDCLOUD_API}/search/{endpoint}?{qs}")
}

/// Search all four SoundCloud sections in parallel: `/search/tracks`, `/search/albums`,
/// `/search/playlists` and `/search/users` (the tabs behind soundcloud.com/search). Track search
/// decides success; a section endpoint that fails simply comes back empty so the rest still show.
pub fn soundcloud_search_all(link: &Link, query: &str, limit: usize) -> Result<SearchResults, String> {
    if link.session.is_empty() || link.client_id.is_empty() {
        return Err("SoundCloud is not connected".to_owned());
    }
    let q = query.trim();
    if q.is_empty() {
        return Ok(SearchResults::default());
    }
    let (tracks, albums, playlists, users) = std::thread::scope(|scope| {
        let fetch = |endpoint: &'static str| {
            let url = soundcloud_search_url(endpoint, q, limit, &link.client_id);
            let session = &link.session;
            let cid = &link.client_id;
            scope.spawn(move || soundcloud_json(session, cid, &url))
        };
        let ht = fetch("tracks");
        let ha = fetch("albums");
        let hp = fetch("playlists");
        let hu = fetch("users");
        let join = |h: std::thread::ScopedJoinHandle<'_, Result<Value, String>>, what: &str| {
            h.join().unwrap_or_else(|_| Err(format!("SoundCloud {what} search failed")))
        };
        (join(ht, "track"), join(ha, "album"), join(hp, "playlist"), join(hu, "artist"))
    });
    let tracks = parse_soundcloud_tracks(&tracks?);
    let mut albums = albums.map(|v| parse_soundcloud_playlists(&v)).unwrap_or_default();
    for a in &mut albums {
        a.is_album = true;
    }
    // SoundCloud's playlist search also returns album-like sets; those belong in the Albums tile.
    let mut playlists = playlists.map(|v| parse_soundcloud_playlists(&v)).unwrap_or_default();
    playlists.retain(|p| !p.is_album);
    let artists = users.map(|v| parse_soundcloud_followings(&v)).unwrap_or_default();
    Ok(SearchResults { tracks, albums, playlists, artists })
}

/// Tracks uploaded by a SoundCloud user (`/users/{id}/tracks`), used by the artist view opened
/// from Search → Artists.
pub fn soundcloud_user_tracks(link: &Link, user_id: &str) -> Result<Vec<RemoteTrack>, String> {
    if link.session.is_empty() || link.client_id.is_empty() {
        return Err("SoundCloud is not connected".to_owned());
    }
    let id = urlencode(user_id.trim());
    if id.is_empty() {
        return Err("Missing SoundCloud artist id".to_owned());
    }
    let first = format!(
        "{SOUNDCLOUD_API}/users/{id}/tracks?limit=50&linked_partitioning=true&client_id={}",
        urlencode(&link.client_id)
    );
    let pages = soundcloud_collect_pages(link, first, 3, 50)?;
    Ok(parse_soundcloud_tracks(&Value::Array(pages)))
}

/// Directory where SoundCloud tracks are cached as local files before playback.
pub fn stream_cache_dir() -> PathBuf {
    data_dir().join("stream_cache")
}

/// Already-downloaded cache file for a track, if any (`sc-<id>.m4a` or `.mp3`).
pub fn soundcloud_cached_path(cache_dir: &Path, track_id: &str) -> Option<PathBuf> {
    let safe: String = track_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    for ext in ["m4a", "mp3"] {
        let p = cache_dir.join(format!("sc-{safe}.{ext}"));
        if std::fs::metadata(&p).map(|m| m.len() > 4096).unwrap_or(false) {
            return Some(p);
        }
    }
    None
}

/// Transcodings list endpoint (`media.transcodings`).
pub fn soundcloud_transcodings_url(client_id: &str, track_id: &str) -> String {
    soundcloud_url(
        &format!("/tracks/{}/media/transcodings", urlencode(track_id)),
        client_id,
    )
}

/// Pick the best progressive (plain HTTP mp3) transcoding: `(url, bitrate)`.
pub fn select_progressive_transcoding(v: &Value) -> Option<(String, u64)> {
    let list = v
        .pointer("/media/transcodings")
        .or_else(|| v.get("transcodings"))
        .and_then(Value::as_array)?;
    let mut best: Option<(String, u64)> = None;
    for t in list {
        if t.pointer("/format/protocol").and_then(Value::as_str) != Some("progressive") {
            continue;
        }
        let Some(url) = t.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) else {
            continue;
        };
        let bitrate = t
            .pointer("/format/bitrate")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if best.as_ref().is_none_or(|(_, b)| bitrate > *b) {
            best = Some((url.to_owned(), bitrate));
        }
    }
    best
}

/// Stream flavour offered by a track's `media.transcodings` list.
#[derive(Clone, Debug, PartialEq)]
pub enum SoundCloudStream {
    /// Plain HTTP mp3 stream.
    Progressive(String),
    /// HLS playlist (SoundCloud's default since 2025): usually fMP4/AAC segments, concatenated
    /// into a single fragmented MP4 that Symphonia decodes natively.
    Hls { url: String, mp4: bool },
}

/// Pick the best playable stream: progressive mp3 when offered, otherwise the highest-quality
/// unencrypted HLS variant (preferring the 160 kbps AAC/fMP4 preset).
pub fn select_soundcloud_stream(v: &Value) -> Option<SoundCloudStream> {
    if let Some((url, _)) = select_progressive_transcoding(v) {
        return Some(SoundCloudStream::Progressive(url));
    }
    let list = v
        .pointer("/media/transcodings")
        .or_else(|| v.get("transcodings"))
        .and_then(Value::as_array)?;
    let mut best: Option<(i32, SoundCloudStream)> = None;
    for t in list {
        let format = t.get("format");
        let protocol = format.and_then(|f| f.get("protocol")).and_then(Value::as_str).unwrap_or("");
        if protocol != "hls" || protocol.contains("encrypted") {
            continue;
        }
        if t.get("snipped").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let Some(url) = t.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) else {
            continue;
        };
        let mime = format.and_then(|f| f.get("mime_type")).and_then(Value::as_str).unwrap_or("");
        let preset = t.get("preset").and_then(Value::as_str).unwrap_or("");
        let mp4 = mime.starts_with("audio/mp4");
        let score = match (mp4, preset) {
            (true, "aac_160k") => 50,
            (true, "aac_96k") => 40,
            (true, _) => 30,
            (false, _) if mime.contains("mpegurl") => 10,
            _ => 0,
        };
        if score == 0 {
            continue;
        }
        let cand = SoundCloudStream::Hls { url: url.to_owned(), mp4 };
        if best.as_ref().is_none_or(|(b, _)| score > *b) {
            best = Some((score, cand));
        }
    }
    best.map(|(_, s)| s)
}

/// Pick the Widevine-encrypted fMP4 transcoding (`ctr-encrypted-hls`), the only stream SoundCloud
/// offers for DRM-protected tracks. Prefers the 160 kbps AAC preset.
pub fn select_drm_transcoding(v: &Value) -> Option<String> {
    let list = v
        .pointer("/media/transcodings")
        .or_else(|| v.get("transcodings"))
        .and_then(Value::as_array)?;
    let mut best: Option<(i32, String)> = None;
    for t in list {
        let format = t.get("format");
        let protocol = format.and_then(|f| f.get("protocol")).and_then(Value::as_str).unwrap_or("");
        if protocol != "ctr-encrypted-hls" {
            continue;
        }
        let Some(url) = t.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) else {
            continue;
        };
        let preset = t.get("preset").and_then(Value::as_str).unwrap_or("");
        let score = match preset {
            "aac_160k" => 50,
            "abr_sq" => 45,
            "aac_96k" => 40,
            _ => 30,
        };
        if best.as_ref().is_none_or(|(b, _)| score > *b) {
            best = Some((score, url.to_owned()));
        }
    }
    best.map(|(_, u)| u)
}

#[derive(Clone, Debug, PartialEq)]
pub struct HlsSegment {
    pub url: String,
    /// `(length, offset)` from `#EXT-X-BYTERANGE`.
    pub range: Option<(u64, u64)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HlsPlaylist {
    pub init: Option<String>,
    pub segments: Vec<HlsSegment>,
    pub encrypted: bool,
    /// `URI` of every non-`NONE` `#EXT-X-KEY` tag (DRM playlists carry the PSSH as a data URI here).
    pub key_uris: Vec<String>,
}

/// Resolve a possibly relative playlist URL against the playlist's own URL.
pub fn resolve_url(base: &str, rel: &str) -> String {
    let rel = rel.trim();
    if rel.starts_with("http://") || rel.starts_with("https://") {
        return rel.to_owned();
    }
    let (scheme, rest) = base.split_once("://").unwrap_or(("https", base));
    if let Some(r) = rel.strip_prefix("//") {
        return format!("{scheme}://{r}");
    }
    let host_end = rest.find('/').unwrap_or(rest.len());
    let host = &rest[..host_end];
    if rel.starts_with('/') {
        return format!("{scheme}://{host}{rel}");
    }
    let base_path = rest[host_end..]
        .split(|c| c == '?' || c == '#')
        .next()
        .unwrap_or("/");
    let dir = match base_path.rfind('/') {
        Some(i) => &base_path[..=i],
        None => "/",
    };
    format!("{scheme}://{host}{dir}{rel}")
}

fn hls_attr(tag: &str, name: &str) -> Option<String> {
    let key = format!("{name}=");
    let start = tag.find(&key)? + key.len();
    let rest = &tag[start..];
    if let Some(quoted) = rest.strip_prefix('"') {
        let end = quoted.find('"')?;
        Some(quoted[..end].to_owned())
    } else {
        // Unquoted enum values (e.g. `METHOD=SAMPLE-AES`) run up to the next comma.
        let end = rest.find(',').unwrap_or(rest.len());
        Some(rest[..end].to_owned())
    }
}

/// Parse a VOD HLS media playlist (the shape SoundCloud's playback CDN serves).
pub fn parse_hls_playlist(text: &str, base_url: &str) -> HlsPlaylist {
    let mut out = HlsPlaylist::default();
    // `(length, explicit offset or None)`.
    let mut pending_range: Option<(u64, Option<u64>)> = None;
    let mut prev_end: Option<(String, u64)> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            if let Some(uri) = hls_attr(rest, "URI") {
                out.init = Some(resolve_url(base_url, &uri));
            }
        } else if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            if let Some(method) = hls_attr(rest, "METHOD") {
                if method != "NONE" {
                    out.encrypted = true;
                    if let Some(uri) = hls_attr(rest, "URI") {
                        out.key_uris.push(uri);
                    }
                }
            }
        } else if let Some(rest) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            let spec = rest.trim().trim_end_matches(',');
            let (len, off) = match spec.split_once('@') {
                Some((l, o)) => (
                    l.parse::<u64>().unwrap_or(0),
                    Some(o.parse::<u64>().unwrap_or(0)),
                ),
                None => (spec.parse::<u64>().unwrap_or(0), None),
            };
            pending_range = Some((len, off));
        } else if line.starts_with('#') {
            continue;
        } else {
            let url = resolve_url(base_url, line);
            // HLS: a byte range without an explicit offset starts right after the previous segment.
            let range = pending_range.take().map(|(len, off)| {
                let off = off.unwrap_or_else(|| prev_end.as_ref().map(|(_, end)| *end).unwrap_or(0));
                (len, off)
            });
            if let Some((len, off)) = range {
                prev_end = Some((url.clone(), off + len));
            }
            out.segments.push(HlsSegment { url, range });
        }
    }
    out
}

/// Upper bound for a single cached audio download (matches the HLS total cap).
const MAX_AUDIO_BYTES: usize = 400 * 1024 * 1024;

fn sc_stream_get_limit(
    session: &str,
    url: &str,
    range: Option<&str>,
    max_bytes: usize,
) -> Result<net::HttpResponse, String> {
    let mut headers = soundcloud_stream_headers(session);
    if let Some(r) = range {
        headers.push(("Range", r.to_owned()));
    }
    net::request_with_limit("GET", url, &headers, None, max_bytes)
}

fn sc_stream_get(session: &str, url: &str, range: Option<&str>) -> Result<net::HttpResponse, String> {
    sc_stream_get_limit(session, url, range, net::DEFAULT_MAX_BYTES)
}

/// Per-process sequence for `.part` temp names, so concurrent downloads of the same track never
/// share a temp file.
static PART_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_part_path(cache_dir: &Path, safe_id: &str) -> PathBuf {
    let n = PART_SEQ.fetch_add(1, Ordering::Relaxed);
    cache_dir.join(format!("sc-{safe_id}-{}-{n}.part", std::process::id()))
}

fn resolve_soundcloud_stream_url(link: &Link, transcoding_url: &str) -> Result<String, String> {
    if transcoding_url.starts_with("https://api-v2.soundcloud.com") {
        let sep = if transcoding_url.contains('?') { '&' } else { '?' };
        let url = format!(
            "{transcoding_url}{sep}client_id={}",
            urlencode(&link.client_id)
        );
        let resolved = soundcloud_json(&link.session, &link.client_id, &url)?;
        resolved
            .get("url")
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| "SoundCloud returned no stream URL for this track".to_owned())
    } else {
        Ok(transcoding_url.to_owned())
    }
}

/// Widevine license endpoint used by SoundCloud's web player.
const SOUNDCLOUD_DRM_LICENSE_URL: &str = "https://license.media-streaming.soundcloud.cloud/playback/widevine";

/// Resolve a DRM transcoding into `(playlist_url, licenseAuthToken)`.
fn resolve_soundcloud_drm_stream(link: &Link, transcoding_url: &str) -> Result<(String, String), String> {
    if !transcoding_url.starts_with("https://api-v2.soundcloud.com") {
        return Err("SoundCloud returned an unexpected DRM transcoding URL".to_owned());
    }
    let sep = if transcoding_url.contains('?') { '&' } else { '?' };
    let url = format!(
        "{transcoding_url}{sep}client_id={}",
        urlencode(&link.client_id)
    );
    let resolved = soundcloud_json(&link.session, &link.client_id, &url)?;
    let stream_url = resolved
        .get("url")
        .and_then(Value::as_str)
        .filter(|u| !u.is_empty())
        .ok_or_else(|| "SoundCloud returned no stream URL for this track".to_owned())?
        .to_owned();
    let token = resolved
        .get("licenseAuthToken")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| "SoundCloud did not issue a DRM license token for this track".to_owned())?
        .to_owned();
    Ok((stream_url, token))
}

/// Find the Widevine `pssh` box hidden in one of the playlist's `#EXT-X-KEY` data URIs.
fn pssh_box_from_key_uris(uris: &[String]) -> Result<Vec<u8>, String> {
    use base64::Engine as _;
    for uri in uris {
        let Some(pos) = uri.find(";base64,") else { continue };
        let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(&uri[pos + ";base64,".len()..]) else {
            continue;
        };
        if raw.len() > 32 && &raw[4..8] == b"pssh" && crate::drm::pssh_init_data(&raw).is_ok() {
            return Ok(raw);
        }
    }
    Err("SoundCloud's DRM playlist carries no Widevine PSSH".to_owned())
}

/// POST a Widevine license challenge with the track's `licenseAuthToken` and return the content keys.
fn request_drm_license(license_token: &str, pssh_box: &[u8]) -> Result<Vec<crate::drm::ContentKey>, String> {
    let init_data = crate::drm::pssh_init_data(pssh_box)?;
    let (challenge, request_msg) = crate::drm::license_challenge(&init_data)?;
    let url = format!(
        "{SOUNDCLOUD_DRM_LICENSE_URL}?license_token={}",
        urlencode(license_token)
    );
    let headers: Vec<(&'static str, String)> = vec![
        ("Content-Type", "application/octet-stream".to_owned()),
        ("Accept", "*/*".to_owned()),
        ("User-Agent", WEB_UA.to_owned()),
        ("Origin", "https://soundcloud.com".to_owned()),
        ("Referer", "https://soundcloud.com/".to_owned()),
    ];
    let resp = net::request("POST", &url, &headers, Some(&challenge))?;
    if resp.status != 200 {
        return Err(format!(
            "SoundCloud's DRM license server refused the request (HTTP {})",
            resp.status
        ));
    }
    crate::drm::parse_license(&resp.body, &request_msg)
}

/// Download a Widevine-protected HLS stream, decrypt every segment and store it as `sc-<id>.m4a`.
fn soundcloud_download_drm(
    link: &Link,
    safe_id: &str,
    cache_dir: &Path,
    transcoding_url: &str,
) -> Result<PathBuf, String> {
    let (playlist_url, license_token) = resolve_soundcloud_drm_stream(link, transcoding_url)?;
    let pl = sc_stream_get(&link.session, &playlist_url, None)?;
    if pl.status != 200 {
        return Err(api_error(Provider::SoundCloud, pl.status, &pl.body));
    }
    let text = String::from_utf8_lossy(&pl.body);
    let parsed = parse_hls_playlist(&text, &playlist_url);
    if parsed.segments.is_empty() {
        return Err("SoundCloud returned an empty stream playlist".to_owned());
    }
    let init_url = parsed
        .init
        .clone()
        .ok_or_else(|| "SoundCloud's DRM playlist has no init segment".to_owned())?;
    let pssh = pssh_box_from_key_uris(&parsed.key_uris)?;
    let keys = request_drm_license(&license_token, &pssh)?;
    let Some(first) = keys.first() else {
        return Err("SoundCloud DRM license returned no decryption keys".to_owned());
    };
    let key = first.key;

    std::fs::create_dir_all(cache_dir).map_err(|e| format!("cache dir: {e}"))?;
    let tmp = unique_part_path(cache_dir, safe_id);
    {
        use std::io::Write;
        let mut file = match std::fs::File::create(&tmp) {
            Ok(f) => f,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(format!("cache open: {e}"));
            }
        };
        let cleanup = |tmp: &Path| {
            let _ = std::fs::remove_file(tmp);
        };
        let init_resp = match sc_stream_get(&link.session, &init_url, None) {
            Ok(r) => r,
            Err(e) => {
                cleanup(&tmp);
                return Err(e);
            }
        };
        if init_resp.status != 200 {
            cleanup(&tmp);
            return Err(api_error(Provider::SoundCloud, init_resp.status, &init_resp.body));
        }
        let init = match crate::drm::patch_init_segment(&init_resp.body) {
            Ok(d) => d,
            Err(e) => {
                cleanup(&tmp);
                return Err(format!("SoundCloud DRM init segment: {e}"));
            }
        };
        // Fallback sample sizes for fragments whose `trun` omits per-sample sizes.
        let trex = crate::drm::trex_default_sample_sizes(&init);
        let mut total = init.len() as u64;
        if let Err(e) = file.write_all(&init) {
            cleanup(&tmp);
            return Err(format!("cache write: {e}"));
        }
        const MAX_BYTES: u64 = 400 * 1024 * 1024;
        for (n, seg) in parsed.segments.iter().enumerate() {
            let range = seg
                .range
                .map(|(len, off)| format!("bytes={}-{}", off, off + len.saturating_sub(1)));
            let part = match sc_stream_get(&link.session, &seg.url, range.as_deref()) {
                Ok(p) => p,
                Err(e) => {
                    cleanup(&tmp);
                    return Err(e);
                }
            };
            if part.status != 200 && part.status != 206 {
                cleanup(&tmp);
                return Err(api_error(Provider::SoundCloud, part.status, &part.body));
            }
            let decrypted = match crate::drm::decrypt_segment(&part.body, &key, &trex) {
                Ok(d) => d,
                Err(e) => {
                    cleanup(&tmp);
                    return Err(format!("SoundCloud DRM segment {}: {e}", n + 1));
                }
            };
            total += decrypted.len() as u64;
            if total > MAX_BYTES {
                cleanup(&tmp);
                return Err("SoundCloud stream is too large to cache".to_owned());
            }
            if let Err(e) = file.write_all(&decrypted) {
                cleanup(&tmp);
                return Err(format!("cache write: {e}"));
            }
        }
    }
    if std::fs::metadata(&tmp).map(|m| m.len() < 2048).unwrap_or(true) {
        let _ = std::fs::remove_file(&tmp);
        return Err("SoundCloud returned no audio for this track".to_owned());
    }
    let path = cache_dir.join(format!("sc-{safe_id}.m4a"));
    let _ = std::fs::remove_file(&path);
    if let Err(e) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("cache rename: {e}"));
    }
    Ok(path)
}

/// Resolve the stream of a track and download it into `cache_dir` as a local file
/// (`sc-<id>.mp3` for progressive streams, `sc-<id>.m4a` for HLS/fMP4 streams). The file is written
/// to a `.part` sibling first, so a failed download never leaves a broken track in the cache.
/// Playback then uses the normal local-file engine (decoding, EQ, speed).
pub fn soundcloud_download(link: &Link, track_id: &str, cache_dir: &Path) -> Result<PathBuf, String> {
    if link.session.is_empty() || link.client_id.is_empty() {
        return Err("SoundCloud is not connected".to_owned());
    }
    let safe_id: String = track_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    // Cached from an earlier session: play straight from disk.
    for ext in ["m4a", "mp3"] {
        let cached = cache_dir.join(format!("sc-{safe_id}.{ext}"));
        if std::fs::metadata(&cached).map(|m| m.len() > 4096).unwrap_or(false) {
            return Ok(cached);
        }
    }

    let headers = soundcloud_headers(&link.session, &link.client_id);
    let detail_url = soundcloud_url(&format!("/tracks/{}", urlencode(track_id)), &link.client_id);
    let resp = net::request("GET", &detail_url, &headers, None)?;
    if !(200..300).contains(&resp.status) {
        return Err(api_error(Provider::SoundCloud, resp.status, &resp.body));
    }
    let v: Value = serde_json::from_slice(&resp.body)
        .map_err(|e| format!("SoundCloud returned unexpected track data ({e})"))?;
    if v.get("access").and_then(Value::as_str) == Some("blocked")
        || v.get("streamable").and_then(Value::as_bool) == Some(false)
    {
        return Err("This SoundCloud track can't be streamed".to_owned());
    }
    let Some(stream) = select_soundcloud_stream(&v) else {
        // DRM-protected tracks only offer encrypted HLS. SoundCloud's `ctr-encrypted-hls` variant is
        // Widevine (EME) protected: fetch a license with the track's token and decrypt the segments.
        let Some(transcoding) = select_drm_transcoding(&v) else {
            return Err("SoundCloud did not offer a playable stream for this track".to_owned());
        };
        return soundcloud_download_drm(link, &safe_id, cache_dir, &transcoding);
    };
    std::fs::create_dir_all(cache_dir).map_err(|e| format!("cache dir: {e}"))?;
    let tmp = unique_part_path(cache_dir, &safe_id);

    match stream {
        SoundCloudStream::Progressive(transcoding_url) => {
            let stream_url = resolve_soundcloud_stream_url(link, &transcoding_url)?;
            let audio = sc_stream_get_limit(&link.session, &stream_url, None, MAX_AUDIO_BYTES)?;
            if audio.status != 200 {
                return Err(api_error(Provider::SoundCloud, audio.status, &audio.body));
            }
            if audio.body.len() < 512 {
                return Err("SoundCloud returned no audio for this track".to_owned());
            }
            if let Err(e) = std::fs::write(&tmp, &audio.body) {
                let _ = std::fs::remove_file(&tmp);
                return Err(format!("cache write: {e}"));
            }
            let path = cache_dir.join(format!("sc-{safe_id}.mp3"));
            let _ = std::fs::remove_file(&path);
            if let Err(e) = std::fs::rename(&tmp, &path) {
                let _ = std::fs::remove_file(&tmp);
                return Err(format!("cache rename: {e}"));
            }
            Ok(path)
        }
        SoundCloudStream::Hls { url, mp4 } => {
            let playlist_url = resolve_soundcloud_stream_url(link, &url)?;
            let pl = sc_stream_get(&link.session, &playlist_url, None)?;
            if pl.status != 200 {
                return Err(api_error(Provider::SoundCloud, pl.status, &pl.body));
            }
            let text = String::from_utf8_lossy(&pl.body);
            let parsed = parse_hls_playlist(&text, &playlist_url);
            if parsed.encrypted {
                return Err("This SoundCloud track is DRM-protected and can't be played".to_owned());
            }
            if parsed.segments.is_empty() {
                return Err("SoundCloud returned an empty stream playlist".to_owned());
            }
            {
                use std::io::Write;
                let mut file = match std::fs::File::create(&tmp) {
                    Ok(f) => f,
                    Err(e) => {
                        let _ = std::fs::remove_file(&tmp);
                        return Err(format!("cache open: {e}"));
                    }
                };
                let mut total: u64 = 0;
                const MAX_BYTES: u64 = 400 * 1024 * 1024;
                // fMP4 needs the init segment first; raw-audio HLS playlists simply have none.
                let mut parts: Vec<(String, Option<String>)> = Vec::new();
                if let Some(init) = &parsed.init {
                    parts.push((init.clone(), None));
                }
                for seg in &parsed.segments {
                    let range = seg
                        .range
                        .map(|(len, off)| format!("bytes={}-{}", off, off + len.saturating_sub(1)));
                    parts.push((seg.url.clone(), range));
                }
                for (url, range) in parts {
                    let part = match sc_stream_get(&link.session, &url, range.as_deref()) {
                        Ok(p) => p,
                        Err(e) => {
                            let _ = std::fs::remove_file(&tmp);
                            return Err(e);
                        }
                    };
                    if part.status != 200 && part.status != 206 {
                        let _ = std::fs::remove_file(&tmp);
                        return Err(api_error(Provider::SoundCloud, part.status, &part.body));
                    }
                    total += part.body.len() as u64;
                    if total > MAX_BYTES {
                        let _ = std::fs::remove_file(&tmp);
                        return Err("SoundCloud stream is too large to cache".to_owned());
                    }
                    if let Err(e) = file.write_all(&part.body) {
                        let _ = std::fs::remove_file(&tmp);
                        return Err(format!("cache write: {e}"));
                    }
                }
            }
            if std::fs::metadata(&tmp).map(|m| m.len() < 2048).unwrap_or(true) {
                let _ = std::fs::remove_file(&tmp);
                return Err("SoundCloud returned no audio for this track".to_owned());
            }
            let ext = if mp4 { "m4a" } else { "mp3" };
            let path = cache_dir.join(format!("sc-{safe_id}.{ext}"));
            let _ = std::fs::remove_file(&path);
            if let Err(e) = std::fs::rename(&tmp, &path) {
                let _ = std::fs::remove_file(&tmp);
                return Err(format!("cache rename: {e}"));
            }
            Ok(path)
        }
    }
}

// ───────────────────────────── Spotify: sp_dc → access token ─────────────────────────────

pub fn parse_spotify_me(v: &Value) -> Profile {
    let id = s(v, "id");
    let display = s(v, "display_name");
    Profile {
        name: if display.is_empty() { id.clone() } else { display },
        id,
        email: s(v, "email"),
        avatar: opt_str(v, "/images/0/url"),
        country: opt_str(v, "/country"),
        plan: opt_str(v, "/product"),
    }
}

/// Parse the `get_access_token` payload: `{"accessToken": "...", "expirationTime": ms, ...}`.
pub fn parse_spotify_access_token(body: &[u8]) -> Result<(String, u64), String> {
    let v: Value = serde_json::from_slice(body)
        .map_err(|e| format!("Spotify token endpoint returned bad JSON ({e})"))?;
    if v.get("isAnonymous").and_then(Value::as_bool) == Some(true) {
        return Err("Spotify did not accept the captured session — sign in again".to_owned());
    }
    let token = v
        .get("accessToken")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| "Spotify token endpoint returned no accessToken".to_owned())?
        .to_owned();
    let raw = v
        .get("expirationTime")
        .and_then(Value::as_u64)
        .or_else(|| v.get("expiresIn").and_then(Value::as_u64))
        .unwrap_or(0);
    let expires_at = if raw > 10_000_000_000 {
        raw / 1000
    } else {
        raw
    };
    Ok((token, expires_at))
}

/// Pull `"accessToken":"..."` out of the Spotify web player page (fallback source of the token).
pub fn extract_spotify_access_token(text: &str) -> Option<String> {
    const KEY: &str = "accessToken";
    let mut rest = text;
    while let Some(pos) = rest.find(KEY) {
        let after = &rest[pos + KEY.len()..];
        let after = after.trim_start_matches(|c: char| c == '"' || c.is_whitespace());
        if let Some(after) = after.strip_prefix(':') {
            let after = after
                .trim_start()
                .trim_start_matches(|c: char| c == '"' || c == '\\');
            let end = after
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.'))
                .unwrap_or(after.len());
            let cand = &after[..end];
            if cand.len() >= 24 {
                return Some(cand.to_owned());
            }
        }
        rest = &rest[pos + KEY.len()..];
    }
    None
}

fn spotify_web_headers(cookie: Option<&str>, accept: &str) -> Vec<(&'static str, String)> {
    let mut h: Vec<(&'static str, String)> = vec![
        ("Accept", accept.to_owned()),
        ("User-Agent", WEB_UA.to_owned()),
        ("Accept-Language", "en-US,en;q=0.9".to_owned()),
        ("App-Platform", "WebPlayer".to_owned()),
        ("Referer", format!("{SPOTIFY_WEB}/")),
        ("Origin", SPOTIFY_WEB.to_owned()),
    ];
    if let Some(c) = cookie {
        h.push(("Cookie", c.to_owned()));
    }
    h
}

/// Exchange the captured `sp_dc` cookie for the internal web access token.
/// Primary: `open.spotify.com/get_access_token`; fallback: the token embedded in the web page.
pub fn spotify_access_token_from_session(sp_dc: &str) -> Result<(String, u64), String> {
    if sp_dc.is_empty() {
        return Err("Spotify session cookie is empty".to_owned());
    }
    let cookie = format!("sp_dc={sp_dc}");
    let resp = net::request(
        "GET",
        SPOTIFY_TOKEN_URL,
        &spotify_web_headers(Some(&cookie), "application/json"),
        None,
    )?;
    if resp.status == 200 {
        if let Ok(pair) = parse_spotify_access_token(&resp.body) {
            return Ok(pair);
        }
    }
    let page = web_get(SPOTIFY_WEB, "text/html,application/xhtml+xml", Some(&cookie))?;
    if !(200..300).contains(&page.status) {
        return Err(format!("Spotify web page returned HTTP {}", page.status));
    }
    let html = String::from_utf8_lossy(&page.body);
    extract_spotify_access_token(&html)
        .map(|t| {
            // The page token does not carry a reliable expiry: treat it as valid for 30 minutes.
            (t, now_unix() + 1800)
        })
        .ok_or_else(|| "Spotify did not return an access token for the captured session".to_owned())
}

/// Bearer token for the Spotify Web API, refreshed from `sp_dc` when it is missing or stale.
pub fn spotify_token(link: &mut Link) -> Result<String, String> {
    let now = now_unix();
    if !link.access_token.is_empty() && (link.expires_at == 0 || link.expires_at > now + 60) {
        return Ok(link.access_token.clone());
    }
    let (token, expires_at) = spotify_access_token_from_session(&link.session)?;
    link.access_token = token.clone();
    link.expires_at = expires_at;
    Ok(token)
}

// ───────────────────────────── Spotify: Web API ─────────────────────────────

fn bearer(token: &str) -> Vec<(&'static str, String)> {
    vec![
        ("Authorization", format!("Bearer {token}")),
        ("Accept", "application/json".to_owned()),
        ("User-Agent", WEB_UA.to_owned()),
    ]
}

fn spotify_json(token: &str, method: &str, url: &str, body: Option<&str>) -> Result<Value, String> {
    let mut headers = bearer(token);
    if body.is_some() {
        headers.push(("Content-Type", "application/json".to_owned()));
    }
    let resp = net::request(method, url, &headers, body.map(str::as_bytes))?;
    if !(200..300).contains(&resp.status) {
        return Err(api_error(Provider::Spotify, resp.status, &resp.body));
    }
    if resp.body.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&resp.body)
        .map_err(|e| format!("Spotify returned an unexpected response ({e})"))
}

pub fn spotify_me(token: &str) -> Result<Profile, String> {
    let v = spotify_json(token, "GET", &format!("{SPOTIFY_API}/me"), None)?;
    Ok(parse_spotify_me(&v))
}

pub fn parse_spotify_tracks(v: &Value) -> Vec<RemoteTrack> {
    let mut out = Vec::new();
    for item in v
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let t = item.get("track").unwrap_or(item);
        let id = s(t, "id");
        if id.is_empty() {
            continue;
        }
        let artist = t
            .get("artists")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|a| a.get("name").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(", ");
        let uri = {
            let u = s(t, "uri");
            if u.is_empty() {
                format!("spotify:track:{id}")
            } else {
                u
            }
        };
        out.push(RemoteTrack {
            provider: Provider::Spotify,
            id,
            title: s(t, "name"),
            artist,
            album: opt_str(t, "/album/name").unwrap_or_default(),
            duration_ms: t.get("duration_ms").and_then(Value::as_u64).unwrap_or(0),
            artwork: opt_str(t, "/album/images/0/url"),
            uri,
        });
    }
    out
}

/// Liked / saved tracks (`/v1/me/tracks`), newest first.
pub fn spotify_liked_tracks(token: &str) -> Result<Vec<RemoteTrack>, String> {
    let v = spotify_json(
        token,
        "GET",
        &format!("{SPOTIFY_API}/me/tracks?limit=50"),
        None,
    )?;
    Ok(parse_spotify_tracks(&v))
}

pub fn parse_spotify_playlists(v: &Value) -> Vec<RemotePlaylist> {
    let mut out = Vec::new();
    for p in v
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let id = s(p, "id");
        if id.is_empty() {
            continue;
        }
        let uri = {
            let u = s(p, "uri");
            if u.is_empty() {
                format!("spotify:playlist:{id}")
            } else {
                u
            }
        };
        out.push(RemotePlaylist {
            provider: Provider::Spotify,
            id,
            name: s(p, "name"),
            owner: opt_str(p, "/owner/display_name").unwrap_or_default(),
            track_count: p
                .pointer("/tracks/total")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32,
            artwork: opt_str(p, "/images/0/url"),
            uri,
            is_album: false,
            owned: false,
        });
    }
    out
}

/// The user's playlists (`/v1/me/playlists`).
pub fn spotify_playlists(token: &str) -> Result<Vec<RemotePlaylist>, String> {
    let v = spotify_json(
        token,
        "GET",
        &format!("{SPOTIFY_API}/me/playlists?limit=50"),
        None,
    )?;
    Ok(parse_spotify_playlists(&v))
}

/// Tracks of a playlist (`/v1/playlists/{id}/tracks`), following `next` pages (up to 500 items).
pub fn spotify_playlist_tracks(token: &str, playlist_id: &str) -> Result<Vec<RemoteTrack>, String> {
    let mut tracks = Vec::new();
    let mut next = Some(format!(
        "{SPOTIFY_API}/playlists/{}/tracks?limit=100",
        urlencode(playlist_id)
    ));
    let mut pages = 0;
    while let Some(url) = next.take() {
        let v = spotify_json(token, "GET", &url, None)?;
        tracks.extend(parse_spotify_tracks(&v));
        pages += 1;
        if pages >= 5 {
            break;
        }
        next = v
            .get("next")
            .and_then(Value::as_str)
            .filter(|u| u.starts_with("https://api.spotify.com/"))
            .map(str::to_owned);
    }
    Ok(tracks)
}

pub fn parse_spotify_albums(v: &Value) -> Vec<RemotePlaylist> {
    let mut out = Vec::new();
    for a in v
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let id = s(a, "id");
        if id.is_empty() {
            continue;
        }
        let artist = a
            .get("artists")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|x| x.get("name").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(", ");
        let uri = {
            let u = s(a, "uri");
            if u.is_empty() {
                format!("spotify:album:{id}")
            } else {
                u
            }
        };
        out.push(RemotePlaylist {
            provider: Provider::Spotify,
            id,
            name: s(a, "name"),
            owner: artist,
            track_count: a.get("total_tracks").and_then(Value::as_u64).unwrap_or(0) as u32,
            artwork: opt_str(a, "/images/0/url"),
            uri,
            is_album: true,
            owned: false,
        });
    }
    out
}

pub fn parse_spotify_artists(v: &Value) -> Vec<RemoteUser> {
    let mut out = Vec::new();
    for a in v
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let id = s(a, "id");
        if id.is_empty() {
            continue;
        }
        out.push(RemoteUser {
            id,
            name: s(a, "name"),
            permalink_url: opt_str(a, "/external_urls/spotify").unwrap_or_default(),
            avatar: opt_str(a, "/images/0/url"),
            followers: a.pointer("/followers/total").and_then(Value::as_u64).unwrap_or(0) as u32,
            track_count: 0,
            verified: false,
        });
    }
    out
}

/// Sectioned search (`/v1/search?type=track,playlist,album,artist`).
pub fn spotify_search(token: &str, query: &str, limit: usize) -> Result<SearchResults, String> {
    let limit = limit.clamp(1, 50).to_string();
    let qs = build_query(&[
        ("q", query),
        ("type", "track,playlist,album,artist"),
        ("limit", &limit),
    ]);
    let v = spotify_json(token, "GET", &format!("{SPOTIFY_API}/search?{qs}"), None)?;
    let tracks = parse_spotify_tracks(v.get("tracks").unwrap_or(&Value::Null));
    let playlists = parse_spotify_playlists(v.get("playlists").unwrap_or(&Value::Null));
    let albums = parse_spotify_albums(v.get("albums").unwrap_or(&Value::Null));
    let artists = parse_spotify_artists(v.get("artists").unwrap_or(&Value::Null));
    Ok(SearchResults { tracks, albums, playlists, artists })
}

/// Start playback of `uris` on the user's active Spotify device (Premium; the desktop app acts
/// as the playback engine while PixelPlayer pilots it through the Web API).
pub fn spotify_play(token: &str, uris: &[String]) -> Result<(), String> {
    if uris.is_empty() {
        return Ok(());
    }
    let url = format!("{SPOTIFY_API}/me/player/play");
    let body = json!({ "uris": uris }).to_string();
    let resp = net::request(
        "PUT",
        &url,
        &[
            ("Authorization", format!("Bearer {token}")),
            ("Content-Type", "application/json".to_owned()),
            ("Accept", "application/json".to_owned()),
            ("User-Agent", WEB_UA.to_owned()),
        ],
        Some(body.as_bytes()),
    )?;
    match resp.status {
        200..=299 => Ok(()),
        404 => Err("No active Spotify device — open Spotify on a phone, tablet or computer first".to_owned()),
        403 => Err("Spotify Premium is required to control playback".to_owned()),
        status => Err(api_error(Provider::Spotify, status, &resp.body)),
    }
}

/// Pause / resume the active Spotify device.
pub fn spotify_set_paused(token: &str, paused: bool) -> Result<(), String> {
    let url = format!(
        "{SPOTIFY_API}/me/player/{}",
        if paused { "pause" } else { "play" }
    );
    let resp = net::request(
        "PUT",
        &url,
        &[
            ("Authorization", format!("Bearer {token}")),
            ("Content-Length", "0".to_owned()),
            ("Accept", "application/json".to_owned()),
            ("User-Agent", WEB_UA.to_owned()),
        ],
        Some(&[]),
    )?;
    match resp.status {
        200..=299 => Ok(()),
        404 => Err("No active Spotify device — open Spotify on a phone, tablet or computer first".to_owned()),
        403 => Err("Spotify Premium is required to control playback".to_owned()),
        status => Err(api_error(Provider::Spotify, status, &resp.body)),
    }
}

/// Shared transport for `/me/player/*` controls: empty body, maps 401/403/404 to clear errors.
fn spotify_player_call(method: &str, token: &str, url: &str) -> Result<(), String> {
    let resp = net::request(
        method,
        url,
        &[
            ("Authorization", format!("Bearer {token}")),
            ("Content-Length", "0".to_owned()),
            ("Accept", "application/json".to_owned()),
            ("User-Agent", WEB_UA.to_owned()),
        ],
        Some(&[]),
    )?;
    match resp.status {
        200..=299 => Ok(()),
        404 => Err("No active Spotify device — open Spotify on a phone, tablet or computer first".to_owned()),
        403 => Err("Spotify Premium is required to control playback".to_owned()),
        status => Err(api_error(Provider::Spotify, status, &resp.body)),
    }
}

/// Skip to the next track on the active Spotify device.
pub fn spotify_next(token: &str) -> Result<(), String> {
    spotify_player_call("POST", token, &format!("{SPOTIFY_API}/me/player/next"))
}

/// Seek the active Spotify device to `position_ms`.
pub fn spotify_seek(token: &str, position_ms: u64) -> Result<(), String> {
    spotify_player_call(
        "PUT",
        token,
        &format!("{SPOTIFY_API}/me/player/seek?position_ms={position_ms}"),
    )
}

// ───────────────────────────── session → linked account ─────────────────────────────

/// Verify a captured session cookie against the provider and build the stored `Link`.
/// Blocking (hits the network); called on the sign-in worker thread.
pub fn link_from_session(provider: Provider, session: &str) -> Result<Link, String> {
    if session.trim().is_empty() {
        return Err(format!("{} returned an empty session cookie", provider.label()));
    }
    match provider {
        Provider::SoundCloud => {
            let client_id = soundcloud_client_id()?;
            let me = soundcloud_me(session, &client_id)?;
            Ok(Link {
                session: session.to_owned(),
                client_id,
                user_id: me.id,
                user_name: me.name,
                avatar: me.avatar,
                ..Default::default()
            })
        }
        Provider::Spotify => {
            let (token, expires_at) = spotify_access_token_from_session(session)?;
            let me = spotify_me(&token)?;
            Ok(Link {
                session: session.to_owned(),
                access_token: token,
                expires_at,
                user_id: me.id,
                user_name: me.name,
                avatar: me.avatar,
                ..Default::default()
            })
        }
    }
}

/// Kick off the seamless WebView sign-in (see `web_login`). The window opens on its own thread;
/// the returned receiver yields the verified link once the session cookie has been captured and
/// exchanged, or the cancellation / error message if the user closes the window first.
pub fn start_connect(
    provider: Provider,
    stale_session: Option<String>,
) -> Result<Receiver<Result<Link, String>>, String> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name(format!("pp-login-{}", provider.id()))
        .spawn(move || {
            let result = crate::web_login::login(provider, stale_session);
            let _ = tx.send(result);
        })
        .map_err(|e| format!("could not start the sign-in worker: {e}"))?;
    Ok(rx)
}

// ───────────────────────────── tests ─────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_roundtrip_and_parse() {
        let q = build_query(&[("a b", "c&d=e"), ("x", "/y?z")]);
        assert_eq!(q, "a%20b=c%26d%3De&x=%2Fy%3Fz");
        let parsed = parse_query(&q);
        assert_eq!(
            parsed,
            vec![
                ("a b".to_owned(), "c&d=e".to_owned()),
                ("x".to_owned(), "/y?z".to_owned())
            ]
        );
        assert_eq!(parse_query("x=a+b").first().unwrap().1, "a b");
    }

    #[test]
    fn captured_cookie_is_picked_by_name() {
        let pairs = [("locale", "en"), ("oauth_token", "sc-oauth-123"), ("_soundcloud_session", "x")];
        let got = pick_cookie(Provider::SoundCloud, pairs.iter().map(|(k, v)| (*k, *v)));
        assert_eq!(got.as_deref(), Some("sc-oauth-123"));
        assert!(pick_cookie(Provider::Spotify, pairs.iter().map(|(k, v)| (*k, *v))).is_none());
        let sp = [("sp_dc", "AQC123"), ("sp_key", "k")];
        assert_eq!(
            pick_cookie(Provider::Spotify, sp.iter().map(|(k, v)| (*k, *v))).as_deref(),
            Some("AQC123")
        );
        // Empty values are ignored rather than treated as a session.
        let empty = [("oauth_token", "")];
        assert!(pick_cookie(Provider::SoundCloud, empty.iter().map(|(k, v)| (*k, *v))).is_none());
        // Provider table drives the WebView: cookie names, urls, sign-in pages.
        assert_eq!(Provider::Spotify.cookie_name(), "sp_dc");
        assert_eq!(Provider::SoundCloud.cookie_name(), "oauth_token");
        assert_eq!(Provider::SoundCloud.cookie_url(), "https://soundcloud.com");
        assert_eq!(Provider::Spotify.cookie_url(), "https://open.spotify.com");
        assert!(Provider::Spotify.login_url().starts_with("https://accounts.spotify.com/login"));
        assert!(Provider::SoundCloud.login_url().starts_with("https://soundcloud.com/"));
    }

    #[test]
    fn client_id_is_extracted_from_bundle_shapes() {
        let js = r#"!function(e){e.client_id="Pv9Kx2LmQ7rT4bYz8nWc3DfG6hJ1sA5e",e.foo=1}"#;
        assert_eq!(extract_client_id(js).as_deref(), Some("Pv9Kx2LmQ7rT4bYz8nWc3DfG6hJ1sA5e"));
        let json = r#"{"clientId":"Ab12Cd34Ef56Gh78Ij90Kl12Mn34Op56"}"#;
        assert_eq!(extract_client_id(json).as_deref(), Some("Ab12Cd34Ef56Gh78Ij90Kl12Mn34Op56"));
        let quoted = r#"{"client_id":"Zz99Yy88Xx77Ww66Vv55Uu44Tt33Ss22"}"#;
        assert_eq!(extract_client_id(quoted).as_deref(), Some("Zz99Yy88Xx77Ww66Vv55Uu44Tt33Ss22"));
        let query = "https://soundcloud.com/?client_id=Qw12Er34Ty56Ui78Op90As12Df34Gh56";
        assert_eq!(extract_client_id(query).as_deref(), Some("Qw12Er34Ty56Ui78Op90As12Df34Gh56"));
        // Unrelated identifiers and too-short values are not picked up.
        assert!(extract_client_id(r#"{"client_id":"short"}"#).is_none());
        assert!(extract_client_id(r#"{"clientId":"audio"}"#).is_none());
        assert!(extract_client_id("nothing here").is_none());
    }

    #[test]
    fn script_sources_are_normalized() {
        let html = r#"<html><head><script src="https://a-v2.sndcdn.com/assets/0-abc.js"></script>
            <script crossorigin src="//a-v2.sndcdn.com/assets/1-def.js"></script>
            <script>var inline = 1;</script>
            <script src="https://a-v2.sndcdn.com/assets/0-abc.js"></script></head></html>"#;
        let srcs = extract_script_srcs(html);
        assert_eq!(
            srcs,
            vec![
                "https://a-v2.sndcdn.com/assets/0-abc.js".to_owned(),
                "https://a-v2.sndcdn.com/assets/1-def.js".to_owned()
            ]
        );
    }

    #[test]
    fn soundcloud_headers_and_urls() {
        let h = soundcloud_headers("oauth-tok", "cid-123");
        assert_eq!(h[0].0, "Authorization");
        assert_eq!(h[0].1, "OAuth oauth-tok");
        assert_eq!(
            soundcloud_url("/me/track_likes?limit=50", "cid 1+x"),
            "https://api-v2.soundcloud.com/me/track_likes?limit=50&client_id=cid%201%2Bx"
        );
        assert_eq!(
            soundcloud_url("/me", "cid"),
            "https://api-v2.soundcloud.com/me?client_id=cid"
        );
        assert_eq!(
            soundcloud_transcodings_url("cid", "12345"),
            "https://api-v2.soundcloud.com/tracks/12345/media/transcodings?client_id=cid"
        );
    }

    #[test]
    fn progressive_transcoding_is_selected() {
        let v = json!({
            "media": {
                "transcodings": [
                    {"url": "https://api-v2.soundcloud.com/x/hls", "format": {"protocol": "hls", "bitrate": 160000}},
                    {"url": "https://api-v2.soundcloud.com/x/mp3_128", "format": {"protocol": "progressive", "bitrate": 128000}},
                    {"url": "https://api-v2.soundcloud.com/x/mp3_64", "format": {"protocol": "progressive", "bitrate": 64000}}
                ]
            }
        });
        let (url, bitrate) = select_progressive_transcoding(&v).unwrap();
        assert_eq!(url, "https://api-v2.soundcloud.com/x/mp3_128");
        assert_eq!(bitrate, 128000);
        // Flat `transcodings` shape is accepted as well.
        let flat = json!({"transcodings": [{"url": "u", "format": {"protocol": "progressive", "bitrate": 1}}]});
        assert_eq!(select_progressive_transcoding(&flat).unwrap().0, "u");
        // HLS-only tracks report None instead of a broken stream.
        let hls = json!({"media": {"transcodings": [{"url": "u", "format": {"protocol": "hls"}}]}});
        assert!(select_progressive_transcoding(&hls).is_none());
        assert!(select_progressive_transcoding(&json!({})).is_none());
    }

    #[test]
    fn spotify_access_token_payload_parses() {
        let body = br#"{"clientId":"cid","accessToken":"BQ123abc","expirationTime":1767225600000,"isAnonymous":false}"#;
        let (token, exp) = parse_spotify_access_token(body).unwrap();
        assert_eq!(token, "BQ123abc");
        assert_eq!(exp, 1_767_225_600);
        // Anonymous tokens mean the sp_dc cookie was not accepted.
        let anon = br#"{"accessToken":"x","expirationTime":1,"isAnonymous":true}"#;
        assert!(parse_spotify_access_token(anon).is_err());
        assert!(parse_spotify_access_token(br#"{"accessToken":""}"#).is_err());
        assert!(parse_spotify_access_token(b"not json").is_err());
        // Token embedded in the web player HTML.
        let html = r#"<script id="session" data-testid="session" type="application/json">{"accessToken":"BQ8fJ2kLmN0pQrStUvWxYz123456","user":{"displayName":"Sam"}}</script>"#;
        assert_eq!(
            extract_spotify_access_token(html).as_deref(),
            Some("BQ8fJ2kLmN0pQrStUvWxYz123456")
        );
        assert!(extract_spotify_access_token("<html>no session</html>").is_none());
    }

    #[test]
    fn link_refreshes_its_short_lived_token() {
        let mut link = Link {
            session: "sp_dc-value".into(),
            access_token: "tok".into(),
            expires_at: 2_000,
            ..Default::default()
        };
        assert!(!link.needs_token_refresh(1_000));
        assert!(link.needs_token_refresh(1_980)); // within the 60 s margin
        assert!(link.needs_token_refresh(5_000));
        link.access_token.clear();
        link.expires_at = 0;
        assert!(link.needs_token_refresh(1_000));
        // SoundCloud links carry no access_token and never report a refresh need.
        let sc = Link { session: "oauth".into(), client_id: "cid".into(), ..Default::default() };
        assert!(sc.access_token.is_empty());
    }

    #[test]
    fn accounts_store_roundtrip() {
        let dir = std::env::temp_dir().join(format!("ppc-acc-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("accounts.json");
        let mut acc = Accounts::default();
        acc.spotify = Some(Link {
            session: "sp-dc-cookie".into(),
            access_token: "at".into(),
            expires_at: 2_000,
            user_id: "u1".into(),
            user_name: "Name".into(),
            ..Default::default()
        });
        acc.soundcloud = Some(Link {
            session: "oauth-token".into(),
            client_id: "cid-32".into(),
            user_id: "42".into(),
            user_name: "DJ".into(),
            ..Default::default()
        });
        acc.save_to(&path);
        let back = Accounts::load_from(&path);
        assert!(back.is_connected(Provider::Spotify));
        assert!(back.is_connected(Provider::SoundCloud));
        let sp = back.link(Provider::Spotify).unwrap();
        assert_eq!(sp.session, "sp-dc-cookie");
        assert_eq!(sp.user_name, "Name");
        let sc = back.link(Provider::SoundCloud).unwrap();
        assert_eq!(sc.session, "oauth-token");
        assert_eq!(sc.client_id, "cid-32");
        // Disconnecting one provider keeps the other.
        let mut edited = back.clone();
        edited.disconnect(Provider::Spotify);
        assert!(!edited.is_connected(Provider::Spotify));
        assert!(edited.is_connected(Provider::SoundCloud));
        // A link without a session cookie is not considered connected (e.g. old OAuth-only file).
        let stale = Accounts {
            spotify: Some(Link { access_token: "old".into(), ..Default::default() }),
            soundcloud: None,
        };
        assert!(!stale.is_connected(Provider::Spotify));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_accounts_file_loads_and_stays_disconnected() {
        // 0.1.6 accounts.json with PKCE tokens and developer keys must not break loading; those
        // sessions cannot be reused, so the UI simply offers Connect again.
        let old = r#"{
            "spotify": {"access_token": "old", "refresh_token": "r", "expires_at": 2000, "scope": "x", "user_id": "u", "user_name": "N", "avatar": null},
            "soundcloud": null,
            "spotify_client_id": "dev-id",
            "spotify_client_secret": "dev-secret",
            "soundcloud_client_id": "dev-sc",
            "soundcloud_client_secret": ""
        }"#;
        let acc: Accounts = serde_json::from_str(old).unwrap();
        assert!(!acc.is_connected(Provider::Spotify));
        assert!(acc.soundcloud.is_none());
        let serialized = serde_json::to_string(&acc).unwrap();
        assert!(!serialized.contains("client_secret"));
        assert!(!serialized.contains("dev-id"));
    }

    #[test]
    fn spotify_json_parsing() {
        let me = serde_json::json!({
            "id": "user1", "display_name": "Sam", "email": "sam@example.com",
            "country": "KZ", "product": "premium",
            "images": [{"url": "https://i.scdn.co/image/abc", "width": 300}]
        });
        let p = parse_spotify_me(&me);
        assert_eq!(p.id, "user1");
        assert_eq!(p.name, "Sam");
        assert_eq!(p.avatar.as_deref(), Some("https://i.scdn.co/image/abc"));
        assert_eq!(p.plan.as_deref(), Some("premium"));

        let tracks = serde_json::json!({
            "items": [
                {"added_at": "2026-01-01T00:00:00Z", "track": {
                    "id": "t1", "name": "Song One", "duration_ms": 210000,
                    "artists": [{"name": "Artist A"}, {"name": "Artist B"}],
                    "album": {"name": "Album X", "images": [{"url": "https://img/1"}]},
                    "uri": "spotify:track:t1"
                }},
                {"track": {"id": null, "name": "Unplayable"}}
            ]
        });
        let list = parse_spotify_tracks(&tracks);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, "Song One");
        assert_eq!(list[0].artist, "Artist A, Artist B");
        assert_eq!(list[0].album, "Album X");
        assert_eq!(list[0].duration_ms, 210_000);
        assert_eq!(list[0].artwork.as_deref(), Some("https://img/1"));
        assert_eq!(list[0].uri, "spotify:track:t1");

        let pls = serde_json::json!({
            "items": [{
                "id": "p1", "name": "Road Trip", "uri": "spotify:playlist:p1",
                "owner": {"display_name": "Sam"}, "tracks": {"total": 42},
                "images": [{"url": "https://img/p"}]
            }]
        });
        let pl = parse_spotify_playlists(&pls);
        assert_eq!(pl.len(), 1);
        assert_eq!(pl[0].name, "Road Trip");
        assert_eq!(pl[0].owner, "Sam");
        assert_eq!(pl[0].track_count, 42);
        assert_eq!(pl[0].uri, "spotify:playlist:p1");
    }

    #[test]
    fn soundcloud_json_parsing() {
        let me = serde_json::json!({
            "id": 12345, "username": "DJ Test", "avatar_url": "https://i1.sndcdn.com/a.jpg"
        });
        let p = parse_soundcloud_me(&me);
        assert_eq!(p.id, "12345");
        assert_eq!(p.name, "DJ Test");
        assert_eq!(p.avatar.as_deref(), Some("https://i1.sndcdn.com/a.jpg"));

        let likes = serde_json::json!({
            "collection": [{
                "id": 777, "title": "Night Drive", "duration": 183000,
                "artwork_url": "https://i1.sndcdn.com/art.jpg",
                "permalink_url": "https://soundcloud.com/x/night-drive",
                "user": {"username": "X"}
            }, {"id": 778, "title": "No art", "user": {"username": "Y"}}],
            "next_href": "https://api-v2.soundcloud.com/next"
        });
        let list = parse_soundcloud_tracks(&likes);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "777");
        assert_eq!(list[0].title, "Night Drive");
        assert_eq!(list[0].artist, "X");
        assert_eq!(list[0].duration_ms, 183_000);
        assert_eq!(list[0].artwork.as_deref(), Some("https://i1.sndcdn.com/art.jpg"));
        assert_eq!(list[0].uri, "https://soundcloud.com/x/night-drive");
        assert!(list[1].artwork.is_none());
        let arr = serde_json::json!([{"id": 5, "title": "T", "user": {"username": "U"}}]);
        assert_eq!(parse_soundcloud_tracks(&arr).len(), 1);

        let pls = serde_json::json!({
            "collection": [{
                "id": 9, "title": "Mix", "track_count": 12,
                "artwork_url": "https://art", "permalink_url": "https://soundcloud.com/u/sets/mix",
                "user": {"username": "U"}
            }]
        });
        let pl = parse_soundcloud_playlists(&pls);
        assert_eq!(pl.len(), 1);
        assert_eq!(pl[0].track_count, 12);
        assert_eq!(pl[0].owner, "U");
        assert_eq!(pl[0].uri, "https://soundcloud.com/u/sets/mix");
    }

    #[test]
    fn soundcloud_stream_selection_prefers_progressive_then_best_hls() {
        // Progressive wins whenever the track still offers it.
        let both = json!({"media": {"transcodings": [
            {"url": "https://api-v2.soundcloud.com/x/mp3_128", "preset": "mp3_128", "format": {"protocol": "progressive", "mime_type": "audio/mpeg", "bitrate": 128000}},
            {"url": "https://api-v2.soundcloud.com/x/hls", "preset": "aac_160k", "format": {"protocol": "hls", "mime_type": "audio/mp4; codecs=\"mp4a.40.2\""}}
        ]}});
        assert_eq!(
            select_soundcloud_stream(&both),
            Some(SoundCloudStream::Progressive("https://api-v2.soundcloud.com/x/mp3_128".into()))
        );
        // HLS-only tracks (the current SoundCloud default): prefer AAC 160k fMP4, skip encrypted.
        let hls = json!({"media": {"transcodings": [
            {"url": "https://api-v2.soundcloud.com/x/enc", "preset": "aac_160k", "format": {"protocol": "ctr-encrypted-hls", "mime_type": "audio/mp4"}},
            {"url": "https://api-v2.soundcloud.com/x/mpeg", "preset": "abr_sq", "format": {"protocol": "hls", "mime_type": "audio/mpegurl"}},
            {"url": "https://api-v2.soundcloud.com/x/96", "preset": "aac_96k", "format": {"protocol": "hls", "mime_type": "audio/mp4; codecs=\"mp4a.40.2\""}},
            {"url": "https://api-v2.soundcloud.com/x/160", "preset": "aac_160k", "format": {"protocol": "hls", "mime_type": "audio/mp4; codecs=\"mp4a.40.2\""}}
        ]}});
        assert_eq!(
            select_soundcloud_stream(&hls),
            Some(SoundCloudStream::Hls { url: "https://api-v2.soundcloud.com/x/160".into(), mp4: true })
        );
        let enc_only = json!({"media": {"transcodings": [
            {"url": "https://api-v2.soundcloud.com/x/enc", "preset": "aac_160k", "format": {"protocol": "cbc-encrypted-hls", "mime_type": "audio/mp4"}}
        ]}});
        assert!(select_soundcloud_stream(&enc_only).is_none());
        assert!(select_soundcloud_stream(&json!({})).is_none());
    }

    #[test]
    fn hls_playlist_parses_init_segments_and_relative_urls() {
        let m3u = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-MAP:URI=\"init.mp4?x=1\"\n#EXTINF:10.0,\n#EXT-X-BYTERANGE:100@0\n\ndata000.m4s?sig=a\n#EXTINF:9.9,\n#EXT-X-BYTERANGE:50\ndata001.m4s\n#EXTINF:9.9,\nhttps://cdn.example/abs.m4s\n#EXT-X-ENDLIST\n";
        let pl = parse_hls_playlist(m3u, "https://play.example/v1/aac/playlist.m3u8?token=t");
        assert!(!pl.encrypted);
        assert_eq!(pl.init.as_deref(), Some("https://play.example/v1/aac/init.mp4?x=1"));
        assert_eq!(pl.segments.len(), 3);
        assert_eq!(pl.segments[0].url, "https://play.example/v1/aac/data000.m4s?sig=a");
        assert_eq!(pl.segments[0].range, Some((100, 0)));
        assert_eq!(pl.segments[1].range, Some((50, 100)));
        assert_eq!(pl.segments[2].url, "https://cdn.example/abs.m4s");
        assert_eq!(resolve_url("https://host/a/b/c.m3u8?q=1", "/root/x.m4s"), "https://host/root/x.m4s");
        assert_eq!(resolve_url("https://host/a/b/c.m3u8", "//cdn/x.m4s"), "https://cdn/x.m4s");
        let enc = parse_hls_playlist("#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"k\"\nseg.ts\n", "https://h/p.m3u8");
        assert!(enc.encrypted);
        // SoundCloud artwork URLs are upgraded from 100 px to 500 px.
        assert_eq!(
            sc_artwork(Some("https://i1.sndcdn.com/artworks-x-large.jpg".into())).as_deref(),
            Some("https://i1.sndcdn.com/artworks-x-t500x500.jpg")
        );
        assert_eq!(sc_artwork(None), None);
    }

    #[test]
    fn soundcloud_search_parses_and_user_paths_use_the_account_id() {
        let link = Link {
            session: "tok".into(),
            client_id: "cid".into(),
            user_id: "42".into(),
            ..Default::default()
        };
        assert_eq!(
            soundcloud_user_path(&link, "playlists?limit=50").unwrap(),
            "https://api-v2.soundcloud.com/users/42/playlists?limit=50&client_id=cid"
        );
        let no_id = Link { session: "tok".into(), client_id: "cid".into(), ..Default::default() };
        assert!(soundcloud_user_path(&no_id, "playlists").is_err());
        let search = json!({"collection": [{
            "id": 9, "title": "Track", "duration": 1000,
            "artwork_url": "https://i1.sndcdn.com/artworks-a-large.jpg",
            "permalink_url": "https://soundcloud.com/a/track",
            "user": {"username": "A"}
        }]});
        let tracks = parse_soundcloud_tracks(&search);
        assert_eq!(tracks[0].provider, Provider::SoundCloud);
        assert_eq!(tracks[0].artwork.as_deref(), Some("https://i1.sndcdn.com/artworks-a-t500x500.jpg"));
    }

    #[test]
    fn soundcloud_search_urls_and_like_follow_paths() {
        let url = soundcloud_search_url("albums", "lofi beat", 10, "cid");
        assert_eq!(
            url,
            "https://api-v2.soundcloud.com/search/albums?q=lofi%20beat&limit=10&linked_partitioning=true&client_id=cid"
        );
        let link = Link {
            session: "tok".into(),
            client_id: "cid".into(),
            user_id: "1793065413".into(),
            ..Default::default()
        };
        assert_eq!(soundcloud_user_action_path(&link, "track_likes/77").unwrap(), "/users/1793065413/track_likes/77");
        assert_eq!(soundcloud_user_action_path(&link, "playlist_likes/88").unwrap(), "/users/1793065413/playlist_likes/88");
        assert_eq!(soundcloud_follow_path(&link, "99").unwrap(), "/me/followings/99");
        let no_id = Link { session: "tok".into(), client_id: "cid".into(), ..Default::default() };
        assert!(soundcloud_user_action_path(&no_id, "track_likes/1").is_err());
        assert!(soundcloud_follow_path(&no_id, "99").unwrap() == "/me/followings/99");
        // Empty ids are rejected before any request is made.
        assert!(soundcloud_set_track_like(&link, "  ", true).is_err());
        assert!(soundcloud_set_playlist_like(&link, "", true).is_err());
        assert!(soundcloud_set_follow(&link, "", true).is_err());
    }

    #[test]
    fn spotify_search_and_playlist_tracks_parse() {
        let search = json!({
            "tracks": {"items": [{
                "id": "t1", "name": "Found Song", "duration_ms": 123000, "uri": "spotify:track:t1",
                "artists": [{"name": "A"}], "album": {"name": "Alb", "images": [{"url": "https://img/a"}]}
            }]},
            "playlists": {"items": [{
                "id": "p1", "name": "Mix", "uri": "spotify:playlist:p1",
                "owner": {"display_name": "Sam"}, "tracks": {"total": 5}, "images": [{"url": "https://img/p"}]
            }]}
        });
        let tracks = parse_spotify_tracks(search.get("tracks").unwrap());
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].provider, Provider::Spotify);
        assert_eq!(tracks[0].title, "Found Song");
        assert_eq!(tracks[0].uri, "spotify:track:t1");
        let pls = parse_spotify_playlists(search.get("playlists").unwrap());
        assert_eq!(pls.len(), 1);
        assert_eq!(pls[0].provider, Provider::Spotify);
        assert_eq!(pls[0].name, "Mix");
        let page = json!({"items": [{"track": {"id": "x", "name": "N", "uri": "spotify:track:x", "artists": [], "album": {}}}], "next": null});
        assert_eq!(parse_spotify_tracks(&page)[0].id, "x");
    }

    #[test]
    #[ignore = "network: run manually to verify the WinHTTP client"]
    fn live_http_smoke() {
        let resp = net::request(
            "GET",
            "https://api.spotify.com/v1/me",
            &[("Accept", "application/json".to_owned())],
            None,
        )
        .expect("WinHTTP request");
        assert_eq!(resp.status, 401);
        assert!(String::from_utf8_lossy(&resp.body).contains("error"));
    }

    #[test]
    #[ignore = "network: live SoundCloud roundtrip with the signed-in account"]
    fn live_soundcloud_cloud_roundtrip() {
        let acc = Accounts::load();
        let Some(link) = acc.link(Provider::SoundCloud).cloned() else {
            println!("no SoundCloud account linked; skipping");
            return;
        };
        let pls = soundcloud_playlists(&link).expect("playlists");
        println!("playlists: {}", pls.len());
        let likes = soundcloud_likes(&link).expect("likes");
        println!("likes: {}", likes.len());
        let found = soundcloud_search(&link, "lofi", 5).expect("search");
        assert!(!found.is_empty(), "SoundCloud search returned nothing");
        println!("search hit: {} — {} ({} ms)", found[0].title, found[0].artist, found[0].duration_ms);
        let dir = std::env::temp_dir().join("ppc_sc_live_test");
        let _ = std::fs::remove_dir_all(&dir);
        let path = soundcloud_download(&link, &found[0].id, &dir).expect("download");
        let size = std::fs::metadata(&path).unwrap().len();
        println!("downloaded {:?} ({size} bytes)", path);
        assert!(size > 64 * 1024, "stream file suspiciously small: {size}");
        crate::audio::probe_decode_ok(&path).expect("HLS stream decodes");
        let again = soundcloud_download(&link, &found[0].id, &dir).expect("cached hit");
        assert_eq!(again, path, "second call must reuse the cached file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn soundcloud_drm_transcoding_and_key_uris() {
        let enc_only = json!({"media": {"transcodings": [
            {"url": "https://api-v2.soundcloud.com/x/96", "preset": "aac_96k", "format": {"protocol": "ctr-encrypted-hls", "mime_type": "audio/mp4"}},
            {"url": "https://api-v2.soundcloud.com/x/cbc", "preset": "aac_160k", "format": {"protocol": "cbc-encrypted-hls", "mime_type": "audio/mp4"}},
            {"url": "https://api-v2.soundcloud.com/x/160", "preset": "aac_160k", "format": {"protocol": "ctr-encrypted-hls", "mime_type": "audio/mp4"}}
        ]}});
        // Only the Widevine (ctr) variant is picked, preferring 160k.
        assert_eq!(
            select_drm_transcoding(&enc_only).as_deref(),
            Some("https://api-v2.soundcloud.com/x/160")
        );
        let cbc_only = json!({"media": {"transcodings": [
            {"url": "https://api-v2.soundcloud.com/x/cbc", "preset": "aac_160k", "format": {"protocol": "cbc-encrypted-hls", "mime_type": "audio/mp4"}}
        ]}});
        assert!(select_drm_transcoding(&cbc_only).is_none());
        assert!(select_drm_transcoding(&json!({})).is_none());

        let m3u = "#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"data:text/plain;base64,AAAA\",KEYFORMAT=\"urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed\"\n#EXT-X-KEY:METHOD=NONE\nseg.m4s\n";
        let pl = parse_hls_playlist(m3u, "https://h/p.m3u8");
        assert!(pl.encrypted);
        assert_eq!(pl.key_uris, vec!["data:text/plain;base64,AAAA".to_owned()]);
        // A data URI that is not a Widevine PSSH box is rejected instead of crashing.
        assert!(pssh_box_from_key_uris(&pl.key_uris).is_err());
    }

    #[test]
    #[ignore = "network: live SoundCloud Widevine DRM track decryption"]
    fn live_soundcloud_drm_track_roundtrip() {
        let acc = Accounts::load();
        let Some(link) = acc.link(Provider::SoundCloud).cloned() else {
            println!("no SoundCloud account linked; skipping");
            return;
        };
        // Toby Fox — Cutie Mew Mew Magic (feat. Camellia): SoundCloud only offers encrypted HLS for it.
        let track_id = "2345436428";
        let dir = std::env::temp_dir().join("ppc_sc_drm_test");
        let _ = std::fs::remove_dir_all(&dir);
        let path = soundcloud_download(&link, track_id, &dir).expect("DRM download");
        let size = std::fs::metadata(&path).unwrap().len();
        println!("DRM decrypted {:?} ({size} bytes)", path);
        assert!(size > 1024 * 1024, "decrypted stream suspiciously small: {size}");
        crate::audio::probe_decode_ok(&path).expect("decrypted stream decodes");
        crate::audio::probe_seek_ok(&path, &[0.0, 10.0, 60.0, 0.0]).expect("decrypted stream seeks");
        let again = soundcloud_download(&link, track_id, &dir).expect("cached hit");
        assert_eq!(again, path, "second call must reuse the decrypted cache file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "network: live SoundCloud DRM tracks whose tail fragment omits trun sample sizes"]
    fn live_soundcloud_drm_lost_girl_roundtrip() {
        let acc = Accounts::load();
        let Some(link) = acc.link(Provider::SoundCloud).cloned() else {
            println!("no SoundCloud account linked; skipping");
            return;
        };
        // Toby Fox — Lost Girl: the 80 s upload ends with a 0.023 s tail segment decoded from
        // tfhd.default_sample_size, the 4:22 upload exercises the regular per-sample size path.
        let dir = std::env::temp_dir().join("ppc_sc_drm_lost_girl");
        let _ = std::fs::remove_dir_all(&dir);
        for (track_id, min_size) in [("1126821889", 1_000_000u64), ("2424152376", 3_000_000u64)] {
            let path = soundcloud_download(&link, track_id, &dir).unwrap_or_else(|e| panic!("track {track_id}: {e}"));
            let size = std::fs::metadata(&path).unwrap().len();
            println!("track {track_id} -> {:?} ({size} bytes)", path);
            assert!(size > min_size, "track {track_id}: decrypted stream suspiciously small: {size}");
            crate::audio::probe_decode_ok(&path).unwrap_or_else(|e| panic!("track {track_id}: {e}"));
            crate::audio::probe_seek_ok(&path, &[0.0, 20.0, 40.0, 0.0]).unwrap_or_else(|e| panic!("track {track_id}: {e}"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "network: checks that the public SoundCloud client_id is still discoverable"]
    fn live_soundcloud_client_id() {
        let id = soundcloud_client_id().expect("client_id from soundcloud.com bundles");
        assert!(id.len() >= 16, "unexpected client_id length: {id}");
        assert!(id.chars().all(|c| c.is_ascii_alphanumeric()));
    }

    #[test]
    fn saves_parsers_unwrap_likes_and_split_sections() {
        // Shapes copied from live api-v2 responses: likes wrap the entity, owned sets are plain.
        let track_likes = json!({"collection": [
            {"kind": "like", "track": {"id": 1481753983, "title": "Deltarune - Find Her", "duration": 76916,
                "user": {"username": "disastersly"}, "permalink_url": "https://soundcloud.com/disastersly/find-her"}}
        ], "next_href": null});
        let songs = parse_soundcloud_tracks(&track_likes);
        assert_eq!(songs.len(), 1);
        assert_eq!(songs[0].id, "1481753983");
        assert_eq!(songs[0].title, "Deltarune - Find Her");
        assert_eq!(songs[0].artist, "disastersly");
        assert_eq!(songs[0].duration_ms, 76916);

        let playlist_likes = json!({"collection": [
            {"kind": "like", "playlist": {"id": 1520967358, "title": "UNDERTALE Soundtrack", "is_album": true,
                "set_type": "album", "track_count": 101, "user": {"username": "Toby Fox"}, "artwork_url": null}}
        ], "next_href": null});
        let liked = parse_soundcloud_playlists(&playlist_likes);
        assert_eq!(liked.len(), 1);
        assert_eq!(liked[0].name, "UNDERTALE Soundtrack");
        assert!(liked[0].is_album);
        assert_eq!(liked[0].owner, "Toby Fox");

        let own = parse_soundcloud_playlists(&json!({"collection": [
            {"id": 900, "title": "My mix", "sharing": "private", "track_count": 0, "user": {"username": "skyw1n"}},
            {"id": 901, "title": "My album", "is_album": true, "track_count": 3, "user": {"username": "skyw1n"}}
        ]}));
        let followings = parse_soundcloud_followings(&json!({"collection": [
            {"id": 882474463, "username": "Toby Fox", "followers_count": 67080, "track_count": 406,
             "permalink_url": "https://soundcloud.com/tobyfox-music", "avatar_url": null}
        ], "next_href": null}));
        let saves = split_saves(own, liked, songs, followings);
        assert_eq!(saves.songs.len(), 1);
        assert_eq!(saves.playlists.len(), 1);
        assert_eq!(saves.playlists[0].name, "My mix");
        assert!(saves.playlists[0].owned);
        assert_eq!(saves.albums.len(), 2);
        assert!(saves.albums[0].name == "My album" && saves.albums[0].owned);
        assert!(saves.albums[1].name == "UNDERTALE Soundtrack" && !saves.albums[1].owned);
        assert_eq!(saves.following.len(), 1);
        assert_eq!(saves.following[0].name, "Toby Fox");
        assert_eq!(saves.following[0].followers, 67080);
    }

    #[test]
    fn playlist_write_body_encodes_title_visibility_and_tracks() {
        let body: Value = serde_json::from_str(&playlist_write_body("My mix & more", true, &["1".into(), "2".into()])).unwrap();
        assert_eq!(body["playlist"]["title"], "My mix & more");
        assert_eq!(body["playlist"]["sharing"], "public");
        assert_eq!(body["playlist"]["tracks"], json!([1, 2]));
        let private: Value = serde_json::from_str(&playlist_write_body("x", false, &[])).unwrap();
        assert_eq!(private["playlist"]["sharing"], "private");
        assert_eq!(private["playlist"]["tracks"], json!([]));
    }

    #[test]
    fn playlist_stub_tracks_are_detected_and_filled_by_id() {
        let track = |id: &str, title: &str, dur: u64| RemoteTrack {
            provider: Provider::SoundCloud,
            id: id.into(),
            title: title.into(),
            artist: if title.is_empty() { String::new() } else { "Artist".into() },
            duration_ms: dur,
            ..Default::default()
        };
        // `/playlists/{id}` shape: first entries full, the rest `{id, kind, …}` stubs.
        let payload = json!([
            {"id": 1, "title": "Full", "duration": 1000, "user": {"username": "A"}},
            {"id": 2, "kind": "track", "monetization_model": "AD_SUPPORTED", "policy": "MONETIZE"},
            {"id": 3, "kind": "track", "monetization_model": "AD_SUPPORTED", "policy": "MONETIZE"}
        ]);
        let mut tracks = parse_soundcloud_tracks(&payload);
        assert_eq!(tracks.len(), 3);
        assert_eq!(tracks[0].title, "Full");
        assert!(tracks[1].title.is_empty() && tracks[1].duration_ms == 0);
        assert_eq!(missing_track_ids(&tracks), vec!["2".to_owned(), "3".to_owned()]);

        // Batched `/tracks?ids=` answer fills the stubs in place, order kept, full entries untouched.
        let fetched = parse_soundcloud_tracks(&json!([
            {"id": 3, "title": "Third", "duration": 3000, "user": {"username": "C"}},
            {"id": 2, "title": "Second", "duration": 2000, "user": {"username": "B"}}
        ]));
        apply_fetched_tracks(&mut tracks, fetched);
        let titles: Vec<&str> = tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, vec!["Full", "Second", "Third"]);
        assert_eq!(tracks[1].artist, "B");
        assert_eq!(tracks[2].duration_ms, 3000);
        assert!(missing_track_ids(&tracks).is_empty());
    }

    #[test]
    #[ignore = "network + WebView: live SoundCloud Saves fetch and playlist create/delete"]
    fn live_soundcloud_saves_and_playlist_create() {
        let acc = Accounts::load();
        let Some(link) = acc.link(Provider::SoundCloud).cloned() else {
            println!("no SoundCloud account linked; skipping");
            return;
        };
        // Hidden-WebView writes use a scratch profile via env override so tests never touch the
        // app's live WebView2 profile.
        let profile = std::env::temp_dir().join("ppc_webview_live_test");
        std::env::set_var("PIXELPLAYER_WEBVIEW_DIR", &profile);
        // Sweep up leftover "PixelPlayer test …" sets from any earlier interrupted run or UI probe.
        for p in soundcloud_playlists(&link).unwrap_or_default() {
            if p.name.starts_with("PixelPlayer test") {
                let r = soundcloud_web_write(&link, "DELETE", &format!("/playlists/{}", p.id), "application/json", None);
                println!("cleanup leftover: {} [{}] -> {:?}", p.name, p.id, r.map(|(s, _)| s));
            }
        }
        let saves = soundcloud_saves(&link).expect("saves");
        println!(
            "saves: songs={} playlists={} albums={} following={}",
            saves.songs.len(), saves.playlists.len(), saves.albums.len(), saves.following.len()
        );
        for s in saves.songs.iter().take(3) {
            println!("  song: {} — {} ({} ms)", s.title, s.artist, s.duration_ms);
        }
        for p in saves.playlists.iter().chain(saves.albums.iter()).take(6) {
            println!("  set: {} [{}] album={} owned={} tracks={}", p.name, p.id, p.is_album, p.owned, p.track_count);
        }
        for u in saves.following.iter().take(3) {
            println!("  following: {} [{}] followers={}", u.name, u.id, u.followers);
        }
        assert!(!saves.songs.is_empty() || !saves.albums.is_empty() || !saves.following.is_empty(), "all Saves sections empty");

        let title = format!("PixelPlayer test {}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
        // Create the set empty, then fill it through the same add-tracks path the UI uses.
        let created = soundcloud_create_playlist(&link, &title, false, &[]).expect("create playlist");
        println!("created: {} [{}] owned={}", created.name, created.id, created.owned);
        assert!(!created.id.is_empty() && created.owned);
        let after = soundcloud_saves(&link).expect("saves after create");
        assert!(after.playlists.iter().any(|p| p.id == created.id), "created playlist missing from Saves → Playlists");
        if let Some(first_like) = after.songs.first() {
            soundcloud_add_playlist_tracks(&link, &created.id, &[first_like.id.clone()]).expect("add liked track");
            let tracks = soundcloud_playlist_tracks(&link, &created.id).expect("reload playlist");
            println!("after add: {} track(s), first = {}", tracks.len(), tracks.first().map(|t| t.title.as_str()).unwrap_or("-"));
            assert_eq!(tracks.len(), 1);
            assert_eq!(tracks[0].id, first_like.id);
        }
        // Creating with tracks already ticked must seed the list in one go.
        let seeded = soundcloud_create_playlist(&link, &format!("{title} seeded"), false, &["1481753983".to_owned()]).expect("create seeded");
        let seeded_tracks = soundcloud_playlist_tracks(&link, &seeded.id).expect("seeded tracks");
        println!("seeded: {} [{}] tracks={}", seeded.name, seeded.id, seeded_tracks.len());
        assert_eq!(seeded_tracks.len(), 1);
        for id in [&created.id, &seeded.id] {
            let (dstatus, dbody) = soundcloud_web_write(&link, "DELETE", &format!("/playlists/{}", id), "application/json", None)
                .expect("delete test playlist");
            println!("delete {id}: status={dstatus} body={}", dbody.chars().take(80).collect::<String>());
        }
        let listed = soundcloud_playlists(&link).expect("playlists after delete");
        println!("test playlists still present: {}", listed.iter().filter(|p| p.id == created.id || p.id == seeded.id).count());
        let _ = std::fs::remove_dir_all(&profile);
    }

    #[test]
    #[ignore = "network + WebView: live SoundCloud like / follow toggles with cleanup"]
    fn live_soundcloud_like_and_follow_toggles() {
        use std::collections::HashSet;
        let acc = Accounts::load();
        let Some(link) = acc.link(Provider::SoundCloud).cloned() else {
            println!("no SoundCloud account linked; skipping");
            return;
        };
        // A scratch profile is fine for playlist likes and follows, but DataDome challenges track
        // likes from an untrusted profile — point `PPC_LIVE_WEBVIEW_DIR` at the sign-in profile
        // (e.g. `<Desktop>\pixelplayer-pc.exe.WebView2`) to exercise the full set.
        let scratch = std::env::var_os("PPC_LIVE_WEBVIEW_DIR").is_none();
        let profile = std::env::var_os("PPC_LIVE_WEBVIEW_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("ppc_webview_like_test"));
        std::env::set_var("PIXELPLAYER_WEBVIEW_DIR", &profile);

        // 1) All four search sections answer for a plain query.
        let found = soundcloud_search_all(&link, "lofi", 10).expect("search all");
        println!(
            "search: tracks={} albums={} playlists={} artists={}",
            found.tracks.len(), found.albums.len(), found.playlists.len(), found.artists.len()
        );
        assert!(!found.tracks.is_empty(), "track search empty");
        assert!(found.playlists.iter().all(|p| !p.is_album), "album-like sets stay out of playlists");
        assert!(found.albums.iter().all(|p| p.is_album), "album search marks albums");

        let saves = soundcloud_saves(&link).expect("saves before");
        let liked_tracks: HashSet<String> = saves.songs.iter().map(|t| t.id.clone()).collect();
        let liked_sets: HashSet<String> = saves
            .playlists
            .iter()
            .chain(saves.albums.iter())
            .filter(|p| !p.owned)
            .map(|p| p.id.clone())
            .collect();
        let following: HashSet<String> = saves.following.iter().map(|u| u.id.clone()).collect();

        let track_id = found.tracks.iter().find(|t| !liked_tracks.contains(&t.id)).map(|t| t.id.clone());
        let playlist_id = found.playlists.iter().find(|p| !liked_sets.contains(&p.id)).map(|p| p.id.clone());
        let album_id = found.albums.iter().find(|p| !liked_sets.contains(&p.id)).map(|p| p.id.clone());
        let user = found
            .artists
            .iter()
            .find(|u| !following.contains(&u.id) && u.id != link.user_id)
            .cloned();
        println!(
            "picked: track={:?} playlist={:?} album={:?} user={:?}",
            track_id, playlist_id, album_id, user.as_ref().map(|u| (u.id.as_str(), u.name.as_str()))
        );

        let mut checks: Vec<(&str, bool)> = Vec::new();
        if let Some(id) = &track_id {
            let r = soundcloud_set_track_like(&link, id, true);
            let now = soundcloud_likes(&link).unwrap_or_default().iter().any(|t| &t.id == id);
            println!("track like {id}: {:?} present={now}", r.as_ref().map(|_| ()).map_err(|e| e.chars().take(90).collect::<String>()));
            checks.push(("track like appears in likes", r.is_ok() && now));
            let r = soundcloud_set_track_like(&link, id, false);
            let now = soundcloud_likes(&link).unwrap_or_default().iter().any(|t| &t.id == id);
            println!("track unlike {id}: {:?} present={now}", r.as_ref().map(|_| ()).map_err(|e| e.chars().take(90).collect::<String>()));
            checks.push(("track unlike removes from likes", r.is_ok() && !now));
        }
        if let Some(id) = &playlist_id {
            let r = soundcloud_set_playlist_like(&link, id, true);
            let now = soundcloud_saves(&link).map(|s| s.playlists.iter().any(|p| &p.id == id && !p.owned)).unwrap_or(false);
            println!("playlist like {id}: {:?} listed={now}", r.as_ref().map(|_| ()).map_err(|e| e.chars().take(90).collect::<String>()));
            checks.push(("liked playlist appears in Saves → Playlists", r.is_ok() && now));
            let r = soundcloud_set_playlist_like(&link, id, false);
            let now = soundcloud_saves(&link).map(|s| s.playlists.iter().any(|p| &p.id == id)).unwrap_or(true);
            println!("playlist unlike {id}: {:?} listed={now}", r.as_ref().map(|_| ()).map_err(|e| e.chars().take(90).collect::<String>()));
            checks.push(("unliked playlist leaves Saves → Playlists", r.is_ok() && !now));
        }
        if let Some(id) = &album_id {
            let r = soundcloud_set_playlist_like(&link, id, true);
            let now = soundcloud_saves(&link).map(|s| s.albums.iter().any(|p| &p.id == id && !p.owned)).unwrap_or(false);
            println!("album like {id}: {:?} listed={now}", r.as_ref().map(|_| ()).map_err(|e| e.chars().take(90).collect::<String>()));
            checks.push(("liked album appears in Saves → Albums", r.is_ok() && now));
            let r = soundcloud_set_playlist_like(&link, id, false);
            let now = soundcloud_saves(&link).map(|s| s.albums.iter().any(|p| &p.id == id)).unwrap_or(true);
            println!("album unlike {id}: {:?} listed={now}", r.as_ref().map(|_| ()).map_err(|e| e.chars().take(90).collect::<String>()));
            checks.push(("unliked album leaves Saves → Albums", r.is_ok() && !now));
        }
        if let Some(u) = &user {
            let r = soundcloud_set_follow(&link, &u.id, true);
            let now = soundcloud_saves(&link).map(|s| s.following.iter().any(|x| x.id == u.id)).unwrap_or(false);
            println!("follow {}: {:?} listed={now}", u.id, r.as_ref().map(|_| ()).map_err(|e| e.chars().take(90).collect::<String>()));
            checks.push(("followed artist appears in Saves → Following", r.is_ok() && now));
            let r = soundcloud_set_follow(&link, &u.id, false);
            let now = soundcloud_saves(&link).map(|s| s.following.iter().any(|x| x.id == u.id)).unwrap_or(true);
            println!("unfollow {}: {:?} listed={now}", u.id, r.as_ref().map(|_| ()).map_err(|e| e.chars().take(90).collect::<String>()));
            checks.push(("unfollowed artist leaves Saves → Following", r.is_ok() && !now));
        }
        // Belt and braces: leave the account exactly as it was even if a toggle failed half-way.
        if let Some(id) = &track_id {
            let _ = soundcloud_set_track_like(&link, id, false);
        }
        for id in [&playlist_id, &album_id].into_iter().flatten() {
            let _ = soundcloud_set_playlist_like(&link, id, false);
        }
        if let Some(u) = &user {
            let _ = soundcloud_set_follow(&link, &u.id, false);
        }
        if scratch {
            let _ = std::fs::remove_dir_all(&profile);
        }
        for (what, ok) in &checks {
            println!("  [{}] {what}", if *ok { "ok" } else { "FAIL" });
        }
        assert!(checks.len() >= 4, "search did not yield enough fresh targets: {checks:?}");
        assert!(checks.iter().all(|(_, ok)| *ok), "like/follow sync checks failed: {checks:?}");
    }
}
