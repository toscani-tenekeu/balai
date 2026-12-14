//! The web server: the JSON API under /api and the interface built into the binary.

use std::net::SocketAddr;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Request};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::auth::{
    allow_attempt, check_password, check_setup_token, create_session, end_session, finish_setup, is_authed, session_cookie, set_password,
    setup_pending,
};
use crate::cleanup::{Started, cleanup_schedule, list_cleanup, set_cleanup_schedule, start_cleanup};
use crate::files::{SearchInput, delete_files, image_preview, start_search, start_usage_check};
use crate::jobs::{cancel_job, clear_finished, get_job, list_jobs};
use crate::packages::{installed_packages, package_job, package_state, refresh_index, removal_plan, remove_package, update_plan, upgrade_packages};
use crate::update::{apply_update, check_for_update, set_auto_update, update_state};
use crate::util::safe_decode;

mod assets {
    include!(concat!(env!("OUT_DIR"), "/assets.rs"));
}

const HEADERS: [(&str, &str); 4] = [
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "DENY"),
    ("referrer-policy", "no-referrer"),
    (
        "content-security-policy",
        "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; frame-ancestors 'none'",
    ),
];

fn respond(status: StatusCode, body: Body, headers: &[(&'static str, String)]) -> Response {
    let mut response = Response::new(body);
    *response.status_mut() = status;
    let map = response.headers_mut();
    for (key, value) in HEADERS {
        map.insert(key, HeaderValue::from_static(value));
    }
    for (key, value) in headers {
        if let Ok(value) = HeaderValue::from_str(value) {
            map.insert(*key, value);
        }
    }
    response
}

fn json_with(data: &impl Serialize, status: u16, extra: &[(&'static str, String)]) -> Response {
    let body = serde_json::to_vec(data).unwrap_or_else(|_| b"null".to_vec());
    let mut headers = vec![("content-type", "application/json;charset=utf-8".to_string()), ("cache-control", "no-store".to_string())];
    headers.extend(extra.iter().cloned());
    respond(StatusCode::from_u16(status).unwrap_or(StatusCode::OK), Body::from(body), &headers)
}

fn reply(data: &impl Serialize) -> Response {
    json_with(data, 200, &[])
}

fn status(data: &impl Serialize, ok: bool, failed: u16) -> Response {
    json_with(data, if ok { 200 } else { failed }, &[])
}

fn fail(message: &str, code: u16) -> Response {
    json_with(&json!({ "ok": false, "message": message }), code, &[])
}

fn result(ok: bool, message: String) -> Value {
    json!({ "ok": ok, "message": message })
}

/// The request body as a JSON object; anything else, or more than 2 MB, reads as an empty one.
async fn body(body: Body) -> Map<String, Value> {
    let Ok(bytes) = to_bytes(body, 8_000_000).await else { return Map::new() };
    let text = String::from_utf8_lossy(&bytes);
    if text.encode_utf16().count() > 2_000_000 {
        return Map::new();
    }
    let text = if text.trim().is_empty() { "{}" } else { &text };
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

/// A browser on another site must never be able to trigger an action here.
fn same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else { return true };
    let Ok(origin) = origin.to_str() else { return false };
    let Some((_, rest)) = origin.split_once("://") else { return false };
    let host = rest.split('/').next().unwrap_or("");
    // URL.host leaves the default port out.
    let host = host.strip_suffix(":80").filter(|_| origin.starts_with("http://")).or(host.strip_suffix(":443").filter(|_| origin.starts_with("https://"))).unwrap_or(host);
    !host.is_empty() && Some(host.to_lowercase()) == headers.get(header::HOST).and_then(|h| h.to_str().ok()).map(str::to_lowercase)
}

fn valid_password(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).filter(|v| {
        let n = v.encode_utf16().count();
        (10..=200).contains(&n)
    })
}

/// The visitor's address. Behind a reverse proxy on this machine every request comes from 127.0.0.1,
/// so the address the proxy forwards is used, and only when the request really comes from the proxy.
fn client_address(headers: &HeaderMap, peer: &SocketAddr) -> String {
    let ip = match peer.ip() {
        std::net::IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(v6.to_string(), |v4| format!("::ffff:{v4}")),
        ip => ip.to_string(),
    };
    if !peer.ip().is_loopback() && ip != "::ffff:127.0.0.1" {
        return ip;
    }
    let get = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let forwarded = get("x-real-ip").map(String::from).or_else(|| get("x-forwarded-for").and_then(|v| v.split(',').next_back()).map(String::from));
    forwarded.map(|f| f.trim().to_string()).filter(|f| !f.is_empty()).unwrap_or(ip)
}

fn query(uri: &axum::http::Uri) -> Vec<(String, String)> {
    uri.query()
        .unwrap_or("")
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (safe_decode(&k.replace('+', " ")), safe_decode(&v.replace('+', " ")))
        })
        .collect()
}

fn param<'a>(params: &'a [(String, String)], key: &str) -> Option<&'a str> {
    params.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

