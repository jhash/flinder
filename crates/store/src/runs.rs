use anyhow::Result;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use sqlx::FromRow;

use crate::{Store, date_text, now_text, parse_date};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    Morning,
    Evening,
    Manual,
}

impl Slot {
    pub fn as_str(&self) -> &'static str {
        match self {
            Slot::Morning => "morning",
            Slot::Evening => "evening",
            Slot::Manual => "manual",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunRow {
    pub id: i64,
    pub slot_date: NaiveDate,
    pub slot: String,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub status: String,
    pub detail: Option<String>,
}

#[derive(FromRow)]
struct RawRunRow {
    id: i64,
    slot_date: String,
    slot: String,
    started_at: String,
    finished_at: Option<String>,
    status: String,
    detail: Option<String>,
}

impl Store {
    pub async fn slot_done(&self, slot_date: NaiveDate, slot: Slot) -> Result<bool> {
        if slot == Slot::Manual {
            return Ok(false);
        }
        let (count,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM check_runs WHERE slot_date = ? AND slot = ? AND status IN ('ok', 'partial')",
        )
        .bind(date_text(slot_date))
        .bind(slot.as_str())
        .fetch_one(&self.pool)
        .await?;
        Ok(count > 0)
    }

    pub async fn start_run(&self, slot_date: NaiveDate, slot: Slot) -> Result<i64> {
        let result = sqlx::query(
            "INSERT INTO check_runs (slot_date, slot, started_at, status) VALUES (?, ?, ?, 'running')",
        )
        .bind(date_text(slot_date))
        .bind(slot.as_str())
        .bind(now_text())
        .execute(&self.pool)
        .await?;
        Ok(result.last_insert_rowid())
    }

    pub async fn finish_run(&self, run_id: i64, status: &str, detail: Option<&str>) -> Result<()> {
        let result = sqlx::query(
            "UPDATE check_runs SET finished_at = ?, status = ?, detail = ? WHERE id = ?",
        )
        .bind(now_text())
        .bind(status)
        .bind(detail)
        .bind(run_id)
        .execute(&self.pool)
        .await?;
        anyhow::ensure!(result.rows_affected() == 1, "unknown run id {run_id}");
        Ok(())
    }

    pub async fn recent_runs(&self, limit: i64) -> Result<Vec<RunRow>> {
        let rows: Vec<RawRunRow> = sqlx::query_as(
            "SELECT id, slot_date, slot, started_at, finished_at, status, detail
             FROM check_runs ORDER BY id DESC LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|row| {
                Ok(RunRow {
                    id: row.id,
                    slot_date: parse_date(&row.slot_date)?,
                    slot: row.slot,
                    started_at: row.started_at,
                    finished_at: row.finished_at,
                    status: row.status,
                    detail: row.detail,
                })
            })
            .collect()
    }
}
