# Changelog

## 1.0.0

Balai is now one program written in Rust, with its interface in SolidJS built into it.
Every feature, setting and page of 0.6 is kept, with the same database.

- One static binary for x86-64 and ARM64: the server, the interface, the installer
  (`balai install`) and the command line (`balai passwd`, `balai version`). Bun, Node
  and building on the server are no longer needed.
- Updates come from GitHub releases: Balai downloads the binary for its processor,
  checks its SHA-256 checksum and restarts. Each release is built and published by CI.
- The interface loads faster: about 32 KB gzipped on first load.
- Data now lives in `/var/lib/balai` (set `BALAI_DATA` to choose another folder).

**Upgrading from 0.x:** run the install script once more. It keeps the service's port,
address and public URL, moves the database from `/opt/balai/data` to `/var/lib/balai`
and restarts Balai. The old updater in Settings cannot make this move by itself.
`/opt/balai` can be removed afterwards.

```bash
curl -fsSL https://raw.githubusercontent.com/toscani-tenekeu/balai/main/install.sh | sudo bash
```
