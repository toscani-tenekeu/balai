//! Finding files to delete, checking where they are used, and deleting them.

use std::os::unix::fs::MetadataExt;

use serde::Serialize;
use serde_json::json;

use crate::config::config;
use crate::jobs::{Init, Job, Outcome, Step, start_job};
use crate::re;
use crate::sys::{Opts, lines, read_text, run_chunks};
use crate::usage::{USAGE_STEPS, check_usage};
use crate::util::format_bytes;

#[derive(Serialize, Clone, Debug)]
pub struct FoundFile {
    pub path: String,
    pub size: u64,
    pub modified: i64,
    pub locked: bool,
}

/// Trees that belong to the operating system or to the package manager.
const SYSTEM: &[&str] = &[
    "/boot", "/dev", "/proc", "/sys", "/run", "/etc", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32", "/usr", "/snap",
    "/var/lib/dpkg", "/var/lib/apt", "/var/lib/systemd", "/var/lib/docker", "/var/lib/containerd", "/var/lib/snapd",
    "/var/lib/lxc", "/var/lib/lxd", "/var/lib/incus",
];

/// Never walked by a search: virtual filesystems and container storage.
const SKIP: &[&str] = &[
    "/proc", "/sys", "/dev", "/run", "/snap", "/var/lib/docker", "/var/lib/containerd", "/var/lib/snapd", "/var/lib/lxc",
    "/var/lib/lxd", "/var/lib/incus",
];

fn within(path: &str, parent: &str) -> bool {
    parent == "/" || path == parent || (path.starts_with(parent) && path[parent.len()..].starts_with('/'))
}

/// Swap files in use: deleting one while it is active can bring the server down.
fn swap_files() -> Vec<String> {
    let mut list: Vec<String> =
        lines(&read_text("/proc/swaps")).iter().skip(1).filter_map(|l| l.split_whitespace().next().map(String::from)).collect();
    list.push("/swapfile".into());
    list.push("/swap.img".into());
    list
}

/// Balai's own files: its data folder and its program.
fn own_paths() -> Vec<String> {
    let mut list = vec![config().data_dir.to_string_lossy().into_owned()];
    if let Ok(exe) = std::env::current_exe() {
        list.push(exe.to_string_lossy().into_owned());
    }
    list
}

/// True for files the panel refuses to delete.
pub fn is_system_path(path: &str) -> bool {
    if own_paths().iter().any(|own| within(path, own)) || swap_files().iter().any(|s| s == path) {
        return true;
    }
    if within(path, "/usr/local") && path != "/usr/local" {
        return false;
    }
    SYSTEM.iter().any(|dir| within(path, dir))
}

/// Like Node's path.normalize for absolute paths: resolves . and .. and repeated slashes.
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
    format!("/{}", parts.join("/"))
}

pub fn clean(path: &str) -> Option<String> {
    if !path.starts_with('/') || path.contains('\0') || path.chars().count() > 4096 {
        return None;
    }
    Some(normalize(path))
}

const MAX_RESULTS: usize = 1000;

pub struct SearchInput {
    pub path: String,
    pub extensions: Vec<String>,
    pub min_bytes: f64,
    pub older_than_days: f64,
}

