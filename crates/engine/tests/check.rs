use std::sync::Arc;

use chrono::{DateTime, Local, TimeZone};
use flinder_core::{Cabin, DateSpec, FareSource, TripDates};
use flinder_engine::testing::{FakeSource, flight, insight, itinerary, pair};
use flinder_engine::{CheckMode, Config, Engine, Notification, Notifier, RecordingNotifier};
use flinder_store::{NewTrip, Slot, Store};

fn at(day: u32, hour: u32, min: u32) -> DateTime<Local> {
    Local
        .with_ymd_and_hms(2030, 3, day, hour, min, 0)
        .single()
        .unwrap()
}

fn lock_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("flinder-check-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn engine(google: Arc<FakeSource>, name: &str) -> Engine {
    let store = Store::open_memory().await.unwrap();
    let google: Arc<dyn FareSource> = google;
    let mut engine = Engine::new(store, google, None, Config::default());
    engine.lock_dir = lock_dir(name);
    engine
}

fn new_trip(name: &str, origin: &str, target: Option<i64>) -> NewTrip {
    NewTrip {
        max_stops: None,
        times: Default::default(),
        name: name.into(),
        origin: origin.into(),
        destination: "LAX".into(),
        dates: TripDates {
            depart: DateSpec::Exact("2030-06-10".parse().unwrap()),
            ret: None,
            min_nights: None,
        },
        cabin: Cabin::Economy,
        passengers: flinder_core::Passengers::adults(1),
        target_price: target,
        alert_below_typical: false,
        alert_drop_pct: None,
    }
}

fn day() -> flinder_core::DatePair {
    pair("2030-06-10", None)
}

fn source_with(price: i64) -> FakeSource {
    FakeSource::new().with_itineraries("JFK", "LAX", day(), vec![itinerary("JFK", "LAX", price)])
}

#[tokio::test]
async fn scheduled_check_runs_once_per_slot() {
    let engine = engine(Arc::new(source_with(300)), "once").await;
    engine
        .store
        .add_trip(new_trip("T", "JFK", None))
        .await
        .unwrap();
    let notifier = RecordingNotifier::default();

    let first = engine
        .check(CheckMode::Scheduled, at(5, 7, 0), &notifier)
        .await
        .unwrap();
    assert!(first.run_id.is_some());
    assert_eq!(first.trips, 1);
    assert_eq!(first.observations, 1);
    assert_eq!(first.errors, 0);

    let second = engine
        .check(CheckMode::Scheduled, at(5, 9, 0), &notifier)
        .await
        .unwrap();
    assert_eq!(second.skipped.as_deref(), Some("already checked"));
    assert_eq!(second.run_id, None);

    let evening = engine
        .check(CheckMode::Scheduled, at(5, 19, 0), &notifier)
        .await
        .unwrap();
    assert!(evening.skipped.is_none());
}

#[tokio::test]
async fn outside_windows_is_skipped() {
    let engine = engine(Arc::new(source_with(300)), "outside").await;
    let report = engine
        .check(
            CheckMode::Scheduled,
            at(5, 14, 0),
            &RecordingNotifier::default(),
        )
        .await
        .unwrap();
    assert_eq!(report.skipped.as_deref(), Some("outside check windows"));
    assert_eq!(report.run_id, None);
}

#[tokio::test]
async fn failed_run_allows_retry() {
    let engine = engine(Arc::new(FakeSource::new()), "retry").await;
    engine
        .store
        .add_trip(new_trip("T", "JFK", None))
        .await
        .unwrap();
    let notifier = RecordingNotifier::default();

    let first = engine
        .check(CheckMode::Scheduled, at(5, 7, 0), &notifier)
        .await
        .unwrap();
    assert_eq!(first.errors, 1);
    let runs = engine.store.recent_runs(5).await.unwrap();
    assert_eq!(runs[0].status, "failed");

    let second = engine
        .check(CheckMode::Scheduled, at(5, 8, 0), &notifier)
        .await
        .unwrap();
    assert!(second.skipped.is_none());
    assert_eq!(engine.store.recent_runs(5).await.unwrap().len(), 2);
}

