//! Balai: a small web panel to keep a Linux server clean and up to date. One program holds the
//! server, the web interface, the installer and the command line.

mod auth;
mod cleanup;
mod config;
mod db;
mod files;
mod guards;
mod health;
mod install;
mod jobs;
mod metrics;
mod packages;
mod platform;
mod pm;
mod server;
mod sites;
mod sys;
mod update;
mod usage;
mod util;

use std::io::{BufRead, Write};
use std::net::SocketAddr;

const HELP: &str = "Balai, a small web panel to keep a Linux server clean and up to date.

Usage: balai [command]

  serve     run the panel (the default)
  install   set Balai up as a service on this server, or update it (as root)
  passwd    choose a new admin password; everyone is signed out
  version   print the version
  help      show this text

Settings (environment): BALAI_HOST, BALAI_PORT, BALAI_URL, BALAI_DATA.";

fn main() {
    let command = std::env::args().nth(1).unwrap_or_else(|| "serve".into());
    match command.as_str() {
        "serve" => serve(),
        "install" => install::run(),
        "passwd" => passwd(),
        "version" | "--version" | "-V" => println!("balai {} ({})", config::VERSION, if update::COMMIT.is_empty() { "unknown" } else { update::COMMIT }),
        "help" | "--help" | "-h" => println!("{HELP}"),
        other => {
            eprintln!("Unknown command: {other}\n\n{HELP}");
            std::process::exit(1);
        }
    }
}

fn ask(question: &str) -> String {
    print!("{question}");
    let _ = std::io::stdout().flush();
    let _ = std::process::Command::new("stty").arg("-echo").status();
    let mut answer = String::new();
    let _ = std::io::stdin().lock().read_line(&mut answer);
    let _ = std::process::Command::new("stty").arg("echo").status();
    println!();
    answer.trim_end_matches(['\n', '\r']).to_string()
}

fn passwd() {
    let password = ask("New password: ");
    if password.encode_utf16().count() < 10 {
        eprintln!("Use a password of at least 10 characters.");
        std::process::exit(1);
    }
    if ask("Repeat it: ") != password {
        eprintln!("The two passwords do not match.");
        std::process::exit(1);
    }
    auth::set_password(&password);
    println!("Password saved. Everyone has been signed out.");
}

/// The first IPv4 address of this machine that is not loopback.
fn outside_address() -> Option<String> {
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills a list that is read here and freed with freeifaddrs below.
    unsafe {
        if libc::getifaddrs(&mut list) != 0 {
            return None;
        }
        let mut found = None;
        let mut item = list;
        while !item.is_null() {
            let entry = &*item;
            if !entry.ifa_addr.is_null() && i32::from((*entry.ifa_addr).sa_family) == libc::AF_INET {
                let addr = &*(entry.ifa_addr as *const libc::sockaddr_in);
                let ip = std::net::Ipv4Addr::from(u32::from_be(addr.sin_addr.s_addr));
                if !ip.is_loopback() {
                    found = Some(ip.to_string());
                    break;
                }
            }
            item = entry.ifa_next;
        }
        libc::freeifaddrs(list);
        found
    }
}

fn public_url() -> String {
    let config = config::config();
    if !config.url.is_empty() {
        return config.url.trim_end_matches('/').to_string();
    }
    let mut host = config.host.clone();
    if host == "0.0.0.0" || host == "::" {
        host = outside_address().unwrap_or_else(|| "localhost".into());
    }
    if host.contains(':') {
        host = format!("[{host}]");
    }
    format!("http://{host}:{}", config.port)
}

fn serve() {
    if !server::has_interface() {
        eprintln!("This build has no web interface. Build it first: cd web && bun install && bun run build");
        std::process::exit(1);
    }
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("tokio runtime");
    runtime.block_on(async {
        let config = config::config();
        drop(db::db());
        let address = format!("{}:{}", config.host, config.port);
        let listener = match tokio::net::TcpListener::bind(&address).await {
            Ok(listener) => listener,
            Err(e) => {
                eprintln!("Cannot listen on {address}: {e}");
                std::process::exit(1);
            }
        };
        metrics::start_sampling();
        cleanup::start_scheduled_cleanup();
        update::start_update_checks();

        println!("Balai is listening on {}", public_url());
        if let Some(first) = auth::ensure_admin() {
            let text = format!(
                "Balai is ready.\n\nSetup link:      {}/setup?token={}\nAdmin password:  {}\n\nOpen the link once to choose your own password, or sign in with the one above.\n",
                public_url(),
                first.token,
                first.password
            );
            let file = auth::setup_file();
            let _ = std::fs::write(&file, &text);
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600));
            }
            println!("\n{text}");
        }
        if !config::is_root() {
            println!("Not running as root: cleaning and service actions will be limited.");
        }

        let app = server::router().into_make_service_with_connect_info::<SocketAddr>();
        let shutdown = async {
            let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal handler");
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
        };
        if let Err(e) = axum::serve(listener, app).with_graceful_shutdown(shutdown).await {
            eprintln!("{e}");
            std::process::exit(1);
        }
    });
}
