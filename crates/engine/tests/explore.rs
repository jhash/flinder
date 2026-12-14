use std::sync::Arc;

use chrono::{Datelike, NaiveDate};
use flinder_core::{DatePrice, DateSpec, FareSource, ReturnSpec, TripDates};
use flinder_engine::testing::{FakeSource, calendar_row, itinerary, pair};
use flinder_engine::{CacheMatch, Config, Engine, ExploreRequest};
use flinder_store::Store;

async fn engine(
    google: FakeSource,
    calendar: Option<FakeSource>,
    config: Config,
) -> (Engine, Arc<FakeSource>) {
    let google = Arc::new(google);
    let store = Store::open_memory().await.unwrap();
    let calendar = calendar.map(|c| Arc::new(c) as Arc<dyn FareSource>);
    let engine = Engine::new(
        store,
        google.clone() as Arc<dyn FareSource>,
        calendar,
        config,
    );
    (engine, google)
}

fn window() -> TripDates {
    TripDates {
        depart: DateSpec::Range {
            from: "2030-03-10".parse().unwrap(),
            to: "2030-03-20".parse().unwrap(),
        },
        ret: Some(ReturnSpec::Length {
            min_nights: 3,
            max_nights: 5,
        }),
        min_nights: None,
    }
}

fn request(max_price: Option<i64>) -> ExploreRequest {
    ExploreRequest {
        dates: window(),
        max_price,
        destinations: None,
        adults: 1,
        children: 0,
    }
}

fn calendar() -> FakeSource {
    FakeSource::new().with_calendar(vec![
        calendar_row("JFK", "LAX", "2030-03-12", Some("2030-03-16"), 200),
        calendar_row("JFK", "LAX", "2030-03-14", Some("2030-03-18"), 260),
        calendar_row("JFK", "MIA", "2030-03-11", Some("2030-03-15"), 120),
        calendar_row("JFK", "SEA", "2030-03-13", Some("2030-03-17"), 180),
        calendar_row("JFK", "BOS", "2030-03-25", Some("2030-03-29"), 40),
    ])
}

fn live() -> FakeSource {
    FakeSource::new()
        .with_itineraries(
            "JFK",
            "LAX",
            pair("2030-03-12", Some("2030-03-16")),
            vec![itinerary("JFK", "LAX", 210)],
        )
        .with_itineraries(
            "JFK",
            "MIA",
            pair("2030-03-11", Some("2030-03-15")),
            vec![itinerary("JFK", "MIA", 400)],
        )
        .with_itineraries(
            "JFK",
            "SEA",
            pair("2030-03-13", Some("2030-03-17")),
            vec![itinerary("JFK", "SEA", 190)],
        )
}

#[tokio::test]
async fn ranks_by_live_effective_and_skips_departures_outside_the_window() {
    let (engine, _) = engine(live(), Some(calendar()), Config::default()).await;

    let hits = engine.explore(&request(None)).await.unwrap();

    let order: Vec<_> = hits.iter().map(|h| h.destination.as_str()).collect();
    assert_eq!(order, vec!["SEA", "LAX", "MIA"]);
    let lax = &hits[1];
    assert_eq!(lax.cached_price, Some(200));
    assert_eq!(lax.cache, CacheMatch::SameDates);
    assert_eq!(lax.dates, pair("2030-03-12", Some("2030-03-16")));
    assert_eq!(lax.live.as_ref().unwrap().itinerary.price.amount, 210);
}

#[tokio::test]
async fn max_price_filters_cached_rows_and_live_totals() {
    let (engine, _) = engine(live(), Some(calendar()), Config::default()).await;

    let hits = engine.explore(&request(Some(190))).await.unwrap();

    let order: Vec<_> = hits.iter().map(|h| h.destination.as_str()).collect();
    assert_eq!(order, vec!["SEA"]);
}

#[tokio::test]
async fn candidate_limit_keeps_cheapest_cached_destinations() {
    let config = Config {
        explore_candidates: 2,
        ..Config::default()
    };
    let (engine, google) = engine(live(), Some(calendar()), config).await;

    let hits = engine.explore(&request(None)).await.unwrap();

    let mut destinations: Vec<_> = hits.iter().map(|h| h.destination.clone()).collect();
    destinations.sort();
    assert_eq!(destinations, vec!["MIA", "SEA"]);
    let mut searched: Vec<_> = google
        .search_calls()
        .into_iter()
        .map(|q| q.destination)
        .collect();
    searched.sort();
    searched.dedup();
    assert_eq!(searched, vec!["MIA", "SEA"]);
}

