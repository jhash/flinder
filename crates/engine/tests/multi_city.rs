use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::NaiveDate;
use flinder_core::multi::parse_leg_on;
use flinder_core::{
    Cabin, FareSource, Itinerary, LegSpec, LegTimes, MultiCityQuery, Passengers, Preferences, Stay,
    TimeWindow,
};
use flinder_engine::testing::{FakeSource, flight, pair};
use flinder_engine::{Config, Engine};
use flinder_sources::google::tfs::Info;
use flinder_store::Store;
use prost::Message;

async fn engine_with(google: Arc<FakeSource>, prefs: Option<Preferences>) -> Engine {
    let store = Store::open_memory().await.unwrap();
    if let Some(prefs) = prefs {
        store.save_prefs(&prefs).await.unwrap();
    }
    let google: Arc<dyn FareSource> = google;
    Engine::new(store, google, None, Config::default())
}

fn today() -> NaiveDate {
    "2029-10-14".parse().unwrap()
}

fn leg(text: &str) -> LegSpec {
    parse_leg_on(text, today()).unwrap()
}

fn query(legs: Vec<LegSpec>) -> MultiCityQuery {
    MultiCityQuery {
        legs,
        cabin: Cabin::Economy,
        passengers: Passengers {
            adults: 2,
            children: 0,
            infants_in_seat: 0,
            infants_on_lap: 0,
        },
    }
}

fn stay(min_nights: u16, max_nights: u16) -> Option<Stay> {
    Some(Stay {
        min_nights,
        max_nights,
    })
}

fn day(date: &str) -> flinder_core::DatePair {
    pair(date, None)
}

fn decode(url: &str) -> Info {
    let tfs = url
        .split("tfs=")
        .nth(1)
        .and_then(|rest| rest.split('&').next())
        .unwrap();
    Info::decode(URL_SAFE_NO_PAD.decode(tfs).unwrap().as_slice()).unwrap()
}

fn flights(itinerary: &Itinerary) -> String {
    itinerary.flight_numbers_text()
}

fn holiday_source() -> FakeSource {
    FakeSource::new()
        .with_itineraries(
            "JFK",
            "LAX",
            day("2029-12-19"),
            vec![
                flight(
                    "JFK",
                    "LAX",
                    "DL1",
                    "2029-12-19 08:00",
                    "2029-12-19 11:00",
                    250,
                ),
                flight(
                    "JFK",
                    "LAX",
                    "UA2",
                    "2029-12-19 09:00",
                    "2029-12-19 12:00",
                    180,
                ),
            ],
        )
        .with_itineraries(
            "LAX",
            "HNL",
            day("2029-12-22"),
            vec![flight(
                "LAX",
                "HNL",
                "HA3",
                "2029-12-22 09:00",
                "2029-12-22 12:00",
                200,
            )],
        )
        .with_itineraries(
            "LAX",
            "HNL",
            day("2029-12-23"),
            vec![flight(
                "LAX",
                "HNL",
                "HA4",
                "2029-12-23 09:00",
                "2029-12-23 12:00",
                120,
            )],
        )
        .with_itineraries(
            "HNL",
            "JFK",
            day("2030-01-02"),
            vec![flight(
                "HNL",
                "JFK",
                "DL5",
                "2030-01-02 07:00",
                "2030-01-02 19:00",
                400,
            )],
        )
        .with_itineraries(
            "HNL",
            "JFK",
            day("2030-01-01"),
            vec![flight(
                "HNL",
                "JFK",
                "DL6",
                "2030-01-01 07:00",
                "2030-01-01 19:00",
                450,
            )],
        )
}

fn holiday() -> MultiCityQuery {
    let mut legs = vec![leg("JFK-LAX@2029-12-19"), leg("LAX-HNL"), leg("HNL-JFK")];
    legs[1].stay = stay(3, 4);
    legs[2].stay = stay(10, 10);
    query(legs)
}

fn holiday_departing(window: &str) -> MultiCityQuery {
    let mut q = holiday();
    q.legs[0].times = LegTimes {
        depart: TimeWindow::parse(window).unwrap(),
        ..LegTimes::default()
    };
    q
}

