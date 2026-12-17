use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use flinder_core::{
    Cabin, DateSpec, FareSource, LegTimes, Passengers, ReturnSpec, TimeWindow, TripDates, TripTimes,
};
use flinder_engine::testing::{FakeSource, calendar_row, flight, insight, itinerary, pair};
use flinder_engine::{Config, Engine, PairPlan, SearchProgress, SearchRequest};
use flinder_sources::google::tfs::Info;
use flinder_store::Store;
use prost::Message;

async fn engine(
    google: Arc<FakeSource>,
    calendar: Option<Arc<FakeSource>>,
    config: Config,
) -> Engine {
    let store = Store::open_memory().await.unwrap();
    let google: Arc<dyn FareSource> = google;
    let calendar = calendar.map(|c| c as Arc<dyn FareSource>);
    Engine::new(store, google, calendar, config)
}

fn one_way(depart: &str) -> TripDates {
    TripDates {
        depart: DateSpec::Exact(depart.parse().unwrap()),
        ret: None,
        min_nights: None,
    }
}

fn request(origins: &[&str], dates: TripDates) -> SearchRequest {
    SearchRequest {
        max_stops: None,
        origins: origins.iter().map(|o| o.to_string()).collect(),
        destination: "LAX".into(),
        dates,
        cabin: Cabin::Economy,
        passengers: Passengers::adults(1),
        times: TripTimes::default(),
    }
}

#[tokio::test]
async fn merges_origins_and_drops_last_resort_airport() {
    let day = pair("2030-03-10", None);
    let google = Arc::new(
        FakeSource::new()
            .with_itineraries("JFK", "LAX", day, vec![itinerary("JFK", "LAX", 300)])
            .with_itineraries("EWR", "LAX", day, vec![itinerary("EWR", "LAX", 100)]),
    );
    let engine = engine(google, None, Config::default()).await;

    let outcome = engine
        .search(&request(&["JFK", "EWR"], one_way("2030-03-10")))
        .await
        .unwrap();

    assert_eq!(outcome.pairs.len(), 1);
    let ranked = &outcome.pairs[0].ranked;
    assert_eq!(ranked.len(), 1);
    assert_eq!(ranked[0].itinerary.origin(), "JFK");
    assert_eq!(outcome.pairs[0].cheapest, Some(300));
    assert!(outcome.pairs[0].error.is_none());
    assert!(outcome.google_url.is_some());
}

#[tokio::test]
async fn empty_origins_use_home_airports() {
    let day = pair("2030-03-10", None);
    let google = Arc::new(FakeSource::new().with_itineraries(
        "JFK",
        "LAX",
        day,
        vec![itinerary("JFK", "LAX", 300)],
    ));
    let engine = engine(google.clone(), None, Config::default()).await;

    engine
        .search(&request(&[], one_way("2030-03-10")))
        .await
        .unwrap();

    let origins: Vec<String> = google
        .search_calls()
        .into_iter()
        .map(|q| q.origin)
        .collect();
    assert_eq!(origins, vec![NEW_YORK, "JFK", "LGA", "EWR"]);
}

const NEW_YORK: &str = "/m/02_286";

#[tokio::test]
async fn home_search_asks_google_once_per_pair_for_the_home_city() {
    let day = pair("2030-03-10", None);
    let google = Arc::new(FakeSource::new().with_itineraries(
        NEW_YORK,
        "LAX",
        day,
        vec![
            itinerary("JFK", "LAX", 300),
            itinerary("LGA", "LAX", 290),
            itinerary("EWR", "LAX", 100),
        ],
    ));
    let engine = engine(google.clone(), None, Config::default()).await;

    let outcome = engine
        .search(&request(&[], one_way("2030-03-10")))
        .await
        .unwrap();

    let origins: Vec<String> = google
        .search_calls()
        .into_iter()
        .map(|q| q.origin)
        .collect();
    assert_eq!(origins, vec![NEW_YORK]);
    let ranked = &outcome.pairs[0].ranked;
    let ranked_origins: Vec<&str> = ranked.iter().map(|r| r.itinerary.origin()).collect();
    assert_eq!(ranked_origins, vec!["JFK", "LGA"]);
    let mut jfk_query = google.search_calls()[0].clone();
    jfk_query.origin = "JFK".into();
    assert_eq!(
        ranked[0].itinerary.booking_url,
        Some(flinder_sources::google::tfs::booking_url(
            &jfk_query,
            &ranked[0].itinerary.segments,
            None
        ))
    );
    assert_eq!(
        outcome.google_url.as_deref(),
        Some("https://fake.test//m/02_286-LAX")
    );
}

#[tokio::test]
async fn home_city_failure_falls_back_to_each_home_airport() {
    let day = pair("2030-03-10", None);
    let google = Arc::new(
        FakeSource::new()
            .with_failure(NEW_YORK, "LAX", day, "400 bad request")
            .with_itineraries("JFK", "LAX", day, vec![itinerary("JFK", "LAX", 300)]),
    );
    let engine = engine(google.clone(), None, Config::default()).await;

    let outcome = engine
        .search(&request(&[], one_way("2030-03-10")))
        .await
        .unwrap();

    let origins: Vec<String> = google
        .search_calls()
        .into_iter()
        .map(|q| q.origin)
        .collect();
    assert_eq!(origins, vec![NEW_YORK, "JFK", "LGA", "EWR"]);
    assert_eq!(outcome.pairs[0].cheapest, Some(300));
    assert!(outcome.pairs[0].error.is_none());
}

#[tokio::test]
async fn home_city_round_trip_picks_returns_from_the_real_outbound_airport() {
    let dates = pair("2030-03-10", Some("2030-03-17"));
    let google = Arc::new(
        FakeSource::new()
            .with_itineraries(NEW_YORK, "LAX", dates, vec![itinerary("LGA", "LAX", 300)])
            .with_returns(
                "LGA",
                "LAX",
                dates,
                "XX100",
                vec![itinerary("LAX", "LGA", 320)],
            ),
    );
    let engine = engine(google.clone(), None, Config::default()).await;
    let trip = TripDates {
        depart: DateSpec::Exact("2030-03-10".parse().unwrap()),
        ret: Some(ReturnSpec::Dates(DateSpec::Exact(
            "2030-03-17".parse().unwrap(),
        ))),
        min_nights: None,
    };

    let outcome = engine.search(&request(&[], trip)).await.unwrap();

    let calls = google.return_calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0.origin, "LGA");
    assert!(outcome.trips[0].trip.is_complete());
}

#[tokio::test]
async fn per_pair_error_is_recorded_without_aborting() {
    let bad = pair("2030-03-10", None);
    let good = pair("2030-03-11", None);
    let google = Arc::new(
        FakeSource::new()
            .with_failure("JFK", "LAX", bad, "boom")
            .with_itineraries("JFK", "LAX", good, vec![itinerary("JFK", "LAX", 250)]),
    );
    let engine = engine(google, None, Config::default()).await;
    let dates = TripDates {
        depart: DateSpec::Range {
            from: "2030-03-10".parse().unwrap(),
            to: "2030-03-11".parse().unwrap(),
        },
        ret: None,
        min_nights: None,
    };

    let outcome = engine.search(&request(&["JFK"], dates)).await.unwrap();

    assert_eq!(outcome.pairs.len(), 2);
    assert!(outcome.pairs[0].error.as_deref().unwrap().contains("boom"));
    assert!(outcome.pairs[0].ranked.is_empty());
    assert!(outcome.pairs[1].error.is_none());
    let (best_dates, best) = outcome.best.unwrap();
    assert_eq!(best_dates, good);
    assert_eq!(best.itinerary.price.amount, 250);
}

#[tokio::test]
async fn empty_source_result_is_no_results() {
    let google = Arc::new(FakeSource::new());
    let engine = engine(google, None, Config::default()).await;

    let outcome = engine
        .search(&request(&["JFK"], one_way("2030-03-10")))
        .await
        .unwrap();

    assert!(outcome.pairs[0].ranked.is_empty());
    assert_eq!(outcome.pairs[0].error.as_deref(), Some("no results"));
    assert!(outcome.best.is_none());
}

#[tokio::test]
async fn insight_is_attached_to_the_pair() {
    let day = pair("2030-03-10", None);
    let google = Arc::new(FakeSource::new().with_result(
        "JFK",
        "LAX",
        day,
        flinder_core::SearchResult {
            itineraries: vec![itinerary("JFK", "LAX", 300)],
            insight: Some(insight(280)),
            google_url: None,
        },
    ));
    let engine = engine(google, None, Config::default()).await;

    let outcome = engine
        .search(&request(&["JFK"], one_way("2030-03-10")))
        .await
        .unwrap();

    assert_eq!(outcome.pairs[0].insight.as_ref().unwrap().lowest, Some(280));
}

