use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone, Utc, Weekday};

use crate::band::median;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeekdayStat {
    pub weekday: Weekday,
    pub median: i64,
    pub samples: usize,
}

const MIN_SAMPLES_FOR_BEST: usize = 3;

const WEEK: [Weekday; 7] = [
    Weekday::Mon,
    Weekday::Tue,
    Weekday::Wed,
    Weekday::Thu,
    Weekday::Fri,
    Weekday::Sat,
    Weekday::Sun,
];

fn stats_by_weekday(rows: impl Iterator<Item = (Weekday, i64)>) -> Vec<WeekdayStat> {
    let mut buckets: [Vec<i64>; 7] = Default::default();
    for (weekday, price) in rows {
        buckets[weekday.num_days_from_monday() as usize].push(price);
    }
    WEEK.iter()
        .zip(buckets.iter_mut())
        .filter_map(|(weekday, prices)| {
            let samples = prices.len();
            median(prices).map(|median| WeekdayStat {
                weekday: *weekday,
                median,
                samples,
            })
        })
        .collect()
}

pub fn by_depart_weekday(rows: &[(NaiveDate, i64)]) -> Vec<WeekdayStat> {
    stats_by_weekday(rows.iter().map(|(date, price)| (date.weekday(), *price)))
}

pub fn by_purchase_weekday(rows: &[(DateTime<Utc>, i64)]) -> Vec<WeekdayStat> {
    by_purchase_weekday_in(rows, &Local)
}

pub fn by_purchase_weekday_in<Tz: TimeZone>(
    rows: &[(DateTime<Utc>, i64)],
    tz: &Tz,
) -> Vec<WeekdayStat> {
    stats_by_weekday(
        rows.iter()
            .map(|(at, price)| (at.with_timezone(tz).weekday(), *price)),
    )
}

pub fn best_weekday(stats: &[WeekdayStat]) -> Option<Weekday> {
    stats
        .iter()
        .filter(|stat| stat.samples >= MIN_SAMPLES_FOR_BEST)
        .min_by_key(|stat| stat.median)
        .map(|stat| stat.weekday)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn d(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 3, day).unwrap()
    }

    fn three_weeks() -> Vec<(NaiveDate, i64)> {
        let mut rows = Vec::new();
        for week in 0..3u32 {
            let monday = 2 + week * 7;
            for offset in 0..7u32 {
                let price = if offset == 1 {
                    100
                } else {
                    200 + offset as i64
                };
                rows.push((d(monday + offset), price));
            }
        }
        rows
    }

    #[test]
    fn depart_weekday_is_ordered_and_skips_empty() {
        let rows = [(d(7), 50), (d(2), 60)];
        let stats = by_depart_weekday(&rows);
        let days: Vec<Weekday> = stats.iter().map(|s| s.weekday).collect();
        assert_eq!(days, vec![Weekday::Mon, Weekday::Sat]);
    }

    #[test]
    fn depart_weekday_reports_median_and_samples() {
        let stats = by_depart_weekday(&three_weeks());
        assert_eq!(stats.len(), 7);
        let tue = stats.iter().find(|s| s.weekday == Weekday::Tue).unwrap();
        assert_eq!((tue.median, tue.samples), (100, 3));
    }

    #[test]
    fn tuesdays_cheapest_is_best() {
        assert_eq!(
            best_weekday(&by_depart_weekday(&three_weeks())),
            Some(Weekday::Tue)
        );
    }

    #[test]
    fn best_weekday_ignores_thin_samples() {
        let stats = [
            WeekdayStat {
                weekday: Weekday::Mon,
                median: 10,
                samples: 2,
            },
            WeekdayStat {
                weekday: Weekday::Wed,
                median: 90,
                samples: 3,
            },
            WeekdayStat {
                weekday: Weekday::Fri,
                median: 95,
                samples: 5,
            },
        ];
        assert_eq!(best_weekday(&stats), Some(Weekday::Wed));
    }

    #[test]
    fn best_weekday_none_when_all_thin() {
        let stats = [WeekdayStat {
            weekday: Weekday::Mon,
            median: 10,
            samples: 2,
        }];
        assert_eq!(best_weekday(&stats), None);
    }

    #[test]
    fn purchase_weekday_uses_given_timezone() {
        let utc_late_monday = Utc.with_ymd_and_hms(2026, 3, 2, 23, 0, 0).unwrap();
        let rows = [(utc_late_monday, 100)];
        let east = FixedOffset::east_opt(2 * 3600).unwrap();
        let west = FixedOffset::west_opt(5 * 3600).unwrap();
        assert_eq!(
            by_purchase_weekday_in(&rows, &east)[0].weekday,
            Weekday::Tue
        );
        assert_eq!(
            by_purchase_weekday_in(&rows, &west)[0].weekday,
            Weekday::Mon
        );
    }
}
