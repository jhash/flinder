use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;
use chrono::{NaiveDate, NaiveDateTime};
use flinder_core::{
    CalendarQuery, DatePair, DatePrice, FareSource, Itinerary, Money, PriceInsight, SearchQuery,
    SearchResult, Segment, SourceError,
};

type Key = (String, String, DatePair);
type ReturnKey = (String, String, DatePair, String);

enum Canned {
    Found(SearchResult),
    Failure(String),
}

#[derive(Default)]
pub struct FakeSource {
    searches: Mutex<HashMap<Key, Canned>>,
    returns: Mutex<HashMap<ReturnKey, Canned>>,
    return_log: Mutex<Vec<(SearchQuery, Vec<Segment>)>>,
    calendar_rows: Mutex<Vec<DatePrice>>,
    targeted_rows: Mutex<Vec<DatePrice>>,
    calendar_failure: Mutex<Option<String>>,
    search_log: Mutex<Vec<SearchQuery>>,
    calendar_log: Mutex<Vec<CalendarQuery>>,
    cities: Mutex<HashMap<String, Vec<String>>>,
    matrix_rows: Mutex<Vec<DatePrice>>,
    matrix_log: Mutex<Vec<CalendarQuery>>,
    ignores_stop_filter: bool,
}

impl FakeSource {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn ignoring_stop_filter(self) -> Self {
        Self {
            ignores_stop_filter: true,
            ..self
        }
    }

    fn stop_filter(&self, q: &SearchQuery) -> Option<u8> {
        q.max_stops.filter(|_| !self.ignores_stop_filter)
    }

    pub fn with_itineraries(
        self,
        origin: &str,
        destination: &str,
        dates: DatePair,
        itineraries: Vec<Itinerary>,
    ) -> Self {
        self.with_result(
            origin,
            destination,
            dates,
            SearchResult {
                itineraries,
                insight: None,
                google_url: Some(format!("https://fake.test/{origin}-{destination}")),
            },
        )
    }

    pub fn with_result(
        self,
        origin: &str,
        destination: &str,
        dates: DatePair,
        result: SearchResult,
    ) -> Self {
        self.searches.lock().unwrap().insert(
            (origin.into(), destination.into(), dates),
            Canned::Found(result),
        );
        self
    }

    pub fn with_failure(
        self,
        origin: &str,
        destination: &str,
        dates: DatePair,
        message: &str,
    ) -> Self {
        self.searches.lock().unwrap().insert(
            (origin.into(), destination.into(), dates),
            Canned::Failure(message.into()),
        );
        self
    }

    pub fn with_returns(
        self,
        origin: &str,
        destination: &str,
        dates: DatePair,
        outbound_flight: &str,
        returns: Vec<Itinerary>,
    ) -> Self {
        let found = SearchResult {
            itineraries: returns,
            insight: None,
            google_url: None,
        };
        self.returns.lock().unwrap().insert(
            return_key(origin, destination, dates, outbound_flight),
            Canned::Found(found),
        );
        self
    }

    pub fn with_return_failure(
        self,
        origin: &str,
        destination: &str,
        dates: DatePair,
        outbound_flight: &str,
        message: &str,
    ) -> Self {
        self.returns.lock().unwrap().insert(
            return_key(origin, destination, dates, outbound_flight),
            Canned::Failure(message.into()),
        );
        self
    }

    pub fn return_calls(&self) -> Vec<(SearchQuery, Vec<Segment>)> {
        self.return_log.lock().unwrap().clone()
    }

    pub fn with_calendar(self, rows: Vec<DatePrice>) -> Self {
        *self.calendar_rows.lock().unwrap() = rows;
        self
    }

    pub fn with_targeted_calendar(self, rows: Vec<DatePrice>) -> Self {
        *self.targeted_rows.lock().unwrap() = rows;
        self
    }

    pub fn with_calendar_failure(self, message: &str) -> Self {
        *self.calendar_failure.lock().unwrap() = Some(message.into());
        self
    }

    pub fn with_month_matrix(self, rows: Vec<DatePrice>) -> Self {
        *self.matrix_rows.lock().unwrap() = rows;
        self
    }

    pub fn month_matrix_calls(&self) -> Vec<CalendarQuery> {
        self.matrix_log.lock().unwrap().clone()
    }

    pub fn with_city(self, code: &str, airports: &[&str]) -> Self {
        self.cities.lock().unwrap().insert(
            code.into(),
            airports.iter().map(|a| a.to_string()).collect(),
        );
        self
    }

    fn covers(&self, wanted: &str, airport: &str) -> bool {
        wanted == airport
            || self
                .cities
                .lock()
                .unwrap()
                .get(wanted)
                .is_some_and(|airports| airports.iter().any(|a| a == airport))
    }

    pub fn search_calls(&self) -> Vec<SearchQuery> {
        self.search_log.lock().unwrap().clone()
    }

    pub fn calendar_calls(&self) -> Vec<CalendarQuery> {
        self.calendar_log.lock().unwrap().clone()
    }
}