fn cookie(headers: &HeaderMap, token: Option<&str>) -> [(&'static str, String); 1] {
    [("set-cookie", session_cookie(headers, token))]
}

/// Number(x) || 0, as the interface sends numbers or strings.
fn number(value: Option<&Value>) -> f64 {
    let n = match value {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) if s.trim().is_empty() => 0.0,
        Some(Value::String(s)) => s.trim().parse().unwrap_or(f64::NAN),
        Some(Value::Bool(b)) => f64::from(*b),
        _ => f64::NAN,
    };
    if n.is_nan() { 0.0 } else { n }
}

async fn api(req: Request, address: String) -> Response {
    let (parts, request_body) = req.into_parts();
    let headers = &parts.headers;
    let path = parts.uri.path().strip_prefix("/api").unwrap_or("").to_string();
    let params = query(&parts.uri);
    let method = parts.method.clone();
    let route = format!("{method} {path}");

    if method != Method::GET && !same_origin(headers) {
        return fail("Cross-site request refused.", 403);
    }

    // Open routes
    match route.as_str() {
        "GET /session" => return reply(&json!({ "signedIn": is_authed(headers), "setupPending": setup_pending() })),
        "POST /setup" => {
            if !allow_attempt(&address) {
                return fail("Too many attempts. Wait a minute and try again.", 429);
            }
            let data = body(request_body).await;
            if !data.get("token").and_then(Value::as_str).is_some_and(check_setup_token) {
                return fail("This setup link is no longer valid. Sign in with your password instead.", 403);
            }
            let Some(password) = valid_password(data.get("password")) else {
                return fail("Use a password of at least 10 characters.", 400);
            };
            set_password(password);
            return json_with(&json!({ "ok": true }), 200, &cookie(headers, Some(&create_session())));
        }
        "POST /login" => {
            if !allow_attempt(&address) {
                return fail("Too many attempts. Wait a minute and try again.", 429);
            }
            let data = body(request_body).await;
            if !data.get("password").and_then(Value::as_str).is_some_and(check_password) {
                return fail("Wrong password.", 401);
            }
            finish_setup();
            return json_with(&json!({ "ok": true }), 200, &cookie(headers, Some(&create_session())));
        }
        _ => {}
    }

    if !is_authed(headers) {
        return fail("Sign in to continue.", 401);
    }

    // Signed-in routes
    match route.as_str() {
        "POST /logout" => {
            end_session(headers);
            json_with(&json!({ "ok": true }), 200, &cookie(headers, None))
        }
        "POST /password" => {
            let data = body(request_body).await;
            if !data.get("current").and_then(Value::as_str).is_some_and(check_password) {
                return fail("The current password is not correct.", 403);
            }
            let Some(password) = valid_password(data.get("password")) else {
                return fail("Use a password of at least 10 characters.", 400);
            };
            set_password(password);
            json_with(&json!({ "ok": true }), 200, &cookie(headers, Some(&create_session())))
        }
        "GET /overview" => reply(&crate::metrics::overview().await),
        "GET /health" => reply(&crate::health::health().await),
        "GET /history" => {
            let hours = number(param(&params, "hours").map(|h| Value::String(h.into())).as_ref());
            let hours = if hours == 0.0 { 24.0 } else { hours };
            reply(&crate::metrics::history(hours.clamp(1.0, 168.0) as i64))
        }
        "GET /cleanup" => reply(&list_cleanup().await),
        "POST /cleanup" => {
            let data = body(request_body).await;
            let ids: Vec<String> = data.get("ids").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
            match start_cleanup(&ids, false) {
                Started::Ok(job) => reply(&json!({ "ok": true, "job": job })),
                Started::Busy(job) => json_with(&json!({ "ok": false, "message": "A cleanup is already running.", "job": job }), 409, &[]),
                Started::Nothing => json_with(&json!({ "ok": false, "message": "Nothing selected.", "job": null }), 409, &[]),
            }
        }
        "GET /packages" => reply(&package_state(params.iter().any(|(k, _)| k == "fresh")).await),
        "POST /packages/refresh" => {
            let (ok, message) = refresh_index().await;
            status(&result(ok, message), ok, 502)
        }
        "GET /packages/installed" => reply(&installed_packages().await),
        "GET /packages/job" => reply(&json!({ "job": package_job() })),
        "GET /packages/plan" => {
            let plan = update_plan(param(&params, "name")).await;
            let ok = plan["ok"] == true;
            status(&plan, ok, 400)
        }
        "GET /packages/removal" => {
            let plan = removal_plan(param(&params, "name").unwrap_or("")).await;
            let ok = plan["ok"] == true;
            status(&plan, ok, 400)
        }
        "POST /packages/upgrade" => {
            let data = body(request_body).await;
            let (ok, message) = upgrade_packages(data.get("name").and_then(Value::as_str)).await;
            status(&result(ok, message), ok, 409)
        }
        "POST /packages/remove" => {
            let data = body(request_body).await;
            let Some(name) = data.get("name").and_then(Value::as_str) else { return fail("Invalid package name.", 400) };
            let (ok, message) = remove_package(name, data.get("purge") == Some(&Value::Bool(true))).await;
            status(&result(ok, message), ok, 409)
        }
        "POST /files/search" => {
            let data = body(request_body).await;
            let ext = data.get("ext").and_then(Value::as_str).unwrap_or("");
            let input = SearchInput {
                path: data.get("path").and_then(Value::as_str).unwrap_or("/").to_string(),
                extensions: crate::re!(r"[\s,;]+").split(ext).map(String::from).collect(),
                min_bytes: number(data.get("min")),
                older_than_days: number(data.get("days")),
            };
            match start_search(input) {
                Ok(job) => reply(&json!({ "ok": true, "job": job })),
                Err(message) => fail(&message, 400),
            }
        }
        "POST /files/usage" => {
            let data = body(request_body).await;
            match data.get("paths").and_then(Value::as_array).and_then(|p| start_usage_check(p)) {
                Some(job) => reply(&json!({ "ok": true, "job": job })),
                None => fail("Nothing to check.", 400),
            }
        }
        "GET /files/preview" => {
            let Some((file, kind)) = param(&params, "path").and_then(image_preview) else {
                return fail("No preview for this file.", 404);
            };
            match tokio::fs::read(&file).await {
                Ok(bytes) => respond(
                    StatusCode::OK,
                    Body::from(bytes),
                    &[
                        ("content-type", kind.to_string()),
                        ("cache-control", "private, max-age=60".into()),
                        // An SVG opened on its own must not run scripts with the panel's rights.
                        ("content-security-policy", "default-src 'none'; style-src 'unsafe-inline'; sandbox".into()),
                    ],
                ),
                Err(_) => fail("No preview for this file.", 404),
            }
        }
        "POST /files/delete" => {
            let data = body(request_body).await;
            match data.get("paths").and_then(Value::as_array).filter(|p| !p.is_empty()) {
                Some(paths) => {
                    let paths = paths.clone();
                    reply(&tokio::task::spawn_blocking(move || delete_files(&paths)).await.unwrap_or_default())
                }
                None => fail("Nothing selected.", 400),
            }
        }
        "GET /jobs" => reply(&list_jobs()),
        "POST /jobs/clear" => {
            clear_finished();
            reply(&list_jobs())
        }
        "GET /cleanup/schedule" => reply(&cleanup_schedule()),
        "POST /cleanup/schedule" => {
            let data = body(request_body).await;
            set_cleanup_schedule(data.get("enabled") == Some(&Value::Bool(true)));
            reply(&cleanup_schedule())
        }
        "GET /update" => reply(&update_state()),
        "POST /update/check" => reply(&check_for_update().await),
        "POST /update/apply" => {
            let (ok, message) = apply_update().await;
            status(&result(ok, message), ok, 500)
        }
        "POST /update/auto" => {
            let data = body(request_body).await;
            set_auto_update(data.get("enabled") == Some(&Value::Bool(true)));
            reply(&update_state())
        }
        _ => {
            if let Some(c) = crate::re!(r"^/jobs/([0-9a-f-]{36})(/cancel)?$").captures(&path) {
                let id = &c[1];
                if method == Method::GET && c.get(2).is_none() {
                    return match get_job(id) {
                        Some((job, result)) => reply(&json!({ "job": job, "result": result })),
                        None => fail("This task is no longer listed.", 404),
                    };
                }
                if method == Method::POST && c.get(2).is_some() {
                    let (ok, message) = cancel_job(id);
                    return status(&result(ok, message), ok, 409);
                }
            }
            fail("Not found.", 404)
        }
    }
}

