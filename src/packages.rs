//! The Packages page: updates, what installing them takes, installed packages and removing them.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use serde::Serialize;
use serde_json::{Value, json};

use crate::db::{get_setting, set_setting};
use crate::jobs::{Init, Outcome, get_job, running_job, start_job};
use crate::metrics::{Filesystem, filesystems};
use crate::pm::{APT_ENV, InstalledPackage, Pm, Upgrade, UpgradeSize, backend, base_name};
use crate::re;
use crate::sys::{Opts, lines, reason, run, run_lines};
use crate::util::{format_bytes, name_cmp, now_ms};

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PackageState {
    pub upgrades: Vec<Upgrade>,
    pub reboot_required: bool,
    pub reboot_packages: Vec<String>,
    pub index_age: Option<i64>,
    pub checked_at: i64,
    /// The package manager in use, or None when this system's is not supported.
    pub manager: Option<&'static str>,
    pub can_upgrade_one: bool,
    pub can_purge: bool,
    pub tracks_security: bool,
}

static CACHE: Mutex<Option<PackageState>> = Mutex::new(None);
static PLAN_CACHE: Mutex<Option<(String, i64, Value)>> = Mutex::new(None);
static LAST: Mutex<Option<String>> = Mutex::new(None);

fn clear_caches() {
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *PLAN_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub const UNSUPPORTED: &str = "Balai does not know the package manager of this system.";

pub async fn package_state(fresh: bool) -> PackageState {
    if !fresh
        && let Some(cached) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
            && now_ms() - cached.checked_at < 300_000 {
                return cached.clone();
            }
    let Some(pm) = backend() else {
        return PackageState {
            upgrades: Vec::new(),
            reboot_required: false,
            reboot_packages: Vec::new(),
            index_age: None,
            checked_at: now_ms(),
            manager: None,
            can_upgrade_one: false,
            can_purge: false,
            tracks_security: false,
        };
    };
    let (mut upgrades, (reboot_required, reboot_packages)) = tokio::join!(pm.upgrades(), pm.reboot());
    upgrades.sort_by(|a, b| b.security.cmp(&a.security).then_with(|| name_cmp(&a.name, &b.name)));
    let state = PackageState {
        upgrades,
        reboot_required,
        reboot_packages,
        index_age: pm.index_age(),
        checked_at: now_ms(),
        manager: Some(pm.id()),
        can_upgrade_one: pm.can_upgrade_one(),
        can_purge: pm.can_purge(),
        tracks_security: pm.tracks_security(),
    };
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some(state.clone());
    state
}

pub async fn refresh_index() -> (bool, String) {
    let Some(pm) = backend() else { return (false, UNSUPPORTED.into()) };
    let result = pm.refresh().await;
    clear_caches();
    if result.ok { (true, "Package lists are up to date.".into()) } else { (false, reason(&result, "The package lists could not be refreshed.")) }
}

pub fn valid_package(name: &str) -> bool {
    re!(r"^[A-Za-z0-9][A-Za-z0-9+._@-]{0,99}(:[a-z0-9-]+)?$").is_match(name)
}

pub async fn installed_packages() -> Vec<InstalledPackage> {
    let Some(pm) = backend() else { return Vec::new() };
    let mut list = pm.installed().await;
    list.sort_by(|a, b| name_cmp(&a.name, &b.name));
    list
}

fn index(installed: &[InstalledPackage]) -> HashMap<String, InstalledPackage> {
    // dpkg names some packages with their architecture (libc6:amd64) and apt does not, so both forms are indexed.
    let mut by_name = HashMap::new();
    for item in installed {
        by_name.insert(base_name(&item.name).to_string(), item.clone());
        by_name.insert(item.name.clone(), item.clone());
    }
    by_name
}

fn find<'a>(by_name: &'a HashMap<String, InstalledPackage>, item: &str) -> Option<&'a InstalledPackage> {
    by_name.get(item).or_else(|| by_name.get(base_name(item)))
}

fn fail(message: impl Into<String>) -> Value {
    json!({ "ok": false, "message": message.into() })
}