#[tokio::test]
async fn partial_status_when_some_pairs_error() {
    let other = pair("2030-06-11", None);
    let google = Arc::new(source_with(300).with_failure("JFK", "LAX", other, "boom"));
    let engine = engine(google, "partial").await;
    let mut trip = new_trip("T", "JFK", None);
    trip.dates.depart = DateSpec::Range {
        from: "2030-06-10".parse().unwrap(),
        to: "2030-06-11".parse().unwrap(),
    };
    engine.store.add_trip(trip).await.unwrap();

    let report = engine
        .check(
            CheckMode::Scheduled,
            at(5, 7, 0),
            &RecordingNotifier::default(),
        )
        .await
        .unwrap();

    assert_eq!(report.observations, 2);
    assert_eq!(report.errors, 1);
    let runs = engine.store.recent_runs(1).await.unwrap();
    assert_eq!(runs[0].status, "partial");
    assert!(
        engine
            .store
            .slot_done(at(5, 7, 0).date_naive(), Slot::Morning)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn force_always_runs() {
    let engine = engine(Arc::new(source_with(300)), "force").await;
    engine
        .store
        .add_trip(new_trip("T", "JFK", None))
        .await
        .unwrap();
    let notifier = RecordingNotifier::default();

    for _ in 0..2 {
        let report = engine
            .check(CheckMode::Force, at(5, 14, 0), &notifier)
            .await
            .unwrap();
        assert!(report.skipped.is_none());
    }
    let runs = engine.store.recent_runs(5).await.unwrap();
    assert_eq!(runs.len(), 2);
    assert!(runs.iter().all(|r| r.slot == "manual"));

    let scheduled = engine
        .check(CheckMode::Scheduled, at(5, 7, 0), &notifier)
        .await
        .unwrap();
    assert!(scheduled.skipped.is_none());
}

#[tokio::test]
async fn paused_trips_are_not_checked_and_send_no_alerts() {
    let engine = engine(Arc::new(source_with(300)), "paused").await;
    let paused = engine
        .store
        .add_trip(new_trip("Paused", "JFK", Some(400)))
        .await
        .unwrap();
    let active = engine
        .store
        .add_trip(new_trip("Active", "JFK", None))
        .await
        .unwrap();
    assert!(engine.store.set_trip_active(paused, false).await.unwrap());
    let notifier = RecordingNotifier::default();

    let report = engine
        .check(CheckMode::Scheduled, at(5, 7, 0), &notifier)
        .await
        .unwrap();
    assert_eq!(report.trips, 1);
    assert_eq!(report.alerts, 0);
    assert!(notifier.0.lock().unwrap().is_empty());
    assert!(engine.store.observations(paused).await.unwrap().is_empty());
    assert_eq!(engine.store.observations(active).await.unwrap().len(), 1);
}

#[tokio::test]
async fn alert_sent_once_per_price_and_again_for_lower() {
    let google = Arc::new(source_with(300));
    let engine = engine(google.clone(), "alerts").await;
    engine
        .store
        .add_trip(new_trip("NYC to LA", "JFK", Some(400)))
        .await
        .unwrap();
    let notifier = RecordingNotifier::default();

    let first = engine
        .check(CheckMode::Force, at(5, 7, 0), &notifier)
        .await
        .unwrap();
    assert_eq!(first.alerts, 1);
    let second = engine
        .check(CheckMode::Force, at(5, 8, 0), &notifier)
        .await
        .unwrap();
    assert_eq!(second.alerts, 0);
    assert_eq!(notifier.0.lock().unwrap().len(), 1);

    let cheaper = Arc::new(source_with(250));
    let mut engine = engine;
    engine.google = cheaper;
    let third = engine
        .check(CheckMode::Force, at(5, 9, 0), &notifier)
        .await
        .unwrap();
    assert_eq!(third.alerts, 1);

    let sent = notifier.0.lock().unwrap();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].title, "NYC to LA");
    assert_eq!(sent[0].body, "JFK→LAX 2030-06-10 $300 (below target)");
    assert!(sent[1].body.contains("$250"));
}