#[tokio::test]
async fn leg_time_windows_filter_flights_and_set_google_times() {
    let engine = engine_with(Arc::new(holiday_source()), None).await;

    let outcome = engine
        .multi_city_on(&holiday_departing("08:30-"), 24, today())
        .await
        .unwrap();

    assert!(!outcome.itineraries.is_empty());
    assert!(
        outcome
            .itineraries
            .iter()
            .all(|r| flights(&r.option.legs[0]) == "UA2")
    );
    assert!(outcome.warnings.is_empty());
    let search = decode(&outcome.itineraries[0].option.search_url);
    let first = &search.data[0];
    assert_eq!(
        (first.earliest_departure, first.latest_departure),
        (Some(8), Some(23))
    );
    assert_eq!(
        (first.earliest_arrival, first.latest_arrival),
        (Some(0), Some(23))
    );
    assert!(
        search.data[1..]
            .iter()
            .all(|l| l.earliest_departure.is_none())
    );
    assert!(
        decode(&outcome.itineraries[0].option.one_ticket_url).data[0]
            .earliest_departure
            .is_none()
    );
    assert_eq!(
        outcome.google_url.as_deref(),
        Some(outcome.itineraries[0].option.search_url.as_str())
    );
}

#[tokio::test]
async fn a_leg_with_nothing_in_its_window_keeps_the_closest_and_warns() {
    let engine = engine_with(Arc::new(holiday_source()), None).await;

    let outcome = engine
        .multi_city_on(&holiday_departing("-07:00"), 24, today())
        .await
        .unwrap();

    let leg_one = outcome.legs.iter().find(|l| l.leg == 0).unwrap();
    assert!(leg_one.outside_times);
    assert_eq!(flights(&leg_one.ranked[0].itinerary), "DL1");
    assert_eq!(
        outcome.warnings,
        vec!["Leg 1: No flights match your times; showing the closest".to_string()]
    );
}

#[tokio::test]
async fn searches_each_leg_date_once_and_counts_the_requests() {
    let google = Arc::new(holiday_source());
    let engine = engine_with(google.clone(), None).await;

    let outcome = engine.multi_city_on(&holiday(), 24, today()).await.unwrap();

    let mut searched: Vec<String> = google
        .search_calls()
        .iter()
        .map(|q| format!("{}-{} {}", q.origin, q.destination, q.dates.depart))
        .collect();
    searched.sort();
    assert_eq!(
        searched,
        vec![
            "HNL-JFK 2030-01-01",
            "HNL-JFK 2030-01-02",
            "HNL-JFK 2030-01-03",
            "HNL-JFK 2030-01-04",
            "JFK-LAX 2029-12-19",
            "LAX-HNL 2029-12-22",
            "LAX-HNL 2029-12-23",
            "LAX-HNL 2029-12-24",
        ]
    );
    assert!(google.search_calls().iter().all(|q| q.dates.ret.is_none()));
    assert!(
        google
            .search_calls()
            .iter()
            .all(|q| q.passengers.adults == 2)
    );
    assert_eq!(outcome.plan.requests, 8);
    assert_eq!(outcome.plan.requests_uncapped, 8);
    assert_eq!(outcome.plan.combos.len(), 6);
    assert_eq!(outcome.plan.combos_uncapped, 6);
    assert_eq!(outcome.requests_made, 8);
}

