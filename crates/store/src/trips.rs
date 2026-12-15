use anyhow::Result;
use chrono::{DateTime, Utc};
use flinder_core::{Cabin, Passengers, TripDates, TripTimes};
use sqlx::FromRow;

use crate::{Store, now_text, parse_time};

#[derive(Debug, Clone, PartialEq)]
pub struct Trip {
    pub id: i64,
    pub name: String,
    pub origin: String,
    pub destination: String,
    pub dates: TripDates,
    pub cabin: Cabin,
    pub passengers: Passengers,
    pub target_price: Option<i64>,
    pub alert_below_typical: bool,
    pub alert_drop_pct: Option<u8>,
    pub times: TripTimes,
    pub max_stops: Option<u8>,
    pub active: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewTrip {
    pub name: String,
    pub origin: String,
    pub destination: String,
    pub dates: TripDates,
    pub cabin: Cabin,
    pub passengers: Passengers,
    pub target_price: Option<i64>,
    pub alert_below_typical: bool,
    pub alert_drop_pct: Option<u8>,
    pub times: TripTimes,
    pub max_stops: Option<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TripLoadError {
    pub id: i64,
    pub name: String,
    pub error: String,
}

#[derive(FromRow)]
struct TripRow {
    id: i64,
    name: String,
    origin: String,
    destination: String,
    dates_json: String,
    cabin: String,
    adults: i64,
    children: i64,
    infants_in_seat: i64,
    infants_on_lap: i64,
    target_price: Option<i64>,
    alert_below_typical: bool,
    alert_drop_pct: Option<i64>,
    times_json: Option<String>,
    max_stops: Option<i64>,
    active: bool,
    created_at: String,
}

impl TripRow {
    fn into_trip(self) -> Result<Trip> {
        Ok(Trip {
            id: self.id,
            name: self.name,
            origin: self.origin,
            destination: self.destination,
            dates: serde_json::from_str(&self.dates_json)?,
            cabin: serde_json::from_value(self.cabin.into())?,
            passengers: Passengers {
                adults: self.adults.try_into()?,
                children: self.children.try_into()?,
                infants_in_seat: self.infants_in_seat.try_into()?,
                infants_on_lap: self.infants_on_lap.try_into()?,
            },
            target_price: self.target_price,
            alert_below_typical: self.alert_below_typical,
            alert_drop_pct: self.alert_drop_pct.map(u8::try_from).transpose()?,
            times: self
                .times_json
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?
                .unwrap_or_default(),
            max_stops: self.max_stops.map(u8::try_from).transpose()?,
            active: self.active,
            created_at: parse_time(&self.created_at)?,
        })
    }
}

fn stored_times(times: &TripTimes) -> Result<Option<String>> {
    if times.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::to_string(times)?))
}

const TRIP_COLUMNS: &str = "id, name, origin, destination, dates_json, cabin, adults, children, infants_in_seat, infants_on_lap, target_price, alert_below_typical, alert_drop_pct, times_json, max_stops, active, created_at";

