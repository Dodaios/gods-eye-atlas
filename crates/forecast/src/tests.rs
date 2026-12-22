use crate::backtest::{Issue, Plan, non_decreasing, run};
use crate::models::ar_weights;
use crate::*;
use atlas_domain::{Point, Timestamp};
use chrono::{DateTime, Duration};
use proptest::prelude::*;

const HOUR: i64 = 3600;

fn at(secs: i64) -> Timestamp {
    DateTime::from_timestamp(1_760_000_400 + secs, 0).unwrap()
}

fn series(step: i64, values: impl IntoIterator<Item = f64>) -> Vec<Point> {
    values.into_iter().enumerate().map(|(i, v)| Point::observed(at(i as i64 * step), v)).collect()
}

/// Reproducible standard normal numbers.
struct Noise(u64);

impl Noise {
    fn uniform(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
    fn next(&mut self) -> f64 {
        (-2.0 * (1.0 - self.uniform()).ln()).sqrt() * (std::f64::consts::TAU * self.uniform()).cos()
    }
    /// `x[t] = phi * x[t-1] + e[t]`
    fn ar1(&mut self, n: usize, phi: f64) -> Vec<f64> {
        let mut x = 0.0;
        std::iter::repeat_with(|| {
            x = phi * x + self.next();
            x
        })
        .take(n)
        .collect()
    }
    fn walk(&mut self, steps: impl IntoIterator<Item = f64>) -> Vec<f64> {
        steps
            .into_iter()
            .scan(0.0, |level, d| {
                *level += d;
                Some(*level)
            })
            .collect()
    }
}

fn hours(points: &[Point], h: i64) -> Result<LocalForecast, ForecastError> {
    forecast(points, Duration::hours(h), ForecastOptions { unit: "cm".into(), ..Default::default() })
}

fn candidate<'a>(f: &'a LocalForecast, id: &str) -> &'a Candidate {
    f.candidates.iter().find(|c| c.model.id == id).unwrap()
}

fn is_insufficient<T: std::fmt::Debug>(r: Result<T, ForecastError>, part: &str) -> bool {
    matches!(&r, Err(ForecastError::Insufficient { reason }) if reason.contains(part)) || panic!("{r:?}")
}

#[test]
fn short_gaps_are_bridged_and_longer_ones_cut_off_the_older_part() {
    let keep = |i: &i64| !matches!(i, 5..=8 | 20..=22);
    let mut points: Vec<Point> = (0..40).filter(keep).map(|i| Point::observed(at(i * 900), i as f64 - 20.0)).collect();
    points.push(Point::observed(at(10 * 900), f64::NAN));
    points.push(Point { issued: Some(at(0)), ..Point::observed(at(41 * 900), 7.0) });
    points.push(points[12]);
    points.reverse();
    let r = regularize(&points, None).unwrap();
    assert_eq!((r.step_secs, r.start, r.values.len()), (900, at(9 * 900), 31));
    assert_eq!(r.values, (9..40).map(|i| i as f64 - 20.0).collect::<Vec<_>>(), "zero and negative values are ordinary");
    assert_eq!(r.filled.iter().enumerate().filter(|f| *f.1).map(|f| f.0 + 9).collect::<Vec<_>>(), [20, 21, 22]);
    assert!((r.filled_share() - 3.0 / 31.0).abs() < 1e-12);
}

#[test]
fn irregular_arrival_does_not_create_gaps() {
    let mut noise = Noise(9);
    let random: Vec<i64> = (0..200).map(|_| (noise.uniform() * 90.0) as i64).collect();
    let sawtooth = (0..200).map(|i| (i * 37) % 60).collect();
    let one_late = (0..200).map(|i| if i == 90 { 200 } else { 0 }).collect();
    for delays in [random, sawtooth, one_late] {
        let r = regularize(&delays.iter().zip(0..).map(|(d, i)| Point::observed(at(i * 600 + d), 1.0)).collect::<Vec<_>>(), None).unwrap();
        assert_eq!((r.values.len(), r.observed(), r.daily_period()), (200, 200, Some(144)), "{}", r.step_secs);
    }
}

