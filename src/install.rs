//! `balai install`: sets Balai up on a server, or updates an existing install. install.sh only
//! downloads and checks the binary, then runs this.
//!
//! It installs the few system tools Balai reads from, copies itself to /usr/local/bin/balai,
//! moves the data of an install made before 1.0 (a git checkout run by Bun, data in /opt/balai/data)
//! to /var/lib/balai, writes the systemd or OpenRC service and starts it.
//!
//! Settings (environment), kept from the existing service when not given:
//!   BALAI_HOST  address to listen on (default 0.0.0.0)
//!   BALAI_PORT  port to listen on (default 7070)
//!   BALAI_URL   public address, if Balai is behind a domain name
//!   BALAI_DATA  where the database lives (default /var/lib/balai)
//!   BALAI_SKIP_PACKAGES=1  do not install the system tools

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::config::{DEFAULT_DATA, is_root};
use crate::update::BIN;

const SYSTEMD_UNIT: &str = "/etc/systemd/system/balai.service";
const OPENRC_SCRIPT: &str = "/etc/init.d/balai";
const OLD_DIR: &str = "/opt/balai";
const DATA_FILES: [&str; 4] = ["balai.sqlite", "balai.sqlite-wal", "balai.sqlite-shm", "first-run.txt"];

fn say(text: &str) {
    println!("\n==> {text}");
}

fn die(text: &str) -> ! {
    eprintln!("Error: {text}");
    std::process::exit(1)
}

fn has(program: &str) -> bool {
    crate::sys::has(program)
}

/// Runs a command with its output shown, and says whether it worked.
fn sh(cmd: &[&str]) -> bool {
    Command::new(cmd[0]).args(&cmd[1..]).stdin(Stdio::null()).status().is_ok_and(|s| s.success())
}

