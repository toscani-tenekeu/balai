//! What the server is doing now: processor, memory and disks, plus a sample every minute for the charts.

use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};

use crate::config::SAMPLE_EVERY_SECONDS;
use crate::db::{db, prune};
use crate::platform::os_release;
use crate::re;
use crate::sys::{Opts, lines, read_text, run};
use crate::util::{now_ms, uname};

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Filesystem {
    pub source: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub mount: String,
    pub size: u64,
    pub used: u64,
    pub available: u64,
    pub percent: f64,
    pub inodes_percent: Option<f64>,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Memory {
    pub total: u64,
    pub available: u64,
    pub used: u64,
    pub cached: u64,
    pub percent: f64,
    pub swap_total: u64,
    pub swap_used: u64,
    pub swap_percent: f64,
}

/// (idle, total) jiffies of all processors together.
fn cpu_times() -> (u64, u64) {
    let stat = read_text("/proc/stat");
    let first = stat.lines().next().unwrap_or("");
    let values: Vec<u64> = first.split_whitespace().skip(1).map(|v| v.parse().unwrap_or(0)).collect();
    let idle = values.get(3).unwrap_or(&0) + values.get(4).unwrap_or(&0);
    let total = values.iter().take(8).sum();
    (idle, total)
}

static CPU: Mutex<((u64, u64), f64)> = Mutex::new(((0, 0), 0.0));

fn sample_cpu() {
    let current = cpu_times();
    let mut state = CPU.lock().unwrap_or_else(|e| e.into_inner());
    let total = current.1.saturating_sub(state.0.1);
    let idle = current.0.saturating_sub(state.0.0);
    if total > 0 && state.0.1 > 0 {
        state.1 = ((1.0 - idle as f64 / total as f64) * 100.0).clamp(0.0, 100.0);
    }
    state.0 = current;
}

pub fn cpu_percent() -> f64 {
    CPU.lock().unwrap_or_else(|e| e.into_inner()).1
}

pub fn memory() -> Memory {
    let mut info = std::collections::HashMap::new();
    for line in lines(&read_text("/proc/meminfo")) {
        if let Some(m) = re!(r"^(\w+):\s+(\d+)").captures(&line) {
            info.insert(m[1].to_string(), m[2].parse::<u64>().unwrap_or(0) * 1024);
        }
    }
    let get = |k: &str| *info.get(k).unwrap_or(&0);
    let total = get("MemTotal");
    let available = get("MemAvailable");
    let swap_total = get("SwapTotal");
    let swap_free = get("SwapFree");
    let used = total.saturating_sub(available);
    let swap_used = swap_total.saturating_sub(swap_free);
    Memory {
        total,
        available,
        used,
        cached: get("Cached") + get("Buffers") + get("SReclaimable"),
        percent: if total > 0 { used as f64 / total as f64 * 100.0 } else { 0.0 },
        swap_total,
        swap_used,
        swap_percent: if swap_total > 0 { swap_used as f64 / swap_total as f64 * 100.0 } else { 0.0 },
    }
}

const SKIPPED: [&str; 6] = ["tmpfs", "devtmpfs", "squashfs", "overlay", "efivarfs", "fuse.snapfuse"];

pub fn parse_df(space: &str, inodes: &str) -> Vec<Filesystem> {
    let mut inode_use = std::collections::HashMap::new();
    for line in lines(inodes).iter().skip(1) {
        if let Some(m) = re!(r"^(.*\S)\s+(\d+)%$").captures(line) {
            inode_use.insert(m[1].to_string(), m[2].parse::<f64>().unwrap_or(0.0));
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut result = Vec::new();
    for line in lines(space).iter().skip(1) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 6 {
            continue;
        }
        let mount = parts[5..].join(" ");
        let num = |s: &str| s.parse::<u64>().unwrap_or(0);
        let (size, used, available) = (num(parts[2]), num(parts[3]), num(parts[4]));
        if seen.contains(parts[0]) || mount.starts_with("/boot/efi") || size == 0 {
            continue;
        }
        seen.insert(parts[0].to_string());
        let usable = used + available;
        result.push(Filesystem {
            source: parts[0].into(),
            kind: parts[1].into(),
            inodes_percent: inode_use.get(&mount).copied(),
            mount,
            size,
            used,
            available,
            percent: if usable > 0 { used as f64 / usable as f64 * 100.0 } else { 0.0 },
        });
    }
    result
}

pub async fn filesystems() -> Vec<Filesystem> {
    let mut space: Vec<&str> = vec!["df", "-B1", "--output=source,fstype,size,used,avail,target"];
    let mut inodes: Vec<&str> = vec!["df", "--output=target,ipcent"];
    for kind in SKIPPED {
        space.extend(["-x", kind]);
        inodes.extend(["-x", kind]);
    }
    let (space, inodes) = tokio::join!(run(&space, Opts::default()), run(&inodes, Opts::default()));
    parse_df(&space.stdout, &inodes.stdout)
}

pub fn load_average() -> [f64; 3] {
    let text = read_text("/proc/loadavg");
    let mut it = text.split_whitespace().map(|v| v.parse().unwrap_or(0.0));
    [it.next().unwrap_or(0.0), it.next().unwrap_or(0.0), it.next().unwrap_or(0.0)]
}

fn cpu_model() -> String {
    let info = read_text("/proc/cpuinfo");
    for key in ["model name", "Model", "Hardware", "cpu model", "Processor"] {
        for line in info.lines() {
            if let Some((k, v)) = line.split_once(':')
                && k.trim() == key && !v.trim().is_empty() {
                    return v.trim().to_string();
                }
        }
    }
    "Unknown".into()
}

fn cores() -> i64 {
    // SAFETY: sysconf has no preconditions.
    unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) }.max(1) as i64
}

