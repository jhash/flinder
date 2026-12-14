use chrono::Weekday;
use flinder_analytics::{
    Band, LeadPoint, band, best_weekday, by_depart_weekday, by_purchase_weekday, lead_time_curve,
};
use flinder_core::{PriceInsight, PriceLevel};
use flinder_store::Observation;

const LEAD_BUCKET_DAYS: i64 = 7;

#[derive(Debug, Clone)]
pub struct HistoryInsights {
    pub band: Option<Band>,
    pub depart_weekday: Option<Weekday>,
    pub purchase_weekday: Option<Weekday>,
    pub lead_time: Vec<LeadPoint>,
    pub current_level: Option<PriceLevel>,
}

impl HistoryInsights {
    pub fn from(observations: &[Observation]) -> Self {
        let priced: Vec<(&Observation, i64)> = observations
            .iter()
            .filter_map(|o| observed_price(o).map(|price| (o, price)))
            .collect();
        let prices: Vec<i64> = priced.iter().map(|(_, price)| *price).collect();
        let google = observations
            .iter()
            .rev()
            .find_map(|o| o.typical_low.zip(o.typical_high));
        let by_depart: Vec<_> = priced.iter().map(|(o, p)| (o.dates.depart, *p)).collect();
        let by_purchase: Vec<_> = priced.iter().map(|(o, p)| (o.observed_at, *p)).collect();
        let by_lead: Vec<_> = priced
            .iter()
            .map(|(o, p)| (o.observed_at, o.dates.depart, *p))
            .collect();
        Self {
            band: band(google.map(|g| g.0), google.map(|g| g.1), &prices),
            depart_weekday: best_weekday(&by_depart_weekday(&by_depart)),
            purchase_weekday: best_weekday(&by_purchase_weekday(&by_purchase)),
            lead_time: lead_time_curve(&by_lead, LEAD_BUCKET_DAYS),
            current_level: priced.last().and_then(|(o, price)| price_level(o, *price)),
        }
    }
}

pub fn observed_price(observation: &Observation) -> Option<i64> {
    observation
        .best
        .as_ref()
        .map(|b| b.cost.price)
        .or(observation.cheapest_price)
}

pub fn price_level(observation: &Observation, price: i64) -> Option<PriceLevel> {
    PriceInsight {
        lowest: None,
        typical_low: observation.typical_low,
        typical_high: observation.typical_high,
        history: Vec::new(),
    }
    .level(price)
}
