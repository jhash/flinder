use async_trait::async_trait;
use chrono::NaiveDate;
use flinder_core::{CalendarQuery, DatePrice, FareSource, SearchQuery, SearchResult, SourceError};
use serde_json::Value;

use crate::http::HttpClient;

const DEFAULT_BASE_URL: &str = "https://api.travelpayouts.com";
const ENDPOINT: &str = "/aviasales/v3/prices_for_dates";
const MONTH_MATRIX: &str = "/v2/prices/month-matrix";

pub struct Travelpayouts {
    http: HttpClient,
    token: Option<String>,
    base_url: String,
}

impl std::fmt::Debug for Travelpayouts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Travelpayouts")
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

impl Travelpayouts {
    pub fn new(http: HttpClient, token: Option<String>) -> Self {
        Self {
            http,
            token,
            base_url: DEFAULT_BASE_URL.into(),
        }
    }

    pub fn with_base_url(mut self, url: String) -> Self {
        self.base_url = url;
        self
    }

    fn calendar_url(&self, q: &CalendarQuery) -> Result<String, SourceError> {
        let mut url = reqwest::Url::parse(&format!("{}{ENDPOINT}", self.base_url))
            .map_err(|e| SourceError::Http(e.to_string()))?;
        {
            let mut params = url.query_pairs_mut();
            params.append_pair("origin", &q.origin);
            if let Some(destination) = &q.destination {
                params.append_pair("destination", destination);
            }
            params.append_pair("departure_at", &q.month.format("%Y-%m").to_string());
            params.append_pair("one_way", if q.round_trip { "false" } else { "true" });
            params.append_pair("currency", &q.currency.to_lowercase());
            params.append_pair("sorting", "price");
            params.append_pair("limit", "1000");
            params.append_pair("unique", "false");
        }
        Ok(url.into())
    }

    fn month_matrix_url(
        &self,
        q: &CalendarQuery,
        destination: &str,
    ) -> Result<String, SourceError> {
        let mut url = reqwest::Url::parse(&format!("{}{MONTH_MATRIX}", self.base_url))
            .map_err(|e| SourceError::Http(e.to_string()))?;
        url.query_pairs_mut()
            .append_pair("origin", &q.origin)
            .append_pair("destination", destination)
            .append_pair("month", &q.month.format("%Y-%m-01").to_string())
            .append_pair("currency", &q.currency.to_lowercase())
            .append_pair("show_to_affiliates", "true");
        Ok(url.into())
    }

    fn token(&self) -> Result<&str, SourceError> {
        self.token
            .as_deref()
            .ok_or(SourceError::NotConfigured("travelpayouts_token"))
    }
}

fn parse_error(what: &str) -> SourceError {
    SourceError::Parse(what.into())
}

fn local_date(value: &Value) -> Result<Option<NaiveDate>, SourceError> {
    let Some(text) = value.as_str() else {
        return Ok(None);
    };
    text.get(..10)
        .and_then(|day| day.parse().ok())
        .map(Some)
        .ok_or_else(|| parse_error("bad timestamp"))
}

fn airport(entry: &Value, airport_key: &str, city_key: &str) -> Result<String, SourceError> {
    entry[airport_key]
        .as_str()
        .or_else(|| entry[city_key].as_str())
        .map(str::to_owned)
        .ok_or_else(|| parse_error("missing origin or destination"))
}

fn parse_entry(entry: &Value) -> Result<DatePrice, SourceError> {
    Ok(DatePrice {
        origin: airport(entry, "origin_airport", "origin")?,
        destination: airport(entry, "destination_airport", "destination")?,
        depart: local_date(&entry["departure_at"])?
            .ok_or_else(|| parse_error("missing departure_at"))?,
        ret: local_date(&entry["return_at"])?,
        price: entry["price"]
            .as_f64()
            .map(|p| p.round() as i64)
            .ok_or_else(|| parse_error("missing price"))?,
        transfers: entry["transfers"]
            .as_u64()
            .and_then(|t| u8::try_from(t).ok())
            .unwrap_or(0),
        airline: entry["airline"].as_str().map(str::to_owned),
    })
}