#[tokio::test]
async fn failed_live_search_keeps_cached_hit() {
    let (engine, _) = engine(FakeSource::new(), Some(calendar()), Config::default()).await;

    let hits = engine.explore(&request(None)).await.unwrap();

    assert_eq!(hits.len(), 3);
    assert!(hits.iter().all(|h| h.live.is_none()));
    assert_eq!(hits[0].destination, "MIA");
}

#[tokio::test]
async fn without_calendar_uses_requested_destinations() {
    let (engine, google) = engine(live(), None, Config::default()).await;
    let mut req = request(None);
    req.destinations = Some(vec!["LAX".into()]);
    req.dates = TripDates {
        depart: DateSpec::Exact("2030-03-12".parse().unwrap()),
        ret: Some(ReturnSpec::Length {
            min_nights: 4,
            max_nights: 4,
        }),
        min_nights: None,
    };

    let hits = engine.explore(&req).await.unwrap();

    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].destination, "LAX");
    assert!(hits[0].live.is_some());
    assert!(google.search_calls().iter().all(|q| q.destination == "LAX"));
}

#[tokio::test]
async fn without_calendar_and_empty_watchlist_returns_nothing() {
    let (engine, _) = engine(live(), None, Config::default()).await;
    assert!(engine.explore(&request(None)).await.unwrap().is_empty());
}

#[tokio::test]
async fn calendar_path_includes_watchlist_destinations() {
    let calendar = calendar().with_targeted_calendar(vec![calendar_row(
        "JFK",
        "DEN",
        "2030-03-15",
        Some("2030-03-19"),
        90,
    )]);
    let google = live().with_itineraries(
        "JFK",
        "DEN",
        pair("2030-03-15", Some("2030-03-19")),
        vec![itinerary("JFK", "DEN", 95)],
    );
    let (engine, _) = engine(google, Some(calendar), Config::default()).await;
    engine.store.add_watchlist("DEN", None).await.unwrap();

    let hits = engine.explore(&request(None)).await.unwrap();

    assert!(
        hits.iter()
            .any(|h| h.destination == "DEN" && h.cached_price == Some(90))
    );
}

#[tokio::test]
async fn cheapest_cached_row_from_last_resort_airport_is_verified_from_all_home_airports() {
    let dates = pair("2030-03-12", Some("2030-03-16"));
    let calendar = FakeSource::new().with_calendar(vec![
        calendar_row("EWR", "LAX", "2030-03-12", Some("2030-03-16"), 100),
        calendar_row("JFK", "LAX", "2030-03-12", Some("2030-03-16"), 200),
    ]);
    let google = FakeSource::new()
        .with_itineraries("EWR", "LAX", dates, vec![itinerary("EWR", "LAX", 150)])
        .with_itineraries("JFK", "LAX", dates, vec![itinerary("JFK", "LAX", 300)])
        .with_itineraries("LGA", "LAX", dates, vec![itinerary("LGA", "LAX", 320)]);
    let (engine, google) = engine(google, Some(calendar), Config::default()).await;

    let hits = engine.explore(&request(None)).await.unwrap();

    assert_eq!(hits.len(), 1);
    let live = hits[0].live.as_ref().unwrap();
    assert_eq!(live.itinerary.origin(), "JFK");
    assert!(live.cost.notes.iter().all(|n| !n.contains("Only option")));
    let mut origins: Vec<_> = google
        .search_calls()
        .into_iter()
        .map(|q| q.origin)
        .collect();
    origins.sort();
    assert_eq!(origins, vec!["/m/02_286", "EWR", "JFK", "LGA"]);
}

const JFK_DECEMBER: &str = include_str!("fixtures/tp_explore_jfk_2026-12.json");

fn four_years_on(day: NaiveDate) -> NaiveDate {
    day.with_year(day.year() + 4).unwrap()
}

fn recorded_december() -> Vec<DatePrice> {
    flinder_sources::travelpayouts::parse_prices_for_dates(JFK_DECEMBER)
        .unwrap()
        .into_iter()
        .map(|mut row| {
            row.depart = four_years_on(row.depart);
            row.ret = row.ret.map(four_years_on);
            row
        })
        .collect()
}

