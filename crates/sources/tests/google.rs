use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{Days, Local, NaiveDate, NaiveDateTime};
use flinder_core::{
    Cabin, DatePair, FareSource, LegTimes, Passengers, SearchQuery, Segment, TimeWindow, TripTimes,
};
use flinder_sources::google::parse::parse_ds1;
use flinder_sources::google::tfs::{
    Info, booking_url, encode_booking, encode_tfs, encode_tfs_within, priced_query,
    return_options_url, search_url, search_url_within,
};
use flinder_sources::{GoogleFlights, HttpClient};
use prost::Message;

fn one_way(from: &str, to: &str, date: &str) -> SearchQuery {
    SearchQuery {
        origin: from.into(),
        destination: to.into(),
        dates: DatePair {
            depart: date.parse::<NaiveDate>().unwrap(),
            ret: None,
        },
        cabin: Cabin::Economy,
        passengers: Passengers {
            adults: 1,
            children: 0,
            infants_in_seat: 0,
            infants_on_lap: 0,
        },
        max_stops: None,
        currency: "USD".into(),
    }
}

#[test]
fn encodes_known_tfs() {
    let q = one_way("JFK", "LAX", "2026-12-10");
    assert_eq!(
        encode_tfs(&q),
        "GhoSCjIwMjYtMTItMTBqBRIDSkZLcgUSA0xBWEABSAGYAQI"
    );
}

#[test]
fn encodes_round_trip_tfs() {
    let mut q = one_way("JFK", "LAX", "2026-12-10");
    q.dates.ret = Some("2026-12-17".parse().unwrap());
    assert_eq!(
        encode_tfs(&q),
        "GhoSCjIwMjYtMTItMTBqBRIDSkZLcgUSA0xBWBoaEgoyMDI2LTEyLTE3agUSA0xBWHIFEgNKRktAAUgBmAEB"
    );
}

const GOOGLE_TIMES_TFS: &str =
    "CBwQAhomEgoyMDI3LTAxLTE1QAZIE1AJWBVqBwgBEgNKRktyBwgBEgNMQVhAAUgBcAGCAQsI____________AZgBAg";

fn leg_times(depart: &str, arrive: &str) -> LegTimes {
    LegTimes {
        depart: TimeWindow::parse(depart).unwrap(),
        arrive: TimeWindow::parse(arrive).unwrap(),
    }
}

fn hours(info: &Info, leg: usize) -> [Option<i32>; 4] {
    let data = &info.data[leg];
    [
        data.earliest_departure,
        data.latest_departure,
        data.earliest_arrival,
        data.latest_arrival,
    ]
}

fn decode_tfs(tfs: &str) -> Info {
    Info::decode(URL_SAFE_NO_PAD.decode(tfs).unwrap().as_slice()).unwrap()
}

#[test]
fn time_windows_encode_like_googles_own_times_slider() {
    let google = decode_tfs(GOOGLE_TIMES_TFS);
    let q = one_way("JFK", "LAX", "2027-01-15");
    let times = TripTimes {
        outbound: leg_times("06:00-20:00", "09:00-22:00"),
        ..TripTimes::default()
    };
    let ours = decode_tfs(&encode_tfs_within(&q, &times));
    assert_eq!(hours(&google, 0), [Some(6), Some(19), Some(9), Some(21)]);
    assert_eq!(hours(&ours, 0), hours(&google, 0));
    assert_eq!(
        encode_tfs_within(&q, &times),
        "GiISCjIwMjctMDEtMTVABkgTUAlYFWoFEgNKRktyBRIDTEFYQAFIAZgBAg"
    );
}

#[test]
fn time_windows_round_out_to_whole_hours() {
    let q = one_way("JFK", "LAX", "2027-01-15");
    let times = TripTimes {
        outbound: leg_times("07:30-18:30", "-00:30"),
        ..TripTimes::default()
    };
    let info = decode_tfs(&encode_tfs_within(&q, &times));
    assert_eq!(hours(&info, 0), [Some(7), Some(18), Some(0), Some(0)]);
}

