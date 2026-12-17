use chrono::{NaiveDateTime, TimeDelta};
use flinder_core::places::{airline, metro_of_airport};
use flinder_core::{AirportTier, Itinerary, Money, Preferences, Segment, rank};

const NONSTOP_MINUTES: u32 = 5 * 60;
const ONE_STOP_MINUTES: u32 = 8 * 60;
const LATE_MINUTES: i64 = 30;
const PACIFIC: i32 = -480;
const EASTERN: i32 = -300;
const EXAMPLE_DAY: &str = "2026-12-10T06:00";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Priced {
    pub hours: i64,
    pub stops: i64,
    pub price: i64,
    pub time_cost: i64,
    pub stop_cost: i64,
    pub effective: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopTrade {
    pub hours_saved: i64,
    pub max_discount: i64,
    pub nonstop: Priced,
    pub one_stop: Option<Priced>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AirlineEdge {
    pub names: String,
    pub max_extra: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BedtimeExample {
    pub deadline: String,
    pub elsewhere: Option<(String, String)>,
    pub late_minutes: i64,
    pub late_cost: i64,
}

pub fn stop_trade(prefs: &Preferences) -> StopTrade {
    let carrier = neutral_carrier(prefs);
    let nonstop_at = |price| {
        priced(example_itinerary(NONSTOP_MINUTES, 0, price, carrier), prefs)
            .expect("a daytime nonstop away from home always ranks")
    };
    let one_stop_at = |price| {
        priced(
            example_itinerary(ONE_STOP_MINUTES, 1, price, carrier),
            prefs,
        )
    };
    let difference = one_stop_at(1_000).map_or(0, |s| s.effective - nonstop_at(1_000).effective);
    let max_discount = (difference - 1).max(0);
    let price = (max_discount + 100).max(300).saturating_add(99) / 100 * 100;
    StopTrade {
        hours_saved: i64::from(ONE_STOP_MINUTES - NONSTOP_MINUTES) / 60,
        max_discount,
        nonstop: nonstop_at(price),
        one_stop: one_stop_at(price - max_discount),
    }
}

pub fn airline_edge(prefs: &Preferences) -> Option<AirlineEdge> {
    let carrier = favored_carrier(prefs)?;
    let favored = priced(
        example_itinerary(NONSTOP_MINUTES, 0, 1_000, &carrier),
        prefs,
    )?;
    let other = priced(
        example_itinerary(NONSTOP_MINUTES, 0, 1_000, neutral_carrier(prefs)),
        prefs,
    )?;
    let max_extra = other.effective - favored.effective - 1;
    (max_extra >= 0).then(|| AirlineEdge {
        names: favored_names(prefs),
        max_extra,
    })
}

pub fn bedtime_example(prefs: &Preferences) -> BedtimeExample {
    let bedtime = clock_minutes(&prefs.bedtime.format("%H:%M").to_string());
    let deadline = (bedtime - i64::from(prefs.bedtime_buffer_minutes)).rem_euclid(24 * 60);
    let home_offset = prefs
        .home
        .airports
        .iter()
        .find(|a| a.tier != AirportTier::Never)
        .and_then(|a| metro_of_airport(&a.code))
        .map(|metro| metro.utc_offset_minutes);
    let elsewhere = home_offset.map(|offset| {
        let (zone, other) = if offset == PACIFIC {
            ("Eastern", EASTERN)
        } else {
            ("Pacific", PACIFIC)
        };
        let shifted = (deadline + i64::from(other - offset)).rem_euclid(24 * 60);
        (zone.to_string(), clock_text(shifted))
    });
    BedtimeExample {
        deadline: clock_text(deadline),
        elsewhere,
        late_minutes: LATE_MINUTES,
        late_cost: LATE_MINUTES * prefs.late_arrival_per_hour / 60,
    }
}

fn clock_minutes(text: &str) -> i64 {
    let (hours, minutes) = text.split_once(':').unwrap_or(("0", "0"));
    hours.parse::<i64>().unwrap_or(0) * 60 + minutes.parse::<i64>().unwrap_or(0)
}

fn clock_text(minutes: i64) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn priced(itinerary: Itinerary, prefs: &Preferences) -> Option<Priced> {
    let stops = i64::from(itinerary.stops());
    let hours = i64::from(itinerary.total_duration_min) / 60;
    let weights_only = Preferences {
        times: Default::default(),
        strict: false,
        ..prefs.clone()
    };
    let ranked = rank(vec![itinerary], &weights_only).into_iter().next()?;
    Some(Priced {
        hours,
        stops,
        price: ranked.cost.price,
        time_cost: ranked.cost.time_cost,
        stop_cost: ranked.cost.stop_cost,
        effective: ranked.cost.effective,
    })
}

fn neutral_carrier(prefs: &Preferences) -> &'static str {
    ["ZZ", "ZY", "ZX", "ZW"]
        .into_iter()
        .find(|code| !prefs.favors_carrier(code) && !prefs.avoids_carrier(code))
        .unwrap_or("ZV")
}

fn favored_carrier(prefs: &Preferences) -> Option<String> {
    prefs
        .preferred_airlines
        .iter()
        .cloned()
        .chain(
            prefs
                .preferred_alliances
                .iter()
                .flat_map(|a| a.members().iter().map(|c| c.to_string())),
        )
        .find(|code| !prefs.avoids_carrier(code))
}

fn favored_names(prefs: &Preferences) -> String {
    let mut names: Vec<String> = prefs
        .preferred_airlines
        .iter()
        .map(|code| airline(code).map_or_else(|| code.clone(), |a| a.name.to_string()))
        .collect();
    if !prefs.preferred_alliances.is_empty() {
        let alliances: Vec<&str> = prefs.preferred_alliances.iter().map(|a| a.name()).collect();
        names.push(format!("{} airlines", or_list(&alliances)));
    }
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    or_list(&names)
}

fn or_list(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [only] => only.to_string(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

fn example_itinerary(minutes: u32, stops: u32, price: i64, carrier: &str) -> Itinerary {
    let start = at(EXAMPLE_DAY);
    let legs = stops + 1;
    let per_leg = minutes / legs;
    let segments = (0..legs)
        .map(|i| {
            let depart = start + TimeDelta::minutes(i64::from(per_leg * i));
            segment(
                &format!("X{i}A"),
                &format!("X{}A", i + 1),
                depart,
                per_leg,
                carrier,
            )
        })
        .collect();
    itinerary(segments, minutes, price)
}

fn at(text: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M").expect("valid example time")
}

fn segment(from: &str, to: &str, depart: NaiveDateTime, minutes: u32, carrier: &str) -> Segment {
    Segment {
        from: from.into(),
        to: to.into(),
        depart,
        arrive: depart + TimeDelta::minutes(i64::from(minutes)),
        duration_min: minutes,
        carrier: carrier.into(),
        flight_number: format!("{carrier}1"),
    }
}

fn itinerary(segments: Vec<Segment>, minutes: u32, price: i64) -> Itinerary {
    Itinerary {
        segments,
        total_duration_min: minutes,
        airline_names: vec![],
        price: Money {
            amount: price,
            currency: "USD".into(),
        },
        source: "example".into(),
        booking_url: None,
        selected_url: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flinder_core::prefs::parse_clock;
    use flinder_core::{AirportTier, Home, HomeAirport, rank};

    fn example_itinerary_from(
        from: &str,
        to: &str,
        depart: &str,
        minutes: u32,
        carrier: &str,
    ) -> Itinerary {
        let depart = at(depart);
        itinerary(
            vec![segment(from, to, depart, minutes, carrier)],
            minutes,
            300,
        )
    }

    fn first_ranked_is_nonstop(prefs: &Preferences, trade: &StopTrade, discount: i64) -> bool {
        let nonstop = example_itinerary(5 * 60, 0, trade.nonstop.price, "ZZ");
        let one_stop = example_itinerary(8 * 60, 1, trade.nonstop.price - discount, "ZZ");
        let ranked = rank(vec![one_stop, nonstop], prefs);
        ranked[0].itinerary.stops() == 0
    }

    #[test]
    fn defaults_trade_three_hours_and_a_stop_for_195_dollars() {
        let prefs = Preferences::default();
        let trade = stop_trade(&prefs);
        assert_eq!(trade.hours_saved, 3);
        assert_eq!(trade.nonstop.hours, 5);
        assert_eq!(trade.nonstop.time_cost, 200);
        assert_eq!(trade.nonstop.effective, trade.nonstop.price + 200);
        let one_stop = trade.one_stop.clone().unwrap();
        assert_eq!(one_stop.time_cost, 320);
        assert_eq!(one_stop.stop_cost, 75);
        assert_eq!(trade.max_discount, 194);
        assert_eq!(one_stop.price, trade.nonstop.price - 194);
        assert_eq!(one_stop.effective, one_stop.price + 320 + 75);
    }

    #[test]
    fn break_even_matches_the_ranking_code() {
        let mut configs = vec![Preferences::default()];
        for (time_value, stop_penalty) in [(0, 0), (0, 75), (45, 0), (37, 13), (200, 500)] {
            configs.push(Preferences {
                time_value_per_hour: time_value,
                stop_penalty,
                ..Preferences::default()
            });
        }
        for prefs in configs {
            let trade = stop_trade(&prefs);
            assert!(trade.nonstop.price - trade.max_discount > 0);
            assert!(first_ranked_is_nonstop(&prefs, &trade, trade.max_discount));
            assert!(!first_ranked_is_nonstop(
                &prefs,
                &trade,
                trade.max_discount + 1
            ));
        }
    }

    #[test]
    fn free_time_and_stops_mean_the_cheaper_ticket_wins() {
        let prefs = Preferences {
            time_value_per_hour: 0,
            stop_penalty: 0,
            ..Preferences::default()
        };
        assert_eq!(stop_trade(&prefs).max_discount, 0);
    }

    #[test]
    fn nonstop_only_has_no_one_stop_example() {
        let prefs = Preferences {
            max_stops: Some(0),
            ..Preferences::default()
        };
        assert_eq!(stop_trade(&prefs).one_stop, None);
    }

    #[test]
    fn preferred_airlines_win_until_the_bonus_is_used_up() {
        let prefs = Preferences::default();
        let edge = airline_edge(&prefs).unwrap();
        assert_eq!(edge.names, "Delta Air Lines, JetBlue or SkyTeam airlines");
        assert_eq!(edge.max_extra, 39);
        let race = |extra: i64| {
            let preferred = example_itinerary(300, 0, 300 + extra, "DL");
            let other = example_itinerary(300, 0, 300, "ZZ");
            rank(vec![other, preferred], &prefs)[0].itinerary.segments[0].carrier == "DL"
        };
        assert!(race(edge.max_extra));
        assert!(!race(edge.max_extra + 1));
        let none = Preferences {
            preferred_airlines: vec![],
            preferred_alliances: vec![],
            ..Preferences::default()
        };
        assert_eq!(airline_edge(&none), None);
        let free = Preferences {
            airline_bonus: 0,
            ..Preferences::default()
        };
        assert_eq!(airline_edge(&free), None);
        let alliance_only = Preferences {
            preferred_airlines: vec![],
            ..Preferences::default()
        };
        assert_eq!(
            airline_edge(&alliance_only).unwrap().names,
            "SkyTeam airlines"
        );
    }

    #[test]
    fn bedtime_example_for_new_york_lands_by_six_pacific() {
        let example = bedtime_example(&Preferences::default());
        assert_eq!(example.deadline, "21:00");
        assert_eq!(example.elsewhere, Some(("Pacific".into(), "18:00".into())));
        assert_eq!(example.late_minutes, 30);
        assert_eq!(example.late_cost, 37);
        let late = example_itinerary_from("JFK", "LAX", "2026-12-10T17:00", 270, "ZZ");
        let ranked = rank(vec![late], &Preferences::default());
        assert_eq!(ranked[0].cost.late_cost, example.late_cost);
    }

    #[test]
    fn bedtime_example_follows_home_zone_and_wraps_midnight() {
        let la = Preferences {
            home: Home {
                name: "LA".into(),
                airports: vec![HomeAirport {
                    code: "LAX".into(),
                    tier: AirportTier::Preferred,
                }],
                city_code: None,
                city_entity: None,
            },
            ..Preferences::default()
        };
        assert_eq!(
            bedtime_example(&la).elsewhere,
            Some(("Eastern".into(), "00:00".into()))
        );
        let mut unknown = la.clone();
        unknown.home.airports[0].code = "QQQ".into();
        assert_eq!(bedtime_example(&unknown).elsewhere, None);
        let night_owl = Preferences {
            bedtime: parse_clock("01:00").unwrap(),
            bedtime_buffer_minutes: 120,
            ..Preferences::default()
        };
        assert_eq!(bedtime_example(&night_owl).deadline, "23:00");
        assert_eq!(
            bedtime_example(&night_owl).elsewhere,
            Some(("Pacific".into(), "20:00".into()))
        );
    }
}