#[tokio::test]
async fn pruning_keeps_calendar_cheapest_pairs() {
    let mut google = FakeSource::new();
    for day in ["2030-03-10", "2030-03-11", "2030-03-12", "2030-03-13"] {
        google = google.with_itineraries(
            "JFK",
            "LAX",
            pair(day, Some(&next_week(day))),
            vec![itinerary("JFK", "LAX", 300)],
        );
    }
    let google = Arc::new(google);
    let calendar = Arc::new(FakeSource::new().with_calendar(vec![
        calendar_row("JFK", "LAX", "2030-03-10", Some("2030-03-17"), 400),
        calendar_row("JFK", "LAX", "2030-03-11", Some("2030-03-18"), 150),
        calendar_row("JFK", "LAX", "2030-03-12", Some("2030-03-19"), 500),
        calendar_row("JFK", "LAX", "2030-03-13", Some("2030-03-20"), 200),
    ]));
    let config = Config {
        prune_to: 2,
        ..Config::default()
    };
    let engine = engine(google.clone(), Some(calendar.clone()), config).await;
    let dates = TripDates {
        depart: DateSpec::Range {
            from: "2030-03-10".parse().unwrap(),
            to: "2030-03-13".parse().unwrap(),
        },
        ret: Some(ReturnSpec::Length {
            min_nights: 7,
            max_nights: 7,
        }),
        min_nights: None,
    };

    let outcome = engine.search(&request(&["JFK"], dates)).await.unwrap();

    let kept: Vec<_> = outcome.pairs.iter().map(|p| p.dates).collect();
    assert_eq!(
        kept,
        vec![
            pair("2030-03-11", Some("2030-03-18")),
            pair("2030-03-13", Some("2030-03-20"))
        ]
    );
    assert_eq!(google.search_calls().len(), 2);
    let calls = calendar.calendar_calls();
    assert!(calls[0].round_trip);
    assert_eq!(calls[0].destination.as_deref(), Some("LAX"));
}

fn depart_range_returning(from: &str, to: &str, ret: &str) -> TripDates {
    TripDates {
        depart: DateSpec::Range {
            from: from.parse().unwrap(),
            to: to.parse().unwrap(),
        },
        ret: Some(ReturnSpec::Dates(DateSpec::Exact(ret.parse().unwrap()))),
        min_nights: None,
    }
}

fn kept_departures(pairs: &[flinder_core::DatePair]) -> Vec<String> {
    pairs.iter().map(|p| p.depart.to_string()).collect()
}

fn call_text(q: &flinder_core::CalendarQuery) -> String {
    format!(
        "{}-{} {} {}",
        q.origin,
        q.destination.as_deref().unwrap_or("*"),
        q.month.format("%Y-%m"),
        if q.round_trip { "rt" } else { "ow" }
    )
}

#[tokio::test]
async fn pruning_sums_one_way_legs_and_prefers_an_exact_round_trip_price() {
    let mut rows: Vec<_> = [
        (10, 300),
        (11, 100),
        (12, 120),
        (13, 150),
        (14, 400),
        (15, 500),
    ]
    .into_iter()
    .map(|(day, price)| calendar_row("JFK", "LAX", &format!("2030-03-{day}"), None, price))
    .collect();
    rows.push(calendar_row("LAX", "JFK", "2030-03-20", None, 50));
    rows.push(calendar_row(
        "JFK",
        "LAX",
        "2030-03-13",
        Some("2030-03-20"),
        600,
    ));
    let calendar = Arc::new(FakeSource::new().with_calendar(rows));
    let config = Config {
        prune_to: 3,
        ..Config::default()
    };
    let engine = engine(Arc::new(FakeSource::new()), Some(calendar.clone()), config).await;

    let pairs = engine
        .plan_pairs(&request(
            &["JFK"],
            depart_range_returning("2030-03-10", "2030-03-15", "2030-03-20"),
        ))
        .await
        .unwrap();

    assert_eq!(
        kept_departures(&pairs),
        vec!["2030-03-10", "2030-03-11", "2030-03-12"]
    );
    let calls: Vec<String> = calendar.calendar_calls().iter().map(call_text).collect();
    assert_eq!(
        calls,
        vec![
            "JFK-LAX 2030-03 rt",
            "JFK-LAX 2030-03 ow",
            "LAX-JFK 2030-03 ow"
        ]
    );
}

#[tokio::test]
async fn pruning_fills_slots_without_a_leg_price_by_even_spacing() {
    let calendar = Arc::new(FakeSource::new().with_calendar(vec![
        calendar_row("JFK", "LAX", "2030-03-11", None, 100),
        calendar_row("JFK", "LAX", "2030-03-12", None, 120),
        calendar_row("LAX", "JFK", "2030-03-25", None, 50),
    ]));
    let config = Config {
        prune_to: 4,
        ..Config::default()
    };
    let engine = engine(Arc::new(FakeSource::new()), Some(calendar), config).await;

    let pairs = engine
        .plan_pairs(&request(
            &["JFK"],
            depart_range_returning("2030-03-10", "2030-03-17", "2030-03-25"),
        ))
        .await
        .unwrap();

    assert_eq!(
        kept_departures(&pairs),
        vec!["2030-03-10", "2030-03-11", "2030-03-12", "2030-03-17"]
    );
}

#[tokio::test]
async fn capped_plan_also_ranks_by_leg_sums() {
    let calendar = Arc::new(FakeSource::new().with_calendar(vec![
        calendar_row("JFK", "LAX", "2030-03-13", None, 100),
        calendar_row("JFK", "LAX", "2030-03-15", None, 90),
        calendar_row("LAX", "JFK", "2030-03-25", None, 50),
    ]));
    let engine = engine(
        Arc::new(FakeSource::new()),
        Some(calendar),
        Config::default(),
    )
    .await;

    let plan = engine
        .plan_pairs_capped(
            &request(
                &["JFK"],
                depart_range_returning("2030-03-10", "2030-03-17", "2030-03-25"),
            ),
            2,
        )
        .await
        .unwrap();

    assert_eq!(plan.uncapped, 8);
    assert_eq!(departures(&plan), vec!["2030-03-13", "2030-03-15"]);
}

#[tokio::test]
async fn home_searches_price_legs_with_one_city_call_per_month_and_direction() {
    let calendar = Arc::new(
        FakeSource::new()
            .with_city("NYC", &["JFK", "LGA", "EWR"])
            .with_calendar(vec![
                calendar_row("JFK", "LAX", "2030-12-30", None, 100),
                calendar_row("LGA", "LAX", "2030-12-31", None, 90),
                calendar_row("LAX", "EWR", "2031-01-05", None, 80),
                calendar_row("LAX", "JFK", "2031-01-06", None, 70),
            ]),
    );
    let config = Config {
        prune_to: 2,
        ..Config::default()
    };
    let engine = engine(Arc::new(FakeSource::new()), Some(calendar.clone()), config).await;
    let dates = TripDates {
        depart: DateSpec::Range {
            from: "2030-12-30".parse().unwrap(),
            to: "2030-12-31".parse().unwrap(),
        },
        ret: Some(ReturnSpec::Dates(DateSpec::Range {
            from: "2031-01-05".parse().unwrap(),
            to: "2031-01-07".parse().unwrap(),
        })),
        min_nights: None,
    };

    let pairs = engine.plan_pairs(&request(&[], dates)).await.unwrap();

    assert_eq!(
        pairs,
        vec![
            pair("2030-12-30", Some("2031-01-06")),
            pair("2030-12-31", Some("2031-01-06"))
        ]
    );
    let calls: Vec<String> = calendar.calendar_calls().iter().map(call_text).collect();
    assert_eq!(
        calls,
        vec![
            "NYC-LAX 2030-12 rt",
            "NYC-LAX 2030-12 ow",
            "LAX-NYC 2031-01 ow"
        ]
    );
}

#[tokio::test]
async fn pruning_spreads_pairs_evenly_when_calendar_has_no_match() {
    let google = Arc::new(FakeSource::new());
    let calendar = Arc::new(FakeSource::new());
    let config = Config {
        prune_to: 2,
        ..Config::default()
    };
    let engine = engine(google, Some(calendar), config).await;
    let dates = TripDates {
        depart: DateSpec::Range {
            from: "2030-03-10".parse().unwrap(),
            to: "2030-03-14".parse().unwrap(),
        },
        ret: None,
        min_nights: None,
    };

    let outcome = engine.search(&request(&["JFK"], dates)).await.unwrap();

    let kept: Vec<_> = outcome.pairs.iter().map(|p| p.dates).collect();
    assert_eq!(
        kept,
        vec![pair("2030-03-10", None), pair("2030-03-14", None)]
    );
}

fn next_week(day: &str) -> String {
    let date: chrono::NaiveDate = day.parse().unwrap();
    (date + chrono::Duration::days(7)).to_string()
}

#[tokio::test]
async fn partial_origin_failure_is_recorded_alongside_results() {
    let day = pair("2030-03-10", None);
    let google = Arc::new(
        FakeSource::new()
            .with_itineraries("JFK", "LAX", day, vec![itinerary("JFK", "LAX", 300)])
            .with_failure("EWR", "LAX", day, "429 too many requests"),
    );
    let engine = engine(google, None, Config::default()).await;

    let outcome = engine
        .search(&request(&["JFK", "EWR"], one_way("2030-03-10")))
        .await
        .unwrap();

    assert!(!outcome.pairs[0].ranked.is_empty());
    assert!(outcome.pairs[0].error.as_deref().unwrap().contains("429"));
}

#[tokio::test]
async fn empty_origin_alongside_results_is_not_an_error() {
    let day = pair("2030-03-10", None);
    let google = Arc::new(FakeSource::new().with_itineraries(
        "JFK",
        "LAX",
        day,
        vec![itinerary("JFK", "LAX", 300)],
    ));
    let engine = engine(google, None, Config::default()).await;

    let outcome = engine
        .search(&request(&["JFK", "LGA"], one_way("2030-03-10")))
        .await
        .unwrap();

    assert!(outcome.pairs[0].error.is_none());
}

