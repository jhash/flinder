use chrono::NaiveDate;
use flinder_core::airport::KNOWN_CITIES;
use flinder_core::{Cabin, DatePair, LegTimes, Passengers, SearchQuery, TimeWindow, TripTimes};
use flinder_sources::google::tfs::{
    MultiCityTicket, TicketLeg, multi_city_search_url, search_url_within,
};
use serde_json::{Value, json};

const GOLDEN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../skills/google-flights-link/tests/golden.json"
);

fn cases() -> Vec<(&'static str, Value)> {
    vec![
        (
            "one_way",
            json!({"from": "JFK", "to": "LAX", "depart": "2027-01-08"}),
        ),
        (
            "round_trip_time_windows",
            json!({
                "from": "JFK", "to": "LAX", "depart": "2027-01-08", "return": "2027-01-13",
                "depart_window": "08:00-12:00", "arrive_window": "-21:30",
                "return_depart_window": "17:00-", "return_arrive_window": "06:15-23:59"
            }),
        ),
        (
            "round_trip_return_window_only",
            json!({
                "from": "SFO", "to": "LIS", "depart": "2027-03-14", "return": "2027-03-24",
                "return_depart_window": "10:00-14:00"
            }),
        ),
        (
            "one_way_arrive_window_only",
            json!({"from": "BOS", "to": "ORD", "depart": "2027-02-01", "arrive_window": "-00:30"}),
        ),
        (
            "nyc_city_wide_round_trip",
            json!({"from": "NYC", "to": "LAX", "depart": "2027-01-08", "return": "2027-01-13"}),
        ),
        (
            "family_premium_economy",
            json!({
                "from": "SEA", "to": "HNL", "depart": "2027-06-20", "return": "2027-06-30",
                "adults": 2, "children": 2, "infants_in_seat": 1, "infants_on_lap": 1,
                "cabin": "premium_economy"
            }),
        ),
        (
            "business_nonstop_eur",
            json!({
                "from": "CDG", "to": "JFK", "depart": "2027-04-02",
                "cabin": "business", "max_stops": 0, "currency": "EUR"
            }),
        ),
        (
            "multi_city_windows_one_stop",
            json!({
                "legs": [
                    {"from": "JFK", "to": "LAX", "date": "2027-01-08", "depart_window": "08:00-12:00"},
                    {"from": "LAX", "to": "HNL", "date": "2027-01-12", "arrive_window": "-20:00"},
                    {"from": "HNL", "to": "JFK", "date": "2027-01-18"}
                ],
                "max_stops": 1
            }),
        ),
        (
            "multi_city_city_entities_first",
            json!({
                "legs": [
                    {"from": "NYC", "to": "/m/04jpl", "date": "2027-05-01"},
                    {"from": "CDG", "to": "NYC", "date": "2027-05-10", "depart_window": "09:00-"}
                ],
                "cabin": "first", "adults": 2
            }),
        ),
        (
            "round_trip_two_stops_gbp",
            json!({
                "from": "LHR", "to": "SYD", "depart": "2027-11-01", "return": "2027-11-21",
                "max_stops": 2, "currency": "GBP", "adults": 1, "children": 1
            }),
        ),
    ]
}

fn text<'a>(spec: &'a Value, name: &str) -> Option<&'a str> {
    spec.get(name).and_then(Value::as_str)
}

fn count(spec: &Value, name: &str, default: u8) -> u8 {
    spec.get(name)
        .and_then(Value::as_u64)
        .map_or(default, |n| u8::try_from(n).unwrap())
}

fn place(code: &str) -> String {
    KNOWN_CITIES
        .iter()
        .find(|city| city.code == code)
        .map_or(code, |city| city.entity)
        .to_string()
}

fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

fn window(spec: &Value, name: &str) -> TimeWindow {
    TimeWindow::parse(text(spec, name).unwrap_or_default()).unwrap()
}

fn leg_times(spec: &Value, depart: &str, arrive: &str) -> LegTimes {
    LegTimes {
        depart: window(spec, depart),
        arrive: window(spec, arrive),
    }
}

fn cabin(spec: &Value) -> Cabin {
    match text(spec, "cabin").unwrap_or("economy") {
        "economy" => Cabin::Economy,
        "premium_economy" => Cabin::PremiumEconomy,
        "business" => Cabin::Business,
        "first" => Cabin::First,
        other => panic!("unknown cabin {other}"),
    }
}

fn passengers(spec: &Value) -> Passengers {
    Passengers {
        adults: count(spec, "adults", 1),
        children: count(spec, "children", 0),
        infants_in_seat: count(spec, "infants_in_seat", 0),
        infants_on_lap: count(spec, "infants_on_lap", 0),
    }
}

fn max_stops(spec: &Value) -> Option<u8> {
    spec.get("max_stops")
        .and_then(Value::as_u64)
        .map(|n| u8::try_from(n).unwrap())
}

fn currency(spec: &Value) -> &str {
    text(spec, "currency").unwrap_or("USD")
}

fn flinder_url(spec: &Value) -> String {
    match spec.get("legs").and_then(Value::as_array) {
        Some(legs) => multi_city_url(spec, legs),
        None => trip_url(spec),
    }
}

fn trip_url(spec: &Value) -> String {
    let q = SearchQuery {
        origin: place(text(spec, "from").unwrap()),
        destination: place(text(spec, "to").unwrap()),
        dates: DatePair {
            depart: day(text(spec, "depart").unwrap()),
            ret: text(spec, "return").map(day),
        },
        cabin: cabin(spec),
        passengers: passengers(spec),
        max_stops: max_stops(spec),
        currency: currency(spec).into(),
    };
    let times = TripTimes {
        outbound: leg_times(spec, "depart_window", "arrive_window"),
        ret: leg_times(spec, "return_depart_window", "return_arrive_window"),
    };
    search_url_within(&q, &times)
}

fn multi_city_url(spec: &Value, legs: &[Value]) -> String {
    let places: Vec<(String, String)> = legs
        .iter()
        .map(|leg| {
            (
                place(text(leg, "from").unwrap()),
                place(text(leg, "to").unwrap()),
            )
        })
        .collect();
    let ticket = MultiCityTicket {
        legs: legs
            .iter()
            .zip(&places)
            .map(|(leg, (from, to))| TicketLeg {
                date: day(text(leg, "date").unwrap()),
                from,
                to,
                segments: &[],
                times: leg_times(leg, "depart_window", "arrive_window"),
            })
            .collect(),
        cabin: cabin(spec),
        passengers: passengers(spec),
        max_stops: max_stops(spec),
        currency: currency(spec),
    };
    multi_city_search_url(&ticket)
}

fn golden_json() -> String {
    let cases: Vec<Value> = cases()
        .into_iter()
        .map(|(name, input)| json!({"name": name, "input": input, "url": flinder_url(&input)}))
        .collect();
    serde_json::to_string_pretty(&cases).unwrap() + "\n"
}

#[test]
fn link_skill_golden_file_matches_flinder_encoder() {
    let expected = golden_json();
    if std::env::var_os("FLINDER_UPDATE_GOLDEN").is_some() {
        std::fs::write(GOLDEN, &expected).unwrap();
    }
    let committed = std::fs::read_to_string(GOLDEN).unwrap_or_default();
    assert!(
        committed == expected,
        "{GOLDEN} is stale; regenerate with FLINDER_UPDATE_GOLDEN=1 cargo test -p flinder-sources --test link_skill_golden"
    );
}
