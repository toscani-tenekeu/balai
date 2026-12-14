//! Signing in: one admin password, sessions kept as hashes of random tokens in a cookie.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};
use axum::http::HeaderMap;

use crate::config::{SESSION_DAYS, config};
use crate::db::{db, delete_setting, get_setting, set_setting};
use crate::util::{base64url, now_ms, random_bytes, sha256_hex};

const COOKIE: &str = "balai_session";

pub fn setup_file() -> PathBuf {
    config().data_dir.join("first-run.txt")
}

/// Argon2id with the same cost as the passwords Balai stored before (64 MiB, 2 passes).
pub fn hash_password(password: &str) -> String {
    let params = Params::new(65_536, 2, 1, None).expect("valid argon2 parameters");
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let salt = SaltString::encode_b64(&random_bytes(16)).expect("valid salt");
    argon.hash_password(password.as_bytes(), &salt).expect("hashing cannot fail").to_string()
}

/// Checks a password against a stored PHC string, whatever argon2 cost it was made with.
pub fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|parsed| Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok())
}

pub struct FirstRun {
    pub password: String,
    pub token: String,
}

/// First start: an admin password is generated and a one-time setup link is printed. The link lets
/// the owner choose their own password; the generated one works as it is for anyone who keeps it.
pub fn ensure_admin() -> Option<FirstRun> {
    if get_setting("password_hash").is_some() {
        return None;
    }
    let password = base64url(&random_bytes(12));
    let token = base64url(&random_bytes(24));
    set_setting("password_hash", &hash_password(&password));
    set_setting("setup_token", &token);
    Some(FirstRun { password, token })
}

pub fn setup_pending() -> bool {
    get_setting("setup_token").is_some()
}

/// Compares in constant time, so the answer time says nothing about the token.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn check_setup_token(given: &str) -> bool {
    get_setting("setup_token").is_some_and(|token| same(token.as_bytes(), given.as_bytes()))
}

pub fn finish_setup() {
    delete_setting("setup_token");
    let _ = std::fs::remove_file(setup_file());
}

pub fn set_password(password: &str) {
    set_setting("password_hash", &hash_password(password));
    finish_setup();
    let _ = db().execute("DELETE FROM sessions", []);
}

pub fn check_password(password: &str) -> bool {
    get_setting("password_hash").is_some_and(|hash| verify_password(password, &hash))
}

pub fn create_session() -> String {
    let token = base64url(&random_bytes(32));
    let now = now_ms();
    let _ = db().execute(
        "INSERT INTO sessions (token_hash, created_at, expires_at) VALUES (?, ?, ?)",
        rusqlite::params![sha256_hex(token.as_bytes()), now, now + SESSION_DAYS * 86_400_000],
    );
    token
}

fn token_from(headers: &HeaderMap) -> Option<String> {
    for header in headers.get_all("cookie") {
        for part in header.to_str().unwrap_or("").split(';') {
            if let Some((name, value)) = part.trim().split_once('=')
                && name == COOKIE {
                    return Some(value.to_string());
                }
        }
    }
    None
}

pub fn is_authed(headers: &HeaderMap) -> bool {
    let Some(token) = token_from(headers) else { return false };
    let expires: Option<i64> = db()
        .query_row("SELECT expires_at FROM sessions WHERE token_hash = ?", [sha256_hex(token.as_bytes())], |r| r.get(0))
        .ok();
    expires.is_some_and(|at| at > now_ms())
}

pub fn end_session(headers: &HeaderMap) {
    if let Some(token) = token_from(headers) {
        let _ = db().execute("DELETE FROM sessions WHERE token_hash = ?", [sha256_hex(token.as_bytes())]);
    }
}

pub fn session_cookie(headers: &HeaderMap, token: Option<&str>) -> String {
    let secure = if headers.get("x-forwarded-proto").and_then(|v| v.to_str().ok()) == Some("https") { "; Secure" } else { "" };
    let age = if token.is_some() { SESSION_DAYS * 86_400 } else { 0 };
    format!("{COOKIE}={}; Path=/; HttpOnly; SameSite=Strict; Max-Age={age}{secure}", token.unwrap_or(""))
}

/// Five tries a minute per address is plenty for a person and useless for guessing.
pub fn allow_attempt(address: &str) -> bool {
    static ATTEMPTS: Mutex<Option<HashMap<String, (u32, i64)>>> = Mutex::new(None);
    let mut guard = ATTEMPTS.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    let now = now_ms();
    map.retain(|_, (_, reset)| *reset >= now);
    let entry = map.entry(address.to_string()).or_insert((0, now + 60_000));
    entry.0 += 1;
    entry.0 <= 5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords() {
        let hash = hash_password("correct horse battery");
        assert!(hash.starts_with("$argon2id$v=19$m=65536,t=2,p=1$"));
        assert!(verify_password("correct horse battery", &hash));
        assert!(!verify_password("wrong", &hash));
        assert!(!verify_password("x", "not a hash"));
    }

    #[test]
    fn bun_hashes_still_work() {
        // Made by Bun.password.hash("balai-test-pw") in the earlier version of Balai.
        let hash = "$argon2id$v=19$m=65536,t=2,p=1$JY76aJOukNlZaqCK9WQi3UJ8id54QvIYHdY9bq5orzI$BCuk19QeKQMTeT1lQtfavVfV3Du7S+u4dy/NpXwz8nQ";
        assert!(verify_password("balai-test-pw", hash));
    }
}