/// Like Node's path.normalize for an address path.
fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    let mut out = format!("/{}", parts.join("/"));
    if path.ends_with('/') && out != "/" {
        out.push('/');
    }
    out
}

fn find_asset(path: &str) -> Option<&'static (&'static str, &'static str, &'static [u8])> {
    assets::ASSETS.iter().find(|(url, _, _)| *url == path)
}

pub fn has_interface() -> bool {
    find_asset("/index.html").is_some()
}

fn asset(uri: &axum::http::Uri, headers: &HeaderMap, head: bool) -> Response {
    let requested = normalize(&safe_decode(uri.path()));
    let found = if requested == "/" { None } else { find_asset(&requested) };
    if requested.starts_with("/assets/") && found.is_none() {
        return respond(StatusCode::NOT_FOUND, Body::from("Not found."), &[("content-type", "text/plain;charset=utf-8".into())]);
    }
    let Some((url, kind, gz)) = found.or_else(|| find_asset("/index.html")) else {
        return respond(StatusCode::NOT_FOUND, Body::from("Not found."), &[]);
    };
    let cache = if url.starts_with("/assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
    let gzip_ok = headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|e| e.trim().split(';').next() == Some("gzip")));
    let mut extra = vec![("content-type", kind.to_string()), ("cache-control", cache.to_string()), ("vary", "accept-encoding".to_string())];
    let bytes: Vec<u8> = if gzip_ok {
        extra.push(("content-encoding", "gzip".into()));
        gz.to_vec()
    } else {
        use std::io::Read;
        let mut out = Vec::new();
        let _ = flate2::read::GzDecoder::new(*gz).read_to_end(&mut out);
        out
    };
    extra.push(("content-length", bytes.len().to_string()));
    respond(StatusCode::OK, if head { Body::empty() } else { Body::from(bytes) }, &extra)
}

