mod observations;
mod prefs;
mod runs;
mod trips;

use std::path::Path;
use std::str::FromStr;

use anyhow::Result;
use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use flinder_core::DatePair;
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};

pub use observations::Observation;
pub use runs::{RunRow, Slot};
pub use trips::{NewTrip, Trip, TripLoadError};

#[derive(Clone)]
pub struct Store {
    pool: SqlitePool,
}

impl Store {
    pub async fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new().connect_with(options).await?;
        Self::migrated(pool).await
    }

    pub async fn open_memory() -> Result<Self> {
        let options = SqliteConnectOptions::from_str("sqlite::memory:")?.foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_with(options)
            .await?;
        Self::migrated(pool).await
    }

    async fn migrated(pool: SqlitePool) -> Result<Self> {
        let mut migrator = sqlx::migrate!("./migrations");
        migrator.set_ignore_missing(true);
        migrator.run(&pool).await?;
        Ok(Self { pool })
    }

    pub async fn upsert_google_history(
        &self,
        origin: &str,
        dest: &str,
        dates: &DatePair,
        history: &[(NaiveDate, i64)],
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        for (day, price) in history {
            sqlx::query(
                "INSERT INTO google_history (origin, destination, depart_date, return_date, day, price)
                 VALUES (?, ?, ?, ?, ?, ?)
                 ON CONFLICT (origin, destination, depart_date, return_date, day)
                 DO UPDATE SET price = excluded.price",
            )
            .bind(origin)
            .bind(dest)
            .bind(date_text(dates.depart))
            .bind(return_key(dates))
            .bind(date_text(*day))
            .bind(price)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn google_history(
        &self,
        origin: &str,
        dest: &str,
        dates: &DatePair,
    ) -> Result<Vec<(NaiveDate, i64)>> {
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT day, price FROM google_history
             WHERE origin = ? AND destination = ? AND depart_date = ? AND return_date = ?
             ORDER BY day",
        )
        .bind(origin)
        .bind(dest)
        .bind(date_text(dates.depart))
        .bind(return_key(dates))
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|(day, price)| Ok((parse_date(&day)?, price)))
            .collect()
    }

    pub async fn mark_alert_sent(
        &self,
        trip_id: i64,
        rule: &str,
        dates: &DatePair,
        price: i64,
    ) -> Result<bool> {
        let result = sqlx::query(
            "INSERT OR IGNORE INTO alerts_sent (trip_id, rule, depart_date, return_date, price, sent_at)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(trip_id)
        .bind(rule)
        .bind(date_text(dates.depart))
        .bind(return_key(dates))
        .bind(price)
        .bind(now_text())
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() == 1)
    }

    pub async fn unmark_alert(
        &self,
        trip_id: i64,
        rule: &str,
        dates: &DatePair,
        price: i64,
    ) -> Result<()> {
        sqlx::query(
            "DELETE FROM alerts_sent
             WHERE trip_id = ? AND rule = ? AND depart_date = ? AND return_date = ? AND price = ?",
        )
        .bind(trip_id)
        .bind(rule)
        .bind(date_text(dates.depart))
        .bind(return_key(dates))
        .bind(price)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn add_watchlist(&self, code: &str, note: Option<&str>) -> Result<()> {
        sqlx::query("INSERT OR REPLACE INTO explore_watchlist (code, note) VALUES (?, ?)")
            .bind(code)
            .bind(note)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn watchlist(&self) -> Result<Vec<String>> {
        let rows: Vec<(String,)> =
            sqlx::query_as("SELECT code FROM explore_watchlist ORDER BY code")
                .fetch_all(&self.pool)
                .await?;
        Ok(rows.into_iter().map(|(code,)| code).collect())
    }
}

pub(crate) fn date_text(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

pub(crate) fn parse_date(text: &str) -> Result<NaiveDate> {
    Ok(NaiveDate::parse_from_str(text, "%Y-%m-%d")?)
}

pub(crate) fn return_key(dates: &DatePair) -> String {
    dates.ret.map(date_text).unwrap_or_default()
}

pub(crate) fn time_text(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Micros, true)
}

pub(crate) fn now_text() -> String {
    time_text(Utc::now())
}

pub(crate) fn parse_time(text: &str) -> Result<DateTime<Utc>> {
    Ok(DateTime::parse_from_rfc3339(text)?.with_timezone(&Utc))
}