#[tokio::test]
async fn without_calendar_every_expanded_pair_is_searched() {
    let google = Arc::new(FakeSource::new());
    let config = Config {
        prune_to: 2,
        ..Config::default()
    };
    let engine = engine(google.clone(), None, config).await;
    let dates = TripDates {
        depart: DateSpec::Range {
            from: "2030-03-10".parse().unwrap(),
            to: "2030-03-14".parse().unwrap(),
        },
        ret: None,
        min_nights: None,
    };

    let outcome = engine.search(&request(&["JFK"], dates)).await.unwrap();

    assert_eq!(outcome.pairs.len(), 5);
    assert_eq!(google.search_calls().len(), 5);
}

#[tokio::test]
async fn search_without_any_origin_is_an_error() {
    let google = Arc::new(FakeSource::new());
    let engine = engine(google.clone(), None, Config::default()).await;
    let mut prefs = engine.store.load_prefs().await.unwrap();
    for airport in &mut prefs.home.airports {
        airport.tier = flinder_core::AirportTier::Never;
    }
    engine.store.save_prefs(&prefs).await.unwrap();

    let error = engine
        .search(&request(&[], one_way("2030-03-10")))
        .await
        .unwrap_err();

    assert!(error.to_string().contains("home airport"), "{error}");
    assert!(google.search_calls().is_empty());
}

#[tokio::test]
async fn pair_insight_comes_from_the_best_itinerary_origin() {
    let day = pair("2030-03-10", None);
    let found = |origin: &str, price: i64, low: i64| flinder_core::SearchResult {
        itineraries: vec![itinerary(origin, "LAX", price)],
        insight: Some(insight(low)),
        google_url: None,
    };
    let google = Arc::new(
        FakeSource::new()
            .with_result("JFK", "LAX", day, found("JFK", 500, 600))
            .with_result("LGA", "LAX", day, found("LGA", 200, 150)),
    );
    let engine = engine(google, None, Config::default()).await;

    let outcome = engine
        .search(&request(&["JFK", "LGA"], one_way("2030-03-10")))
        .await
        .unwrap();

    let pair = &outcome.pairs[0];
    assert_eq!(pair.ranked[0].itinerary.origin(), "LGA");
    assert_eq!(pair.insight.as_ref().unwrap().typical_low, Some(150));
}

#[tokio::test]
async fn pair_insight_falls_back_to_the_first_available_without_results() {
    let day = pair("2030-03-10", None);
    let empty = |low: i64| flinder_core::SearchResult {
        itineraries: vec![],
        insight: Some(insight(low)),
        google_url: None,
    };
    let google = Arc::new(
        FakeSource::new()
            .with_failure("JFK", "LAX", day, "boom")
            .with_result("LGA", "LAX", day, empty(150))
            .with_result("EWR", "LAX", day, empty(90)),
    );
    let engine = engine(google, None, Config::default()).await;

    let outcome = engine
        .search(&request(&["JFK", "LGA", "EWR"], one_way("2030-03-10")))
        .await
        .unwrap();

    assert_eq!(
        outcome.pairs[0].insight.as_ref().unwrap().typical_low,
        Some(150)
    );
}

fn one_way_range(from: &str, to: &str) -> TripDates {
    TripDates {
        depart: DateSpec::Range {
            from: from.parse().unwrap(),
            to: to.parse().unwrap(),
        },
        ret: None,
        min_nights: None,
    }
}

fn found_at(origin: &str, price: Option<i64>, url: &str) -> flinder_core::SearchResult {
    flinder_core::SearchResult {
        itineraries: price
            .map(|p| vec![itinerary(origin, "LAX", p)])
            .unwrap_or_default(),
        insight: None,
        google_url: Some(url.into()),
    }
}

#[tokio::test]
async fn progress_reports_the_total_first_then_each_finished_pair() {
    let google = Arc::new(FakeSource::new().with_itineraries(
        "JFK",
        "LAX",
        pair("2030-03-11", None),
        vec![itinerary("JFK", "LAX", 300)],
    ));
    let engine = engine(google, None, Config::default()).await;
    let mut events = Vec::new();

    let outcome = engine
        .search_with_progress(
            &request(&["JFK"], one_way_range("2030-03-10", "2030-03-12")),
            |event| events.push(progress_text(&event)),
        )
        .await
        .unwrap();

    assert_eq!(
        events,
        vec![
            "planned 3",
            "pair 2030-03-10",
            "pair 2030-03-11",
            "pair 2030-03-12"
        ]
    );
    assert_eq!(outcome.pairs.len(), 3);
}

#[tokio::test]
async fn plan_pairs_prunes_without_searching_google() {
    let google = Arc::new(FakeSource::new());
    let calendar = Arc::new(FakeSource::new().with_calendar(vec![
        calendar_row("JFK", "LAX", "2030-03-10", None, 400),
        calendar_row("JFK", "LAX", "2030-03-11", None, 150),
        calendar_row("JFK", "LAX", "2030-03-12", None, 200),
    ]));
    let config = Config {
        prune_to: 2,
        ..Config::default()
    };
    let engine = engine(google.clone(), Some(calendar), config).await;

    let pairs = engine
        .plan_pairs(&request(
            &["JFK"],
            one_way_range("2030-03-10", "2030-03-12"),
        ))
        .await
        .unwrap();

    assert_eq!(
        pairs,
        vec![pair("2030-03-11", None), pair("2030-03-12", None)]
    );
    assert!(google.search_calls().is_empty());
}

#[tokio::test]
async fn google_url_belongs_to_the_best_pair() {
    let first = pair("2030-03-10", None);
    let second = pair("2030-03-11", None);
    let google = Arc::new(
        FakeSource::new()
            .with_result(
                "JFK",
                "LAX",
                first,
                found_at("JFK", Some(500), "https://g/first"),
            )
            .with_result(
                "JFK",
                "LAX",
                second,
                found_at("JFK", Some(200), "https://g/second"),
            ),
    );
    let engine = engine(google, None, Config::default()).await;

    let outcome = engine
        .search(&request(
            &["JFK"],
            one_way_range("2030-03-10", "2030-03-11"),
        ))
        .await
        .unwrap();

    assert_eq!(outcome.google_url.as_deref(), Some("https://g/second"));
    assert_eq!(
        outcome.pairs[0].google_url.as_deref(),
        Some("https://g/first")
    );
    assert_eq!(
        outcome.pairs[1].google_url.as_deref(),
        Some("https://g/second")
    );
}

#[tokio::test]
async fn google_url_falls_back_to_the_first_pair_that_has_one() {
    let google = Arc::new(FakeSource::new().with_result(
        "JFK",
        "LAX",
        pair("2030-03-11", None),
        found_at("JFK", None, "https://g/second"),
    ));
    let engine = engine(google, None, Config::default()).await;

    let outcome = engine
        .search(&request(
            &["JFK"],
            one_way_range("2030-03-10", "2030-03-12"),
        ))
        .await
        .unwrap();

    assert!(outcome.best.is_none());
    assert_eq!(outcome.google_url.as_deref(), Some("https://g/second"));
}

fn departures(plan: &PairPlan) -> Vec<String> {
    plan.pairs.iter().map(|p| p.depart.to_string()).collect()
}

#[tokio::test]
async fn capped_plan_spreads_pairs_evenly_without_a_calendar() {
    let engine = engine(Arc::new(FakeSource::new()), None, Config::default()).await;

    let plan = engine
        .plan_pairs_capped(
            &request(&["JFK"], one_way_range("2030-03-01", "2030-03-20")),
            6,
        )
        .await
        .unwrap();

    assert_eq!(plan.uncapped, 20);
    assert_eq!(
        departures(&plan),
        vec![
            "2030-03-01",
            "2030-03-05",
            "2030-03-09",
            "2030-03-12",
            "2030-03-16",
            "2030-03-20"
        ]
    );
}

#[tokio::test]
async fn capped_plan_keeps_the_calendar_cheapest_pairs() {
    let calendar = Arc::new(FakeSource::new().with_calendar(vec![
        calendar_row("JFK", "LAX", "2030-03-02", None, 400),
        calendar_row("JFK", "LAX", "2030-03-04", None, 90),
        calendar_row("JFK", "LAX", "2030-03-07", None, 120),
        calendar_row("JFK", "LAX", "2030-03-08", None, 300),
    ]));
    let engine = engine(
        Arc::new(FakeSource::new()),
        Some(calendar),
        Config::default(),
    )
    .await;

    let plan = engine
        .plan_pairs_capped(
            &request(&["JFK"], one_way_range("2030-03-01", "2030-03-08")),
            2,
        )
        .await
        .unwrap();

    assert_eq!(plan.uncapped, 8);
    assert_eq!(departures(&plan), vec!["2030-03-04", "2030-03-07"]);
}

#[tokio::test]
async fn capped_plan_counts_the_pruned_total_when_the_calendar_prunes() {
    let rows = (1..=20)
        .map(|day| calendar_row("JFK", "LAX", &format!("2030-03-{day:02}"), None, 1000 - day))
        .collect();
    let calendar = Arc::new(FakeSource::new().with_calendar(rows));
    let config = Config {
        prune_to: 12,
        ..Config::default()
    };
    let engine = engine(Arc::new(FakeSource::new()), Some(calendar.clone()), config).await;

    let plan = engine
        .plan_pairs_capped(
            &request(&["JFK"], one_way_range("2030-03-01", "2030-03-20")),
            6,
        )
        .await
        .unwrap();

    assert_eq!(plan.uncapped, 12);
    assert_eq!(
        departures(&plan).first().map(String::as_str),
        Some("2030-03-15")
    );
    assert_eq!(plan.pairs.len(), 6);
    assert_eq!(calendar.calendar_calls().len(), 1);
}

