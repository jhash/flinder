use chrono::{Days, NaiveDateTime, NaiveTime, TimeDelta};
use serde::{Deserialize, Serialize};

use crate::airport::AirportTier;
use crate::itinerary::{Itinerary, Segment};
use crate::prefs::{Preferences, RedEyePolicy};
use crate::times::LegTimes;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CostBreakdown {
    pub price: i64,
    pub time_cost: i64,
    pub stop_cost: i64,
    pub airport_cost: i64,
    pub red_eye_cost: i64,
    pub airline_bonus: i64,
    #[serde(default)]
    pub late_cost: i64,
    #[serde(default)]
    pub times_cost: i64,
    pub effective: i64,
    pub notes: Vec<String>,
}

impl CostBreakdown {
    pub fn adjustments(&self) -> Vec<(&'static str, i64)> {
        [
            ("time", self.time_cost),
            ("stops", self.stop_cost),
            ("airport", self.airport_cost),
            ("red-eye", self.red_eye_cost),
            ("airline", self.airline_bonus),
            ("late arrival", self.late_cost),
            ("times", self.times_cost),
        ]
        .into_iter()
        .filter(|(_, amount)| *amount != 0)
        .collect()
    }

    pub fn reason(&self) -> String {
        let mut largest = self.adjustments();
        largest.sort_by_key(|(_, amount)| std::cmp::Reverse(amount.abs()));
        let shown: Vec<String> = largest
            .iter()
            .take(2)
            .map(|(name, amount)| format!("{name} {}", signed_dollars(*amount)))
            .collect();
        if shown.is_empty() {
            "no adjustments".to_string()
        } else {
            shown.join(" · ")
        }
    }
}

fn signed_dollars(amount: i64) -> String {
    if amount < 0 {
        format!("-${}", -amount)
    } else {
        format!("+${amount}")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ranked {
    pub itinerary: Itinerary,
    pub cost: CostBreakdown,
}

pub fn is_red_eye(seg: &Segment) -> bool {
    let night_start = NaiveTime::from_hms_opt(21, 0, 0).expect("valid time");
    let night_end = NaiveTime::from_hms_opt(4, 0, 0).expect("valid time");
    let morning = NaiveTime::from_hms_opt(8, 0, 0).expect("valid time");
    let departs_at_night = seg.depart.time() >= night_start || seg.depart.time() < night_end;
    let arrives_overnight = seg.arrive.date() > seg.depart.date() || seg.arrive.time() < morning;
    departs_at_night && arrives_overnight
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    Outbound,
    Return,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Leg<'a> {
    pub itinerary: &'a Itinerary,
    pub direction: Direction,
}

impl Leg<'_> {
    pub(crate) fn home_airport(&self) -> &str {
        match self.direction {
            Direction::Outbound => self.itinerary.origin(),
            Direction::Return => self.itinerary.destination(),
        }
    }

    fn airport_label(&self, code: &str) -> String {
        match self.direction {
            Direction::Outbound => code.to_string(),
            Direction::Return => format!("{code} return"),
        }
    }

    fn red_eye_label(&self) -> &'static str {
        match self.direction {
            Direction::Outbound => "Red-eye",
            Direction::Return => "Return red-eye",
        }
    }

    fn landing_label(&self) -> &'static str {
        match self.direction {
            Direction::Outbound => "Lands",
            Direction::Return => "Return lands",
        }
    }

    fn times_label(&self) -> &'static str {
        match self.direction {
            Direction::Outbound => "",
            Direction::Return => "Return ",
        }
    }

    fn windows<'p>(&self, prefs: &'p Preferences) -> &'p LegTimes {
        match self.direction {
            Direction::Outbound => &prefs.times.outbound,
            Direction::Return => &prefs.times.ret,
        }
    }

    fn penalty_label(&self, code: &str) -> String {
        match self.direction {
            Direction::Outbound => format!("{code} departure"),
            Direction::Return => format!("{code} return"),
        }
    }
}