/// What removing a package would take with it, worked out by the package manager without changing anything.
pub async fn removal_plan(name: &str) -> Value {
    let Some(pm) = backend() else { return fail(UNSUPPORTED) };
    if !valid_package(name) {
        return fail("Invalid package name.");
    }
    let by_name = index(&installed_packages().await);
    let Some(target) = find(&by_name, name) else { return fail("That package is not installed.") };
    if target.locked {
        return json!({ "ok": true, "name": name, "removed": [name], "size": target.size, "blocked": [name], "warnings": [] });
    }
    let simulation = pm.simulate_remove(name).await;
    if !simulation.ok {
        return fail(simulation.message);
    }
    let removed = if simulation.removed.is_empty() { vec![name.to_string()] } else { simulation.removed };
    let blocked: Vec<&String> = removed.iter().filter(|item| find(&by_name, item).is_some_and(|p| p.locked)).collect();
    let mut warnings = Vec::new();
    if removed.iter().any(|item| re!(r"^(openssh(-server)?|ssh|dropbear)$").is_match(item)) {
        warnings.push("This removes the SSH server. You will no longer be able to connect to this server remotely.");
    }
    if removed.iter().any(|item| {
        re!(r"^(sudo|ufw|firewalld|nftables|iptables|cron|cronie|chrony|systemd-timesyncd|netplan\.io|ifupdown|network-manager|NetworkManager|cloud-init|wicked)$").is_match(item)
    }) {
        warnings.push("This removes a tool the system relies on for access, networking or scheduled tasks.");
    }
    let size: u64 = removed.iter().map(|item| find(&by_name, item).map(|p| p.size).unwrap_or(0)).sum();
    json!({ "ok": true, "name": name, "removed": removed, "size": size, "blocked": blocked, "warnings": warnings })
}

/// The latest package task, in the shape the Packages page reads.
pub fn package_job() -> Value {
    let last = LAST.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let Some((job, _)) = last.and_then(|id| get_job(&id)) else { return Value::Null };
    let running = job.state == "running";
    json!({
        "id": job.id,
        "title": job.title,
        "running": running,
        "ok": if running { Value::Null } else { Value::Bool(job.state == "done") },
        "output": job.output,
        "startedAt": job.started_at,
        "finishedAt": job.finished_at,
    })
}

pub fn package_job_running() -> bool {
    running_job("packages").is_some()
}

/// Package work can take minutes, so it runs as a task and the interface follows its output.
fn start(title: String, cmd: Vec<String>, env: &'static [(&'static str, &'static str)], estimate: Option<f64>) -> (bool, String) {
    if package_job_running() {
        return (false, "Another package operation is still running.".into());
    }
    let mut init = Init::new("packages", title.clone());
    init.link = Some("/packages");
    init.cancellable = false;
    init.keep = Some("Stopping the package manager halfway can leave packages half installed, so this task runs to the end.");
    let done_title = title.clone();
    let job = start_job(init, move |handle| async move {
        let args: Vec<&str> = cmd.iter().map(String::as_str).collect();
        let opts = Opts { timeout: Some(std::time::Duration::from_secs(1800)), ..Default::default() }.env(env);
        let result = run_lines(&args, opts, |line| {
            // dpkg's percentage counter would fill the output with noise.
            if re!(r"^\(Reading database \.\.\. \d*%?$").is_match(line) {
                return;
            }
            handle.log(line);
            handle.set_now(Some(line.chars().take(200).collect()));
        })
        .await;
        if !result.ok && !result.stderr.is_empty() {
            handle.log(&result.stderr);
        }
        clear_caches();
        let started = handle.job().started_at;
        if let (true, Some(estimate)) = (result.ok, estimate) {
            learn(estimate / learned().0, (now_ms() - started) as f64 / 1000.0);
        }
        if !result.ok {
            let last = handle.job().output.last().cloned();
            return Err(last.unwrap_or_else(|| format!("{done_title} failed.")));
        }
        Ok(Outcome { message: Some(format!("{done_title}: done.")), result: Value::Null })
    });
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(job.id);
    (true, format!("{title} started."))
}

