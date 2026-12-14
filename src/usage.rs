//! Where a file is used: by a website, a project, a program that has it open, or nowhere Balai can see.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use serde::Serialize;
use sha1::{Digest, Sha1};

use crate::jobs::{Handle, step};
use crate::re;
use crate::sites::{ReleaseSet, WebRoot, address_of, release_sets, root_serving, web_roots, within};
use crate::sys::{Opts, run};
use crate::util::{days_from_civil, encode_uri, safe_decode};

#[derive(Serialize, Clone, Debug)]
pub struct Reference {
    pub file: String,
    pub line: usize,
}

#[derive(Serialize, Clone, Debug)]
pub struct Site {
    pub name: String,
    pub url: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Release {
    pub site: String,
    pub current: String,
    pub previous: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct Project {
    pub root: String,
    pub git: Option<&'static str>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Requests {
    pub count: u64,
    pub last: Option<i64>,
    pub since: Option<i64>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FileUse {
    pub path: String,
    /// used, maybe or unused.
    #[serde(rename = "use")]
    pub use_: &'static str,
    /// A few words for the list.
    pub label: String,
    /// Why Balai thinks so, one sentence each.
    pub reasons: Vec<String>,
    pub site: Option<Site>,
    pub release: Option<Release>,
    pub project: Option<Project>,
    pub references: Vec<Reference>,
    pub reference_count: usize,
    pub requests: Option<Requests>,
    pub open_by: Vec<String>,
    pub copy_of: Option<String>,
}

/// Text files that can name other files: pages, styles, scripts, templates and settings.
const TEXT: &[&str] = &[
    "html", "htm", "xhtml", "css", "scss", "sass", "less", "js", "mjs", "cjs", "jsx", "ts", "tsx", "mts", "vue", "svelte",
    "astro", "php", "phtml", "twig", "blade", "md", "mdx", "json", "yml", "yaml", "xml", "svg", "txt", "py", "rb", "erb",
    "go", "rs", "java", "kt", "cs", "liquid", "hbs", "ejs", "pug", "njk", "webmanifest", "toml", "ini", "conf", "map",
];

/// Folders of installed dependencies, caches and version control, never read for links.
const SKIP_DIRS: &[&str] = &[
    ".git", ".svn", ".hg", "node_modules", "bower_components", "vendor", ".cache", "__pycache__", ".venv", "venv", ".tox",
    ".turbo", ".parcel-cache", "coverage", ".pnpm-store", ".yarn", ".next", ".nuxt", ".svelte-kit", ".output", ".angular",
    ".gradle", "target",
];

const PROJECT_MARKERS: [&str; 8] =
    [".git", "package.json", "composer.json", "pyproject.toml", "requirements.txt", "go.mod", "Cargo.toml", "Gemfile"];

const MAX_TEXT: u64 = 2 * 1024 * 1024;
const READ_BUDGET: u64 = 400 * 1024 * 1024;
const FILES_PER_SCOPE: usize = 60_000;

pub const USAGE_STEPS: [&str; 6] = [
    "Reading web server settings",
    "Checking open files",
    "Finding projects",
    "Looking for links",
    "Reading access logs",
    "Comparing copies",
];

fn extension(name: &str) -> String {
    match name.rfind('.') {
        Some(dot) if dot > 0 => name[dot + 1..].to_lowercase(),
        _ => String::new(),
    }
}

fn is_text(name: &str) -> bool {
    let ext = extension(name);
    !ext.is_empty() && TEXT.contains(&ext.as_str())
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn dirname(path: &str) -> String {
    match path.rfind('/') {
        Some(0) => "/".into(),
        Some(i) => path[..i].into(),
        None => ".".into(),
    }
}

/// Characters that end a file name inside code or markup.
fn separator(byte: u8) -> bool {
    b" \t\n\r\"'`()<>[]{},;=\\|*?#&/:".contains(&byte)
}

/// Programs that have each file open right now.
fn open_files(targets: &HashSet<String>, handle: &Handle) -> Result<HashMap<String, Vec<String>>, String> {
    let mut found: HashMap<String, Vec<String>> = HashMap::new();
    let Ok(entries) = std::fs::read_dir("/proc") else { return Ok(found) };
    for entry in entries.flatten() {
        let pid = entry.file_name().to_string_lossy().into_owned();
        if pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        handle.check()?;
        let Ok(fds) = std::fs::read_dir(format!("/proc/{pid}/fd")) else { continue };
        for fd in fds.flatten() {
            let Ok(target) = std::fs::read_link(fd.path()) else { continue };
            let target = target.to_string_lossy().into_owned();
            if !targets.contains(&target) {
                continue;
            }
            let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).map(|c| c.trim().to_string()).unwrap_or_default();
            let name = if comm.is_empty() { pid.clone() } else { comm };
            let list = found.entry(target).or_default();
            if !list.contains(&name) {
                list.push(name);
            }
        }
    }
    Ok(found)
}

/// The nearest folder above a file that looks like the top of a project.
fn project_of(file: &str, cache: &mut HashMap<String, Option<String>>) -> Option<String> {
    let mut visited = Vec::new();
    let mut dir = dirname(file);
    let mut found: Option<String> = None;
    while dir != "/" && !dir.is_empty() && dir != "." {
        if let Some(cached) = cache.get(&dir) {
            found = cached.clone();
            break;
        }
        visited.push(dir.clone());
        // A git folder wins over markers further down, such as a package.json in a sub-package.
        if Path::new(&dir).join(".git").exists() {
            found = Some(dir.clone());
            break;
        }
        dir = dirname(&dir);
    }
    if found.is_none() {
        // No git repository: the nearest folder with a project file.
        found = visited.iter().find(|c| PROJECT_MARKERS.iter().any(|m| Path::new(c).join(m).exists())).cloned();
    }
    for item in visited {
        cache.insert(item, found.clone());
    }
    found
}

async fn git_states(root: &str, files: &[String]) -> HashMap<String, &'static str> {
    let mut states = HashMap::new();
    if !Path::new(root).join(".git").exists() {
        return states;
    }
    let relative: Vec<String> = files.iter().map(|f| f[root.len() + 1..].to_string()).collect();
    let mut cmd = vec!["git", "-c", "safe.directory=*", "-C", root, "ls-files", "-z", "--"];
    cmd.extend(relative.iter().take(2000).map(String::as_str));
    let tracked = run(&cmd, Opts::secs(60)).await;
    if !tracked.ok {
        return states;
    }
    let tracked: HashSet<&str> = tracked.stdout.split('\0').filter(|s| !s.is_empty()).collect();
    let rest: Vec<&str> = relative.iter().map(String::as_str).filter(|f| !tracked.contains(f)).collect();
    let ignored_text = if rest.is_empty() {
        String::new()
    } else {
        let opts = Opts { input: Some(format!("{}\0", rest.join("\0"))), ..Opts::secs(60) };
        run(&["git", "-c", "safe.directory=*", "-C", root, "check-ignore", "-z", "--stdin"], opts).await.stdout
    };
    let ignored: HashSet<&str> = ignored_text.split('\0').filter(|s| !s.is_empty()).collect();
    for (file, name) in files.iter().zip(&relative) {
        let state = if tracked.contains(name.as_str()) {
            "tracked"
        } else if ignored.contains(name.as_str()) {
            "ignored"
        } else {
            "untracked"
        };
        states.insert(file.clone(), state);
    }
    states
}

#[derive(Default)]
struct ScopeScan {
    references: HashMap<String, Vec<Reference>>,
    /// Every file under the scope whose name is one being checked, for spotting copies.
    named: HashMap<String, Vec<String>>,
    complete: bool,
}

/// File names in a text that end with one of the extensions. Each ".ext" is found first and the name
/// is read backwards from it, which stays fast on minified files with very long lines.
fn names_in(text: &str, extensions: &[String]) -> Vec<(String, usize)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    if extensions.is_empty() {
        return out;
    }
    let mut position = 0;
    while let Some(offset) = bytes[position..].iter().position(|&b| b == b'.') {
        let dot = position + offset;
        let after = &bytes[dot + 1..];
        let matched = extensions.iter().find(|ext| {
            let e = ext.as_bytes();
            after.len() >= e.len()
                && after[..e.len()].eq_ignore_ascii_case(e)
                && !after.get(e.len()).is_some_and(|b| b.is_ascii_alphanumeric())
        });
        let Some(ext) = matched else {
            position = dot + 1;
            continue;
        };
        let end = dot + 1 + ext.len();
        let mut start = dot;
        while start > 0 && end - start < 256 && !separator(bytes[start - 1]) {
            start -= 1;
        }
        while !text.is_char_boundary(start) {
            start += 1;
        }
        position = end;
        if start == dot || !text.is_char_boundary(end) {
            continue;
        }
        out.push((safe_decode(&text[start..end]), start));
    }
    out
}

/// Reads the text files under a folder and notes every place that names one of the files being checked.
/// Matching is by file name: "logo.png" in a page counts for every logo.png in that folder.
fn scan_scope(dir: &str, names: &[String], handle: &Handle, budget: &mut u64, skip_dependencies: bool) -> Result<ScopeScan, String> {
    let wanted: HashSet<&str> = names.iter().map(String::as_str).collect();
    let mut scan = ScopeScan { complete: true, ..Default::default() };
    // Names with spaces or other separators cannot be found as tokens, so they are looked up directly.
    let awkward: Vec<&String> = names.iter().filter(|n| n.bytes().any(separator)).collect();
    let mut extensions: Vec<String> = Vec::new();
    for name in names {
        let ext = extension(name);
        if !ext.is_empty() && !extensions.contains(&ext) {
            extensions.push(ext);
        }
    }
    let mut seen = 0usize;
    let mut stack = vec![dir.to_string()];
    while let Some(current) = stack.pop() {
        handle.check()?;
        let Ok(entries) = std::fs::read_dir(&current) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let full = format!("{}/{name}", current.trim_end_matches('/'));
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                if name == ".git" || (skip_dependencies && SKIP_DIRS.contains(&name.as_str())) {
                    continue;
                }
                stack.push(full);
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            seen += 1;
            if seen > FILES_PER_SCOPE {
                scan.complete = false;
                stack.clear();
                break;
            }
            if wanted.contains(name.as_str()) {
                scan.named.entry(name.clone()).or_default().push(full.clone());
            }
            if !is_text(&name) {
                continue;
            }
            handle.check()?;
            let Ok(size) = std::fs::metadata(&full).map(|m| m.len()) else { continue };
            if size > MAX_TEXT || size > *budget {
                if size > *budget {
                    scan.complete = false;
                }
                continue;
            }
            *budget -= size;
            let Ok(raw) = std::fs::read(&full) else { continue };
            let text = String::from_utf8_lossy(&raw);
            let mut note = |found: &str, index: usize| {
                let list = scan.references.entry(found.to_string()).or_default();
                if list.len() >= 50 && list.iter().any(|r| r.file == full) {
                    return;
                }
                let line = 1 + text.as_bytes()[..index].iter().filter(|&&b| b == b'\n').count();
                list.push(Reference { file: full.clone(), line });
            };
            for (found, index) in names_in(&text, &extensions) {
                if wanted.contains(found.as_str()) && found != name {
                    note(&found, index);
                }
            }
            for awkward_name in &awkward {
                if **awkward_name == name {
                    continue;
                }
                let mut forms: Vec<String> = Vec::new();
                for form in [(*awkward_name).clone(), encode_uri(awkward_name), awkward_name.replace(' ', "+")] {
                    if !forms.contains(&form) {
                        forms.push(form);
                    }
                }
                if let Some(index) = forms.iter().find_map(|f| text.find(f.as_str())) {
                    note(awkward_name, index);
                }
            }
        }
    }
    Ok(scan)
}

