# Security

## Supported versions

Only the latest version gets security fixes. Update with **Settings → Install update**.

## Reporting a vulnerability

Please don't open a public issue. Report it privately through [GitHub security advisories](https://github.com/toscani-tenekeu/balai/security/advisories/new).

Include the version, the steps to reproduce and the impact. You'll get an answer within a few days, and credit in the release notes if you want it.

## Design notes

- Balai runs as root and can remove files and packages. Every destructive action asks for confirmation, and files and packages the system needs can't be removed.
- One password, hashed. Sessions are kept on the server.
- System commands run with explicit argument lists, never through a shell.
- Use HTTPS when Balai is reachable from the Internet (see the README).
