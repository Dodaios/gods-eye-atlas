#!/bin/sh
# Proves that `--offline` means what it says. The server and the browser run in a network namespace
# whose only interface is the loopback one, and every connection the server tries is written down.
#
#   tests/offline.sh [folder of an installation to copy] [folder for pictures]
#
# Needs Linux, strace, a build of the server (ATLAS, default target/debug/atlas) and of the web app.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
if [ "${1:-}" != --inside ]; then
  exec unshare --user --map-root-user --net "$0" --inside "${1:-}" "${2:-}"
fi
ip link set lo up
work=$(mktemp -d)
mkdir "$work/data"
[ -z "$2" ] || cp -R "$2/." "$work/data"
rm -f "$work/data/atlas.lock"
ATLAS_DATA_DIR="$work/data" ATLAS_LOG=warn strace -f -qq -e trace=connect,sendto,sendmsg -o "$work/calls" \
  "${ATLAS:-$here/../target/debug/atlas}" serve --offline --addr 127.0.0.1:18799 --web-dir "$here/../apps/web/dist" &
server=$!
# `strace` ends together with the program it watches.
trap 'pkill -TERM -P $server || true; wait $server || true; rm -rf "$work"' EXIT
for _ in $(seq 100); do
  "${ATLAS:-$here/../target/debug/atlas}" health --addr 127.0.0.1:18799 2> /dev/null && break
  sleep 0.1
done
(cd "$here" && node offline.mjs http://127.0.0.1:18799 ${3:+"$3"})
# Longer than the shortest interval of the scheduler, which looks every second.
sleep 5
# A model server on this machine may be asked for. Anything else counts, a local proxy too.
if grep -E 'sin6?_addr|sin_port' "$work/calls" | grep -vE 'htons\((11434|8080|1234)\).*("127\.0\.0\.1"|"::1")'; then
  echo "the server tried to reach the addresses above" >&2
  exit 1
fi
echo "the server tried no connection to another computer; all calls:"
cut -d' ' -f2- "$work/calls" | sort | uniq -c
