//! Cleaning: each item measures what it would free, and removes it on request, as a task the
//! interface follows and can cancel. The always-safe items can also run once a week by themselves.

use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use serde::Serialize;
use serde_json::{Value, json};

use crate::db::{get_setting, set_setting};
use crate::guards::{CONTAINER_AGE_DAYS, Kept, Selection, sort_leftovers, stopped_containers};
use crate::jobs::{Init, Job, Outcome, Step, running_job, start_job, step};
use crate::pm::{Pm, backend};
use crate::re;
use crate::sites::{release_sets, web_roots};
use crate::sys::{Opts, has, lines, read_text, reason, run};
use crate::util::{format_bytes, now_ms};

const DAY: i64 = 86_400_000;
const TMP_AGE_DAYS: i64 = 7;
const JOURNAL_KEEP: &str = "7d";
const BIG_LOG: u64 = 100 * 1024 * 1024;

#[derive(Default, Clone)]
struct Measure {
    bytes: Option<u64>,
    note: Option<String>,
    /// Names of what would go and of what stays, for items that remove things someone may miss.
    removes: Vec<String>,
    keeps: Vec<Kept>,
}

fn bytes(value: u64) -> Measure {
    Measure { bytes: Some(value), ..Default::default() }
}

struct Task {
    id: &'static str,
    title: &'static str,
    description: &'static str,
    /// Selected by default: safe to run at any time with nothing to lose.
    recommended: bool,
    kind: &'static str,
}

const TASKS: &[Task] = &[
    Task { id: "package-cache", title: "Package download cache", description: "Installer files the package manager has already used. They are downloaded again if ever needed.", recommended: true, kind: "disk" },
    Task { id: "unused-packages", title: "Unused packages", description: "Packages that were installed as dependencies and that nothing needs any more, including old kernels where the system marks them so.", recommended: true, kind: "disk" },
    Task { id: "journal", title: "System journal", description: "Keeps the last 7 days of systemd journal entries and removes everything older.", recommended: true, kind: "disk" },
    Task { id: "rotated-logs", title: "Rotated log files", description: "Archived copies in /var/log such as syslog.1, messages-20260101 or auth.log.2.gz. Logs still being written are kept.", recommended: true, kind: "disk" },
    Task { id: "temp", title: "Old temporary files", description: "Files in /tmp and /var/tmp that have not been touched for 7 days.", recommended: true, kind: "disk" },
    Task { id: "crash", title: "Crash reports", description: "Dumps left in /var/crash after a program crashed.", recommended: true, kind: "disk" },
    Task { id: "core-dumps", title: "Core dumps", description: "Memory images systemd saved when a program crashed. Only useful to someone debugging that crash.", recommended: true, kind: "disk" },
    Task { id: "snap-old", title: "Old snap revisions", description: "Earlier versions of snap packages kept after an update. The version in use stays.", recommended: true, kind: "disk" },
    Task { id: "trash", title: "Trash", description: "Deleted files still waiting in each user\u{2019}s trash folder.", recommended: true, kind: "disk" },
    Task { id: "docker", title: "Docker leftovers", description: "Untagged images and build cache. Containers, volumes and images in use are not touched.", recommended: true, kind: "disk" },
    Task { id: "docker-containers", title: "Stopped Docker containers", description: "Containers that stopped at least 7 days ago and are not meant to run again. Those with a restart policy or belonging to a Compose project are kept. Anything written inside a removed container that is not in a volume is lost.", recommended: false, kind: "disk" },
    Task { id: "docker-images", title: "Unused Docker images", description: "Every image that no container uses, tagged or not. Downloaded ones are fetched again when needed; ones built on this server have to be built again.", recommended: false, kind: "disk" },
    Task { id: "leftover-config", title: "Settings of removed packages", description: "Configuration files left behind by packages that were uninstalled. Reinstalling one starts from its defaults. Packages whose removal could delete data or stop a service still on this server are kept.", recommended: false, kind: "disk" },
    Task { id: "big-logs", title: "Oversized log files", description: "Empties logs in /var/log that have grown past 100 MB. The programs keep writing to them, but what they logged so far is gone.", recommended: false, kind: "disk" },
    Task { id: "tool-cache", title: "Developer tool caches", description: "Downloads kept by npm, Bun, pip, Yarn, pnpm, Composer, Go, Cargo and Gradle. The next install or build fetches what it needs again.", recommended: false, kind: "disk" },
    Task { id: "user-cache", title: "User caches", description: "Everything in each user\u{2019}s ~/.cache folder. Programs rebuild what they need, but tools that keep downloads there will fetch them again.", recommended: false, kind: "disk" },
    Task { id: "old-releases", title: "Old website releases", description: "Earlier releases of sites deployed side by side (releases/\u{2026}, with a \"current\" link). The live release and the one before it, kept for going back, stay.", recommended: false, kind: "disk" },
    Task { id: "page-cache", title: "Memory page cache", description: "Asks the kernel to drop cached file data from memory. Linux frees this on its own when needed, so this is rarely useful and disk reads are slower for a while afterwards.", recommended: false, kind: "memory" },
];

