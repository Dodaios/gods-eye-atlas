//! Checks an answer against the evidence without a model.
//!
//! Every number, date and time in the answer must occur in a tool result, at least as precisely as
//! it is printed, and the sentence must cite that result. This finds invented and altered values.
//! It cannot tell whether the words around a correct value are right.

use crate::Evidence;
use regex::{Captures, Regex};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::ops::Range;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Every value occurs in a cited result.
    Supported,
    /// Values occur in the evidence, but the sentence does not cite the result they are from; or
    /// the answer cites nothing at all.
    Uncited,
    /// A cited result does not exist.
    UnknownCitations,
    /// At least one value occurs in no result.
    UnsupportedNumbers,
    /// No tool returned anything, so there was nothing to check against.
    NoEvidence,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Verification {
    pub cited: Vec<String>,
    pub unknown_citations: Vec<String>,
    pub uncited_claim_numbers: Vec<String>,
    pub unsupported_numbers: Vec<String>,
    /// Values that come from the question or the application's context and not from a result.
    pub given_numbers: Vec<String>,
    pub verdict: Verdict,
}

/// `given` is what the model was told besides the evidence: the question and the application's
/// context.
pub fn verify_answer(answer: &str, evidence: &[Evidence], given: &str) -> Verification {
    let known: Vec<_> = evidence.iter().map(|e| (e.id.as_str(), Facts::of(e))).collect();
    let given = Facts::of_text(given);
    let mut v = Verification {
        cited: vec![],
        unknown_citations: vec![],
        uncited_claim_numbers: vec![],
        unsupported_numbers: vec![],
        given_numbers: vec![],
        verdict: Verdict::NoEvidence,
    };
    // Citations of an introduction ("According to [E1]:") cover the list that follows it.
    let mut introduction: Vec<String> = Vec::new();
    for line in answer.lines() {
        let sentences = sentences(line);
        if line.trim().is_empty() {
            introduction.clear();
        }
        for (i, sentence) in sentences.iter().enumerate() {
            // A citation also covers the sentences before it in the same paragraph.
            let citations = sentences[i..].iter().map(|s| &s.citations).find(|c| !c.is_empty()).unwrap_or(&introduction);
            for claim in &sentence.claims {
                if let What::Number { word: Some(word), .. } = &claim.what
                    && known.iter().any(|(id, facts)| id.eq_ignore_ascii_case(word) || facts.mention(word))
                {
                    continue; // An identifier, which needs no citation of its own, or "E1" without brackets.
                }
                let in_result = |only_cited: bool| {
                    let cited = |id: &str| citations.iter().any(|c| c == id);
                    known.iter().any(|(id, facts)| (!only_cited || cited(id)) && facts.support(claim, sentence.falling))
                };
                let list = if in_result(true) {
                    continue;
                } else if in_result(false) {
                    &mut v.uncited_claim_numbers
                } else if given.support(claim, sentence.falling) {
                    &mut v.given_numbers
                } else {
                    &mut v.unsupported_numbers
                };
                push_new(list, &claim.text);
            }
            for id in &sentence.citations {
                let list = if known.iter().any(|k| k.0 == id) { &mut v.cited } else { &mut v.unknown_citations };
                push_new(list, id);
            }
        }
        if line.trim_end().trim_end_matches('*').ends_with(':') {
            introduction = sentences.into_iter().flat_map(|s| s.citations).collect();
        }
    }
    v.verdict = if !v.unsupported_numbers.is_empty() {
        Verdict::UnsupportedNumbers
    } else if !v.unknown_citations.is_empty() {
        Verdict::UnknownCitations
    } else if evidence.is_empty() {
        Verdict::NoEvidence
    } else if v.cited.is_empty() || !v.uncited_claim_numbers.is_empty() {
        Verdict::Uncited
    } else {
        Verdict::Supported
    };
    v
}

