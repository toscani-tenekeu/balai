<div align="center">

<img src="docs/logo.svg" alt="Balai logo" width="88" height="88">

# Balai

**Clean your Linux server and free up disk space.**

A small web panel that shows what fills your server and removes it safely.<br>
No agents, no accounts, no outside services.

[![Release](https://img.shields.io/github/v/release/toscani-tenekeu/balai?style=flat-square&color=171717)](https://github.com/toscani-tenekeu/balai/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/toscani-tenekeu/balai/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/toscani-tenekeu/balai/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue?style=flat-square)](LICENSE)
[![Linux](https://img.shields.io/badge/linux-14%20distributions-FCC624?style=flat-square&logo=linux&logoColor=black)](#requirements)
[![Rust](https://img.shields.io/badge/built%20with-rust-000000?style=flat-square&logo=rust&logoColor=white)](src)
[![SolidJS](https://img.shields.io/badge/solidjs-1-2C4F7C?style=flat-square&logo=solid&logoColor=white)](web)

[Install](#install) · [Features](#features) · [Updating](#updating) · [Contributing](CONTRIBUTING.md) · [Report a bug](https://github.com/toscani-tenekeu/balai/issues/new/choose)

<img src="docs/overview.png" alt="Balai overview: memory, swap and disks, health checks and usage over time" width="900">

</div>

---

## Why

Servers fill up without anyone noticing: package caches, old kernels, logs that never rotate, Docker leftovers, old website releases and forgotten archives. When the disk is full, websites, mail and databases stop. Cleaning by hand means knowing a dozen commands and hoping you don't delete something a site still uses.

Balai does it from the browser. It shows what takes space and whether each file is still used, frees it safely, and keeps the packages up to date and tidy.

On [KmerHosting](https://kmerhosting.com) LXC hosting, Balai can be preinstalled when you set up your server.

## Features

Balai has three sections, in tabs along the top.

| Section | What you get |
| --- | --- |
| **Overview** | Memory, swap and every disk at a glance, a memory and disk chart for the last hour, day or week, and checks that matter for space and memory: full disks, too many files, low memory, heavy swap and space held by deleted files. |
| **Packages** | Available updates with security updates marked, how much they download, how much space they take once installed, how long they should take on this server and how much free disk space is left afterwards. Each update is marked safe, to check first (major version, restarts a running service, needs a restart) or blocked (held, or would remove other packages), with the reasons. Install one or all of them, and uninstall packages you no longer use. |
| **Storage** | **Files**: find files by extension, size or age anywhere, such as every `.zip` or everything over 250 MB, and see whether each one is used: live on a website (with its address, the pages that link to it and how often it was requested), in an old release, in a project and its git state, a copy of a live file, open in a program, or not used anywhere. **Cleanup**: the package cache, unused packages and old kernels, the journal, old logs, temporary files, crash reports, snap revisions, Docker leftovers, old website releases, developer caches and more, each showing what it frees, with an optional weekly run. |

<div align="center">
<img src="docs/cleanup.png" alt="Balai Storage, Cleanup: what can be removed and how much it frees" width="900">
</div>

Actions sit right on each row, and every action that changes the server asks for
confirmation and says what it will do. Long work (searches, cleanups, package updates) runs as a task: the **Tasks** menu shows its progress, steps and
output, and a task can be cancelled at once, stopping every program it started. Package
installs are the exception and run to the end, as stopping them halfway can break packages. Files and packages the operating system
needs are shown but cannot be removed. Balai also updates itself from **Settings**.

## Requirements

- A 64-bit Linux server (x86-64 or ARM64)
- Root access
- One of: Debian, Ubuntu, Linux Mint, RHEL, Rocky Linux, AlmaLinux, CentOS Stream, Fedora, Oracle Linux, Amazon Linux 2023, openSUSE, Arch Linux, Manjaro or Alpine Linux

Balai works with each system's own tools: apt, dnf or yum, zypper, pacman or apk
for packages, and systemd or OpenRC for services. A few things depend on the
system:

- Updates are marked as security fixes on Debian, Ubuntu and the Red Hat family.
- Arch and Manjaro install all updates together, as they require.
- Uninstalling a package together with its settings is offered where the package manager can do it (apt, pacman, apk).

## Install

```bash
curl -fsSL https://raw.githubusercontent.com/toscani-tenekeu/balai/main/install.sh | sudo bash
```

Balai is a single program with the interface inside. The script downloads the
binary for your processor from the [latest release](https://github.com/toscani-tenekeu/balai/releases/latest),
checks its checksum and runs `balai install`, which installs the few system tools
Balai reads from with your distribution's package manager, copies itself to
`/usr/local/bin/balai` and starts it as a systemd service (OpenRC on Alpine).
Nothing else is downloaded or built on the server. When it finishes it prints two
things:

```
Setup link:      http://203.0.113.10:7070/setup?token=…
Admin password:  …
```

Open the setup link once to choose your own password. If you would rather keep
the generated password, sign in with it; the link stops working either way.

The same information is kept in `/var/lib/balai/first-run.txt` until setup is
done. Running the script again updates or repairs an install and keeps its
settings and data.

### Settings

Pass these as environment variables to `install.sh`:

| Variable              | Default          | Meaning                                       |
| --------------------- | ---------------- | --------------------------------------------- |
| `BALAI_HOST`          | `0.0.0.0`        | Address to listen on                          |
| `BALAI_PORT`          | `7070`           | Port to listen on                             |
| `BALAI_URL`           | none             | Public address, used to print the setup link  |
| `BALAI_DATA`          | `/var/lib/balai` | Where the database lives                      |
| `BALAI_VERSION`       | latest           | Install a given release, such as `v1.0.0`     |
| `BALAI_SKIP_PACKAGES` | none             | Set to `1` to skip installing system tools    |

An existing install keeps its own host, port, address and data folder unless you
pass new ones.

## Using a domain name

Balai works with just the server's IP address, but then your password travels
over plain HTTP. A domain name with HTTPS is recommended. Make Balai listen
locally and put a web server in front of it:

```bash
curl -fsSL https://raw.githubusercontent.com/toscani-tenekeu/balai/main/install.sh \
  | sudo BALAI_HOST=127.0.0.1 BALAI_URL=https://balai.example.com bash
```

```nginx
server {
    server_name balai.example.com;

    location / {
        proxy_pass http://127.0.0.1:7070;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_read_timeout 300s;
    }
}
```

Then get a certificate, for example with `sudo certbot --nginx -d balai.example.com`.

## Updating

Open **Settings** and choose **Check for updates**, then **Install update**. Balai
downloads the new release for your processor, checks its checksum, swaps it in and
restarts. If anything fails, it stays on the version it had. Running `install.sh`
again does the same from the command line.

Turn on **Install updates automatically** to have this done every six hours.

### Upgrading from 0.x

Versions before 1.0 were a git checkout in `/opt/balai` run by Bun. Version 1.0 is
one binary, so their built-in updater cannot move to it (it reports that the
update could not be built and stays on the old version). Run the install script
once more instead:

```bash
curl -fsSL https://raw.githubusercontent.com/toscani-tenekeu/balai/main/install.sh | sudo bash
```

It keeps the port, address and public URL of the old service, moves the database
from `/opt/balai/data` to `/var/lib/balai` (passwords, sessions, settings and
usage history are kept), points the service at `/usr/local/bin/balai` and
restarts it. `/opt/balai` is then no longer used and can be removed, along with
Bun if nothing else needs it. Updates from **Settings** work again from there.

## Day to day

```bash
systemctl status balai            # is it running (rc-service balai status on Alpine)
journalctl -u balai -f            # logs (/var/log/balai.log on Alpine)
sudo balai passwd                 # reset a forgotten password
balai version                     # which version is installed
```

## Uninstall

```bash
sudo systemctl disable --now balai
sudo rm /etc/systemd/system/balai.service
sudo rm -rf /usr/local/bin/balai /var/lib/balai
```

On Alpine: `rc-update del balai && rc-service balai stop && rm /etc/init.d/balai`, then remove the same files.

## How it is built

- **Server, installer and command line**: one [Rust](https://www.rust-lang.org) program (`src/`), built as a static musl binary for x86-64 and ARM64. SQLite is built in.
- **Interface**: [SolidJS](https://www.solidjs.com) with plain CSS (`web/`), built with Vite and embedded in the binary, about 32 KB gzipped on first load.
- **Data**: one SQLite file in `/var/lib/balai`, holding the password hash, sessions, settings and usage readings (7 days). The format is the same as in 0.x.

System commands are always started with an explicit argument list and never
through a shell.

### Development

You need Rust (stable) and [Bun](https://bun.sh).

```bash
(cd web && bun install && bun run build)   # build the interface once (the binary embeds it)
BALAI_DATA=./data cargo run -- serve       # API and interface on http://127.0.0.1:7070
(cd web && bun run dev)                    # interface with hot reload, proxying /api
cargo clippy --all-targets -- -D warnings && cargo test
scripts/build.sh                           # release binary in dist/ (needs musl-tools)
```

Every change merged to `main` that passes CI is released automatically with its
binaries (see `.github/workflows/release.yml`).

## Contributing

Issues and pull requests are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first, and report security issues privately as described in [SECURITY.md](SECURITY.md).

## License

Balai is free software under the [MIT License](LICENSE).

© 2026 Toscani Tenekeu