const _: () = assert!(CONTAINER_AGE_DAYS == 7 && TMP_AGE_DAYS == 7, "descriptions name 7 days");

// ---- Files --------------------------------------------------------------------------------------

fn homes() -> Vec<String> {
    let mut list = vec!["/root".to_string()];
    if let Ok(entries) = std::fs::read_dir("/home") {
        for entry in entries.flatten() {
            list.push(format!("/home/{}", entry.file_name().to_string_lossy()));
        }
    }
    list
}

fn in_homes(dir: &str) -> Vec<String> {
    homes().into_iter().map(|h| format!("{h}/{dir}")).collect()
}

fn existing(paths: &[String]) -> Vec<String> {
    paths.iter().filter(|p| Path::new(p).exists()).cloned().collect()
}

async fn size_of(paths: &[String]) -> u64 {
    let present = existing(paths);
    if present.is_empty() {
        return 0;
    }
    let mut cmd = vec!["du", "-scxB1", "--"];
    cmd.extend(present.iter().map(String::as_str));
    let result = run(&cmd, Opts::secs(60)).await;
    lines(&result.stdout)
        .last()
        .and_then(|l| re!(r"^(\d+)\s+total$").captures(l).and_then(|c| c[1].parse().ok()))
        .unwrap_or(0)
}

fn children(dirs: &[String]) -> Vec<String> {
    existing(dirs)
        .iter()
        .flat_map(|dir| {
            std::fs::read_dir(dir)
                .map(|e| e.flatten().map(|e| format!("{dir}/{}", e.file_name().to_string_lossy())).collect::<Vec<_>>())
                .unwrap_or_default()
        })
        .collect()
}

/// Size of what is inside the directories, not the directories themselves.
async fn content_size(dirs: &[String]) -> u64 {
    size_of(&children(dirs)).await
}

fn empty_dirs(dirs: &[String]) {
    for path in children(dirs) {
        let p = Path::new(&path);
        let is_dir = std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
        let _ = if is_dir { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) };
    }
}

#[derive(Clone)]
struct Found {
    path: String,
    size: u64,
    links: u64,
}

/// Regular files under a directory that match, without following links or leaving the filesystem.
fn find_files(root: &str, matches: impl Fn(&str, i64) -> bool) -> Vec<Found> {
    let mut found = Vec::new();
    let Ok(device) = std::fs::symlink_metadata(root).map(|m| m.dev()) else { return found };
    let mut stack = vec![root.to_string()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = format!("{}/{}", dir.trim_end_matches('/'), entry.file_name().to_string_lossy());
            let Ok(stat) = std::fs::symlink_metadata(&path) else { continue };
            if stat.dev() != device {
                continue;
            }
            if stat.is_dir() {
                stack.push(path);
            } else if stat.is_file() {
                let touched = (stat.mtime() * 1000).max(stat.atime() * 1000);
                if matches(&path, touched) {
                    found.push(Found { path, size: stat.blocks() * 512, links: stat.nlink() });
                }
            }
        }
    }
    found
}

fn remove_files(files: &[Found]) {
    for file in files {
        // Already removed or in use: the next run picks it up.
        let _ = std::fs::remove_file(&file.path);
    }
}

fn sum(files: &[Found]) -> u64 {
    files.iter().map(|f| f.size).sum()
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(work).await.expect("blocking work panicked")
}

