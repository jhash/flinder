use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};

use crate::money::Money;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cabin {
    Economy,
    PremiumEconomy,
    Business,
    First,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Passengers {
    pub adults: u8,
    #[serde(default)]
    pub children: u8,
    #[serde(default)]
    pub infants_in_seat: u8,
    #[serde(default)]
    pub infants_on_lap: u8,
}

pub const MAX_PASSENGERS: u8 = 9;

#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
#[error("{0}")]
pub struct PassengerError(String);

impl Default for Passengers {
    fn default() -> Self {
        Self::adults(1)
    }
}

impl Passengers {
    pub fn adults(adults: u8) -> Self {
        Self {
            adults,
            children: 0,
            infants_in_seat: 0,
            infants_on_lap: 0,
        }
    }

    pub fn travellers(&self) -> u8 {
        self.adults
            .saturating_add(self.children)
            .saturating_add(self.infants_in_seat)
    }

    pub fn price_scale(&self) -> i64 {
        i64::from(self.priced().total().max(1))
    }

    pub fn total(&self) -> u8 {
        self.travellers().saturating_add(self.infants_on_lap)
    }

    pub fn validated(self) -> Result<Self, PassengerError> {
        let fail = |message: String| Err(PassengerError(message));
        if !(1..=MAX_PASSENGERS).contains(&self.adults) {
            return fail(format!(
                "adults must be 1-{MAX_PASSENGERS}, got {}",
                self.adults
            ));
        }
        let total = u16::from(self.adults)
            + u16::from(self.children)
            + u16::from(self.infants_in_seat)
            + u16::from(self.infants_on_lap);
        if total > u16::from(MAX_PASSENGERS) {
            return fail(format!(
                "at most {MAX_PASSENGERS} passengers in total, got {total}"
            ));
        }
        if self.infants_on_lap > self.adults {
            return fail(format!(
                "each lap infant needs an adult: {} lap infants for {} adults",
                self.infants_on_lap, self.adults
            ));
        }
        Ok(self)
    }

    pub fn priced(&self) -> Passengers {
        Passengers {
            children: self.children,
            ..Passengers::adults(self.adults)
        }
    }

    pub fn total_label(&self) -> String {
        let priced = self.priced();
        if priced == *self && self.total() <= 1 {
            return "total".to_string();
        }
        let label = format!("total for {}", priced.summary());
        if priced == *self {
            label
        } else {
            format!("{label} (infant fares not included)")
        }
    }

    pub fn per_person(&self, total: i64) -> Option<i64> {
        let seats = self.price_scale();
        (seats > 1).then(|| (total + seats / 2) / seats)
    }

    pub fn summary(&self) -> String {
        let counted = [
            (self.adults, "adult", "adults"),
            (self.children, "child", "children"),
            (self.infants_in_seat, "infant in seat", "infants in seat"),
            (self.infants_on_lap, "lap infant", "lap infants"),
        ];
        counted
            .iter()
            .filter(|(n, _, _)| *n > 0)
            .map(|(n, one, many)| format!("{n} {}", if *n == 1 { one } else { many }))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Segment {
    pub from: String,
    pub to: String,
    pub depart: NaiveDateTime,
    pub arrive: NaiveDateTime,
    pub duration_min: u32,
    pub carrier: String,
    pub flight_number: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Itinerary {
    pub segments: Vec<Segment>,
    pub airline_names: Vec<String>,
    pub price: Money,
    pub total_duration_min: u32,
    pub source: String,
    pub booking_url: Option<String>,
    #[serde(default)]
    pub selected_url: Option<String>,
}

impl Itinerary {
    pub fn stops(&self) -> u32 {
        (self.segments.len() as u32).saturating_sub(1)
    }

    pub fn origin(&self) -> &str {
        self.segments.first().map_or("", |s| &s.from)
    }

    pub fn destination(&self) -> &str {
        self.segments.last().map_or("", |s| &s.to)
    }

    pub fn route_text(&self) -> String {
        let mut stops = vec![self.origin().to_string()];
        stops.extend(self.segments.iter().map(|s| s.to.clone()));
        stops.join("-")
    }

    pub fn airline_text(&self) -> String {
        let mut names: Vec<&str> = Vec::new();
        for name in &self.airline_names {
            if !names.contains(&name.as_str()) {
                names.push(name);
            }
        }
        names.join("/")
    }

    pub fn flight_numbers_text(&self) -> String {
        self.segments
            .iter()
            .map(|s| s.flight_number.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub fn link(&self) -> Option<&str> {
        self.booking_url.as_deref().or(self.selected_url.as_deref())
    }

    pub fn times_text(&self) -> String {
        let (Some(first), Some(last)) = (self.segments.first(), self.segments.last()) else {
            return String::new();
        };
        let arrive = if last.arrive.date() == first.depart.date() {
            last.arrive.format("%H:%M").to_string()
        } else {
            last.arrive.format("%b %d %H:%M").to_string()
        };
        format!("{} -> {arrive}", first.depart.format("%b %d %H:%M"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(from: &str, to: &str) -> Segment {
        let at = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
        Segment {
            from: from.into(),
            to: to.into(),
            depart: at("2026-12-20 08:00"),
            arrive: at("2026-12-20 11:00"),
            duration_min: 180,
            carrier: "DL".into(),
            flight_number: "DL100".into(),
        }
    }

    fn itinerary(segments: Vec<Segment>) -> Itinerary {
        Itinerary {
            segments,
            airline_names: vec!["Delta".into()],
            price: Money {
                amount: 320,
                currency: "USD".into(),
            },
            total_duration_min: 400,
            source: "google".into(),
            booking_url: None,
            selected_url: None,
        }
    }

    #[test]
    fn passengers_default_to_one_adult() {
        assert_eq!(Passengers::default(), Passengers::adults(1));
        assert_eq!(Passengers::default().summary(), "1 adult");
    }

    #[test]
    fn passengers_count_seated_travellers_and_describe_the_party() {
        let party = Passengers {
            adults: 2,
            children: 1,
            infants_in_seat: 0,
            infants_on_lap: 1,
        };
        assert_eq!(party.travellers(), 3);
        assert_eq!(party.total(), 4);
        assert_eq!(party.summary(), "2 adults, 1 child, 1 lap infant");
        let kids = Passengers {
            children: 2,
            infants_in_seat: 1,
            ..Passengers::adults(1)
        };
        assert_eq!(kids.summary(), "1 adult, 2 children, 1 infant in seat");
        assert_eq!(kids.travellers(), 4);
    }

    #[test]
    fn prices_describe_who_the_total_covers() {
        let solo = Passengers::adults(1);
        assert_eq!(solo.total_label(), "total");
        assert_eq!(solo.per_person(409), None);
        let pair = Passengers::adults(2);
        assert_eq!(pair.total_label(), "total for 2 adults");
        assert_eq!(pair.per_person(409), Some(205));
        let family = Passengers {
            children: 1,
            infants_on_lap: 1,
            ..Passengers::adults(2)
        };
        assert_eq!(family.per_person(900), Some(300));
        assert_eq!(
            family.total_label(),
            "total for 2 adults, 1 child (infant fares not included)"
        );
        let lap_only = Passengers {
            infants_on_lap: 1,
            ..Passengers::adults(1)
        };
        assert_eq!(lap_only.per_person(250), None);
        assert_eq!(
            lap_only.total_label(),
            "total for 1 adult (infant fares not included)"
        );
        let seated = Passengers {
            infants_in_seat: 1,
            ..Passengers::adults(2)
        };
        assert_eq!(seated.per_person(400), Some(200));
        assert_eq!(seated.priced(), Passengers::adults(2));
    }

    #[test]
    fn passengers_validate_google_limits() {
        assert!(Passengers::adults(2).validated().is_ok());
        assert!(Passengers::adults(9).validated().is_ok());
        assert!(Passengers::adults(0).validated().is_err());
        assert!(Passengers::adults(10).validated().is_err());
        let too_many = Passengers {
            children: 5,
            ..Passengers::adults(5)
        };
        assert!(too_many.validated().is_err());
        let laps = Passengers {
            infants_on_lap: 2,
            ..Passengers::adults(1)
        };
        assert!(laps.validated().is_err());
    }

    #[test]
    fn nonstop_has_zero_stops() {
        assert_eq!(itinerary(vec![segment("JFK", "LAX")]).stops(), 0);
    }

    #[test]
    fn stops_is_segments_minus_one() {
        let it = itinerary(vec![
            segment("JFK", "ATL"),
            segment("ATL", "DEN"),
            segment("DEN", "LAX"),
        ]);
        assert_eq!(it.stops(), 2);
    }

    #[test]
    fn origin_and_destination_come_from_first_and_last_segment() {
        let it = itinerary(vec![segment("JFK", "ATL"), segment("ATL", "LAX")]);
        assert_eq!(it.origin(), "JFK");
        assert_eq!(it.destination(), "LAX");
    }

    #[test]
    fn text_helpers_describe_route_airlines_and_times() {
        let mut it = itinerary(vec![segment("JFK", "ATL"), segment("ATL", "LAX")]);
        it.airline_names = vec!["Delta".into(), "Delta".into()];
        assert_eq!(it.route_text(), "JFK-ATL-LAX");
        assert_eq!(it.airline_text(), "Delta");
        assert_eq!(it.times_text(), "Dec 20 08:00 -> 11:00");
        assert_eq!(it.flight_numbers_text(), "DL100, DL100");
    }
}