#[tokio::test]
async fn capped_plan_spreads_evenly_when_the_calendar_has_no_match() {
    let calendar = Arc::new(FakeSource::new());
    let engine = engine(
        Arc::new(FakeSource::new()),
        Some(calendar),
        Config::default(),
    )
    .await;

    let plan = engine
        .plan_pairs_capped(
            &request(&["JFK"], one_way_range("2030-03-01", "2030-03-05")),
            3,
        )
        .await
        .unwrap();

    assert_eq!(
        departures(&plan),
        vec!["2030-03-01", "2030-03-03", "2030-03-05"]
    );
}

#[tokio::test]
async fn capped_plan_leaves_small_searches_alone() {
    let calendar = Arc::new(FakeSource::new());
    let engine = engine(
        Arc::new(FakeSource::new()),
        Some(calendar.clone()),
        Config::default(),
    )
    .await;

    let plan = engine
        .plan_pairs_capped(
            &request(&["JFK"], one_way_range("2030-03-01", "2030-03-03")),
            6,
        )
        .await
        .unwrap();

    assert_eq!(plan.uncapped, 3);
    assert_eq!(plan.pairs.len(), 3);
    assert!(calendar.calendar_calls().is_empty());
}

const BOOKING_PAGE: &str = "https://www.google.com/travel/flights/booking?tfs=";
const RESULTS_PAGE: &str = "https://www.google.com/travel/flights?tfs=";

fn week_in_march() -> TripDates {
    TripDates {
        depart: DateSpec::Exact("2030-03-10".parse().unwrap()),
        ret: Some(ReturnSpec::Dates(DateSpec::Exact(
            "2030-03-17".parse().unwrap(),
        ))),
        min_nights: None,
    }
}

fn march_pair() -> flinder_core::DatePair {
    pair("2030-03-10", Some("2030-03-17"))
}

fn outbound(number: &str, price: i64) -> flinder_core::Itinerary {
    flight(
        "JFK",
        "LAX",
        number,
        "2030-03-10 09:00",
        "2030-03-10 12:00",
        price,
    )
}

fn inbound(number: &str, depart: &str, arrive: &str, price: i64) -> flinder_core::Itinerary {
    flight(
        "LAX",
        "JFK",
        number,
        &format!("2030-03-17 {depart}"),
        &format!("2030-03-17 {arrive}"),
        price,
    )
}

#[tokio::test]
async fn round_trips_rank_both_legs_and_link_to_the_booking_page() {
    let dates = march_pair();
    let google = Arc::new(
        FakeSource::new()
            .with_itineraries(
                "JFK",
                "LAX",
                dates,
                vec![outbound("XX1", 400), outbound("XX2", 420)],
            )
            .with_returns(
                "JFK",
                "LAX",
                dates,
                "XX1",
                vec![
                    inbound("XX7", "08:00", "16:00", 400),
                    inbound("XX8", "08:00", "20:00", 380),
                ],
            )
            .with_returns(
                "JFK",
                "LAX",
                dates,
                "XX2",
                vec![inbound("XX9", "07:00", "15:00", 420)],
            ),
    );
    let engine = engine(google.clone(), None, Config::default()).await;

    let outcome = engine
        .search(&request(&["JFK"], week_in_march()))
        .await
        .unwrap();

    let summary: Vec<(String, String, i64)> = outcome
        .trips
        .iter()
        .map(|t| {
            (
                t.trip.outbound.flight_numbers_text(),
                t.trip.ret.as_ref().unwrap().flight_numbers_text(),
                t.cost.price,
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            ("XX1".into(), "XX7".into(), 400),
            ("XX2".into(), "XX9".into(), 420),
            ("XX1".into(), "XX8".into(), 380),
        ]
    );
    let best = &outcome.trips[0];
    assert_eq!(best.cost.time_cost, (180 + 480) * 40 / 60);
    assert!(best.trip.booking_url.starts_with(BOOKING_PAGE));
    assert!(best.trip.is_complete());
    assert!(outcome.trip_errors.is_empty());
    let calls = google.return_calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].0.dates, dates);
    assert_eq!(calls[0].1[0].flight_number, "XX1");
}

#[tokio::test]
async fn outbound_rows_link_to_their_own_flight() {
    let dates = march_pair();
    let google = Arc::new(
        FakeSource::new()
            .with_itineraries(
                "JFK",
                "LAX",
                dates,
                vec![outbound("XX1", 400), outbound("XX2", 420)],
            )
            .with_returns(
                "JFK",
                "LAX",
                dates,
                "XX1",
                vec![inbound("XX7", "08:00", "16:00", 400)],
            ),
    );
    let config = Config {
        booking_candidates: 1,
        ..Config::default()
    };
    let engine = engine(google, None, config).await;

    let outcome = engine
        .search(&request(&["JFK"], week_in_march()))
        .await
        .unwrap();

    let ranked = &outcome.pairs[0].ranked;
    let chosen = &ranked[0].itinerary;
    assert_eq!(chosen.flight_numbers_text(), "XX1");
    assert_eq!(
        chosen.booking_url.as_deref(),
        Some(outcome.trips[0].trip.booking_url.as_str())
    );
    let other = &ranked[1].itinerary;
    assert!(other.booking_url.is_none());
    let selected = other.selected_url.as_deref().unwrap();
    assert!(selected.starts_with(RESULTS_PAGE), "{selected}");
    assert_ne!(Some(selected), outcome.pairs[0].google_url.as_deref());
}

#[tokio::test]
async fn only_the_top_outbound_candidates_fetch_returns_and_top_trips_are_kept() {
    let dates = march_pair();
    let mut google = FakeSource::new().with_itineraries(
        "JFK",
        "LAX",
        dates,
        (1..=6)
            .map(|n| outbound(&format!("XX{n}"), 300 + n))
            .collect(),
    );
    for n in 1..=6 {
        google = google.with_returns(
            "JFK",
            "LAX",
            dates,
            &format!("XX{n}"),
            vec![
                inbound("YY1", "08:00", "16:00", 500 + n),
                inbound("YY2", "09:00", "17:00", 510 + n),
            ],
        );
    }
    let google = Arc::new(google);
    let config = Config {
        booking_candidates: 3,
        top_trips: 4,
        ..Config::default()
    };
    let engine = engine(google.clone(), None, config).await;

    let outcome = engine
        .search(&request(&["JFK"], week_in_march()))
        .await
        .unwrap();

    let asked: Vec<String> = google
        .return_calls()
        .iter()
        .map(|(_, segments)| segments[0].flight_number.clone())
        .collect();
    assert_eq!(asked, vec!["XX1", "XX2", "XX3"]);
    assert_eq!(outcome.trips.len(), 4);
}

#[tokio::test]
async fn a_failed_return_lookup_is_recorded_and_the_rest_still_rank() {
    let dates = march_pair();
    let google = Arc::new(
        FakeSource::new()
            .with_itineraries(
                "JFK",
                "LAX",
                dates,
                vec![outbound("XX1", 400), outbound("XX2", 420)],
            )
            .with_return_failure("JFK", "LAX", dates, "XX1", "429 too many requests")
            .with_returns(
                "JFK",
                "LAX",
                dates,
                "XX2",
                vec![inbound("XX9", "07:00", "15:00", 420)],
            ),
    );
    let engine = engine(google, None, Config::default()).await;

    let outcome = engine
        .search(&request(&["JFK"], week_in_march()))
        .await
        .unwrap();

    assert_eq!(outcome.trips.len(), 1);
    assert_eq!(outcome.trips[0].trip.outbound.flight_numbers_text(), "XX2");
    assert_eq!(outcome.trip_errors.len(), 1);
    assert!(
        outcome.trip_errors[0].contains("429"),
        "{:?}",
        outcome.trip_errors
    );
    assert!(
        outcome.trip_errors[0].contains("XX1"),
        "{:?}",
        outcome.trip_errors
    );
}

#[tokio::test]
async fn when_every_return_lookup_fails_outbounds_link_to_their_return_choices() {
    let dates = march_pair();
    let google = Arc::new(
        FakeSource::new()
            .with_itineraries(
                "JFK",
                "LAX",
                dates,
                vec![outbound("XX1", 400), outbound("XX2", 420)],
            )
            .with_return_failure("JFK", "LAX", dates, "XX1", "boom")
            .with_return_failure("JFK", "LAX", dates, "XX2", "boom"),
    );
    let engine = engine(google, None, Config::default()).await;

    let outcome = engine
        .search(&request(&["JFK"], week_in_march()))
        .await
        .unwrap();

    assert_eq!(outcome.trips.len(), 2);
    let first = &outcome.trips[0];
    assert!(first.trip.ret.is_none());
    assert!(!first.trip.is_complete());
    assert!(first.trip.booking_url.starts_with(RESULTS_PAGE));
    assert_eq!(
        Some(first.trip.booking_url.as_str()),
        outcome.pairs[0].ranked[0].itinerary.selected_url.as_deref()
    );
    assert_eq!(outcome.trip_errors.len(), 2);
}