fn old_temp() -> Vec<Found> {
    let limit = now_ms() - TMP_AGE_DAYS * DAY;
    ["/tmp", "/var/tmp"].iter().flat_map(|d| find_files(d, |_, touched| touched < limit)).collect()
}

/// Rotated copies: syslog.1, auth.log.2.gz, and the dated ones of Red Hat and SUSE (messages-20261101).
fn rotated(path: &str) -> bool {
    re!(r"(\.(gz|xz|bz2|zst|old|\d+)|-\d{8}(\.\w+)?)$").is_match(path)
}

fn rotated_logs() -> Vec<Found> {
    find_files("/var/log", |p, _| !p.starts_with("/var/log/journal/") && rotated(p))
}

fn big_logs() -> Vec<Found> {
    find_files("/var/log", |p, _| !p.starts_with("/var/log/journal/") && !rotated(p)).into_iter().filter(|f| f.size >= BIG_LOG).collect()
}

/// Download caches of language tools. Each one is refilled on the next install.
const TOOL_CACHES: [&str; 11] = [
    ".npm/_cacache",
    ".bun/install/cache",
    ".cache/pip",
    ".cache/yarn",
    ".cache/pnpm",
    ".cache/composer",
    ".composer/cache",
    ".cache/go-build",
    ".cargo/registry/cache",
    ".gradle/caches",
    ".cache/pypoetry/cache",
];

fn tool_caches() -> Vec<String> {
    homes().iter().flat_map(|h| TOOL_CACHES.iter().map(move |d| format!("{h}/{d}"))).collect()
}

/// Space that emptying the folders really frees. A file also linked from elsewhere (Bun links its cache
/// into each project's node_modules) keeps its space until every link is gone, so it is not counted.
fn freeable_size(dirs: &[String]) -> u64 {
    existing(dirs).iter().flat_map(|d| find_files(d, |_, _| true)).filter(|f| f.links == 1).map(|f| f.size).sum()
}

fn parse_size(text: &str) -> f64 {
    let Some(c) = re!(r"^([\d.]+)\s*([kKMGT]?)i?B?").captures(text.trim()) else { return 0.0 };
    let power = match &c[2] {
        "k" | "K" => 1,
        "M" => 2,
        "G" => 3,
        "T" => 4,
        _ => 0,
    };
    c[1].parse::<f64>().unwrap_or(f64::NAN) * 1024f64.powi(power)
}

fn to_bytes(value: f64) -> u64 {
    if value.is_finite() && value > 0.0 { value.round() as u64 } else { 0 }
}

async fn journal_size() -> u64 {
    let result = run(&["journalctl", "--disk-usage"], Opts::default()).await;
    re!(r"take up ([\d.]+\s*[KMGT]?)").captures(&result.stdout).map_or(0, |c| to_bytes(parse_size(&c[1])))
}

async fn docker_reclaimable() -> u64 {
    let (images, system) = tokio::join!(
        run(&["docker", "images", "--filter", "dangling=true", "--format", "{{.Size}}"], Opts::default()),
        run(&["docker", "system", "df", "--format", "{{.Type}}\t{{.Reclaimable}}"], Opts::default()),
    );
    let mut total: f64 = lines(&images.stdout).iter().map(|s| parse_size(s)).sum();
    if let Some(cache) = lines(&system.stdout).iter().find(|l| l.starts_with("Build Cache")) {
        total += parse_size(cache.split('\t').nth(1).unwrap_or(""));
    }
    to_bytes(total)
}

struct Snap {
    name: String,
    revision: String,
    file: String,
}

async fn old_snaps() -> Vec<Snap> {
    let result = run(&["snap", "list", "--all"], Opts::secs(30)).await;
    lines(&result.stdout)
        .iter()
        .map(|l| re!(r"\s+").split(l).collect::<Vec<_>>())
        .filter(|p| p.len() >= 6 && p.last().unwrap().split(',').any(|n| n == "disabled"))
        .map(|p| Snap { name: p[0].into(), revision: p[2].into(), file: format!("/var/lib/snapd/snaps/{}_{}.snap", p[0], p[2]) })
        .collect()
}