#[test]
fn too_little_data_is_an_understandable_error() {
    let ok = series(HOUR, (0..200).map(|i| (i % 7) as f64));
    assert!(is_insufficient(hours(&[], 1), "no usable"));
    assert!(is_insufficient(hours(&ok[..1], 1), "how often"));
    assert!(is_insufficient(hours(&ok[..47], 1), "at least 48"));
    assert!(is_insufficient(hours(&ok, 72), "looking 72 steps ahead needs at least 360"));
    let half_hourly = ForecastOptions { step: Some(Duration::minutes(30)), ..Default::default() };
    assert!(is_insufficient(forecast(&ok, Duration::hours(3), half_hourly), "50 % of the expected values"));
    assert!(matches!(hours(&ok, 0), Err(ForecastError::Invalid { .. })));
    assert!(hours(&ok[..48], 5).is_ok());
}

#[test]
fn a_known_dependence_between_changes_is_recovered() {
    let mut noise = Noise(1);
    let changes = noise.ar1(3000, 0.6);
    let weights = ar_weights(&changes, 12);
    assert!((weights[0] - 0.6).abs() < 0.05 && weights[1..].iter().all(|w| w.abs() < 0.08), "{weights:?}");
    let f = hours(&series(HOUR, noise.walk(changes)), 6).unwrap();
    // The best possible forecast has a one-step error of 1; repeating the last value has 1 / sqrt(1 - 0.36).
    let first = &candidate(&f, "autoregression").test.as_ref().unwrap().by_lead[0];
    assert!(first.n > 80 && (0.85..1.15).contains(&first.rmse), "{first:?}");
    assert!(f.performance.overall.skill.unwrap() > 0.1, "{:?}", f.performance.overall);
}

#[test]
fn an_early_spike_does_not_break_the_autoregression() {
    let mut values = [0.0; 67];
    for (i, v) in [(6, 1e54), (8, -6e33), (11, -3.0), (13, -23.0), (34, -13.0), (56, -15.0), (62, 1.0), (64, -11.0)] {
        values[i] = v;
    }
    let changes: Vec<f64> = values.windows(2).map(|w| w[1] - w[0]).collect();
    let weights = ar_weights(&changes, 12);
    assert!(weights.iter().all(|w| w.is_finite()), "{weights:?}");
}

#[test]
fn a_trend_is_continued() {
    let mut noise = Noise(2);
    let f = hours(&series(HOUR, (0..500).map(|i| 0.5 * i as f64 + 0.3 * noise.next())), 24).unwrap();
    let last = f.points.last().unwrap();
    assert!((last.value - 0.5 * 523.0).abs() < 1.5, "{last:?}");
    assert!(f.performance.overall.skill.unwrap() > 0.8);
}

#[test]
fn a_daily_pattern_is_repeated() {
    let mut noise = Noise(3);
    let day = |i: usize| 10.0 + 5.0 * (std::f64::consts::TAU * i as f64 / 24.0).sin();
    let f = hours(&series(HOUR, (0..600).map(|i| day(i) + 0.2 * noise.next())), 24).unwrap();
    assert!(f.points.iter().enumerate().all(|(i, p)| (p.value - day(600 + i)).abs() < 1.2), "{:?}", f.points);
    assert!(f.performance.overall.skill.unwrap() > 0.8);
    let seasonal = candidate(&f, "seasonal_naive").validation.as_ref().unwrap();
    assert!((seasonal.overall.mae - 0.2 * 2.0 / std::f64::consts::PI.sqrt()).abs() < 0.03, "{seasonal:?}");
}

