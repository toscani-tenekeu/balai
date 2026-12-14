//! The SQLite database: settings, sign-in sessions and the usage history.
//! The schema is the one Balai has always used, so an existing data folder keeps working.

use std::sync::{Mutex, MutexGuard, OnceLock};

use rusqlite::{Connection, OptionalExtension, params};

use crate::config::{KEEP_SAMPLES_DAYS, config};
use crate::util::now_ms;

const SCHEMA: &str = "
  PRAGMA journal_mode = WAL;
  PRAGMA foreign_keys = ON;

  CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
  );

  CREATE TABLE IF NOT EXISTS sessions (
    token_hash TEXT PRIMARY KEY,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
  );

  DROP TABLE IF EXISTS activity;

  CREATE TABLE IF NOT EXISTS samples (
    at    INTEGER PRIMARY KEY,
    cpu   REAL NOT NULL,
    mem   REAL NOT NULL,
    disk  REAL NOT NULL,
    load  REAL NOT NULL
  );
";

pub fn open(path: &std::path::Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    conn.execute_batch(SCHEMA)?;
    Ok(conn)
}

pub fn db() -> MutexGuard<'static, Connection> {
    static DB: OnceLock<Mutex<Connection>> = OnceLock::new();
    DB.get_or_init(|| {
        let path = config().data_dir.join("balai.sqlite");
        let conn = open(&path).unwrap_or_else(|e| {
            eprintln!("Cannot open the database {}: {e}", path.display());
            std::process::exit(1);
        });
        Mutex::new(conn)
    })
    .lock()
    .unwrap_or_else(|e| e.into_inner())
}

pub fn get_setting(key: &str) -> Option<String> {
    db().query_row("SELECT value FROM settings WHERE key = ?", [key], |r| r.get(0)).optional().ok().flatten()
}

pub fn set_setting(key: &str, value: &str) {
    let _ = db().execute(
        "INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, value],
    );
}

pub fn delete_setting(key: &str) {
    let _ = db().execute("DELETE FROM settings WHERE key = ?", [key]);
}

pub fn prune() {
    let day = 86_400_000;
    let conn = db();
    let _ = conn.execute("DELETE FROM samples WHERE at < ?", [now_ms() - KEEP_SAMPLES_DAYS * day]);
    let _ = conn.execute("DELETE FROM sessions WHERE expires_at < ?", [now_ms()]);
}