/// Images no container uses, measured from the images and containers themselves. `docker system df`
/// cannot be trusted here: with the containerd image store it calls every image reclaimable, even
/// those running containers use, so the size shown never went down after cleaning.
async fn unused_images() -> u64 {
    let listed = run(&["docker", "image", "ls", "-aq", "--no-trunc"], Opts::default()).await;
    let ids = crate::guards::unique(lines(&listed.stdout));
    if ids.is_empty() {
        return 0;
    }
    let containers = lines(&run(&["docker", "ps", "-aq"], Opts::default()).await.stdout);
    let used: Vec<String> = if containers.is_empty() {
        Vec::new()
    } else {
        let mut cmd = vec!["docker", "inspect", "--format", "{{.Image}}"];
        cmd.extend(containers.iter().map(String::as_str));
        lines(&run(&cmd, Opts::default()).await.stdout)
    };
    let unused: Vec<&str> = ids.iter().filter(|id| !used.contains(id)).map(String::as_str).collect();
    if unused.is_empty() {
        return 0;
    }
    let mut cmd = vec!["docker", "image", "inspect", "--format", "{{.Size}}"];
    cmd.extend(unused);
    lines(&run(&cmd, Opts::secs(60)).await.stdout).iter().map(|s| s.trim().parse::<u64>().unwrap_or(0)).sum()
}

/// Memory the kernel can really give back: cached file data no program has mapped, plus reclaimable kernel caches.
pub fn droppable_cache() -> u64 {
    let mut info: HashMap<String, i64> = HashMap::new();
    for line in lines(&read_text("/proc/meminfo")) {
        if let Some(c) = re!(r"^([\w()]+):\s+(\d+)").captures(&line) {
            info.insert(c[1].to_string(), c[2].parse::<i64>().unwrap_or(0) * 1024);
        }
    }
    let get = |k: &str| info.get(k).copied().unwrap_or(0);
    let file = get("Active(file)") + get("Inactive(file)");
    let pinned = get("Mapped") + get("Dirty") + get("Writeback");
    ((file - pinned).max(0) + get("SReclaimable")) as u64
}

