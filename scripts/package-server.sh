#!/bin/sh
# Packs the server, the MCP server and the web application into one archive for the system this
# runs on: scripts/package-server.sh <folder>. Expects apps/web/dist to be built.
set -eu
cd "$(dirname "$0")/.."
out=${1:?usage: scripts/package-server.sh <folder>}
test -f apps/web/dist/index.html || {
  echo "apps/web/dist is missing; run pnpm --dir apps/web build first" >&2
  exit 1
}
built=${CARGO_TARGET_DIR:-target}/release
cargo build --release --locked -p atlas -p atlas-mcp
version=$(cargo pkgid -p atlas | sed 's/.*[#@]//')
target=$(rustc -vV | sed -n 's/^host: //p')
name="gods-eye-atlas-server-$version-$target"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/$name" "$out"
for program in atlas atlas-mcp; do
  for file in "$built/$program" "$built/$program.exe"; do
    if [ -f "$file" ]; then cp "$file" "$stage/$name/"; fi
  done
done
cp LICENSE "$stage/$name/"
cp -R apps/web/dist "$stage/$name/web"
tar -C "$stage" -czf "$out/$name.tar.gz" "$name"
echo "$out/$name.tar.gz"