fn holidays() -> ExploreRequest {
    ExploreRequest {
        dates: TripDates {
            depart: DateSpec::Range {
                from: "2030-12-19".parse().unwrap(),
                to: "2030-12-21".parse().unwrap(),
            },
            ret: Some(ReturnSpec::Dates(DateSpec::Range {
                from: "2030-12-31".parse().unwrap(),
                to: "2031-01-02".parse().unwrap(),
            })),
            min_nights: None,
        },
        max_price: None,
        destinations: None,
        adults: 1,
        children: 0,
    }
}

#[tokio::test]
async fn window_departures_count_even_when_the_cached_return_differs() {
    let calendar = FakeSource::new().with_calendar(recorded_december());
    let (engine, _) = engine(FakeSource::new(), Some(calendar), Config::default()).await;

    let hits = engine.explore(&holidays()).await.unwrap();

    assert_eq!(hits.len(), 15);
    let first = &hits[0];
    assert_eq!(first.destination, "MSY");
    assert_eq!(first.cached_price, Some(357));
    assert_eq!(first.cache, CacheMatch::OtherDates);
    assert_eq!(
        first.cached_dates,
        Some(pair("2030-12-19", Some("2030-12-22")))
    );
    assert_eq!(first.dates, pair("2030-12-19", Some("2030-12-31")));
    let fll = hits.iter().find(|h| h.destination == "FLL").unwrap();
    assert_eq!(fll.dates, pair("2030-12-20", Some("2031-01-01")));
    assert_eq!(fll.cache, CacheMatch::SameDates);
}

#[tokio::test]
async fn live_verification_uses_the_requested_pair_closest_to_the_cached_dates() {
    let calendar = FakeSource::new().with_calendar(recorded_december());
    let google = FakeSource::new().with_itineraries(
        "/m/02_286",
        "ORD",
        pair("2030-12-19", Some("2031-01-02")),
        vec![itinerary("LGA", "ORD", 380)],
    );
    let (engine, google) = engine(google, Some(calendar), Config::default()).await;

    let hits = engine.explore(&holidays()).await.unwrap();

    let ord = hits.iter().find(|h| h.destination == "ORD").unwrap();
    assert_eq!(
        ord.cached_dates,
        Some(pair("2030-12-19", Some("2031-01-04")))
    );
    assert_eq!(ord.live.as_ref().unwrap().itinerary.price.amount, 380);
    let requested: Vec<_> = google
        .search_calls()
        .into_iter()
        .filter(|q| q.destination == "ORD")
        .map(|q| q.dates)
        .collect();
    assert_eq!(requested[0], pair("2030-12-19", Some("2031-01-02")));
}

#[tokio::test]
async fn an_empty_window_picks_the_month_cheapest_destinations_without_their_prices() {
    let outside_window: Vec<DatePrice> = recorded_december()
        .into_iter()
        .filter(|row| !(19..=21).contains(&row.depart.day()) || row.depart.month() != 12)
        .collect();
    let calendar = FakeSource::new().with_calendar(outside_window);
    let (engine, _) = engine(FakeSource::new(), Some(calendar), Config::default()).await;

    let hits = engine.explore(&holidays()).await.unwrap();

    assert_eq!(hits.len(), 15);
    assert!(hits.iter().all(|h| h.cache == CacheMatch::MonthFallback));
    assert!(hits.iter().all(|h| h.cached_price.is_none()));
    let clt = hits.iter().find(|h| h.destination == "CLT").unwrap();
    assert_eq!(
        clt.cached_dates,
        Some(pair("2030-12-17", Some("2030-12-20")))
    );
    assert_eq!(clt.dates, pair("2030-12-19", Some("2030-12-31")));
}

#[tokio::test]
async fn explore_verifies_live_prices_for_every_adult() {
    let (engine, google) = engine(live(), Some(calendar()), Config::default()).await;
    let mut req = request(None);
    req.adults = 2;

    engine.explore(&req).await.unwrap();

    let calls = google.search_calls();
    assert!(!calls.is_empty());
    assert!(calls.iter().all(|q| q.passengers.adults == 2));
}

#[tokio::test]
async fn listed_explore_also_searches_for_every_adult() {
    let (engine, google) = engine(live(), None, Config::default()).await;
    let mut req = request(None);
    req.destinations = Some(vec!["LAX".into()]);
    req.adults = 3;

    engine.explore(&req).await.unwrap();

    assert!(
        google
            .search_calls()
            .iter()
            .all(|q| q.passengers.adults == 3)
    );
}