fn quiet(cmd: &[&str]) -> bool {
    Command::new(cmd[0]).args(&cmd[1..]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// The system tools Balai reads from: curl for updates, GNU df, du and find, and ps.
/// The extras are optional and only add checks: paccache on Arch, needs-restarting on Red Hat.
fn install_packages() {
    let ok = if has("apt-get") {
        quiet(&["apt-get", "update", "-q"]);
        Command::new("apt-get")
            .args(["install", "-y", "-q", "curl", "ca-certificates", "procps", "findutils"])
            .env("DEBIAN_FRONTEND", "noninteractive")
            .stdin(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    } else if has("dnf") || has("yum") {
        let pm = if has("dnf") { "dnf" } else { "yum" };
        // Many images ship curl-minimal, which conflicts with the full curl package; either works.
        if !has("curl") {
            sh(&[pm, "install", "-y", "-q", "curl"]);
        }
        let ok = sh(&[pm, "install", "-y", "-q", "ca-certificates", "procps-ng", "findutils", "which"]);
        if !quiet(&[pm, "install", "-y", "-q", "dnf-utils"]) {
            quiet(&[pm, "install", "-y", "-q", "yum-utils"]);
        }
        ok
    } else if has("zypper") {
        quiet(&["zypper", "--non-interactive", "--quiet", "refresh"]);
        sh(&["zypper", "--non-interactive", "--quiet", "install", "curl", "ca-certificates", "procps", "findutils", "which"])
    } else if has("pacman") {
        // Arch does not support partial upgrades, so only missing tools are added, without syncing.
        let ok = sh(&["pacman", "-S", "--noconfirm", "--needed", "curl", "ca-certificates", "procps-ng", "findutils", "which"]);
        quiet(&["pacman", "-S", "--noconfirm", "--needed", "pacman-contrib"]);
        ok
    } else if has("apk") {
        // GNU coreutils, findutils and procps instead of BusyBox's, whose df and find lack options Balai uses.
        sh(&["apk", "add", "--no-cache", "curl", "ca-certificates", "coreutils", "findutils", "procps"])
    } else {
        die("no supported package manager found (apt, dnf, yum, zypper, pacman or apk).")
    };
    if !ok {
        eprintln!("Some system tools could not be installed. Balai still runs, with some checks missing.");
    }
}

/// Settings and folders of the service already on this server, if any.
#[derive(Default, Debug, PartialEq)]
struct Existing {
    host: Option<String>,
    port: Option<String>,
    url: Option<String>,
    data: Option<String>,
    /// The checkout an install made before 1.0 ran from.
    dir: Option<String>,
}

fn unquote(value: &str) -> String {
    value.trim().trim_matches('"').trim_matches('\'').to_string()
}

fn parse_service(text: &str) -> Existing {
    let mut found = Existing::default();
    let mut set = |key: &str, value: String| match key {
        "BALAI_HOST" => found.host = Some(value),
        "BALAI_PORT" => found.port = Some(value).filter(|v| !v.is_empty()),
        "BALAI_URL" => found.url = Some(value).filter(|v| !v.is_empty()),
        "BALAI_DATA" => found.data = Some(value).filter(|v| !v.is_empty()),
        _ => {}
    };
    for line in text.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("Environment=") {
            for pair in rest.split_whitespace() {
                if let Some((k, v)) = unquote(pair).split_once('=') {
                    set(k, v.to_string());
                }
            }
        } else if let Some(rest) = line.strip_prefix("export ") {
            // OpenRC: export BALAI_HOST="0.0.0.0" BALAI_PORT="7070" BALAI_URL=""
            for pair in crate::re!(r#"(\w+)=("[^"]*"|'[^']*'|\S*)"#).captures_iter(rest) {
                set(&pair[1], unquote(&pair[2]));
            }
        } else if let Some(dir) = line.strip_prefix("WorkingDirectory=") {
            found.dir = Some(dir.trim().to_string());
        } else if let Some(dir) = line.strip_prefix("directory=") {
            found.dir = Some(unquote(dir));
        }
    }
    found
}

fn env(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

fn copy_self() {
    let exe = std::env::current_exe().unwrap_or_else(|e| die(&format!("cannot find this program: {e}")));
    if exe == Path::new(BIN) {
        return;
    }
    let next = format!("{BIN}.new");
    if let Err(e) = std::fs::copy(&exe, &next) {
        die(&format!("could not copy Balai to {BIN}: {e}"));
    }
    let _ = std::fs::set_permissions(&next, std::fs::Permissions::from_mode(0o755));
    if let Err(e) = std::fs::rename(&next, BIN) {
        die(&format!("could not copy Balai to {BIN}: {e}"));
    }
}

/// Moves the database of an install made before 1.0 to the new data folder, once.
fn migrate(old: &Path, data: &Path) -> bool {
    if !old.join("balai.sqlite").is_file() || data.join("balai.sqlite").exists() || old == data {
        return false;
    }
    for name in DATA_FILES {
        let from = old.join(name);
        if from.is_file() {
            if let Err(e) = std::fs::copy(&from, data.join(name)) {
                die(&format!("could not copy {}: {e}. Nothing was removed.", from.display()));
            }
            let _ = std::fs::set_permissions(data.join(name), std::fs::Permissions::from_mode(0o600));
        }
    }
    true
}

fn systemd() -> bool {
    Path::new("/run/systemd/system").is_dir() && has("systemctl")
}

fn openrc() -> bool {
    has("rc-service") && Path::new("/etc/init.d").is_dir()
}

fn stop_service() {
    if systemd() && Path::new(SYSTEMD_UNIT).exists() {
        quiet(&["systemctl", "stop", "balai"]);
    } else if openrc() && Path::new(OPENRC_SCRIPT).exists() {
        quiet(&["rc-service", "balai", "stop"]);
    }
}

fn systemd_unit(host: &str, port: &str, url: &str, data: &str) -> String {
    format!(
        "[Unit]
Description=Balai server care panel
After=network.target

[Service]
Type=simple
ExecStart={BIN} serve
Environment=BALAI_HOST={host}
Environment=BALAI_PORT={port}
Environment=BALAI_URL={url}
Environment=BALAI_DATA={data}
Restart=always
RestartSec=2

[Install]
WantedBy=multi-user.target
"
    )
}

fn openrc_script(host: &str, port: &str, url: &str, data: &str) -> String {
    format!(
        "#!/sbin/openrc-run
name=\"Balai\"
description=\"Balai server care panel\"
command=\"{BIN}\"
command_args=\"serve\"
command_background=true
pidfile=\"/run/balai.pid\"
output_log=\"/var/log/balai.log\"
error_log=\"/var/log/balai.log\"
export BALAI_HOST=\"{host}\" BALAI_PORT=\"{port}\" BALAI_URL=\"{url}\" BALAI_DATA=\"{data}\"
supervisor=supervise-daemon
respawn_delay=2

depend() {{
  need net
}}
"
    )
}

fn valid_setting(value: &str) -> bool {
    !value.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'' || c == '\\' || c == '$' || c == '`' || c.is_control())
}

pub fn run() {
    if !is_root() {
        die("run this as root (sudo balai install).");
    }
    if !cfg!(target_os = "linux") {
        die("Balai runs on Linux only.");
    }

    let existing_text = [SYSTEMD_UNIT, OPENRC_SCRIPT].iter().map(|p| std::fs::read_to_string(p).unwrap_or_default()).collect::<Vec<_>>().join("\n");
    let existing = parse_service(&existing_text);
    let host = env("BALAI_HOST").or(existing.host.clone()).unwrap_or_else(|| "0.0.0.0".into());
    let port = env("BALAI_PORT").or(existing.port.clone()).unwrap_or_else(|| "7070".into());
    let url = env("BALAI_URL").or(existing.url.clone()).unwrap_or_default();
    let data = env("BALAI_DATA").filter(|v| !v.is_empty()).or(existing.data.clone()).unwrap_or_else(|| DEFAULT_DATA.into());
    if port.parse::<u16>().is_err() {
        die(&format!("BALAI_PORT must be a port number, not {port}."));
    }
    for (name, value) in [("BALAI_HOST", &host), ("BALAI_URL", &url), ("BALAI_DATA", &data)] {
        if !valid_setting(value) {
            die(&format!("{name} cannot contain spaces, quotes or shell characters."));
        }
    }
    if !data.starts_with('/') {
        die("BALAI_DATA must be an absolute path.");
    }

    if env("BALAI_SKIP_PACKAGES").as_deref() != Some("1") {
        say("Installing required system tools");
        install_packages();
    }

    // An install made before 1.0 ran from a git checkout, with its data inside it.
    let old_dir = existing.dir.clone().filter(|d| Path::new(d).join("server").is_dir() || Path::new(d).join(".git").is_dir()).unwrap_or_else(|| OLD_DIR.into());
    let old_data = PathBuf::from(existing.data.clone().unwrap_or_else(|| format!("{old_dir}/data")));
    let data_dir = PathBuf::from(&data);
    let needs_move = old_data.join("balai.sqlite").is_file() && !data_dir.join("balai.sqlite").exists() && old_data != data_dir;

    say("Installing the program");
    stop_service();
    copy_self();
    println!("{BIN} {}", crate::config::VERSION);

    if let Err(e) = std::fs::create_dir_all(&data_dir) {
        die(&format!("could not create {data}: {e}"));
    }
    let _ = std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(0o700));
    if needs_move {
        say(&format!("Moving your data from {} to {data}", old_data.display()));
        migrate(&old_data, &data_dir);
    }

    let manager = if systemd() {
        say("Setting up the systemd service");
        if let Err(e) = std::fs::write(SYSTEMD_UNIT, systemd_unit(&host, &port, &url, &data)) {
            die(&format!("could not write {SYSTEMD_UNIT}: {e}"));
        }
        quiet(&["systemctl", "daemon-reload"]);
        quiet(&["systemctl", "enable", "--quiet", "balai"]);
        if !sh(&["systemctl", "restart", "balai"]) {
            die("the service did not start. See: journalctl -u balai");
        }
        "systemd"
    } else if openrc() {
        say("Setting up the OpenRC service");
        if let Err(e) = std::fs::write(OPENRC_SCRIPT, openrc_script(&host, &port, &url, &data)) {
            die(&format!("could not write {OPENRC_SCRIPT}: {e}"));
        }
        let _ = std::fs::set_permissions(OPENRC_SCRIPT, std::fs::Permissions::from_mode(0o755));
        quiet(&["rc-update", "add", "balai", "default"]);
        // A service that is still "starting" makes both commands fail; the wait below checks that it came up.
        if !quiet(&["rc-service", "balai", "restart"]) {
            quiet(&["rc-service", "balai", "start"]);
        }
        "openrc"
    } else {
        println!(
            "\nNo service manager was found (systemd or OpenRC), so Balai was not set to start on its own.\nStart it with:\n\n  BALAI_HOST={host} BALAI_PORT={port} BALAI_URL={url} BALAI_DATA={data} {BIN} serve\n"
        );
        return;
    };

    let first_run = data_dir.join("first-run.txt");
    let database = data_dir.join("balai.sqlite");
    for _ in 0..30 {
        if first_run.exists() || (database.exists() && needs_move) {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    println!();
    match std::fs::read_to_string(&first_run) {
        Ok(text) => print!("{text}"),
        Err(_) => println!("Balai is running on port {port}. Sign in with your existing password."),
    }
    if needs_move {
        println!("\nYour data now lives in {data}. The old copy in {old_dir} is no longer used and can be removed:\n  rm -rf {old_dir}");
    }
    if manager == "systemd" || manager == "openrc" {
        let firewalld = Command::new("firewall-cmd").arg("--state").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
        if host != "127.0.0.1" && firewalld {
            println!("firewalld is active. To reach Balai from outside, open the port:");
            println!("  firewall-cmd --permanent --add-port={port}/tcp && firewall-cmd --reload");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_services() {
        let unit = "[Service]\nWorkingDirectory=/opt/balai\nExecStart=/usr/local/bin/bun server/index.ts\nEnvironment=BALAI_HOST=0.0.0.0\nEnvironment=BALAI_PORT=8080\nEnvironment=BALAI_URL=\n";
        let found = parse_service(unit);
        assert_eq!(found.host.as_deref(), Some("0.0.0.0"));
        assert_eq!(found.port.as_deref(), Some("8080"));
        assert_eq!(found.url, None);
        assert_eq!(found.dir.as_deref(), Some("/opt/balai"));
        let rc = "directory=\"/srv/balai\"\nexport BALAI_HOST=\"127.0.0.1\" BALAI_PORT=\"7070\" BALAI_URL=\"https://p.example.org\"\n";
        let found = parse_service(rc);
        assert_eq!(found.url.as_deref(), Some("https://p.example.org"));
        assert_eq!(found.dir.as_deref(), Some("/srv/balai"));
        assert_eq!(parse_service(&systemd_unit("0.0.0.0", "7070", "", "/var/lib/balai")).data.as_deref(), Some("/var/lib/balai"));
        assert_eq!(parse_service(&openrc_script("0.0.0.0", "7070", "", "/var/lib/balai")).port.as_deref(), Some("7070"));
        assert!(!valid_setting("a b") && valid_setting("https://x.example.org/panel"));
    }
}
