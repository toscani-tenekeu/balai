//! Updating Balai itself from its GitHub releases: each release carries one binary per processor
//! with its checksum. The new binary is checked, swapped in, and the service manager restarts Balai.

use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;

use serde::Serialize;
use serde_json::Value;

use crate::config::{VERSION, is_root};
use crate::db::{get_setting, set_setting};
use crate::packages::package_job_running;
use crate::sys::{Opts, run};
use crate::util::{now_ms, parse_rfc3339, sha256_hex};

pub const REPO: &str = "toscani-tenekeu/balai";
pub const COMMIT: &str = env!("BALAI_COMMIT");
pub const BIN: &str = "/usr/local/bin/balai";

#[derive(Serialize, Clone, Debug)]
pub struct Change {
    /// The release the change came with, such as v1.2.0.
    pub hash: String,
    pub subject: String,
    pub at: i64,
}

#[derive(Default)]
struct State {
    commits: Vec<Change>,
    latest_version: Option<String>,
    checked_at: Option<i64>,
    error: Option<String>,
    installing: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let state = guard.get_or_insert_with(|| State {
        checked_at: get_setting("update_checked_at").and_then(|v| v.parse::<f64>().ok()).filter(|v| *v != 0.0).map(|v| v as i64),
        ..Default::default()
    });
    f(state)
}

/// The installed program, which only the installer's copy can replace.
fn managed() -> bool {
    is_root() && std::env::current_exe().is_ok_and(|exe| exe == *BIN)
}

pub fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let v = v.trim().strip_prefix('v').unwrap_or(v.trim());
    let mut parts = v.split('.');
    let mut next = || parts.next().filter(|p| !p.is_empty() && p.len() <= 6 && p.bytes().all(|b| b.is_ascii_digit()))?.parse().ok();
    let version = (next()?, next()?, next()?);
    parts.next().is_none().then_some(version)
}

pub fn update_state() -> Value {
    let auto = get_setting("auto_update").as_deref() == Some("1");
    state(|s| {
        serde_json::json!({
            // False when Balai was not set up by its installer, so it cannot update itself.
            "managed": managed(),
            "version": VERSION,
            "commit": COMMIT,
            "latestVersion": s.latest_version,
            "available": !s.commits.is_empty(),
            "commits": s.commits,
            "checkedAt": s.checked_at,
            "error": s.error,
            "installing": s.installing,
            "auto": auto,
        })
    })
}

pub fn set_auto_update(enabled: bool) {
    set_setting("auto_update", if enabled { "1" } else { "0" });
}

async fn curl(url: &str, seconds: u64) -> Result<Vec<u8>, String> {
    let out = tokio::process::Command::new("curl")
        .args(["-fsSL", "--proto", "=https", "--max-time", &seconds.to_string(), "-H", "User-Agent: balai", url])
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if text.is_empty() { "The update server could not be reached.".into() } else { text });
    }
    Ok(out.stdout)
}

/// The changes listed in a release's notes: one per bullet, or the release's name when it has none.
pub fn changes_of(release: &Value) -> Vec<Change> {
    let tag = release["tag_name"].as_str().unwrap_or("").to_string();
    let at = release["published_at"].as_str().and_then(parse_rfc3339).unwrap_or(0);
    let body = release["body"].as_str().unwrap_or("");
    let mut list: Vec<Change> = body
        .lines()
        .filter_map(|l| l.trim().strip_prefix("- ").or_else(|| l.trim().strip_prefix("* ")))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|subject| Change { hash: tag.clone(), subject: subject.to_string(), at })
        .collect();
    if list.is_empty() {
        let name = release["name"].as_str().filter(|n| !n.trim().is_empty()).map_or(tag.clone(), String::from);
        list.push(Change { hash: tag, subject: name, at });
    }
    list
}

/// Releases newer than this one, newest first.
pub fn newer_releases(releases: &[Value], current: &str) -> Vec<Value> {
    let current = parse_version(current).unwrap_or((0, 0, 0));
    let mut newer: Vec<(Value, (u64, u64, u64))> = releases
        .iter()
        .filter(|r| r["draft"] != true && r["prerelease"] != true)
        .filter_map(|r| r["tag_name"].as_str().and_then(parse_version).map(|v| (r.clone(), v)))
        .filter(|(_, v)| *v > current)
        .collect();
    newer.sort_by_key(|r| std::cmp::Reverse(r.1));
    newer.into_iter().map(|(r, _)| r).collect()
}

