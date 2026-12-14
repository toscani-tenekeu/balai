# Contributing to Balai

Thanks for helping. Small, focused pull requests are the easiest to review.

## Before you start

- Open an issue first for anything bigger than a bug fix, so we can agree on the approach.
- One change per pull request. Link the issue with `Closes #N`.

## Development

Balai is one Rust program (`src/`) with a SolidJS interface (`web/`) embedded in it.
You need Rust (stable) and [Bun](https://bun.sh).

```sh
(cd web && bun install && bun run build)   # build the interface once; the binary embeds web/dist
BALAI_DATA=./data cargo run -- serve       # API and interface on http://127.0.0.1:7070
(cd web && bun run dev)                    # interface with hot reload, proxying /api to :7070
```

Before opening a pull request, make sure these pass (CI runs them on x86-64 and ARM64):

```sh
(cd web && bun run build)
cargo clippy --all-targets -- -D warnings
cargo test
```

## Releases

Every change merged to `main` that passes CI is released automatically: a minor
version when its title starts with Add, New or feat, a patch otherwise. To release
a given version (a major one, for example), set it in `Cargo.toml` and `Cargo.lock`
and add its section to `CHANGELOG.md`.

## Rules for changes

- Every action that changes the server must ask for confirmation and say what it will do.
- Run system commands with an explicit argument list, never through a shell.
- Keep Balai focused on cleaning and keeping a Linux server tidy.
- Keep the interface small: plain CSS and the shared components in `web/src/components/ui.tsx`.
- Keep user-facing text short and plain.

## Pull requests

- Describe what changed and how you tested it.
- Screenshots help for interface changes.
