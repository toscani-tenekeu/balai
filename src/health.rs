//! A short list of what needs attention on the server, worst first.

use std::collections::{HashMap, HashSet};
use std::os::unix::fs::MetadataExt;

use serde::Serialize;
use serde_json::{Value, json};

use crate::metrics::{filesystems, memory};
use crate::re;
use crate::sys::read_text;
use crate::util::gib;

#[derive(Serialize, Clone, Debug)]
pub struct Check {
    pub id: String,
    pub title: String,
    /// ok, warning or critical.
    pub status: &'static str,
    pub detail: String,
    /// Page where the problem can be looked at or fixed.
    pub link: Option<&'static str>,
}

async fn disk_checks() -> Vec<Check> {
    let mut checks = Vec::new();
    for fs in filesystems().await {
        let percent = fs.percent.round() as i64;
        checks.push(Check {
            id: format!("disk:{}", fs.mount),
            title: format!("Disk space on {}", fs.mount),
            status: if percent >= 95 { "critical" } else if percent >= 85 { "warning" } else { "ok" },
            detail: format!("{percent}% used, {} free", gib(fs.available as f64)),
            link: Some("/cleanup"),
        });
        if let Some(inodes) = fs.inodes_percent.filter(|p| *p >= 85.0) {
            checks.push(Check {
                id: format!("inodes:{}", fs.mount),
                title: format!("File count on {}", fs.mount),
                status: if inodes >= 95.0 { "critical" } else { "warning" },
                detail: format!("{inodes}% of inodes used. Too many small files, even with space left."),
                link: Some("/cleanup"),
            });
        }
    }
    checks
}

fn memory_checks() -> Vec<Check> {
    let mem = memory();
    let free = if mem.total > 0 { mem.available as f64 / mem.total as f64 * 100.0 } else { 100.0 };
    let mut checks = vec![Check {
        id: "memory".into(),
        title: "Memory".into(),
        status: if free < 5.0 { "critical" } else if free < 10.0 { "warning" } else { "ok" },
        detail: format!("{} of {} available", gib(mem.available as f64), gib(mem.total as f64)),
        link: None,
    }];
    if mem.swap_total > 0 {
        checks.push(Check {
            id: "swap".into(),
            title: "Swap".into(),
            status: if mem.swap_percent >= 80.0 { "critical" } else if mem.swap_percent >= 50.0 { "warning" } else { "ok" },
            detail: format!("{}% in use", mem.swap_percent.round()),
            link: None,
        });
    }
    checks
}

/// Space that a deleted file keeps using until the program holding it open is restarted.
fn held_space_check() -> Option<Check> {
    let mut seen = HashSet::new();
    let mut per_program: HashMap<String, u64> = HashMap::new();
    let mut total = 0u64;
    let pids: Vec<String> = std::fs::read_dir("/proc")
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(String::from))
        .filter(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
        .collect();
    for pid in pids {
        let Ok(fds) = std::fs::read_dir(format!("/proc/{pid}/fd")) else { continue };
        for fd in fds.flatten() {
            let path = fd.path();
            let Ok(target) = std::fs::read_link(&path) else { continue };
            let target = target.to_string_lossy();
            if !target.ends_with(" (deleted)") || !target.starts_with('/') || re!(r"^/(dev|run|memfd|SYSV)").is_match(&target) {
                continue;
            }
            let Ok(stat) = std::fs::metadata(&path) else { continue };
            let key = (stat.dev(), stat.ino());
            if !stat.is_file() || stat.nlink() > 0 || seen.contains(&key) {
                continue;
            }
            seen.insert(key);
            let size = stat.blocks() * 512;
            total += size;
            let name = read_text(format!("/proc/{pid}/comm")).trim().to_string();
            let name = if name.is_empty() { pid.clone() } else { name };
            *per_program.entry(name).or_default() += size;
        }
    }
    if total < 200 * 1024 * 1024 {
        return None;
    }
    let program = per_program.into_iter().max_by_key(|(_, size)| *size).map(|(name, _)| name).unwrap_or_default();
    Some(Check {
        id: "held-space".into(),
        title: "Space held by deleted files".into(),
        status: if total >= 2 * 1024 * 1024 * 1024 { "critical" } else { "warning" },
        detail: format!(
            "{} belongs to files that were deleted while still open, mostly by {program}. Restarting that program frees it.",
            gib(total as f64)
        ),
        link: None,
    })
}

fn order(status: &str) -> u8 {
    match status {
        "critical" => 0,
        "warning" => 1,
        _ => 2,
    }
}

pub async fn health() -> Value {
    let mut checks = disk_checks().await;
    checks.extend(memory_checks());
    if let Ok(Some(held)) = tokio::task::spawn_blocking(held_space_check).await {
        checks.push(held);
    }
    checks.sort_by_key(|c| order(c.status));
    let status = if checks.iter().any(|c| c.status == "critical") {
        "critical"
    } else if checks.iter().any(|c| c.status == "warning") {
        "warning"
    } else {
        "ok"
    };
    json!({ "status": status, "checks": checks })
}