#[test]
fn round_trip_windows_go_on_their_own_leg() {
    let mut q = one_way("JFK", "LAX", "2027-01-15");
    q.dates.ret = Some("2027-01-20".parse().unwrap());
    let times = TripTimes {
        outbound: LegTimes::default(),
        ret: leg_times("12:00-", ""),
    };
    let info = decode_tfs(&encode_tfs_within(&q, &times));
    assert_eq!(hours(&info, 0), [None; 4]);
    assert_eq!(hours(&info, 1), [Some(12), Some(23), Some(0), Some(23)]);
    assert!(search_url_within(&q, &times).contains("tfs="));
}

#[test]
fn no_windows_leave_the_link_unchanged() {
    let q = one_way("JFK", "LAX", "2026-12-10");
    assert_eq!(encode_tfs_within(&q, &TripTimes::default()), encode_tfs(&q));
}

#[test]
fn encodes_a_city_entity_origin_as_a_city() {
    let q = one_way("/m/02_286", "LAX", "2026-12-20");
    assert_eq!(
        encode_tfs(&q),
        "GiISCjIwMjYtMTItMjBqDQgCEgkvbS8wMl8yODZyBRIDTEFYQAFIAZgBAg"
    );
}

#[test]
fn city_round_trip_results_cover_every_new_york_airport() {
    let r = parse_ds1(include_str!("fixtures/google_city_roundtrip_ds1.js"), "USD").unwrap();
    let mut origins: Vec<&str> = r.itineraries.iter().map(|it| it.origin()).collect();
    origins.sort();
    origins.dedup();
    assert_eq!(origins, vec!["EWR", "JFK", "LGA"]);
    assert!(r.itineraries.iter().all(|it| it.destination() == "LAX"));
}

fn flight(from: &str, to: &str, depart: &str, carrier: &str, number: &str) -> Segment {
    let at = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
    Segment {
        from: from.into(),
        to: to.into(),
        depart: at(depart),
        arrive: at(depart) + chrono::Duration::hours(6),
        duration_min: 360,
        carrier: carrier.into(),
        flight_number: format!("{carrier}{number}"),
    }
}

fn spike_round_trip() -> SearchQuery {
    let mut q = one_way("JFK", "LAX", "2026-12-13");
    q.dates.ret = Some("2026-12-20".parse().unwrap());
    q
}

#[test]
fn encodes_verified_one_way_booking() {
    let q = one_way("JFK", "LAX", "2026-12-13");
    let outbound = [flight("JFK", "LAX", "2026-12-13 08:00", "DL", "1788")];
    assert_eq!(
        encode_booking(&q, &outbound, None),
        "GjwSCjIwMjYtMTItMTMiIAoDSkZLEgoyMDI2LTEyLTEzGgNMQVgqAkRMMgQxNzg4agUSA0pGS3IFEgNMQVhAAUgBmAEC"
    );
}

#[test]
fn encodes_verified_round_trip_booking() {
    let outbound = [flight("JFK", "LAX", "2026-12-13 08:00", "DL", "1788")];
    let ret = [flight("LAX", "JFK", "2026-12-20 07:20", "DL", "979")];
    assert_eq!(
        encode_booking(&spike_round_trip(), &outbound, Some(&ret)),
        "GjwSCjIwMjYtMTItMTMiIAoDSkZLEgoyMDI2LTEyLTEzGgNMQVgqAkRMMgQxNzg4agUSA0pGS3IFEgNMQVgaOxIKMjAyNi0xMi0yMCIfCgNMQVgSCjIwMjYtMTItMjAaA0pGSyoCREwyAzk3OWoFEgNMQVhyBRIDSkZLQAFIAZgBAQ"
    );
}

