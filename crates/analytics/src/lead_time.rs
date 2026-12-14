use std::collections::BTreeMap;

use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};

use crate::band::median;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeadPoint {
    pub days_before: i64,
    pub median: i64,
    pub samples: usize,
}

pub fn lead_time_curve(
    rows: &[(DateTime<Utc>, NaiveDate, i64)],
    bucket_days: i64,
) -> Vec<LeadPoint> {
    lead_time_curve_in(rows, bucket_days, &Local)
}

pub fn lead_time_curve_in<Tz: TimeZone>(
    rows: &[(DateTime<Utc>, NaiveDate, i64)],
    bucket_days: i64,
    tz: &Tz,
) -> Vec<LeadPoint> {
    if bucket_days <= 0 {
        return Vec::new();
    }
    let mut buckets: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for (observed_at, depart, price) in rows {
        let days_before = (*depart - observed_at.with_timezone(tz).date_naive()).num_days();
        if days_before < 0 {
            continue;
        }
        let key = days_before.div_euclid(bucket_days) * bucket_days;
        buckets.entry(key).or_default().push(*price);
    }
    buckets
        .into_iter()
        .filter_map(|(days_before, mut prices)| {
            let samples = prices.len();
            median(&mut prices).map(|median| LeadPoint {
                days_before,
                median,
                samples,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn row(observed_day: u32, price: i64) -> (DateTime<Utc>, NaiveDate, i64) {
        (
            Utc.with_ymd_and_hms(2026, 3, observed_day, 12, 0, 0)
                .unwrap(),
            NaiveDate::from_ymd_opt(2026, 3, 31).unwrap(),
            price,
        )
    }

    #[test]
    fn buckets_by_week_and_sorts_ascending() {
        let rows = [
            row(31, 500),
            row(25, 400),
            row(24, 300),
            row(10, 100),
            row(17, 200),
        ];
        assert_eq!(
            lead_time_curve_in(&rows, 7, &Utc),
            vec![
                LeadPoint {
                    days_before: 0,
                    median: 400,
                    samples: 2
                },
                LeadPoint {
                    days_before: 7,
                    median: 300,
                    samples: 1
                },
                LeadPoint {
                    days_before: 14,
                    median: 200,
                    samples: 1
                },
                LeadPoint {
                    days_before: 21,
                    median: 100,
                    samples: 1
                },
            ]
        );
    }

    #[test]
    fn bucket_edges_are_inclusive_low_exclusive_high() {
        let rows = [row(25, 10), row(24, 20)];
        let curve = lead_time_curve_in(&rows, 7, &Utc);
        assert_eq!(
            curve.iter().map(|p| p.days_before).collect::<Vec<_>>(),
            vec![0, 7]
        );
    }

    #[test]
    fn drops_observations_after_departure() {
        let late = (
            Utc.with_ymd_and_hms(2026, 4, 2, 12, 0, 0).unwrap(),
            NaiveDate::from_ymd_opt(2026, 3, 31).unwrap(),
            50,
        );
        assert_eq!(lead_time_curve_in(&[late], 7, &Utc), vec![]);
    }

    #[test]
    fn non_positive_bucket_yields_nothing() {
        assert_eq!(lead_time_curve_in(&[row(30, 1)], 0, &Utc), vec![]);
    }

    #[test]
    fn days_before_counts_from_the_local_observation_day() {
        let late_utc = Utc.with_ymd_and_hms(2026, 3, 24, 23, 0, 0).unwrap();
        let depart = NaiveDate::from_ymd_opt(2026, 3, 31).unwrap();
        let rows = [(late_utc, depart, 100)];
        let east = chrono::FixedOffset::east_opt(2 * 3600).unwrap();
        let west = chrono::FixedOffset::west_opt(5 * 3600).unwrap();
        assert_eq!(lead_time_curve_in(&rows, 7, &east)[0].days_before, 0);
        assert_eq!(lead_time_curve_in(&rows, 7, &west)[0].days_before, 7);
    }
}