#[derive(Default)]
struct LogHits {
    hits: HashMap<String, (u64, i64)>,
    since: Option<i64>,
    lines: u64,
}

fn log_time(c: &regex::Captures) -> i64 {
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
        .iter()
        .position(|m| *m == &c[2])
        .unwrap_or(0) as i64;
    let n = |i: usize| c[i].parse::<i64>().unwrap_or(0);
    let zone = &c[7];
    let offset = (zone[1..3].parse::<i64>().unwrap_or(0) * 60 + zone[3..].parse::<i64>().unwrap_or(0)) * if zone.starts_with('-') { -1 } else { 1 };
    // Date.UTC rolls an out-of-range day over into the next month, as days_from_civil does.
    let days = days_from_civil(n(3), month + 1, 1) + n(1) - 1;
    ((days * 24 + n(4)) * 60 + n(5)) * 60_000 + n(6) * 1000 - offset * 60_000
}

/// Counts successful requests for each address in a site's access logs, the current file and a few rotated ones.
fn read_logs(logs: &[String], wanted: &HashSet<String>, handle: &Handle) -> Result<LogHits, String> {
    let mut result = LogHits::default();
    let files: Vec<String> = logs
        .iter()
        .flat_map(|l| [l.clone(), format!("{l}.1"), format!("{l}.2.gz"), format!("{l}.3.gz"), format!("{l}.4.gz")])
        .filter(|f| Path::new(f).exists())
        .collect();
    for file in files {
        handle.check()?;
        let Ok(size) = std::fs::metadata(&file).map(|m| m.len()) else { continue };
        if size == 0 || size > 200 * 1024 * 1024 {
            continue;
        }
        let Ok(raw) = std::fs::read(&file) else { continue };
        let raw = if file.ends_with(".gz") {
            let mut out = Vec::new();
            if flate2::read::GzDecoder::new(&raw[..]).read_to_end(&mut out).is_err() {
                continue;
            }
            out
        } else {
            raw
        };
        let text = String::from_utf8_lossy(&raw);
        for (index, line) in text.split('\n').enumerate() {
            if index % 4096 == 0 {
                handle.check()?;
            }
            let Some(c) = re!(r#"\[(\d{2})/(\w{3})/(\d{4}):(\d{2}):(\d{2}):(\d{2}) ([+-]\d{4})\] "(?:GET|HEAD) ([^ ?"]+)[^"]*" (\d{3})"#).captures(line)
            else {
                continue;
            };
            result.lines += 1;
            let at = log_time(&c);
            if result.since.is_none_or(|s| at < s) {
                result.since = Some(at);
            }
            if c[9].parse::<u16>().unwrap_or(0) >= 400 {
                continue;
            }
            let path = safe_decode(&c[8]);
            if !wanted.contains(&path) {
                continue;
            }
            let entry = result.hits.entry(path).or_insert((0, 0));
            entry.0 += 1;
            entry.1 = entry.1.max(at);
        }
    }
    Ok(result)
}

fn hash_of(file: &str) -> Option<String> {
    if std::fs::metadata(file).ok()?.len() > 512 * 1024 * 1024 {
        return None;
    }
    let mut reader = std::fs::File::open(file).ok()?;
    let mut hasher = Sha1::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = reader.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(crate::util::hex(&hasher.finalize()))
}

/// True when a site builds its pages from code, where links can live in a database.
fn dynamic_site(root: &WebRoot) -> bool {
    std::fs::read_dir(&root.dir).is_ok_and(|entries| entries.flatten().any(|e| e.file_name().to_string_lossy().ends_with(".php")))
        || re!(r"/uploads?(/|$)").is_match(&root.dir)
}

fn release_of(sets: &[ReleaseSet], file: &str) -> Option<Release> {
    for set in sets {
        if let Some(other) = set.others.iter().find(|d| within(file, d)) {
            return Some(Release { site: set.site.clone(), current: set.current.clone(), previous: *other == set.others[0] });
        }
    }
    None
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(work).await.map_err(|_| "Something went wrong.".to_string())?
}

fn plural_files(n: usize, of: &str) -> String {
    if n == 1 { format!("One file of {of} refers to it.") } else { format!("{n} files of {of} refer to it.") }
}

struct Scope {
    dir: String,
    names: Vec<String>,
    site: bool,
}

/// Works out, for each file, whether a website, a project or a program uses it.
pub async fn check_usage(paths: Vec<String>, handle: Handle) -> Result<Vec<FileUse>, String> {
    let files = crate::guards::unique(paths);

    let (roots, releases) = step(&handle, 0, async {
        let roots = web_roots().await;
        let releases = release_sets(&roots);
        Ok((roots, releases))
    })
    .await?;

    let open = step(&handle, 1, {
        let targets: HashSet<String> = files.iter().cloned().collect();
        let h = handle.clone();
        blocking(move || open_files(&targets, &h))
    })
    .await?;

    let mut projects: Vec<(String, Vec<String>)> = Vec::new();
    let mut project_for: HashMap<String, String> = HashMap::new();
    let mut states: HashMap<String, &'static str> = HashMap::new();
    step(&handle, 2, async {
        let mut cache = HashMap::new();
        for file in &files {
            // Files of a live site or an old release are judged by the site, not by a project around it.
            if root_serving(&roots, file).is_some() || release_of(&releases, file).is_some() {
                continue;
            }
            let Some(root) = project_of(file, &mut cache) else { continue };
            project_for.insert(file.clone(), root.clone());
            match projects.iter_mut().find(|(r, _)| *r == root) {
                Some((_, list)) => list.push(file.clone()),
                None => projects.push((root, vec![file.clone()])),
            }
        }
        for (root, list) in &projects {
            handle.check()?;
            states.extend(git_states(root, list).await);
        }
        Ok(())
    })
    .await?;

    // Each website folder and each project is read once, for all the names that matter in it.
    let mut scopes: Vec<Scope> = Vec::new();
    fn add_scope(scopes: &mut Vec<Scope>, dir: &str, name: &str, site: bool) {
        let index = match scopes.iter().position(|s| s.dir == dir) {
            Some(i) => i,
            None => {
                scopes.push(Scope { dir: dir.into(), names: Vec::new(), site });
                scopes.len() - 1
            }
        };
        if !scopes[index].names.iter().any(|n| n == name) {
            scopes[index].names.push(name.into());
        }
    }
    let all_names = crate::guards::unique(files.iter().map(|f| basename(f).to_string()));
    for file in &files {
        if let Some(root) = root_serving(&roots, file) {
            add_scope(&mut scopes, &root.dir, basename(file), true);
        }
        if let Some(project) = project_for.get(file) {
            add_scope(&mut scopes, project, basename(file), false);
        }
    }
    // Every live site is read too, to recognise copies of its files anywhere else.
    for root in &roots {
        for name in &all_names {
            add_scope(&mut scopes, &root.dir, name, true);
        }
    }

    let scans: HashMap<String, Arc<ScopeScan>> = step(&handle, 3, async {
        scopes.sort_by_key(|s| s.dir.len());
        // A folder inside another of the same kind is covered when the outer one is read.
        for index in 0..scopes.len() {
            let (dir, site) = (scopes[index].dir.clone(), scopes[index].site);
            if let Some(outer) = scopes.iter().position(|o| o.dir != dir && within(&dir, &o.dir) && o.site == site) {
                let names = scopes[index].names.clone();
                for name in names {
                    if !scopes[outer].names.contains(&name) {
                        scopes[outer].names.push(name);
                    }
                }
            }
        }
        {
            let mut job = handle.job();
            job.total = scopes.len() as u64;
            job.unit = Some("items");
            job.done = 0;
        }
        let mut done: Vec<(String, bool, Arc<ScopeScan>)> = Vec::new();
        let mut budget = READ_BUDGET;
        for scope in &scopes {
            handle.set_now(Some(format!("Looking for links in {}", scope.dir)));
            // A folder inside one already read shares its results.
            let parent = done.iter().find(|(d, s, _)| within(&scope.dir, d) && *s == scope.site).map(|(_, _, scan)| scan.clone());
            let scan = match parent {
                Some(scan) => scan,
                None => {
                    let (dir, names, h, site) = (scope.dir.clone(), scope.names.clone(), handle.clone(), scope.site);
                    let (scan, left) = blocking(move || {
                        let mut budget = budget;
                        let scan = scan_scope(&dir, &names, &h, &mut budget, !site)?;
                        Ok((scan, budget))
                    })
                    .await?;
                    budget = left;
                    Arc::new(scan)
                }
            };
            done.push((scope.dir.clone(), scope.site, scan));
            handle.job().done += 1;
        }
        {
            let mut job = handle.job();
            job.total = 0;
            job.unit = None;
        }
        Ok(done.into_iter().map(|(d, _, s)| (d, s)).collect())
    })
    .await?;

    // Requests per address, from each site's access logs.
    let hits_by_site: HashMap<String, LogHits> = step(&handle, 4, async {
        let mut wanted: Vec<(String, HashSet<String>)> = Vec::new();
        for file in &files {
            let Some(root) = root_serving(&roots, file).filter(|r| !r.logs.is_empty()) else { continue };
            let key = root.logs.join("|");
            let path = safe_decode(&address_of(root, file).1);
            match wanted.iter_mut().find(|(k, _)| *k == key) {
                Some((_, set)) => {
                    set.insert(path);
                }
                None => wanted.push((key, HashSet::from([path]))),
            }
        }
        let mut out = HashMap::new();
        for (key, paths) in wanted {
            let h = handle.clone();
            let logs: Vec<String> = key.split('|').map(String::from).collect();
            let hits = blocking(move || read_logs(&logs, &paths, &h)).await?;
            out.insert(key, hits);
        }
        Ok(out)
    })
    .await?;

    // Copies of live files: same name and same content as a file a site serves.
    let copies: HashMap<String, String> = step(&handle, 5, {
        let h = handle.clone();
        let files = files.clone();
        let roots = roots.clone();
        let scans = scans.clone();
        blocking(move || {
            let mut copies = HashMap::new();
            let mut hashes: HashMap<String, Option<String>> = HashMap::new();
            let mut hash = |file: &str| hashes.entry(file.to_string()).or_insert_with(|| hash_of(file)).clone();
            for file in &files {
                h.check()?;
                if root_serving(&roots, file).is_some() {
                    continue;
                }
                let name = basename(file);
                let Ok(size) = std::fs::metadata(file).map(|m| m.len()) else { continue };
                'roots: for root in &roots {
                    let twins = scans.get(&root.dir).and_then(|s| s.named.get(name)).cloned().unwrap_or_default();
                    for twin in twins {
                        if twin == *file || std::fs::metadata(&twin).map(|m| m.len()).ok() != Some(size) {
                            continue;
                        }
                        let mine = hash(file);
                        if mine.is_some() && mine == hash(&twin) {
                            copies.insert(file.clone(), twin);
                            break 'roots;
                        }
                    }
                }
            }
            Ok(copies)
        })
    })
    .await?;

    Ok(files
        .iter()
        .map(|file| {
            let name = basename(file);
            let root = root_serving(&roots, file);
            let release = release_of(&releases, file);
            let project_root = project_for.get(file).cloned();
            let git = states.get(file).copied();
            let open_by = open.get(file).cloned().unwrap_or_default();

            let mut references: Vec<Reference> = Vec::new();
            let mut complete = true;
            if let Some(scope_dir) = root.map(|r| r.dir.clone()).or(project_root.clone())
                && let Some(scan) = scans.get(&scope_dir)
            {
                references = scan.references.get(name).cloned().unwrap_or_default();
                complete = scan.complete;
            }

            let mut reasons: Vec<String> = Vec::new();
            let mut use_ = "unused";
            let mut label = "No use found".to_string();
            let mut site = None;
            let mut requests = None;

            if let Some(root) = root {
                let (url, path) = address_of(root, file);
                site = Some(Site { name: root.site.clone(), url });
                reasons.push(format!("{} serves it at {path}.", root.site));
                let logs = if root.logs.is_empty() { None } else { hits_by_site.get(&root.logs.join("|")) };
                match logs {
                    Some(logs) if logs.lines > 0 => {
                        let hit = logs.hits.get(&safe_decode(&path));
                        requests = Some(Requests { count: hit.map_or(0, |h| h.0), last: hit.map(|h| h.1), since: logs.since });
                        reasons.push(match hit {
                            Some(h) => format!("Requested {} times in the access log.", h.0),
                            None => "Never requested in the access log.".into(),
                        });
                    }
                    _ if !root.logs.is_empty() => reasons.push("The access log is empty, so visits cannot be counted.".into()),
                    _ => {}
                }
                if !references.is_empty() || requests.as_ref().is_some_and(|r| r.count > 0) {
                    use_ = "used";
                    label = format!("Live on {}", root.site);
                    if !references.is_empty() {
                        reasons.push(plural_files(references.len(), "the site"));
                    }
                } else {
                    use_ = "maybe";
                    label = "Live, not linked".into();
                    reasons.push("No page, style or script of the site refers to it. Other sites or bookmarks may still link to it.".into());
                    if dynamic_site(root) {
                        reasons.push("This site builds pages with code: links stored in a database are not seen.".into());
                    }
                }
            } else if let Some(release) = &release {
                label = if release.previous { "Previous release" } else { "Old release" }.into();
                reasons.push(format!("It belongs to an old release of {}; the site serves {}.", release.site, release.current));
                if release.previous {
                    reasons.push("This is the release before the live one, kept for going back.".into());
                }
            } else if let Some(project) = &project_root {
                let generated = re!(r"/(node_modules|bower_components|vendor|\.next|\.nuxt|\.svelte-kit|\.cache|__pycache__|\.venv|venv|target|\.gradle)/")
                    .is_match(&file[project.len()..]);
                reasons.push(match git {
                    Some("tracked") => format!("Kept in git in {project}, so deleting it here leaves it in the project's history."),
                    Some("ignored") => format!("In {project}, ignored by git: usually something built or downloaded."),
                    Some("untracked") => format!("In {project}, but never committed to git."),
                    _ => format!("In the project {project}."),
                });
                if generated {
                    use_ = "maybe";
                    label = "Dependency or build file".into();
                    reasons.push("Installed or built by a tool. Reinstalling or rebuilding brings it back, but the project may need it now.".into());
                } else if !references.is_empty() {
                    use_ = "used";
                    label = "Used in project".into();
                    reasons.push(plural_files(references.len(), "the project"));
                } else if git == Some("tracked") {
                    use_ = "maybe";
                    label = "In git, not linked".into();
                    reasons.push("No file of the project refers to it.".into());
                } else {
                    label = "Not linked in project".into();
                    reasons.push("No file of the project refers to it.".into());
                }
            } else {
                reasons.push("It is not inside a website folder or a project.".into());
            }

            let copy_of = copies.get(file).cloned();
            if let Some(copy) = &copy_of {
                reasons.push(format!("Same content as {copy}, which is live."));
                if use_ == "unused" && release.is_none() {
                    label = "Copy of a live file".into();
                }
            }
            if !open_by.is_empty() {
                use_ = "used";
                label = "Open now".into();
                reasons.insert(0, format!("Open right now in {}.", open_by.join(", ")));
            }
            if !complete {
                reasons.push("The folder was too large to read completely, so some links may have been missed.".into());
            }

            FileUse {
                path: file.clone(),
                use_,
                label,
                reasons,
                site,
                project: project_root.map(|root| Project { root, git }),
                release,
                reference_count: references.len(),
                references: references.into_iter().take(20).collect(),
                requests,
                open_by,
                copy_of,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let exts = vec!["png".to_string(), "js".to_string()];
        let found: Vec<String> = names_in("<img src=\"/img/logo.png\"> x.pngx url(a%20b.PNG) .png app.json main.js", &exts)
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert_eq!(found, ["logo.png", "a b.PNG", "main.js"]);
    }

    #[test]
    fn times() {
        let c = re!(r#"\[(\d{2})/(\w{3})/(\d{4}):(\d{2}):(\d{2}):(\d{2}) ([+-]\d{4})\] "(?:GET|HEAD) ([^ ?"]+)[^"]*" (\d{3})"#)
            .captures(r#"1.2.3.4 - - [10/Oct/2026:13:55:36 +0200] "GET /a.png?x=1 HTTP/1.1" 200 2326"#)
            .unwrap();
        assert_eq!(log_time(&c), crate::util::parse_rfc3339("2026-10-10T11:55:36Z").unwrap());
        assert_eq!(&c[8], "/a.png");
    }
}