#[test]
fn saved_explore_requests_default_to_one_adult() {
    let json = r#"{"dates":{"depart":{"kind":"exact","date":"2030-03-12"},"ret":null},"max_price":null,"destinations":null}"#;
    let req: ExploreRequest = serde_json::from_str(json).unwrap();
    assert_eq!(req.adults, 1);
}

#[tokio::test]
async fn shortlist_keeps_cached_matches_and_checks_uncached_destinations_live() {
    let google = live().with_itineraries(
        "JFK",
        "SJU",
        pair("2030-03-10", Some("2030-03-13")),
        vec![itinerary("JFK", "SJU", 310)],
    );
    let (engine, google) = engine(google, Some(calendar()), Config::default()).await;
    let mut req = request(None);
    req.destinations = Some(vec!["MIA".into(), "SJU".into()]);

    let hits = engine.explore(&req).await.unwrap();

    let mut found: Vec<(&str, Option<i64>)> = hits
        .iter()
        .map(|h| (h.destination.as_str(), h.cached_price))
        .collect();
    found.sort();
    assert_eq!(found, vec![("MIA", Some(120)), ("SJU", None)]);
    let sju = hits.iter().find(|h| h.destination == "SJU").unwrap();
    assert_eq!(sju.cached_dates, None);
    assert_eq!(sju.cache, CacheMatch::NotCached);
    assert_eq!(sju.live.as_ref().unwrap().itinerary.price.amount, 310);
    assert!(
        google
            .search_calls()
            .iter()
            .all(|q| ["MIA", "SJU"].contains(&q.destination.as_str()))
    );
}

#[tokio::test]
async fn a_family_compares_per_person_max_price_and_cached_prices_as_party_totals() {
    let calendar = FakeSource::new().with_calendar(vec![
        calendar_row("JFK", "LAX", "2030-03-12", Some("2030-03-16"), 200),
        calendar_row("JFK", "SEA", "2030-03-13", Some("2030-03-17"), 450),
        calendar_row("JFK", "DEN", "2030-03-14", Some("2030-03-18"), 460),
        calendar_row("JFK", "MIA", "2030-03-11", Some("2030-03-15"), 100),
    ]);
    let live = FakeSource::new()
        .with_itineraries(
            "JFK",
            "LAX",
            pair("2030-03-12", Some("2030-03-16")),
            vec![itinerary("JFK", "LAX", 420)],
        )
        .with_itineraries(
            "JFK",
            "MIA",
            pair("2030-03-11", Some("2030-03-15")),
            vec![itinerary("JFK", "MIA", 1000)],
        );
    let (engine, google) = engine(live, Some(calendar), Config::default()).await;
    let req = ExploreRequest {
        children: 1,
        ..request(Some(450))
    };

    let hits = engine.explore(&req).await.unwrap();

    let found: Vec<(&str, Option<i64>)> = hits
        .iter()
        .map(|h| (h.destination.as_str(), h.cached_price))
        .collect();
    assert_eq!(found, vec![("LAX", Some(400)), ("SEA", Some(900))]);
    assert_eq!(hits[0].live.as_ref().unwrap().cost.effective, 420 + 2 * 200);
    assert!(hits[1].live.is_none());
    assert!(
        google
            .search_calls()
            .iter()
            .all(|q| q.passengers.children == 1)
    );
}

#[tokio::test]
async fn cached_prices_are_scaled_to_the_whole_party() {
    let (engine, _) = engine(FakeSource::new(), Some(calendar()), Config::default()).await;
    let mut req = request(Some(190));
    req.adults = 2;

    let hits = engine.explore(&req).await.unwrap();

    let found: Vec<(&str, Option<i64>)> = hits
        .iter()
        .map(|h| (h.destination.as_str(), h.cached_price))
        .collect();
    assert_eq!(found, vec![("MIA", Some(240)), ("SEA", Some(360))]);
}

#[tokio::test]
async fn adults_are_clamped_to_what_google_accepts() {
    for (asked, sent) in [(0, 1), (255, 9)] {
        let (engine, google) = engine(live(), Some(calendar()), Config::default()).await;
        let mut req = request(None);
        req.adults = asked;

        let hits = engine.explore(&req).await.unwrap();

        assert!(
            google
                .search_calls()
                .iter()
                .all(|q| q.passengers.adults == sent)
        );
        let mia = hits.iter().find(|h| h.destination == "MIA").unwrap();
        assert_eq!(mia.cached_price, Some(120 * i64::from(sent)));
    }
}