#[tokio::test]
async fn evaluation_uses_previous_observation_from_before_this_run() {
    let engine = engine(Arc::new(source_with(300)), "previous").await;
    let mut trip = new_trip("T", "JFK", None);
    trip.alert_drop_pct = Some(10);
    engine.store.add_trip(trip).await.unwrap();
    let notifier = RecordingNotifier::default();

    let first = engine
        .check(CheckMode::Force, at(5, 7, 0), &notifier)
        .await
        .unwrap();
    assert_eq!(first.alerts, 0);

    let mut engine = engine;
    engine.google = Arc::new(source_with(200));
    let second = engine
        .check(CheckMode::Force, at(5, 8, 0), &notifier)
        .await
        .unwrap();
    assert_eq!(second.alerts, 1);
    assert!(
        notifier.0.lock().unwrap()[0]
            .body
            .contains("(down from $300")
    );
}

#[tokio::test]
async fn history_is_upserted_and_band_recorded() {
    let mut band = insight(200);
    band.typical_high = Some(400);
    band.history = vec![("2030-03-01".parse().unwrap(), 210)];
    let google = Arc::new(FakeSource::new().with_result(
        "JFK",
        "LAX",
        day(),
        flinder_core::SearchResult {
            itineraries: vec![itinerary("JFK", "LAX", 300)],
            insight: Some(band),
            google_url: None,
        },
    ));
    let engine = engine(google, "history").await;
    let id = engine
        .store
        .add_trip(new_trip("T", "JFK", None))
        .await
        .unwrap();

    engine
        .check(CheckMode::Force, at(5, 7, 0), &RecordingNotifier::default())
        .await
        .unwrap();

    let history = engine
        .store
        .google_history("JFK", "LAX", &day())
        .await
        .unwrap();
    assert_eq!(history.len(), 1);
    let obs = engine.store.observations(id).await.unwrap();
    assert_eq!(obs[0].typical_low, Some(200));
    assert_eq!(obs[0].typical_high, Some(400));
    assert_eq!(obs[0].cheapest_price, Some(300));
    assert_eq!(obs[0].source, "google");
}

#[tokio::test]
async fn home_trip_searches_home_airports_and_names_home() {
    let google = Arc::new(source_with(300));
    let engine = engine(google.clone(), "home").await;
    engine
        .store
        .add_trip(new_trip("Home", "", Some(400)))
        .await
        .unwrap();
    let notifier = RecordingNotifier::default();

    engine
        .check(CheckMode::Force, at(5, 7, 0), &notifier)
        .await
        .unwrap();

    let mut origins: Vec<String> = google
        .search_calls()
        .into_iter()
        .map(|q| q.origin)
        .collect();
    origins.sort();
    assert_eq!(origins, vec!["/m/02_286", "EWR", "JFK", "LGA"]);
    assert!(notifier.0.lock().unwrap()[0].body.starts_with("home→LAX"));
}

#[tokio::test]
async fn trip_failure_does_not_abort_other_trips() {
    let google = Arc::new(source_with(300));
    let engine = engine(google, "isolate").await;
    engine
        .store
        .add_trip(new_trip("Bad", "SFO", None))
        .await
        .unwrap();
    engine
        .store
        .add_trip(new_trip("Good", "JFK", None))
        .await
        .unwrap();

    let report = engine
        .check(CheckMode::Force, at(5, 7, 0), &RecordingNotifier::default())
        .await
        .unwrap();

    assert_eq!(report.trips, 2);
    assert_eq!(report.errors, 1);
    assert_eq!(report.observations, 2);
    let runs = engine.store.recent_runs(1).await.unwrap();
    assert_eq!(runs[0].status, "partial");
}

