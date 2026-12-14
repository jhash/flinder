use anyhow::Result;
use flinder_core::Preferences;

use crate::{Store, now_text};

impl Store {
    pub async fn load_prefs(&self) -> Result<Preferences> {
        sqlx::query("INSERT OR IGNORE INTO preferences (id, json, updated_at) VALUES (1, ?, ?)")
            .bind(serde_json::to_string(&Preferences::default())?)
            .bind(now_text())
            .execute(&self.pool)
            .await?;
        let (json,): (String,) = sqlx::query_as("SELECT json FROM preferences WHERE id = 1")
            .fetch_one(&self.pool)
            .await?;
        Ok(serde_json::from_str(&json)?)
    }

    pub async fn save_prefs(&self, p: &Preferences) -> Result<()> {
        sqlx::query(
            "INSERT INTO preferences (id, json, updated_at) VALUES (1, ?, ?)
             ON CONFLICT (id) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at",
        )
        .bind(serde_json::to_string(p)?)
        .bind(now_text())
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
