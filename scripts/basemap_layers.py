"""Turns Natural Earth GeoJSON into one newline-delimited stream with per-feature tippecanoe hints."""
import json
import sys

# (layer, source file, minzoom, maxzoom, {output attribute: source attribute})
AREAS = [
    ("bathy", "ne_10m_bathymetry_K_200", 0, 5, {}),
    ("bathy", "ne_10m_bathymetry_I_2000", 0, 5, {}),
    ("bathy", "ne_10m_bathymetry_G_4000", 0, 5, {}),
    ("land", "ne_50m_land", 0, 2, {}),
    ("land", "ne_10m_land", 3, 6, {}),
    ("countries", "ne_10m_admin_0_countries", 0, 6, {"iso": "ADM0_A3", "name_en": "NAME_EN", "name_de": "NAME_DE"}),
    ("ice", "ne_50m_glaciated_areas", 0, 6, {}),
    ("lakes", "ne_50m_lakes", 0, 2, {}),
    ("lakes", "ne_10m_lakes", 3, 6, {"rank": "scalerank"}),
    ("rivers", "ne_10m_rivers_lake_centerlines", 2, 6, {"name": "name", "rank": "scalerank"}),
    ("admin1", "ne_10m_admin_1_states_provinces_lines", 3, 6, {}),
    ("borders", "ne_10m_admin_0_boundary_lines_land", 0, 6, {}),
    ("disputed", "ne_50m_admin_0_boundary_lines_disputed_areas", 0, 6, {}),
]
DEPTHS = {"ne_10m_bathymetry_K_200": 200, "ne_10m_bathymetry_I_2000": 2000, "ne_10m_bathymetry_G_4000": 4000}
POINT_SOURCES = ["ne_10m_populated_places_simple", "ne_10m_geography_marine_polys"]


def load(cache, name):
    with open(f"{cache}/{name}.geojson", encoding="utf-8") as handle:
        return json.load(handle)["features"]


def emit(layer, geometry, properties, minzoom, maxzoom):
    if geometry is None:
        return
    hints = {"layer": layer, "minzoom": minzoom, "maxzoom": maxzoom}
    feature = {"type": "Feature", "tippecanoe": hints, "properties": properties, "geometry": geometry}
    sys.stdout.write(json.dumps(feature, ensure_ascii=False, separators=(",", ":")) + "\n")


def clamp(value, low, high):
    return max(low, min(high, int(value)))


def largest_ring_center(geometry):
    """A label point for a marine polygon: the mean of the largest outer ring's vertices."""
    polygons = [geometry["coordinates"]] if geometry["type"] == "Polygon" else geometry["coordinates"]
    ring = max((p[0] for p in polygons), key=len)
    return [sum(c[0] for c in ring) / len(ring), sum(c[1] for c in ring) / len(ring)]


def main(cache):
    for layer, source, low, high, attributes in AREAS:
        for feature in load(cache, source):
            props = {out: feature["properties"].get(src) for out, src in attributes.items()}
            if source in DEPTHS:
                props["depth"] = DEPTHS[source]
            minzoom = low
            if layer == "rivers":
                minzoom = clamp((feature["properties"].get("scalerank") or 0) / 1.5, low, high)
            emit(layer, feature["geometry"], props, minzoom, high)

    # Labels are gated by Natural Earth's own ranks, so they appear in cartographic order.
    for feature in load(cache, "ne_10m_admin_0_countries"):
        p = feature["properties"]
        emit("country_labels", {"type": "Point", "coordinates": [p["LABEL_X"], p["LABEL_Y"]]},
             {"name_en": p["NAME_EN"], "name_de": p["NAME_DE"], "rank": p["LABELRANK"], "iso": p["ADM0_A3"]},
             clamp(p["MIN_LABEL"] - 1, 0, 6), 6)
    for feature in load(cache, "ne_10m_populated_places_simple"):
        p = feature["properties"]
        emit("places", feature["geometry"],
             {"name": p["name"], "rank": p["scalerank"], "capital": 1 if p["adm0cap"] else 0, "pop": int(p["pop_max"] or 0)},
             clamp(p["min_zoom"], 1, 6), 6)
    for feature in load(cache, "ne_10m_geography_marine_polys"):
        p = feature["properties"]
        name = p.get("name_en") or p.get("name")
        if name:
            emit("marine", {"type": "Point", "coordinates": largest_ring_center(feature["geometry"])},
                 {"name_en": name.title() if name.isupper() else name, "name_de": p.get("name_de") or name, "rank": p.get("scalerank") or 0},
                 clamp(p.get("scalerank") or 0, 0, 6), 6)


if __name__ == "__main__":
    if sys.argv[1] == "--list":
        print("\n".join(sorted({a[1] for a in AREAS} | set(POINT_SOURCES))))
    else:
        main(sys.argv[1])
