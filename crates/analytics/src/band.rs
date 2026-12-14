use std::collections::BTreeMap;

use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    pub at: NaiveDate,
    pub price: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BandSource {
    Google,
    Observed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Band {
    pub low: i64,
    pub high: i64,
    pub source: BandSource,
}

const MIN_OBSERVED_FOR_BAND: usize = 8;

pub fn median(v: &mut [i64]) -> Option<i64> {
    if v.is_empty() {
        return None;
    }
    v.sort_unstable();
    Some(v[(v.len() - 1) / 2])
}

fn nearest_rank(sorted: &[i64], numerator: usize, denominator: usize) -> i64 {
    let rank = (sorted.len() * numerator).div_ceil(denominator);
    sorted[rank.max(1) - 1]
}

pub fn band(google_low: Option<i64>, google_high: Option<i64>, observed: &[i64]) -> Option<Band> {
    if let (Some(low), Some(high)) = (google_low, google_high) {
        return Some(Band {
            low,
            high,
            source: BandSource::Google,
        });
    }
    if observed.len() < MIN_OBSERVED_FOR_BAND {
        return None;
    }
    let mut sorted = observed.to_vec();
    sorted.sort_unstable();
    Some(Band {
        low: nearest_rank(&sorted, 1, 4),
        high: nearest_rank(&sorted, 3, 4),
        source: BandSource::Observed,
    })
}

fn daily_min(days: impl Iterator<Item = (NaiveDate, i64)>) -> BTreeMap<NaiveDate, i64> {
    let mut mins = BTreeMap::new();
    for (day, price) in days {
        mins.entry(day)
            .and_modify(|best: &mut i64| *best = (*best).min(price))
            .or_insert(price);
    }
    mins
}

pub fn price_series(
    obs: &[(DateTime<Utc>, i64)],
    google_history: &[(NaiveDate, i64)],
) -> Vec<Point> {
    price_series_in(obs, google_history, &Local)
}

pub fn price_series_in<Tz: TimeZone>(
    obs: &[(DateTime<Utc>, i64)],
    google_history: &[(NaiveDate, i64)],
    tz: &Tz,
) -> Vec<Point> {
    let mut merged = daily_min(google_history.iter().copied());
    merged.extend(daily_min(
        obs.iter()
            .map(|(at, price)| (at.with_timezone(tz).date_naive(), *price)),
    ));
    merged
        .into_iter()
        .map(|(at, price)| Point { at, price })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 3, d).unwrap()
    }

    fn at(d: u32, h: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 3, d, h, 0, 0).unwrap()
    }

    #[test]
    fn median_odd() {
        assert_eq!(median(&mut [5, 1, 3]), Some(3));
    }

    #[test]
    fn median_even_is_lower() {
        assert_eq!(median(&mut [1, 2, 3, 4]), Some(2));
    }

    #[test]
    fn median_empty() {
        assert_eq!(median(&mut []), None);
    }

    #[test]
    fn band_prefers_google() {
        let observed: Vec<i64> = (1..=8).collect();
        assert_eq!(
            band(Some(100), Some(200), &observed),
            Some(Band {
                low: 100,
                high: 200,
                source: BandSource::Google
            })
        );
    }

    #[test]
    fn band_falls_back_to_observed_quartiles() {
        let observed: Vec<i64> = (1..=8).rev().collect();
        assert_eq!(
            band(None, None, &observed),
            Some(Band {
                low: 2,
                high: 6,
                source: BandSource::Observed
            })
        );
    }

    #[test]
    fn band_partial_google_falls_back() {
        let observed: Vec<i64> = (1..=8).collect();
        assert_eq!(
            band(Some(100), None, &observed).map(|b| b.source),
            Some(BandSource::Observed)
        );
    }

    #[test]
    fn band_needs_eight_observations() {
        let observed: Vec<i64> = (1..=7).collect();
        assert_eq!(band(None, None, &observed), None);
    }

    #[test]
    fn series_takes_daily_min_merges_and_sorts() {
        let obs = [(at(3, 9), 300), (at(3, 18), 280), (at(1, 9), 310)];
        let google = [(day(2), 290)];
        assert_eq!(
            price_series_in(&obs, &google, &Utc),
            vec![
                Point {
                    at: day(1),
                    price: 310
                },
                Point {
                    at: day(2),
                    price: 290
                },
                Point {
                    at: day(3),
                    price: 280
                },
            ]
        );
    }

    #[test]
    fn series_own_observation_beats_google_on_same_day() {
        let obs = [(at(2, 9), 400)];
        let google = [(day(2), 250), (day(4), 260)];
        assert_eq!(
            price_series_in(&obs, &google, &Utc),
            vec![
                Point {
                    at: day(2),
                    price: 400
                },
                Point {
                    at: day(4),
                    price: 260
                }
            ]
        );
    }

    #[test]
    fn series_google_duplicate_days_take_min() {
        let google = [(day(2), 250), (day(2), 240)];
        assert_eq!(
            price_series_in(&[], &google, &Utc),
            vec![Point {
                at: day(2),
                price: 240
            }]
        );
    }

    #[test]
    fn series_days_follow_the_given_timezone() {
        let late_utc = [(at(2, 23), 300)];
        let east = chrono::FixedOffset::east_opt(2 * 3600).unwrap();
        let west = chrono::FixedOffset::west_opt(5 * 3600).unwrap();
        assert_eq!(price_series_in(&late_utc, &[], &east)[0].at, day(3));
        assert_eq!(price_series_in(&late_utc, &[], &west)[0].at, day(2));
    }
}