pub async fn upgrade_packages(name: Option<&str>) -> (bool, String) {
    let Some(pm) = backend() else { return (false, UNSUPPORTED.into()) };
    if name.is_some() && !pm.can_upgrade_one() {
        return (false, "This system only supports installing all updates at once.".into());
    }
    if name.is_some_and(|n| !valid_package(n)) {
        return (false, "Invalid package name.".into());
    }
    let plan = update_plan(name).await;
    let estimate = if plan["ok"] == true { plan["seconds"].as_f64() } else { None };
    match name {
        None => start("Installing all updates".into(), pm.upgrade_command(None), pm.env(), estimate),
        Some(n) => start(format!("Updating {n}"), pm.upgrade_command(Some(n)), pm.env(), estimate),
    }
}

pub async fn remove_package(name: &str, purge: bool) -> (bool, String) {
    let plan = removal_plan(name).await;
    if plan["ok"] != true {
        return (false, plan["message"].as_str().unwrap_or("").to_string());
    }
    let blocked: Vec<&str> = plan["blocked"].as_array().map(|a| a.iter().filter_map(|v| v.as_str()).collect()).unwrap_or_default();
    if !blocked.is_empty() {
        return (false, format!("The system needs {}. Nothing was removed.", blocked.iter().take(3).cloned().collect::<Vec<_>>().join(", ")));
    }
    let pm = backend().expect("checked by removal_plan");
    start(format!("Uninstalling {name}"), pm.remove_command(name, purge && pm.can_purge()), pm.env(), None)
}

// ---- Update plan ----------------------------------------------------------------------------

#[derive(Serialize, Clone, Debug)]
pub struct Risk {
    /// safe, caution or blocked.
    pub level: &'static str,
    pub reasons: Vec<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct PlanPackage {
    pub name: String,
    pub download: Option<u64>,
    /// Installed size after the update minus before; None when unknown.
    pub change: Option<i64>,
    pub cached: bool,
    pub restart: bool,
    pub risk: Risk,
}

#[derive(Serialize, Clone, Debug)]
pub struct DiskImpact {
    pub mount: String,
    pub free: i64,
    pub size: i64,
    /// Free space once the update is installed, and at the lowest point while it runs.
    pub after: i64,
    pub during: i64,
    pub uses: Vec<&'static str>,
}

/// Updates to these usually only take full effect after a restart of the server.
fn needs_restart(name: &str) -> bool {
    re!(r"^(linux-(image|modules|headers)|linux(-lts|-zen|-hardened|-virt)?$|kernel(-core|-modules|-default)?$|libc6$|glibc$|systemd$|dbus|libssl|openssl$|microcode|intel-ucode|amd-ucode|linux-firmware)").is_match(name)
}

fn cache_dir(pm: Pm) -> &'static str {
    match pm {
        Pm::Apt => "/var/cache/apt/archives",
        Pm::Dnf => "/var/cache/dnf",
        Pm::Yum => "/var/cache/yum",
        Pm::Zypper => "/var/cache/zypp",
        Pm::Pacman => "/var/cache/pacman/pkg",
        Pm::Apk => "/var/cache/apk",
    }
}

/// Managers that remove downloaded packages once installed, by default.
fn drops_cache(pm: Pm) -> bool {
    matches!(pm, Pm::Dnf | Pm::Yum | Pm::Zypper | Pm::Apk)
}

/// Seconds a run takes before the learned correction: downloading, then unpacking and configuring each package.
fn base_seconds(download: f64, packages: f64, installed: f64) -> f64 {
    8.0 + download / (5.0 * 1024f64.powi(2)) + packages * 1.5 + installed / (40.0 * 1024f64.powi(2))
}

fn learned() -> (f64, u64) {
    let factor = get_setting("pkg_time_factor").and_then(|v| v.parse::<f64>().ok()).filter(|v| *v != 0.0).unwrap_or(1.0);
    let runs = get_setting("pkg_time_runs").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    (factor, runs)
}

