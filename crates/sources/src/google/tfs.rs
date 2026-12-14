use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{NaiveDate, NaiveTime, Timelike};
use flinder_core::{Cabin, LegTimes, Passengers, SearchQuery, Segment, TripTimes};
use prost::Message;

#[derive(Clone, PartialEq, Message)]
pub struct Airport {
    #[prost(int32, optional, tag = "1")]
    pub kind: Option<i32>,
    #[prost(string, tag = "2")]
    pub airport: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct SelectedSegment {
    #[prost(string, tag = "1")]
    pub from: String,
    #[prost(string, tag = "2")]
    pub date: String,
    #[prost(string, tag = "3")]
    pub to: String,
    #[prost(string, tag = "5")]
    pub carrier: String,
    #[prost(string, tag = "6")]
    pub flight_number: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct FlightData {
    #[prost(string, tag = "2")]
    pub date: String,
    #[prost(message, repeated, tag = "4")]
    pub selected: Vec<SelectedSegment>,
    #[prost(int32, optional, tag = "5")]
    pub max_stops: Option<i32>,
    #[prost(int32, optional, tag = "8")]
    pub earliest_departure: Option<i32>,
    #[prost(int32, optional, tag = "9")]
    pub latest_departure: Option<i32>,
    #[prost(int32, optional, tag = "10")]
    pub earliest_arrival: Option<i32>,
    #[prost(int32, optional, tag = "11")]
    pub latest_arrival: Option<i32>,
    #[prost(message, optional, tag = "13")]
    pub from_airport: Option<Airport>,
    #[prost(message, optional, tag = "14")]
    pub to_airport: Option<Airport>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Info {
    #[prost(message, repeated, tag = "3")]
    pub data: Vec<FlightData>,
    #[prost(int32, repeated, packed = "false", tag = "8")]
    pub passengers: Vec<i32>,
    #[prost(int32, tag = "9")]
    pub seat: i32,
    #[prost(int32, tag = "19")]
    pub trip: i32,
}

const ADULT: i32 = 1;
const CHILD: i32 = 2;
const INFANT_IN_SEAT: i32 = 4;
const INFANT_ON_LAP: i32 = 3;
const ROUND_TRIP: i32 = 1;
const ONE_WAY: i32 = 2;
const MULTI_CITY: i32 = 3;
const CITY: i32 = 2;
const ENTITY_PREFIX: char = '/';
const FIRST_HOUR: i32 = 0;
const LAST_HOUR: i32 = 23;

fn seat_code(cabin: Cabin) -> i32 {
    match cabin {
        Cabin::Economy => 1,
        Cabin::PremiumEconomy => 2,
        Cabin::Business => 3,
        Cabin::First => 4,
    }
}

fn leg(date: String, from: &str, to: &str, max_stops: Option<i32>) -> FlightData {
    FlightData {
        date,
        selected: Vec::new(),
        max_stops,
        from_airport: Some(place(from)),
        to_airport: Some(place(to)),
        ..FlightData::default()
    }
}

fn within(data: FlightData, times: &LegTimes) -> FlightData {
    if times.is_empty() {
        return data;
    }
    FlightData {
        earliest_departure: Some(earliest_hour(times.depart.after)),
        latest_departure: Some(latest_hour(times.depart.before)),
        earliest_arrival: Some(earliest_hour(times.arrive.after)),
        latest_arrival: Some(latest_hour(times.arrive.before)),
        ..data
    }
}

fn earliest_hour(after: Option<NaiveTime>) -> i32 {
    after.map_or(FIRST_HOUR, whole_hour)
}

fn latest_hour(before: Option<NaiveTime>) -> i32 {
    // Google stores the last hour a flight may start in: "before 20:00" is hour 19.
    before.map_or(LAST_HOUR, |at| {
        let next_hour = whole_hour(at) + i32::from(at.minute() > 0);
        (next_hour - 1).max(FIRST_HOUR)
    })
}

fn whole_hour(at: NaiveTime) -> i32 {
    i32::try_from(at.hour()).unwrap_or(LAST_HOUR)
}

fn place(code: &str) -> Airport {
    Airport {
        kind: code.starts_with(ENTITY_PREFIX).then_some(CITY),
        airport: code.to_string(),
    }
}

fn selected(segments: &[Segment]) -> Vec<SelectedSegment> {
    segments
        .iter()
        .map(|s| SelectedSegment {
            from: s.from.clone(),
            date: s.depart.date().to_string(),
            to: s.to.clone(),
            carrier: s.carrier.clone(),
            flight_number: s
                .flight_number
                .strip_prefix(s.carrier.as_str())
                .unwrap_or(&s.flight_number)
                .to_string(),
        })
        .collect()
}

fn passenger_codes(q: &SearchQuery) -> Vec<i32> {
    traveller_codes(&q.passengers)
}

fn traveller_codes(p: &Passengers) -> Vec<i32> {
    [
        (ADULT, p.adults),
        (CHILD, p.children),
        (INFANT_IN_SEAT, p.infants_in_seat),
        (INFANT_ON_LAP, p.infants_on_lap),
    ]
    .into_iter()
    .flat_map(|(code, n)| std::iter::repeat_n(code, usize::from(n)))
    .collect()
}

fn info(q: &SearchQuery, max_stops: Option<i32>, times: &TripTimes) -> Info {
    let outbound = leg(
        q.dates.depart.to_string(),
        &q.origin,
        &q.destination,
        max_stops,
    );
    let mut data = vec![within(outbound, &times.outbound)];
    if let Some(ret) = q.dates.ret {
        let back = leg(ret.to_string(), &q.destination, &q.origin, max_stops);
        data.push(within(back, &times.ret));
    }
    Info {
        data,
        passengers: passenger_codes(q),
        seat: seat_code(q.cabin),
        trip: if q.dates.ret.is_some() {
            ROUND_TRIP
        } else {
            ONE_WAY
        },
    }
}

fn encode(info: &Info) -> String {
    URL_SAFE_NO_PAD.encode(info.encode_to_vec())
}

pub fn encode_tfs(q: &SearchQuery) -> String {
    encode_tfs_within(q, &TripTimes::default())
}

pub fn encode_tfs_within(q: &SearchQuery, times: &TripTimes) -> String {
    encode(&info(q, q.max_stops.map(i32::from), times))
}

pub fn encode_booking(q: &SearchQuery, outbound: &[Segment], ret: Option<&[Segment]>) -> String {
    let mut info = info(q, None, &TripTimes::default());
    let chosen = [Some(outbound), ret];
    for (leg, segments) in info.data.iter_mut().zip(chosen) {
        leg.selected = segments.map(selected).unwrap_or_default();
    }
    encode(&info)
}

fn results_url(tfs: &str, currency: &str) -> String {
    format!("https://www.google.com/travel/flights?tfs={tfs}&tfu=EgQIABABIgA&hl=en&curr={currency}")
}

pub fn priced_query(q: &SearchQuery) -> SearchQuery {
    SearchQuery {
        passengers: q.passengers.priced(),
        ..q.clone()
    }
}

pub fn search_url(q: &SearchQuery) -> String {
    results_url(&encode_tfs(q), &q.currency)
}

pub fn search_url_within(q: &SearchQuery, times: &TripTimes) -> String {
    results_url(&encode_tfs_within(q, times), &q.currency)
}

pub fn return_options_url(q: &SearchQuery, outbound: &[Segment]) -> String {
    let mut info = info(q, q.max_stops.map(i32::from), &TripTimes::default());
    if let Some(first) = info.data.first_mut() {
        first.selected = selected(outbound);
    }
    results_url(&encode(&info), &q.currency)
}

pub fn booking_url(q: &SearchQuery, outbound: &[Segment], ret: Option<&[Segment]>) -> String {
    format!(
        "https://www.google.com/travel/flights/booking?tfs={}&hl=en&curr={}",
        encode_booking(q, outbound, ret),
        q.currency
    )
}

pub struct TicketLeg<'a> {
    pub date: NaiveDate,
    pub from: &'a str,
    pub to: &'a str,
    pub segments: &'a [Segment],
    pub times: LegTimes,
}

pub struct MultiCityTicket<'a> {
    pub legs: Vec<TicketLeg<'a>>,
    pub cabin: Cabin,
    pub passengers: Passengers,
    pub max_stops: Option<u8>,
    pub currency: &'a str,
}

fn multi_city_info(ticket: &MultiCityTicket<'_>, choose_flights: bool) -> Info {
    let max_stops = if choose_flights {
        None
    } else {
        ticket.max_stops.map(i32::from)
    };
    let data = ticket
        .legs
        .iter()
        .map(|l| {
            let data = leg(l.date.to_string(), l.from, l.to, max_stops);
            if choose_flights {
                FlightData {
                    selected: selected(l.segments),
                    ..data
                }
            } else {
                within(data, &l.times)
            }
        })
        .collect();
    Info {
        data,
        passengers: traveller_codes(&ticket.passengers),
        seat: seat_code(ticket.cabin),
        trip: MULTI_CITY,
    }
}

pub fn multi_city_search_url(ticket: &MultiCityTicket<'_>) -> String {
    results_url(&encode(&multi_city_info(ticket, false)), ticket.currency)
}

pub fn multi_city_booking_url(ticket: &MultiCityTicket<'_>) -> String {
    format!(
        "https://www.google.com/travel/flights/booking?tfs={}&hl=en&curr={}",
        encode(&multi_city_info(ticket, true)),
        ticket.currency
    )
}