#[test]
fn booking_url_points_at_the_booking_page() {
    let q = one_way("JFK", "LAX", "2026-12-13");
    let outbound = [flight("JFK", "LAX", "2026-12-13 08:00", "DL", "1788")];
    assert_eq!(
        booking_url(&q, &outbound, None),
        "https://www.google.com/travel/flights/booking?tfs=GjwSCjIwMjYtMTItMTMiIAoDSkZLEgoyMDI2LTEyLTEzGgNMQVgqAkRMMgQxNzg4agUSA0pGS3IFEgNMQVhAAUgBmAEC&hl=en&curr=USD"
    );
}

#[test]
fn return_options_request_selects_only_the_outbound() {
    let outbound = [flight("JFK", "LAX", "2026-12-13 08:00", "DL", "1788")];
    assert_eq!(
        return_options_url(&spike_round_trip(), &outbound),
        "https://www.google.com/travel/flights?tfs=GjwSCjIwMjYtMTItMTMiIAoDSkZLEgoyMDI2LTEyLTEzGgNMQVgqAkRMMgQxNzg4agUSA0pGS3IFEgNMQVgaGhIKMjAyNi0xMi0yMGoFEgNMQVhyBRIDSkZLQAFIAZgBAQ&tfu=EgQIABABIgA&hl=en&curr=USD"
    );
}

fn decoded_passengers(url: &str) -> Vec<i32> {
    let tfs = url
        .split("tfs=")
        .nth(1)
        .and_then(|rest| rest.split('&').next())
        .unwrap();
    let bytes = URL_SAFE_NO_PAD.decode(tfs).unwrap();
    Info::decode(bytes.as_slice()).unwrap().passengers
}

#[test]
fn every_link_kind_carries_two_adults_and_a_child() {
    let mut q = spike_round_trip();
    q.passengers = Passengers {
        children: 1,
        ..Passengers::adults(2)
    };
    let outbound = [flight("JFK", "LAX", "2026-12-13 08:00", "DL", "1788")];
    let ret = [flight("LAX", "JFK", "2026-12-20 07:20", "DL", "979")];
    let party = vec![1, 1, 2];
    assert_eq!(decoded_passengers(&search_url(&q)), party);
    assert_eq!(
        decoded_passengers(&booking_url(&q, &outbound, Some(&ret))),
        party
    );
    assert_eq!(
        decoded_passengers(&return_options_url(&q, &outbound)),
        party
    );
    q.dates.ret = None;
    assert_eq!(decoded_passengers(&booking_url(&q, &outbound, None)), party);
}

#[test]
fn infants_use_google_codes_three_on_lap_and_four_in_seat() {
    let mut q = one_way("JFK", "LAX", "2026-12-13");
    q.passengers = Passengers {
        infants_in_seat: 1,
        infants_on_lap: 1,
        ..Passengers::adults(1)
    };
    assert_eq!(decoded_passengers(&search_url(&q)), vec![1, 4, 3]);
    assert_eq!(decoded_passengers(&search_url(&priced_query(&q))), vec![1]);
}

fn picker_tfs(name: &str) -> String {
    let text = include_str!("fixtures/google_picker_tfs.txt");
    text.lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(' '))
        .unwrap()
        .to_string()
}

#[test]
fn infant_codes_match_tfs_written_by_googles_own_passenger_picker() {
    let picked = |name: &str| {
        let bytes = URL_SAFE_NO_PAD.decode(picker_tfs(name)).unwrap();
        Info::decode(bytes.as_slice()).unwrap().passengers
    };
    let mut q = one_way("JFK", "LAX", "2026-12-20");
    q.passengers = Passengers {
        infants_on_lap: 1,
        ..Passengers::adults(1)
    };
    assert_eq!(picked("one_adult_lap_infant"), vec![1, 3]);
    assert_eq!(
        decoded_passengers(&search_url(&q)),
        picked("one_adult_lap_infant")
    );
    q.passengers = Passengers {
        infants_in_seat: 1,
        ..Passengers::adults(1)
    };
    assert_eq!(picked("one_adult_infant_in_seat"), vec![1, 4]);
    assert_eq!(
        decoded_passengers(&search_url(&q)),
        picked("one_adult_infant_in_seat")
    );
}

