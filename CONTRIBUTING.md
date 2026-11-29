# Contributing to Balai

Thanks for helping. Small, focused pull requests are the easiest to review.

## Before you start

- Open an issue first for anything bigger than a bug fix, so we can agree on the approach.
- One change per pull request. Link the issue with `Closes #N`.

## Development

```sh
bun install && (cd web && bun install)
bun run build          # build the interface once
bun run dev:server     # API on http://127.0.0.1:7070
bun run dev:web        # interface with hot reload
```

Before opening a pull request, make sure `bun run build` passes.

## Rules for changes

- Every action that changes the server must ask for confirmation and say what it will do.
- Run system commands with an explicit argument list, never through a shell.
- Keep Balai focused on cleaning and keeping a Linux server tidy.
- Use shadcn-vue components (add them with the CLI; don't hand-edit generated ones).
- Keep user-facing text short and plain.

## Pull requests

- Describe what changed and how you tested it.
- Screenshots help for interface changes.
