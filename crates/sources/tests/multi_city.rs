use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{NaiveDate, NaiveDateTime};
use flinder_core::{Cabin, LegTimes, Passengers, Segment, TimeWindow};
use flinder_sources::google::tfs::{
    Info, MultiCityTicket, TicketLeg, multi_city_booking_url, multi_city_search_url,
};
use prost::Message;

fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

fn adults(n: u8) -> Passengers {
    Passengers {
        adults: n,
        children: 0,
        infants_in_seat: 0,
        infants_on_lap: 0,
    }
}

fn flight(from: &str, to: &str, depart: &str, carrier: &str, number: &str) -> Segment {
    let at = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
    Segment {
        from: from.into(),
        to: to.into(),
        depart: at(depart),
        arrive: at(depart) + chrono::Duration::hours(3),
        duration_min: 180,
        carrier: carrier.into(),
        flight_number: format!("{carrier}{number}"),
    }
}

fn leg<'a>(date: &str, from: &'a str, to: &'a str, segments: &'a [Segment]) -> TicketLeg<'a> {
    TicketLeg {
        date: day(date),
        from,
        to,
        segments,
        times: LegTimes::default(),
    }
}

fn ticket(legs: Vec<TicketLeg<'_>>, passengers: Passengers) -> MultiCityTicket<'_> {
    MultiCityTicket {
        legs,
        cabin: Cabin::Economy,
        passengers,
        max_stops: None,
        currency: "USD",
    }
}

fn decode(url: &str) -> Info {
    let tfs = url
        .split("tfs=")
        .nth(1)
        .and_then(|rest| rest.split('&').next())
        .unwrap();
    Info::decode(URL_SAFE_NO_PAD.decode(tfs).unwrap().as_slice()).unwrap()
}

#[test]
fn three_leg_search_url_matches_the_one_google_opened_as_multi_city() {
    let none: [Segment; 0] = [];
    let url = multi_city_search_url(&ticket(
        vec![
            leg("2026-12-19", "JFK", "LAX", &none),
            leg("2026-12-23", "LAX", "HNL", &none),
            leg("2027-01-02", "HNL", "JFK", &none),
        ],
        adults(2),
    ));
    assert_eq!(
        url,
        "https://www.google.com/travel/flights?tfs=GhoSCjIwMjYtMTItMTlqBRIDSkZLcgUSA0xBWBoaEgoyMDI2LTEyLTIzagUSA0xBWHIFEgNITkwaGhIKMjAyNy0wMS0wMmoFEgNITkxyBRIDSkZLQAFAAUgBmAED&tfu=EgQIABABIgA&hl=en&curr=USD"
    );
}

#[test]
fn search_url_ignores_chosen_flights() {
    let chosen = [flight("JFK", "LAX", "2026-12-19 19:00", "AA", "117")];
    let none: [Segment; 0] = [];
    let url = multi_city_search_url(&ticket(
        vec![
            leg("2026-12-19", "JFK", "LAX", &chosen),
            leg("2026-12-23", "LAX", "SFO", &none),
        ],
        adults(1),
    ));
    assert!(decode(&url).data.iter().all(|l| l.selected.is_empty()));
}

#[test]
fn two_leg_booking_url_matches_the_selected_flights_page_google_opened() {
    let first = [flight("JFK", "LAX", "2026-12-19 19:00", "AA", "117")];
    let second = [flight("LAX", "SFO", "2026-12-23 07:00", "AA", "3073")];
    let url = multi_city_booking_url(&ticket(
        vec![
            leg("2026-12-19", "JFK", "LAX", &first),
            leg("2026-12-23", "LAX", "SFO", &second),
        ],
        adults(1),
    ));
    assert_eq!(
        url,
        "https://www.google.com/travel/flights/booking?tfs=GjsSCjIwMjYtMTItMTkiHwoDSkZLEgoyMDI2LTEyLTE5GgNMQVgqAkFBMgMxMTdqBRIDSkZLcgUSA0xBWBo8EgoyMDI2LTEyLTIzIiAKA0xBWBIKMjAyNi0xMi0yMxoDU0ZPKgJBQTIEMzA3M2oFEgNMQVhyBRIDU0ZPQAFIAZgBAw&hl=en&curr=USD"
    );
}

#[test]
fn three_leg_booking_url_selects_every_leg_as_one_multi_city_ticket() {
    let first = [flight("JFK", "LAX", "2026-12-19 08:00", "DL", "1788")];
    let second = [
        flight("LAX", "SFO", "2026-12-23 07:00", "UA", "100"),
        flight("SFO", "HNL", "2026-12-23 12:00", "UA", "200"),
    ];
    let third = [flight("HNL", "JFK", "2027-01-02 14:00", "DL", "9")];
    let url = multi_city_booking_url(&ticket(
        vec![
            leg("2026-12-19", "JFK", "LAX", &first),
            leg("2026-12-23", "LAX", "HNL", &second),
            leg("2027-01-02", "HNL", "JFK", &third),
        ],
        adults(2),
    ));
    assert!(url.starts_with("https://www.google.com/travel/flights/booking?tfs="));
    let info = decode(&url);
    assert_eq!(info.trip, 3);
    assert_eq!(info.passengers, vec![1, 1]);
    let legs: Vec<(String, Vec<String>)> = info
        .data
        .iter()
        .map(|l| {
            (
                l.date.clone(),
                l.selected
                    .iter()
                    .map(|s| format!("{}{} {}", s.carrier, s.flight_number, s.date))
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        legs,
        vec![
            (
                "2026-12-19".to_string(),
                vec!["DL1788 2026-12-19".to_string()]
            ),
            (
                "2026-12-23".to_string(),
                vec![
                    "UA100 2026-12-23".to_string(),
                    "UA200 2026-12-23".to_string()
                ]
            ),
            ("2027-01-02".to_string(), vec!["DL9 2027-01-02".to_string()]),
        ]
    );
}

fn window(text: &str) -> TimeWindow {
    TimeWindow::parse(text).unwrap()
}

fn timed<'a>(date: &str, from: &'a str, to: &'a str, depart: &str, arrive: &str) -> TicketLeg<'a> {
    TicketLeg {
        times: LegTimes {
            depart: window(depart),
            arrive: window(arrive),
        },
        ..leg(date, from, to, &[])
    }
}

#[test]
fn leg_windows_become_the_times_filter_google_showed_for_each_leg() {
    let url = multi_city_search_url(&ticket(
        vec![
            timed("2027-01-15", "JFK", "LAX", "06:00-20:00", "09:00-22:00"),
            timed("2027-01-20", "LAX", "SFO", "12:00-", ""),
            timed("2027-01-25", "SFO", "JFK", "", "-18:30"),
        ],
        adults(1),
    ));
    assert_eq!(
        url,
        "https://www.google.com/travel/flights?tfs=GiISCjIwMjctMDEtMTVABkgTUAlYFWoFEgNKRktyBRIDTEFYGiISCjIwMjctMDEtMjBADEgXUABYF2oFEgNMQVhyBRIDU0ZPGiISCjIwMjctMDEtMjVAAEgXUABYEmoFEgNTRk9yBRIDSkZLQAFIAZgBAw&tfu=EgQIABABIgA&hl=en&curr=USD"
    );
}

#[test]
fn booking_url_selects_flights_without_times() {
    let first = [flight("JFK", "LAX", "2026-12-19 19:00", "AA", "117")];
    let second = [flight("LAX", "SFO", "2026-12-23 07:00", "AA", "3073")];
    let url = multi_city_booking_url(&ticket(
        vec![
            TicketLeg {
                segments: &first,
                ..timed("2026-12-19", "JFK", "LAX", "12:00-", "")
            },
            leg("2026-12-23", "LAX", "SFO", &second),
        ],
        adults(1),
    ));
    assert!(
        decode(&url)
            .data
            .iter()
            .all(|l| l.earliest_departure.is_none())
    );
}
