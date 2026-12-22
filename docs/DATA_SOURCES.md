# Data sources and their licences

## Connected

All were asked for real on 22 December 2026 and delivered.

| Source | What | Licence and attribution | Asked every | Status |
|---|---|---|---|---|
| USGS Earthquake Hazards Program | Earthquakes worldwide: all of the last day, from magnitude 2.5 for 30 days | Public domain. "Earthquake data courtesy of the U.S. Geological Survey" | 1 min | PILOT, live |
| PEGELONLINE (WSV) | Levels of about 740 gauges on German waterways; 31 days of history for Kaub, Köln, Maxau, Emmerich, Dresden | Data licence Germany – Zero – 2.0 | 5 min | PILOT, live |
| PEGELONLINE forecasts (BfG) | Short-range forecast (two to four days) and 14-day outlook with P10 and P90 | as above | 30 min | PILOT, live |
| Avinor | Arrivals and departures at Oslo Airport | Free with "Flight data from Avinor", linked to avinor.no; ask Avinor before heavy use | 3 min | PILOT, live |
| Deutscher Wetterdienst | UV index for 38 places, three days | CC BY 4.0. "Source: Deutscher Wetterdienst" | 1 h | PILOT, live |
| NOAA GFS on AWS Open Data | Temperature, wind, pressure, precipitation worldwide on a 1° grid | Public domain; NOAA is named | 30 min, fetched when a run appears | READY, live |
| Sentinel-2 on AWS Open Data | Satellite scenes of selected waters, water comparison | "Contains modified Copernicus Sentinel data [year]" | 6 h | READY, live |
| NASA EONET | Wildfires, storms, volcanoes, icebergs | NASA open data; EONET is named | 1 h | READY, live; `data/examples/nasa-eonet.manifest.json`, to be approved under Integrations |
| Natural Earth | Base map, 7,342 cities, 878 airports | Public domain | never, it is part of the program | FOUNDATION |

The exact terms, coverage, limits and policy of each source are in its descriptor (`connectors/*/src`),
and the program shows them under *Data sources*.

### What to know about them

- **PEGELONLINE** publishes unchecked raw values. Levels count from each gauge's own zero point, so
  two gauges cannot be compared. In the short-range forecast the provider calls later values
  "estimates"; the time is kept in `estimate_from`. A range is published only with the outlook.
- **USGS** revises magnitudes and depths for days. The Atlas keeps each version.
- **Avinor** gives no status for some flights. The Atlas says "not published" and never "on time".
- **DWD UV index**: zero is a value. The days count from the day of the file.
- **Sentinel-2**: the water comparison counts pixels of the provider's automatic classification. It
  names the part of the area that both scenes show clearly.

## Considered, not connected

Nothing here is used. "Not checked" means that nobody in this project has read the current terms.

| Source | Status | Why |
|---|---|---|
| MET Norway (api.met.no) | EXPANSION | Free with identification in the user agent; needs a contact address of the operator |
| DWD warnings, GDACS, Copernicus EMS | EXPANSION | Official alerts; terms not checked |
| OpenAQ | REQUIRES_CREDENTIALS | Air quality; needs a free key |
| EMSC | REQUIRES_REVIEW | Second earthquake source; terms not checked |
| OpenSky Network, AIS services | DISABLED | Positions of single aircraft and ships could be used to follow people |
| Public webcams | DISABLED | Not compatible with the limits of this project |
| Google Earth Engine, commercial imagery | LINK_ONLY | Accounts, costs or terms that forbid storing |

A source is not added because it can be reached. It needs terms that allow the use, a name for the
attribution and a sensible interval. See [CONNECTORS.md](CONNECTORS.md).

## Data in this repository

Small excerpts of real responses serve as test data. Each folder `tests/fixtures` says where they come
from. The table of DWD places is taken from
[wetterdienst](https://github.com/earthobservations/wetterdienst) (MIT). Invented data is marked as
simulated everywhere it appears.
