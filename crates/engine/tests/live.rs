use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{Days, Local};
use flinder_core::{Cabin, DateSpec, FareSource, ReturnSpec, TripDates};
use flinder_engine::{Config, Engine, SearchRequest};
use flinder_sources::google::tfs::Info;
use flinder_sources::{GoogleFlights, HttpClient};
use flinder_store::Store;
use prost::Message;

fn tfs_of(url: &str) -> Info {
    let tfs = url
        .split_once("tfs=")
        .and_then(|(_, rest)| rest.split('&').next())
        .unwrap();
    Info::decode(URL_SAFE_NO_PAD.decode(tfs).unwrap().as_slice()).unwrap()
}

#[tokio::test]
#[ignore]
async fn live_round_trip_produces_a_booking_link_for_both_legs() {
    let depart = Local::now().date_naive() + Days::new(60);
    let google: Arc<dyn FareSource> = Arc::new(GoogleFlights::new(HttpClient::new().unwrap()));
    let engine = Engine::new(
        Store::open_memory().await.unwrap(),
        google,
        None,
        Config::default(),
    );
    let request = SearchRequest {
        max_stops: None,
        times: Default::default(),
        origins: vec!["JFK".into()],
        destination: "LAX".into(),
        dates: TripDates {
            depart: DateSpec::Exact(depart),
            ret: Some(ReturnSpec::Dates(DateSpec::Exact(depart + Days::new(7)))),
            min_nights: None,
        },
        cabin: Cabin::Economy,
        passengers: flinder_core::Passengers::adults(1),
    };

    let outcome = engine.search(&request).await.unwrap();

    let complete: Vec<_> = outcome
        .trips
        .iter()
        .filter(|t| t.trip.ret.is_some())
        .collect();
    assert!(!complete.is_empty(), "errors: {:?}", outcome.trip_errors);
    let info = tfs_of(&complete[0].trip.booking_url);
    assert_eq!(info.data.len(), 2);
    assert!(info.data.iter().all(|leg| !leg.selected.is_empty()));
    println!("{}", complete[0].trip.booking_url);
}