#[async_trait]
impl FareSource for FakeSource {
    fn name(&self) -> &'static str {
        "fake"
    }

    async fn search(&self, q: &SearchQuery) -> Result<SearchResult, SourceError> {
        self.search_log.lock().unwrap().push(q.clone());
        let key = (q.origin.clone(), q.destination.clone(), q.dates);
        answer(self.searches.lock().unwrap().get(&key), self.stop_filter(q))
    }

    async fn return_options(
        &self,
        q: &SearchQuery,
        outbound: &[Segment],
    ) -> Result<SearchResult, SourceError> {
        self.return_log
            .lock()
            .unwrap()
            .push((q.clone(), outbound.to_vec()));
        let flights = flight_numbers(outbound);
        let key = return_key(&q.origin, &q.destination, q.dates, &flights);
        answer(self.returns.lock().unwrap().get(&key), self.stop_filter(q))
    }

    async fn calendar(&self, q: &CalendarQuery) -> Result<Vec<DatePrice>, SourceError> {
        self.calendar_log.lock().unwrap().push(q.clone());
        if let Some(message) = self.calendar_failure.lock().unwrap().clone() {
            return Err(SourceError::Http(message));
        }
        let rows = self.calendar_rows.lock().unwrap();
        let targeted = self.targeted_rows.lock().unwrap();
        let targeted_only = q.destination.is_some();
        Ok(rows
            .iter()
            .chain(targeted.iter().filter(|_| targeted_only))
            .filter(|row| self.covers(&q.origin, &row.origin))
            .filter(|row| {
                q.destination
                    .as_ref()
                    .is_none_or(|d| self.covers(d, &row.destination))
            })
            .filter(|row| same_month(row.depart, q.month))
            .filter(|row| row.ret.is_some() == q.round_trip)
            .cloned()
            .collect())
    }

    async fn month_matrix(&self, q: &CalendarQuery) -> Result<Vec<DatePrice>, SourceError> {
        self.matrix_log.lock().unwrap().push(q.clone());
        if let Some(message) = self.calendar_failure.lock().unwrap().clone() {
            return Err(SourceError::Http(message));
        }
        Ok(self
            .matrix_rows
            .lock()
            .unwrap()
            .iter()
            .filter(|row| q.destination.as_deref() == Some(row.destination.as_str()))
            .filter(|row| same_month(row.depart, q.month))
            .filter(|row| self.covers(&q.origin, &row.origin))
            .cloned()
            .collect())
    }
}

fn answer(canned: Option<&Canned>, max_stops: Option<u8>) -> Result<SearchResult, SourceError> {
    let mut result = match canned {
        Some(Canned::Found(result)) => result.clone(),
        Some(Canned::Failure(message)) => return Err(SourceError::Http(message.clone())),
        None => return Err(SourceError::Empty),
    };
    let Some(max) = max_stops.filter(|_| !result.itineraries.is_empty()) else {
        return Ok(result);
    };
    result.itineraries.retain(|it| it.stops() <= u32::from(max));
    if result.itineraries.is_empty() {
        return Err(SourceError::Empty);
    }
    Ok(result)
}

fn return_key(origin: &str, destination: &str, dates: DatePair, flights: &str) -> ReturnKey {
    (origin.into(), destination.into(), dates, flights.into())
}

fn flight_numbers(segments: &[Segment]) -> String {
    segments
        .iter()
        .map(|s| s.flight_number.as_str())
        .collect::<Vec<_>>()
        .join("+")
}

fn same_month(a: NaiveDate, b: NaiveDate) -> bool {
    a.format("%Y-%m").to_string() == b.format("%Y-%m").to_string()
}

pub fn date(text: &str) -> NaiveDate {
    text.parse().expect("valid date")
}

pub fn pair(depart: &str, ret: Option<&str>) -> DatePair {
    DatePair {
        depart: date(depart),
        ret: ret.map(date),
    }
}

pub fn calendar_row(
    origin: &str,
    destination: &str,
    depart: &str,
    ret: Option<&str>,
    price: i64,
) -> DatePrice {
    DatePrice {
        origin: origin.into(),
        destination: destination.into(),
        depart: date(depart),
        ret: ret.map(date),
        price,
        transfers: 0,
        airline: None,
    }
}

pub fn itinerary(origin: &str, destination: &str, price: i64) -> Itinerary {
    let at = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").expect("valid time");
    Itinerary {
        segments: vec![Segment {
            from: origin.into(),
            to: destination.into(),
            depart: at("2030-03-10 10:00"),
            arrive: at("2030-03-10 15:00"),
            duration_min: 300,
            carrier: "XX".into(),
            flight_number: "XX100".into(),
        }],
        airline_names: vec!["Test Air".into()],
        price: Money {
            amount: price,
            currency: "USD".into(),
        },
        total_duration_min: 300,
        source: "fake".into(),
        booking_url: None,
        selected_url: None,
    }
}

pub fn flight(
    from: &str,
    to: &str,
    number: &str,
    depart: &str,
    arrive: &str,
    price: i64,
) -> Itinerary {
    let at = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").expect("valid time");
    let minutes = u32::try_from((at(arrive) - at(depart)).num_minutes()).expect("arrives later");
    Itinerary {
        segments: vec![Segment {
            from: from.into(),
            to: to.into(),
            depart: at(depart),
            arrive: at(arrive),
            duration_min: minutes,
            carrier: number[..2].into(),
            flight_number: number.into(),
        }],
        airline_names: vec![format!("{} Air", &number[..2])],
        price: Money {
            amount: price,
            currency: "USD".into(),
        },
        total_duration_min: minutes,
        source: "fake".into(),
        booking_url: None,
        selected_url: None,
    }
}

pub fn insight(lowest: i64) -> PriceInsight {
    PriceInsight {
        lowest: Some(lowest),
        typical_low: Some(lowest),
        typical_high: Some(lowest * 2),
        history: vec![],
    }
}
