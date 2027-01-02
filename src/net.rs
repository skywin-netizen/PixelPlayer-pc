// Minimal blocking HTTP client for account integrations.
// Windows: WinHTTP through FFI (no TLS/HTTP crate needed, keeps the single-exe build small).

#[derive(Clone, Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

#[cfg(windows)]
mod imp {
    use super::HttpResponse;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::OnceLock;

    type Handle = *mut c_void;
    type Lpcwstr = *const u16;

    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_QUERY_STATUS_CODE_NUMBER: u32 = 19 | 0x2000_0000;
    const WINHTTP_QUERY_LOCATION: u32 = 33;
    const WINHTTP_ADDREQ_FLAG_REPLACE_ADD: u32 = 0x2000_0000 | 0x8000_0000;

    #[link(name = "winhttp")]
    extern "system" {
        fn WinHttpOpen(
            agent: Lpcwstr,
            access_type: u32,
            proxy: Lpcwstr,
            bypass: Lpcwstr,
            flags: u32,
        ) -> Handle;
        fn WinHttpConnect(session: Handle, server: Lpcwstr, port: u16, reserved: u32) -> Handle;
        fn WinHttpOpenRequest(
            connect: Handle,
            verb: Lpcwstr,
            object: Lpcwstr,
            version: Lpcwstr,
            referrer: Lpcwstr,
            accept: *const Lpcwstr,
            flags: u32,
        ) -> Handle;
        fn WinHttpAddRequestHeaders(
            request: Handle,
            headers: Lpcwstr,
            len: u32,
            modifiers: u32,
        ) -> i32;
        fn WinHttpSendRequest(
            request: Handle,
            headers: Lpcwstr,
            headers_len: u32,
            optional: *const c_void,
            optional_len: u32,
            total_len: u32,
            context: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(request: Handle, reserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            request: Handle,
            info_level: u32,
            name: Lpcwstr,
            buffer: *mut c_void,
            buffer_len: *mut u32,
            index: *mut u32,
        ) -> i32;
        fn WinHttpReadData(
            request: Handle,
            buffer: *mut c_void,
            to_read: u32,
            read: *mut u32,
        ) -> i32;
        fn WinHttpCloseHandle(handle: Handle) -> i32;
        fn WinHttpSetTimeouts(
            session: Handle,
            resolve: i32,
            connect: i32,
            send: i32,
            receive: i32,
        ) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn last_error() -> i32 {
        std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
    }

    fn split_url(url: &str) -> Result<(bool, &str, u16, &str), String> {
        let (scheme, rest) = url
            .split_once("://")
            .ok_or_else(|| format!("bad url: {url}"))?;
        let https = match scheme {
            "https" => true,
            "http" => false,
            _ => return Err(format!("unsupported url scheme: {scheme}")),
        };
        let (hostport, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        // Strip any query on the host part (urls here always have a '/' before the query).
        let (host, port) = match hostport.rsplit_once(':') {
            Some((h, p)) => (
                h,
                p.parse::<u16>()
                    .map_err(|_| format!("bad port in url: {url}"))?,
            ),
            None => (hostport, if https { 443 } else { 80 }),
        };
        if host.is_empty() {
            return Err(format!("bad url, empty host: {url}"));
        }
        Ok((https, host, port, path))
    }

    fn host_of(url: &str) -> &str {
        url.split_once("://")
            .map(|(_, r)| r)
            .unwrap_or(url)
            .split('/')
            .next()
            .unwrap_or("")
    }

    fn join_url(base: &str, location: &str) -> Option<String> {
        if location.starts_with("http://") || location.starts_with("https://") {
            return Some(location.to_string());
        }
        if let Some(rest) = location.strip_prefix("//") {
            let scheme = base.split_once("://")?.0;
            return Some(format!("{scheme}://{rest}"));
        }
        if location.starts_with('/') {
            let (scheme, rest) = base.split_once("://")?;
            let host = rest.split('/').next()?;
            return Some(format!("{scheme}://{host}{location}"));
        }
        None
    }

    struct Raw {
        status: u16,
        location: Option<String>,
        body: Vec<u8>,
    }

    fn query_string_header(request: Handle, level: u32) -> Option<String> {
        let mut buf = vec![0u16; 4096];
        let mut len = (buf.len() * 2) as u32;
        let ok = unsafe {
            WinHttpQueryHeaders(
                request,
                level,
                null(),
                buf.as_mut_ptr() as *mut c_void,
                &mut len,
                null_mut(),
            )
        };
        if ok == 0 || len == 0 {
            return None;
        }
        let chars = (len as usize / 2).min(buf.len());
        let end = buf[..chars].iter().position(|&c| c == 0).unwrap_or(chars);
        Some(String::from_utf16_lossy(&buf[..end]))
    }

    /// One process-wide WinHTTP session shared by every request (session handles are thread-safe).
    /// `0` caches a failed `WinHttpOpen`; connection and request handles stay per-request.
    static SESSION: OnceLock<usize> = OnceLock::new();

    fn session_handle() -> Result<Handle, String> {
        let stored = *SESSION.get_or_init(|| {
            let agent = wide("PixelPlayer/0.2.0");
            let session = unsafe {
                WinHttpOpen(
                    agent.as_ptr(),
                    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                    null(),
                    null(),
                    0,
                )
            };
            if session.is_null() {
                return 0;
            }
            unsafe {
                WinHttpSetTimeouts(session, 15000, 15000, 20000, 45000);
            }
            session as usize
        });
        if stored == 0 {
            return Err("WinHttpOpen failed".to_owned());
        }
        Ok(stored as Handle)
    }

    fn send_once(
        method: &str,
        url: &str,
        headers: &[(&str, String)],
        body: Option<&[u8]>,
        max_bytes: usize,
    ) -> Result<Raw, String> {
        let (https, host, port, path) = split_url(url)?;
        let session = session_handle()?;
        let result = (|| -> Result<Raw, String> {
            let whost = wide(host);
            let conn = unsafe { WinHttpConnect(session, whost.as_ptr(), port, 0) };
            if conn.is_null() {
                return Err("WinHttpConnect failed".to_owned());
            }
            let res = (|| -> Result<Raw, String> {
                let verb = wide(method);
                let object = wide(path);
                let mut flags = 0u32;
                if https {
                    flags |= WINHTTP_FLAG_SECURE;
                }
                let request = unsafe {
                    WinHttpOpenRequest(
                        conn,
                        verb.as_ptr(),
                        object.as_ptr(),
                        null(),
                        null(),
                        null(),
                        flags,
                    )
                };
                if request.is_null() {
                    return Err("WinHttpOpenRequest failed".to_owned());
                }
                let res = (|| -> Result<Raw, String> {
                    let mut hdr = String::new();
                    for (k, v) in headers {
                        hdr.push_str(k);
                        hdr.push_str(": ");
                        hdr.push_str(v);
                        hdr.push_str("\r\n");
                    }
                    if !hdr.is_empty() {
                        let wh = wide(&hdr);
                        unsafe {
                            WinHttpAddRequestHeaders(
                                request,
                                wh.as_ptr(),
                                u32::MAX,
                                WINHTTP_ADDREQ_FLAG_REPLACE_ADD,
                            );
                        }
                    }
                    let (ptr, len) = match body {
                        Some(b) => (b.as_ptr() as *const c_void, b.len() as u32),
                        None => (null(), 0),
                    };
                    let ok =
                        unsafe { WinHttpSendRequest(request, null(), 0, ptr, len, len, 0) };
                    if ok == 0 {
                        return Err(format!("network send failed (error {})", last_error()));
                    }
                    let ok = unsafe { WinHttpReceiveResponse(request, null_mut()) };
                    if ok == 0 {
                        return Err(format!("network receive failed (error {})", last_error()));
                    }
                    let mut status: u32 = 0;
                    let mut slen = 4u32;
                    unsafe {
                        WinHttpQueryHeaders(
                            request,
                            WINHTTP_QUERY_STATUS_CODE_NUMBER,
                            null(),
                            &mut status as *mut u32 as *mut c_void,
                            &mut slen,
                            null_mut(),
                        );
                    }
                    let location = if (300..400).contains(&status) {
                        query_string_header(request, WINHTTP_QUERY_LOCATION)
                    } else {
                        None
                    };
                    let mut data: Vec<u8> = Vec::new();
                    let mut buf = [0u8; 16384];
                    loop {
                        let mut got: u32 = 0;
                        let ok = unsafe {
                            WinHttpReadData(
                                request,
                                buf.as_mut_ptr() as *mut c_void,
                                buf.len() as u32,
                                &mut got,
                            )
                        };
                        if ok == 0 {
                            return Err(format!("network read failed (error {})", last_error()));
                        }
                        if got == 0 {
                            break;
                        }
                        if data.len().saturating_add(got as usize) > max_bytes {
                            return Err(format!(
                                "network response is too large (limit {} MB)",
                                max_bytes / (1024 * 1024)
                            ));
                        }
                        data.extend_from_slice(&buf[..got as usize]);
                    }
                    Ok(Raw {
                        status: status as u16,
                        location,
                        body: data,
                    })
                })();
                unsafe {
                    WinHttpCloseHandle(request);
                }
                res
            })();
            unsafe {
                WinHttpCloseHandle(conn);
            }
            res
        })();
        result
    }

    pub fn request_with_limit(
        method: &str,
        url: &str,
        headers: &[(&str, String)],
        body: Option<&[u8]>,
        max_bytes: usize,
    ) -> Result<HttpResponse, String> {
        let mut method = method.to_owned();
        let mut url = url.to_owned();
        let mut body = body.map(|b| b.to_vec());
        let mut headers: Vec<(String, String)> = headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        for _ in 0..6 {
            let hdr: Vec<(&str, String)> =
                headers.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
            let raw = send_once(&method, &url, &hdr, body.as_deref(), max_bytes)?;
            if (300..400).contains(&raw.status) {
                let Some(loc) = raw.location.as_deref() else {
                    return Ok(HttpResponse {
                        status: raw.status,
                        body: raw.body,
                    });
                };
                let Some(next) = join_url(&url, loc.trim()) else {
                    return Err(format!("unexpected redirect to {loc}"));
                };
                if raw.status == 303 || (matches!(raw.status, 301 | 302) && method != "GET") {
                    method = "GET".to_owned();
                    body = None;
                }
                if host_of(&next) != host_of(&url) {
                    headers.retain(|(k, _)| !k.eq_ignore_ascii_case("authorization"));
                }
                url = next;
                continue;
            }
            return Ok(HttpResponse {
                status: raw.status,
                body: raw.body,
            });
        }
        Err("too many redirects".to_owned())
    }
}

#[cfg(not(windows))]
mod imp {
    use super::HttpResponse;

    pub fn request_with_limit(
        _method: &str,
        _url: &str,
        _headers: &[(&str, String)],
        _body: Option<&[u8]>,
        _max_bytes: usize,
    ) -> Result<HttpResponse, String> {
        Err("account networking is currently implemented for Windows (WinHTTP) only".to_owned())
    }
}

/// Default response cap for ordinary API / JSON / artwork requests.
pub const DEFAULT_MAX_BYTES: usize = 64 * 1024 * 1024;

/// Blocking HTTP request. Returns status and body; transport failures come back as `Err`.
pub fn request(
    method: &str,
    url: &str,
    headers: &[(&str, String)],
    body: Option<&[u8]>,
) -> Result<HttpResponse, String> {
    imp::request_with_limit(method, url, headers, body, DEFAULT_MAX_BYTES)
}

/// Same as `request`, but stops reading with `Err` once the body exceeds `max_bytes`.
pub fn request_with_limit(
    method: &str,
    url: &str,
    headers: &[(&str, String)],
    body: Option<&[u8]>,
    max_bytes: usize,
) -> Result<HttpResponse, String> {
    imp::request_with_limit(method, url, headers, body, max_bytes)
}