#[tokio::test]
async fn ranks_complete_itineraries_with_one_ticket_and_per_leg_links() {
    let engine = engine_with(Arc::new(holiday_source()), None).await;

    let outcome = engine.multi_city_on(&holiday(), 24, today()).await.unwrap();

    let best = &outcome.itineraries[0];
    let legs: Vec<String> = best.option.legs.iter().map(flights).collect();
    assert_eq!(legs, vec!["UA2", "HA4", "DL5"]);
    assert_eq!(best.option.price.amount, 180 + 120 + 400);
    assert_eq!(best.cost.price, 700);
    let one_ticket = decode(&best.option.one_ticket_url);
    assert!(
        best.option
            .one_ticket_url
            .contains("/travel/flights/booking?")
    );
    assert_eq!(one_ticket.trip, 3);
    assert_eq!(one_ticket.passengers, vec![1, 1]);
    let chosen: Vec<String> = one_ticket
        .data
        .iter()
        .map(|l| {
            l.selected
                .iter()
                .map(|s| format!("{}{}", s.carrier, s.flight_number))
                .collect()
        })
        .collect();
    assert_eq!(chosen, vec!["UA2", "HA4", "DL5"]);
    let search = decode(&best.option.search_url);
    assert_eq!(search.trip, 3);
    assert!(search.data.iter().all(|l| l.selected.is_empty()));
    for itinerary in &best.option.legs {
        let link = itinerary.booking_url.as_deref().unwrap();
        assert_eq!(decode(link).trip, 2, "{link}");
    }
    assert_eq!(
        outcome.google_url.as_deref(),
        Some(best.option.search_url.as_str())
    );
    assert_eq!(outcome.itineraries.len(), 4);
}

#[tokio::test]
async fn home_legs_search_every_usable_home_airport() {
    let google = Arc::new(FakeSource::new());
    let engine = engine_with(google.clone(), None).await;
    let q = query(vec![leg("home-LAX@2029-12-19"), leg("LAX-home@2029-12-27")]);

    let outcome = engine.multi_city_on(&q, 24, today()).await.unwrap();

    let mut routes: Vec<String> = google
        .search_calls()
        .iter()
        .map(|q| format!("{}-{}", q.origin, q.destination))
        .collect();
    routes.sort();
    assert_eq!(
        routes,
        vec![
            "EWR-LAX", "JFK-LAX", "LAX-EWR", "LAX-JFK", "LAX-LGA", "LGA-LAX"
        ]
    );
    assert!(outcome.itineraries.is_empty());
    assert!(outcome.legs.iter().all(|l| l.error.is_some()));
}

fn same_day_source() -> FakeSource {
    FakeSource::new()
        .with_itineraries(
            "JFK",
            "LAX",
            day("2029-12-19"),
            vec![flight(
                "JFK",
                "LAX",
                "DL1",
                "2029-12-19 06:00",
                "2029-12-19 09:00",
                200,
            )],
        )
        .with_itineraries(
            "LAX",
            "HNL",
            day("2029-12-19"),
            vec![flight(
                "LAX",
                "HNL",
                "HA3",
                "2029-12-19 15:00",
                "2029-12-19 18:00",
                150,
            )],
        )
}

fn same_day() -> MultiCityQuery {
    query(vec![leg("JFK-LAX@2029-12-19"), leg("LAX-HNL@2029-12-19")])
}

#[tokio::test]
async fn separate_tickets_on_the_same_day_are_rejected_by_default() {
    let engine = engine_with(Arc::new(same_day_source()), None).await;

    let outcome = engine
        .multi_city_on(&same_day(), 24, today())
        .await
        .unwrap();

    assert!(outcome.itineraries.is_empty());
}

fn overnight_source() -> FakeSource {
    FakeSource::new()
        .with_itineraries(
            "JFK",
            "LAX",
            day("2029-12-19"),
            vec![flight(
                "JFK",
                "LAX",
                "DL1",
                "2029-12-19 18:00",
                "2029-12-19 21:00",
                200,
            )],
        )
        .with_itineraries(
            "LAX",
            "HNL",
            day("2029-12-20"),
            vec![flight(
                "LAX",
                "HNL",
                "HA3",
                "2029-12-20 06:00",
                "2029-12-20 09:00",
                150,
            )],
        )
}

fn next_morning() -> MultiCityQuery {
    query(vec![leg("JFK-LAX@2029-12-19"), leg("LAX-HNL@2029-12-20")])
}

#[tokio::test]
async fn the_default_twelve_hour_buffer_rejects_a_nine_hour_overnight_gap() {
    let engine = engine_with(Arc::new(overnight_source()), None).await;

    let outcome = engine
        .multi_city_on(&next_morning(), 24, today())
        .await
        .unwrap();

    assert!(outcome.itineraries.is_empty());
}

