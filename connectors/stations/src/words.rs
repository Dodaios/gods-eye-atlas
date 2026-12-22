//! Plain words for the codes of aviation weather reports (WMO manual on codes, table 4678).

/// Weather that is common enough to have its own words. Anything else keeps its code.
pub(crate) fn weather(code: &str) -> &str {
    match code {
        "-DZ" => "light drizzle",
        "DZ" => "drizzle",
        "+DZ" => "heavy drizzle",
        "-RA" => "light rain",
        "RA" => "rain",
        "+RA" => "heavy rain",
        "-SN" => "light snow",
        "SN" => "snow",
        "+SN" => "heavy snow",
        "-SHRA" => "light rain showers",
        "SHRA" => "rain showers",
        "+SHRA" => "heavy rain showers",
        "-SHSN" => "light snow showers",
        "SHSN" => "snow showers",
        "+SHSN" => "heavy snow showers",
        "VCSH" => "showers nearby",
        "TS" => "thunderstorm",
        "VCTS" => "thunderstorm nearby",
        "-TSRA" => "thunderstorm with light rain",
        "TSRA" => "thunderstorm with rain",
        "+TSRA" => "thunderstorm with heavy rain",
        "-FZDZ" => "light freezing drizzle",
        "FZDZ" => "freezing drizzle",
        "-FZRA" => "light freezing rain",
        "FZRA" => "freezing rain",
        "+FZRA" => "heavy freezing rain",
        "-PL" | "PL" => "ice pellets",
        "GR" => "hail",
        "GS" => "small hail",
        "-SG" | "SG" => "snow grains",
        "IC" => "ice crystals",
        "UP" => "unknown precipitation",
        "FG" => "fog",
        "FZFG" => "freezing fog",
        "BCFG" => "patches of fog",
        "MIFG" => "shallow fog",
        "PRFG" => "fog in parts",
        "VCFG" => "fog nearby",
        "BR" => "mist",
        "HZ" => "haze",
        "FU" => "smoke",
        "DU" => "dust",
        "SA" => "sand",
        "VA" => "volcanic ash",
        "DRSN" => "drifting snow",
        "BLSN" => "blowing snow",
        "DRSA" | "DRDU" => "drifting sand",
        "BLSA" | "BLDU" => "blowing sand",
        "SS" => "sandstorm",
        "DS" => "dust storm",
        "SQ" => "squalls",
        "FC" => "funnel cloud",
        other => other,
    }
}

/// How much each cover hides, with its words.
pub(crate) fn sky(code: &str) -> Option<(u8, &'static str)> {
    Some(match code {
        "FEW" => (1, "few clouds"),
        "SCT" => (2, "scattered clouds"),
        "BKN" => (3, "broken clouds"),
        "OVC" => (4, "overcast"),
        "OVX" => (5, "sky not visible"),
        _ => return None,
    })
}

/// The different ways of saying that there are no clouds to report.
pub(crate) fn no_clouds(code: &str) -> Option<&'static str> {
    Some(match code {
        "SKC" => "clear sky",
        "CLR" | "NCD" => "no clouds detected",
        "NSC" | "CAVOK" => "no significant clouds",
        _ => return None,
    })
}