/// The processor family in the names Node.js used (x64, arm64), which the interface shows.
pub fn arch() -> String {
    match uname().machine.as_str() {
        "x86_64" => "x64".into(),
        "aarch64" => "arm64".into(),
        other => other.into(),
    }
}

pub async fn overview() -> Value {
    let u = uname();
    let uptime: f64 = read_text("/proc/uptime").split_whitespace().next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let os = os_release().into_iter().find(|(k, _)| k == "PRETTY_NAME").map(|(_, v)| v).unwrap_or_else(|| "Linux".into());
    json!({
        "host": { "name": u.nodename, "os": os, "kernel": u.release, "arch": arch(), "uptime": uptime },
        "cpu": { "model": cpu_model(), "cores": cores(), "percent": cpu_percent(), "load": load_average() },
        "memory": memory(),
        "filesystems": filesystems().await,
    })
}

pub fn history(hours: i64) -> Value {
    let since = now_ms() - hours * 3_600_000;
    let conn = db();
    let Ok(mut stmt) = conn.prepare("SELECT at, cpu, mem, disk, load FROM samples WHERE at >= ? ORDER BY at") else {
        return json!([]);
    };
    let rows = stmt.query_map([since], |r| {
        Ok(json!({
            "at": r.get::<_, i64>(0)?, "cpu": r.get::<_, f64>(1)?, "mem": r.get::<_, f64>(2)?,
            "disk": r.get::<_, f64>(3)?, "load": r.get::<_, f64>(4)?,
        }))
    });
    match rows {
        Ok(rows) => Value::Array(rows.flatten().collect()),
        Err(_) => json!([]),
    }
}

fn round(value: f64, places: i32) -> f64 {
    let f = 10f64.powi(places);
    (value * f).round() / f
}

async fn record() {
    let root = filesystems().await.into_iter().find(|f| f.mount == "/").map(|f| f.percent).unwrap_or(0.0);
    let _ = db().execute(
        "INSERT OR REPLACE INTO samples (at, cpu, mem, disk, load) VALUES (?, ?, ?, ?, ?)",
        rusqlite::params![now_ms(), round(cpu_percent(), 1), round(memory().percent, 1), round(root, 1), round(load_average()[0], 2)],
    );
}

pub fn start_sampling() {
    sample_cpu();
    tokio::spawn(async {
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        loop {
            tick.tick().await;
            sample_cpu();
        }
    });
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_secs(6)).await;
        let mut tick = tokio::time::interval(Duration::from_secs(SAMPLE_EVERY_SECONDS));
        loop {
            tick.tick().await;
            record().await;
        }
    });
    tokio::spawn(async {
        let mut tick = tokio::time::interval(Duration::from_secs(3600));
        loop {
            tick.tick().await;
            prune();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn df() {
        let space = "Filesystem     Type  1B-blocks      Used     Avail Mounted on\n/dev/sda1 ext4 100 60 40 /\n/dev/sda1 ext4 100 60 40 /var/lib/docker\n/dev/sda15 vfat 10 1 9 /boot/efi\n/dev/sdb1 xfs 200 50 150 /srv/my data\n";
        let inodes = "Mounted on IUse%\n/ 12%\n/srv/my data 3%\n";
        let fs = parse_df(space, inodes);
        assert_eq!(fs.len(), 2);
        assert_eq!(fs[0].percent, 60.0);
        assert_eq!(fs[0].inodes_percent, Some(12.0));
        assert_eq!(fs[1].mount, "/srv/my data");
        assert_eq!(fs[1].inodes_percent, Some(3.0));
    }
}