fn write_lock(engine: &Engine, pid: Option<u32>, age: std::time::Duration, now: DateTime<Local>) {
    let lock = engine.lock_dir.join("check.lock");
    std::fs::write(&lock, pid.map(|p| p.to_string()).unwrap_or_default()).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&lock)
        .unwrap()
        .set_modified(std::time::SystemTime::from(now) - age)
        .unwrap();
}

fn dead_pid() -> u32 {
    let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
    let pid = child.id();
    child.wait().unwrap();
    pid
}

const MINUTE: std::time::Duration = std::time::Duration::from_secs(60);
const HOUR: std::time::Duration = std::time::Duration::from_secs(3600);

#[tokio::test]
async fn lock_held_by_a_live_process_skips_even_after_hours() {
    let engine = engine(Arc::new(source_with(300)), "lock-live").await;
    let now = at(5, 7, 0);
    write_lock(&engine, Some(std::process::id()), 3 * HOUR, now);

    let report = engine
        .check(CheckMode::Force, now, &RecordingNotifier::default())
        .await
        .unwrap();

    assert_eq!(report.skipped.as_deref(), Some("another check running"));
    assert!(engine.lock_dir.join("check.lock").exists());
}

#[tokio::test]
async fn lock_left_by_a_dead_process_is_replaced_at_once() {
    let engine = engine(Arc::new(source_with(300)), "lock-dead").await;
    let now = at(5, 7, 0);
    write_lock(&engine, Some(dead_pid()), MINUTE, now);

    let report = engine
        .check(CheckMode::Force, now, &RecordingNotifier::default())
        .await
        .unwrap();

    assert!(report.skipped.is_none());
    assert!(!engine.lock_dir.join("check.lock").exists());
}

#[tokio::test]
async fn lock_older_than_six_hours_is_replaced_even_with_a_live_pid() {
    let engine = engine(Arc::new(source_with(300)), "lock-ancient").await;
    let now = at(5, 7, 0);
    write_lock(&engine, Some(std::process::id()), 7 * HOUR, now);

    let report = engine
        .check(CheckMode::Force, now, &RecordingNotifier::default())
        .await
        .unwrap();

    assert!(report.skipped.is_none());
}

#[tokio::test]
async fn lock_without_a_pid_falls_back_to_age() {
    let engine = engine(Arc::new(source_with(300)), "lock-nopid").await;
    let now = at(5, 7, 0);
    let notifier = RecordingNotifier::default();

    write_lock(&engine, None, 3 * HOUR, now);
    let skipped = engine
        .check(CheckMode::Force, now, &notifier)
        .await
        .unwrap();
    assert_eq!(skipped.skipped.as_deref(), Some("another check running"));

    write_lock(&engine, None, 7 * HOUR, now);
    let ran = engine
        .check(CheckMode::Force, now, &notifier)
        .await
        .unwrap();
    assert!(ran.skipped.is_none());
}

struct LockProbe {
    lock: std::path::PathBuf,
    seen: std::sync::Mutex<Vec<(String, std::time::SystemTime)>>,
}

impl Notifier for LockProbe {
    fn notify(&self, _: &Notification) -> anyhow::Result<()> {
        let pid = std::fs::read_to_string(&self.lock)?;
        let modified = std::fs::metadata(&self.lock)?.modified()?;
        self.seen.lock().unwrap().push((pid, modified));
        std::fs::File::options()
            .write(true)
            .open(&self.lock)?
            .set_modified(std::time::SystemTime::UNIX_EPOCH)?;
        Ok(())
    }
}