/// A falling river with a daily rhythm: yesterday's values are too high, the latest value has no rhythm.
#[test]
fn a_daily_pattern_on_a_trend_starts_from_the_latest_value() {
    let mut noise = Noise(7);
    let river = |i: usize| 200.0 - 0.07 * i as f64 + 3.0 * (std::f64::consts::TAU * i as f64 / 96.0).sin();
    let values = (0..1440).map(|i| (river(i) + 0.4 * noise.next()).round());
    let f = hours(&series(HOUR / 4, values), 48).unwrap();
    assert_eq!(f.model.id, "daily_pattern");
    assert!((f.points[0].value - river(1440)).abs() < 1.5, "{:?}", f.points[0]);
    assert!((f.points[95].value - river(1535)).abs() < 2.5, "{:?}", f.points[95]);
    let test = candidate(&f, "daily_pattern").test.as_ref().unwrap();
    assert!(test.overall.skill.unwrap() > 0.5 && test.by_lead[1].skill.unwrap() > 0.0, "{test:?}");
}

#[test]
fn a_pattern_that_has_ended_is_no_longer_repeated() {
    // Ten regular days, then the tide is gone and the level drifts on its own.
    let mut noise = Noise(11);
    let calm = noise.ar1(24 * 6, 0.99);
    let wave = |i: usize| 10.0 * (i as f64 / 24.0 * std::f64::consts::TAU).sin();
    let values = (0..24 * 30).map(|i| if i < 24 * 24 { wave(i) } else { 0.3 * calm[i - 24 * 24] + wave(24 * 24) });
    let f = hours(&series(HOUR, values), 24).unwrap();
    let best = f
        .candidates
        .iter()
        .min_by(|a, b| a.validation.as_ref().unwrap().overall.mae.total_cmp(&b.validation.as_ref().unwrap().overall.mae));
    assert_ne!(best.unwrap().model.id, "persistence");
    assert_eq!(f.model.id, "persistence");
    assert!(f.limitations.iter().any(|l| l.contains("has since been worse")), "{:?}", f.limitations);
}

#[test]
fn after_a_step_the_new_level_is_expected() {
    let mut noise = Noise(4);
    let f = hours(&series(HOUR, (0..400).map(|i| if i < 392 { 0.0 } else { 100.0 } + noise.next())), 6).unwrap();
    assert!(f.points.iter().all(|p| (p.value - 100.0).abs() < 25.0), "{} {:?}", f.model.id, f.points);
}

#[test]
fn an_unchanging_series_falls_back_to_persistence_and_says_so() {
    let f = hours(&series(HOUR, vec![0.3; 100]), 6).unwrap();
    assert_eq!(f.model.id, "persistence");
    assert!(f.points.iter().all(|p| (p.value, p.p10, p.p90) == (0.3, Some(0.3), Some(0.3))));
    assert!(f.limitations.iter().any(|l| l.contains("No model was clearly better")));
    assert!(f.limitations.iter().any(|l| l.contains("stuck sensor")));
    assert_eq!(f.performance.overall.skill, None);
}

#[test]
fn the_result_states_where_it_comes_from() {
    let mut noise = Noise(5);
    let f = hours(&series(HOUR, noise.ar1(300, 0.9)), 12).unwrap();
    assert_eq!((f.issued, f.data_available_until, f.step_secs, f.unit.as_str()), (at(299 * HOUR), at(299 * HOUR), HOUR, "cm"));
    assert_eq!((f.points.len(), f.points[0].at, f.points[0].issued), (12, at(300 * HOUR), Some(at(299 * HOUR))));
    assert_eq!((f.n_observations, f.filled_share, f.tested_from), (300, 0.0, at(240 * HOUR)));
    assert_eq!(f.candidates.len(), 8);
    assert!(f.candidates.iter().all(|c| c.validation.is_some() && c.test.is_some()));
    assert!(schemars::schema_for!(LocalForecast).get("properties").is_some());
}

