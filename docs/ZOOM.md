# What you see from how far away

All layers are on from the start. The closer you look, the more there is. The same list, with the names of
your installation, is on the map under *What you see*; a click on a distance goes there.

| Distance | Zoom | New here | More of what was there |
|---|---|---|---|
| **World** | 0 | Countries and seas, temperature, aircraft in the air, earthquakes from magnitude 4.5, orange and red disaster alerts, natural events, the strongest fires (150 MW and more) | |
| **Continent** | 3 | Regions and large cities, ocean buoys, warnings in the United States from *severe*, airport activity; from 4 also warnings in Germany, water levels, UV index | Earthquakes from 2.5, green disaster alerts, fires from 30 MW |
| **Country** | 5 | Airport weather, water-level forecasts, satellite scenes; from 6 also aircraft with flight numbers | All earthquakes, all warnings in the United States, from 6 all fires |
| **Region** | 7 | Main roads, towns, parks, air quality; from 8 also official cameras and river gauges of the United States | |
| **City** | 9 | Smaller roads, runways, names of waters | Marks that were counted together come apart |
| **Street** | 13 | Buildings and street names, single cameras with their picture | |

Under *Weather model* there are also precipitation, wind and the chance of an aurora, and *Satellite picture*
shows the Earth as a weather satellite saw it yesterday.

## Every layer

`From` is the zoom at which a layer begins. A few layers begin with strong values only.

| Layer | From | Smallest value shown | Asked for |
|---|---|---|---|
| Aircraft in the air | 0 | | whole Earth, every 15 minutes, **off until you have read the conditions of OpenSky** |
| Earthquakes | 0 | 4.5, from zoom 3 2.5, from 5 all | whole Earth, every minute |
| Disaster alerts | 0 | orange, from zoom 3 all | whole Earth |
| Natural events | 0 | | whole Earth, every hour |
| Active fires | 0 | 150 MW, from zoom 3 30 MW, from 6 all | whole Earth |
| Ocean buoys | 3 | | whole Earth |
| Weather warnings, United States | 3 | severe, from zoom 5 all | whole country |
| Airport activity | 3 | | Oslo |
| Weather warnings, Germany | 4 | | whole country |
| Water levels | 4 | | German waterways |
| UV index | 4 | | 38 places of the German Weather Service |
| Airport weather | 5 | | whole Earth |
| Water-level forecasts | 5 | | four places on the Rhine and the Elbe |
| Satellite scenes | 5 | | chosen waters |
| Aircraft with flight numbers | 6 | | 460 km around the middle of the map, while somebody looks |
| Air quality | 7 | | whole Earth |
| California highway cameras | 8 | | list every six hours, picture on a click |
| Finnish road cameras | 8 | | as above |
| London cameras | 8 | | as above, **off until you have read the conditions of Transport for London** |
| New York City cameras | 8 | | as above, **off until you have read the conditions of the city** |
| Singapore cameras | 8 | | as above |
| River gauges (USA) | 8 | | the place looked at |

Three sources wait for you, because their providers have not given everybody a general permission or because this
project could not read their page. Where one of them has something to show, the list *In view* says so, with a
button that shows the conditions and switches it on.

Two layers are filled for the place looked at, because their providers allow only a few hundred questions a
day. The program asks once for everybody who looks at the same place, never while nobody looks, and stops for
the day when the agreed number is reached. *Aircraft in the air* steps back as soon as the exact report about
a place is there.

A test compares this table with the program (`crates/core/tests/near.rs`).
