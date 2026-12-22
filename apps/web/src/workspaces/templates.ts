/** Starting points for a manifest. The addresses are placeholders that belong to nobody. */
export const WEB_SOURCE = {
  id: "my-weather-stations",
  name: "My weather stations",
  provider: "Name of the provider",
  license: { name: "CC BY 4.0", attribution: "Name of the provider", url: "https://creativecommons.org/licenses/by/4.0/" },
  format: "json",
  request: { url: "https://data.example.org/stations.json", interval_secs: 900 },
  mapping: {
    items: "/stations",
    key: "/id",
    title: "/name",
    longitude: "/lon",
    latitude: "/lat",
    time: { from: "/observed_at" },
    value: { from: "/temperature", unit: "°C" },
  },
  kind: "weather",
  layer: { title: "My weather stations", style: { color: "#8fb8de", shape: "circle" } },
  policy: {
    classification: "private",
    retention_days: 90,
    redistribute: false,
    ai_local: true,
    ai_external: false,
    export: true,
    public_web: false,
  },
};

export const FILE_SOURCE = {
  id: "my-geojson-file",
  name: "My GeoJSON file",
  provider: "Imported file",
  license: { name: "Own data", attribution: "Own data" },
  format: "geojson",
  // A newer version of the file replaces the older one.
  complete: true,
  mapping: { key: "/id", title: "/properties/name", time: { from: "/properties/date" } },
  kind: "custom",
  layer: { title: "My GeoJSON file", style: { color: "#c9b458", shape: "diamond" } },
};
