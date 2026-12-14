//! What cleaning must leave alone. A stopped container or a removed package can still be needed:
//! a server that ran out of disk stops its services without anyone meaning to remove them, and the
//! removal script of a replaced package can act on the package that took its place.

use std::collections::HashSet;
use std::path::Path;

use serde::Serialize;

use crate::re;
use crate::sys::{Opts, lines, read_text, run};
use crate::util::{now_ms, parse_rfc3339};

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Kept {
    pub name: String,
    pub reason: String,
}

/// What an item would remove if cleaned now, and what it leaves alone and why.
#[derive(Default, Debug)]
pub struct Selection {
    pub removes: Vec<String>,
    pub keeps: Vec<Kept>,
    /// Container ids, for removing them by id.
    pub ids: Vec<String>,
}

// ---- Stopped containers ------------------------------------------------------------------

/// A container stopped for less than this is more likely broken or paused than finished with.
pub const CONTAINER_AGE_DAYS: i64 = 7;

pub struct Container {
    /// Docker's restart policy: empty or "no" when it is not started again by itself.
    pub restart: String,
    /// Compose project it belongs to, if any.
    pub project: String,
    /// Made by `compose run` for a single command.
    pub one_off: bool,
    pub finished_at: String,
}

/// Why a stopped container must stay, or None when it is safe to remove.
pub fn container_kept_because(item: &Container, now: i64) -> Option<String> {
    if !item.restart.is_empty() && item.restart != "no" {
        return Some("set to start again by itself".into());
    }
    if !item.project.is_empty() && !item.one_off {
        return Some(format!("part of the {} Compose project", item.project));
    }
    let finished = parse_rfc3339(&item.finished_at).unwrap_or(0);
    if finished <= 0 {
        return Some("when it stopped is not known".into());
    }
    if now - finished < CONTAINER_AGE_DAYS * 86_400_000 {
        return Some(format!("stopped less than {CONTAINER_AGE_DAYS} days ago"));
    }
    None
}

const FIELDS: &str = "{{.Id}}\t{{.Name}}\t{{.HostConfig.RestartPolicy.Name}}\t{{index .Config.Labels \"com.docker.compose.project\"}}\t{{index .Config.Labels \"com.docker.compose.oneoff\"}}\t{{.State.FinishedAt}}";

pub async fn stopped_containers() -> Selection {
    let listed = run(&["docker", "ps", "-aq", "--no-trunc", "--filter", "status=exited", "--filter", "status=dead"], Opts::default()).await;
    let found = lines(&listed.stdout);
    let mut result = Selection::default();
    if found.is_empty() {
        return result;
    }
    let mut cmd = vec!["docker", "inspect", "--format", FIELDS];
    cmd.extend(found.iter().map(String::as_str));
    let inspected = run(&cmd, Opts::secs(60)).await;
    // Not trimmed: empty fields at either end of a line still count.
    for line in inspected.stdout.split('\n') {
        let parts: Vec<&str> = line.split('\t').map(|p| if p == "<no value>" { "" } else { p }).collect();
        if parts.len() != 6 {
            continue;
        }
        let name = parts[1].trim_start_matches('/').to_string();
        let container =
            Container { restart: parts[2].into(), project: parts[3].into(), one_off: parts[4] == "True", finished_at: parts[5].into() };
        match container_kept_because(&container, now_ms()) {
            Some(reason) => result.keeps.push(Kept { name, reason }),
            None => {
                result.ids.push(parts[0].to_string());
                result.removes.push(name);
            }
        }
    }
    result
}

// ---- Settings of removed packages ----------------------------------------------------------

/// Purging these can delete databases, containers or virtual machines along with the settings.
fn holds_data(name: &str) -> bool {
    re!(r"^(mysql|mariadb|percona|postgresql|mongodb|redis|docker|containerd|podman|lxd|incus|libvirt)")
        .find(name)
        .is_some_and(|m| !name[m.end()..].starts_with(|c: char| c.is_ascii_lowercase()))
}

const UNIT_DIRS: [&str; 5] =
    ["/etc/systemd/system", "/run/systemd/system", "/usr/local/lib/systemd/system", "/usr/lib/systemd/system", "/lib/systemd/system"];

