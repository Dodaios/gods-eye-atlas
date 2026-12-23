# Data sources and their licences

## Connected

Except for OpenSky, all were asked for real on 22 or 23 December 2026 and delivered. From which distance each
is shown is in [ZOOM.md](ZOOM.md).

| Source | What | Licence and attribution | Asked every | Status |
|---|---|---|---|---|
| USGS Earthquake Hazards Program | Earthquakes worldwide: all of the last day, from magnitude 2.5 for 30 days | Public domain. "Earthquake data courtesy of the U.S. Geological Survey" | 1 min | PILOT, live |
| PEGELONLINE (WSV) | Levels of about 740 gauges on German waterways; 31 days of history for Kaub, Köln, Maxau, Emmerich, Dresden | Data licence Germany – Zero – 2.0 | 5 min | PILOT, live |
| PEGELONLINE forecasts (BfG) | Short-range forecast (two to four days) and 14-day outlook with P10 and P90 | as above | 30 min | PILOT, live |
| Avinor | Arrivals and departures at Oslo Airport | Free with "Flight data from Avinor", linked to avinor.no; ask Avinor before heavy use | 3 min | PILOT, live |
| Deutscher Wetterdienst | UV index for 38 places, three days | CC BY 4.0. "Source: Deutscher Wetterdienst" | 1 h | PILOT, live |
| NOAA GFS on AWS Open Data | Temperature, wind, pressure, precipitation worldwide on a 1° grid | Public domain; NOAA is named | 30 min, fetched when a run appears | READY, live |
| Sentinel-2 on AWS Open Data | Satellite scenes of selected waters, water comparison | "Contains modified Copernicus Sentinel data [year]" | 6 h | READY, live |
| NASA EONET | Wildfires, storms, volcanoes, icebergs | NASA open data; EONET is named | 1 h | READY, live; needs no code of its own (`data/examples/nasa-eonet.manifest.json`) |
| adsb.lol | Aircraft within 460 km of the middle of the map | ODbL 1.0. "Aircraft: adsb.lol (ODbL)" | while somebody looks, at most every 45 s and 450 times a day | READY, live |
| The OpenSky Network | Aircraft worldwide | Own terms: private and non-profit use is free, live products and automated services need a licence. "Aircraft: The OpenSky Network" | 15 min | **REQUIRES_REVIEW, never seen live**: it refuses the data centre this was built in |
| NOAA Aviation Weather Center | Weather at about 5,300 airports | Public domain (NWS) | 10 min | PILOT, live |
| NOAA National Data Buoy Center | Waves, water and wind at about 800 buoys and coastal stations | Public domain (NWS) | 15 min | PILOT, live |
| NOAA Space Weather Prediction Center | Chance of an aurora, whole Earth | Public domain (NWS) | 10 min | PILOT, live |
| NASA FIRMS | About 14,000 fires of the last 30 hours, seen by the satellite NOAA-20 | Open sharing; "We acknowledge the use of data from NASA's Fire Information for Resource Management System (FIRMS)" | 1 h | PILOT, live |
| Sensor.Community | Fine dust at about 8,000 places | DbCL 1.0 for the contents | 15 min | PILOT, live; not on the public website, because no licence for the database as a whole was found |
| U.S. Geological Survey, Water Data | Levels and discharge of rivers in the United States | Public domain | while somebody looks, at most 100 times a day | PILOT, live |
| GDACS (United Nations, European Commission) | Disasters worldwide in three levels | Terms allow the use without warranty and say nothing about passing on, so exports and the public website do not get it | 15 min | PILOT, live |
| U.S. National Weather Service | Warnings in the United States | "open data, free to use for any purpose" | 5 min | PILOT, live |
| Deutscher Wetterdienst, warnings | Warnings in Germany | CC BY 4.0. "Source: Deutscher Wetterdienst", areas © GeoBasis-DE / BKG 2021 | 5 min | PILOT, live |
| Fintraffic, Digitraffic | 809 road weather cameras in Finland | CC BY 4.0. "Source: Fintraffic / digitraffic.fi, license CC 4.0 BY" | list 6 h, picture on a click | PILOT, live |
| Caltrans | About 3,460 highway cameras in California | Files are "available for integration into your application"; public domain unless stated otherwise | as above | PILOT, live |
| Land Transport Authority, Singapore | 8 cameras (there were about 90 until June 2026) | Singapore Open Data Licence 1.0 | as above | PILOT, live |
| Transport for London | About 800 cameras | Licence based on OGL 2.0. "Powered by TfL Open Data", with Ordnance Survey and Geomni | as above | **REQUIRES_REVIEW**, live; the page with the terms refuses programs and was read in excerpts only |
| New York City DOT | About 980 cameras | **All rights reserved**; other use needs the agency's permission | as above | **REQUIRES_REVIEW**, live |
| OpenFreeMap | Streets, buildings and names from zoom 7 | "OpenFreeMap © OpenMapTiles Data from OpenStreetMap" (ODbL) | for the places looked at, kept 30 days | live |
| NASA GIBS | Satellite picture of the day | No fees and no access constraints; "Imagery: NASA GIBS / ESDIS" | when chosen, for the places looked at | live |
| Natural Earth | Base map, 7,342 cities, 878 airports | Public domain | never, it is part of the program | FOUNDATION |

