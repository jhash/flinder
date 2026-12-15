use flinder_core::{DatePair, PriceLevel};
use flinder_store::{Observation, Trip};

use crate::search::PairResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertRule {
    BelowTarget,
    BelowTypical,
    DropPct,
}

impl AlertRule {
    pub fn key(&self) -> &'static str {
        match self {
            AlertRule::BelowTarget => "below_target",
            AlertRule::BelowTypical => "below_typical",
            AlertRule::DropPct => "drop_pct",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AlertEvent {
    pub trip_id: i64,
    pub trip_name: String,
    pub rule: AlertRule,
    pub dates: DatePair,
    pub price: i64,
    pub previous: Option<i64>,
}

impl AlertEvent {
    pub fn rule_text(&self) -> String {
        match (self.rule, self.previous) {
            (AlertRule::BelowTarget, _) => "below target".to_string(),
            (AlertRule::BelowTypical, _) => "below typical".to_string(),
            (AlertRule::DropPct, Some(previous)) => format!("down from ${previous}"),
            (AlertRule::DropPct, None) => "price drop".to_string(),
        }
    }
}

pub fn evaluate(
    trip: &Trip,
    latest: &PairResult,
    previous: Option<&Observation>,
) -> Vec<AlertEvent> {
    let Some(best) = latest.ranked.first() else {
        return Vec::new();
    };
    let price = best.itinerary.price.amount;
    let previous_price = previous
        .and_then(|o| o.best.as_ref())
        .map(|b| b.itinerary.price.amount);
    let event = |rule| AlertEvent {
        trip_id: trip.id,
        trip_name: trip.name.clone(),
        rule,
        dates: latest.dates,
        price,
        previous: previous_price,
    };

    let mut events = Vec::new();
    if trip.target_price.is_some_and(|target| price <= target) {
        events.push(event(AlertRule::BelowTarget));
    }
    let is_low = latest
        .insight
        .as_ref()
        .and_then(|i| i.level(price))
        .is_some_and(|level| level == PriceLevel::Low);
    if trip.alert_below_typical && is_low {
        events.push(event(AlertRule::BelowTypical));
    }
    let dropped = match (trip.alert_drop_pct, previous_price) {
        (Some(pct), Some(prev)) => prev > 0 && (prev - price) * 100 >= prev * i64::from(pct),
        _ => false,
    };
    if dropped {
        events.push(event(AlertRule::DropPct));
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::PairResult;
    use crate::testing::{insight, itinerary, pair};
    use chrono::Utc;
    use flinder_core::{Cabin, DateSpec, Preferences, PriceInsight, Ranked, TripDates, rank};

    fn trip(target: Option<i64>, below_typical: bool, drop: Option<u8>) -> Trip {
        Trip {
            times: Default::default(),
            id: 1,
            name: "T".into(),
            origin: "JFK".into(),
            destination: "LAX".into(),
            dates: TripDates {
                depart: DateSpec::Exact("2030-03-10".parse().unwrap()),
                ret: None,
                min_nights: None,
            },
            cabin: Cabin::Economy,
            passengers: flinder_core::Passengers::adults(1),
            target_price: target,
            alert_below_typical: below_typical,
            alert_drop_pct: drop,
            max_stops: None,
            active: true,
            created_at: Utc::now(),
        }
    }

    fn ranked(price: i64) -> Vec<Ranked> {
        rank(
            vec![itinerary("JFK", "LAX", price)],
            &Preferences::default(),
        )
    }

    fn result(price: i64, insight: Option<PriceInsight>) -> PairResult {
        PairResult {
            dates: pair("2030-03-10", None),
            ranked: ranked(price),
            cheapest: Some(price),
            insight,
            error: None,
            google_url: None,
        }
    }

    fn previous(price: i64) -> Observation {
        Observation {
            trip_id: 1,
            run_id: 1,
            observed_at: Utc::now(),
            dates: pair("2030-03-10", None),
            cheapest_price: Some(price),
            best: ranked(price).into_iter().next(),
            typical_low: None,
            typical_high: None,
            source: "google".into(),
            error: None,
        }
    }

    fn rules(events: &[AlertEvent]) -> Vec<AlertRule> {
        events.iter().map(|e| e.rule).collect()
    }

    #[test]
    fn below_target_is_inclusive() {
        let t = trip(Some(300), false, None);
        assert_eq!(
            rules(&evaluate(&t, &result(300, None), None)),
            vec![AlertRule::BelowTarget]
        );
        assert!(evaluate(&t, &result(301, None), None).is_empty());
    }

    #[test]
    fn below_typical_needs_flag_and_low_level() {
        let mut band = insight(200);
        band.typical_low = Some(200);
        let on = trip(None, true, None);
        let off = trip(None, false, None);
        assert_eq!(
            rules(&evaluate(&on, &result(150, Some(band.clone())), None)),
            vec![AlertRule::BelowTypical]
        );
        assert!(evaluate(&on, &result(250, Some(band.clone())), None).is_empty());
        assert!(evaluate(&off, &result(150, Some(band)), None).is_empty());
        assert!(evaluate(&on, &result(150, None), None).is_empty());
    }

    #[test]
    fn drop_pct_compares_to_previous_best() {
        let t = trip(None, false, Some(10));
        let events = evaluate(&t, &result(270, None), Some(&previous(300)));
        assert_eq!(rules(&events), vec![AlertRule::DropPct]);
        assert_eq!(events[0].previous, Some(300));
        assert!(evaluate(&t, &result(271, None), Some(&previous(300))).is_empty());
        assert!(evaluate(&t, &result(100, None), None).is_empty());
    }

    #[test]
    fn errored_or_empty_result_yields_nothing() {
        let t = trip(Some(1000), true, Some(1));
        let mut r = result(100, None);
        r.ranked.clear();
        r.error = Some("boom".into());
        assert!(evaluate(&t, &r, Some(&previous(300))).is_empty());
    }

    #[test]
    fn event_carries_trip_and_dates() {
        let t = trip(Some(500), false, None);
        let events = evaluate(&t, &result(400, None), None);
        assert_eq!(events[0].trip_id, 1);
        assert_eq!(events[0].trip_name, "T");
        assert_eq!(events[0].price, 400);
        assert_eq!(events[0].dates, pair("2030-03-10", None));
    }
}