/// Services a package's removal script names.
pub fn services_named(script: &str) -> Vec<String> {
    let code: String = script.split('\n').filter(|l| !l.trim().starts_with('#')).collect::<Vec<_>>().join("\n");
    let mut found: Vec<String> = Vec::new();
    let mut add = |unit: String| {
        if !found.contains(&unit) {
            found.push(unit);
        }
    };
    for m in re!(r"([A-Za-z0-9_@.-]+\.(?:service|socket|timer))\b").captures_iter(&code) {
        add(m[1].to_string());
    }
    for m in re!(r"(?:invoke-rc\.d|update-rc\.d|/etc/init\.d/)\s*(?:-\S+\s+)*([A-Za-z0-9_][A-Za-z0-9_.-]*)").captures_iter(&code) {
        add(format!("{}.service", &m[1]));
    }
    found
}

/// A unit file that is there and not masked.
fn unit_exists(unit: &str) -> bool {
    UNIT_DIRS.iter().any(|dir| {
        let path = Path::new(dir).join(unit);
        path.exists() && std::fs::canonicalize(&path).is_ok_and(|real| real != Path::new("/dev/null"))
    })
}

/// Why a removed package's leftovers must stay, or None when purging them is safe.
pub fn leftover_kept_because(name: &str, script: &str, present: impl Fn(&str) -> bool) -> Option<String> {
    if holds_data(name) {
        return Some("removing it for good can delete data".into());
    }
    services_named(script)
        .into_iter()
        .find(|unit| present(unit))
        .map(|service| format!("its removal script acts on {service}, which is still on this server"))
}

/// Sorts removed packages (as dpkg names them) into those safe to purge and those to keep.
pub fn sort_leftovers(names: &[String], info: &str) -> Selection {
    let mut result = Selection::default();
    for name in names {
        let bare = name.split(':').next().unwrap_or(name);
        // Both scripts run on a purge; multi-arch packages keep the architecture in the file name.
        let mut files: Vec<&str> = vec![name];
        if bare != name {
            files.push(bare);
        }
        let script: Vec<String> = files
            .iter()
            .flat_map(|f| [read_text(format!("{info}/{f}.prerm")), read_text(format!("{info}/{f}.postrm"))])
            .collect();
        match leftover_kept_because(bare, &script.join("\n"), unit_exists) {
            Some(reason) => result.keeps.push(Kept { name: name.clone(), reason }),
            None => result.removes.push(name.clone()),
        }
    }
    result
}

/// Names that appear once, in order.
pub fn unique(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    items.into_iter().filter(|i| seen.insert(i.clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn container(restart: &str, project: &str, one_off: bool, finished: &str) -> Container {
        Container { restart: restart.into(), project: project.into(), one_off, finished_at: finished.into() }
    }

    #[test]
    fn containers() {
        let now = parse_rfc3339("2026-06-30T00:00:00Z").unwrap();
        assert_eq!(container_kept_because(&container("always", "", false, "2026-01-01T00:00:00Z"), now).unwrap(), "set to start again by itself");
        assert_eq!(container_kept_because(&container("no", "shop", false, "2026-01-01T00:00:00Z"), now).unwrap(), "part of the shop Compose project");
        assert_eq!(container_kept_because(&container("", "shop", true, "2026-01-01T00:00:00Z"), now), None);
        assert_eq!(container_kept_because(&container("", "", false, "0001-01-01T00:00:00Z"), now).unwrap(), "when it stopped is not known");
        assert_eq!(container_kept_because(&container("", "", false, "2026-06-28T00:00:00Z"), now).unwrap(), "stopped less than 7 days ago");
    }

    #[test]
    fn leftovers() {
        assert!(holds_data("mysql-server-8.0"));
        assert!(holds_data("postgresql-15"));
        assert!(!holds_data("redisx"));
        assert!(!holds_data("dockerfile-tools") || holds_data("docker"));
        let script = "#!/bin/sh\n# nginx.service in a comment\ndeb-systemd-helper purge 'php8.2-fpm.service'\ninvoke-rc.d --quiet apache2 stop\n";
        assert_eq!(services_named(script), ["php8.2-fpm.service", "apache2.service"]);
        assert_eq!(
            leftover_kept_because("php8.2-fpm", script, |u| u == "apache2.service").unwrap(),
            "its removal script acts on apache2.service, which is still on this server"
        );
        assert_eq!(leftover_kept_because("libfoo", script, |_| false), None);
    }
}