#[test]
fn connecting_segments_keep_their_own_departure_dates() {
    let q = one_way("JFK", "HNL", "2026-12-13");
    let outbound = [
        flight("JFK", "LAX", "2026-12-13 20:00", "DL", "1788"),
        flight("LAX", "HNL", "2026-12-14 07:00", "DL", "455"),
    ];
    let tfs = encode_booking(&q, &outbound, None);
    let bytes = URL_SAFE_NO_PAD.decode(tfs).unwrap();
    let info = Info::decode(bytes.as_slice()).unwrap();
    let selected: Vec<(&str, &str, &str)> = info.data[0]
        .selected
        .iter()
        .map(|s| {
            (
                s.date.as_str(),
                s.carrier.as_str(),
                s.flight_number.as_str(),
            )
        })
        .collect();
    assert_eq!(
        selected,
        vec![("2026-12-13", "DL", "1788"), ("2026-12-14", "DL", "455")]
    );
}

#[test]
fn fixture_total_duration_matches_legs_and_layovers() {
    let r = parse_ds1(include_str!("fixtures/google_oneway_ds1.js"), "USD").unwrap();
    let nonstop = r
        .itineraries
        .iter()
        .find(|i| i.segments.len() == 1)
        .unwrap();
    assert_eq!(nonstop.total_duration_min, nonstop.segments[0].duration_min);
    let connection = &r.itineraries[0];
    let (a, b) = (&connection.segments[0], &connection.segments[1]);
    let layover = (b.depart - a.arrive).num_minutes() as u32;
    assert!(layover > 0);
    assert_eq!(
        connection.total_duration_min,
        a.duration_min + layover + b.duration_min
    );
}

#[test]
fn parses_one_way_fixture() {
    let js = include_str!("fixtures/google_oneway_ds1.js");
    let r = parse_ds1(js, "USD").unwrap();
    assert!(r.itineraries.len() > 100);
    let first = &r.itineraries[0];
    assert_eq!(first.price.amount, 184);
    assert_eq!(first.segments.len(), 2);
    assert_eq!(first.segments[0].from, "JFK");
    assert_eq!(first.segments[0].to, "BOS");
    assert_eq!(first.segments[0].carrier, "B6");
    assert_eq!(first.segments[0].depart.to_string(), "2026-12-10 12:35:00");
    assert_eq!(first.segments[1].depart.to_string(), "2026-12-10 15:00:00");
    let delta = r
        .itineraries
        .iter()
        .find(|i| i.segments.len() == 1 && i.segments[0].carrier == "DL")
        .unwrap();
    assert_eq!(delta.segments[0].duration_min, 365);
    let ins = r.insight.unwrap();
    assert_eq!(
        (ins.lowest, ins.typical_low, ins.typical_high),
        (Some(184), Some(70), Some(320))
    );
    assert_eq!(ins.history.len(), 61);
}

#[test]
fn parses_round_trip_fixture() {
    let r = parse_ds1(include_str!("fixtures/google_roundtrip_ds1.js"), "USD").unwrap();
    assert_eq!(r.itineraries[0].price.amount, 429);
    assert_eq!(r.itineraries[0].segments[0].carrier, "DL");
}

#[test]
fn rejects_garbage() {
    assert!(parse_ds1("nope", "USD").is_err());
}

#[tokio::test]
#[ignore]
async fn live_google_search() {
    let date = Local::now().date_naive() + Days::new(60);
    let q = one_way("JFK", "LAX", &date.to_string());
    let source = GoogleFlights::new(HttpClient::new().unwrap());
    let result = source.search(&q).await.unwrap();
    assert!(!result.itineraries.is_empty());
}
