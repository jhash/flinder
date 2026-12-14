use anyhow::Result;
use chrono::{DateTime, Utc};
use flinder_core::{DatePair, Ranked};
use sqlx::FromRow;

use crate::{Store, date_text, parse_date, parse_time, return_key, time_text};

#[derive(Debug, Clone, PartialEq)]
pub struct Observation {
    pub trip_id: i64,
    pub run_id: i64,
    pub observed_at: DateTime<Utc>,
    pub dates: DatePair,
    pub cheapest_price: Option<i64>,
    pub best: Option<Ranked>,
    pub typical_low: Option<i64>,
    pub typical_high: Option<i64>,
    pub source: String,
    pub error: Option<String>,
}

#[derive(FromRow)]
struct ObservationRow {
    trip_id: i64,
    run_id: i64,
    observed_at: String,
    depart_date: String,
    return_date: Option<String>,
    cheapest_price: Option<i64>,
    best_json: Option<String>,
    typical_low: Option<i64>,
    typical_high: Option<i64>,
    source: String,
    error: Option<String>,
}

impl ObservationRow {
    fn into_observation(self) -> Result<Observation> {
        let ret = self
            .return_date
            .filter(|text| !text.is_empty())
            .map(|text| parse_date(&text))
            .transpose()?;
        Ok(Observation {
            trip_id: self.trip_id,
            run_id: self.run_id,
            observed_at: parse_time(&self.observed_at)?,
            dates: DatePair {
                depart: parse_date(&self.depart_date)?,
                ret,
            },
            cheapest_price: self.cheapest_price,
            best: self
                .best_json
                .map(|json| serde_json::from_str(&json))
                .transpose()?,
            typical_low: self.typical_low,
            typical_high: self.typical_high,
            source: self.source,
            error: self.error,
        })
    }
}

const OBSERVATION_COLUMNS: &str = "trip_id, run_id, observed_at, depart_date, return_date, cheapest_price, best_json, typical_low, typical_high, source, error";

impl Store {
    pub async fn record_observation(&self, o: &Observation) -> Result<()> {
        let best_json = o.best.as_ref().map(serde_json::to_string).transpose()?;
        sqlx::query(
            "INSERT INTO observations (trip_id, run_id, observed_at, depart_date, return_date, cheapest_price, best_price, best_effective, best_json, typical_low, typical_high, source, error)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(o.trip_id)
        .bind(o.run_id)
        .bind(time_text(o.observed_at))
        .bind(date_text(o.dates.depart))
        .bind(o.dates.ret.map(date_text))
        .bind(o.cheapest_price)
        .bind(o.best.as_ref().map(|b| b.cost.price))
        .bind(o.best.as_ref().map(|b| b.cost.effective))
        .bind(best_json)
        .bind(o.typical_low)
        .bind(o.typical_high)
        .bind(&o.source)
        .bind(&o.error)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn observations(&self, trip_id: i64) -> Result<Vec<Observation>> {
        let sql = format!(
            "SELECT {OBSERVATION_COLUMNS} FROM observations WHERE trip_id = ? ORDER BY observed_at, id"
        );
        let rows: Vec<ObservationRow> = sqlx::query_as(&sql)
            .bind(trip_id)
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter()
            .map(ObservationRow::into_observation)
            .collect()
    }

    pub async fn latest_observation(
        &self,
        trip_id: i64,
        dates: &DatePair,
    ) -> Result<Option<Observation>> {
        let sql = format!(
            "SELECT {OBSERVATION_COLUMNS} FROM observations
             WHERE trip_id = ? AND depart_date = ? AND COALESCE(return_date, '') = ?
             ORDER BY observed_at DESC, id DESC LIMIT 1"
        );
        let row: Option<ObservationRow> = sqlx::query_as(&sql)
            .bind(trip_id)
            .bind(date_text(dates.depart))
            .bind(return_key(dates))
            .fetch_optional(&self.pool)
            .await?;
        row.map(ObservationRow::into_observation).transpose()
    }
}
