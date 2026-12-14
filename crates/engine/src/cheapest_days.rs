use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::Duration;

use chrono::NaiveDate;
use flinder_core::{CalendarQuery, DatePrice, FareSource};
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use crate::search::{Lookups, months_of};
use crate::{Engine, SearchRequest};

const MATRIX_TTL: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheapestDay {
    pub date: NaiveDate,
    pub price: i64,
    pub stops: u8,
    pub origin: String,
    pub destination: String,
    pub in_window: bool,
}

type MatrixKey = (String, String, NaiveDate, String);

#[derive(Default)]
pub(crate) struct MatrixCache(Mutex<HashMap<MatrixKey, (Instant, Vec<DatePrice>)>>);

impl MatrixCache {
    fn key(query: &CalendarQuery) -> MatrixKey {
        (
            query.origin.clone(),
            query.destination.clone().unwrap_or_default(),
            query.month,
            query.currency.clone(),
        )
    }

    fn fresh(&self, query: &CalendarQuery) -> Option<Vec<DatePrice>> {
        let cache = self.0.lock().ok()?;
        cache
            .get(&Self::key(query))
            .filter(|(at, _)| at.elapsed() < MATRIX_TTL)
            .map(|(_, rows)| rows.clone())
    }

    fn store(&self, query: &CalendarQuery, rows: &[DatePrice]) {
        if let Ok(mut cache) = self.0.lock() {
            cache.retain(|_, (at, _)| at.elapsed() < MATRIX_TTL);
            cache.insert(Self::key(query), (Instant::now(), rows.to_vec()));
        }
    }

    async fn rows(
        &self,
        calendar: &dyn FareSource,
        query: &CalendarQuery,
    ) -> Result<Vec<DatePrice>, String> {
        if let Some(rows) = self.fresh(query) {
            return Ok(rows);
        }
        let rows = calendar
            .month_matrix(query)
            .await
            .map_err(|e| e.to_string())?;
        self.store(query, &rows);
        Ok(rows)
    }
}

impl Engine {
    pub async fn cheapest_days(&self, req: &SearchRequest) -> anyhow::Result<Vec<CheapestDay>> {
        req.passengers.validated()?;
        let Some(calendar) = &self.calendar else {
            return Ok(Vec::new());
        };
        let resolved = self.resolve(req).await?;
        let queried = resolved.whole_city_origins();
        let mut lookups = Lookups::default();
        let mut best: BTreeMap<NaiveDate, DatePrice> = BTreeMap::new();
        for month in months_of(req.dates.depart.days().into_iter()) {
            for origin in &queried {
                let query = CalendarQuery {
                    origin: origin.clone(),
                    destination: Some(req.destination.clone()),
                    month,
                    round_trip: false,
                    currency: resolved.prefs.currency.clone(),
                };
                let found = self.matrix_cache.rows(calendar.as_ref(), &query).await;
                lookups.record(found.as_ref().map(|_| ()).map_err(Clone::clone));
                let rows = match found {
                    Ok(rows) => rows,
                    Err(e) => {
                        tracing::warn!(%origin, %month, error = %e, "month matrix lookup failed");
                        continue;
                    }
                };
                let wanted = rows.into_iter().filter(|row| {
                    queried.contains(&row.origin) || resolved.is_home_airport(&row.origin)
                });
                for row in wanted {
                    let cheaper = best.get(&row.depart).is_none_or(|b| row.price < b.price);
                    if cheaper {
                        best.insert(row.depart, row);
                    }
                }
            }
        }
        if let Some(e) = lookups.failure() {
            anyhow::bail!("Travelpayouts month matrix lookups failed: {e}");
        }
        Ok(best
            .into_values()
            .map(|row| CheapestDay {
                in_window: req.dates.depart.contains(row.depart),
                date: row.depart,
                price: row.price,
                stops: row.transfers,
                origin: row.origin,
                destination: row.destination,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakeSource, calendar_row};

    #[tokio::test(start_paused = true)]
    async fn cached_rows_expire_after_half_an_hour() {
        let source = FakeSource::new().with_month_matrix(vec![calendar_row(
            "NYC",
            "LAX",
            "2030-12-20",
            None,
            120,
        )]);
        let cache = MatrixCache::default();
        let query = CalendarQuery {
            origin: "NYC".into(),
            destination: Some("LAX".into()),
            month: "2030-12-01".parse().unwrap(),
            round_trip: false,
            currency: "USD".into(),
        };

        cache.rows(&source, &query).await.unwrap();
        tokio::time::advance(Duration::from_secs(29 * 60)).await;
        cache.rows(&source, &query).await.unwrap();
        tokio::time::advance(Duration::from_secs(2 * 60)).await;
        let rows = cache.rows(&source, &query).await.unwrap();

        assert_eq!(rows.len(), 1);
        assert_eq!(source.month_matrix_calls().len(), 2);
    }

    #[tokio::test]
    async fn failures_are_not_cached() {
        let source = FakeSource::new().with_calendar_failure("503");
        let cache = MatrixCache::default();
        let query = CalendarQuery {
            origin: "NYC".into(),
            destination: Some("LAX".into()),
            month: "2030-12-01".parse().unwrap(),
            round_trip: false,
            currency: "USD".into(),
        };

        assert!(cache.rows(&source, &query).await.is_err());
        assert!(cache.rows(&source, &query).await.is_err());
        assert_eq!(source.month_matrix_calls().len(), 2);
    }
}
