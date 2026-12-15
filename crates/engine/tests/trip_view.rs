use std::sync::Arc;

use chrono::{TimeZone, Utc};
use flinder_core::{Cabin, DateSpec, FareSource, Preferences, PriceLevel, TripDates, rank};
use flinder_engine::testing::{FakeSource, itinerary, pair};
use flinder_engine::{Config, Engine, latest_best};
use flinder_store::{NewTrip, Observation, Slot, Store};

async fn engine() -> Engine {
    let store = Store::open_memory().await.unwrap();
    let google: Arc<dyn FareSource> = Arc::new(FakeSource::new());
    Engine::new(store, google, None, Config::default())
}

fn observation(run_id: i64, day: &str, origin: &str, price: i64, extra_hours: u32) -> Observation {
    let mut trip = itinerary(origin, "LAX", price);
    trip.total_duration_min += extra_hours * 60;
    Observation {
        trip_id: 1,
        run_id,
        observed_at: Utc
            .with_ymd_and_hms(2030, 3, run_id as u32, 12, 0, 0)
            .unwrap(),
        dates: pair(day, None),
        cheapest_price: Some(price),
        best: rank(vec![trip], &Preferences::default()).into_iter().next(),
        typical_low: Some(250),
        typical_high: Some(400),
        source: "google".into(),
        error: None,
    }
}

#[test]
fn latest_best_is_the_lowest_effective_cost_of_the_latest_run() {
    let observations = vec![
        observation(1, "2030-06-10", "JFK", 100, 0),
        observation(2, "2030-06-10", "JFK", 300, 10),
        observation(2, "2030-06-11", "JFK", 320, 0),
    ];

    let best = latest_best(&observations).unwrap();

    assert_eq!(best.dates, pair("2030-06-11", None));
    assert_eq!(best.price, 320);
    assert_eq!(
        best.effective,
        observations[2].best.as_ref().map(|b| b.cost.effective)
    );
    assert_eq!(best.level, Some(PriceLevel::Typical));
}

#[test]
fn latest_best_is_none_without_observations() {
    assert!(latest_best(&[]).is_none());
}

#[tokio::test]
async fn trip_series_merges_stored_google_history() {
    let engine = engine().await;
    let id = engine
        .store
        .add_trip(NewTrip {
            max_stops: None,
            times: Default::default(),
            name: "T".into(),
            origin: String::new(),
            destination: "LAX".into(),
            dates: TripDates {
                depart: DateSpec::Exact("2030-06-10".parse().unwrap()),
                ret: None,
                min_nights: None,
            },
            cabin: Cabin::Economy,
            passengers: flinder_core::Passengers::adults(1),
            target_price: None,
            alert_below_typical: false,
            alert_drop_pct: None,
        })
        .await
        .unwrap();
    let run = engine
        .store
        .start_run("2030-03-01".parse().unwrap(), Slot::Manual)
        .await
        .unwrap();
    let mut seen = observation(1, "2030-06-10", "LGA", 300, 0);
    seen.trip_id = id;
    seen.run_id = run;
    engine.store.record_observation(&seen).await.unwrap();
    engine
        .store
        .upsert_google_history(
            "LGA",
            "LAX",
            &pair("2030-06-10", None),
            &[("2030-02-20".parse().unwrap(), 280)],
        )
        .await
        .unwrap();
    let trip = engine.store.get_trip(id).await.unwrap().unwrap();
    let observations = engine.store.observations(id).await.unwrap();

    let series = engine.trip_series(&trip, &observations).await.unwrap();

    let points: Vec<_> = series.iter().map(|p| (p.at.to_string(), p.price)).collect();
    assert_eq!(
        points,
        vec![
            ("2030-02-20".to_string(), 280),
            ("2030-03-01".to_string(), 300)
        ]
    );
}
