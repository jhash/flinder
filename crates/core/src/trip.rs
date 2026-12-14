use serde::{Deserialize, Serialize};

use crate::dates::DatePair;
use crate::itinerary::Itinerary;
use crate::money::Money;
use crate::prefs::Preferences;
use crate::rank::{CostBreakdown, Direction, Leg, is_better_home, score, uses_last_resort};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TripOption {
    pub dates: DatePair,
    pub outbound: Itinerary,
    pub ret: Option<Itinerary>,
    pub price: Money,
    pub booking_url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RankedTrip {
    pub trip: TripOption,
    pub cost: CostBreakdown,
}

impl TripOption {
    pub fn is_complete(&self) -> bool {
        self.ret.is_some() || self.dates.ret.is_none()
    }

    fn legs(&self) -> Vec<Leg<'_>> {
        let outbound = Leg {
            itinerary: &self.outbound,
            direction: Direction::Outbound,
        };
        let ret = self.ret.as_ref().map(|itinerary| Leg {
            itinerary,
            direction: Direction::Return,
        });
        [Some(outbound), ret].into_iter().flatten().collect()
    }

    fn homes(&self) -> Vec<String> {
        self.legs()
            .iter()
            .map(|l| l.home_airport().to_string())
            .collect()
    }

    pub fn total_minutes(&self) -> u32 {
        self.legs()
            .iter()
            .map(|l| l.itinerary.total_duration_min)
            .sum()
    }
}