#[tokio::test]
async fn a_shorter_buffer_pref_lets_the_next_morning_leg_connect() {
    let prefs = Preferences {
        separate_ticket_buffer_hours: 8,
        ..Preferences::default()
    };
    let engine = engine_with(Arc::new(overnight_source()), Some(prefs)).await;

    let outcome = engine
        .multi_city_on(&next_morning(), 24, today())
        .await
        .unwrap();

    assert_eq!(outcome.itineraries.len(), 1);
}

#[tokio::test]
async fn a_cap_below_one_combination_is_an_error_and_searches_nothing() {
    let google = Arc::new(holiday_source());
    let engine = engine_with(google.clone(), None).await;

    let none = engine
        .multi_city_on(&holiday(), 0, today())
        .await
        .unwrap_err()
        .to_string();
    let too_few = engine
        .multi_city_on(&holiday(), 2, today())
        .await
        .unwrap_err()
        .to_string();

    assert!(none.contains("3 Google requests"), "{none}");
    assert!(too_few.contains("3 Google requests"), "{too_few}");
    assert!(google.search_calls().is_empty());
}

#[tokio::test]
async fn legs_must_meet_after_home_airports_are_filled_in() {
    let google = Arc::new(FakeSource::new());
    let engine = engine_with(google.clone(), None).await;
    let q = query(vec![leg("home-LAX@2029-12-19"), leg("home-HNL@2029-12-22")]);

    let error = engine
        .multi_city_on(&q, 24, today())
        .await
        .unwrap_err()
        .to_string();

    assert!(error.contains("LAX"), "{error}");
    assert!(google.search_calls().is_empty());
}

#[tokio::test]
async fn a_feasible_option_below_the_top_three_still_makes_the_trip() {
    let next = |number: &str, depart: &str, arrive: &str, price: i64| {
        flight("LAX", "HNL", number, depart, arrive, price)
    };
    let google = Arc::new(
        FakeSource::new()
            .with_itineraries(
                "JFK",
                "LAX",
                day("2029-12-19"),
                vec![flight(
                    "JFK",
                    "LAX",
                    "DL1",
                    "2029-12-19 20:50",
                    "2029-12-19 23:50",
                    200,
                )],
            )
            .with_itineraries(
                "LAX",
                "HNL",
                day("2029-12-20"),
                vec![
                    next("HA1", "2029-12-20 00:10", "2029-12-20 03:10", 50),
                    next("HA2", "2029-12-20 05:00", "2029-12-20 08:00", 60),
                    next("HA3", "2029-12-20 07:00", "2029-12-20 10:00", 70),
                    next("HA4", "2029-12-20 14:00", "2029-12-20 17:00", 400),
                ],
            ),
    );
    let engine = engine_with(google, None).await;
    let q = query(vec![leg("JFK-LAX@2029-12-19"), leg("LAX-HNL@2029-12-20")]);

    let outcome = engine.multi_city_on(&q, 24, today()).await.unwrap();

    let legs: Vec<String> = outcome.itineraries[0]
        .option
        .legs
        .iter()
        .map(flights)
        .collect();
    assert_eq!(legs, vec!["DL1", "HA4"]);
    assert_eq!(outcome.itineraries.len(), 1);
}

#[tokio::test]
async fn a_stay_counts_nights_from_an_overnight_arrival() {
    let google = Arc::new(
        FakeSource::new()
            .with_itineraries(
                "LAX",
                "NRT",
                day("2029-12-19"),
                vec![flight(
                    "LAX",
                    "NRT",
                    "JL1",
                    "2029-12-19 11:00",
                    "2029-12-20 15:00",
                    900,
                )],
            )
            .with_itineraries(
                "NRT",
                "LAX",
                day("2029-12-23"),
                vec![flight(
                    "NRT",
                    "LAX",
                    "JL2",
                    "2029-12-23 17:00",
                    "2029-12-23 23:00",
                    900,
                )],
            ),
    );
    let engine = engine_with(google.clone(), None).await;
    let mut legs = vec![leg("LAX-NRT@2029-12-19"), leg("NRT-LAX")];
    legs[1].stay = stay(3, 3);
    let q = query(legs);

    let outcome = engine.multi_city_on(&q, 24, today()).await.unwrap();

    assert_eq!(outcome.itineraries.len(), 1);
    assert_eq!(
        outcome.itineraries[0].option.dates[1],
        "2029-12-23".parse().unwrap()
    );
}

