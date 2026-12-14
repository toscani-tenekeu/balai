//! Settings read from the environment once, at start-up.
//!
//!   BALAI_HOST  address to listen on (default 127.0.0.1)
//!   BALAI_PORT  port to listen on (default 7070)
//!   BALAI_URL   public address, only used to print the setup link
//!   BALAI_DATA  where the database lives (default /var/lib/balai as root, ./data otherwise)

use std::path::PathBuf;
use std::sync::OnceLock;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const SESSION_DAYS: i64 = 7;
pub const SAMPLE_EVERY_SECONDS: u64 = 60;
pub const KEEP_SAMPLES_DAYS: i64 = 7;
pub const DEFAULT_DATA: &str = "/var/lib/balai";

pub struct Config {
    pub host: String,
    pub port: u16,
    pub url: String,
    pub data_dir: PathBuf,
}

fn env(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.trim().is_empty())
}

pub fn is_root() -> bool {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() == 0 }
}

pub fn data_dir() -> PathBuf {
    match env("BALAI_DATA") {
        Some(dir) => std::path::absolute(dir).unwrap_or_else(|_| PathBuf::from(DEFAULT_DATA)),
        None if is_root() => PathBuf::from(DEFAULT_DATA),
        None => std::env::current_dir().unwrap_or_default().join("data"),
    }
}

pub fn config() -> &'static Config {
    static CONFIG: OnceLock<Config> = OnceLock::new();
    CONFIG.get_or_init(|| {
        let data_dir = data_dir();
        let _ = std::fs::create_dir_all(&data_dir);
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(0o700));
        }
        Config {
            host: env("BALAI_HOST").unwrap_or_else(|| "127.0.0.1".into()),
            port: env("BALAI_PORT").and_then(|p| p.parse().ok()).unwrap_or(7070),
            url: env("BALAI_URL").unwrap_or_default(),
            data_dir,
        }
    })
}
