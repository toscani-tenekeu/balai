import { Database } from 'bun:sqlite'
import { join } from 'node:path'
import { config } from './config.ts'

export const db = new Database(join(config.dataDir, 'balai.sqlite'), { create: true, strict: true })

db.exec(`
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
`)

const getStmt = db.query<{ value: string }, [string]>('SELECT value FROM settings WHERE key = ?')
const setStmt = db.query(
  'INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value',
)

export function getSetting(key: string): string | null {
  return getStmt.get(key)?.value ?? null
}

export function setSetting(key: string, value: string) {
  setStmt.run(key, value)
}

export function deleteSetting(key: string) {
  db.query('DELETE FROM settings WHERE key = ?').run(key)
}

export function prune() {
  const day = 86_400_000
  db.query('DELETE FROM samples WHERE at < ?').run(Date.now() - config.keepSamplesDays * day)
  db.query('DELETE FROM sessions WHERE expires_at < ?').run(Date.now())
}