The exact terms, coverage, limits and policy of each source are in its descriptor (`connectors/*/src`),
and the program shows them under *Data sources*.

The pages with the terms of NASA FIRMS, OpenSky and Transport for London refuse programs, so they are known here
from excerpts of a search engine only. All others were read at their source.

### What waits for a decision

`REQUIRES_REVIEW` means that a source is off until somebody has read its conditions and switched it on, in the
list *In view* or under *Data sources*. New York City sent a cease-and-desist letter to a website that let people take
pictures of themselves with its cameras ([report](https://www.techdirt.com/tag/nyc-dot/)). Looking at a camera for yourself is
what the city offers on [its own map](https://webcams.nyctmc.org/map); whoever publishes or sells something with
them has to ask NYC DOT first.

### What to know about them

- **PEGELONLINE** publishes unchecked raw values. Levels count from each gauge's own zero point, so
  two gauges cannot be compared. In the short-range forecast the provider calls later values
  "estimates"; the time is kept in `estimate_from`. A range is published only with the outlook.
- **USGS** revises magnitudes and depths for days. The Atlas keeps each version.
- **Avinor** gives no status for some flights. The Atlas says "not published" and never "on time".
- **DWD UV index**: zero is a value. The days count from the day of the file.
- **Aircraft**: volunteers receive them, so there are gaps over oceans, deserts and poor countries. Nothing
  about them is stored, and they have no names (see [SECURITY.md](../SECURITY.md)).
- **NASA FIRMS** sees heat, not flames: steel works and gas flares are among it, and clouds hide fires.
- **Sensor.Community** sensors are cheap and not calibrated; damp air makes them read too much. Their position
  is rounded to about a kilometre here, because they hang on private homes.
- **USGS water data** without a key answers a few questions an hour. The old service `waterservices.usgs.gov` is
  being switched off and is not used.
- **US warnings** often name zones instead of an outline. The shapes are loaded little by little, the most severe
  first, so after a start it takes up to two hours until every warning has its area.
- **No source here is a warning system.**
- **Sentinel-2**: the water comparison counts pixels of the provider's automatic classification. It
  names the part of the area that both scenes show clearly.

## Considered, not connected

Nothing here is used. "Not checked" means that nobody in this project has read the current terms.

| Source | Status | Why |
|---|---|---|
| MET Norway (api.met.no) | EXPANSION | Free with identification in the user agent; needs a contact address of the operator |
| Copernicus EMS | EXPANSION | Official maps of disasters; terms not checked |
| OpenAQ | REQUIRES_CREDENTIALS | Air quality; needs a free key |
| EMSC | REQUIRES_REVIEW | Second earthquake source; terms not checked |
| Ships (AIS) | REQUIRES_CREDENTIALS | No worldwide source without a key was found; single ships could be used to follow people |
| Lightning (Blitzortung) | DISABLED | Forbids reuse |
| 511NY | REQUIRES_CREDENTIALS | Official cameras of New York State; needs a free key |
| Cameras of British Columbia, Hong Kong, New South Wales, Norway | EXPANSION | Official lists exist; terms not read |
| Private and unsecured webcams | DISABLED | Never |
| Google Earth Engine, commercial imagery | LINK_ONLY | Accounts, costs or terms that forbid storing |

A source is not added because it can be reached. It needs terms that allow the use, a name for the
attribution and a sensible interval. See [CONNECTORS.md](CONNECTORS.md).

## Data in this repository

Small excerpts of real responses serve as test data. Each folder `tests/fixtures` says where they come
from. The table of DWD places is taken from
[wetterdienst](https://github.com/earthobservations/wetterdienst) (MIT). Invented data is marked as
simulated everywhere it appears.
