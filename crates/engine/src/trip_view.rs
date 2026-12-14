use chrono::{DateTime, NaiveDate, Utc};
use flinder_analytics::{Point, price_series};
use flinder_core::{DatePair, PriceLevel};
use flinder_store::{Observation, Trip};
use serde::Serialize;

use crate::Engine;
use crate::insights::{observed_price, price_level};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LatestBest {
    pub observed_at: DateTime<Utc>,
    pub dates: DatePair,
    pub price: i64,
    pub effective: Option<i64>,
    pub level: Option<PriceLevel>,
}

pub fn latest_best(observations: &[Observation]) -> Option<LatestBest> {
    let latest_run = observations.iter().map(|o| o.run_id).max()?;
    observations
        .iter()
        .filter(|o| o.run_id == latest_run)
        .filter_map(|o| observed_price(o).map(|price| (o, price)))
        .min_by_key(|(o, price)| o.best.as_ref().map_or(*price, |b| b.cost.effective))
        .map(|(o, price)| LatestBest {
            observed_at: o.observed_at,
            dates: o.dates,
            price,
            effective: o.best.as_ref().map(|b| b.cost.effective),
            level: price_level(o, price),
        })
}

impl Engine {
    pub async fn trip_series(
        &self,
        trip: &Trip,
        observations: &[Observation],
    ) -> anyhow::Result<Vec<Point>> {
        let priced: Vec<_> = observations
            .iter()
            .filter_map(|o| observed_price(o).map(|price| (o.observed_at, price)))
            .collect();
        let google = self.google_history(trip, observations).await?;
        Ok(price_series(&priced, &google))
    }

    async fn google_history(
        &self,
        trip: &Trip,
        observations: &[Observation],
    ) -> anyhow::Result<Vec<(NaiveDate, i64)>> {
        let mut seen = Vec::new();
        let mut history = Vec::new();
        for observation in observations {
            let Some(best) = &observation.best else {
                continue;
            };
            let key = (best.itinerary.origin().to_string(), observation.dates);
            if seen.contains(&key) {
                continue;
            }
            history.extend(
                self.store
                    .google_history(&key.0, &trip.destination, &key.1)
                    .await?,
            );
            seen.push(key);
        }
        Ok(history)
    }
}
