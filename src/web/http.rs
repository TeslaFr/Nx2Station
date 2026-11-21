//! The administration page's own little HTTP server: one page, the
//! language files and a JSON API, on the standard library alone like
//! the rest of the network code.
//!
//! It is meant for a home network, and still takes two precautions.
//! A password, when one is set, is asked for through HTTP Basic. And
//! every request that changes something must come from the page
//! itself: its `Origin` has to name the host it was sent to, so
//! another site open in the same browser cannot drive the services.

use crate::i18n::Language;
use crate::state::Core;
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    time::Duration,
};

const PAGE: &str = include_str!("index.html");
/// Largest request head and body accepted; the API's are tiny.
const MAX_HEAD: usize = 16 * 1024;
const MAX_BODY: usize = 64 * 1024;

pub struct Request {
    pub method: String,
    pub path: String,
    pub query: String,
    pub host: String,
    pub origin: Option<String>,
    pub authorization: Option<String>,
    pub body: Vec<u8>,
}

/// Read one request; `None` for anything malformed or oversized.
pub fn read_request(stream: &mut impl Read) -> Option<Request> {
    let mut data = Vec::new();
    let mut chunk = [0u8; 2048];
    let head_end = loop {
        if let Some(at) = data.windows(4).position(|window| window == b"\r\n\r\n") {
            break at;
        }
        if data.len() > MAX_HEAD {
            return None;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(read) => data.extend_from_slice(&chunk[..read]),
        }
    };
    let head = std::str::from_utf8(&data[..head_end]).ok()?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target) = (first.next()?, first.next()?);
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut request = Request {
        method: method.to_owned(),
        path: path.to_owned(),
        query: query.to_owned(),
        host: String::new(),
        origin: None,
        authorization: None,
        body: Vec::new(),
    };
    let mut length = 0usize;
    for line in lines {
        let (name, value) = line.split_once(':')?;
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "host" => request.host = value.to_owned(),
            "origin" => request.origin = Some(value.to_owned()),
            "authorization" => request.authorization = Some(value.to_owned()),
            "content-length" => length = value.parse().ok()?,
            _ => {}
        }
    }
    if length > MAX_BODY {
        return None;
    }
    let mut body = data[head_end + 4..].to_vec();
    while body.len() < length {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(read) => body.extend_from_slice(&chunk[..read]),
        }
    }
    body.truncate(length);
    request.body = body;
    Some(request)
}

