use async_trait::async_trait;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::dates::DatePair;
use crate::itinerary::{Cabin, Itinerary, Passengers, Segment};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchQuery {
    pub origin: String,
    pub destination: String,
    pub dates: DatePair,
    pub cabin: Cabin,
    pub passengers: Passengers,
    pub max_stops: Option<u8>,
    pub currency: String,
}

pub const MOST_STOPS_FILTER: u8 = 2;

pub fn check_stop_limit(max_stops: u8) -> anyhow::Result<u8> {
    anyhow::ensure!(
        max_stops <= MOST_STOPS_FILTER,
        "max_stops must be 0, 1 or 2 (Google's stops filter), got {max_stops}"
    );
    Ok(max_stops)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PriceLevel {
    Low,
    Typical,
    High,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PriceInsight {
    pub lowest: Option<i64>,
    pub typical_low: Option<i64>,
    pub typical_high: Option<i64>,
    pub history: Vec<(NaiveDate, i64)>,
}

impl PriceInsight {
    pub fn level(&self, price: i64) -> Option<PriceLevel> {
        let (low, high) = (self.typical_low?, self.typical_high?);
        Some(if price < low {
            PriceLevel::Low
        } else if price > high {
            PriceLevel::High
        } else {
            PriceLevel::Typical
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchResult {
    pub itineraries: Vec<Itinerary>,
    pub insight: Option<PriceInsight>,
    pub google_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalendarQuery {
    pub origin: String,
    pub destination: Option<String>,
    pub month: NaiveDate,
    pub round_trip: bool,
    pub currency: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatePrice {
    pub origin: String,
    pub destination: String,
    pub depart: NaiveDate,
    pub ret: Option<NaiveDate>,
    pub price: i64,
    pub transfers: u8,
    pub airline: Option<String>,
}

#[derive(thiserror::Error, Debug)]
pub enum SourceError {
    #[error("not supported")]
    Unsupported,
    #[error("http: {0}")]
    Http(String),
    #[error("parse: {0}")]
    Parse(String),
    #[error("blocked: {0}")]
    Blocked(String),
    #[error("no results")]
    Empty,
    #[error("not configured: {0}")]
    NotConfigured(&'static str),
}

#[async_trait]
pub trait FareSource: Send + Sync {
    fn name(&self) -> &'static str;
    async fn search(&self, q: &SearchQuery) -> Result<SearchResult, SourceError>;
    async fn return_options(
        &self,
        _q: &SearchQuery,
        _outbound: &[Segment],
    ) -> Result<SearchResult, SourceError> {
        Err(SourceError::Unsupported)
    }
    async fn calendar(&self, q: &CalendarQuery) -> Result<Vec<DatePrice>, SourceError>;
    async fn month_matrix(&self, _q: &CalendarQuery) -> Result<Vec<DatePrice>, SourceError> {
        Err(SourceError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn insight(low: Option<i64>, high: Option<i64>) -> PriceInsight {
        PriceInsight {
            lowest: None,
            typical_low: low,
            typical_high: high,
            history: vec![],
        }
    }

    #[test]
    fn level_compares_against_band() {
        let i = insight(Some(100), Some(200));
        assert_eq!(i.level(99), Some(PriceLevel::Low));
        assert_eq!(i.level(100), Some(PriceLevel::Typical));
        assert_eq!(i.level(200), Some(PriceLevel::Typical));
        assert_eq!(i.level(201), Some(PriceLevel::High));
    }

    #[test]
    fn level_is_none_without_band() {
        assert_eq!(insight(None, Some(200)).level(150), None);
        assert_eq!(insight(Some(100), None).level(150), None);
    }
}