/// Mean coverage in the test window over several series.
fn coverage(name: &str, runs: u64, make: impl Fn(&mut Noise) -> Vec<f64>) -> f64 {
    let coverages: Vec<f64> = (0..runs)
        .map(|seed| hours(&series(HOUR, make(&mut Noise(100 + seed))), 24).unwrap().performance.overall.coverage.unwrap())
        .collect();
    let mean = coverages.iter().sum::<f64>() / runs as f64;
    println!("{name}: P10-P90 coverage {mean:.3} on average, single series {coverages:.2?}");
    mean
}

#[test]
fn intervals_contain_about_80_percent_of_later_values() {
    let white = coverage("white noise", 6, |n| n.ar1(1500, 0.0));
    let ar1 = coverage("AR(1) 0.8", 6, |n| n.ar1(1500, 0.8));
    let walk = coverage("random walk", 6, |n| n.ar1(1500, 1.0));
    assert!((white - 0.8).abs() < 0.04 && (ar1 - 0.8).abs() < 0.06 && (walk - 0.8).abs() < 0.12, "{white} {ar1} {walk}");
}

fn wavy(n: usize) -> Regular {
    let mut noise = Noise(6);
    let walk = noise.ar1(n, 0.95);
    let mut points = series(HOUR, walk.iter().enumerate().map(|(i, v)| v + 3.0 * (i as f64 / 24.0 * std::f64::consts::TAU).sin()));
    points.retain(|p| p.at.timestamp() % 17 != 5);
    points.remove(n / 2);
    regularize(&points, None).unwrap()
}

#[test]
fn nothing_after_an_origin_influences_what_is_said_there() {
    let s = wavy(260);
    assert!(s.filled_share() > 0.0);
    let plan = Plan::new(&s, 12).unwrap();
    for model in models(&s) {
        let said = run(&s, &*model, &plan).unwrap();
        assert!(said.iter().any(|i| i.band.len() == 12));
        for (k, issue) in said.iter().enumerate().step_by(9) {
            let mut altered = s.clone();
            altered.values[issue.origin + 1..].iter_mut().enumerate().for_each(|(i, v)| *v = -1e6 * (*v + i as f64));
            let again: Vec<Issue> = run(&altered, &*model, &plan).unwrap();
            assert_eq!(again[..=k], said[..=k], "{} at {}", model.id(), issue.origin);
        }
    }
}

#[test]
fn the_test_window_has_no_say_in_the_choice_of_the_model() {
    let s = wavy(260);
    let plan = Plan::new(&s, 12).unwrap();
    let mut altered = s.clone();
    altered.values[plan.test_start..].iter_mut().for_each(|v| *v = 50.0 - *v * *v);
    for (a, b) in backtest(&s, 12).unwrap().iter().zip(backtest(&altered, 12).unwrap()) {
        assert_eq!(a.validation, b.validation, "{}", a.model.id);
        assert_ne!(a.test, b.test);
    }
}

#[test]
fn pooling_yields_the_closest_non_decreasing_sequence() {
    let mut x = [1.0, 3.0, 2.0, 2.0, 5.0, 4.0];
    non_decreasing(&mut x);
    let third = 7.0 / 3.0;
    assert!(x.iter().zip([1.0, third, third, third, 4.5, 4.5]).all(|(a, b)| (a - b).abs() < 1e-12), "{x:?}");
}