/// One value of a query string, percent-decoded.
pub fn query_value(query: &str, name: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        (key == name).then(|| percent_decode(value))
    })
}
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'%' if at + 2 < bytes.len() && text.is_char_boundary(at + 3) => {
                match u8::from_str_radix(&text[at + 1..at + 3], 16) {
                    Ok(byte) => {
                        out.push(byte);
                        at += 3;
                    }
                    Err(_) => {
                        out.push(b'%');
                        at += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                at += 1;
            }
            byte => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The text a Basic `Authorization` header carries after the scheme,
/// decoded: `user:password`.
fn basic_credentials(header: &str) -> Option<String> {
    let encoded = header.strip_prefix("Basic ")?.trim();
    let mut bits = 0u32;
    let mut count = 0;
    let mut out = Vec::new();
    for byte in encoded.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    String::from_utf8(out).ok()
}
/// Whether the request carries the password; any user name does.
pub fn authorized(request: &Request, password: Option<&str>) -> bool {
    let Some(password) = password else {
        return true;
    };
    let Some(credentials) = request.authorization.as_deref().and_then(basic_credentials) else {
        return false;
    };
    let given = credentials
        .split_once(':')
        .map_or("", |(_, password)| password);
    // Compare every byte whatever the first difference, so the answer
    // time says nothing about the password.
    given.len() == password.len()
        && given
            .bytes()
            .zip(password.bytes())
            .fold(0, |acc, (a, b)| acc | (a ^ b))
            == 0
}
/// Whether a changing request comes from the page it was sent to: a
/// browser always names the origin of a cross-site POST.
pub fn same_origin(request: &Request) -> bool {
    match request.origin.as_deref() {
        // Not a browser, or a same-origin request of an old one.
        None => true,
        Some(origin) => origin
            .split_once("://")
            .is_some_and(|(_, host)| host.eq_ignore_ascii_case(&request.host)),
    }
}

pub struct Response {
    status: &'static str,
    kind: &'static str,
    body: Vec<u8>,
    challenge: bool,
}
impl Response {
    fn new(status: &'static str, kind: &'static str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            kind,
            body: body.into(),
            challenge: false,
        }
    }
    fn json(value: &Value) -> Self {
        Self::new("200 OK", "application/json", value.to_string())
    }
    fn refused(status: &'static str) -> Self {
        Self::new(status, "text/plain; charset=utf-8", status)
    }
    pub fn status(&self) -> &str {
        self.status
    }
    pub fn body(&self) -> &[u8] {
        &self.body
    }
    fn bytes(&self) -> Vec<u8> {
        let mut head = format!(
            "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n",
            self.status,
            self.kind,
            self.body.len()
        );
        if self.challenge {
            head.push_str("WWW-Authenticate: Basic realm=\"NX2 Station\", charset=\"UTF-8\"\r\n");
        }
        head.push_str("\r\n");
        let mut bytes = head.into_bytes();
        bytes.extend_from_slice(&self.body);
        bytes
    }
}

/// Answer one request against the shared state.
pub fn respond(request: &Request, core: &Mutex<Core>, password: Option<&str>) -> Response {
    if !authorized(request, password) {
        let mut response = Response::refused("401 Unauthorized");
        response.challenge = true;
        return response;
    }
    let language = query_value(&request.query, "lang")
        .as_deref()
        .and_then(Language::from_code)
        .unwrap_or(Language::En);
    let lock = || core.lock().unwrap_or_else(|p| p.into_inner());
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/") => Response::new("200 OK", "text/html; charset=utf-8", PAGE),
        ("GET", "/api/state") => Response::json(&lock().state(language)),
        ("GET", "/api/traffic") => {
            let source = query_value(&request.query, "source").unwrap_or_default();
            Response::json(&lock().traffic(&source, language))
        }
        ("GET", "/api/banned") => {
            let needle = query_value(&request.query, "q").unwrap_or_default();
            Response::json(&lock().banned(&needle))
        }
        ("GET", path) if path.starts_with("/lang/") => {
            match path
                .strip_prefix("/lang/")
                .and_then(|file| file.strip_suffix(".json"))
                .and_then(Language::from_code)
            {
                Some(language) => Response::new("200 OK", "application/json", language.file()),
                None => Response::refused("404 Not Found"),
            }
        }
        ("POST", path) if path.starts_with("/api/") => {
            if !same_origin(request) {
                return Response::refused("403 Forbidden");
            }
            let action = &path["/api/".len()..];
            let body: Value = if request.body.is_empty() {
                json!({})
            } else {
                match serde_json::from_slice(&request.body) {
                    Ok(body) => body,
                    Err(_) => return Response::refused("400 Bad Request"),
                }
            };
            match lock().act(action, &body) {
                Ok(()) => Response::json(&json!({"ok": true})),
                Err(error) => Response::json(&json!({"error": Core::say(language, &error)})),
            }
        }
        ("GET" | "POST", _) => Response::refused("404 Not Found"),
        _ => Response::refused("405 Method Not Allowed"),
    }
}

fn serve(mut stream: TcpStream, core: &Mutex<Core>, password: Option<&str>) {
    // A silent client must not hold a thread for ever.
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let response = match read_request(&mut stream) {
        Some(request) => respond(&request, core, password),
        None => Response::refused("400 Bad Request"),
    };
    let _ = stream.write_all(&response.bytes());
}

/// Serve the page until the process ends: one short-lived thread per
/// request, which a page polling every second or two keeps trivial.
pub fn run(listener: TcpListener, core: Arc<Mutex<Core>>, password: Option<String>) {
    let password: Arc<Option<String>> = Arc::new(password);
    for stream in listener.incoming().flatten() {
        let (core, password) = (core.clone(), password.clone());
        let spawned = std::thread::Builder::new()
            .name("nx2station-web".into())
            .spawn(move || serve(stream, &core, password.as_deref()));
        // Out of threads: the connection is dropped, the next may fit.
        let _ = spawned;
    }
}
