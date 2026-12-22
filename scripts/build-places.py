#!/usr/bin/env python3
"""Writes data/places.tsv, the offline gazetteer, from Natural Earth populated places and airports.

Usage: build-places.py <directory with the Natural Earth GeoJSON files>
Columns: name, ascii name, ISO country code, country, region, longitude, latitude, population, kind
"""
import json
import pathlib
import sys

src = pathlib.Path(sys.argv[1])
out = pathlib.Path(__file__).resolve().parent.parent / "data" / "places.tsv"
rows = []
for f in json.loads((src / "ne_10m_populated_places_simple.geojson").read_text("utf-8"))["features"]:
    p = f["properties"]
    lon, lat = f["geometry"]["coordinates"][:2]
    rows.append((p["name"], p["nameascii"], p["iso_a2"], p["adm0name"], p["adm1name"] or "", lon, lat, max(p["pop_max"] or 0, 0), "city"))
for f in json.loads((src / "ne_10m_airports.geojson").read_text("utf-8"))["features"]:
    p = f["properties"]
    code = p.get("iata_code") or ""
    if len(code) == 3 and f["geometry"]:
        lon, lat = f["geometry"]["coordinates"][:2]
        rows.append((p["name"], code, "", "", "", lon, lat, 0, "airport"))
clean = lambda v: f"{v:.4f}" if isinstance(v, float) else str(v).replace("\t", " ").strip()
rows.sort(key=lambda r: (-r[7], r[0]))
out.write_text("".join("\t".join(map(clean, r)) + "\n" for r in rows), "utf-8")
print(f"{len(rows)} places, {out.stat().st_size} bytes")