/// Checks a search and starts it as a task. The matches arrive as find prints them, so the count moves.
pub fn start_search(input: SearchInput) -> Result<Job, String> {
    let mut extensions: Vec<String> = Vec::new();
    for item in &input.extensions {
        let tidy = item.trim().trim_start_matches(['*', '.']).to_lowercase();
        if !tidy.is_empty() && !extensions.contains(&tidy) {
            extensions.push(tidy);
        }
    }
    if extensions.len() > 20 || extensions.iter().any(|e| !re!(r"(?i)^[a-z0-9][a-z0-9.+_-]{0,19}$").is_match(e)) {
        return Err("Extensions can only contain letters, digits, dots and dashes.".into());
    }
    let whole = |v: f64| if v.is_finite() && v > 0.0 { v.floor() as u64 } else { 0 };
    let min_bytes = whole(input.min_bytes);
    let days = whole(input.older_than_days);
    if extensions.is_empty() && min_bytes == 0 {
        return Err("Give at least one extension or a minimum size.".into());
    }

    let start = clean(&input.path).unwrap_or_else(|| "/".into());
    let path = match std::fs::canonicalize(&start) {
        Ok(p) if p.is_dir() => p.to_string_lossy().into_owned(),
        _ => return Err("That folder does not exist.".into()),
    };
    if SKIP.iter().any(|dir| within(&path, dir)) {
        return Err("That folder is managed by the system and is not searched.".into());
    }

    let mut args: Vec<String> = vec!["find".into(), path.clone()];
    let skipped: Vec<&&str> = SKIP.iter().filter(|dir| within(dir, &path)).collect();
    if !skipped.is_empty() {
        args.push("(".into());
        for (index, dir) in skipped.iter().enumerate() {
            if index > 0 {
                args.push("-o".into());
            }
            args.extend(["-path".into(), dir.to_string()]);
        }
        args.extend([")".into(), "-prune".into(), "-o".into()]);
    }
    args.extend(["-type".into(), "f".into()]);
    if !extensions.is_empty() {
        args.push("(".into());
        for (index, item) in extensions.iter().enumerate() {
            if index > 0 {
                args.push("-o".into());
            }
            args.extend(["-iname".into(), format!("*.{item}")]);
        }
        args.push(")".into());
    }
    if min_bytes > 0 {
        args.extend(["-size".into(), format!("+{}c", min_bytes - 1)]);
    }
    if days > 0 {
        args.extend(["-mtime".into(), format!("+{}", days - 1)]);
    }
    args.extend(["-printf".into(), "%s\\t%T@\\t%p\\0".into()]);

    let what = if extensions.is_empty() {
        format!("files over {}", format_bytes(min_bytes as f64))
    } else {
        extensions.iter().map(|e| format!(".{e}")).collect::<Vec<_>>().join(", ")
    };
    let mut init = Init::new("search", format!("Searching {what} in {path}"));
    init.link = Some("/files");
    init.unit = Some("files");
    Ok(start_job(init, move |handle| async move {
        handle.set_now(Some(format!("Looking through {path}")));
        let mut files: Vec<FoundFile> = Vec::new();
        let mut total: u64 = 0;
        let mut rest: Vec<u8> = Vec::new();
        let take = |record: &[u8], files: &mut Vec<FoundFile>, total: &mut u64| {
            let text = String::from_utf8_lossy(record);
            let Some(first) = text.find('\t') else { return };
            let Some(second) = text[first + 1..].find('\t').map(|i| i + first + 1) else { return };
            let size = text[..first].parse::<u64>().unwrap_or(0);
            let file = text[second + 1..].to_string();
            *total += size;
            let modified = (text[first + 1..second].parse::<f64>().unwrap_or(0.0) * 1000.0).round() as i64;
            let locked = is_system_path(&file);
            files.push(FoundFile { path: file, size, modified, locked });
        };
        let argv: Vec<&str> = args.iter().map(String::as_str).collect();
        let result = run_chunks(&argv, Opts::secs(600), |chunk| {
            rest.extend_from_slice(chunk);
            let mut start = 0;
            while let Some(end) = rest[start..].iter().position(|&b| b == 0).map(|i| i + start) {
                take(&rest[start..end], &mut files, &mut total);
                start = end + 1;
            }
            rest.drain(..start);
            let mut job = handle.job();
            job.done = files.len() as u64;
            job.now = Some(format!("{} found so far, {}", files.len(), format_bytes(total as f64)));
        })
        .await;
        if !rest.is_empty() {
            let last = std::mem::take(&mut rest);
            take(&last, &mut files, &mut total);
        }
        handle.check()?;
        // find exits with 1 when a folder vanished or could not be read; the rest of the output is still good.
        if result.code != 0 && files.is_empty() {
            return Err(if result.code == -1 { "The search could not start." } else { "Nothing could be read in that folder." }.into());
        }
        files.sort_by_key(|f| std::cmp::Reverse(f.size));
        let count = files.len();
        let truncated = count > MAX_RESULTS;
        files.truncate(MAX_RESULTS);
        Ok(Outcome {
            message: Some(format!("{count} {} found, {}.", if count == 1 { "file" } else { "files" }, format_bytes(total as f64))),
            result: json!({ "path": path, "extensions": extensions, "count": count, "total": total, "truncated": truncated, "files": files }),
        })
    }))
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Starts the check of where each file is used.
pub fn start_usage_check(input: &[serde_json::Value]) -> Option<Job> {
    let paths: Vec<String> = input.iter().take(MAX_RESULTS).filter_map(|v| v.as_str()).filter_map(clean).collect();
    if paths.is_empty() {
        return None;
    }
    let title = if paths.len() == 1 {
        format!("Checking where {} is used", basename(&paths[0]))
    } else {
        format!("Checking where {} files are used", paths.len())
    };
    let mut init = Init::new("usage", title);
    init.link = Some("/files");
    init.steps = USAGE_STEPS.iter().map(|t| Step::new(*t)).collect();
    Some(start_job(init, move |handle| async move {
        let result = check_usage(paths, handle).await?;
        let unused = result.iter().filter(|r| r.use_ == "unused").count();
        Ok(Outcome {
            message: Some(format!("{unused} of {} not used anywhere Balai can see.", result.len())),
            result: serde_json::to_value(&result).unwrap_or_default(),
        })
    }))
}

/// An image file, for showing a small preview next to it.
pub fn image_preview(input: &str) -> Option<(String, &'static str)> {
    let path = clean(input)?;
    let ext = path.rsplit('.').next().unwrap_or("").to_lowercase();
    let kind = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "bmp" => "image/bmp",
        _ => return None,
    };
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 20 * 1024 * 1024 {
        return None;
    }
    Some((path, kind))
}