fn push_new(list: &mut Vec<String>, item: &str) {
    if !list.iter().any(|i| i == item) {
        list.push(item.to_owned());
    }
}

struct Sentence {
    claims: Vec<Claim>,
    citations: Vec<String>,
    /// The words express a negative value ("fell by", "° W"), so the sign may be missing.
    falling: bool,
}

/// A value as it is written in a text.
struct Claim {
    text: String,
    what: What,
}

enum What {
    Number {
        /// Possible values with the size of the last printed digit: `1.234` may be either 1.234 or,
        /// in German, 1234.
        readings: Vec<(f64, f64)>,
        unit: Option<Unit>,
        negative: bool,
        /// The surrounding word if the digits are part of one, such as a flight or road number.
        word: Option<String>,
    },
    /// Year if given, month, day. Several if the order is ambiguous.
    Date(Vec<(Option<u32>, u32, u32)>),
    /// Minutes since midnight. Several if a UTC offset is given.
    Time(Vec<u32>),
}

fn sentences(line: &str) -> Vec<Sentence> {
    static END: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r#"[.!?][*_"”)]*(?:\s*{CITATION})*\s+"#)).expect("valid pattern"));
    let (claims, citations) = scan(line);
    let is_end = |m: &regex::Match| {
        let inside_a_value = claims.iter().any(|(at, _)| at.contains(&m.start()));
        !inside_a_value && !line[m.end()..].starts_with(|c: char| c.is_lowercase() || c.is_ascii_digit())
    };
    let ends: Vec<_> = END.find_iter(line).filter(is_end).map(|m| m.end()).chain([line.len()]).collect();
    let mut claims = claims.into_iter().peekable();
    let mut citations = citations.into_iter().peekable();
    let mut start = 0;
    let mut sentence = |end| {
        let text = line[start..end].to_lowercase();
        start = end;
        Sentence {
            claims: std::iter::from_fn(|| claims.next_if(|(at, _)| at.start < end)).map(|(_, claim)| claim).collect(),
            citations: std::iter::from_fn(|| citations.next_if(|(at, _)| at.start < end)).map(|(_, id)| id).collect(),
            falling: FALLING.iter().any(|w| text.contains(w)),
        }
    };
    ends.into_iter().map(&mut sentence).collect()
}

const FALLING: [&str; 26] = [
    "fell",
    "fall",
    "drop",
    "decreas",
    "declin",
    "lower",
    "below",
    "down",
    "minus",
    "sank",
    "sink",
    "gesunken",
    "gefallen",
    "fiel",
    "weniger",
    "niedriger",
    "unter",
    "abgenommen",
    "rückgang",
    "°w",
    "° w",
    "°s",
    "° s",
    "west",
    "south",
    "süd",
];

const CITATION: &str = r"\[\s*[Ee]\d+(?:\s*[,;]\s*[Ee]\d+)*\s*\]";