pub fn rank(itins: Vec<Itinerary>, prefs: &Preferences) -> Vec<Ranked> {
    let mut ranked: Vec<Ranked> = itins
        .into_iter()
        .filter_map(|itinerary| {
            let leg = Leg {
                itinerary: &itinerary,
                direction: Direction::Outbound,
            };
            let cost = score(&[leg], itinerary.price.amount, prefs)?;
            Some(Ranked { itinerary, cost })
        })
        .collect();
    let homes = |r: &Ranked| vec![r.itinerary.origin().to_string()];
    let has_better_home_option = ranked.iter().any(|r| is_better_home(prefs, &homes(r)));
    if has_better_home_option {
        ranked.retain(|r| !uses_last_resort(prefs, &homes(r)));
    }
    ranked.sort_by_key(|r| {
        (
            r.cost.effective,
            r.itinerary.price.amount,
            r.itinerary.total_duration_min,
        )
    });
    ranked
}

pub(crate) fn is_better_home(prefs: &Preferences, homes: &[String]) -> bool {
    !uses_last_resort(prefs, homes)
        && homes.iter().any(|code| {
            matches!(
                prefs.home.tier_of(code),
                Some(AirportTier::Preferred | AirportTier::Acceptable { .. })
            )
        })
}

pub(crate) fn uses_last_resort(prefs: &Preferences, homes: &[String]) -> bool {
    homes
        .iter()
        .any(|code| matches!(prefs.home.tier_of(code), Some(AirportTier::LastResort)))
}

pub fn without_stop_limit(prefs: &Preferences) -> Option<Preferences> {
    if prefs.strict {
        return None;
    }
    prefs.max_stops.map(|_| Preferences {
        max_stops: None,
        ..prefs.clone()
    })
}

