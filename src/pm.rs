//! One backend per package manager, behind the same functions, so the rest of Balai does not need
//! to know which Linux distribution it runs on.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use regex::Regex;
use serde::Serialize;

use crate::platform::platform;
use crate::re;
use crate::sys::{Opts, Output, has, lines, read_text, run};
use crate::util::{blocks, field, natural_cmp, now_ms, percent_decode, uname};

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Upgrade {
    pub name: String,
    pub current: String,
    pub next: String,
    pub security: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct InstalledPackage {
    pub name: String,
    pub version: String,
    pub size: u64,
    pub summary: String,
    /// Chosen by someone, as opposed to pulled in as a dependency.
    pub manual: bool,
    /// Part of the base system; the panel will not remove it.
    pub locked: bool,
}

/// Sizes of the version an update installs, in bytes; None where the package manager does not say.
#[derive(Clone, Debug, Default)]
pub struct UpgradeSize {
    pub download: Option<u64>,
    pub installed: Option<u64>,
    /// Already downloaded, so nothing is fetched for it.
    pub cached: bool,
}

pub struct Simulation {
    pub ok: bool,
    /// Every package the removal would take away, the requested one included.
    pub removed: Vec<String>,
    pub message: String,
}

pub struct Cache {
    pub roots: &'static [&'static str],
    pub pattern: &'static Regex,
    /// The command that clears the cache; files are deleted directly when absent.
    pub clean: Option<Vec<String>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pm {
    Apt,
    Dnf,
    Yum,
    Zypper,
    Pacman,
    Apk,
}

/// The package manager of this system, or None when Balai does not know it.
pub fn backend() -> Option<Pm> {
    Some(match platform().manager? {
        "apt" => Pm::Apt,
        "dnf" => Pm::Dnf,
        "yum" => Pm::Yum,
        "zypper" => Pm::Zypper,
        "pacman" => Pm::Pacman,
        "apk" => Pm::Apk,
        _ => return None,
    })
}

// ---- Shared helpers -------------------------------------------------------------------------

/// Packages the panel never removes, on any system: losing them breaks booting, logging in or managing packages.
const BASE: &[&str] = &[
    "bash", "busybox", "coreutils", "glibc", "musl", "libc6", "systemd", "openrc", "sudo", "util-linux", "filesystem",
    "setup", "basesystem", "rpm", "dnf", "dnf5", "yum", "zypper", "libzypp", "pacman", "apk-tools", "alpine-base",
    "alpine-baselayout", "alpine-keys", "base", "grub", "grub2", "shim", "linux-firmware",
];

fn kernel_package(name: &str) -> bool {
    re!(r"^(kernel(-core|-modules|-default|-uek)?|linux(-lts|-zen|-hardened|-virt|-edge|-rpi)?)$").is_match(name)
}

pub fn base_name(name: &str) -> &str {
    name.split(':').next().unwrap_or(name)
}

fn locked_by_name(name: &str, extra: &HashSet<String>) -> bool {
    let base = base_name(name);
    BASE.contains(&base) || extra.contains(base) || kernel_package(base) || re!(r"^(grub2?|shim)(-|$)").is_match(base)
}

/// A newer kernel is installed than the one running, or the running one was replaced.
fn kernel_reboot() -> bool {
    let kernel = uname().release;
    for dir in ["/usr/lib/modules", "/lib/modules"] {
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        let mut names: Vec<String> = rd
            .flatten()
            .filter_map(|e| e.file_name().to_str().map(String::from))
            .filter(|n| n.starts_with(|c: char| c.is_ascii_digit()))
            .collect();
        if names.is_empty() {
            return false;
        }
        if !names.contains(&kernel) {
            return true;
        }
        names.sort_by(|a, b| natural_cmp(a, b));
        return names.last() != Some(&kernel);
    }
    false
}

fn newest_change(paths: &[&str]) -> Option<i64> {
    let newest = paths
        .iter()
        .filter_map(|p| std::fs::metadata(p).ok()?.modified().ok())
        .filter_map(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .max()?;
    Some(((now_ms() - newest) as f64 / 1000.0).round() as i64)
}

/// Sizes like "1.5 MiB" (pacman) into bytes.
pub fn unit_size(text: &str) -> u64 {
    let Some(m) = re!(r"(?i)^([\d.,]+)\s*([KMGT]?)i?B$").captures(text.trim()) else { return 0 };
    let power = match m[2].to_ascii_uppercase().as_str() {
        "K" => 1,
        "M" => 2,
        "G" => 3,
        "T" => 4,
        _ => 0,
    };
    let value: f64 = m[1].replace(',', ".").parse().unwrap_or(0.0);
    (value * 1024f64.powi(power)).round() as u64
}

/// The last meaningful lines of a failed command, for showing why.
fn why(result: &Output, fallback: &str) -> String {
    let mut all = lines(&result.stderr);
    all.extend(lines(&result.stdout));
    let all: Vec<String> =
        all.into_iter().filter(|l| !re!(r"^(Last metadata|Updating|Dependencies resolved)").is_match(l)).collect();
    let text = all[all.len().saturating_sub(2)..].join(" ");
    if text.is_empty() { fallback.to_string() } else { text }
}

fn removed_lines(stdout: &str) -> Vec<String> {
    lines(stdout).iter().filter_map(|l| re!(r"^Remv (\S+)").captures(l).map(|c| c[1].to_string())).collect()
}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

async fn sh(cmd: &[&str], seconds: u64) -> Output {
    run(cmd, Opts::secs(seconds)).await
}

// ---- rpm (dnf, yum, zypper) ----------------------------------------------------------------

async fn rpm_installed(manual: impl Fn(&str) -> bool, extra: &HashSet<String>) -> Vec<InstalledPackage> {
    let result = sh(&["rpm", "-qa", "--qf", "%{NAME}\\t%{VERSION}-%{RELEASE}\\t%{SIZE}\\t%{SUMMARY}\\n"], 60).await;
    let mut order: Vec<String> = Vec::new();
    let mut by_name: HashMap<String, InstalledPackage> = HashMap::new();
    for line in result.stdout.split('\n') {
        let mut f = line.split('\t');
        let (name, version, size, summary) = (f.next().unwrap_or(""), f.next(), f.next(), f.next());
        if name.is_empty() || name == "gpg-pubkey" {
            continue;
        }
        let size: u64 = size.and_then(|s| s.parse().ok()).unwrap_or(0);
        // Several kernels can be installed under one name: count them together.
        if let Some(seen) = by_name.get_mut(name) {
            seen.size += size;
            if let Some(v) = version.filter(|v| *v > seen.version.as_str()) {
                seen.version = v.to_string();
            }
            continue;
        }
        order.push(name.to_string());
        by_name.insert(
            name.to_string(),
            InstalledPackage {
                name: name.to_string(),
                version: version.unwrap_or("").to_string(),
                size,
                summary: summary.unwrap_or("").to_string(),
                manual: manual(name),
                locked: locked_by_name(name, extra),
            },
        );
    }
    order.into_iter().filter_map(|n| by_name.remove(&n)).collect()
}

fn rpm_name(nevra: &str) -> String {
    re!(r"-[^-]+-[^-]+$").replace(nevra, "").into_owned()
}

const ARCHES: &str = r"(x86_64|aarch64|noarch|i686|ppc64le|s390x)";

// ---- apt ------------------------------------------------------------------------------------

pub const APT_ENV: &[(&str, &str)] =
    &[("DEBIAN_FRONTEND", "noninteractive"), ("APT_LISTCHANGES_FRONTEND", "none"), ("NEEDRESTART_SUSPEND", "1")];
const APT: &[&str] = &[
    "apt-get", "-y", "-q",
    "-o", "DPkg::Lock::Timeout=120",
    // Config files already on the server are kept, and no question is ever asked.
    "-o", "Dpkg::Options::=--force-confdef",
    "-o", "Dpkg::Options::=--force-confold",
];

fn apt_cmd(rest: &[&str]) -> Vec<String> {
    let mut v = strings(APT);
    v.extend(strings(rest));
    v
}

async fn apt_run(cmd: &[&str], seconds: u64) -> Output {
    run(cmd, Opts::secs(seconds).env(APT_ENV)).await
}

// ---- dnf and yum (Fedora, RHEL, Rocky, AlmaLinux, CentOS Stream, Oracle Linux, Amazon Linux) ----

fn is_dnf5() -> bool {
    has("dnf5") || read_text("/usr/bin/dnf").contains("dnf5")
}

/// Package names in dnf's "Removing:" tables (the tables of `remove` and `autoremove` with --assumeno).
pub fn dnf_removed(output: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut inside = false;
    let arch = re!(r"^(x86_64|aarch64|noarch|i686|ppc64le|s390x)$");
    for line in output.split('\n') {
        let t = line.trim();
        if re!(r"(?i)^Removing").is_match(t) && t.ends_with(':') {
            inside = true;
            continue;
        }
        if re!(r"(?i)^(Transaction Summary|Installing|Upgrading|Downgrading|Reinstalling)").is_match(t) {
            inside = false;
        }
        if !inside {
            continue;
        }
        let parts: Vec<&str> = t.split_whitespace().collect();
        if parts.len() >= 3 && arch.is_match(parts[1]) {
            names.push(parts[0].to_string());
        }
    }
    names
}

fn dnf_protected() -> HashSet<String> {
    let mut names = HashSet::new();
    for dir in ["/etc/dnf/protected.d", "/etc/yum/protected.d"] {
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        for e in rd.flatten() {
            for name in lines(&read_text(e.path())) {
                if !name.starts_with('#') {
                    names.insert(name);
                }
            }
        }
    }
    names
}

// ---- zypper (openSUSE, SUSE) ----------------------------------------------------------------

/// Rows of zypper's "a | b | c" tables.
pub fn zypper_rows(output: &str) -> Vec<Vec<String>> {
    output
        .split('\n')
        .filter(|l| l.contains('|') && !re!(r"^[-+|]+$").is_match(l.trim()))
        .map(|l| l.split('|').map(|c| c.trim().to_string()).collect())
        .collect()
}

// ---- pacman (Arch, Manjaro) --------------------------------------------------------------------

fn pacman_conf_list(key: &str) -> HashSet<String> {
    let conf = read_text("/etc/pacman.conf");
    for line in conf.lines() {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix(key)
            && let Some(v) = rest.trim_start().strip_prefix('=') {
                return v.split_whitespace().map(String::from).collect();
            }
    }
    HashSet::new()
}

// ---- apk (Alpine) ---------------------------------------------------------------------------

/// "busybox-1.36.1-r29" into its name.
pub fn apk_name(full: &str) -> String {
    re!(r"-\d[^-]*-r\d+$").replace(full, "").into_owned()
}

/// `apk info -s/-d` print "<pkg> installed size:" or "<pkg> description:" with the value on the next line.
fn apk_paired(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let all: Vec<&str> = text.split('\n').collect();
    for (i, line) in all.iter().enumerate() {
        if let Some(c) = re!(r"^(\S+) (installed size|description):$").captures(line) {
            map.insert(c[1].to_string(), all.get(i + 1).unwrap_or(&"").trim().to_string());
        }
    }
    map
}

impl Pm {
    pub fn id(self) -> &'static str {
        match self {
            Pm::Apt => "apt",
            Pm::Dnf => "dnf",
            Pm::Yum => "yum",
            Pm::Zypper => "zypper",
            Pm::Pacman => "pacman",
            Pm::Apk => "apk",
        }
    }

    /// Single updates are not supported everywhere: Arch only supports upgrading everything at once.
    pub fn can_upgrade_one(self) -> bool {
        self != Pm::Pacman
    }

    /// Removing a package together with its configuration files.
    pub fn can_purge(self) -> bool {
        matches!(self, Pm::Apt | Pm::Pacman | Pm::Apk)
    }

    /// Whether updates are marked as security fixes.
    pub fn tracks_security(self) -> bool {
        matches!(self, Pm::Apt | Pm::Dnf | Pm::Yum)
    }

    pub fn env(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Pm::Apt => APT_ENV,
            Pm::Dnf | Pm::Yum => &[("LC_ALL", "C")],
            _ => &[],
        }
    }

    pub async fn upgrades(self) -> Vec<Upgrade> {
        match self {
            Pm::Apt => {
                let result = sh(&["apt", "list", "--upgradable"], 60).await;
                lines(&result.stdout)
                    .iter()
                    .filter_map(|l| {
                        let m = re!(r"^([^/\s]+)/(\S+)\s+(\S+)\s+\S+\s+\[upgradable from: ([^\]]+)\]").captures(l)?;
                        Some(Upgrade { name: m[1].into(), next: m[3].into(), current: m[4].into(), security: m[2].contains("-security") })
                    })
                    .collect()
            }
            Pm::Dnf | Pm::Yum => {
                let id = self.id();
                let advisory: Vec<&str> =
                    if is_dnf5() { vec!["dnf", "-q", "advisory", "list", "--security"] } else { vec![id, "-q", "updateinfo", "list", "--security"] };
                let check_cmd = [id, "-q", "check-update"];
                let (check, advisories) = tokio::join!(sh(&check_cmd, 180), sh(&advisory, 180));
                // check-update exits with 100 when there are updates.
                let mut found: Vec<(String, String)> = Vec::new();
                let row = re!(r"^(\S+)\.(x86_64|aarch64|noarch|i686|ppc64le|s390x)\s+(\S+)\s+\S+");
                for line in check.stdout.split('\n') {
                    if line.starts_with("Obsoleting") || line.starts_with("Security:") {
                        break;
                    }
                    if let Some(m) = row.captures(line) {
                        // The epoch ("1:") is left out, as in the installed version shown next to it.
                        found.push((m[1].to_string(), re!(r"^\d+:").replace(&m[3], "").into_owned()));
                    }
                }
                let arch_suffix = Regex::new(&format!(r"\.{ARCHES}$")).unwrap();
                let security: HashSet<String> = lines(&advisories.stdout)
                    .iter()
                    .map(|l| l.split_whitespace().last().unwrap_or("").to_string())
                    .map(|nevra| rpm_name(&arch_suffix.replace(&nevra, "")))
                    .collect();
                let mut current = HashMap::new();
                if !found.is_empty() {
                    let mut names: Vec<&str> = Vec::new();
                    for (n, _) in &found {
                        if !names.contains(&n.as_str()) {
                            names.push(n);
                        }
                    }
                    let mut cmd = vec!["rpm", "-q", "--qf", "%{NAME}\\t%{VERSION}-%{RELEASE}\\n"];
                    cmd.extend(names);
                    for line in lines(&sh(&cmd, 60).await.stdout) {
                        if let Some((n, v)) = line.split_once('\t') {
                            current.insert(n.to_string(), v.to_string());
                        }
                    }
                }
                found
                    .into_iter()
                    .map(|(name, next)| Upgrade {
                        current: current.get(&name).cloned().unwrap_or_default(),
                        security: security.contains(&name),
                        name,
                        next,
                    })
                    .collect()
            }
            Pm::Zypper => {
                let result = sh(&["zypper", "-n", "-q", "list-updates"], 180).await;
                zypper_rows(&result.stdout)
                    .into_iter()
                    .filter(|r| r[0] == "v" && r.len() >= 6)
                    .map(|r| Upgrade { name: r[2].clone(), current: r[3].clone(), next: r[4].clone(), security: false })
                    .collect()
            }
            Pm::Pacman => {
                // checkupdates (pacman-contrib) uses its own copy of the package database, so nothing is half-synced.
                let mut result = if has("checkupdates") { Some(sh(&["checkupdates"], 180).await) } else { None };
                // checkupdates exits with 2 when there is nothing to update and 1 when it cannot run.
                if result.as_ref().is_none_or(|r| r.code == 1) {
                    result = Some(sh(&["pacman", "-Qu"], 60).await);
                }
                lines(&result.unwrap().stdout)
                    .iter()
                    .filter_map(|l| {
                        let m = re!(r"^(\S+)\s+(\S+)\s+->\s+(\S+)").captures(l)?;
                        Some(Upgrade { name: m[1].into(), current: m[2].into(), next: m[3].into(), security: false })
                    })
                    .collect()
            }
            Pm::Apk => {
                let result = sh(&["apk", "version", "-l", "<"], 60).await;
                lines(&result.stdout)
                    .iter()
                    .filter_map(|l| {
                        let m = re!(r"^(\S+)\s+<\s+(\S+)").captures(l)?;
                        let name = apk_name(&m[1]);
                        let current = m[1].get(name.len() + 1..).unwrap_or("").to_string();
                        Some(Upgrade { name, current, next: m[2].into(), security: false })
                    })
                    .collect()
            }
        }
    }

    /// Download and installed sizes of the versions the updates bring.
    pub async fn sizes(self, upgrades: &[Upgrade]) -> HashMap<String, UpgradeSize> {
        let mut sizes = HashMap::new();
        match self {
            Pm::Apt => {
                for batch in upgrades.chunks(300) {
                    let wanted: Vec<String> = batch.iter().map(|u| format!("{}={}", u.name, u.next)).collect();
                    let mut cmd = vec!["apt-cache", "show", "--no-all-versions"];
                    cmd.extend(wanted.iter().map(String::as_str));
                    let result = sh(&cmd, 60).await;
                    for block in blocks(&result.stdout) {
                        let name = field(block, "Package");
                        if name.is_empty() || sizes.contains_key(name) {
                            continue;
                        }
                        let file = percent_decode(field(block, "Filename").rsplit('/').next().unwrap_or(""));
                        sizes.insert(
                            name.to_string(),
                            UpgradeSize {
                                download: field(block, "Size").parse().ok().filter(|v| *v > 0),
                                installed: field(block, "Installed-Size").parse::<u64>().ok().map(|v| v * 1024).filter(|v| *v > 0),
                                cached: !file.is_empty() && Path::new(&format!("/var/cache/apt/archives/{file}")).exists(),
                            },
                        );
                    }
                }
            }
            Pm::Dnf | Pm::Yum => {
                if upgrades.is_empty() || !has("dnf") {
                    return sizes;
                }
                // dnf5 needs the line end written out and does not read \t, so the fields are split by spaces.
                let format = format!("%{{name}} %{{downloadsize}} %{{installsize}}{}", if is_dnf5() { "\\n" } else { "" });
                let result = sh(&["dnf", "-q", "repoquery", "--upgrades", "--latest-limit", "1", "--queryformat", &format], 180).await;
                for line in lines(&result.stdout) {
                    let f: Vec<&str> = line.split_whitespace().collect();
                    if let Some(name) = f.first() {
                        sizes.entry(name.to_string()).or_insert(UpgradeSize {
                            download: f.get(1).and_then(|v| v.parse().ok()).filter(|v| *v > 0),
                            installed: f.get(2).and_then(|v| v.parse().ok()).filter(|v| *v > 0),
                            cached: false,
                        });
                    }
                }
            }
            Pm::Pacman => {
                if upgrades.is_empty() {
                    return sizes;
                }
                let mut cmd = vec!["pacman", "-Si"];
                cmd.extend(upgrades.iter().map(|u| u.name.as_str()));
                let result = sh(&cmd, 60).await;
                let cache: Vec<String> = std::fs::read_dir("/var/cache/pacman/pkg")
                    .map(|rd| rd.flatten().filter_map(|e| e.file_name().to_str().map(String::from)).collect())
                    .unwrap_or_default();
                for block in blocks(&result.stdout) {
                    let name = field(block, "Name");
                    if name.is_empty() || sizes.contains_key(name) {
                        continue;
                    }
                    let prefix = format!("{name}-{}-", field(block, "Version"));
                    let cached = cache.iter().any(|f| f.starts_with(&prefix) && !f.ends_with(".sig"));
                    let d = unit_size(field(block, "Download Size"));
                    let i = unit_size(field(block, "Installed Size"));
                    sizes.insert(
                        name.to_string(),
                        UpgradeSize { download: (d > 0).then_some(d), installed: (i > 0).then_some(i), cached },
                    );
                }
            }
            Pm::Zypper | Pm::Apk => {}
        }
        sizes
    }

    /// Updates the manager will not install with a plain upgrade, such as apt's "kept back".
    pub async fn kept_back(self) -> Vec<String> {
        if self != Pm::Apt {
            return Vec::new();
        }
        let result = apt_run(&["apt-get", "-s", "-o", "Debug::NoLocking=1", "upgrade"], 60).await;
        let text: Vec<&str> = result.stdout.split('\n').collect();
        let Some(start) = text.iter().position(|l| l.ends_with("kept back:")) else { return Vec::new() };
        let mut names = Vec::new();
        for line in &text[start + 1..] {
            if !line.starts_with(' ') {
                break;
            }
            names.extend(line.split_whitespace().map(String::from));
        }
        names
    }

    pub async fn refresh(self) -> Output {
        match self {
            Pm::Apt => apt_run(&["apt-get", "update", "-q"], 180).await,
            Pm::Dnf | Pm::Yum => sh(&[self.id(), "-q", "makecache", "--refresh"], 300).await,
            Pm::Zypper => sh(&["zypper", "-n", "refresh"], 300).await,
            Pm::Pacman => {
                if has("checkupdates") {
                    let result = sh(&["checkupdates"], 180).await;
                    if result.code != 1 {
                        return Output { ok: true, ..result };
                    }
                }
                // Only full upgrades are offered on Arch, so syncing the database cannot leave a partial upgrade behind.
                sh(&["pacman", "-Sy", "--noconfirm"], 300).await
            }
            Pm::Apk => sh(&["apk", "update"], 300).await,
        }
    }

    pub fn index_age(self) -> Option<i64> {
        match self {
            Pm::Apt => newest_change(&["/var/lib/apt/periodic/update-success-stamp", "/var/cache/apt/pkgcache.bin"]),
            Pm::Dnf | Pm::Yum => newest_change(&["/var/cache/dnf", "/var/cache/libdnf5", "/var/cache/yum"]),
            Pm::Zypper => newest_change(&["/var/cache/zypp/raw", "/var/cache/zypp/solv"]),
            Pm::Pacman => newest_change(&["/var/lib/pacman/sync"]),
            Pm::Apk => newest_change(&["/var/cache/apk", "/lib/apk/db/installed"]),
        }
    }

    pub async fn reboot(self) -> (bool, Vec<String>) {
        match self {
            Pm::Apt => (Path::new("/var/run/reboot-required").exists(), lines(&read_text("/var/run/reboot-required.pkgs"))),
            Pm::Dnf | Pm::Yum => {
                let command: Option<Vec<&str>> = if has("needs-restarting") {
                    Some(vec!["needs-restarting", "-r"])
                } else if is_dnf5() {
                    Some(vec!["dnf", "needs-restarting", "-r"])
                } else {
                    None
                };
                if let Some(cmd) = command {
                    let result = sh(&cmd, 60).await;
                    // Exit 1 means a restart is needed, 0 that it is not; anything else means the check is unavailable.
                    if result.code == 0 || result.code == 1 {
                        return (result.code == 1, Vec::new());
                    }
                }
                (kernel_reboot(), Vec::new())
            }
            Pm::Zypper => {
                if has("zypper") {
                    let result = sh(&["zypper", "needs-rebooting"], 60).await;
                    // 102: a restart is needed; 0: it is not.
                    if result.code == 102 || result.code == 0 {
                        return (result.code == 102, Vec::new());
                    }
                }
                (kernel_reboot(), Vec::new())
            }
            Pm::Pacman | Pm::Apk => (kernel_reboot(), Vec::new()),
        }
    }

    pub async fn installed(self) -> Vec<InstalledPackage> {
        match self {
            Pm::Apt => {
                let (query, manual) = tokio::join!(
                    sh(
                        &[
                            "dpkg-query",
                            "-W",
                            "-f=${binary:Package}\\t${Version}\\t${Installed-Size}\\t${db:Status-Abbrev}\\t${Essential}\\t${Priority}\\t${binary:Summary}\\n",
                        ],
                        30
                    ),
                    sh(&["apt-mark", "showmanual"], 30)
                );
                let chosen: HashSet<String> = lines(&manual.stdout).into_iter().collect();
                let kernel = uname().release;
                let mut list = Vec::new();
                for line in query.stdout.split('\n') {
                    let f: Vec<&str> = line.split('\t').collect();
                    let name = f[0];
                    let status = f.get(3).copied().unwrap_or("");
                    if name.is_empty() || !status.starts_with("ii") {
                        continue;
                    }
                    let base = base_name(name);
                    let priority = f.get(5).copied().unwrap_or("");
                    list.push(InstalledPackage {
                        name: name.to_string(),
                        version: f.get(1).copied().unwrap_or("").to_string(),
                        size: f.get(2).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0) * 1024,
                        summary: f.get(6).copied().unwrap_or("").to_string(),
                        manual: chosen.contains(name) || chosen.contains(base),
                        locked: f.get(4) == Some(&"yes")
                            || priority == "required"
                            || priority == "important"
                            || base.contains(kernel.as_str())
                            || re!(r"^(grub|shim|linux-image-(generic|virtual|amd64|arm64|cloud)$)").is_match(base),
                    });
                }
                list
            }
            Pm::Dnf | Pm::Yum => {
                let id = self.id();
                let cmd: Vec<&str> = if is_dnf5() {
                    vec!["dnf", "-q", "repoquery", "--userinstalled", "--queryformat", "%{name}\\n"]
                } else {
                    vec![id, "-q", "repoquery", "--userinstalled", "--qf", "%{name}"]
                };
                let user = sh(&cmd, 120).await;
                let chosen: HashSet<String> = lines(&user.stdout).into_iter().collect();
                let known = user.ok && !chosen.is_empty();
                rpm_installed(|n| if known { chosen.contains(n) } else { true }, &dnf_protected()).await
            }
            Pm::Zypper => {
                let auto: HashSet<String> = lines(&read_text("/var/lib/zypp/AutoInstalled")).into_iter().collect();
                rpm_installed(|n| !auto.contains(n), &HashSet::new()).await
            }
            Pm::Pacman => {
                let result = sh(&["pacman", "-Qi"], 60).await;
                let hold = pacman_conf_list("HoldPkg");
                blocks(&result.stdout)
                    .into_iter()
                    .filter_map(|block| {
                        let name = field(block, "Name");
                        if name.is_empty() {
                            return None;
                        }
                        Some(InstalledPackage {
                            name: name.to_string(),
                            version: field(block, "Version").to_string(),
                            size: unit_size(field(block, "Installed Size")),
                            summary: field(block, "Description").to_string(),
                            manual: field(block, "Install Reason").starts_with("Explicitly"),
                            locked: locked_by_name(name, &hold),
                        })
                    })
                    .collect()
            }
            Pm::Apk => {
                let listed = sh(&["apk", "info", "-v"], 60).await;
                let full: Vec<String> = lines(&listed.stdout).into_iter().filter(|l| !l.starts_with("WARNING")).collect();
                let names: Vec<String> = full.iter().map(|f| apk_name(f)).collect();
                let mut s_cmd = vec!["apk", "info", "-s"];
                s_cmd.extend(names.iter().map(String::as_str));
                let mut d_cmd = vec!["apk", "info", "-d"];
                d_cmd.extend(names.iter().map(String::as_str));
                let (sizes, descriptions) = tokio::join!(sh(&s_cmd, 60), sh(&d_cmd, 60));
                let size = apk_paired(&sizes.stdout);
                let description = apk_paired(&descriptions.stdout);
                let world: HashSet<String> = lines(&read_text("/etc/apk/world"))
                    .iter()
                    .map(|e| e.split(['<', '>', '=', '~']).next().unwrap_or("").to_string())
                    .collect();
                let extra: HashSet<String> = ["openrc", "alpine-conf", "libc-utils"].iter().map(|s| s.to_string()).collect();
                full.iter()
                    .map(|f| {
                        let name = apk_name(f);
                        InstalledPackage {
                            version: f.get(name.len() + 1..).unwrap_or("").to_string(),
                            size: unit_size(size.get(f).map(String::as_str).unwrap_or("")),
                            summary: description.get(f).cloned().unwrap_or_default(),
                            manual: world.contains(&name),
                            locked: locked_by_name(&name, &extra),
                            name,
                        }
                    })
                    .collect()
            }
        }
    }

    pub async fn simulate_remove(self, name: &str) -> Simulation {
        let fail = |message: String| Simulation { ok: false, removed: Vec::new(), message };
        let ok = |removed: Vec<String>| Simulation { ok: true, removed, message: String::new() };
        match self {
            Pm::Apt => {
                let result = apt_run(&["apt-get", "-s", "remove", name], 60).await;
                if !result.ok {
                    return fail(why(&result, "apt could not work out the removal."));
                }
                ok(removed_lines(&result.stdout))
            }
            Pm::Dnf | Pm::Yum => {
                let id = self.id();
                let result = sh(&[id, "remove", "--assumeno", name], 120).await;
                let removed = dnf_removed(&result.stdout);
                if !removed.is_empty() {
                    return ok(removed);
                }
                if format!("{}{}", result.stdout, result.stderr).to_lowercase().contains("protected") {
                    return ok(vec![name.to_string()]);
                }
                fail(why(&result, &format!("{id} could not work out the removal.")))
            }
            Pm::Zypper => {
                let result = sh(&["zypper", "-n", "remove", "--dry-run", "--clean-deps", name], 120).await;
                let text: Vec<&str> = result.stdout.split('\n').collect();
                let Some(start) = text.iter().position(|l| l.contains("going to be REMOVED:")) else {
                    return fail(why(&result, "zypper could not work out the removal."));
                };
                let mut removed = Vec::new();
                for line in &text[start + 1..] {
                    if line.trim().is_empty() {
                        break;
                    }
                    removed.extend(line.split_whitespace().map(String::from));
                }
                ok(removed)
            }
            Pm::Pacman => {
                let result = sh(&["pacman", "-Rs", "--print", "--print-format", "%n", name], 60).await;
                if !result.ok {
                    return fail(why(&result, "pacman could not work out the removal."));
                }
                ok(lines(&result.stdout))
            }
            Pm::Apk => {
                let result = sh(&["apk", "del", "--simulate", name], 60).await;
                let removed: Vec<String> = lines(&result.stdout)
                    .iter()
                    .filter_map(|l| re!(r"^\(\d+/\d+\) Purging (\S+)").captures(l).map(|c| c[1].to_string()))
                    .collect();
                if !removed.is_empty() {
                    return ok(removed);
                }
                if format!("{}{}", result.stdout, result.stderr).to_lowercase().contains("required by") {
                    return fail(format!("Other installed packages need {name}, so apk keeps it."));
                }
                fail(why(&result, "apk could not work out the removal."))
            }
        }
    }

    pub fn upgrade_command(self, name: Option<&str>) -> Vec<String> {
        match (self, name) {
            (Pm::Apt, None) => apt_cmd(&["upgrade"]),
            (Pm::Apt, Some(n)) => apt_cmd(&["install", "--only-upgrade", n]),
            (Pm::Dnf | Pm::Yum, None) => strings(&[self.id(), "-y", "upgrade"]),
            (Pm::Dnf | Pm::Yum, Some(n)) => strings(&[self.id(), "-y", "upgrade", n]),
            (Pm::Zypper, None) => strings(&["zypper", "-n", "update"]),
            (Pm::Zypper, Some(n)) => strings(&["zypper", "-n", "update", n]),
            (Pm::Pacman, _) => strings(&["pacman", "-Syu", "--noconfirm"]),
            (Pm::Apk, None) => strings(&["apk", "upgrade"]),
            (Pm::Apk, Some(n)) => strings(&["apk", "upgrade", n]),
        }
    }

    pub fn remove_command(self, name: &str, purge: bool) -> Vec<String> {
        match self {
            Pm::Apt => apt_cmd(&[if purge { "purge" } else { "remove" }, name]),
            Pm::Dnf | Pm::Yum => strings(&[self.id(), "-y", "remove", name]),
            Pm::Zypper => strings(&["zypper", "-n", "remove", "--clean-deps", name]),
            Pm::Pacman => strings(&["pacman", if purge { "-Rns" } else { "-Rs" }, "--noconfirm", name]),
            Pm::Apk => {
                let mut v = strings(&["apk", "del"]);
                if purge {
                    v.push("--purge".into());
                }
                v.push(name.into());
                v
            }
        }
    }

    /// Downloaded package files: where they are, and the command that clears them.
    pub fn cache(self) -> Cache {
        match self {
            Pm::Apt => Cache { roots: &["/var/cache/apt/archives"], pattern: re!(r"\.deb$"), clean: Some(strings(&["apt-get", "clean"])) },
            Pm::Dnf | Pm::Yum => Cache {
                roots: &["/var/cache/dnf", "/var/cache/libdnf5", "/var/cache/yum"],
                pattern: re!(r"\.rpm$"),
                clean: Some(strings(&[self.id(), "clean", "packages"])),
            },
            Pm::Zypper => Cache { roots: &["/var/cache/zypp/packages"], pattern: re!(r"\.rpm$"), clean: Some(strings(&["zypper", "-n", "clean"])) },
            Pm::Pacman => Cache {
                roots: &["/var/cache/pacman/pkg"],
                pattern: re!(r"\.pkg\.tar(\.\w+)?$"),
                // paccache keeps the newest copy of each package, so a broken update can still be rolled back.
                clean: Some(if has("paccache") { strings(&["paccache", "-rk1"]) } else { strings(&["pacman", "-Sc", "--noconfirm"]) }),
            },
            Pm::Apk => Cache { roots: &["/var/cache/apk"], pattern: re!(r"\.apk$"), clean: None },
        }
    }

    /// Whether the manager can list dependencies nothing needs any more.
    pub fn has_autoremove(self) -> bool {
        self != Pm::Apk
    }

    pub async fn autoremove_list(self) -> Vec<String> {
        match self {
            Pm::Apt => removed_lines(&apt_run(&["apt-get", "-s", "autoremove"], 60).await.stdout),
            Pm::Dnf | Pm::Yum => dnf_removed(&sh(&[self.id(), "autoremove", "--assumeno"], 120).await.stdout),
            Pm::Zypper => {
                let result = sh(&["zypper", "-n", "-q", "packages", "--unneeded"], 120).await;
                let mut seen = Vec::new();
                for row in zypper_rows(&result.stdout) {
                    if row[0].starts_with('i') && row.len() > 2 && !row[2].is_empty() && !seen.contains(&row[2]) {
                        seen.push(row[2].clone());
                    }
                }
                seen
            }
            Pm::Pacman => lines(&sh(&["pacman", "-Qdtq"], 60).await.stdout),
            Pm::Apk => Vec::new(),
        }
    }

    pub fn autoremove_command(self, names: &[String]) -> Vec<String> {
        match self {
            // No --purge: removal scripts run on a purge can delete data. Settings have their own cleanup item.
            Pm::Apt => apt_cmd(&["autoremove"]),
            Pm::Dnf | Pm::Yum => strings(&[self.id(), "-y", "autoremove"]),
            Pm::Zypper => {
                let mut v = strings(&["zypper", "-n", "remove", "--clean-deps"]);
                v.extend(names.iter().cloned());
                v
            }
            Pm::Pacman => {
                let mut v = strings(&["pacman", "-Rns", "--noconfirm"]);
                v.extend(names.iter().cloned());
                v
            }
            Pm::Apk => Vec::new(),
        }
    }

    /// Settings files left behind by uninstalled packages (only dpkg keeps track of them).
    pub fn has_leftovers(self) -> bool {
        self == Pm::Apt
    }

    pub async fn leftovers_list(self) -> Vec<String> {
        if self != Pm::Apt {
            return Vec::new();
        }
        let result = sh(&["dpkg-query", "-W", "-f=${db:Status-Abbrev}\\t${binary:Package}\\n"], 30).await;
        result
            .stdout
            .split('\n')
            .filter(|l| l.starts_with("rc"))
            .filter_map(|l| l.split('\t').nth(1))
            .filter(|n| !n.is_empty())
            .map(String::from)
            .collect()
    }

    pub fn leftovers_command(self, names: &[String]) -> Vec<String> {
        let mut v = strings(&["dpkg", "--purge"]);
        v.extend(names.iter().cloned());
        v
    }

    /// Files a package installed.
    pub async fn package_files(self, name: &str) -> Vec<String> {
        match self {
            Pm::Apt => {
                for file in [format!("/var/lib/dpkg/info/{name}.list"), format!("/var/lib/dpkg/info/{}.list", base_name(name))] {
                    if Path::new(&file).exists() {
                        return lines(&read_text(&file));
                    }
                }
                // Architecture-qualified names (libc6:amd64) keep their list under that name.
                lines(&sh(&["dpkg-query", "-L", name], 30).await.stdout).into_iter().filter(|l| l.starts_with('/')).collect()
            }
            Pm::Dnf | Pm::Yum | Pm::Zypper => {
                lines(&sh(&["rpm", "-ql", name], 30).await.stdout).into_iter().filter(|l| l.starts_with('/')).collect()
            }
            Pm::Pacman => lines(&sh(&["pacman", "-Qlq", name], 30).await.stdout),
            Pm::Apk => lines(&sh(&["apk", "info", "-L", name], 30).await.stdout)
                .into_iter()
                .filter(|l| !l.ends_with(':'))
                .map(|l| format!("/{l}"))
                .collect(),
        }
    }

    /// Packages pinned to their version, which updates leave alone.
    pub async fn held_packages(self) -> HashSet<String> {
        match self {
            Pm::Apt => lines(&sh(&["apt-mark", "showhold"], 30).await.stdout).into_iter().collect(),
            Pm::Dnf | Pm::Yum => lines(&sh(&["dnf", "-q", "versionlock", "list"], 30).await.stdout)
                .iter()
                .map(|l| re!(r"-\d.*$").replace(&re!(r"^\d+:").replace(l, ""), "").into_owned())
                .collect(),
            Pm::Pacman => pacman_conf_list("IgnorePkg"),
            _ => HashSet::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(apk_name("busybox-1.36.1-r29"), "busybox");
        assert_eq!(apk_name("py3-foo-bar-2.0-r0"), "py3-foo-bar");
        assert_eq!(rpm_name("openssl-libs-3.0.7-27.el9"), "openssl-libs");
        assert_eq!(unit_size("1.5 MiB"), 1_572_864);
        assert_eq!(unit_size("512 B"), 512);
        assert!(locked_by_name("linux-lts", &HashSet::new()));
        assert!(locked_by_name("grub2-tools", &HashSet::new()));
        assert!(!locked_by_name("nginx", &HashSet::new()));
    }

    #[test]
    fn dnf_tables() {
        let out = "Dependencies resolved.\n Package   Arch   Version  Repo  Size\nRemoving:\n nginx  x86_64  1:1.20.1-14.el9  @appstream  1.9 M\nRemoving unused dependencies:\n nginx-core  x86_64  1:1.20.1-14.el9  @appstream  1.9 M\n\nTransaction Summary\n";
        assert_eq!(dnf_removed(out), ["nginx", "nginx-core"]);
    }

    #[test]
    fn zypper_tables() {
        let out = "S | Repository | Name | Current | Available | Arch\n--+------------+------+---------+-----------+-----\nv | Main | curl | 8.0-1.1 | 8.1-1.1 | x86_64\n";
        let rows = zypper_rows(out);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1][2], "curl");
    }

    #[test]
    fn blocks_and_fields() {
        let text = "Package: a\nSize: 10\n\nPackage: b\nInstalled-Size: 4\n";
        let b = blocks(text);
        assert_eq!(b.len(), 2);
        assert_eq!(field(b[0], "Size"), "10");
        assert_eq!(field(b[1], "Package"), "b");
        assert_eq!(field("Download Size  : 1.5 MiB", "Download Size"), "1.5 MiB");
        assert_eq!(apk_paired("a-1-r0 installed size:\n4096 KiB\n").get("a-1-r0").unwrap(), "4096 KiB");
    }
}