pub async fn check_for_update() -> Value {
    if !managed() || state(|s| s.installing) {
        return update_state();
    }
    let fetched = curl(&format!("https://api.github.com/repos/{REPO}/releases?per_page=30"), 60).await;
    let now = now_ms();
    set_setting("update_checked_at", &now.to_string());
    let releases = fetched.and_then(|b| serde_json::from_slice::<Vec<Value>>(&b).map_err(|_| "The update server sent an unexpected answer.".into()));
    state(|s| {
        s.checked_at = Some(now);
        match releases {
            Err(e) => s.error = Some(e),
            Ok(releases) => {
                s.error = None;
                let newer = newer_releases(&releases, VERSION);
                s.latest_version = Some(
                    newer.first().and_then(|r| r["tag_name"].as_str()).map_or(VERSION.to_string(), |t| t.trim_start_matches('v').to_string()),
                );
                s.commits = newer.iter().flat_map(changes_of).collect();
            }
        }
    });
    update_state()
}

fn arch() -> &'static str {
    match crate::util::uname().machine.as_str() {
        "aarch64" | "arm64" => "aarch64",
        _ => "x86_64",
    }
}

async fn install(version: &str) -> Result<(), String> {
    let base = format!("https://github.com/{REPO}/releases/download/v{version}");
    let name = format!("balai-{}-linux", arch());
    let binary = curl(&format!("{base}/{name}"), 600).await.map_err(|_| "The update could not be downloaded.".to_string())?;
    let sums = curl(&format!("{base}/{name}.sha256"), 60).await.map_err(|_| "The update could not be downloaded.".to_string())?;
    let expected = String::from_utf8_lossy(&sums).split_whitespace().next().unwrap_or("").to_lowercase();
    if expected.len() != 64 || sha256_hex(&binary) != expected {
        return Err("The download did not match its checksum. Nothing was changed.".into());
    }
    let next = format!("{BIN}.new");
    std::fs::write(&next, &binary).map_err(|e| e.to_string())?;
    let _ = std::fs::set_permissions(&next, std::fs::Permissions::from_mode(0o755));
    // The new program must start and say it is that version.
    let check = run(&[&next, "version"], Opts::secs(30)).await;
    if !check.ok || !check.stdout.contains(version) {
        let _ = std::fs::remove_file(&next);
        return Err("The downloaded program did not start. Nothing was changed.".into());
    }
    std::fs::rename(&next, BIN).map_err(|e| {
        let _ = std::fs::remove_file(&next);
        e.to_string()
    })
}

/// Downloads the newest release, checks it, and swaps it in. If anything fails nothing is changed.
pub async fn apply_update() -> (bool, String) {
    if !managed() {
        return (false, "This copy was not set up by the installer and cannot update itself.".into());
    }
    if state(|s| s.installing) {
        return (false, "An update is already being installed.".into());
    }
    if package_job_running() {
        return (false, "A package operation is running. Try again when it has finished.".into());
    }
    state(|s| s.installing = true);
    if state(|s| s.latest_version.is_none()) {
        check_for_update().await;
    }
    let latest = state(|s| s.latest_version.clone()).unwrap_or_else(|| VERSION.into());
    if parse_version(&latest) <= parse_version(VERSION) {
        state(|s| {
            s.installing = false;
            s.commits.clear();
        });
        return (true, "Already up to date.".into());
    }
    match install(&latest).await {
        Ok(()) => {
            // The service manager starts the new version as soon as this one exits.
            tokio::spawn(async {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                std::process::exit(0);
            });
            (true, "Update installed. Restarting\u{2026}".into())
        }
        Err(message) => {
            state(|s| s.installing = false);
            (false, message)
        }
    }
}

async fn scheduled() {
    let state = check_for_update().await;
    if state["available"] == true && state["auto"] == true {
        apply_update().await;
    }
}

pub fn start_update_checks() {
    if !managed() {
        return;
    }
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        loop {
            scheduled().await;
            tokio::time::sleep(std::time::Duration::from_secs(6 * 3600)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn releases() {
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("1.2"), None);
        assert_eq!(parse_version("1.2.3.4"), None);
        let list = vec![
            json!({"tag_name": "v1.1.0", "published_at": "2026-01-02T00:00:00Z", "body": "- Faster search\n- Fix a typo\n", "name": "v1.1.0"}),
            json!({"tag_name": "v1.2.0", "published_at": "2026-02-02T00:00:00Z", "body": "", "name": "Release v1.2.0"}),
            json!({"tag_name": "v0.9.0", "body": ""}),
            json!({"tag_name": "v2.0.0", "draft": true}),
        ];
        let newer = newer_releases(&list, "1.0.0");
        assert_eq!(newer.len(), 2);
        assert_eq!(newer[0]["tag_name"], "v1.2.0");
        let changes: Vec<Change> = newer.iter().flat_map(changes_of).collect();
        assert_eq!(changes.iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), ["Release v1.2.0", "Faster search", "Fix a typo"]);
    }
}