async fn handle(ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let path = req.uri().path().to_string();
    if path.starts_with("/api/") {
        let address = client_address(req.headers(), &peer);
        // A panic in one request must not take the server down; it answers with an error instead.
        return match tokio::spawn(api(req, address)).await {
            Ok(response) => response,
            Err(error) => {
                eprintln!("{error}");
                fail("Something went wrong on the server.", 500)
            }
        };
    }
    let method = req.method().clone();
    if method != Method::GET && method != Method::HEAD {
        return fail("Not found.", 404);
    }
    asset(req.uri(), req.headers(), method == Method::HEAD)
}

pub fn router() -> Router {
    Router::new().fallback(handle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins() {
        let mut h = HeaderMap::new();
        h.insert(header::HOST, HeaderValue::from_static("panel.example.org"));
        assert!(same_origin(&h));
        h.insert(header::ORIGIN, HeaderValue::from_static("https://panel.example.org"));
        assert!(same_origin(&h));
        h.insert(header::ORIGIN, HeaderValue::from_static("https://evil.example"));
        assert!(!same_origin(&h));
        h.insert(header::HOST, HeaderValue::from_static("1.2.3.4:7070"));
        h.insert(header::ORIGIN, HeaderValue::from_static("http://1.2.3.4:7070"));
        assert!(same_origin(&h));
        assert_eq!(normalize("/a/../../b//c"), "/b/c");
    }

    #[test]
    fn addresses() {
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", HeaderValue::from_static("9.9.9.9, 8.8.8.8"));
        assert_eq!(client_address(&h, &"127.0.0.1:5000".parse().unwrap()), "8.8.8.8");
        assert_eq!(client_address(&h, &"5.5.5.5:5000".parse().unwrap()), "5.5.5.5");
    }
}