#[tokio::test]
async fn running_check_writes_its_pid_and_touches_the_lock_after_each_trip() {
    let engine = engine(Arc::new(source_with(300)), "lock-touch").await;
    for name in ["One", "Two"] {
        engine
            .store
            .add_trip(new_trip(name, "JFK", Some(400)))
            .await
            .unwrap();
    }
    let probe = LockProbe {
        lock: engine.lock_dir.join("check.lock"),
        seen: Default::default(),
    };

    let report = engine
        .check(CheckMode::Force, at(5, 7, 0), &probe)
        .await
        .unwrap();

    assert_eq!(report.alerts, 2);
    let seen = probe.seen.lock().unwrap();
    assert!(
        seen.iter()
            .all(|(pid, _)| pid.trim() == std::process::id().to_string())
    );
    assert!(seen[1].1 > std::time::SystemTime::UNIX_EPOCH + HOUR);
}

struct FailingNotifier;

impl Notifier for FailingNotifier {
    fn notify(&self, _: &Notification) -> anyhow::Result<()> {
        anyhow::bail!("notifier down")
    }
}

#[tokio::test]
async fn failed_notification_is_retried_next_run() {
    let engine = engine(Arc::new(source_with(300)), "notify-fail").await;
    engine
        .store
        .add_trip(new_trip("T", "JFK", Some(400)))
        .await
        .unwrap();

    let failed = engine
        .check(CheckMode::Force, at(5, 7, 0), &FailingNotifier)
        .await
        .unwrap();
    assert_eq!(failed.alerts, 0);

    let notifier = RecordingNotifier::default();
    let retried = engine
        .check(CheckMode::Force, at(5, 8, 0), &notifier)
        .await
        .unwrap();
    assert_eq!(retried.alerts, 1);
    assert_eq!(notifier.0.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn no_run_is_left_running() {
    let engine = engine(Arc::new(source_with(300)), "no-running").await;
    engine
        .store
        .add_trip(new_trip("Bad", "SFO", None))
        .await
        .unwrap();
    engine
        .store
        .add_trip(new_trip("Good", "JFK", None))
        .await
        .unwrap();
    let notifier = RecordingNotifier::default();
    engine
        .check(CheckMode::Force, at(5, 7, 0), &notifier)
        .await
        .unwrap();
    engine
        .check(CheckMode::Scheduled, at(5, 7, 0), &notifier)
        .await
        .unwrap();
    let runs = engine.store.recent_runs(10).await.unwrap();
    assert!(runs.iter().all(|r| r.status != "running"));
}

#[tokio::test]
async fn trip_with_failing_search_leaves_others_and_status_partial() {
    let google = Arc::new(source_with(300).with_failure("SFO", "LAX", day(), "boom"));
    let engine = engine(google, "search-fail").await;
    engine
        .store
        .add_trip(new_trip("Bad", "SFO", None))
        .await
        .unwrap();
    engine
        .store
        .add_trip(new_trip("Good", "JFK", None))
        .await
        .unwrap();

    let report = engine
        .check(CheckMode::Force, at(5, 7, 0), &RecordingNotifier::default())
        .await
        .unwrap();

    assert_eq!(report.errors, 1);
    assert_eq!(report.observations, 2);
    let runs = engine.store.recent_runs(1).await.unwrap();
    assert_eq!(runs[0].status, "partial");
    assert!(runs[0].detail.as_deref().unwrap().contains("boom"));
}

#[tokio::test]
async fn empty_ranked_pair_writes_no_history() {
    let mut band = insight(200);
    band.history = vec![("2030-03-01".parse().unwrap(), 210)];
    let google = Arc::new(FakeSource::new().with_result(
        "JFK",
        "LAX",
        day(),
        flinder_core::SearchResult {
            itineraries: vec![],
            insight: Some(band),
            google_url: None,
        },
    ));
    let engine = engine(google, "empty-history").await;
    engine
        .store
        .add_trip(new_trip("T", "JFK", None))
        .await
        .unwrap();
    engine
        .check(CheckMode::Force, at(5, 7, 0), &RecordingNotifier::default())
        .await
        .unwrap();
    assert!(
        engine
            .store
            .google_history("", "LAX", &day())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        engine
            .store
            .google_history("JFK", "LAX", &day())
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn stored_trip_with_invalid_dates_is_a_trip_error_not_an_abort() {
    let engine = engine(Arc::new(source_with(300)), "invalid-stored").await;
    let mut broken = new_trip("Broken", "JFK", None);
    broken.dates.depart = DateSpec::Range {
        from: "2030-01-01".parse().unwrap(),
        to: "2040-01-01".parse().unwrap(),
    };
    engine.store.add_trip(broken).await.unwrap();
    engine
        .store
        .add_trip(new_trip("Good", "JFK", None))
        .await
        .unwrap();

    let report = engine
        .check(CheckMode::Force, at(5, 7, 0), &RecordingNotifier::default())
        .await
        .unwrap();

    assert_eq!(report.trips, 2);
    assert_eq!(report.errors, 1);
    assert_eq!(report.observations, 1);
    let runs = engine.store.recent_runs(1).await.unwrap();
    assert_eq!(runs[0].status, "partial");
    assert!(runs[0].detail.as_deref().unwrap().contains("Broken"));
    assert!(!engine.lock_dir.join("check.lock").exists());
}

#[tokio::test]
async fn home_trip_uses_the_band_and_history_of_the_winning_origin() {
    let band = |low: i64, high: i64, day: &str, price: i64| flinder_core::PriceInsight {
        lowest: Some(low),
        typical_low: Some(low),
        typical_high: Some(high),
        history: vec![(day.parse().unwrap(), price)],
    };
    let google = Arc::new(
        FakeSource::new()
            .with_result(
                "JFK",
                "LAX",
                day(),
                flinder_core::SearchResult {
                    itineraries: vec![itinerary("JFK", "LAX", 500)],
                    insight: Some(band(600, 900, "2030-03-01", 650)),
                    google_url: None,
                },
            )
            .with_result(
                "LGA",
                "LAX",
                day(),
                flinder_core::SearchResult {
                    itineraries: vec![itinerary("LGA", "LAX", 200)],
                    insight: Some(band(150, 250, "2030-03-02", 210)),
                    google_url: None,
                },
            ),
    );
    let engine = engine(google, "origin-band").await;
    let mut trip = new_trip("Home", "", None);
    trip.alert_below_typical = true;
    let id = engine.store.add_trip(trip).await.unwrap();
    let notifier = RecordingNotifier::default();

    let report = engine
        .check(CheckMode::Force, at(5, 7, 0), &notifier)
        .await
        .unwrap();

    let obs = engine.store.observations(id).await.unwrap();
    assert_eq!(obs[0].best.as_ref().unwrap().itinerary.origin(), "LGA");
    assert_eq!(obs[0].typical_low, Some(150));
    assert_eq!(obs[0].typical_high, Some(250));
    assert_eq!(report.alerts, 0);
    let lga = engine
        .store
        .google_history("LGA", "LAX", &day())
        .await
        .unwrap();
    assert_eq!(lga, vec![("2030-03-02".parse().unwrap(), 210)]);
}

#[tokio::test]
async fn stored_best_keeps_the_booking_link_of_its_trip() {
    let dates = pair("2030-06-10", Some("2030-06-17"));
    let google = FakeSource::new()
        .with_itineraries("JFK", "LAX", dates, vec![itinerary("JFK", "LAX", 300)])
        .with_returns(
            "JFK",
            "LAX",
            dates,
            "XX100",
            vec![flinder_engine::testing::flight(
                "LAX",
                "JFK",
                "XX200",
                "2030-06-17 08:00",
                "2030-06-17 16:00",
                320,
            )],
        );
    let engine = engine(Arc::new(google), "booking").await;
    let mut trip = new_trip("RT", "JFK", None);
    trip.dates.ret = Some(flinder_core::ReturnSpec::Dates(DateSpec::Exact(
        "2030-06-17".parse().unwrap(),
    )));
    let id = engine.store.add_trip(trip).await.unwrap();

    engine
        .check(CheckMode::Force, at(5, 7, 0), &RecordingNotifier::default())
        .await
        .unwrap();

    let observations = engine.store.observations(id).await.unwrap();
    let best = observations[0].best.as_ref().unwrap();
    let link = best.itinerary.booking_url.as_deref().unwrap();
    assert!(
        link.starts_with("https://www.google.com/travel/flights/booking?tfs="),
        "{link}"
    );
}

#[tokio::test]
async fn checks_search_with_the_tracked_party() {
    let google = Arc::new(source_with(600));
    let engine = engine(google.clone(), "party").await;
    let party = flinder_core::Passengers {
        children: 1,
        ..flinder_core::Passengers::adults(2)
    };
    let mut trip = new_trip("T", "JFK", None);
    trip.passengers = party;
    engine.store.add_trip(trip).await.unwrap();

    engine
        .check(CheckMode::Force, at(5, 7, 0), &RecordingNotifier::default())
        .await
        .unwrap();

    let calls = google.search_calls();
    assert!(!calls.is_empty());
    assert!(calls.iter().all(|q| q.passengers == party));
    let saved = engine.store.observations(1).await.unwrap();
    let best = saved[0].best.as_ref().unwrap();
    assert!(best.itinerary.booking_url.is_some());
}

#[tokio::test]
async fn tracked_trip_times_reach_the_search() {
    let google = Arc::new(FakeSource::new().with_itineraries(
        "JFK",
        "LAX",
        day(),
        vec![
            itinerary("JFK", "LAX", 300),
            flight(
                "JFK",
                "LAX",
                "XX9",
                "2030-06-10 14:00",
                "2030-06-10 20:00",
                500,
            ),
        ],
    ));
    let engine = engine(google, "times").await;
    let trip = NewTrip {
        times: serde_json::from_str(r#"{"outbound":{"depart":"12:00-"}}"#).unwrap(),
        ..new_trip("T", "JFK", None)
    };
    let id = engine.store.add_trip(trip).await.unwrap();

    engine
        .check(CheckMode::Force, at(5, 7, 0), &RecordingNotifier::default())
        .await
        .unwrap();

    let obs = engine.store.observations(id).await.unwrap();
    assert_eq!(obs[0].cheapest_price, Some(500));
}

#[tokio::test]
async fn alerts_from_one_run_become_one_local_notification_per_trip_even_with_web_url() {
    let google = FakeSource::new()
        .with_itineraries("JFK", "LAX", day(), vec![itinerary("JFK", "LAX", 300)])
        .with_itineraries(
            "JFK",
            "LAX",
            pair("2030-06-11", None),
            vec![itinerary("JFK", "LAX", 280)],
        );
    let mut engine = engine(Arc::new(google), "coalesce").await;
    engine.config.web_url = Some("https://flinder.example.ts.net:8447/".into());
    let mut trip = new_trip("NYC to LA", "JFK", Some(400));
    trip.dates.depart = DateSpec::Range {
        from: "2030-06-10".parse().unwrap(),
        to: "2030-06-11".parse().unwrap(),
    };
    let id = engine.store.add_trip(trip).await.unwrap();
    let notifier = RecordingNotifier::default();

    let report = engine
        .check(CheckMode::Force, at(5, 7, 0), &notifier)
        .await
        .unwrap();

    assert_eq!(report.alerts, 2);
    let sent = notifier.0.lock().unwrap();
    assert_eq!(
        *sent,
        vec![Notification {
            title: "NYC to LA".into(),
            body: "JFK→LAX 2030-06-11 $280 (below target)\nJFK→LAX 2030-06-10 $300 (below target)"
                .into(),
            group: format!("trip-{id}"),
            url: Some(format!("http://localhost:3210/trips/{id}")),
        }]
    );
}

#[tokio::test]
async fn rules_hitting_the_same_fare_share_a_line() {
    let mut band = insight(400);
    band.typical_high = Some(600);
    let google = Arc::new(FakeSource::new().with_result(
        "JFK",
        "LAX",
        day(),
        flinder_core::SearchResult {
            itineraries: vec![itinerary("JFK", "LAX", 300)],
            insight: Some(band),
            google_url: None,
        },
    ));
    let engine = engine(google, "same-fare").await;
    let mut trip = new_trip("T", "JFK", Some(400));
    trip.alert_below_typical = true;
    let id = engine.store.add_trip(trip).await.unwrap();
    let notifier = RecordingNotifier::default();

    let report = engine
        .check(CheckMode::Force, at(5, 7, 0), &notifier)
        .await
        .unwrap();

    assert_eq!(report.alerts, 2);
    let sent = notifier.0.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].body,
        "JFK→LAX 2030-06-10 $300 (below target, below typical)"
    );
    assert_eq!(
        sent[0].url.as_deref(),
        Some(format!("http://localhost:3210/trips/{id}").as_str())
    );
}

fn one_stop(price: i64) -> flinder_core::Itinerary {
    let mut trip = flight(
        "JFK",
        "ORD",
        "XX1",
        "2030-06-10 08:00",
        "2030-06-10 10:00",
        price,
    );
    let onward = flight(
        "ORD",
        "LAX",
        "XX2",
        "2030-06-10 11:00",
        "2030-06-10 14:00",
        price,
    );
    trip.segments.extend(onward.segments);
    trip.total_duration_min = 360;
    trip
}

async fn engine_allowing_one_stop(google: Arc<FakeSource>, name: &str) -> Engine {
    let engine = engine(google, name).await;
    let mut prefs = engine.store.load_prefs().await.unwrap();
    prefs.max_stops = Some(1);
    engine.store.save_prefs(&prefs).await.unwrap();
    engine
}

fn nonstop_and_one_stop() -> Arc<FakeSource> {
    Arc::new(FakeSource::new().with_itineraries(
        "JFK",
        "LAX",
        day(),
        vec![itinerary("JFK", "LAX", 400), one_stop(150)],
    ))
}

#[tokio::test]
async fn a_trip_stop_limit_overrides_the_preference_in_checks() {
    let google = nonstop_and_one_stop();
    let engine = engine_allowing_one_stop(google.clone(), "trip-stops").await;
    let id = engine
        .store
        .add_trip(NewTrip {
            max_stops: Some(0),
            ..new_trip("Nonstop", "JFK", None)
        })
        .await
        .unwrap();

    engine
        .check(CheckMode::Force, at(5, 7, 0), &RecordingNotifier::default())
        .await
        .unwrap();

    let stops: Vec<Option<u8>> = google.search_calls().iter().map(|q| q.max_stops).collect();
    assert_eq!(stops, vec![Some(0)]);
    let observations = engine.store.observations(id).await.unwrap();
    assert_eq!(observations[0].cheapest_price, Some(400));
}

#[tokio::test]
async fn a_trip_without_a_stop_limit_follows_the_preference_in_checks() {
    let google = nonstop_and_one_stop();
    let engine = engine_allowing_one_stop(google.clone(), "global-stops").await;
    let id = engine
        .store
        .add_trip(new_trip("Any", "JFK", None))
        .await
        .unwrap();

    engine
        .check(CheckMode::Force, at(5, 7, 0), &RecordingNotifier::default())
        .await
        .unwrap();

    let stops: Vec<Option<u8>> = google.search_calls().iter().map(|q| q.max_stops).collect();
    assert_eq!(stops, vec![Some(1)]);
    let observations = engine.store.observations(id).await.unwrap();
    assert_eq!(observations[0].cheapest_price, Some(150));
}