static VALUE: LazyLock<Regex> = LazyLock::new(|| {
    let month = r"(?:Jan(?:uary|uar)?|Feb(?:ruary|ruar)?|March|Mar|März|Apr(?:il)?|May|Mai|June|Juni|Jun|July|Juli|Jul|Aug(?:ust)?|Sept(?:ember)?|Sep|October|Oct|Oktober|Okt|Nov(?:ember)?|December|Dec|Dezember|Dez)\b\.?";
    let half = r"(?:\s?(?P<half>[AaPp])\.?[Mm]\b\.?)";
    Regex::new(&format!(
        r"(?x)
          (?P<cite>{CITATION})
        | https?://[^\s)\]]+ | \b(?:UTC|GMT)\s?[+-]\d\d?(?::\d\d)?
        | (?P<y1>\d{{4}})-(?P<m1>\d\d)-(?P<d1>\d\d)
          (?:[T\ ](?P<h1>\d\d):(?P<min1>\d\d)(?::\d\d(?:\.\d+)?)?(?:Z|(?P<offset>[+-]\d\d:\d\d))?)?
        | (?P<d2>\d\d?)(?P<sep>[./])(?P<m2>\d\d?)[./](?P<y2>\d{{4}})\b
        | (?P<d3>\d\d?)(?:\.|st|nd|rd|th)?\s(?:of\s)?(?P<month3>{month})(?:,?\s(?P<y3>\d{{4}})\b)?
        | \b(?P<month4>{month})\s(?P<d4>\d\d?)(?:st|nd|rd|th)?\b(?:,?\s(?P<y4>\d{{4}})\b)?
        | (?P<h5>\d\d?):(?P<min5>\d\d)(?::\d\d)?{half}?
        | (?P<h7>\d\d?)\.(?P<min7>\d\d)\sUhr\b
        | (?P<h6>\d\d?)(?:\s?(?:Uhr|o'clock)\b|(?:\s?(?P<half6>[AaPp])\.?[Mm]\b\.?))
        | (?P<number>\d+(?:[.,'’\u{{a0}}\u{{202f}}\u{{2009}}]\d+)*)"
    ))
    .expect("valid pattern")
});

type Found<T> = Vec<(Range<usize>, T)>;

/// Finds all values and citations of one line.
fn scan(line: &str) -> (Found<Claim>, Found<String>) {
    let (mut claims, mut citations) = (Vec::new(), Vec::new());
    let mut from = 0;
    while let Some(c) = VALUE.captures_at(line, from) {
        let whole = c.get(0).expect("group 0 always exists");
        from = whole.end();
        if let Some(cite) = c.name("cite") {
            let ids = cite.as_str().split(|ch: char| !ch.is_ascii_alphanumeric()).filter(|s| !s.is_empty());
            citations.extend(ids.map(|id| (whole.range(), id.to_uppercase())));
        } else if let Some(month) = c.name("month4").filter(|_| continues_as_number(&line[from..])) {
            from = month.end(); // "In December 12.5 °C": the digits are not a day.
        } else if let Some(what) = date_or_time(&c) {
            claims.push((whole.range(), Claim { text: whole.as_str().to_owned(), what }));
        } else if let Some(n) = c.name("number")
            && let Some((range, claim)) = number(line, n.range())
        {
            from = from.max(range.end);
            claims.push((range, claim));
        }
    }
    (claims, citations)
}

fn continues_as_number(rest: &str) -> bool {
    let mut chars = rest.chars();
    matches!(chars.next(), Some('.' | ',')) && chars.next().is_some_and(|c| c.is_ascii_digit())
}

fn date_or_time(c: &Captures) -> Option<What> {
    let n = |name: &str| c.name(name).and_then(|m| m.as_str().parse::<u32>().ok());
    let clock = |h: u32, min: u32, half: Option<regex::Match>| {
        let h = match half.map(|m| m.as_str().to_ascii_lowercase()) {
            Some(half) => h % 12 + if half == "p" { 12 } else { 0 },
            None => h,
        };
        What::Time(vec![h * 60 + min])
    };
    if let (Some(y), Some(m), Some(d)) = (n("y1"), n("m1"), n("d1")) {
        return Some(What::Date(vec![(Some(y), m, d)]));
    }
    if let (Some(d), Some(m), Some(y)) = (n("d2"), n("m2"), n("y2")) {
        let mut readings = vec![(Some(y), m, d)];
        if &c["sep"] == "/" {
            readings.push((Some(y), d, m));
        }
        return Some(What::Date(readings));
    }
    for (day, month, year) in [("d3", "month3", "y3"), ("d4", "month4", "y4")] {
        if let (Some(d), Some(m)) = (n(day), c.name(month)) {
            return Some(What::Date(vec![(n(year), month_number(m.as_str()), d)]));
        }
    }
    if let (Some(h), Some(min)) = (n("h5").or(n("h7")), n("min5").or(n("min7"))) {
        return Some(clock(h, min, c.name("half")));
    }
    n("h6").map(|h| clock(h, 0, c.name("half6")))
}

fn month_number(name: &str) -> u32 {
    let start: String = name.to_lowercase().chars().take(3).collect();
    let names = ["jan", "feb", "mar mär", "apr", "may mai", "jun", "jul", "aug", "sep", "oct okt", "nov", "dec dez"];
    names.iter().position(|n| n.contains(&start)).map_or(0, |i| i as u32 + 1)
}

/// Reads the digits at `at` together with their sign, unit and surrounding word. Returns `None`
/// for list numbering and ordinals, which are not claims.
fn number(line: &str, at: Range<usize>) -> Option<(Range<usize>, Claim)> {
    let digits = &line[at.clone()];
    let (before, after) = (&line[..at.start], &line[at.end..]);
    let numbering = before.chars().all(|c| c.is_whitespace() || "*#>".contains(c)) && digits.len() <= 2;
    if numbering && [". ", ") ", ".) "].iter().any(|s| after.starts_with(s)) {
        return None;
    }
    let part_of_word = |c: char| c.is_alphanumeric() || c == '_';
    let sign = before.chars().next_back().filter(|c| "-−–".contains(*c));
    let before_sign = &before[..before.len() - sign.map_or(0, char::len_utf8)];
    let attached = before_sign.chars().next_back();
    let negative = sign.is_some() && !attached.is_some_and(part_of_word);
    let prefix = if attached.is_some_and(char::is_alphabetic) {
        before_sign.char_indices().rev().take_while(|(_, c)| part_of_word(*c)).last().map(|(i, _)| i)
    } else {
        None
    };

    let gap = after.len() - after.trim_start_matches(['*', '_']).trim_start_matches([' ', '\u{a0}', '\u{202f}']).len();
    let suffix_len = after[gap..].find(|c: char| !(c.is_alphanumeric() || "°%/²³^".contains(c))).unwrap_or(after.len() - gap);
    let suffix = after[gap..gap + suffix_len].trim_end_matches('/');
    if gap == 0 && ["st", "nd", "rd", "th"].contains(&suffix) {
        return None;
    }
    let (scale, unit) = (scale(suffix), Unit::parse(suffix));
    let understood = scale.is_some() || unit.is_some();
    let end = at.end + if understood || gap == 0 { gap + suffix.len() } else { 0 };
    let is_word = prefix.is_some() || (gap == 0 && !suffix.is_empty() && !understood);
    let start = prefix.unwrap_or(if negative { before_sign.len() } else { at.start });
    let scale = scale.unwrap_or(1.0);
    let readings: Vec<_> = readings(digits).into_iter().map(|(value, step)| (value * scale, step * scale)).collect();
    let word = (is_word || readings.is_empty()).then(|| line[start..end].to_lowercase());
    if word.as_ref().is_some_and(|w| ["m2", "m3", "km2", "km3"].contains(&w.as_str())) {
        return None; // The rest of a unit that is not in the table.
    }
    let text = line[start..end].to_owned();
    Some((start..end, Claim { text, what: What::Number { readings, unit, negative, word } }))
}

fn readings(digits: &str) -> Vec<(f64, f64)> {
    let mut groups = digits.split(|c: char| !c.is_ascii_digit());
    let separators: Vec<char> = digits.chars().filter(|c| !c.is_ascii_digit()).collect();
    let grouped = groups.clone().next().is_some_and(|g| g.len() <= 3 && g != "0") && groups.clone().skip(1).all(|g| g.len() == 3);
    let plain: String = digits.chars().filter(char::is_ascii_digit).collect();
    let mut out = Vec::new();
    let all_equal = separators.windows(2).all(|w| w[0] == w[1]);
    if separators.is_empty() || (grouped && all_equal) {
        out.extend(plain.parse().ok().map(|v: f64| (v, 1.0)));
    }
    if let Some((last, rest)) = separators.split_last()
        && matches!(last, '.' | ',')
        && !rest.contains(last)
        && rest.windows(2).all(|w| w[0] == w[1])
        && let Some(fraction) = groups.next_back()
    {
        let step = 0.1f64.powi(fraction.len() as i32);
        out.extend(plain.parse().ok().map(|v: f64| (v * step, step)));
    }
    out
}

fn scale(word: &str) -> Option<f64> {
    Some(match word.to_lowercase().as_str() {
        "thousand" | "tausend" | "tsd" => 1e3,
        "million" | "millionen" | "mio" => 1e6,
        "billion" | "milliarde" | "milliarden" | "mrd" => 1e9,
        _ => return None,
    })
}

#[derive(Clone, Copy)]
struct Unit {
    dimension: &'static str,
    factor: f64,
}

impl Unit {
    /// Units that are easily confused or converted. Others are ignored by the check.
    fn parse(text: &str) -> Option<Self> {
        let lower = text.to_lowercase();
        let lower = lower.strip_suffix("meters").or(lower.strip_suffix("metres")).map(|p| format!("{p}meter")).unwrap_or(lower);
        let (dimension, factor) = match lower.as_str() {
            "mm" | "millimeter" => ("length", 0.001),
            "cm" | "centimeter" | "zentimeter" => ("length", 0.01),
            "m" | "meter" | "metre" => ("length", 1.0),
            "km" | "kilometer" | "kilometre" => ("length", 1000.0),
            "mi" | "mile" | "miles" | "meilen" => ("length", 1609.344),
            "ft" | "foot" | "feet" => ("length", 0.3048),
            "m/s" => ("speed", 1.0),
            "km/h" | "kmh" => ("speed", 1.0 / 3.6),
            "kn" | "kt" | "knots" | "knoten" => ("speed", 0.514_444),
            "mph" => ("speed", 0.447_04),
            "pa" => ("pressure", 0.01),
            "hpa" | "mbar" => ("pressure", 1.0),
            "s" | "sec" | "seconds" | "sekunden" => ("time", 1.0),
            "min" | "minute" | "minutes" | "minuten" => ("time", 60.0),
            "h" | "hour" | "hours" | "stunde" | "stunden" => ("time", 3600.0),
            "d" | "day" | "days" | "tag" | "tage" | "tagen" => ("time", 86400.0),
            "l/s" => ("flow", 0.001),
            "m³/s" | "m3/s" | "m^3/s" => ("flow", 1.0),
            "m²" | "m2" => ("area", 1.0),
            "ha" => ("area", 1e4),
            "km²" | "km2" => ("area", 1e6),
            "%" | "percent" | "prozent" | "pct" => ("ratio", 1.0),
            _ => return None,
        };
        Some(Unit { dimension, factor })
    }
}

/// Everything a text or tool result states.
#[derive(Default)]
struct Facts {
    numbers: Vec<(f64, Option<Unit>)>,
    dates: Vec<(Option<u32>, u32, u32)>,
    times: Vec<u32>,
    text: String,
}

impl Facts {
    /// The arguments of the call are left out on purpose: the model wrote them.
    fn of(evidence: &Evidence) -> Self {
        let mut facts = Facts::default();
        facts.add_value(&evidence.data, None, None);
        for s in &evidence.sources {
            facts.add_text(&s.title);
            for time in [s.observed_at, s.retrieved_at].into_iter().flatten() {
                facts.add_text(&time.to_rfc3339());
            }
        }
        facts
    }

    fn of_text(text: &str) -> Self {
        let mut facts = Facts::default();
        text.lines().for_each(|l| facts.add_text(l));
        facts
    }

    fn add_value(&mut self, value: &Value, key: Option<&str>, unit: Option<Unit>) {
        match value {
            Value::Number(n) => {
                let own = key.and_then(|k| k.rsplit('_').next()).and_then(Unit::parse);
                self.numbers.extend(n.as_f64().map(|n| (n, own.or(unit))));
            }
            Value::String(s) => s.lines().for_each(|l| self.add_text(l)),
            Value::Array(items) => {
                // "3 stations" is supported by a list of three.
                self.numbers.push((items.len() as f64, None));
                items.iter().for_each(|v| self.add_value(v, key, unit));
            }
            Value::Object(fields) => {
                let unit = ["unit", "units"].iter().find_map(|k| Unit::parse(fields.get(*k)?.as_str()?)).or(unit);
                for (k, v) in fields {
                    self.add_text(k);
                    self.add_value(v, Some(k), unit);
                }
            }
            Value::Null | Value::Bool(_) => {}
        }
    }

    fn add_text(&mut self, line: &str) {
        self.text.push_str(&line.to_lowercase());
        self.text.push('\n');
        for c in VALUE.captures_iter(line) {
            // An ISO timestamp states a date and a time.
            let n = |name: &str| c.name(name).and_then(|m| m.as_str().parse::<i32>().ok());
            if let (Some(h), Some(min)) = (n("h1"), n("min1")) {
                let local = h * 60 + min;
                self.times.push(local as u32);
                if let Some((sign, rest)) = c.name("offset").map(|o| o.as_str().split_at(1))
                    && let Some((oh, om)) = rest.split_once(':')
                {
                    let offset = oh.parse().unwrap_or(0) * 60 + om.parse().unwrap_or(0);
                    self.times.push((local - if sign == "-" { -offset } else { offset }).rem_euclid(1440) as u32);
                }
            }
        }
        for (_, claim) in scan(line).0 {
            match claim.what {
                What::Number { readings, unit, negative, .. } => {
                    self.numbers.extend(readings.iter().map(|(v, _)| (if negative { -v } else { *v }, unit)));
                }
                What::Date(readings) => {
                    self.numbers.extend(readings.iter().filter_map(|r| r.0).map(|year| (f64::from(year), None)));
                    self.dates.extend(readings);
                }
                What::Time(times) => self.times.extend(times),
            }
        }
    }

    /// Whole words only, so that a shortened flight number is not accepted.
    fn mention(&self, word: &str) -> bool {
        self.text.match_indices(word).any(|(at, _)| {
            let (before, after) = (&self.text[..at], &self.text[at + word.len()..]);
            !before.ends_with(char::is_alphanumeric) && !after.starts_with(char::is_alphanumeric)
        })
    }

    fn support(&self, claim: &Claim, falling: bool) -> bool {
        match &claim.what {
            What::Date(readings) => readings
                .iter()
                .any(|(y, m, d)| self.dates.iter().any(|(fy, fm, fd)| (fm, fd) == (m, d) && (y.is_none() || fy.is_none() || fy == y))),
            What::Time(times) => times.iter().any(|t| self.times.contains(t)),
            What::Number { readings, unit, negative, word } => {
                let named = word.as_ref().is_some_and(|w| self.mention(w));
                named
                    || readings.iter().any(|(value, step)| {
                        let value = if *negative { -value } else { *value };
                        self.numbers.iter().any(|(fact, fact_unit)| {
                            let (a, b) = match (unit, fact_unit) {
                                (Some(a), Some(b)) if a.dimension == b.dimension => (a.factor, b.factor),
                                _ => (1.0, 1.0),
                            };
                            let fact = fact * b;
                            // Equal after rounding to the printed digits.
                            let close = |v: f64| (v * a - fact).abs() <= step * a * 0.5 + fact.abs() * 1e-9;
                            close(value) || (falling && fact < 0.0 && close(-value))
                        })
                    })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SourceRef;
    use serde_json::json;

    fn evidence(id: &str, data: Value) -> Evidence {
        let observed = "2026-12-22T08:15:00Z".parse().ok();
        let source = SourceRef {
            source_id: "s".into(),
            title: "Gauges".into(),
            url: None,
            attribution: None,
            observed_at: observed,
            retrieved_at: None,
        };
        Evidence { id: id.into(), tool: "t".into(), args: json!({ "threshold": 777 }), data, sources: vec![source], truncated: false }
    }

    fn level() -> Evidence {
        let records = json!([{ "station": "Köln", "value": 512, "unit": "cm", "change_24h": -12 }, { "station": "Bonn", "value": 487.6, "unit": "cm" }]);
        evidence("E1", json!({ "records": records }))
    }

    fn check(answer: &str, evidence: &[Evidence]) -> Verification {
        verify_answer(answer, evidence, "")
    }

    #[track_caller]
    fn supported(answer: &str, evidence: &[Evidence]) {
        let v = check(answer, evidence);
        assert_eq!(v.verdict, Verdict::Supported, "{answer}: {v:?}");
    }

    #[track_caller]
    fn unsupported(answer: &str, evidence: &[Evidence], numbers: &[&str]) {
        let v = check(answer, evidence);
        assert_eq!(
            (v.verdict, v.unsupported_numbers.as_slice()),
            (Verdict::UnsupportedNumbers, &numbers.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>()[..]),
            "{answer}"
        );
    }

    #[test]
    fn values_from_a_cited_result_are_supported() {
        supported("The level at Köln is **512 cm** [E1].", &[level()]);
        supported("Two stations report. Köln stands at 512 cm. [E1]", &[level()]);
        supported("According to the gauges [E1]:\n- Köln: 512 cm\n- Bonn: 487.6 cm", &[level()]);
        supported("Measured on 22 December 2026 at 08:15 UTC: 512 cm [E1].", &[level()]);
        supported("Am 22. Dezember um 08:15 Uhr stand der Pegel Köln bei 512 cm [E1].", &[level()]);
    }

    #[test]
    fn invented_and_altered_values_are_reported() {
        unsupported("The level at Köln is 521 cm [E1].", &[level()], &["521 cm"]);
        unsupported("Köln: 512 cm at 09:30 on 23.12.2026 [E1].", &[level()], &["09:30", "23.12.2026"]);
        unsupported("The level is 512 cm, 13 cm more than yesterday [E1].", &[level()], &["13 cm"]);
        unsupported("The level is 777 cm [E1].", &[level()], &["777 cm"]); // An argument is not evidence.
    }

    #[test]
    fn rounding_to_the_printed_precision_is_allowed_and_nothing_more() {
        supported("Bonn stands at 488 cm [E1].", &[level()]);
        unsupported("Bonn stands at 487 cm [E1].", &[level()], &["487 cm"]);
        unsupported("Bonn stands at 487.62 cm [E1].", &[level()], &["487.62 cm"]);
        supported("The air holds 12 µg/m3 [E1].", &[evidence("E1", json!({ "dust": 12.2 }))]);
        supported("About 1.2 million people [E1].", &[evidence("E1", json!({ "population": 1_234_567 }))]);
    }

    #[test]
    fn a_wrong_unit_is_an_error_and_a_correct_conversion_is_not() {
        unsupported("The level at Köln is 512 m [E1].", &[level()], &["512 m"]);
        supported("The level at Köln is 5.12 m [E1].", &[level()]);
        let quake = evidence("E1", json!({ "depth_km": 10.5, "title": "M 5.1 - 12 km NE of Town" }));
        supported("Depth 10.5 km, 12 km from Town, magnitude 5.1 [E1].", std::slice::from_ref(&quake));
        unsupported("Depth 10.5 m [E1].", &[quake], &["10.5 m"]);
    }

    #[test]
    fn separators_of_both_languages_are_understood() {
        let e = [evidence("E1", json!({ "discharge": 1234.5, "people": 12345 }))];
        for answer in ["1,234.5 and 12,345 [E1]", "1.234,5 und 12.345 [E1]", "1’234.5 and 12\u{202f}345 [E1]", "1234,5 [E1]"] {
            supported(answer, &e);
        }
        unsupported("1,235.9 [E1]", &e, &["1,235.9"]);
    }

    #[test]
    fn a_lost_minus_sign_is_an_error_unless_the_words_express_it() {
        let e = [evidence("E1", json!({ "temperature": -5.2, "lon": -74.01 }))];
        unsupported("It is 5.2 °C [E1].", &e, &["5.2"]);
        supported("It is −5.2 °C [E1].", &e);
        supported("The site is at 74.01° W [E1].", &e);
        supported("The level fell by 12 cm [E1].", &[level()]);
        supported("Between 487.6-512 cm [E1].", &[level()]); // A range, not a negative number.
    }

    #[test]
    fn citations_have_to_exist_and_to_match() {
        let two = [level(), evidence("E2", json!({ "magnitude": 5.1 }))];
        assert_eq!(check("Köln: 512 cm [E7].", &two).unknown_citations, ["E7"]);
        let wrong = check("The magnitude is 5.1 [E1].", &two);
        assert_eq!((wrong.verdict, wrong.uncited_claim_numbers), (Verdict::Uncited, vec!["5.1".to_owned()]));
        assert_eq!(check("Köln: 512 cm.", &two).verdict, Verdict::Uncited);
        assert_eq!(check("Köln: 512 cm (E1).", &two).verdict, Verdict::Uncited);
        supported("Magnitude 5.1 and 512 cm [E1, E2].", &two);
        assert_eq!(check("I have no data.", &[]).verdict, Verdict::NoEvidence);
        unsupported("It is 40 °C.", &[], &["40"]);
    }

    #[test]
    fn numbers_repeated_from_the_question_are_listed_separately() {
        let v = verify_answer("No: 512 cm is below 600 cm [E1].", &[level()], "Is Köln above 600 cm?");
        assert_eq!((v.verdict, v.given_numbers), (Verdict::Supported, vec!["600 cm".to_owned()]));
    }

    #[test]
    fn identifiers_are_compared_as_text_and_numbering_is_ignored() {
        let e = [evidence("E1", json!({ "flight": "SU2741", "road": "A3", "gates": ["B9"], "id": "us7000abcd" }))];
        supported("1. Flight SU2741 at gate B9 [E1].\n2. Road A3 (us7000abcd) [E1].", &e);
        unsupported("Flight SU2742 [E1].", &e, &["SU2742"]);
        unsupported("Flight SU274 [E1].", &e, &["SU274"]);
        supported("The 3rd entry is road A3 [E1].", &e);
        // The identifier is from another result than the cited one.
        supported("Flight SU2741 is 512 cm long [E2].", &[e[0].clone(), Evidence { id: "E2".into(), ..level() }]);
    }

    #[test]
    fn times_match_across_notations() {
        let e = [evidence("E1", json!({ "at": "2026-12-22T21:15:00+01:00", "night": "2026-12-21T23:00:00Z" }))];
        for answer in [
            "at 21:15 [E1]",
            "at 20:15 UTC [E1]",
            "at 8:15 pm [E1]",
            "um 23 Uhr [E1]",
            "um 21.15 Uhr (UTC+1) [E1]",
            "on 12/22/2026 [E1]",
            "December 21, 2026 [E1]",
        ] {
            supported(answer, &e);
        }
        unsupported(
            "at 8:15 am [E1]",
            &[evidence("E1", json!({ "at": "2026-12-22T20:15:00Z" }))].map(|mut e| {
                e.sources.clear();
                e
            }),
            &["8:15 am"],
        );
        unsupported("In December 12.5 mm fell [E1].", &e, &["12.5 mm"]);
    }
}
