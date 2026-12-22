#!/bin/sh
# Builds the desktop app and its installers for the system this runs on.
# The results are in apps/desktop/src-tauri/target/release/bundle.
set -eu
cd "$(dirname "$0")/.."
pnpm install --frozen-lockfile
pnpm --dir apps/web build
cd apps/desktop
exec pnpm dlx @tauri-apps/cli@2.13.1 build "$@"