#[test]
fn official_forecasts_are_scored_only_where_they_really_were_ahead() {
    let point = |issued: i64, target: i64, value: f64, half: Option<f64>| Point {
        issued: Some(at(issued * HOUR)),
        p10: half.map(|h| value - h),
        p90: half.map(|h| value + h),
        ..Point::observed(at(target * HOUR), value)
    };
    let observed = series(HOUR, (0..30).map(|i| i as f64));
    let forecast = [
        point(10, 11, 12.0, Some(2.0)), // +1, inside
        point(10, 20, 17.0, Some(2.0)), // -3, outside
        point(12, 20, 22.0, None),      // +2, without interval
        point(10, 10, 99.0, None),      // not ahead
        point(10, 5, 99.0, None),       // not ahead
        point(10, 40, 99.0, None),      // still in the future
        Point { issued: None, ..point(0, 12, 99.0, None) },
    ];
    let e = evaluate_official(&forecast, &observed, Duration::minutes(10));
    assert_eq!((e.matched, e.unmatched, e.without_issue_time, e.not_ahead), (3, 1, 1, 2));
    let s = e.scores.unwrap();
    assert_eq!((s.overall.n, s.overall.origins, s.overall.mae, s.overall.bias), (3, 2, 2.0, 0.0));
    assert!((s.overall.rmse - (14.0f64 / 3.0).sqrt()).abs() < 1e-12);
    assert_eq!((s.overall.coverage, s.overall.skill), (Some(0.5), None));
    let leads: Vec<_> = s.by_lead.iter().map(|m| (m.lead_over_h, m.lead_up_to_h, m.n)).collect();
    assert_eq!(leads, [(0, Some(1), 1), (6, Some(12), 2)]);

    // The nearest measurement was taken before the forecast was issued, so it verifies nothing.
    let soon = Point { at: at(10 * HOUR + 300), issued: Some(at(10 * HOUR + 60)), ..point(10, 10, 10.0, None) };
    assert_eq!(evaluate_official(&[soon], &observed, Duration::minutes(30)).matched, 0);
}

#[test]
fn probability_forecasts_are_scored() {
    let p = [(0.9, true), (0.8, true), (0.7, false), (0.1, false), (0.0, false), (1.0, true), (f64::NAN, true), (1.5, true)];
    assert!((brier_score(&p).unwrap() - (0.01 + 0.04 + 0.49 + 0.01) / 6.0).abs() < 1e-12);
    assert_eq!(brier_score(&[]), None);
    let table = calibration_table(&p, 2);
    assert_eq!((table.len(), table[0].n, table[0].observed_share, table[1].n, table[1].observed_share), (2, 2, 0.0, 4, 0.75));
    assert!((table[1].mean_probability - 0.85).abs() < 1e-12 && calibration_table(&p, 0).is_empty());
}

#[test]
fn a_flood_wave_stands_out_from_usual_changes() {
    let mut noise = Noise(7);
    let mut level: Vec<f64> = noise.ar1(24 * 14, 0.9).iter().map(|v| 300.0 + v).collect();
    let day = Duration::hours(24);
    let calm = detect_change(&series(HOUR, level.clone()), day, "cm").unwrap();
    assert!(!matches!(calm.class, ChangeClass::UnusualRise | ChangeClass::UnusualFall), "{calm:?}");
    level.extend((1..=12).map(|i| 300.0 + 10.0 * i as f64));
    let flood = detect_change(&series(HOUR, level.clone()), day, "cm").unwrap();
    assert_eq!((flood.class, flood.latest, flood.window_secs), (ChangeClass::UnusualRise, 420.0, 86_400));
    assert!((flood.rate_per_hour - flood.change / 24.0).abs() < 1e-12 && flood.z_score.unwrap() > 10.0);
    assert!(flood.sentence.starts_with("The latest value, 420 cm, is 1") && flood.sentence.ends_with("rise for this series."));
    let mirrored = detect_change(&series(HOUR, level.iter().map(|v| -v)), day, "cm").unwrap();
    assert_eq!(mirrored.class, ChangeClass::UnusualFall);
    assert!(is_insufficient(detect_change(&series(HOUR, level[..60].to_vec()), day, ""), "needs 72"));
}

