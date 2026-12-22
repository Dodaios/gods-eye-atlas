Excerpts of real answers, recorded on 22 December 2026. Entries were left out, and of the entries that
remain the fields named here; nothing was changed. The tests that need a cancelled, damaged or
restated entry build it from these.

**GDACS**, https://www.gdacs.org, 15:36 UTC. Icons, the list of affected countries, the HTML text and the
bounding boxes were removed.

- `gdacs-current.json`: six of the 100 events of `…/geteventlist/EVENTS4APP`
- `gdacs-serious.json`: four of the seven events of `…/geteventlist/latest?alertlevel=Orange;Red`

**U.S. National Weather Service**, https://api.weather.gov, 15:28 to 15:40 UTC, open data.

- `nws-active.json`: seven of the 798 alerts of `/alerts/active?status=actual`, without their long texts,
  codes, references and parameters: five to show, one replaced by a stronger warning, one too weak
- `nws-zone-NMZ415.json`, `nws-zone-PKZ036.json`: the answers of `/zones/forecast/…`, with every 60th and
  every 120th point of the outlines, without small islands and most properties

**Deutscher Wetterdienst**, https://opendata.dwd.de/weather/alerts/cap/COMMUNEUNION_DWD_STAT/, 15:37 UTC,
CC BY 4.0, areas © GeoBasis-DE / BKG 2021 (data modified). Three of the 21 files in
`Z_CAP_C_EDZW_LATEST_PVW_STATUS_PREMIUMDWD_COMMUNEUNION_EN.zip`, each with four of its municipalities and
every 9th point of its outlines. The tests pack them into an archive again.

- `dwd-fog.xml`: one outline
- `dwd-snow.xml`: one outline with a hole, starts the next day
- `dwd-frost.xml`: two outlines
