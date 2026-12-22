//! Positions of the places in DWD's UV index file, which names them without coordinates.
//!
//! Table taken from `wetterdienst` (MIT, earthobservations developers), which matched each name to
//! a DWD station of the same city; Bonn is a GeoNames position. They mark the place, not the exact
//! point the forecast was computed for.

/// `(name as written by DWD, longitude, latitude)`
#[rustfmt::skip]
pub const PLACES: &[(&str, f64, f64)] = &[
    ("Arkona", 13.4344, 54.6791),
    ("Berlin", 13.402, 52.4676),
    ("Bonn", 7.09549, 50.73438),
    ("Bremen", 8.7981, 53.0451),
    ("Cottbus", 14.3168, 51.7759),
    ("Dresden", 13.7543, 51.1278),
    ("Düsseldorf", 6.7686, 51.296),
    ("Frankfurt/Main", 8.5213, 50.0259),
    ("Freiburg", 7.8343, 48.0232),
    ("Großer Arber", 13.1338, 49.1129),
    ("Hahn", 7.2645, 49.9463),
    ("Hamburg", 9.9881, 53.6332),
    ("Hannover", 9.6779, 52.4644),
    ("Kahler Asten", 8.4891, 51.1803),
    ("Kassel", 9.4424, 51.2963),
    ("Kiel", 10.1424, 54.3776),
    ("Konstanz", 9.1307, 47.6952),
    ("Leipzig", 12.4462, 51.3151),
    ("List auf Sylt", 8.4125, 55.011),
    ("Magdeburg", 11.5827, 52.1029),
    ("Marienleuchte", 11.2411, 54.4937),
    ("München", 11.5429, 48.1632),
    ("Neubrandenburg", 13.1914, 53.5468),
    ("Norderney", 7.1519, 53.7123),
    ("Nürnberg", 11.0549, 49.503),
    ("Osnabrück", 8.0534, 52.2553),
    ("Regensburg", 12.1019, 49.0425),
    ("Rostock", 12.0808, 54.1803),
    ("Sankt Peter-Ording", 8.6031, 54.3279),
    ("Seehausen", 11.7297, 52.8911),
    ("Stuttgart", 9.2, 48.8281),
    ("Ulm", 9.9524, 48.3837),
    ("Waren", 12.6654, 53.5196),
    ("Weimar", 11.3076, 50.9751),
    ("Weinbiet", 8.1212, 49.3758),
    ("Wernigerode", 10.7686, 51.8454),
    ("Würzburg", 9.9576, 49.7704),
    ("Zugspitze", 10.9848, 47.421),
];