/// After an update, moves the estimate towards what this server really took.
fn learn(predicted: f64, actual: f64) {
    if predicted <= 0.0 || actual <= 0.0 {
        return;
    }
    let (factor, runs) = learned();
    let seen = (actual / predicted).clamp(0.2, 5.0);
    let next = if runs > 0 { factor * 0.6 + seen * 0.4 } else { seen };
    set_setting("pkg_time_factor", &((next * 1000.0).round() / 1000.0).to_string());
    set_setting("pkg_time_runs", &(runs + 1).to_string());
}

pub fn mount_of<'a>(path: &str, mounts: &'a [Filesystem]) -> Option<&'a Filesystem> {
    mounts
        .iter()
        .filter(|fs| fs.mount == "/" || path == fs.mount || path.starts_with(&format!("{}/", fs.mount)))
        .max_by_key(|fs| fs.mount.len())
}

/// What installing one update, or all of them, will take: download, disk space, time and restarts.
pub async fn update_plan(name: Option<&str>) -> Value {
    let Some(pm) = backend() else { return fail(UNSUPPORTED) };
    if name.is_some_and(|n| !valid_package(n)) {
        return fail("Invalid package name.");
    }
    let state = package_state(false).await;
    let key = format!("{name:?}|{}", state.checked_at);
    if let Some((k, at, plan)) = PLAN_CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
        && *k == key && now_ms() - at < 120_000 {
            return plan.clone();
        }
    let upgrades: Vec<Upgrade> = match name {
        None => state.upgrades.clone(),
        Some(n) => state.upgrades.iter().filter(|u| u.name == n).cloned().collect(),
    };
    if name.is_some() && upgrades.is_empty() {
        return fail("There is no update for that package.");
    }

    let kept = async {
        if name.is_none() { pm.kept_back().await } else { Vec::new() }
    };
    let (sizes, installed, kept_back, disks): (HashMap<String, UpgradeSize>, _, _, _) =
        tokio::join!(pm.sizes(&upgrades), installed_packages(), kept, filesystems());
    let mut current: HashMap<String, u64> = HashMap::new();
    for item in &installed {
        current.insert(item.name.clone(), item.size);
        current.insert(base_name(&item.name).to_string(), item.size);
    }

    let mut packages: Vec<PlanPackage> = upgrades
        .iter()
        .map(|item| {
            let size = sizes.get(&item.name).or_else(|| sizes.get(base_name(&item.name)));
            let before = current.get(&item.name).or_else(|| current.get(base_name(&item.name)));
            PlanPackage {
                name: item.name.clone(),
                download: size.and_then(|s| s.download),
                change: match (size.and_then(|s| s.installed), before) {
                    (Some(after), Some(before)) => Some(after as i64 - *before as i64),
                    _ => None,
                },
                cached: size.is_some_and(|s| s.cached),
                restart: needs_restart(&item.name),
                risk: Risk { level: "safe", reasons: Vec::new() },
            }
        })
        .collect();

    assess_risks(pm, &upgrades, &mut packages, &kept_back).await;

    let download: u64 = packages.iter().map(|p| if p.cached { 0 } else { p.download.unwrap_or(0) }).sum();
    let cached_bytes: u64 = packages.iter().map(|p| if p.cached { p.download.unwrap_or(0) } else { 0 }).sum();
    let change: i64 = packages.iter().map(|p| p.change.unwrap_or(0)).sum();
    let unknown = packages.iter().filter(|p| p.download.is_none() && p.change.is_none()).count();
    let installed_bytes: u64 = upgrades.iter().map(|u| sizes.get(&u.name).and_then(|s| s.installed).unwrap_or(0)).sum();

    // Programs land on the disk holding /usr; downloads wait on the disk holding the package cache.
    let mut impact: Vec<DiskImpact> = Vec::new();
    let mut touch = |fs: Option<&Filesystem>, using: &'static str, during: i64, after: i64| {
        let Some(fs) = fs else { return };
        let entry = match impact.iter_mut().position(|d| d.mount == fs.mount) {
            Some(i) => &mut impact[i],
            None => {
                impact.push(DiskImpact {
                    mount: fs.mount.clone(),
                    free: fs.available as i64,
                    size: fs.size as i64,
                    after: fs.available as i64,
                    during: fs.available as i64,
                    uses: Vec::new(),
                });
                impact.last_mut().unwrap()
            }
        };
        entry.uses.push(using);
        entry.after -= after;
        entry.during -= during;
    };
    touch(mount_of("/usr", &disks), "programs", change.max(0), change);
    touch(mount_of(cache_dir(pm), &disks), "downloads", download as i64, if drops_cache(pm) { 0 } else { download as i64 });

    let (factor, runs) = learned();
    let seconds = (base_seconds(download as f64, upgrades.len() as f64, installed_bytes as f64) * factor).round() as i64;

    let mut warnings = Vec::new();
    for disk in &impact {
        if disk.during < 0 {
            warnings.push(format!("{} does not have enough free space: about {} more is needed.", disk.mount, format_bytes(-disk.during as f64)));
        } else if disk.size > 0 && (disk.during as f64 / disk.size as f64) < 0.05 {
            warnings.push(format!("{} will be almost full while updating. Free some space first.", disk.mount));
        }
    }
    if unknown > 0 {
        let lead = if unknown == upgrades.len() {
            "The package manager does not report sizes".to_string()
        } else {
            format!("No sizes for {unknown} of the packages")
        };
        warnings.push(format!("{lead}, so the totals are lower than the real ones."));
    }

    let plan = json!({
        "ok": true,
        "name": name,
        "count": upgrades.len(),
        "download": download,
        "cachedBytes": cached_bytes,
        "change": change,
        "unknown": unknown,
        "disks": impact,
        "seconds": seconds,
        "learnedFrom": runs,
        "restart": packages.iter().filter(|p| p.restart).map(|p| p.name.clone()).collect::<Vec<_>>(),
        "keptBack": kept_back,
        "warnings": warnings,
        "blocked": packages.iter().filter(|p| p.risk.level == "blocked").count(),
        "risky": packages.iter().filter(|p| p.risk.level == "caution").count(),
        "packages": packages,
    });
    *PLAN_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some((key, now_ms(), plan.clone()));
    plan
}