#[tokio::test]
async fn one_way_searches_skip_the_return_step_and_book_directly() {
    let day = pair("2030-03-10", None);
    let google = Arc::new(FakeSource::new().with_itineraries(
        "JFK",
        "LAX",
        day,
        vec![outbound("XX1", 200), outbound("XX2", 250)],
    ));
    let engine = engine(google.clone(), None, Config::default()).await;

    let outcome = engine
        .search(&request(&["JFK"], one_way("2030-03-10")))
        .await
        .unwrap();

    assert!(google.return_calls().is_empty());
    assert_eq!(outcome.trips.len(), 2);
    let best = &outcome.trips[0];
    assert!(best.trip.is_complete());
    assert!(best.trip.booking_url.starts_with(BOOKING_PAGE));
    assert_eq!(
        outcome.pairs[0].ranked[0].itinerary.booking_url.as_deref(),
        Some(best.trip.booking_url.as_str())
    );
}

#[tokio::test]
async fn progress_reports_the_return_phase_after_the_pairs() {
    let dates = march_pair();
    let google = Arc::new(
        FakeSource::new()
            .with_itineraries(
                "JFK",
                "LAX",
                dates,
                vec![outbound("XX1", 400), outbound("XX2", 420)],
            )
            .with_returns(
                "JFK",
                "LAX",
                dates,
                "XX1",
                vec![inbound("XX7", "08:00", "16:00", 400)],
            ),
    );
    let engine = engine(google, None, Config::default()).await;
    let mut events = Vec::new();

    engine
        .search_with_progress(&request(&["JFK"], week_in_march()), |event| {
            events.push(progress_text(&event))
        })
        .await
        .unwrap();

    assert_eq!(
        events,
        vec![
            "planned 1",
            "pair 2030-03-10",
            "returns 2",
            "returned 1",
            "returned 2"
        ]
    );
}

fn progress_text(event: &SearchProgress<'_>) -> String {
    match event {
        SearchProgress::Planned(total) => format!("planned {total}"),
        SearchProgress::Pair(result) => format!("pair {}", result.dates.depart),
        SearchProgress::ChoosingReturns(total) => format!("returns {total}"),
        SearchProgress::ReturnsChecked(done) => format!("returned {done}"),
    }
}

fn link_info(url: &str) -> Info {
    let tfs = url
        .split("tfs=")
        .nth(1)
        .and_then(|rest| rest.split('&').next())
        .unwrap();
    let bytes = URL_SAFE_NO_PAD.decode(tfs).unwrap();
    Info::decode(bytes.as_slice()).unwrap()
}

fn link_passengers(url: &str) -> Vec<i32> {
    link_info(url).passengers
}

#[tokio::test]
async fn the_chosen_party_reaches_every_query_and_link_and_scales_the_penalties() {
    let dates = march_pair();
    let google = Arc::new(
        FakeSource::new()
            .with_itineraries("JFK", "LAX", dates, vec![outbound("XX1", 1200)])
            .with_returns(
                "JFK",
                "LAX",
                dates,
                "XX1",
                vec![inbound("XX7", "08:00", "16:00", 1200)],
            ),
    );
    let engine = engine(google.clone(), None, Config::default()).await;
    let party = Passengers {
        children: 1,
        ..Passengers::adults(2)
    };
    let mut req = request(&["JFK"], week_in_march());
    req.passengers = party;

    let outcome = engine.search(&req).await.unwrap();

    assert!(google.search_calls().iter().all(|q| q.passengers == party));
    assert!(
        google
            .return_calls()
            .iter()
            .all(|(q, _)| q.passengers == party)
    );
    let best = &outcome.trips[0];
    assert_eq!(link_passengers(&best.trip.booking_url), vec![1, 1, 2]);
    let row = &outcome.pairs[0].ranked[0].itinerary;
    assert_eq!(
        link_passengers(row.selected_url.as_deref().unwrap()),
        vec![1, 1, 2]
    );
    assert_eq!(best.cost.price, 1200);
    assert_eq!(best.cost.time_cost, 3 * (180 + 480) * 40 / 60);
}

#[tokio::test]
async fn passengers_default_to_the_saved_preferences() {
    let engine = engine(Arc::new(FakeSource::new()), None, Config::default()).await;
    assert_eq!(
        engine.passengers(None, None).await.unwrap(),
        Passengers::adults(1)
    );
    let mut prefs = engine.store.load_prefs().await.unwrap();
    prefs.default_adults = 2;
    engine.store.save_prefs(&prefs).await.unwrap();

    assert_eq!(
        engine.passengers(None, None).await.unwrap(),
        Passengers::adults(2)
    );
    assert_eq!(
        engine.passengers(None, Some(1)).await.unwrap(),
        Passengers {
            children: 1,
            ..Passengers::adults(2)
        }
    );
    assert_eq!(
        engine.passengers(Some(3), None).await.unwrap(),
        Passengers::adults(3)
    );
    assert!(engine.passengers(Some(0), None).await.is_err());
    assert!(engine.passengers(Some(9), Some(1)).await.is_err());
}

fn day_text(day: &flinder_engine::CheapestDay) -> String {
    let window = if day.in_window { " window" } else { "" };
    format!("{} {} {}{window}", day.date, day.price, day.stops)
}

#[tokio::test]
async fn cheapest_days_read_the_month_matrix_for_the_home_city() {
    let mut swf = calendar_row("SWF", "LAX", "2030-12-02", None, 50);
    swf.transfers = 3;
    let mut stopping = calendar_row("NYC", "LAX", "2030-12-19", None, 150);
    stopping.transfers = 1;
    let calendar = Arc::new(
        FakeSource::new()
            .with_city("NYC", &["NYC", "SWF"])
            .with_month_matrix(vec![
                calendar_row("NYC", "LAX", "2030-12-01", None, 300),
                swf,
                stopping,
                calendar_row("NYC", "LAX", "2030-12-20", None, 120),
            ]),
    );
    let engine = engine(
        Arc::new(FakeSource::new()),
        Some(calendar.clone()),
        Config::default(),
    )
    .await;
    let dates = TripDates {
        depart: DateSpec::Range {
            from: "2030-12-19".parse().unwrap(),
            to: "2030-12-21".parse().unwrap(),
        },
        ret: Some(ReturnSpec::Length {
            min_nights: 7,
            max_nights: 7,
        }),
        min_nights: None,
    };

    let days = engine.cheapest_days(&request(&[], dates)).await.unwrap();

    let days: Vec<String> = days.iter().map(day_text).collect();
    assert_eq!(
        days,
        vec![
            "2030-12-01 300 0",
            "2030-12-19 150 1 window",
            "2030-12-20 120 0 window"
        ]
    );
    let calls: Vec<String> = calendar
        .month_matrix_calls()
        .iter()
        .map(call_text)
        .collect();
    assert_eq!(calls, vec!["NYC-LAX 2030-12 ow"]);
}

#[tokio::test]
async fn cheapest_days_merge_named_airports_by_the_lowest_price() {
    let calendar = Arc::new(FakeSource::new().with_month_matrix(vec![
        calendar_row("JFK", "LAX", "2030-12-20", None, 200),
        calendar_row("LGA", "LAX", "2030-12-20", None, 180),
        calendar_row("LGA", "LAX", "2031-01-02", None, 90),
    ]));
    let engine = engine(
        Arc::new(FakeSource::new()),
        Some(calendar.clone()),
        Config::default(),
    )
    .await;

    let days = engine
        .cheapest_days(&request(
            &["JFK", "LGA"],
            one_way_range("2030-12-30", "2031-01-02"),
        ))
        .await
        .unwrap();

    let days: Vec<String> = days.iter().map(day_text).collect();
    assert_eq!(days, vec!["2030-12-20 180 0", "2031-01-02 90 0 window"]);
    assert_eq!(calendar.month_matrix_calls().len(), 4);
}

#[tokio::test]
async fn cheapest_days_are_empty_without_a_calendar() {
    let engine = engine(Arc::new(FakeSource::new()), None, Config::default()).await;
    let days = engine
        .cheapest_days(&request(&[], one_way("2030-12-20")))
        .await
        .unwrap();
    assert!(days.is_empty());
}

#[tokio::test]
async fn an_invalid_party_is_rejected_before_any_request() {
    let google = Arc::new(FakeSource::new());
    let engine = engine(google.clone(), None, Config::default()).await;
    let mut req = request(&["JFK"], one_way("2030-03-10"));
    req.passengers = Passengers::adults(0);

    let searched = engine.search(&req).await;
    let pairs = vec![pair("2030-03-10", None)];
    let direct = engine.search_pairs_with_progress(&req, pairs, |_| {}).await;
    let days = engine.cheapest_days(&req).await;

    assert!(searched.is_err());
    assert!(direct.is_err());
    assert!(days.is_err());
    assert!(google.search_calls().is_empty());
}

fn new_year_trip() -> TripDates {
    TripDates {
        depart: DateSpec::Range {
            from: "2030-12-30".parse().unwrap(),
            to: "2030-12-31".parse().unwrap(),
        },
        ret: Some(ReturnSpec::Dates(DateSpec::Range {
            from: "2031-01-05".parse().unwrap(),
            to: "2031-01-07".parse().unwrap(),
        })),
        min_nights: None,
    }
}