pub fn rank_trips(trips: Vec<TripOption>, prefs: &Preferences) -> Vec<RankedTrip> {
    let mut ranked: Vec<RankedTrip> = trips
        .into_iter()
        .filter_map(|trip| {
            let cost = score(&trip.legs(), trip.price.amount, prefs)?;
            Some(RankedTrip { trip, cost })
        })
        .collect();
    if ranked
        .iter()
        .any(|r| is_better_home(prefs, &r.trip.homes()))
    {
        ranked.retain(|r| !uses_last_resort(prefs, &r.trip.homes()));
    }
    ranked.sort_by_key(|r| {
        (
            r.cost.effective,
            r.trip.price.amount,
            r.trip.total_minutes(),
        )
    });
    ranked
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDateTime;

    use super::*;
    use crate::itinerary::Segment;
    use crate::rank::rank;

    fn flight(from: &str, to: &str, depart: &str, arrive: &str, carrier: &str) -> Itinerary {
        let at = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap();
        let minutes = (at(arrive) - at(depart)).num_minutes() as u32;
        Itinerary {
            segments: vec![Segment {
                from: from.into(),
                to: to.into(),
                depart: at(depart),
                arrive: at(arrive),
                duration_min: minutes,
                carrier: carrier.into(),
                flight_number: format!("{carrier}100"),
            }],
            airline_names: vec![],
            price: usd(0),
            total_duration_min: minutes,
            source: "test".into(),
            booking_url: None,
            selected_url: None,
        }
    }

    fn usd(amount: i64) -> Money {
        Money {
            amount,
            currency: "USD".into(),
        }
    }

    fn out(from: &str, carrier: &str) -> Itinerary {
        flight(from, "LAX", "2026-12-13T08:00", "2026-12-13T14:00", carrier)
    }

    fn back(to: &str, carrier: &str) -> Itinerary {
        flight("LAX", to, "2026-12-20T07:00", "2026-12-20T12:00", carrier)
    }

    fn round_trip(outbound: Itinerary, ret: Itinerary, price: i64) -> TripOption {
        TripOption {
            dates: DatePair {
                depart: "2026-12-13".parse().unwrap(),
                ret: Some("2026-12-20".parse().unwrap()),
            },
            outbound,
            ret: Some(ret),
            price: usd(price),
            booking_url: "https://book.test".into(),
        }
    }

    #[test]
    fn time_and_stops_count_both_legs_against_the_round_trip_price() {
        let ranked = rank_trips(
            vec![round_trip(out("JFK", "UA"), back("JFK", "UA"), 600)],
            &Preferences::default(),
        );
        let cost = &ranked[0].cost;
        assert_eq!(cost.price, 600);
        assert_eq!(cost.time_cost, (6 + 5) * 40);
        assert_eq!(cost.stop_cost, 0);
        assert_eq!(cost.effective, 600 + 440);
    }

    #[test]
    fn short_red_eye_on_the_return_excludes_the_trip() {
        let red_eye = flight("LAX", "JFK", "2026-12-20T22:30", "2026-12-21T03:45", "DL");
        let ranked = rank_trips(
            vec![round_trip(out("JFK", "DL"), red_eye, 500)],
            &Preferences::default(),
        );
        assert!(ranked.is_empty());
    }

    #[test]
    fn ewr_return_arrival_is_dropped_when_a_jfk_return_exists() {
        let ranked = rank_trips(
            vec![
                round_trip(out("JFK", "UA"), back("EWR", "UA"), 300),
                round_trip(out("JFK", "UA"), back("JFK", "UA"), 700),
            ],
            &Preferences::default(),
        );
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].trip.ret.as_ref().unwrap().destination(), "JFK");
    }

    #[test]
    fn ewr_return_arrival_is_kept_when_it_is_the_only_option() {
        let ranked = rank_trips(
            vec![round_trip(out("JFK", "UA"), back("EWR", "UA"), 300)],
            &Preferences::default(),
        );
        assert_eq!(ranked.len(), 1);
        assert!(
            ranked[0].cost.notes.iter().any(|n| n.contains("EWR")),
            "{:?}",
            ranked[0].cost.notes
        );
    }

    #[test]
    fn lga_penalty_applies_on_each_home_side() {
        let ranked = rank_trips(
            vec![round_trip(out("LGA", "UA"), back("LGA", "UA"), 300)],
            &Preferences::default(),
        );
        assert_eq!(ranked[0].cost.airport_cost, 50);
    }

    #[test]
    fn airline_bonus_needs_every_segment_of_both_legs() {
        let mixed = round_trip(out("JFK", "DL"), back("JFK", "UA"), 500);
        let delta = round_trip(out("JFK", "DL"), back("JFK", "DL"), 500);
        let prefs = Preferences::default();
        assert_eq!(rank_trips(vec![mixed], &prefs)[0].cost.airline_bonus, 0);
        assert_eq!(rank_trips(vec![delta], &prefs)[0].cost.airline_bonus, -40);
    }

    #[test]
    fn avoided_airline_on_the_return_excludes_the_trip() {
        let prefs = Preferences {
            avoided_airlines: vec!["NK".into()],
            ..Preferences::default()
        };
        let ranked = rank_trips(
            vec![round_trip(out("JFK", "DL"), back("JFK", "NK"), 200)],
            &prefs,
        );
        assert!(ranked.is_empty());
    }

    #[test]
    fn trips_are_ordered_by_effective_cost() {
        let slow_back = flight("LAX", "JFK", "2026-12-20T07:00", "2026-12-20T19:00", "UA");
        let ranked = rank_trips(
            vec![
                round_trip(out("JFK", "UA"), slow_back, 500),
                round_trip(out("JFK", "UA"), back("JFK", "UA"), 600),
            ],
            &Preferences::default(),
        );
        let prices: Vec<i64> = ranked.iter().map(|r| r.cost.price).collect();
        assert_eq!(prices, vec![600, 500]);
    }

    #[test]
    fn one_way_trip_scores_like_the_outbound_ranking() {
        let mut outbound = out("LGA", "DL");
        outbound.price = usd(200);
        let trip = TripOption {
            dates: DatePair {
                depart: "2026-12-13".parse().unwrap(),
                ret: None,
            },
            outbound: outbound.clone(),
            ret: None,
            price: usd(200),
            booking_url: "https://book.test".into(),
        };
        let prefs = Preferences::default();
        let ranked = rank_trips(vec![trip], &prefs);
        assert_eq!(ranked[0].cost, rank(vec![outbound], &prefs)[0].cost);
        assert!(ranked[0].trip.is_complete());
    }

    #[test]
    fn round_trip_without_a_chosen_return_is_not_complete() {
        let mut trip = round_trip(out("JFK", "DL"), back("JFK", "DL"), 500);
        assert!(trip.is_complete());
        trip.ret = None;
        assert!(!trip.is_complete());
    }
}
