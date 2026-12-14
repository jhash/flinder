use chrono::NaiveDate;
use flinder_core::{CalendarQuery, DatePrice, FareSource, SourceError};
use flinder_sources::travelpayouts::{parse_month_matrix, parse_prices_for_dates};
use flinder_sources::{HttpClient, Travelpayouts};

const FIXTURE: &str = include_str!("fixtures/tp_prices_for_dates.json");
const MONTH_MATRIX: &str = include_str!("fixtures/tp_month_matrix.json");
const ONE_WAY_NYC: &str = include_str!("fixtures/tp_one_way_nyc_lax.json");

fn date(s: &str) -> NaiveDate {
    s.parse().unwrap()
}

fn month_query() -> CalendarQuery {
    CalendarQuery {
        origin: "NYC".into(),
        destination: None,
        month: date("2026-12-01"),
        round_trip: true,
        currency: "USD".into(),
    }
}

#[test]
fn parses_fixture_entries() {
    let prices = parse_prices_for_dates(FIXTURE).unwrap();
    assert_eq!(prices.len(), 4);
    assert_eq!(
        prices[0],
        DatePrice {
            origin: "JFK".into(),
            destination: "LAX".into(),
            depart: date("2026-12-10"),
            ret: Some(date("2026-12-17")),
            price: 184,
            transfers: 0,
            airline: Some("B6".into()),
        }
    );
    assert_eq!(prices[2].destination, "MIA");
}

#[test]
fn null_return_is_one_way() {
    let prices = parse_prices_for_dates(FIXTURE).unwrap();
    assert_eq!(prices[3].ret, None);
}

#[test]
fn local_date_is_kept_across_utc_boundary() {
    let prices = parse_prices_for_dates(FIXTURE).unwrap();
    assert_eq!(prices[3].depart, date("2026-12-20"));
}

#[test]
fn unsuccessful_response_is_parse_error() {
    let err = parse_prices_for_dates(r#"{"success":false,"error":"bad token"}"#).unwrap_err();
    assert!(matches!(err, SourceError::Parse(_)));
}

#[test]
fn garbage_is_parse_error() {
    let err = parse_prices_for_dates("not json").unwrap_err();
    assert!(matches!(err, SourceError::Parse(_)));
}

#[tokio::test]
async fn missing_token_is_not_configured() {
    let source = Travelpayouts::new(HttpClient::new().unwrap(), None);
    let err = source.calendar(&month_query()).await.unwrap_err();
    assert!(matches!(
        err,
        SourceError::NotConfigured("travelpayouts_token")
    ));
}

#[tokio::test]
async fn search_is_unsupported() {
    let source = Travelpayouts::new(HttpClient::new().unwrap(), Some("t".into()));
    let q = flinder_core::SearchQuery {
        origin: "JFK".into(),
        destination: "LAX".into(),
        dates: flinder_core::DatePair {
            depart: date("2026-12-10"),
            ret: None,
        },
        cabin: flinder_core::Cabin::Economy,
        passengers: flinder_core::Passengers {
            adults: 1,
            children: 0,
            infants_in_seat: 0,
            infants_on_lap: 0,
        },
        max_stops: None,
        currency: "USD".into(),
    };
    assert!(matches!(
        source.search(&q).await.unwrap_err(),
        SourceError::Unsupported
    ));
}

#[test]
fn debug_output_redacts_token() {
    let source = Travelpayouts::new(HttpClient::new().unwrap(), Some("s3cret-token".into()));
    assert!(!format!("{source:?}").contains("s3cret-token"));
}

#[test]
fn month_matrix_has_one_cheapest_row_per_day() {
    let days = parse_month_matrix(MONTH_MATRIX).unwrap();
    assert_eq!(days.len(), 30);
    let first = days.iter().min_by_key(|d| d.depart).unwrap();
    assert_eq!(first.depart, date("2026-12-01"));
    let cheapest = days.iter().min_by_key(|d| d.price).unwrap();
    assert_eq!(
        cheapest,
        &DatePrice {
            origin: "NYC".into(),
            destination: "LAX".into(),
            depart: date("2026-12-08"),
            ret: None,
            price: 143,
            transfers: 2,
            airline: None,
        }
    );
    assert!(days.iter().any(|d| d.destination == "ONT"));
}

#[test]
fn unsuccessful_month_matrix_is_parse_error() {
    let err = parse_month_matrix(r#"{"success":false,"data":[]}"#).unwrap_err();
    assert!(matches!(err, SourceError::Parse(_)));
}

#[tokio::test]
async fn month_matrix_needs_a_destination() {
    let source = Travelpayouts::new(HttpClient::new().unwrap(), Some("t".into()));
    let err = source.month_matrix(&month_query()).await.unwrap_err();
    assert!(matches!(err, SourceError::Unsupported));
}

#[test]
fn city_code_one_way_rows_name_the_real_airports() {
    let rows = parse_prices_for_dates(ONE_WAY_NYC).unwrap();
    assert_eq!(rows.len(), 27);
    let mut origins: Vec<&str> = rows.iter().map(|r| r.origin.as_str()).collect();
    origins.sort();
    origins.dedup();
    assert_eq!(origins, vec!["EWR", "JFK", "LGA", "SWF"]);
    let mut destinations: Vec<&str> = rows.iter().map(|r| r.destination.as_str()).collect();
    destinations.sort();
    destinations.dedup();
    assert_eq!(destinations, vec!["BUR", "LAX", "ONT"]);
    assert!(rows.iter().all(|r| r.ret.is_none()));
}