#[tokio::test]
async fn city_level_rows_named_by_the_city_code_still_score_pairs() {
    let calendar = Arc::new(FakeSource::new().with_calendar(vec![
        calendar_row("NYC", "LAX", "2030-12-30", None, 100),
        calendar_row("NYC", "LAX", "2030-12-31", None, 90),
        calendar_row("SWF", "LAX", "2030-12-31", None, 10),
        calendar_row("LAX", "NYC", "2031-01-05", None, 80),
        calendar_row("LAX", "NYC", "2031-01-06", None, 70),
    ]));
    let config = Config {
        prune_to: 2,
        ..Config::default()
    };
    let engine = engine(Arc::new(FakeSource::new()), Some(calendar), config).await;

    let pairs = engine
        .plan_pairs(&request(&[], new_year_trip()))
        .await
        .unwrap();

    assert_eq!(
        pairs,
        vec![
            pair("2030-12-30", Some("2031-01-06")),
            pair("2030-12-31", Some("2031-01-06"))
        ]
    );
}

#[tokio::test]
async fn one_way_legs_are_not_fetched_when_exact_prices_cover_every_pair() {
    let calendar = Arc::new(FakeSource::new().with_calendar(vec![
        calendar_row("JFK", "LAX", "2030-03-10", Some("2030-03-20"), 300),
        calendar_row("JFK", "LAX", "2030-03-11", Some("2030-03-20"), 200),
        calendar_row("JFK", "LAX", "2030-03-12", Some("2030-03-20"), 400),
    ]));
    let config = Config {
        prune_to: 2,
        ..Config::default()
    };
    let engine = engine(Arc::new(FakeSource::new()), Some(calendar.clone()), config).await;

    let pairs = engine
        .plan_pairs(&request(
            &["JFK"],
            depart_range_returning("2030-03-10", "2030-03-12", "2030-03-20"),
        ))
        .await
        .unwrap();

    assert_eq!(kept_departures(&pairs), vec!["2030-03-10", "2030-03-11"]);
    let calls: Vec<String> = calendar.calendar_calls().iter().map(call_text).collect();
    assert_eq!(calls, vec!["JFK-LAX 2030-03 rt"]);
}

#[tokio::test]
async fn one_way_legs_are_fetched_only_for_months_with_unpriced_pairs() {
    let calendar = Arc::new(FakeSource::new().with_calendar(vec![
        calendar_row("JFK", "LAX", "2030-03-30", Some("2030-04-02"), 300),
        calendar_row("JFK", "LAX", "2030-03-31", Some("2030-04-02"), 200),
    ]));
    let config = Config {
        prune_to: 2,
        ..Config::default()
    };
    let engine = engine(Arc::new(FakeSource::new()), Some(calendar.clone()), config).await;

    engine
        .plan_pairs(&request(
            &["JFK"],
            depart_range_returning("2030-03-30", "2030-04-01", "2030-04-02"),
        ))
        .await
        .unwrap();

    let calls: Vec<String> = calendar.calendar_calls().iter().map(call_text).collect();
    assert_eq!(
        calls,
        vec![
            "JFK-LAX 2030-03 rt",
            "JFK-LAX 2030-04 rt",
            "JFK-LAX 2030-04 ow",
            "LAX-JFK 2030-04 ow"
        ]
    );
}

#[tokio::test]
async fn failed_calendar_lookups_are_reported_as_degraded_pruning() {
    let calendar = Arc::new(FakeSource::new().with_calendar_failure("503 unavailable"));
    let config = Config {
        prune_to: 2,
        ..Config::default()
    };
    let engine = engine(Arc::new(FakeSource::new()), Some(calendar), config).await;
    let req = request(&["JFK"], one_way_range("2030-03-10", "2030-03-14"));

    let plan = engine.plan_pairs_capped(&req, usize::MAX).await.unwrap();
    let outcome = engine.search(&req).await.unwrap();

    assert_eq!(plan.pairs.len(), 2);
    let warning = plan.warning.as_deref().unwrap();
    assert!(warning.contains("503 unavailable"), "{warning}");
    assert!(warning.contains("spread evenly"), "{warning}");
    assert_eq!(outcome.warnings, vec![warning.to_string()]);
}

#[tokio::test]
async fn cheapest_days_fail_when_every_month_matrix_lookup_fails() {
    let calendar = Arc::new(FakeSource::new().with_calendar_failure("503 unavailable"));
    let engine = engine(
        Arc::new(FakeSource::new()),
        Some(calendar),
        Config::default(),
    )
    .await;

    let err = engine
        .cheapest_days(&request(&[], one_way("2030-12-20")))
        .await
        .unwrap_err();

    assert!(format!("{err:#}").contains("503 unavailable"), "{err:#}");
}

async fn with_ewr_never(engine: &Engine) {
    let mut prefs = flinder_core::Preferences::default();
    prefs.home.airports[2].tier = flinder_core::AirportTier::Never;
    engine.store.save_prefs(&prefs).await.unwrap();
}

#[tokio::test]
async fn cheapest_days_skip_the_city_when_a_city_airport_is_never() {
    let calendar = Arc::new(FakeSource::new().with_month_matrix(vec![
        calendar_row("JFK", "LAX", "2030-12-20", None, 200),
        calendar_row("LGA", "LAX", "2030-12-20", None, 180),
        calendar_row("NYC", "LAX", "2030-12-20", None, 90),
    ]));
    let engine = engine(
        Arc::new(FakeSource::new()),
        Some(calendar.clone()),
        Config::default(),
    )
    .await;
    with_ewr_never(&engine).await;

    let days = engine
        .cheapest_days(&request(&[], one_way("2030-12-20")))
        .await
        .unwrap();

    let calls: Vec<String> = calendar
        .month_matrix_calls()
        .iter()
        .map(call_text)
        .collect();
    assert_eq!(calls, vec!["JFK-LAX 2030-12 ow", "LGA-LAX 2030-12 ow"]);
    let days: Vec<String> = days.iter().map(day_text).collect();
    assert_eq!(days, vec!["2030-12-20 180 0 window"]);
}

#[tokio::test]
async fn cheapest_days_are_cached_per_route_month_and_currency() {
    let calendar = Arc::new(FakeSource::new().with_month_matrix(vec![
        calendar_row("NYC", "LAX", "2030-12-20", None, 120),
        calendar_row("NYC", "SFO", "2030-12-20", None, 150),
    ]));
    let engine = engine(
        Arc::new(FakeSource::new()),
        Some(calendar.clone()),
        Config::default(),
    )
    .await;
    let lax = request(&[], one_way("2030-12-20"));
    let mut sfo = request(&[], one_way("2030-12-21"));
    sfo.destination = "SFO".into();

    let first = engine.cheapest_days(&lax).await.unwrap();
    let again = engine.cheapest_days(&lax).await.unwrap();
    engine.cheapest_days(&sfo).await.unwrap();

    assert_eq!(first, again);
    let calls: Vec<String> = calendar
        .month_matrix_calls()
        .iter()
        .map(call_text)
        .collect();
    assert_eq!(calls, vec!["NYC-LAX 2030-12 ow", "NYC-SFO 2030-12 ow"]);
}

#[tokio::test]
async fn partial_city_results_search_the_missing_usable_home_airports() {
    let day = pair("2030-03-10", None);
    let google = Arc::new(
        FakeSource::new()
            .with_itineraries(NEW_YORK, "LAX", day, vec![itinerary("JFK", "LAX", 300)])
            .with_itineraries("LGA", "LAX", day, vec![itinerary("LGA", "LAX", 250)]),
    );
    let engine = engine(google.clone(), None, Config::default()).await;

    let outcome = engine
        .search(&request(&[], one_way("2030-03-10")))
        .await
        .unwrap();

    let origins: Vec<String> = google
        .search_calls()
        .into_iter()
        .map(|q| q.origin)
        .collect();
    assert_eq!(origins, vec![NEW_YORK, "LGA"]);
    let ranked: Vec<&str> = outcome.pairs[0]
        .ranked
        .iter()
        .map(|r| r.itinerary.origin())
        .collect();
    assert_eq!(ranked, vec!["LGA", "JFK"]);
}

const NO_FIT_WARNING: &str = "No flights match your times; showing the closest";

fn departing_after(text: &str) -> LegTimes {
    LegTimes {
        depart: TimeWindow::parse(text).unwrap(),
        ..LegTimes::default()
    }
}

fn outbound_at(number: &str, depart: &str, price: i64) -> flinder_core::Itinerary {
    flight(
        "JFK",
        "LAX",
        number,
        &format!("2030-03-10 {depart}"),
        "2030-03-10 23:00",
        price,
    )
}

fn timed_request(times: TripTimes) -> SearchRequest {
    SearchRequest {
        times,
        ..request(&["JFK"], week_in_march())
    }
}

fn trip_numbers(outcome: &flinder_engine::SearchOutcome) -> Vec<String> {
    outcome
        .trips
        .iter()
        .map(|t| {
            let ret = t.trip.ret.as_ref().map(|r| r.flight_numbers_text());
            format!(
                "{}/{}",
                t.trip.outbound.flight_numbers_text(),
                ret.unwrap_or_default()
            )
        })
        .collect()
}

fn early_and_late_outbounds() -> FakeSource {
    let dates = march_pair();
    FakeSource::new()
        .with_itineraries(
            "JFK",
            "LAX",
            dates,
            vec![
                outbound_at("XX1", "09:00", 300),
                outbound_at("XX2", "13:00", 500),
            ],
        )
        .with_returns(
            "JFK",
            "LAX",
            dates,
            "XX1",
            vec![inbound("YY1", "15:00", "23:00", 300)],
        )
        .with_returns(
            "JFK",
            "LAX",
            dates,
            "XX2",
            vec![inbound("YY2", "15:00", "23:00", 500)],
        )
}

