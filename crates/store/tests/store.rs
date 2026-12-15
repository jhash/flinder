use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use flinder_core::{
    Cabin, CostBreakdown, DatePair, DateSpec, Itinerary, Money, Passengers, Preferences, Ranked,
    ReturnSpec, Segment, TripDates, TripTimes,
};
use flinder_store::{NewTrip, Observation, Slot, Store};

fn d(y: i32, m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, day).unwrap()
}

fn at(secs: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(1_800_000_000 + secs, 0).unwrap()
}

fn new_trip() -> NewTrip {
    NewTrip {
        name: "Lisbon".into(),
        origin: "JFK".into(),
        destination: "LIS".into(),
        dates: TripDates {
            depart: DateSpec::Range {
                from: d(2026, 11, 1),
                to: d(2026, 11, 10),
            },
            ret: Some(ReturnSpec::Length {
                min_nights: 5,
                max_nights: 8,
            }),
            min_nights: None,
        },
        cabin: Cabin::PremiumEconomy,
        passengers: Passengers {
            adults: 2,
            children: 1,
            infants_in_seat: 0,
            infants_on_lap: 1,
        },
        target_price: Some(600),
        alert_below_typical: false,
        alert_drop_pct: Some(15),
        times: serde_json::from_str(r#"{"ret":{"depart":"12:00-"}}"#).unwrap(),
        max_stops: Some(1),
    }
}

fn pair() -> DatePair {
    DatePair {
        depart: d(2026, 11, 3),
        ret: Some(d(2026, 11, 9)),
    }
}

fn ranked() -> Ranked {
    let t = |h| -> NaiveDateTime { d(2026, 11, 3).and_hms_opt(h, 0, 0).unwrap() };
    Ranked {
        itinerary: Itinerary {
            segments: vec![Segment {
                from: "JFK".into(),
                to: "LIS".into(),
                depart: t(18),
                arrive: t(23),
                duration_min: 400,
                carrier: "DL".into(),
                flight_number: "DL 1".into(),
            }],
            airline_names: vec!["Delta".into()],
            price: Money {
                amount: 450,
                currency: "USD".into(),
            },
            total_duration_min: 400,
            source: "google".into(),
            booking_url: None,
            selected_url: None,
        },
        cost: CostBreakdown {
            price: 450,
            time_cost: 0,
            stop_cost: 0,
            airport_cost: 0,
            red_eye_cost: 0,
            airline_bonus: -40,
            late_cost: 0,
            times_cost: 0,
            effective: 410,
            notes: vec!["n".into()],
        },
    }
}

fn observation(trip_id: i64, run_id: i64, secs: i64, dates: DatePair) -> Observation {
    Observation {
        trip_id,
        run_id,
        observed_at: at(secs),
        dates,
        cheapest_price: Some(430),
        best: Some(ranked()),
        typical_low: Some(400),
        typical_high: Some(700),
        source: "google".into(),
        error: None,
    }
}

#[tokio::test]
async fn trip_round_trips_with_dates_json() {
    let store = Store::open_memory().await.unwrap();
    let id = store.add_trip(new_trip()).await.unwrap();
    let trip = store.get_trip(id).await.unwrap().unwrap();
    let expected = new_trip();
    assert_eq!(trip.id, id);
    assert_eq!(trip.name, expected.name);
    assert_eq!(trip.origin, "JFK");
    assert_eq!(trip.destination, "LIS");
    assert_eq!(trip.dates, expected.dates);
    assert_eq!(trip.cabin, Cabin::PremiumEconomy);
    assert_eq!(trip.passengers, expected.passengers);
    assert_eq!(trip.times, expected.times);
    assert_ne!(trip.times, TripTimes::default());
    assert_eq!(trip.max_stops, Some(1));
    assert_eq!(trip.target_price, Some(600));
    assert!(!trip.alert_below_typical);
    assert_eq!(trip.alert_drop_pct, Some(15));
    assert!(trip.active);
    assert!(store.get_trip(id + 1).await.unwrap().is_none());
}

#[tokio::test]
async fn list_filters_active_and_delete_cascades() {
    let store = Store::open_memory().await.unwrap();
    let a = store.add_trip(new_trip()).await.unwrap();
    let b = store.add_trip(new_trip()).await.unwrap();
    store.set_trip_active(b, false).await.unwrap();
    assert_eq!(store.list_trips(false).await.unwrap().len(), 2);
    let active = store.list_trips(true).await.unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, a);

    let run = store.start_run(d(2026, 10, 1), Slot::Manual).await.unwrap();
    store
        .record_observation(&observation(a, run, 0, pair()))
        .await
        .unwrap();
    store.delete_trip(a).await.unwrap();
    assert!(store.get_trip(a).await.unwrap().is_none());
    assert!(store.observations(a).await.unwrap().is_empty());
}

