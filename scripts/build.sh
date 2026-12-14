#!/usr/bin/env bash
# Builds a release binary: the web interface first (Bun and Vite), then one static musl
# binary with the interface inside. Usage: scripts/build.sh [x86_64|aarch64]
# (default: this machine). Fails if the size budget is broken.
set -euo pipefail
cd "$(dirname "$0")/.."

arch="${1:-$(uname -m)}"
case "$arch" in
  x86_64|amd64) arch=x86_64 ;;
  aarch64|arm64) arch=aarch64 ;;
  *) echo "unsupported architecture: $arch" >&2; exit 1 ;;
esac

(cd web && bun install --frozen-lockfile >/dev/null && bun run build)
cargo build --release --locked --target "$arch-unknown-linux-musl"

mkdir -p dist
out="dist/balai-$arch-linux"
cp "target/$arch-unknown-linux-musl/release/balai" "$out"
(cd dist && sha256sum "balai-$arch-linux" > "balai-$arch-linux.sha256")
size=$(stat -c %s "$out")
echo "binary: $((size / 1024)) KB"
if [ "$size" -gt $((12 * 1024 * 1024)) ]; then
  echo "binary is over the 12 MB budget" >&2
  exit 1
fi