#[tokio::test]
async fn too_many_requests_prune_to_evenly_spaced_date_combos() {
    let google = Arc::new(FakeSource::new());
    let engine = engine_with(google.clone(), None).await;
    let mut legs = vec![
        leg("JFK-LAX@2029-12-19..2029-12-21"),
        leg("LAX-HNL"),
        leg("HNL-JFK"),
    ];
    legs[1].stay = stay(2, 4);
    legs[2].stay = stay(7, 9);
    let q = query(legs);

    let plan = engine.plan_multi_city_on(&q, 8, today()).await.unwrap();
    let outcome = engine.multi_city_on(&q, 8, today()).await.unwrap();

    assert_eq!(plan.combos_uncapped, 3 * 4 * 4);
    assert!(plan.requests_uncapped > 8, "{plan:?}");
    assert!(plan.requests <= 8, "{plan:?}");
    assert!(plan.combos.len() >= 2, "{plan:?}");
    assert_eq!(
        plan.combos.first().unwrap()[0],
        "2029-12-19".parse().unwrap()
    );
    assert_eq!(google.search_calls().len(), plan.requests);
    assert_eq!(outcome.requests_made, plan.requests);
}

#[tokio::test]
async fn ewr_on_the_way_home_is_dropped_when_jfk_works() {
    let google = Arc::new(
        FakeSource::new()
            .with_itineraries(
                "JFK",
                "LAX",
                day("2029-12-19"),
                vec![flight(
                    "JFK",
                    "LAX",
                    "DL1",
                    "2029-12-19 08:00",
                    "2029-12-19 11:00",
                    200,
                )],
            )
            .with_itineraries(
                "LAX",
                "EWR",
                day("2029-12-27"),
                vec![flight(
                    "LAX",
                    "EWR",
                    "UA9",
                    "2029-12-27 08:00",
                    "2029-12-27 16:00",
                    100,
                )],
            )
            .with_itineraries(
                "LAX",
                "JFK",
                day("2029-12-27"),
                vec![flight(
                    "LAX",
                    "JFK",
                    "DL7",
                    "2029-12-27 08:00",
                    "2029-12-27 16:00",
                    400,
                )],
            ),
    );
    let engine = engine_with(google, None).await;
    let q = query(vec![leg("JFK-LAX@2029-12-19"), leg("LAX-home@2029-12-27")]);

    let outcome = engine.multi_city_on(&q, 24, today()).await.unwrap();

    let last: Vec<String> = outcome
        .itineraries
        .iter()
        .map(|i| i.option.legs[1].destination().to_string())
        .collect();
    assert_eq!(last, vec!["JFK"]);
}

#[tokio::test]
async fn one_ticket_picks_keep_every_leg_on_one_airline() {
    let google = Arc::new(holiday_source().with_itineraries(
        "LAX",
        "HNL",
        day("2029-12-23"),
        vec![
            flight(
                "LAX",
                "HNL",
                "HA4",
                "2029-12-23 09:00",
                "2029-12-23 12:00",
                120,
            ),
            flight(
                "LAX",
                "HNL",
                "DL7",
                "2029-12-23 10:00",
                "2029-12-23 13:00",
                300,
            ),
        ],
    ));
    let engine = engine_with(google, None).await;

    let outcome = engine.multi_city_on(&holiday(), 24, today()).await.unwrap();

    let picks: Vec<Vec<String>> = outcome
        .one_ticket
        .iter()
        .map(|r| r.option.legs.iter().map(flights).collect())
        .collect();
    assert_eq!(picks, vec![vec!["DL1", "DL7", "DL5"]]);
    let best = &outcome.one_ticket[0].option;
    assert_eq!(best.carrier(), Some("DL"));
    assert_eq!(decode(&best.one_ticket_url).trip, 3);
    assert_eq!(outcome.itineraries[0].option.carrier(), None);
}