#[tokio::test]
async fn outbounds_outside_the_window_are_dropped_before_returns_are_fetched() {
    let google = Arc::new(early_and_late_outbounds());
    let config = Config {
        booking_candidates: 1,
        ..Config::default()
    };
    let engine = engine(google.clone(), None, config).await;
    let times = TripTimes {
        outbound: departing_after("12:00-"),
        ..TripTimes::default()
    };

    let outcome = engine.search(&timed_request(times)).await.unwrap();

    let asked: Vec<String> = google
        .return_calls()
        .iter()
        .map(|(_, segments)| segments[0].flight_number.clone())
        .collect();
    assert_eq!(asked, vec!["XX2"]);
    assert_eq!(trip_numbers(&outcome), vec!["XX2/YY2"]);
    assert_eq!(outcome.pairs[0].ranked.len(), 1);
    assert_eq!(outcome.pairs[0].cheapest, Some(500));
    assert!(outcome.warnings.is_empty());
}

#[tokio::test]
async fn the_google_link_carries_the_time_windows() {
    let engine = engine(
        Arc::new(early_and_late_outbounds()),
        None,
        Config::default(),
    )
    .await;
    let times = TripTimes {
        outbound: departing_after("12:00-"),
        ret: departing_after("-18:00"),
    };

    let timed = engine.search(&timed_request(times)).await.unwrap();
    let open = engine
        .search(&timed_request(TripTimes::default()))
        .await
        .unwrap();

    assert_eq!(
        open.google_url.as_deref(),
        Some("https://fake.test/JFK-LAX")
    );
    let info = link_info(timed.google_url.as_deref().unwrap());
    let windows: Vec<(Option<i32>, Option<i32>)> = info
        .data
        .iter()
        .map(|leg| (leg.earliest_departure, leg.latest_departure))
        .collect();
    assert_eq!(windows, vec![(Some(12), Some(23)), (Some(0), Some(17))]);
}

#[tokio::test]
async fn when_no_outbound_fits_the_closest_are_kept_with_a_note_and_a_warning() {
    let google = Arc::new(early_and_late_outbounds());
    let engine = engine(google, None, Config::default()).await;
    let times = TripTimes {
        outbound: departing_after("14:00-"),
        ..TripTimes::default()
    };

    let outcome = engine.search(&timed_request(times)).await.unwrap();

    assert_eq!(outcome.pairs[0].ranked.len(), 2);
    let notes = &outcome.pairs[0].ranked[0].cost.notes;
    assert!(
        notes.iter().any(|n| n.starts_with("Outside your times")),
        "{notes:?}"
    );
    assert_eq!(outcome.warnings, vec![NO_FIT_WARNING]);
}

fn early_and_late_returns() -> FakeSource {
    let dates = march_pair();
    FakeSource::new()
        .with_itineraries("JFK", "LAX", dates, vec![outbound("XX1", 400)])
        .with_returns(
            "JFK",
            "LAX",
            dates,
            "XX1",
            vec![
                inbound("YY1", "08:00", "16:00", 400),
                inbound("YY2", "13:00", "21:00", 450),
            ],
        )
}

#[tokio::test]
async fn returns_outside_the_window_are_dropped() {
    let engine = engine(Arc::new(early_and_late_returns()), None, Config::default()).await;
    let times = TripTimes {
        ret: departing_after("12:00-"),
        ..TripTimes::default()
    };

    let outcome = engine.search(&timed_request(times)).await.unwrap();

    assert_eq!(trip_numbers(&outcome), vec!["XX1/YY2"]);
    assert!(outcome.warnings.is_empty());
}

#[tokio::test]
async fn when_no_return_fits_the_closest_are_kept_with_a_note_and_a_warning() {
    let engine = engine(Arc::new(early_and_late_returns()), None, Config::default()).await;
    let times = TripTimes {
        ret: departing_after("14:00-"),
        ..TripTimes::default()
    };

    let outcome = engine.search(&timed_request(times)).await.unwrap();

    assert_eq!(trip_numbers(&outcome), vec!["XX1/YY1", "XX1/YY2"]);
    assert!(outcome.trips.iter().all(|t| {
        t.cost
            .notes
            .iter()
            .any(|n| n.starts_with("Outside your times"))
    }));
    assert_eq!(outcome.warnings, vec![NO_FIT_WARNING]);
}

#[tokio::test]
async fn one_way_searches_ignore_the_return_window() {
    let day = pair("2030-03-10", None);
    let google = Arc::new(FakeSource::new().with_itineraries(
        "JFK",
        "LAX",
        day,
        vec![outbound_at("XX1", "09:00", 300)],
    ));
    let engine = engine(google, None, Config::default()).await;
    let request = SearchRequest {
        times: TripTimes {
            ret: departing_after("14:00-"),
            ..TripTimes::default()
        },
        ..request(&["JFK"], one_way("2030-03-10"))
    };

    let outcome = engine.search(&request).await.unwrap();

    assert_eq!(outcome.trips.len(), 1);
    assert!(outcome.warnings.is_empty());
}

fn one_way_at(number: &str, day: &str, depart: &str, price: i64) -> flinder_core::Itinerary {
    flight(
        "JFK",
        "LAX",
        number,
        &format!("{day} {depart}"),
        &format!("{day} 23:00"),
        price,
    )
}

fn early_and_late_days() -> FakeSource {
    FakeSource::new()
        .with_itineraries(
            "JFK",
            "LAX",
            pair("2030-03-10", None),
            vec![
                one_way_at("XX1", "2030-03-10", "13:00", 500),
                one_way_at("XX2", "2030-03-10", "08:00", 300),
            ],
        )
        .with_itineraries(
            "JFK",
            "LAX",
            pair("2030-03-11", None),
            vec![one_way_at("XX3", "2030-03-11", "09:00", 300)],
        )
}

fn two_days_after(window: &str) -> SearchRequest {
    SearchRequest {
        times: TripTimes {
            outbound: departing_after(window),
            ..TripTimes::default()
        },
        ..request(&["JFK"], one_way_range("2030-03-10", "2030-03-11"))
    }
}

#[tokio::test]
async fn a_pair_left_without_flights_in_the_window_says_so() {
    let engine = engine(Arc::new(early_and_late_days()), None, Config::default()).await;

    let outcome = engine.search(&two_days_after("12:00-")).await.unwrap();

    let emptied = &outcome.pairs[1];
    assert!(emptied.ranked.is_empty());
    assert_eq!(emptied.error.as_deref(), Some("No flights in your times"));
    assert!(outcome.pairs[0].error.is_none());
}

#[tokio::test]
async fn a_pair_without_any_of_the_closest_flights_says_so() {
    let source = early_and_late_days().with_itineraries(
        "JFK",
        "LAX",
        pair("2030-03-10", None),
        vec![
            one_way_at("XX1", "2030-03-10", "13:00", 500),
            one_way_at("XX2", "2030-03-10", "13:30", 300),
            one_way_at("XX4", "2030-03-10", "13:45", 300),
        ],
    );
    let engine = engine(Arc::new(source), None, Config::default()).await;

    let outcome = engine.search(&two_days_after("14:00-")).await.unwrap();

    assert_eq!(outcome.pairs[0].ranked.len(), 3);
    assert!(outcome.pairs[1].ranked.is_empty());
    assert_eq!(
        outcome.pairs[1].error.as_deref(),
        Some("No flights in your times")
    );
    assert_eq!(outcome.warnings, vec![NO_FIT_WARNING]);
}

#[tokio::test]
async fn progress_rows_leave_out_flights_outside_the_window() {
    let engine = engine(Arc::new(early_and_late_days()), None, Config::default()).await;
    let mut shown = Vec::new();

    engine
        .search_with_progress(&two_days_after("12:00-"), |event| {
            if let SearchProgress::Pair(result) = event {
                shown.extend(
                    result
                        .ranked
                        .iter()
                        .map(|r| r.itinerary.flight_numbers_text()),
                );
            }
        })
        .await
        .unwrap();

    assert_eq!(shown, vec!["XX1"]);
}

fn via_ord(from: &str, to: &str, number: &str, day: &str, price: i64) -> flinder_core::Itinerary {
    let mut trip = flight(
        from,
        "ORD",
        number,
        &format!("{day} 08:00"),
        &format!("{day} 10:00"),
        price,
    );
    let onward = flight(
        "ORD",
        to,
        &format!("{number}1"),
        &format!("{day} 11:00"),
        &format!("{day} 14:00"),
        price,
    );
    trip.segments.extend(onward.segments);
    trip.total_duration_min = 360;
    trip
}

async fn nonstop_only_engine(google: Arc<FakeSource>) -> Engine {
    let engine = engine(google, None, Config::default()).await;
    let mut prefs = engine.store.load_prefs().await.unwrap();
    prefs.max_stops = Some(0);
    engine.store.save_prefs(&prefs).await.unwrap();
    engine
}

