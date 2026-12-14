#!/usr/bin/env bash
# Balai installer: downloads the Balai binary for this server, checks it, and runs
# `balai install`, which sets everything up. Run it again to update or repair an install;
# it also moves an older Bun-based install (/opt/balai) to the single binary.
#   curl -fsSL https://raw.githubusercontent.com/toscani-tenekeu/balai/main/install.sh | sudo bash
# Options (environment):
#   BALAI_HOST=0.0.0.0     address to listen on (an existing install keeps its own)
#   BALAI_PORT=7070        port to listen on (an existing install keeps its own)
#   BALAI_URL=https://...  public address, if Balai is behind a domain name
#   BALAI_DATA=/var/lib/balai   where the database lives
#   BALAI_VERSION=v1.0.0   install this release instead of the latest
#   BALAI_BINARY=/path     install this binary instead of downloading one
#   BALAI_SKIP_PACKAGES=1  do not install the small system tools Balai uses
set -euo pipefail

REPO="${BALAI_REPO:-toscani-tenekeu/balai}"

say() { printf '\033[1;34m==>\033[0m %s\n' "$*"; }
die() { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }

[ "$(uname -s)" = Linux ] || die "Balai runs on Linux servers only."
[ "$(id -u)" -eq 0 ] || die "run this as root (sudo)."
case "$(uname -m)" in
  x86_64|amd64) ARCH=x86_64 ;;
  aarch64|arm64) ARCH=aarch64 ;;
  *) die "this server's processor ($(uname -m)) is not supported. Balai runs on x86_64 and arm64." ;;
esac

tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT
if [ -n "${BALAI_BINARY:-}" ]; then
  cp "$BALAI_BINARY" "$tmp"
else
  if [ -n "${BALAI_VERSION:-}" ]; then
    url="https://github.com/$REPO/releases/download/$BALAI_VERSION/balai-$ARCH-linux"
  else
    url="https://github.com/$REPO/releases/latest/download/balai-$ARCH-linux"
  fi
  if command -v curl >/dev/null 2>&1; then get() { curl -fsSL --retry 3 "$@"; }
  elif command -v wget >/dev/null 2>&1; then get() { if [ "$1" = -o ]; then wget -qO "$2" "$3"; else wget -qO- "$1"; fi; }
  else die "curl or wget is needed to download Balai."; fi
  say "Downloading $url"
  get -o "$tmp" "$url" || die "download failed."
  sum="$(get "$url.sha256" | awk '{print $1}')" || die "could not download the checksum."
  [ -n "$sum" ] && [ "$sum" = "$(sha256sum "$tmp" | awk '{print $1}')" ] || die "the download does not match its checksum. Try again."
fi
chmod 755 "$tmp"
"$tmp" version >/dev/null || die "the downloaded binary does not run on this server."
"$tmp" install
