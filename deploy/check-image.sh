#!/bin/sh
# Checks the image gods-eye-atlas the way deploy/compose.yaml runs it: start, accounts, refusals,
# restart, backup, and restoring into an empty volume. Needs docker and curl; cleans up after itself.
set -eu
cd "$(dirname "$0")"
export ATLAS_PORT="${ATLAS_PORT:-18787}"
export ATLAS_PUBLIC_URL="http://localhost:$ATLAS_PORT"
url="http://127.0.0.1:$ATLAS_PORT/api/v1"
first="atlas-check-$$"
second="atlas-check-$$-restored"
work=$(mktemp -d)
password="correct horse battery $$"

compose() {
  docker compose -p "$@"
}
cleanup() {
  compose "$first" down --volumes --timeout 5 > /dev/null 2>&1 || true
  compose "$second" down --volumes --timeout 5 > /dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT

say() {
  printf 'ok  %s\n' "$1"
}
fail() {
  printf 'FAILED  %s\n' "$1" >&2
  compose "$first" logs --tail 40 >&2 || true
  compose "$second" logs --tail 40 >&2 || true
  exit 1
}
# status <expected> <what> <curl arguments…>
status() {
  expected=$1 what=$2
  shift 2
  got=$(curl -s -o "$work/answer" -w '%{http_code}' "$@")
  [ "$got" = "$expected" ] || fail "$what: expected $expected, got $got: $(head -c 300 "$work/answer")"
  say "$what ($got)"
}
sign_in() {
  status 200 "$1" -c "$work/cookies" -H "Origin: $ATLAS_PUBLIC_URL" -H 'Content-Type: application/json' \
    -d "{\"name\":\"ada\",\"password\":\"$password\"}" "$url/session"
}

compose "$first" up --detach --no-build --wait --wait-timeout 60 > /dev/null 2>&1 || fail "the container did not become healthy"
container=$(compose "$first" ps --quiet atlas)
say "healthy according to 'atlas health'"
docker inspect "$container" --format '{{.HostConfig.ReadonlyRootfs}} {{.HostConfig.CapDrop}} {{.Config.User}}' | grep -qx 'true \[ALL\] 65532:65532' ||
  fail "read-only file system, no capabilities, ordinary user"
docker top "$container" -eo pid,uid,comm | grep -Eq '^ *[0-9]+ +65532 +atlas' || fail "the process does not run as uid 65532"
say "runs as uid 65532 on a read-only file system without capabilities"

status 200 "the page is served" "http://127.0.0.1:$ATLAS_PORT/"
grep -q '<div id="root">' "$work/answer" || fail "this is not the web application"
status 401 "sources without a session are refused" "$url/sources"
status 401 "boards without a session are refused" "$url/boards"
status 401 "MCP without a key is refused" -X POST "http://127.0.0.1:$ATLAS_PORT/mcp"

printf '%s\n' "$password" | compose "$first" exec -T atlas /app/atlas users add ada --role admin > /dev/null || fail "first administrator"
say "first administrator created"
status 403 "a wrong password is refused" -H "Origin: $ATLAS_PUBLIC_URL" -H 'Content-Type: application/json' \
  -d '{"name":"ada","password":"wrong wrong wrong"}' "$url/session"
sign_in "signed in"
status 200 "sources with a session" -b "$work/cookies" "$url/sources"
status 403 "a request from another website is refused" -b "$work/cookies" -H 'Origin: https://elsewhere.example' \
  -H 'Content-Type: application/json' -d '{"title":"x","description":""}' "$url/boards"
status 200 "a board is created" -b "$work/cookies" -H "Origin: $ATLAS_PUBLIC_URL" -H 'Content-Type: application/json' \
  -d '{"title":"Survives everything","description":""}' "$url/boards"

compose "$first" restart > /dev/null 2>&1
compose "$first" up --detach --no-build --wait --wait-timeout 60 > /dev/null 2>&1 || fail "did not come back after a restart"
status 200 "the session survives a restart" -b "$work/cookies" "$url/boards"
grep -q 'Survives everything' "$work/answer" || fail "the board is gone after a restart"
say "the board survives a restart"

backup=$(compose "$first" exec -T atlas /app/atlas backup) || fail "backup"
docker cp -q "$container:$backup" "$work/backup.db" || fail "the backup $backup cannot be copied"
chmod 644 "$work/backup.db" && chmod 755 "$work"
say "backup taken while the server runs: $backup"
compose "$first" stop > /dev/null 2>&1

compose "$second" run --rm --no-deps -T --volume "$work:/backup:ro" atlas restore /backup/backup.db || fail "restore into an empty volume"
compose "$second" up --detach --no-build --wait --wait-timeout 60 > /dev/null 2>&1 || fail "the restored server did not become healthy"
sign_in "the same account signs in to the restored server"
status 200 "boards of the restored server" -b "$work/cookies" "$url/boards"
grep -q 'Survives everything' "$work/answer" || fail "the board is not in the restored server"
say "the board is in the restored server"
echo "The image works."