#[tokio::test]
async fn nonstop_only_search_without_nonstops_shows_flights_with_stops() {
    let day = pair("2030-03-10", None);
    let google = Arc::new(FakeSource::new().with_itineraries(
        "JFK",
        "LAX",
        day,
        vec![via_ord("JFK", "LAX", "XX1", "2030-03-10", 250)],
    ));
    let engine = nonstop_only_engine(google.clone()).await;

    let outcome = engine
        .search(&request(&["JFK"], one_way("2030-03-10")))
        .await
        .unwrap();

    assert_eq!(outcome.pairs[0].ranked.len(), 1);
    assert_eq!(outcome.pairs[0].error, None);
    assert_eq!(outcome.trips.len(), 1);
    assert_eq!(
        outcome.warnings,
        vec!["No nonstop flights found, so these include stops"]
    );
    let stops: Vec<Option<u8>> = google.search_calls().iter().map(|q| q.max_stops).collect();
    assert_eq!(stops, vec![Some(0), None]);
}

#[tokio::test]
async fn strict_nonstop_only_search_never_widens_to_stops() {
    let day = pair("2030-03-10", None);
    let google = Arc::new(FakeSource::new().with_itineraries(
        "JFK",
        "LAX",
        day,
        vec![via_ord("JFK", "LAX", "XX1", "2030-03-10", 250)],
    ));
    let engine = nonstop_only_engine(google.clone()).await;
    let mut prefs = engine.store.load_prefs().await.unwrap();
    prefs.strict = true;
    engine.store.save_prefs(&prefs).await.unwrap();

    let outcome = engine
        .search(&request(&["JFK"], one_way("2030-03-10")))
        .await
        .unwrap();

    assert!(outcome.trips.is_empty());
    assert_eq!(
        outcome.warnings,
        vec![
            "No trips fit your strict preferences (bedtime, times and stop limit), so nothing is shown"
        ]
    );
    let stops: Vec<Option<u8>> = google.search_calls().iter().map(|q| q.max_stops).collect();
    assert_eq!(stops, vec![Some(0)]);
}

#[tokio::test]
async fn nonstop_only_search_keeps_nonstops_when_there_are_some() {
    let day = pair("2030-03-10", None);
    let google = Arc::new(FakeSource::new().with_itineraries(
        "JFK",
        "LAX",
        day,
        vec![
            itinerary("JFK", "LAX", 400),
            via_ord("JFK", "LAX", "XX1", "2030-03-10", 150),
        ],
    ));
    let engine = nonstop_only_engine(google.clone()).await;

    let outcome = engine
        .search(&request(&["JFK"], one_way("2030-03-10")))
        .await
        .unwrap();

    let prices: Vec<i64> = outcome.pairs[0]
        .ranked
        .iter()
        .map(|r| r.itinerary.price.amount)
        .collect();
    assert_eq!(prices, vec![400]);
    assert!(outcome.warnings.is_empty());
    assert_eq!(google.search_calls().len(), 1);
}

#[tokio::test]
async fn nonstop_only_round_trip_without_nonstop_returns_shows_returns_with_stops() {
    let dates = march_pair();
    let google = Arc::new(
        FakeSource::new()
            .with_itineraries("JFK", "LAX", dates, vec![outbound("XX1", 400)])
            .with_returns(
                "JFK",
                "LAX",
                dates,
                "XX1",
                vec![via_ord("LAX", "JFK", "XX7", "2030-03-17", 380)],
            ),
    );
    let engine = nonstop_only_engine(google.clone()).await;

    let outcome = engine
        .search(&request(&["JFK"], week_in_march()))
        .await
        .unwrap();

    let trip = &outcome.trips[0].trip;
    assert_eq!(trip.ret.as_ref().unwrap().stops(), 1);
    assert!(outcome.trip_errors.is_empty());
    assert_eq!(
        outcome.warnings,
        vec!["No nonstop flights found, so these include stops"]
    );
    let stops: Vec<Option<u8>> = google
        .return_calls()
        .iter()
        .map(|(q, _)| q.max_stops)
        .collect();
    assert_eq!(stops, vec![Some(0), None]);
}

#[tokio::test]
async fn nonstop_only_search_with_no_flights_at_all_is_still_no_results() {
    let google = Arc::new(FakeSource::new());
    let engine = nonstop_only_engine(google.clone()).await;

    let outcome = engine
        .search(&request(&["JFK"], one_way("2030-03-10")))
        .await
        .unwrap();

    assert_eq!(outcome.pairs[0].error.as_deref(), Some("no results"));
    assert!(outcome.warnings.is_empty());
}

fn with_stop_limit(dates: TripDates, max_stops: u8) -> SearchRequest {
    SearchRequest {
        max_stops: Some(max_stops),
        ..request(&["JFK"], dates)
    }
}

fn via_ord_and_den(
    from: &str,
    to: &str,
    number: &str,
    day: &str,
    price: i64,
) -> flinder_core::Itinerary {
    let mut trip = via_ord(from, "DEN", number, day, price);
    let last = flight(
        "DEN",
        to,
        &format!("{number}2"),
        &format!("{day} 15:00"),
        &format!("{day} 17:00"),
        price,
    );
    trip.segments.extend(last.segments);
    trip.total_duration_min = 540;
    trip
}

#[tokio::test]
async fn an_explicit_stop_limit_never_widens_to_more_stops() {
    let day = pair("2030-03-10", None);
    let google = Arc::new(FakeSource::new().with_itineraries(
        "JFK",
        "LAX",
        day,
        vec![via_ord("JFK", "LAX", "XX1", "2030-03-10", 250)],
    ));
    let engine = nonstop_only_engine(google.clone()).await;

    let outcome = engine
        .search(&with_stop_limit(one_way("2030-03-10"), 0))
        .await
        .unwrap();

    assert!(outcome.trips.is_empty());
    assert!(outcome.pairs[0].ranked.is_empty());
    assert_eq!(
        outcome.warnings,
        vec!["No nonstop trips found; this search is limited to nonstop flights"]
    );
    let stops: Vec<Option<u8>> = google.search_calls().iter().map(|q| q.max_stops).collect();
    assert_eq!(stops, vec![Some(0)]);
}

#[tokio::test]
async fn an_explicit_stop_limit_never_widens_the_returns() {
    let dates = march_pair();
    let google = Arc::new(
        FakeSource::new()
            .with_itineraries("JFK", "LAX", dates, vec![outbound("XX1", 400)])
            .with_returns(
                "JFK",
                "LAX",
                dates,
                "XX1",
                vec![via_ord("LAX", "JFK", "XX7", "2030-03-17", 380)],
            ),
    );
    let engine = engine(google.clone(), None, Config::default()).await;

    let outcome = engine
        .search(&with_stop_limit(week_in_march(), 0))
        .await
        .unwrap();

    assert!(outcome.trips.iter().all(|t| !t.trip.is_complete()));
    assert!(outcome.warnings.contains(
        &"No nonstop trips found; this search is limited to nonstop flights".to_string()
    ));
    let stops: Vec<Option<u8>> = google
        .return_calls()
        .iter()
        .map(|(q, _)| q.max_stops)
        .collect();
    assert_eq!(stops, vec![Some(0)]);
}

#[tokio::test]
async fn an_explicit_stop_limit_overrides_the_preference() {
    let day = pair("2030-03-10", None);
    let google = Arc::new(FakeSource::new().with_itineraries(
        "JFK",
        "LAX",
        day,
        vec![
            via_ord("JFK", "LAX", "XX1", "2030-03-10", 250),
            via_ord_and_den("JFK", "LAX", "XX3", "2030-03-10", 100),
        ],
    ));
    let engine = nonstop_only_engine(google.clone()).await;

    let outcome = engine
        .search(&with_stop_limit(one_way("2030-03-10"), 1))
        .await
        .unwrap();

    let prices: Vec<i64> = outcome.trips.iter().map(|t| t.trip.price.amount).collect();
    assert_eq!(prices, vec![250]);
    assert!(outcome.warnings.is_empty());
    let stops: Vec<Option<u8>> = google.search_calls().iter().map(|q| q.max_stops).collect();
    assert_eq!(stops, vec![Some(1)]);
}

#[tokio::test]
async fn an_explicit_stop_limit_drops_longer_legs_google_lets_through() {
    let dates = march_pair();
    let google = Arc::new(
        FakeSource::new()
            .ignoring_stop_filter()
            .with_itineraries(
                "JFK",
                "LAX",
                dates,
                vec![
                    outbound("XX1", 400),
                    via_ord_and_den("JFK", "LAX", "XX3", "2030-03-10", 90),
                ],
            )
            .with_returns(
                "JFK",
                "LAX",
                dates,
                "XX1",
                vec![
                    via_ord_and_den("LAX", "JFK", "XX5", "2030-03-17", 380),
                    via_ord("LAX", "JFK", "XX7", "2030-03-17", 520),
                ],
            ),
    );
    let engine = engine(google, None, Config::default()).await;

    let outcome = engine
        .search(&with_stop_limit(week_in_march(), 1))
        .await
        .unwrap();

    assert!(!outcome.trips.is_empty());
    for ranked in &outcome.trips {
        assert!(ranked.trip.outbound.stops() <= 1);
        assert!(ranked.trip.ret.as_ref().unwrap().stops() <= 1);
    }
    assert!(
        outcome.pairs[0]
            .ranked
            .iter()
            .all(|r| r.itinerary.stops() <= 1)
    );
    assert_eq!(outcome.trips[0].trip.price.amount, 520);
}

#[tokio::test]
async fn a_stop_limit_above_googles_filter_is_rejected() {
    let engine = engine(Arc::new(FakeSource::new()), None, Config::default()).await;
    let error = engine
        .search(&with_stop_limit(one_way("2030-03-10"), 3))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("max_stops must be 0, 1 or 2"), "{error}");
}