fn count(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

/// A count for the size column, with the names behind it.
fn selection(selection: Selection, word: &str) -> Measure {
    let note = if selection.keeps.is_empty() {
        count(selection.removes.len(), word)
    } else {
        format!("{}, {} kept", count(selection.removes.len(), word), selection.keeps.len())
    };
    Measure { bytes: None, note: Some(note), removes: selection.removes, keeps: selection.keeps }
}

async fn run_owned(cmd: &[String], opts: Opts) -> crate::sys::Output {
    let args: Vec<&str> = cmd.iter().map(String::as_str).collect();
    run(&args, opts).await
}

fn pm_failed(result: &crate::sys::Output, what: &str) -> Result<(), String> {
    if result.ok { Ok(()) } else { Err(reason(result, &format!("{what} failed."))) }
}

/// Downloaded package files, wherever this system's package manager keeps them.
fn cached_packages(pm: Option<Pm>) -> Vec<Found> {
    let Some(pm) = pm else { return Vec::new() };
    let cache = pm.cache();
    cache.roots.iter().flat_map(|root| find_files(root, |p, _| cache.pattern.is_match(p))).collect()
}

/// Releases older than the live one and the one before it, on sites deployed as side-by-side releases.
async fn old_releases() -> Vec<(String, String)> {
    release_sets(&web_roots().await)
        .into_iter()
        .flat_map(|set| set.others.into_iter().skip(1).map(move |dir| (set.site.clone(), dir)))
        .collect()
}

fn available(id: &str) -> bool {
    let pm = backend();
    match id {
        "package-cache" => pm.is_some(),
        "unused-packages" => pm.is_some_and(Pm::has_autoremove),
        "journal" => has("journalctl"),
        "crash" => Path::new("/var/crash").exists(),
        "core-dumps" => Path::new("/var/lib/systemd/coredump").exists(),
        "snap-old" => has("snap"),
        "docker" | "docker-containers" | "docker-images" => has("docker"),
        "leftover-config" => pm.is_some_and(Pm::has_leftovers),
        _ => true,
    }
}

async fn measure(id: &'static str) -> Measure {
    let pm = backend();
    match id {
        "package-cache" => bytes(blocking(move || sum(&cached_packages(pm))).await),
        "unused-packages" => selection(Selection { removes: pm.unwrap().autoremove_list().await, ..Default::default() }, "package"),
        "journal" => Measure { note: Some("current size".into()), ..bytes(journal_size().await) },
        "rotated-logs" => bytes(blocking(|| sum(&rotated_logs())).await),
        "temp" => bytes(blocking(|| sum(&old_temp())).await),
        "crash" => bytes(content_size(&["/var/crash".into()]).await),
        "core-dumps" => bytes(content_size(&["/var/lib/systemd/coredump".into()]).await),
        "snap-old" => {
            let files: Vec<String> = old_snaps().await.into_iter().map(|s| s.file).collect();
            bytes(size_of(&files).await)
        }
        "trash" => bytes(content_size(&in_homes(".local/share/Trash")).await),
        "docker" => bytes(docker_reclaimable().await),
        "docker-containers" => selection(stopped_containers().await, "container"),
        "docker-images" => bytes(unused_images().await),
        "leftover-config" => {
            let names = pm.unwrap().leftovers_list().await;
            selection(blocking(move || sort_leftovers(&names, "/var/lib/dpkg/info")).await, "package")
        }
        "big-logs" => bytes(blocking(|| sum(&big_logs())).await),
        "tool-cache" => bytes(blocking(|| freeable_size(&tool_caches())).await),
        "user-cache" => bytes(content_size(&in_homes(".cache")).await),
        "old-releases" => {
            let old = old_releases().await;
            let dirs: Vec<String> = old.iter().map(|(_, d)| d.clone()).collect();
            let note = if old.is_empty() {
                None
            } else {
                let sites = crate::guards::unique(old.iter().map(|(s, _)| s.clone()));
                Some(format!("{} on {}", old.len(), sites.join(", ")))
            };
            Measure { note, ..bytes(size_of(&dirs).await) }
        }
        "page-cache" => Measure { note: Some("memory".into()), ..bytes(droppable_cache()) },
        _ => Measure::default(),
    }
}

async fn clean(id: &'static str) -> Result<(), String> {
    let pm = backend();
    let env = pm.map_or(&[][..], Pm::env);
    match id {
        "package-cache" => {
            if let Some(command) = pm.and_then(|p| p.cache().clean) {
                let result = run_owned(&command, Opts::secs(300).env(env)).await;
                pm_failed(&result, &command[0])?;
            }
            // Whatever the command left (or everything, where there is none) is removed directly.
            blocking(move || remove_files(&cached_packages(pm))).await;
            Ok(())
        }
        "unused-packages" => {
            let pm = pm.unwrap();
            let names = pm.autoremove_list().await;
            if names.is_empty() {
                return Ok(());
            }
            let command = pm.autoremove_command(&names);
            pm_failed(&run_owned(&command, Opts::secs(600).env(env)).await, &command[0])
        }
        "journal" => {
            let result = run(&["journalctl", "--rotate", &format!("--vacuum-time={JOURNAL_KEEP}")], Opts::secs(120)).await;
            if result.ok { Ok(()) } else { Err(reason(&result, "journalctl failed.")) }
        }
        "rotated-logs" => {
            blocking(|| remove_files(&rotated_logs())).await;
            Ok(())
        }
        "temp" => {
            blocking(|| remove_files(&old_temp())).await;
            Ok(())
        }
        "crash" => {
            blocking(|| empty_dirs(&["/var/crash".into()])).await;
            Ok(())
        }
        "core-dumps" => {
            blocking(|| empty_dirs(&["/var/lib/systemd/coredump".into()])).await;
            Ok(())
        }
        "snap-old" => {
            for snap in old_snaps().await {
                let result = run(&["snap", "remove", &snap.name, &format!("--revision={}", snap.revision)], Opts::secs(300)).await;
                if !result.ok {
                    return Err(reason(&result, "snap remove failed."));
                }
            }
            Ok(())
        }
        "trash" => {
            blocking(|| empty_dirs(&in_homes(".local/share/Trash"))).await;
            Ok(())
        }
        "docker" => {
            let images = run(&["docker", "image", "prune", "-f"], Opts::secs(300)).await;
            let builder = run(&["docker", "builder", "prune", "-f"], Opts::secs(300)).await;
            match [images, builder].into_iter().find(|r| !r.ok) {
                Some(failed) => Err(reason(&failed, "docker prune failed.")),
                None => Ok(()),
            }
        }
        "docker-containers" => {
            // Looked at again now, and removed by id: `docker container prune` would take every stopped one.
            let ids = stopped_containers().await.ids;
            if ids.is_empty() {
                return Ok(());
            }
            // Without --force, Docker refuses any that has started in the meantime.
            let mut cmd = vec!["docker", "rm"];
            cmd.extend(ids.iter().map(String::as_str));
            let result = run(&cmd, Opts::secs(300)).await;
            if result.ok { Ok(()) } else { Err(reason(&result, "docker prune failed.")) }
        }
        "docker-images" => {
            let result = run(&["docker", "image", "prune", "-a", "-f"], Opts::secs(600)).await;
            if !result.ok {
                return Err(reason(&result, "docker prune failed."));
            }
            match unused_images().await {
                0 => Ok(()),
                left => Err(format!("{} of images could not be removed.", format_bytes(left as f64))),
            }
        }
        "leftover-config" => {
            let pm = pm.unwrap();
            let names = pm.leftovers_list().await;
            let names = blocking(move || sort_leftovers(&names, "/var/lib/dpkg/info").removes).await;
            if names.is_empty() {
                return Ok(());
            }
            let command = pm.leftovers_command(&names);
            pm_failed(&run_owned(&command, Opts::secs(300).env(env)).await, &command[0])
        }
        "big-logs" => {
            blocking(|| {
                for file in big_logs() {
                    // Removed or rotated in the meantime.
                    let _ = std::fs::OpenOptions::new().write(true).open(&file.path).and_then(|f| f.set_len(0));
                }
            })
            .await;
            Ok(())
        }
        // A build running at the same time may start filling a cache again at once; that is expected.
        "tool-cache" => {
            blocking(|| empty_dirs(&tool_caches())).await;
            Ok(())
        }
        "user-cache" => {
            blocking(|| empty_dirs(&in_homes(".cache"))).await;
            Ok(())
        }
        "old-releases" => {
            for (_, dir) in old_releases().await {
                let result = run(&["rm", "-rf", "--one-file-system", "--", &dir], Opts::secs(600)).await;
                if !result.ok {
                    return Err(reason(&result, &format!("{dir} could not be deleted.")));
                }
            }
            Ok(())
        }
        "page-cache" => {
            run(&["sync"], Opts::secs(60)).await;
            std::fs::write("/proc/sys/vm/drop_caches", "3").map_err(|e| e.to_string())
        }
        _ => Err("Cleanup failed.".into()),
    }
}

fn active() -> Vec<&'static Task> {
    TASKS.iter().filter(|t| available(t.id)).collect()
}