impl Store {
    pub async fn add_trip(&self, t: NewTrip) -> Result<i64> {
        let result = sqlx::query(
            "INSERT INTO trips (name, origin, destination, dates_json, cabin, adults, children, infants_in_seat, infants_on_lap, target_price, alert_below_typical, alert_drop_pct, times_json, max_stops, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(t.name)
        .bind(t.origin)
        .bind(t.destination)
        .bind(serde_json::to_string(&t.dates)?)
        .bind(serde_json::to_value(t.cabin)?.as_str().map(str::to_owned))
        .bind(i64::from(t.passengers.adults))
        .bind(i64::from(t.passengers.children))
        .bind(i64::from(t.passengers.infants_in_seat))
        .bind(i64::from(t.passengers.infants_on_lap))
        .bind(t.target_price)
        .bind(t.alert_below_typical)
        .bind(t.alert_drop_pct.map(i64::from))
        .bind(stored_times(&t.times)?)
        .bind(t.max_stops.map(i64::from))
        .bind(now_text())
        .execute(&self.pool)
        .await?;
        Ok(result.last_insert_rowid())
    }

    pub async fn list_trips(&self, active_only: bool) -> Result<Vec<Trip>> {
        let sql =
            format!("SELECT {TRIP_COLUMNS} FROM trips WHERE (? = 0 OR active = 1) ORDER BY id");
        let rows: Vec<TripRow> = sqlx::query_as(&sql)
            .bind(active_only)
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter().map(TripRow::into_trip).collect()
    }

    pub async fn load_trips(&self, active_only: bool) -> Result<Vec<Result<Trip, TripLoadError>>> {
        let sql =
            format!("SELECT {TRIP_COLUMNS} FROM trips WHERE (? = 0 OR active = 1) ORDER BY id");
        let rows: Vec<TripRow> = sqlx::query_as(&sql)
            .bind(active_only)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let (id, name) = (row.id, row.name.clone());
                row.into_trip().map_err(|error| TripLoadError {
                    id,
                    name,
                    error: format!("{error:#}"),
                })
            })
            .collect())
    }

    pub async fn get_trip(&self, id: i64) -> Result<Option<Trip>> {
        let sql = format!("SELECT {TRIP_COLUMNS} FROM trips WHERE id = ?");
        let row: Option<TripRow> = sqlx::query_as(&sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(TripRow::into_trip).transpose()
    }

    pub async fn update_trip(&self, id: i64, t: &NewTrip, reset_history: bool) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        let result = sqlx::query(
            "UPDATE trips SET name = ?, origin = ?, destination = ?, dates_json = ?, cabin = ?, adults = ?, children = ?, infants_in_seat = ?, infants_on_lap = ?, target_price = ?, alert_below_typical = ?, alert_drop_pct = ?, times_json = ?, max_stops = ?
             WHERE id = ?",
        )
        .bind(&t.name)
        .bind(&t.origin)
        .bind(&t.destination)
        .bind(serde_json::to_string(&t.dates)?)
        .bind(serde_json::to_value(t.cabin)?.as_str().map(str::to_owned))
        .bind(i64::from(t.passengers.adults))
        .bind(i64::from(t.passengers.children))
        .bind(i64::from(t.passengers.infants_in_seat))
        .bind(i64::from(t.passengers.infants_on_lap))
        .bind(t.target_price)
        .bind(t.alert_below_typical)
        .bind(t.alert_drop_pct.map(i64::from))
        .bind(stored_times(&t.times)?)
        .bind(t.max_stops.map(i64::from))
        .bind(id)
        .execute(&mut *tx)
        .await?;
        if result.rows_affected() == 0 {
            return Ok(false);
        }
        if reset_history {
            delete_trip_history(&mut tx, id).await?;
        }
        tx.commit().await?;
        Ok(true)
    }

    pub async fn set_trip_active(&self, id: i64, active: bool) -> Result<bool> {
        let result = sqlx::query("UPDATE trips SET active = ? WHERE id = ?")
            .bind(active)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() == 1)
    }

    pub async fn delete_trip(&self, id: i64) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        delete_trip_history(&mut tx, id).await?;
        let result = sqlx::query("DELETE FROM trips WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(result.rows_affected() == 1)
    }
}

async fn delete_trip_history(tx: &mut sqlx::SqliteConnection, id: i64) -> Result<()> {
    for sql in [
        "DELETE FROM observations WHERE trip_id = ?",
        "DELETE FROM alerts_sent WHERE trip_id = ?",
    ] {
        sqlx::query(sql).bind(id).execute(&mut *tx).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use flinder_core::{Passengers, TripTimes};
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

    use crate::Store;

    #[tokio::test]
    async fn trips_from_before_the_stop_limit_column_use_the_global_preference() {
        let options = SqliteConnectOptions::from_str("sqlite::memory:").unwrap();
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_with(options)
            .await
            .unwrap();
        let mut before = sqlx::migrate!("./migrations");
        before.migrations = before
            .migrations
            .iter()
            .filter(|m| m.version < 4)
            .cloned()
            .collect::<Vec<_>>()
            .into();
        before.run(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO trips (name, origin, destination, dates_json, cabin, adults, created_at)
             VALUES ('Old', 'JFK', 'BUR', ?, 'economy', 1, '2026-01-01T00:00:00Z')",
        )
        .bind(r#"{"depart":{"kind":"exact","date":"2030-03-10"},"ret":null}"#)
        .execute(&pool)
        .await
        .unwrap();
        let store = Store::migrated(pool).await.unwrap();
        let trips = store.list_trips(false).await.unwrap();
        assert_eq!(trips.len(), 1);
        assert_eq!(trips[0].max_stops, None);
    }

    #[tokio::test]
    async fn trips_saved_before_the_passenger_columns_load_with_no_children_or_infants() {
        let store = Store::open_memory().await.unwrap();
        sqlx::query(
            "INSERT INTO trips (name, origin, destination, dates_json, cabin, adults, created_at)
             VALUES ('Old', 'JFK', 'LAX', ?, 'economy', 2, '2026-01-01T00:00:00Z')",
        )
        .bind(r#"{"depart":{"kind":"exact","date":"2030-03-10"},"ret":null}"#)
        .execute(&store.pool)
        .await
        .unwrap();
        let trips = store.list_trips(false).await.unwrap();
        assert_eq!(trips[0].passengers, Passengers::adults(2));
        assert_eq!(trips[0].times, TripTimes::default());
        assert_eq!(trips[0].max_stops, None);
    }
}