pub(crate) fn score(legs: &[Leg<'_>], price: i64, prefs: &Preferences) -> Option<CostBreakdown> {
    let mut notes = Vec::new();
    let mut airport_cost = 0;
    let mut red_eye_cost = 0;
    let mut late_cost = 0;
    let mut times_cost = 0;
    for leg in legs {
        let it = leg.itinerary;
        if let Some(max) = prefs.max_stops
            && it.stops() > u32::from(max)
        {
            return None;
        }
        if it.segments.iter().any(|s| prefs.avoids_carrier(&s.carrier)) {
            return None;
        }
        airport_cost += leg_airport_cost(leg, prefs, &mut notes)?;
        red_eye_cost += leg_red_eye_cost(leg, prefs, &mut notes)?;
        let leg_late = leg_late_cost(leg, prefs, &mut notes);
        let leg_times = leg_times_cost(leg, prefs, &mut notes);
        if prefs.strict && (leg_late > 0 || leg_times > 0) {
            return None;
        }
        late_cost += leg_late;
        times_cost += leg_times;
    }

    let minutes: i64 = legs
        .iter()
        .map(|l| i64::from(l.itinerary.total_duration_min))
        .sum();
    let stops: i64 = legs.iter().map(|l| i64::from(l.itinerary.stops())).sum();
    let time_cost = minutes * prefs.time_value_per_hour / 60;
    let stop_cost = stops * prefs.stop_penalty;
    let airline_bonus = if is_fully_preferred(legs, prefs) {
        notes.push("Preferred airline bonus".into());
        -prefs.airline_bonus
    } else {
        0
    };
    let effective = price
        + time_cost
        + stop_cost
        + airport_cost
        + red_eye_cost
        + airline_bonus
        + late_cost
        + times_cost;

    Some(CostBreakdown {
        price,
        time_cost,
        stop_cost,
        airport_cost,
        red_eye_cost,
        airline_bonus,
        late_cost,
        times_cost,
        effective,
        notes,
    })
}

const NIGHT_ENDS: NaiveTime = NaiveTime::from_hms_opt(4, 0, 0).expect("valid time");

struct Landing {
    local: NaiveDateTime,
    home: NaiveDateTime,
}

fn landing(it: &Itinerary, prefs: &Preferences) -> Option<Landing> {
    let (first, last) = (it.segments.first()?, it.segments.last()?);
    if prefs.home.tier_of(&first.from).is_some() {
        let flown = TimeDelta::minutes(i64::from(it.total_duration_min));
        return Some(Landing {
            local: last.arrive,
            home: first.depart + flown,
        });
    }
    prefs.home.tier_of(&last.to).map(|_| Landing {
        local: last.arrive,
        home: last.arrive,
    })
}

fn deadline_for(home_arrival: NaiveDateTime, prefs: &Preferences) -> NaiveDateTime {
    let mut night = home_arrival.date();
    if home_arrival.time() < NIGHT_ENDS {
        night = night - Days::new(1);
    }
    let mut bedtime = night.and_time(prefs.bedtime);
    if prefs.bedtime < NIGHT_ENDS {
        bedtime += TimeDelta::days(1);
    }
    bedtime - TimeDelta::minutes(i64::from(prefs.bedtime_buffer_minutes))
}

fn leg_late_cost(leg: &Leg<'_>, prefs: &Preferences, notes: &mut Vec<String>) -> i64 {
    if leg.itinerary.segments.iter().any(is_red_eye) {
        return 0;
    }
    let Some(landing) = landing(leg.itinerary, prefs) else {
        return 0;
    };
    let deadline = deadline_for(landing.home, prefs);
    let late = (landing.home - deadline).num_minutes();
    if late <= 0 {
        return 0;
    }
    let clock = |at: NaiveDateTime| at.format("%H:%M").to_string();
    let lands = if landing.local == landing.home {
        format!("{} home", clock(landing.home))
    } else {
        format!(
            "{} local ({} home)",
            clock(landing.local),
            clock(landing.home)
        )
    };
    notes.push(format!(
        "{} {lands}, {}h{:02} past {}",
        leg.landing_label(),
        late / 60,
        late % 60,
        clock(deadline)
    ));
    late * prefs.late_arrival_per_hour / 60
}

fn leg_times_cost(leg: &Leg<'_>, prefs: &Preferences, notes: &mut Vec<String>) -> i64 {
    let mut minutes = 0;
    for miss in leg.windows(prefs).misses(leg.itinerary) {
        minutes += miss.minutes;
        notes.push(capitalized(&format!("{}{}", leg.times_label(), miss.text)));
    }
    minutes * prefs.early_late_per_hour / 60
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

fn leg_airport_cost(leg: &Leg<'_>, prefs: &Preferences, notes: &mut Vec<String>) -> Option<i64> {
    let code = leg.home_airport();
    match prefs.home.tier_of(code) {
        None | Some(AirportTier::Preferred) => Some(0),
        Some(AirportTier::Never) => None,
        Some(AirportTier::LastResort) => {
            notes.push(format!("Only option: {}", leg.airport_label(code)));
            Some(0)
        }
        Some(AirportTier::Acceptable { penalty }) => {
            notes.push(format!("{} +${penalty}", leg.penalty_label(code)));
            Some(*penalty)
        }
    }
}

fn leg_red_eye_cost(leg: &Leg<'_>, prefs: &Preferences, notes: &mut Vec<String>) -> Option<i64> {
    let mut red_eyes = leg
        .itinerary
        .segments
        .iter()
        .filter(|s| is_red_eye(s))
        .peekable();
    if red_eyes.peek().is_none() {
        return Some(0);
    }
    match &prefs.red_eye {
        RedEyePolicy::Allow => Some(0),
        RedEyePolicy::Exclude => None,
        RedEyePolicy::ExcludeUnlessLong { min_hours, penalty } => {
            let min_minutes = u32::from(*min_hours) * 60;
            if red_eyes.any(|s| s.duration_min < min_minutes) {
                return None;
            }
            notes.push(format!("{} +${penalty}", leg.red_eye_label()));
            Some(*penalty)
        }
    }
}

fn is_fully_preferred(legs: &[Leg<'_>], prefs: &Preferences) -> bool {
    let mut segments = legs.iter().flat_map(|l| &l.itinerary.segments).peekable();
    segments.peek().is_some() && segments.all(|s| prefs.favors_carrier(&s.carrier))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::airport::AirportTier;
    use crate::money::Money;
    use crate::prefs::{Alliance, RedEyePolicy};
    use chrono::{NaiveDateTime, NaiveTime};

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap()
    }

    fn segment(
        from: &str,
        to: &str,
        depart: &str,
        arrive: &str,
        dur: u32,
        carrier: &str,
    ) -> Segment {
        Segment {
            from: from.into(),
            to: to.into(),
            depart: at(depart),
            arrive: at(arrive),
            duration_min: dur,
            carrier: carrier.into(),
            flight_number: format!("{carrier}1"),
        }
    }

    fn itin(
        origin: &str,
        dest: &str,
        legs: &[(&str, &str, &str, &str, u32, &str)],
        price: i64,
    ) -> Itinerary {
        let segments: Vec<Segment> = legs
            .iter()
            .map(|&(f, t, d, a, dur, c)| segment(f, t, d, a, dur, c))
            .collect();
        assert_eq!(segments.first().unwrap().from, origin);
        assert_eq!(segments.last().unwrap().to, dest);
        Itinerary {
            total_duration_min: segments.iter().map(|s| s.duration_min).sum(),
            airline_names: vec![],
            price: Money {
                amount: price,
                currency: "USD".into(),
            },
            source: "test".into(),
            booking_url: None,
            selected_url: None,
            segments,
        }
    }

    #[test]
    fn red_eye_detection() {
        let seg = |d, a| segment("JFK", "LAX", d, a, 300, "DL");
        assert!(is_red_eye(&seg("2026-12-10T21:30", "2026-12-11T05:40")));
        assert!(!is_red_eye(&seg("2026-12-10T13:00", "2026-12-10T16:00")));
        assert!(is_red_eye(&seg("2026-12-10T01:00", "2026-12-10T06:00")));
        assert!(!is_red_eye(&seg("2026-12-10T20:59", "2026-12-11T05:00")));
    }

    #[test]
    fn short_red_eye_excluded_by_default() {
        let it = itin(
            "JFK",
            "LAX",
            &[(
                "JFK",
                "LAX",
                "2026-12-10T22:00",
                "2026-12-11T01:00",
                300,
                "DL",
            )],
            300,
        );
        assert!(rank(vec![it], &Preferences::default()).is_empty());
    }

    #[test]
    fn long_red_eye_allowed_with_penalty() {
        let it = itin(
            "JFK",
            "LHR",
            &[(
                "JFK",
                "LHR",
                "2026-12-10T21:30",
                "2026-12-11T10:40",
                490,
                "DL",
            )],
            600,
        );
        let ranked = rank(vec![it], &Preferences::default());
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].cost.red_eye_cost, 150);
    }

    #[test]
    fn ewr_dropped_when_jfk_exists() {
        let leg = |from| {
            [(
                from,
                "LAX",
                "2026-12-10T09:00",
                "2026-12-10T14:00",
                300,
                "UA",
            )]
        };
        let ranked = rank(
            vec![
                itin("EWR", "LAX", &leg("EWR"), 100),
                itin("JFK", "LAX", &leg("JFK"), 300),
            ],
            &Preferences::default(),
        );
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].itinerary.origin(), "JFK");
    }

    #[test]
    fn ewr_kept_when_only_option() {
        let it = itin(
            "EWR",
            "LAX",
            &[(
                "EWR",
                "LAX",
                "2026-12-10T09:00",
                "2026-12-10T14:00",
                300,
                "UA",
            )],
            100,
        );
        let ranked = rank(vec![it], &Preferences::default());
        assert_eq!(ranked.len(), 1);
        assert!(ranked[0].cost.notes.iter().any(|n| n.contains("EWR")));
    }

    #[test]
    fn lga_penalty_and_delta_bonus() {
        let it = itin(
            "LGA",
            "ATL",
            &[(
                "LGA",
                "ATL",
                "2026-12-10T09:00",
                "2026-12-10T14:00",
                300,
                "DL",
            )],
            200,
        );
        let ranked = rank(vec![it], &Preferences::default());
        let cost = &ranked[0].cost;
        assert_eq!(cost.airport_cost, 25);
        assert_eq!(cost.airline_bonus, -40);
        assert_eq!(cost.effective, 385);
    }

    #[test]
    fn ordering_prefers_nonstop_delta_over_cheaper_connection() {
        let nonstop = itin(
            "JFK",
            "SEA",
            &[(
                "JFK",
                "SEA",
                "2026-12-10T09:00",
                "2026-12-10T15:00",
                360,
                "DL",
            )],
            219,
        );
        let connection = itin(
            "JFK",
            "SEA",
            &[
                (
                    "JFK",
                    "ORD",
                    "2026-12-10T07:00",
                    "2026-12-10T09:00",
                    180,
                    "B6",
                ),
                (
                    "ORD",
                    "SEA",
                    "2026-12-10T12:00",
                    "2026-12-10T15:00",
                    533,
                    "B6",
                ),
            ],
            184,
        );
        let ranked = rank(vec![connection, nonstop], &Preferences::default());
        assert_eq!(ranked[0].cost.effective, 419);
        assert_eq!(ranked[1].cost.effective, 694);
        assert_eq!(ranked[0].itinerary.price.amount, 219);
    }

    fn day_leg(
        from: &'static str,
        carrier: &'static str,
    ) -> [(
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        u32,
        &'static str,
    ); 1] {
        [(
            from,
            "LAX",
            "2026-12-10T09:00",
            "2026-12-10T14:00",
            300,
            carrier,
        )]
    }

    #[test]
    fn ewr_kept_when_jfk_option_fails_red_eye_filter() {
        let jfk = itin(
            "JFK",
            "LAX",
            &[(
                "JFK",
                "LAX",
                "2026-12-10T22:00",
                "2026-12-11T01:00",
                300,
                "DL",
            )],
            300,
        );
        let ewr = itin("EWR", "LAX", &day_leg("EWR", "UA"), 100);
        let ranked = rank(vec![jfk, ewr], &Preferences::default());
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].itinerary.origin(), "EWR");
        assert!(
            ranked[0]
                .cost
                .notes
                .iter()
                .any(|n| n.contains("Only option"))
        );
    }

    #[test]
    fn ewr_kept_when_jfk_option_uses_avoided_carrier() {
        let prefs = Preferences {
            avoided_airlines: vec!["NK".into()],
            ..Preferences::default()
        };
        let jfk = itin("JFK", "LAX", &day_leg("JFK", "NK"), 100);
        let ewr = itin("EWR", "LAX", &day_leg("EWR", "UA"), 200);
        let ranked = rank(vec![jfk, ewr], &prefs);
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].itinerary.origin(), "EWR");
    }

    #[test]
    fn max_stops_drops_longer_itineraries() {
        let prefs = Preferences {
            max_stops: Some(0),
            ..Preferences::default()
        };
        let one_stop = itin(
            "JFK",
            "SEA",
            &[
                (
                    "JFK",
                    "ORD",
                    "2026-12-10T07:00",
                    "2026-12-10T09:00",
                    180,
                    "UA",
                ),
                (
                    "ORD",
                    "SEA",
                    "2026-12-10T12:00",
                    "2026-12-10T15:00",
                    240,
                    "UA",
                ),
            ],
            100,
        );
        assert!(rank(vec![one_stop], &prefs).is_empty());
    }

    #[test]
    fn strict_drops_a_leg_that_lands_past_bedtime() {
        let late = || timed("JFK", "LAX", "2026-12-10T17:00", "2026-12-10T20:46", 406);
        assert_eq!(rank(vec![late()], &Preferences::default()).len(), 1);
        let strict = Preferences {
            strict: true,
            ..Preferences::default()
        };
        assert!(rank(vec![late()], &strict).is_empty());
        let on_time = timed("JFK", "LAX", "2026-12-10T08:00", "2026-12-10T11:20", 380);
        assert_eq!(rank(vec![on_time], &strict).len(), 1);
    }

    #[test]
    fn strict_drops_a_leg_outside_the_time_windows() {
        let early = || timed("JFK", "LAX", "2026-12-10T06:15", "2026-12-10T09:35", 380);
        assert_eq!(rank(vec![early()], &Preferences::default()).len(), 1);
        let strict = Preferences {
            strict: true,
            ..Preferences::default()
        };
        assert!(rank(vec![early()], &strict).is_empty());
        let free = Preferences {
            early_late_per_hour: 0,
            ..strict
        };
        assert_eq!(rank(vec![early()], &free).len(), 1);
    }

    #[test]
    fn strict_blocks_the_stop_fallback() {
        let nonstop_only = Preferences {
            max_stops: Some(0),
            ..Preferences::default()
        };
        let widened = without_stop_limit(&nonstop_only).unwrap();
        assert_eq!(widened.max_stops, None);
        let strict = Preferences {
            strict: true,
            ..nonstop_only
        };
        assert!(without_stop_limit(&strict).is_none());
        assert!(without_stop_limit(&Preferences::default()).is_none());
    }

    #[test]
    fn never_tier_drops_origin() {
        let mut prefs = Preferences::default();
        prefs.home.airports[1].tier = AirportTier::Never;
        let lga = itin("LGA", "LAX", &day_leg("LGA", "UA"), 100);
        assert!(rank(vec![lga], &prefs).is_empty());
    }

    #[test]
    fn alliance_member_earns_bonus() {
        let af = itin("JFK", "LAX", &day_leg("JFK", "AF"), 100);
        let ranked = rank(vec![af], &Preferences::default());
        assert_eq!(ranked[0].cost.airline_bonus, -40);
    }

    #[test]
    fn red_eye_allow_policy_has_no_penalty() {
        let prefs = Preferences {
            red_eye: RedEyePolicy::Allow,
            ..Preferences::default()
        };
        let it = itin(
            "JFK",
            "LAX",
            &[(
                "JFK",
                "LAX",
                "2026-12-10T22:00",
                "2026-12-11T01:00",
                300,
                "UA",
            )],
            300,
        );
        let ranked = rank(vec![it], &prefs);
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].cost.red_eye_cost, 0);
    }

    fn timed(from: &str, to: &str, depart: &str, arrive: &str, dur: u32) -> Itinerary {
        itin(from, to, &[(from, to, depart, arrive, dur, "UA")], 300)
    }

    #[test]
    fn on_time_arrival_on_the_west_coast_has_no_late_cost() {
        let it = timed("JFK", "LAX", "2026-12-10T08:00", "2026-12-10T11:20", 380);
        let cost = &rank(vec![it], &Preferences::default())[0].cost;
        assert_eq!(cost.late_cost, 0);
        assert!(!cost.notes.iter().any(|n| n.contains("past")));
    }

    #[test]
    fn late_outbound_is_charged_by_the_minute_in_home_time() {
        let it = timed("JFK", "LAX", "2026-12-10T17:00", "2026-12-10T20:46", 406);
        let cost = &rank(vec![it], &Preferences::default())[0].cost;
        assert_eq!(cost.late_cost, 166 * 75 / 60);
        assert_eq!(cost.effective, 300 + 406 * 40 / 60 + 166 * 75 / 60);
        assert!(
            cost.notes
                .contains(&"Lands 20:46 local (23:46 home), 2h46 past 21:00".to_string()),
            "{:?}",
            cost.notes
        );
    }

    #[test]
    fn late_return_into_jfk_uses_the_local_arrival() {
        let trip = crate::trip::TripOption {
            dates: crate::dates::DatePair {
                depart: "2026-12-10".parse().unwrap(),
                ret: Some("2026-12-17".parse().unwrap()),
            },
            outbound: timed("JFK", "LAX", "2026-12-10T08:00", "2026-12-10T11:20", 380),
            ret: Some(timed(
                "LAX",
                "JFK",
                "2026-12-17T14:00",
                "2026-12-17T22:30",
                330,
            )),
            price: Money {
                amount: 600,
                currency: "USD".into(),
            },
            booking_url: String::new(),
        };
        let cost = &crate::trip::rank_trips(vec![trip], &Preferences::default())[0].cost;
        assert_eq!(cost.late_cost, 90 * 75 / 60);
        assert!(
            cost.notes
                .contains(&"Return lands 22:30 home, 1h30 past 21:00".to_string()),
            "{:?}",
            cost.notes
        );
    }

    #[test]
    fn early_departure_costs_by_the_minute_with_a_note() {
        let it = timed("JFK", "LAX", "2026-12-10T06:15", "2026-12-10T09:35", 380);
        let cost = &rank(vec![it], &Preferences::default())[0].cost;
        assert_eq!(cost.times_cost, 45 * 50 / 60);
        assert_eq!(cost.effective, 300 + 380 * 40 / 60 + 45 * 50 / 60);
        assert!(
            cost.notes
                .contains(&"Departs 06:15, 45m before 07:00".to_string()),
            "{:?}",
            cost.notes
        );
        assert!(cost.adjustments().contains(&("times", 37)));
    }

    #[test]
    fn early_return_uses_the_return_window() {
        let mut prefs = Preferences::default();
        prefs.times.outbound.depart = crate::times::TimeWindow::default();
        let trip = crate::trip::TripOption {
            dates: crate::dates::DatePair {
                depart: "2026-12-10".parse().unwrap(),
                ret: Some("2026-12-17".parse().unwrap()),
            },
            outbound: timed("JFK", "LAX", "2026-12-10T05:00", "2026-12-10T08:20", 380),
            ret: Some(timed(
                "LAX",
                "JFK",
                "2026-12-17T06:00",
                "2026-12-17T14:30",
                330,
            )),
            price: Money {
                amount: 600,
                currency: "USD".into(),
            },
            booking_url: String::new(),
        };
        let cost =
            &crate::trip::rank_trips(vec![trip], &prefs.for_party(&crate::Passengers::adults(2)))
                [0]
            .cost;
        assert_eq!(cost.times_cost, 100);
        assert!(
            cost.notes
                .contains(&"Return departs 06:00, 1h before 07:00".to_string()),
            "{:?}",
            cost.notes
        );
    }

    #[test]
    fn allowed_red_eye_skips_the_bedtime_rule() {
        let prefs = Preferences {
            red_eye: RedEyePolicy::Allow,
            ..Preferences::default()
        };
        let it = timed("JFK", "SFO", "2026-12-10T21:00", "2026-12-11T00:30", 390);
        let cost = &rank(vec![it], &prefs)[0].cost;
        assert_eq!(cost.late_cost, 0);
    }

    #[test]
    fn arrival_after_midnight_counts_against_the_previous_night() {
        let it = timed("JFK", "SEA", "2026-12-10T20:00", "2026-12-10T22:00", 300);
        let cost = &rank(vec![it], &Preferences::default())[0].cost;
        assert_eq!(cost.late_cost, 240 * 75 / 60);
    }

    #[test]
    fn legs_that_never_touch_home_skip_the_bedtime_rule() {
        let it = timed("BOS", "LAX", "2026-12-10T17:00", "2026-12-10T20:46", 406);
        let cost = &rank(vec![it], &Preferences::default())[0].cost;
        assert_eq!(cost.late_cost, 0);
    }

    #[test]
    fn bedtime_fields_default_when_missing_from_saved_preferences() {
        let mut saved = serde_json::to_value(Preferences::default()).unwrap();
        let object = saved.as_object_mut().unwrap();
        for key in ["bedtime", "bedtime_buffer_minutes", "late_arrival_per_hour"] {
            object.remove(key);
        }
        object.insert("stop_penalty".into(), serde_json::json!(99));
        let prefs: Preferences = serde_json::from_value(saved).unwrap();
        assert_eq!(prefs.stop_penalty, 99);
        assert_eq!(prefs.bedtime, NaiveTime::from_hms_opt(23, 0, 0).unwrap());
        assert_eq!(prefs.bedtime_buffer_minutes, 120);
        assert_eq!(prefs.late_arrival_per_hour, 75);
        let text = serde_json::to_value(&prefs).unwrap();
        assert_eq!(text["bedtime"], "23:00");
    }

    #[test]
    fn reason_names_the_largest_adjustments() {
        let cost = CostBreakdown {
            price: 500,
            time_cost: 440,
            stop_cost: 75,
            airport_cost: 0,
            red_eye_cost: 0,
            airline_bonus: -40,
            late_cost: 207,
            times_cost: 0,
            effective: 1182,
            notes: vec![],
        };
        assert_eq!(cost.reason(), "time +$440 · late arrival +$207");
        let plain = CostBreakdown {
            time_cost: 0,
            stop_cost: 0,
            airline_bonus: 0,
            late_cost: 0,
            ..cost
        };
        assert_eq!(plain.reason(), "no adjustments");
    }

    #[test]
    fn defaults_match_spec() {
        let p = Preferences::default();
        assert_eq!(p.home.name, "New York");
        let tiers: Vec<_> = p
            .home
            .airports
            .iter()
            .map(|a| (a.code.as_str(), a.tier.clone()))
            .collect();
        assert_eq!(
            tiers,
            vec![
                ("JFK", AirportTier::Preferred),
                ("LGA", AirportTier::Acceptable { penalty: 25 }),
                ("EWR", AirportTier::LastResort),
            ]
        );
        assert_eq!(p.currency, "USD");
        assert_eq!(p.time_value_per_hour, 40);
        assert_eq!(p.stop_penalty, 75);
        assert_eq!(p.max_stops, None);
        assert_eq!(p.preferred_airlines, vec!["DL", "B6"]);
        assert_eq!(p.preferred_alliances, vec![Alliance::SkyTeam]);
        assert_eq!(p.airline_bonus, 40);
        assert!(p.avoided_airlines.is_empty());
        assert_eq!(p.bedtime, NaiveTime::from_hms_opt(23, 0, 0).unwrap());
        assert_eq!(p.bedtime_buffer_minutes, 120);
        assert_eq!(p.late_arrival_per_hour, 75);
        assert_eq!(
            p.red_eye,
            RedEyePolicy::ExcludeUnlessLong {
                min_hours: 8,
                penalty: 150
            }
        );
    }
}