#[derive(Serialize)]
pub struct CleanupItem {
    id: &'static str,
    title: &'static str,
    description: &'static str,
    recommended: bool,
    kind: &'static str,
    bytes: Option<u64>,
    note: Option<String>,
    removes: Vec<String>,
    keeps: Vec<Kept>,
}

pub async fn list_cleanup() -> Vec<CleanupItem> {
    let tasks = active();
    let measured = futures_join(tasks.iter().map(|t| measure(t.id))).await;
    tasks
        .into_iter()
        .zip(measured)
        .map(|(t, m)| CleanupItem {
            id: t.id,
            title: t.title,
            description: t.description,
            recommended: t.recommended,
            kind: t.kind,
            bytes: m.bytes,
            note: m.note,
            removes: m.removes,
            keeps: m.keeps,
        })
        .collect()
}

/// Runs futures at the same time and collects their results in order.
async fn futures_join<T: Send + 'static>(items: impl Iterator<Item = impl Future<Output = T> + Send + 'static>) -> Vec<T> {
    let handles: Vec<_> = items.map(tokio::spawn).collect();
    let mut out = Vec::with_capacity(handles.len());
    for handle in handles {
        out.push(handle.await.expect("measure panicked"));
    }
    out
}

pub enum Started {
    Ok(Job),
    Busy(Job),
    Nothing,
}

