//! What kind of system Balai runs on, worked out once.

use std::sync::OnceLock;

use crate::sys::{has, read_text};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Init {
    Systemd,
    OpenRc,
}

#[allow(dead_code)] // Kept for the overview and for diagnostics.
pub struct Platform {
    pub name: String,
    pub id: String,
    pub manager: Option<&'static str>,
    pub init: Option<Init>,
}

pub fn os_release() -> Vec<(String, String)> {
    read_text("/etc/os-release")
        .lines()
        .filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            if key.is_empty() || !key.bytes().all(|c| c.is_ascii_uppercase() || c == b'_') {
                return None;
            }
            let value = value.strip_prefix(['"', '\'']).unwrap_or(value);
            let value = value.strip_suffix(['"', '\'']).unwrap_or(value);
            Some((key.to_string(), value.to_string()))
        })
        .collect()
}

fn detect_manager() -> Option<&'static str> {
    if has("apt-get") && has("dpkg-query") {
        Some("apt")
    } else if has("dnf") {
        Some("dnf")
    } else if has("yum") {
        Some("yum")
    } else if has("zypper") {
        Some("zypper")
    } else if has("pacman") {
        Some("pacman")
    } else if has("apk") {
        Some("apk")
    } else {
        None
    }
}

pub fn detect_init() -> Option<Init> {
    if std::path::Path::new("/run/systemd/system").exists() && has("systemctl") {
        Some(Init::Systemd)
    } else if has("rc-service") && has("rc-status") {
        Some(Init::OpenRc)
    } else {
        None
    }
}

pub fn platform() -> &'static Platform {
    static P: OnceLock<Platform> = OnceLock::new();
    P.get_or_init(|| {
        let release = os_release();
        let get = |k: &str| release.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone()).filter(|v| !v.is_empty());
        Platform {
            name: get("PRETTY_NAME").or_else(|| get("NAME")).unwrap_or_else(|| "Linux".into()),
            id: get("ID").unwrap_or_default(),
            manager: detect_manager(),
            init: detect_init(),
        }
    })
}
