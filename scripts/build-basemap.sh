#!/usr/bin/env bash
# Builds the bundled offline world basemap (PMTiles) from Natural Earth (public domain).
#
#   pip install tippecanoe           # provides the tippecanoe binary
#   scripts/build-basemap.sh [cache-dir]
#
# Output: apps/web/public/basemap/world.pmtiles
set -euo pipefail

# Pinned to an exact commit so the output is reproducible.
NE_COMMIT="${NE_COMMIT:-ca96624a56bd078437bca8184e78163e5039ad19}"
BASE="https://raw.githubusercontent.com/nvkelso/natural-earth-vector/${NE_COMMIT}/geojson"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CACHE="${1:-$ROOT/.cache/natural-earth}"
OUT="$ROOT/apps/web/public/basemap/world.pmtiles"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$CACHE" "$(dirname "$OUT")"

LAYERS=$(python3 "$ROOT/scripts/basemap_layers.py" --list)
for f in $LAYERS; do
  [ -s "$CACHE/$f.geojson" ] || curl -fsS --retry 3 -o "$CACHE/$f.geojson" "$BASE/$f.geojson"
done

# One tippecanoe run over one feature stream: each feature carries its own layer and zoom range.
python3 "$ROOT/scripts/basemap_layers.py" "$CACHE" > "$WORK/world.geojsonl"
tippecanoe -q -f -o "$OUT" -Z0 -z6 -r1 -S 6 -P \
  --no-feature-limit --no-tile-size-limit --detect-shared-borders \
  -n "God's Eye Atlas world" -A "Natural Earth" "$WORK/world.geojsonl"
test -s "$OUT"
ls -l "$OUT"