/// Cleans the chosen items one after the other, as a task the interface follows and can cancel.
pub fn start_cleanup(ids: &[String], automatic: bool) -> Started {
    if let Some(running) = running_job("cleanup") {
        return Started::Busy(running);
    }
    let chosen: Vec<&'static Task> = active().into_iter().filter(|t| ids.iter().any(|i| i == t.id)).collect();
    if chosen.is_empty() {
        return Started::Nothing;
    }
    let title = if automatic {
        "Weekly cleanup".to_string()
    } else if chosen.len() == 1 {
        format!("Cleaning {}", chosen[0].title.to_lowercase())
    } else {
        format!("Cleaning {} items", chosen.len())
    };
    let mut init = Init::new("cleanup", title);
    init.link = Some("/cleanup");
    init.unit = Some("items");
    init.total = chosen.len() as u64;
    init.steps = chosen.iter().map(|t| Step::new(t.title)).collect();
    let job = start_job(init, move |handle| async move {
        let mut results = Vec::new();
        let mut total_freed = 0u64;
        for (index, task) in chosen.iter().enumerate() {
            let mut before = Measure::default();
            let outcome = step(&handle, index, async {
                before = measure(task.id).await;
                handle.check()?;
                clean(task.id).await
            })
            .await;
            if handle.cancelled() {
                return Err(crate::jobs::CANCELLED.into());
            }
            let after = measure(task.id).await;
            let diff = match (before.bytes, after.bytes) {
                (Some(b), Some(a)) => b.saturating_sub(a),
                _ => 0,
            };
            let freed = if task.kind == "disk" { diff } else { 0 };
            let released = if task.kind == "memory" { diff } else { 0 };
            {
                let mut job = handle.job();
                if outcome.is_ok() {
                    job.steps[index].detail = Some(if task.kind == "disk" {
                        format!("{} freed", format_bytes(freed as f64))
                    } else {
                        format!("{} of memory released", format_bytes(released as f64))
                    });
                }
                job.done = index as u64 + 1;
                if let Err(message) = &outcome {
                    job.errors.push(format!("{}: {message}", task.title));
                }
            }
            total_freed += freed;
            results.push(json!({
                "id": task.id, "title": task.title, "ok": outcome.is_ok(),
                "message": outcome.err(), "freed": freed, "released": released,
            }));
        }
        Ok(Outcome {
            message: Some(format!("Cleanup finished, {} freed.", format_bytes(total_freed as f64))),
            result: json!({ "results": results, "freed": total_freed }),
        })
    });
    Started::Ok(job)
}

const WEEK: i64 = 7 * DAY;

fn number_setting(key: &str) -> Option<i64> {
    get_setting(key).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| *v != 0.0 && v.is_finite()).map(|v| v as i64)
}

pub fn cleanup_schedule() -> Value {
    let enabled = get_setting("auto_clean").as_deref() == Some("1");
    let last = number_setting("auto_clean_at");
    let next = if enabled { last.map(|l| l + WEEK) } else { None };
    json!({ "enabled": enabled, "lastRun": number_setting("auto_clean_ran"), "nextRun": next })
}

pub fn set_cleanup_schedule(enabled: bool) {
    set_setting("auto_clean", if enabled { "1" } else { "0" });
    // The first automatic run comes a week after switching it on.
    if enabled {
        set_setting("auto_clean_at", &now_ms().to_string());
    }
}

fn scheduled() {
    let schedule = cleanup_schedule();
    let Some(next) = schedule["nextRun"].as_i64() else { return };
    if schedule["enabled"] != true || now_ms() < next {
        return;
    }
    set_setting("auto_clean_at", &now_ms().to_string());
    set_setting("auto_clean_ran", &now_ms().to_string());
    let ids: Vec<String> = TASKS.iter().filter(|t| t.recommended).map(|t| t.id.to_string()).collect();
    start_cleanup(&ids, true);
}

/// Once a week, cleans the items that are always safe to remove.
pub fn start_scheduled_cleanup() {
    tokio::spawn(async {
        let mut every = tokio::time::interval(std::time::Duration::from_secs(3600));
        every.tick().await;
        loop {
            every.tick().await;
            scheduled();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert!(rotated("/var/log/syslog.1"));
        assert!(rotated("/var/log/messages-20261101"));
        assert!(rotated("/var/log/auth.log.2.gz"));
        assert!(!rotated("/var/log/syslog"));
        assert_eq!(parse_size("1.5GB"), 1.5 * 1024f64.powi(3));
        assert_eq!(parse_size("12kB"), 12.0 * 1024.0);
        assert_eq!(parse_size("0B"), 0.0);
        assert_eq!(count(1, "package"), "1 package");
        assert_eq!(TASKS.len(), 18);
    }
}
