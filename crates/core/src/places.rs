//! The offline gazetteer: about 8,000 cities and airports from Natural Earth (public domain).

use schemars::JsonSchema;
use serde::Serialize;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Place {
    pub name: String,
    pub country: String,
    /// ISO 3166-1 alpha-2, empty if not known.
    pub country_code: String,
    pub region: String,
    pub lon: f64,
    pub lat: f64,
    pub population: u64,
    /// `city` or `airport`.
    pub kind: String,
    /// IATA code of an airport.
    pub code: Option<String>,
}

struct Entry {
    place: Place,
    folded: String,
}

static PLACES: LazyLock<Vec<Entry>> = LazyLock::new(|| {
    let mut all: Vec<Entry> = include_str!("../../../data/places.tsv").lines().filter_map(parse).collect();
    // Stations the platform reports on but Natural Earth does not list.
    for (name, lon, lat) in [("Kaub", 7.7650, 50.0850), ("Emmerich am Rhein", 6.2448, 51.8286), ("Maxau", 8.3057, 49.0390)] {
        let line = format!("{name}\t{name}\tDE\tGermany\t\t{lon}\t{lat}\t0\tcity");
        all.extend(parse(&line));
    }
    all
});

fn parse(line: &str) -> Option<Entry> {
    let c: Vec<&str> = line.split('\t').collect();
    let [name, ascii, iso, country, region, lon, lat, population, kind] = c[..] else { return None };
    let airport = kind == "airport";
    Some(Entry {
        folded: format!("{}|{}", fold(name), fold(ascii)),
        place: Place {
            name: name.into(),
            country: country.into(),
            country_code: iso.into(),
            region: region.into(),
            lon: lon.parse().ok()?,
            lat: lat.parse().ok()?,
            population: population.parse().ok()?,
            kind: kind.into(),
            code: airport.then(|| ascii.to_owned()),
        },
    })
}

/// Lower case without the accents of European languages.
fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .flat_map(|c| {
            let t = match c {
                'ä' | 'à' | 'á' | 'â' | 'ã' | 'å' | 'ā' | 'ą' => "a",
                'ö' | 'ò' | 'ó' | 'ô' | 'õ' | 'ø' | 'ō' => "o",
                'ü' | 'ù' | 'ú' | 'û' | 'ū' => "u",
                'é' | 'è' | 'ê' | 'ë' | 'ē' | 'ę' | 'ě' => "e",
                'í' | 'ì' | 'î' | 'ï' | 'ī' | 'ı' => "i",
                'ß' => "ss",
                'ç' | 'ć' | 'č' => "c",
                'ñ' | 'ń' => "n",
                'ś' | 'š' | 'ş' => "s",
                'ž' | 'ź' | 'ż' => "z",
                'ł' => "l",
                _ => return vec![c],
            };
            t.chars().collect()
        })
        .collect()
}

/// Common German names whose spelling differs from the local or English one.
const GERMAN: [(&str, &str); 24] = [
    ("koln", "cologne"),
    ("munchen", "munich"),
    ("wien", "vienna"),
    ("prag", "prague"),
    ("warschau", "warsaw"),
    ("mailand", "milan"),
    ("rom", "rome"),
    ("venedig", "venice"),
    ("florenz", "florence"),
    ("neapel", "naples"),
    ("lissabon", "lisbon"),
    ("kopenhagen", "copenhagen"),
    ("moskau", "moscow"),
    ("kiew", "kyiv"),
    ("bukarest", "bucharest"),
    ("athen", "athens"),
    ("brussel", "brussels"),
    ("genf", "geneva"),
    ("zurich", "zurich"),
    ("tokio", "tokyo"),
    ("peking", "beijing"),
    ("kairo", "cairo"),
    ("singapur", "singapore"),
    ("nurnberg", "nurnberg"),
];

/// Best matches first: exact names before beginnings before parts, larger places before smaller.
pub fn find(query: &str, limit: usize) -> Vec<Place> {
    let (query, country) = query.split_once(',').map_or((query, None), |(q, c)| (q, Some(fold(c.trim()))));
    let q = fold(query.trim());
    if q.is_empty() {
        return vec![];
    }
    let alias = GERMAN.iter().find(|(de, _)| *de == q).map(|(_, en)| *en);
    let score = |e: &Entry| {
        e.folded
            .split('|')
            .map(|n| {
                if n == q || Some(n) == alias {
                    3
                } else if n.starts_with(&q) {
                    2
                } else if n.contains(&q) {
                    1
                } else {
                    0
                }
            })
            .max()
            .unwrap_or(0)
    };
    let in_country =
        |e: &Entry| country.as_ref().is_none_or(|c| fold(&e.place.country).starts_with(c) || fold(&e.place.country_code) == *c);
    let mut hits: Vec<_> = PLACES.iter().filter(|e| in_country(e)).map(|e| (score(e), e)).filter(|(s, _)| *s > 0).collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.place.population.cmp(&a.1.place.population)));
    hits.into_iter().take(limit).map(|(_, e)| e.place.clone()).collect()
}

/// Airports by IATA code, for drawing routes.
/// Every place, the largest first.
pub fn all() -> Vec<Place> {
    let mut all: Vec<_> = PLACES.iter().map(|e| e.place.clone()).collect();
    all.sort_by_key(|p| std::cmp::Reverse(p.population));
    all
}

pub fn airport(code: &str) -> Option<Place> {
    PLACES.iter().map(|e| &e.place).find(|p| p.code.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(code))).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_found_in_either_language_without_accents() {
        for q in ["Köln", "Cologne", "koln", "KÖLN, Germany", "köln, de"] {
            assert_eq!(find(q, 1)[0].name, "Cologne", "{q}");
        }
        assert_eq!(find("Oslo", 5)[0].country, "Norway");
        assert_eq!(find("Kaub", 1)[0].country_code, "DE");
        assert_eq!(airport("osl").unwrap().kind, "airport");
        assert!(find("  ", 5).is_empty() && find("Xyzzyville", 5).is_empty());
    }
}