async fn trip_with_history(store: &Store) -> i64 {
    let id = store.add_trip(new_trip()).await.unwrap();
    let run = store.start_run(d(2026, 10, 1), Slot::Manual).await.unwrap();
    store
        .record_observation(&observation(id, run, 0, pair()))
        .await
        .unwrap();
    store
        .mark_alert_sent(id, "target", &pair(), 400)
        .await
        .unwrap();
    store
        .upsert_google_history("JFK", "LIS", &pair(), &[(d(2026, 9, 1), 500)])
        .await
        .unwrap();
    id
}

#[tokio::test]
async fn delete_trip_removes_observations_and_alerts_but_keeps_shared_google_history() {
    let store = Store::open_memory().await.unwrap();
    let id = trip_with_history(&store).await;
    let other = trip_with_history(&store).await;
    assert!(store.delete_trip(id).await.unwrap());
    assert!(store.get_trip(id).await.unwrap().is_none());
    assert!(store.observations(id).await.unwrap().is_empty());
    assert!(
        !store
            .mark_alert_sent(other, "target", &pair(), 400)
            .await
            .unwrap()
    );
    assert_eq!(store.observations(other).await.unwrap().len(), 1);
    assert_eq!(
        store
            .google_history("JFK", "LIS", &pair())
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(!store.delete_trip(id).await.unwrap());
}

#[tokio::test]
async fn set_trip_active_reports_unknown_ids() {
    let store = Store::open_memory().await.unwrap();
    let id = store.add_trip(new_trip()).await.unwrap();
    assert!(store.set_trip_active(id, false).await.unwrap());
    assert!(!store.get_trip(id).await.unwrap().unwrap().active);
    assert!(!store.set_trip_active(id + 1, false).await.unwrap());
}

#[tokio::test]
async fn update_trip_replaces_the_config_and_optionally_resets_history() {
    let store = Store::open_memory().await.unwrap();
    let id = trip_with_history(&store).await;
    let renamed = NewTrip {
        name: "Renamed".into(),
        ..new_trip()
    };
    assert!(store.update_trip(id, &renamed, false).await.unwrap());
    let trip = store.get_trip(id).await.unwrap().unwrap();
    assert_eq!(trip.name, "Renamed");
    assert_eq!(store.observations(id).await.unwrap().len(), 1);

    assert_eq!(trip.max_stops, Some(1));

    let solo = NewTrip {
        passengers: Passengers::adults(1),
        times: TripTimes::default(),
        target_price: None,
        max_stops: None,
        ..renamed
    };
    assert!(store.update_trip(id, &solo, true).await.unwrap());
    let trip = store.get_trip(id).await.unwrap().unwrap();
    assert_eq!(trip.passengers, Passengers::adults(1));
    assert_eq!(trip.times, TripTimes::default());
    assert_eq!(trip.target_price, None);
    assert_eq!(trip.max_stops, None);
    assert!(store.observations(id).await.unwrap().is_empty());
    assert!(
        store
            .mark_alert_sent(id, "target", &pair(), 400)
            .await
            .unwrap()
    );
    assert_eq!(
        store
            .google_history("JFK", "LIS", &pair())
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(!store.update_trip(id + 100, &solo, true).await.unwrap());
}

#[tokio::test]
async fn observations_are_ordered_by_time_and_round_trip() {
    let store = Store::open_memory().await.unwrap();
    let trip = store.add_trip(new_trip()).await.unwrap();
    let run = store
        .start_run(d(2026, 10, 1), Slot::Morning)
        .await
        .unwrap();
    let late = observation(trip, run, 100, pair());
    let early = Observation {
        best: None,
        cheapest_price: None,
        error: Some("boom".into()),
        dates: DatePair {
            depart: d(2026, 11, 3),
            ret: None,
        },
        ..observation(trip, run, 0, pair())
    };
    store.record_observation(&late).await.unwrap();
    store.record_observation(&early).await.unwrap();

    let got = store.observations(trip).await.unwrap();
    assert_eq!(got, vec![early.clone(), late.clone()]);

    let latest = store.latest_observation(trip, &pair()).await.unwrap();
    assert_eq!(latest, Some(late));
    let none = store
        .latest_observation(
            trip,
            &DatePair {
                depart: d(2027, 1, 1),
                ret: None,
            },
        )
        .await
        .unwrap();
    assert!(none.is_none());
}

#[tokio::test]
async fn slot_done_tracks_successful_non_manual_runs() {
    let store = Store::open_memory().await.unwrap();
    let day = d(2026, 10, 1);
    assert!(!store.slot_done(day, Slot::Morning).await.unwrap());

    let run = store.start_run(day, Slot::Morning).await.unwrap();
    assert!(!store.slot_done(day, Slot::Morning).await.unwrap());
    store.finish_run(run, "ok", None).await.unwrap();
    assert!(store.slot_done(day, Slot::Morning).await.unwrap());
    assert!(!store.slot_done(day, Slot::Evening).await.unwrap());

    let failed = store.start_run(day, Slot::Evening).await.unwrap();
    store
        .finish_run(failed, "failed", Some("net"))
        .await
        .unwrap();
    assert!(!store.slot_done(day, Slot::Evening).await.unwrap());

    let manual = store.start_run(day, Slot::Manual).await.unwrap();
    store.finish_run(manual, "ok", None).await.unwrap();
    assert!(!store.slot_done(day, Slot::Manual).await.unwrap());

    let runs = store.recent_runs(10).await.unwrap();
    assert_eq!(runs.len(), 3);
    assert_eq!(runs[0].id, manual);
    assert_eq!(runs[1].detail.as_deref(), Some("net"));
    assert_eq!(runs[1].status, "failed");
    assert!(runs[1].finished_at.is_some());
    assert_eq!(runs[2].slot, "morning");
    assert_eq!(runs[2].slot_date, day);
    assert_eq!(store.recent_runs(1).await.unwrap().len(), 1);
}

#[tokio::test]
async fn mark_alert_sent_is_once_per_key() {
    let store = Store::open_memory().await.unwrap();
    let trip = store.add_trip(new_trip()).await.unwrap();
    assert!(
        store
            .mark_alert_sent(trip, "target", &pair(), 400)
            .await
            .unwrap()
    );
    assert!(
        !store
            .mark_alert_sent(trip, "target", &pair(), 400)
            .await
            .unwrap()
    );
    assert!(
        store
            .mark_alert_sent(trip, "target", &pair(), 390)
            .await
            .unwrap()
    );
    assert!(
        store
            .mark_alert_sent(trip, "drop", &pair(), 400)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn unmark_alert_allows_resend() {
    let store = Store::open_memory().await.unwrap();
    let trip = store.add_trip(new_trip()).await.unwrap();
    assert!(
        store
            .mark_alert_sent(trip, "target", &pair(), 400)
            .await
            .unwrap()
    );
    store
        .unmark_alert(trip, "target", &pair(), 400)
        .await
        .unwrap();
    assert!(
        store
            .mark_alert_sent(trip, "target", &pair(), 400)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn prefs_seed_default_then_persist() {
    let store = Store::open_memory().await.unwrap();
    assert_eq!(store.load_prefs().await.unwrap(), Preferences::default());
    let changed = Preferences {
        time_value_per_hour: 99,
        ..Preferences::default()
    };
    store.save_prefs(&changed).await.unwrap();
    assert_eq!(store.load_prefs().await.unwrap(), changed);
    let again = Preferences {
        stop_penalty: 1,
        ..changed
    };
    store.save_prefs(&again).await.unwrap();
    assert_eq!(store.load_prefs().await.unwrap(), again);
}

#[tokio::test]
async fn google_history_upsert_is_idempotent() {
    let store = Store::open_memory().await.unwrap();
    let history = vec![(d(2026, 9, 1), 500), (d(2026, 9, 2), 480)];
    store
        .upsert_google_history("JFK", "LIS", &pair(), &history)
        .await
        .unwrap();
    store
        .upsert_google_history("JFK", "LIS", &pair(), &history)
        .await
        .unwrap();
    let revised = vec![(d(2026, 9, 2), 470)];
    store
        .upsert_google_history("JFK", "LIS", &pair(), &revised)
        .await
        .unwrap();
    assert_eq!(
        store.google_history("JFK", "LIS", &pair()).await.unwrap(),
        vec![(d(2026, 9, 1), 500), (d(2026, 9, 2), 470)]
    );
    let one_way = DatePair {
        depart: d(2026, 11, 3),
        ret: None,
    };
    assert!(
        store
            .google_history("JFK", "LIS", &one_way)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn watchlist_starts_empty() {
    let store = Store::open_memory().await.unwrap();
    assert!(store.watchlist().await.unwrap().is_empty());
}

#[tokio::test]
async fn open_creates_parent_dirs_and_reopens() {
    let dir = std::env::temp_dir().join(format!("flinder-store-{}", std::process::id()));
    let path = dir.join("nested/flinder.db");
    let id = {
        let store = Store::open(&path).await.unwrap();
        store.add_trip(new_trip()).await.unwrap()
    };
    let store = Store::open(&path).await.unwrap();
    assert!(store.get_trip(id).await.unwrap().is_some());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn load_prefs_never_clobbers_saved_prefs() {
    let store = Store::open_memory().await.unwrap();
    let custom = Preferences {
        time_value_per_hour: 123,
        ..Preferences::default()
    };
    store.save_prefs(&custom).await.unwrap();
    assert_eq!(store.load_prefs().await.unwrap(), custom);
    assert_eq!(store.load_prefs().await.unwrap(), custom);
}

#[tokio::test]
async fn finish_run_rejects_unknown_run() {
    let store = Store::open_memory().await.unwrap();
    assert!(store.finish_run(999, "ok", None).await.is_err());
}

#[tokio::test]
async fn watchlist_round_trips_and_replaces() {
    let store = Store::open_memory().await.unwrap();
    store.add_watchlist("LIS", Some("wine")).await.unwrap();
    store.add_watchlist("AUS", None).await.unwrap();
    store.add_watchlist("LIS", None).await.unwrap();
    assert_eq!(store.watchlist().await.unwrap(), vec!["AUS", "LIS"]);
}

#[tokio::test]
async fn a_database_with_an_unknown_newer_migration_still_opens() {
    let dir = std::env::temp_dir().join(format!("flinder-downgrade-{}", std::process::id()));
    let path = dir.join("flinder.db");
    let _ = std::fs::remove_dir_all(&dir);
    let store = Store::open(&path).await.unwrap();
    let id = store.add_trip(new_trip()).await.unwrap();
    drop(store);
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&path);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time)
         VALUES (9999, 'from a newer build', 1, x'00', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
    let reopened = Store::open(&path).await.unwrap();
    assert_eq!(reopened.list_trips(false).await.unwrap().len(), 1);
    assert!(reopened.get_trip(id).await.unwrap().is_some());
    let _ = std::fs::remove_dir_all(&dir);
}