fn parse_matrix_entry(entry: &Value) -> Result<DatePrice, SourceError> {
    let text = |key: &str| {
        entry[key]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| parse_error("missing origin or destination"))
    };
    Ok(DatePrice {
        origin: text("origin")?,
        destination: text("destination")?,
        depart: local_date(&entry["depart_date"])?
            .ok_or_else(|| parse_error("missing depart_date"))?,
        ret: entry["return_date"]
            .as_str()
            .filter(|day| !day.is_empty())
            .and_then(|day| day.parse().ok()),
        price: entry["value"]
            .as_f64()
            .map(|p| p.round() as i64)
            .ok_or_else(|| parse_error("missing value"))?,
        transfers: entry["number_of_changes"]
            .as_u64()
            .and_then(|t| u8::try_from(t).ok())
            .unwrap_or(0),
        airline: None,
    })
}

fn data_rows(json: &str) -> Result<Vec<Value>, SourceError> {
    let mut root: Value =
        serde_json::from_str(json).map_err(|e| SourceError::Parse(e.to_string()))?;
    if root["success"].as_bool() != Some(true) {
        return Err(parse_error("response not successful"));
    }
    match root["data"].take() {
        Value::Array(rows) => Ok(rows),
        _ => Err(parse_error("missing data array")),
    }
}

pub fn parse_prices_for_dates(json: &str) -> Result<Vec<DatePrice>, SourceError> {
    data_rows(json)?.iter().map(parse_entry).collect()
}

pub fn parse_month_matrix(json: &str) -> Result<Vec<DatePrice>, SourceError> {
    data_rows(json)?.iter().map(parse_matrix_entry).collect()
}

#[async_trait]
impl FareSource for Travelpayouts {
    fn name(&self) -> &'static str {
        "travelpayouts"
    }

    async fn search(&self, _q: &SearchQuery) -> Result<SearchResult, SourceError> {
        Err(SourceError::Unsupported)
    }

    async fn calendar(&self, q: &CalendarQuery) -> Result<Vec<DatePrice>, SourceError> {
        let token = self.token()?;
        let body = self
            .http
            .get_text(&self.calendar_url(q)?, &[("X-Access-Token", token)])
            .await?;
        parse_prices_for_dates(&body)
    }

    async fn month_matrix(&self, q: &CalendarQuery) -> Result<Vec<DatePrice>, SourceError> {
        let destination = q.destination.as_deref().ok_or(SourceError::Unsupported)?;
        let token = self.token()?;
        let body = self
            .http
            .get_text(
                &self.month_matrix_url(q, destination)?,
                &[("X-Access-Token", token)],
            )
            .await?;
        parse_month_matrix(&body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(destination: Option<&str>, round_trip: bool) -> CalendarQuery {
        CalendarQuery {
            origin: "NYC".into(),
            destination: destination.map(Into::into),
            month: "2026-12-01".parse().unwrap(),
            round_trip,
            currency: "USD".into(),
        }
    }

    fn source() -> Travelpayouts {
        Travelpayouts::new(HttpClient::new().unwrap(), Some("tok".into()))
    }

    #[test]
    fn url_has_month_and_omits_destination_for_explore() {
        let url = source().calendar_url(&query(None, true)).unwrap();
        assert!(url.contains("departure_at=2026-12&"));
        assert!(url.contains("one_way=false"));
        assert!(!url.contains("destination="));
        assert!(!url.contains("tok"));
    }

    #[test]
    fn month_matrix_url_names_the_first_of_the_month() {
        let q = query(Some("LAX"), false);
        let url = source().month_matrix_url(&q, "LAX").unwrap();
        assert!(url.contains("/v2/prices/month-matrix?"), "{url}");
        assert!(
            url.contains("origin=NYC&destination=LAX&month=2026-12-01"),
            "{url}"
        );
        assert!(url.contains("show_to_affiliates=true"), "{url}");
        assert!(!url.contains("tok"));
    }

    #[test]
    fn url_includes_destination_and_one_way() {
        let url = source().calendar_url(&query(Some("LAX"), false)).unwrap();
        assert!(url.contains("destination=LAX"));
        assert!(url.contains("one_way=true"));
        assert!(url.contains("currency=usd"));
    }
}
