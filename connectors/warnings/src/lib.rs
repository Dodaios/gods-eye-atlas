//! Official warnings and disaster alerts from three providers:
//!
//! - [`GdacsAlerts`]: disasters worldwide, rated by the United Nations and the European Commission
//! - [`UsWeatherAlerts`]: warnings of the U.S. National Weather Service
//! - [`DwdWarnings`]: warnings of the German Weather Service
//!
//! None of them replaces a warning system: each reaches the map minutes after it was issued.

mod dwd;
mod gdacs;
mod nws;
mod shape;

pub use dwd::DwdWarnings;
pub use gdacs::GdacsAlerts;
pub use nws::UsWeatherAlerts;

use atlas_connector::domain::*;

/// First of all limitations, for every source here.
const NO_WARNING_SYSTEM: &str = "This is no warning system: follow the authorities and do not rely on this map.";
const LONGEST_TITLE: usize = 90;
const LONGEST_LIST: usize = 160;
const LONGEST_SUMMARY: usize = 700;

/// The four levels of the Common Alerting Protocol. `Unknown` is not a level.
fn severity(word: &str) -> Option<f64> {
    match word {
        "Minor" => Some(1.0),
        "Moderate" => Some(2.0),
        "Severe" => Some(3.0),
        "Extreme" => Some(4.0),
        _ => None,
    }
}

/// Yellow, orange and red as in Meteoalarm; violet for the highest of four levels as the German
/// Weather Service has it.
fn warning_style() -> LayerStyle {
    LayerStyle {
        color: "#ffd84a".into(),
        shape: "triangle".into(),
        radius_by_value: vec![],
        color_by_value: vec![(1.0, "#ffd84a".into()), (2.0, "#ff9a3c".into()), (3.0, "#f0483e".into()), (4.0, "#b45cd6".into())],
    }
}

/// Text from outside in one line, without control characters, cut between two words.
fn tidy(text: &str, longest: usize) -> String {
    let clean = text.replace(|c: char| c.is_control(), " ").split_whitespace().collect::<Vec<_>>().join(" ");
    let Some((cut, _)) = clean.char_indices().nth(longest) else { return clean };
    let end = clean[..cut].rfind(' ').unwrap_or(cut);
    format!("{} …", clean[..end].trim_end_matches([',', ';', '.']))
}

/// As many names as fit, and how many more there are.
fn names<'a>(all: impl Iterator<Item = &'a str>, longest: usize) -> Option<String> {
    let all: Vec<String> = all.map(|n| tidy(n, longest)).filter(|n| !n.is_empty()).collect();
    let mut length = 0;
    let fit = all.iter().take_while(|n| {
        length += n.chars().count() + 2;
        length <= longest + 2
    });
    let fit = fit.count().max(1);
    match all.len() {
        0 => None,
        n if n <= fit => Some(all.join(", ")),
        n => Some(format!("{} and {} more", all[..fit].join(", "), n - fit)),
    }
}

/// A page of the provider, if it is one.
fn page(url: Option<String>) -> Option<String> {
    url.filter(|u| u.starts_with("https://"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_texts_are_cut_between_words_and_long_lists_are_counted() {
        assert_eq!(tidy("  One\n\ttwo\u{0}three ", 90), "One two three");
        assert_eq!(tidy("Snow, ice and wind", 7), "Snow …");
        assert_eq!(tidy("Überschwemmungsgefahr", 4), "Über …");
        assert_eq!(names("Aruba, Bolivia, , Peru".split(','), 90).unwrap(), "Aruba, Bolivia, Peru");
        assert_eq!(names("Aruba, Bolivia, , Peru".split(','), 14).unwrap(), "Aruba, Bolivia and 1 more");
        assert_eq!(names(" , ".split(','), 90), None);
    }
}