// ---- Update risks ------------------------------------------------------------------------------

/// The first number of a version, without the epoch: "1:2.4.58-1" gives (1, Some(2)).
pub fn major(version: &str) -> (u64, Option<u64>) {
    let epoch = re!(r"^(\d+):").captures(version).and_then(|c| c[1].parse().ok()).unwrap_or(0);
    // Only "major.minor" versions say something by their first number; "293ubuntu1" is a counter.
    let rest = re!(r"^\d+:").replace(version, "");
    let value = re!(r"^(\d+)\.\d").captures(&rest).and_then(|c| c[1].parse().ok());
    (epoch, value)
}

fn database(name: &str) -> bool {
    re!(r"^(postgresql(-\d+)?|mysql-server|mysql-community-server|mariadb-server|mongodb(-org)?(-server)?|redis-server|redis)$").is_match(name)
}

/// A line of apt's simulation that installs a package that is new, not an upgrade of one already there.
fn new_install(line: &str, base: &str) -> Option<String> {
    let rest = line.strip_prefix("Inst ")?;
    let (name, after) = rest.split_once(' ')?;
    let after = after.strip_prefix('(')?;
    (!after.contains('[') && name != base).then(|| name.to_string())
}

/// What an update could break, worked out from the package manager and what runs on the server.
async fn assess_risks(pm: Pm, upgrades: &[Upgrade], packages: &mut [PlanPackage], kept_back: &[String]) {
    let held = pm.held_packages().await;
    // Only programs that keep running; one-off startup tasks (ldconfig and the like) do not count.
    let units = run(&["systemctl", "list-units", "--type=service", "--state=running", "--no-legend", "--plain", "--no-pager"], Opts::default()).await;
    let running: HashSet<String> = lines(&units.stdout).iter().filter_map(|l| l.split_whitespace().next().map(String::from)).collect();
    for (index, upgrade) in upgrades.iter().enumerate() {
        let entry = &mut packages[index];
        let mut blocked: Vec<String> = Vec::new();
        let mut caution: Vec<String> = Vec::new();
        let base = base_name(&upgrade.name);

        if held.contains(base) || held.contains(&upgrade.name) {
            blocked.push("It is held at its current version, so updates leave it alone until the hold is lifted.".into());
        }
        if kept_back.iter().any(|k| k == base) {
            let simulated = run(
                &["apt-get", "-s", "-o", "Debug::NoLocking=1", "install", "--only-upgrade", base],
                Opts::secs(60).env(APT_ENV),
            )
            .await;
            let out = lines(&simulated.stdout);
            let removes: Vec<String> = out.iter().filter_map(|l| re!(r"^Remv (\S+)").captures(l).map(|c| c[1].to_string())).collect();
            let adds: Vec<String> = out.iter().filter_map(|l| new_install(l, base)).collect();
            if !removes.is_empty() {
                let more = if removes.len() > 5 { format!(" and {} more", removes.len() - 5) } else { String::new() };
                blocked.push(format!("Installing it would remove {}{more}.", removes[..removes.len().min(5)].join(", ")));
            } else if !adds.is_empty() {
                caution.push(format!(
                    "It needs new packages ({}), so a normal update leaves it out. Update it on its own.",
                    adds[..adds.len().min(4)].join(", ")
                ));
            } else {
                caution.push("The package manager holds it back from a normal update. Update it on its own to see what changes.".into());
            }
        }

        let before = major(&upgrade.current);
        let after = major(&upgrade.next);
        let jump = before.0 != after.0 || matches!((before.1, after.1), (Some(b), Some(a)) if a > b);
        if let (true, Some(b), Some(a)) = (jump, before.1, after.1) {
            if database(base) {
                caution.push(format!("Database version {b} → {a}: stored data may need converting. Read its upgrade notes first."));
            } else {
                caution.push(format!("Major version {b} → {a}: settings or behaviour may change. Read its release notes first."));
            }
        }

        // A service the package installs that is running now restarts during the update.
        let files = pm.package_files(base).await;
        let mut services: Vec<String> = Vec::new();
        for file in files.iter().filter(|f| re!(r"/systemd/system/[^/]+\.service$").is_match(f)) {
            let service = file.rsplit('/').next().unwrap_or("").to_string();
            if running.contains(&service) && !services.contains(&service) {
                services.push(service);
            }
        }
        if !services.is_empty() {
            let names: Vec<&str> = services.iter().map(|s| s.trim_end_matches(".service")).collect();
            caution.push(format!("Restarts {} while installing: unavailable for a moment.", names.join(", ")));
        }

        if entry.restart {
            caution.push("Takes full effect only after the server restarts.".into());
        }

        entry.risk = if !blocked.is_empty() {
            blocked.extend(caution);
            Risk { level: "blocked", reasons: blocked }
        } else if !caution.is_empty() {
            Risk { level: "caution", reasons: caution }
        } else {
            Risk { level: "safe", reasons: Vec::new() }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(major("1:2.4.58-1"), (1, Some(2)));
        assert_eq!(major("293ubuntu1"), (0, None));
        assert_eq!(major("15.4-0+deb12u1"), (0, Some(15)));
        assert!(valid_package("libc6:amd64"));
        assert!(valid_package("g++"));
        assert!(!valid_package("-rf"));
        assert!(!valid_package("a b"));
        assert!(needs_restart("linux-image-6.1.0-18-amd64"));
        assert!(!needs_restart("nginx"));
        assert_eq!(new_install("Inst libfoo2 (2.0 Debian:12/stable [amd64])", "foo"), None);
        assert_eq!(new_install("Inst libfoo2 (2.0 Debian:12/stable amd64)", "foo"), Some("libfoo2".into()));
        assert_eq!(new_install("Inst foo [1.0] (2.0 stable)", "foo"), None);
    }
}