pub fn delete_files(input: &[serde_json::Value]) -> serde_json::Value {
    let mut failed: Vec<serde_json::Value> = Vec::new();
    let mut deleted = 0usize;
    let mut freed: u64 = 0;
    for raw in input.iter().take(5000) {
        let Some(path) = raw.as_str().and_then(clean) else { continue };
        let outcome = (|| -> Result<u64, String> {
            let stat = std::fs::symlink_metadata(&path).map_err(|e| io_message(&e))?;
            if !stat.is_file() && !stat.file_type().is_symlink() {
                return Err("Not a file.".into());
            }
            if is_system_path(&path) {
                return Err("System file, left in place.".into());
            }
            std::fs::remove_file(&path).map_err(|e| io_message(&e))?;
            Ok(if stat.is_file() && stat.nlink() == 1 { stat.blocks() * 512 } else { 0 })
        })();
        match outcome {
            Ok(bytes) => {
                deleted += 1;
                freed += bytes;
            }
            Err(message) => failed.push(json!({ "path": path, "message": message })),
        }
    }
    let ok = failed.is_empty();
    failed.truncate(50);
    json!({ "ok": ok, "deleted": deleted, "freed": freed, "failed": failed })
}

fn io_message(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => "Already gone.".into(),
        std::io::ErrorKind::PermissionDenied => "Permission denied.".into(),
        _ => error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(clean("/var//log/../tmp/"), Some("/var/tmp".into()));
        assert_eq!(clean("/"), Some("/".into()));
        assert_eq!(clean("relative"), None);
        assert!(is_system_path("/etc/passwd"));
        assert!(!is_system_path("/usr/local/share/x"));
        assert!(is_system_path("/usr/local"));
        assert!(is_system_path("/swapfile"));
        assert!(!is_system_path("/home/me/a.log"));
    }
}