#[test]
fn a_change_is_judged_against_what_is_typical() {
    let judge = |v: Vec<f64>| detect_change(&series(HOUR, v), Duration::hours(3), "m").unwrap();
    let steady_rise: Vec<f64> = (0..60).map(|i| 0.1 * i as f64).collect();
    let usual = judge(steady_rise.clone());
    assert_eq!((usual.class, usual.z_score), (ChangeClass::Rising, None));
    let slowed = judge(steady_rise.iter().enumerate().map(|(i, v)| if i < 57 { *v } else { 5.7 }).collect());
    assert_eq!(slowed.class, ChangeClass::Rising);
    assert!(slowed.sentence.ends_with("0.1 m higher than 3 h before: a change of 0.3 m would be typical."), "{}", slowed.sentence);
    let still = judge(vec![2.0; 60]);
    assert_eq!((still.class, still.sentence.contains("the same as")), (ChangeClass::Steady, true));
    let mut first_ever = vec![0.0; 60];
    first_ever[59] = 4.0;
    assert_eq!(judge(first_ever).class, ChangeClass::UnusualRise);
}

#[test]
fn timing_of_a_month_of_quarter_hourly_values() {
    let points = series(900, Noise(8).ar1(3000, 0.98));
    for h in [6, 48] {
        let started = std::time::Instant::now();
        let f = hours(&points, h).unwrap();
        println!("3000 points, {} steps ahead, {} models: {:?}", f.points.len(), f.candidates.len(), started.elapsed());
    }
}

fn measurements() -> impl Strategy<Value = Vec<Point>> {
    let value = prop_oneof![6 => -50.0..50.0f64, 3 => Just(0.0), 1 => any::<f64>()];
    let wild = prop::collection::vec(any::<f64>(), 0..90);
    let tame = prop::collection::vec(-1e3..1e3f64, 48..120);
    let values = prop_oneof![prop::collection::vec(value, 48..120), wild, tame];
    (values, prop::sample::select(vec![60, 900, 3600, 21_600]), any::<u64>()).prop_map(|(values, step, seed)| {
        let mut noise = Noise(seed);
        let mut points = series(step, values);
        points.retain(|_| noise.uniform() > 0.02);
        points.iter_mut().for_each(|p| p.at += Duration::seconds((noise.uniform() * 0.4 * step as f64) as i64));
        points
    })
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn any_input_gives_ordered_finite_and_order_independent_results(points in measurements(), steps in 1i64..12, seed: u64) {
        let step = regularize(&points, None).map_or(60, |r| r.step_secs);
        let mut noise = Noise(seed);
        let mut shuffled = points.clone();
        (1..shuffled.len()).for_each(|i| shuffled.swap(i, (noise.uniform() * (i + 1) as f64) as usize));

        let answer = |p: &[Point]| forecast(p, Duration::seconds(steps * step), ForecastOptions::default());
        let result = answer(&points);
        prop_assert_eq!(&result, &answer(&shuffled));
        let change = detect_change(&points, Duration::seconds(steps * step), "");
        prop_assert_eq!(&change, &detect_change(&shuffled, Duration::seconds(steps * step), ""));

        let text = format!("{result:?} {change:?}");
        prop_assert!(!["NaN", ": inf", "(inf", "-inf"].iter().any(|bad| text.contains(bad)), "{}", text);
        if let Ok(f) = result {
            prop_assert_eq!(f.points.len(), steps as usize);
            // Rounding of p10 and p90 is relative to the values, which can dwarf the width.
            let rounding = 1e-9 * f.points.iter().fold(1.0, |m: f64, p| m.max(p.p10.unwrap().abs()).max(p.p90.unwrap().abs()));
            let mut width = 0.0;
            for p in &f.points {
                let (lo, hi) = (p.p10.unwrap(), p.p90.unwrap());
                prop_assert!(lo <= p.value && p.value <= hi);
                prop_assert!(hi - lo >= width - rounding);
                width = hi - lo;
            }
            let e = evaluate_official(&f.points, &points, Duration::seconds(step));
            prop_assert_eq!((e.matched, e.not_ahead), (0, 0));
        }
    }
}
