use anyhow::{Context, Result, bail};
use chrono::NaiveTime;
use serde::{Deserialize, Serialize};

use crate::itinerary::Itinerary;
use crate::rank::Ranked;
use crate::trip::RankedTrip;

const CLOSEST_KEPT: usize = 3;
const MINUTES_PER_DAY: i64 = 24 * 60;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TimeWindow {
    pub after: Option<NaiveTime>,
    pub before: Option<NaiveTime>,
}

impl TryFrom<String> for TimeWindow {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        TimeWindow::parse(&text).map_err(|e| e.to_string())
    }
}

impl From<TimeWindow> for String {
    fn from(window: TimeWindow) -> String {
        window.text()
    }
}

impl TimeWindow {
    pub fn parse(text: &str) -> Result<TimeWindow> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(TimeWindow::default());
        }
        let (after, before) = text.split_once('-').with_context(|| {
            format!("expected a window like 12:00-, -18:00 or 08:00-20:00, got {text:?}")
        })?;
        let window = TimeWindow {
            after: parse_bound(after)?,
            before: parse_bound(before)?,
        };
        window.check()?;
        Ok(window)
    }

    pub fn check(&self) -> Result<()> {
        if let (Some(after), Some(before)) = (self.after, self.before)
            && after >= before
        {
            bail!(
                "a window must end after it starts; overnight windows like {} are not supported",
                self.text()
            );
        }
        Ok(())
    }

    pub fn text(&self) -> String {
        if self.is_empty() {
            return String::new();
        }
        format!(
            "{}-{}",
            clock_or_blank(self.after),
            clock_or_blank(self.before)
        )
    }

    pub fn is_empty(&self) -> bool {
        self.after.is_none() && self.before.is_none()
    }

    pub fn minutes_outside(&self, at: NaiveTime) -> i64 {
        if let Some(after) = self.after
            && at < after
        {
            return (after - at).num_minutes();
        }
        if let Some(before) = self.before
            && at > before
        {
            return (at - before).num_minutes();
        }
        0
    }

    fn minutes_outside_days_later(&self, at: NaiveTime, days_later: i64) -> i64 {
        if days_later <= 0 {
            return self.minutes_outside(at);
        }
        self.before.map_or(0, |before| {
            days_later * MINUTES_PER_DAY + (at - before).num_minutes()
        })
    }

    fn miss(&self, verb: &str, at: NaiveTime, days_later: i64) -> Option<Miss> {
        let minutes = self.minutes_outside_days_later(at, days_later);
        if minutes == 0 {
            return None;
        }
        let (side, bound) = match (self.after, self.before) {
            (Some(after), _) if days_later <= 0 && at < after => ("before", after),
            (_, Some(before)) => ("after", before),
            _ => return None,
        };
        Some(Miss {
            minutes,
            text: format!(
                "{verb} {}{}, {} {side} {}",
                clock(at),
                day_offset_text(days_later),
                span_text(minutes),
                clock(bound)
            ),
        })
    }
}

pub(crate) struct Miss {
    pub minutes: i64,
    pub text: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LegTimes {
    #[serde(default)]
    pub depart: TimeWindow,
    #[serde(default)]
    pub arrive: TimeWindow,
}

impl LegTimes {
    pub fn is_empty(&self) -> bool {
        self.depart.is_empty() && self.arrive.is_empty()
    }

    pub fn distance(&self, it: &Itinerary) -> i64 {
        self.misses(it).iter().map(|m| m.minutes).sum()
    }

    pub(crate) fn misses(&self, it: &Itinerary) -> Vec<Miss> {
        let (Some(first), Some(last)) = (it.segments.first(), it.segments.last()) else {
            return Vec::new();
        };
        let days_later = (last.arrive.date() - first.depart.date()).num_days();
        [
            self.depart.miss("departs", first.depart.time(), 0),
            self.arrive.miss("arrives", last.arrive.time(), days_later),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn outside_note(&self, it: &Itinerary) -> String {
        let misses: Vec<String> = self.misses(it).into_iter().map(|m| m.text).collect();
        format!("Outside your times: {}", misses.join("; "))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TripTimes {
    #[serde(default)]
    pub outbound: LegTimes,
    #[serde(default)]
    pub ret: LegTimes,
}

impl TripTimes {
    pub fn is_empty(&self) -> bool {
        self.outbound.is_empty() && self.ret.is_empty()
    }

    pub fn windows(&self) -> [&TimeWindow; 4] {
        [
            &self.outbound.depart,
            &self.outbound.arrive,
            &self.ret.depart,
            &self.ret.arrive,
        ]
    }
}

pub fn apply_hard_window(ranked: Vec<Ranked>, window: &LegTimes) -> (Vec<Ranked>, bool) {
    keep_within(
        ranked,
        window,
        |r| Some(&r.itinerary),
        |r| r.cost.effective,
        |r, note| r.cost.notes.push(note),
    )
}

pub fn apply_return_window(trips: Vec<RankedTrip>, window: &LegTimes) -> (Vec<RankedTrip>, bool) {
    keep_within(
        trips,
        window,
        |r| r.trip.ret.as_ref(),
        |r| r.cost.effective,
        |r, note| r.cost.notes.push(note),
    )
}

fn keep_within<T>(
    options: Vec<T>,
    window: &LegTimes,
    leg: impl Fn(&T) -> Option<&Itinerary>,
    effective: impl Fn(&T) -> i64,
    add_note: impl Fn(&mut T, String),
) -> (Vec<T>, bool) {
    if window.is_empty() || options.is_empty() {
        return (options, false);
    }
    let distance = |option: &T| leg(option).map_or(0, |it| window.distance(it));
    if options.iter().any(|o| distance(o) == 0) {
        let fitting = options.into_iter().filter(|o| distance(o) == 0).collect();
        return (fitting, false);
    }
    let mut closest = options;
    closest.sort_by_key(|o| (distance(o), effective(o)));
    closest.truncate(CLOSEST_KEPT);
    for option in &mut closest {
        if let Some(note) = leg(option).map(|it| window.outside_note(it)) {
            add_note(option, note);
        }
    }
    (closest, true)
}

fn parse_bound(text: &str) -> Result<Option<NaiveTime>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    NaiveTime::parse_from_str(text, "%H:%M")
        .map(Some)
        .with_context(|| format!("times must be HH:MM, got {text:?}"))
}

fn clock(at: NaiveTime) -> String {
    at.format("%H:%M").to_string()
}

fn day_offset_text(days_later: i64) -> String {
    match days_later {
        ..=0 => String::new(),
        1 => " next day".into(),
        n => format!(" {n} days later"),
    }
}

fn clock_or_blank(at: Option<NaiveTime>) -> String {
    at.map(clock).unwrap_or_default()
}

pub(crate) fn span_text(minutes: i64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, mins) => format!("{mins}m"),
        (hours, 0) => format!("{hours}h"),
        (hours, mins) => format!("{hours}h{mins:02}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::itinerary::Segment;
    use crate::money::Money;
    use crate::rank::CostBreakdown;
    use chrono::NaiveDateTime;

    fn t(text: &str) -> NaiveTime {
        NaiveTime::parse_from_str(text, "%H:%M").unwrap()
    }

    fn flight(depart: &str, arrive: &str, price: i64) -> Itinerary {
        let at = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap();
        Itinerary {
            segments: vec![Segment {
                from: "JFK".into(),
                to: "LAX".into(),
                depart: at(&format!("2026-12-10T{depart}")),
                arrive: at(&format!("2026-12-10T{arrive}")),
                duration_min: 300,
                carrier: "UA".into(),
                flight_number: "UA1".into(),
            }],
            airline_names: vec![],
            price: Money {
                amount: price,
                currency: "USD".into(),
            },
            total_duration_min: 300,
            source: "test".into(),
            booking_url: None,
            selected_url: None,
        }
    }

    fn ranked(depart: &str, effective: i64) -> Ranked {
        Ranked {
            itinerary: flight(depart, "23:00", effective),
            cost: CostBreakdown {
                price: effective,
                time_cost: 0,
                stop_cost: 0,
                airport_cost: 0,
                red_eye_cost: 0,
                airline_bonus: 0,
                late_cost: 0,
                times_cost: 0,
                effective,
                notes: vec![],
            },
        }
    }

    fn after(text: &str) -> LegTimes {
        LegTimes {
            depart: TimeWindow::parse(text).unwrap(),
            ..LegTimes::default()
        }
    }

    #[test]
    fn windows_parse_either_bound_or_both() {
        assert_eq!(
            TimeWindow::parse("12:00-").unwrap(),
            TimeWindow {
                after: Some(t("12:00")),
                before: None
            }
        );
        assert_eq!(
            TimeWindow::parse("-18:00").unwrap(),
            TimeWindow {
                after: None,
                before: Some(t("18:00"))
            }
        );
        let both = TimeWindow::parse("08:00-20:00").unwrap();
        assert_eq!(
            (both.after, both.before),
            (Some(t("08:00")), Some(t("20:00")))
        );
        assert!(TimeWindow::parse("").unwrap().is_empty());
        assert!(TimeWindow::parse("-").unwrap().is_empty());
        for text in ["12:00-", "-18:00", "08:00-20:00", ""] {
            assert_eq!(TimeWindow::parse(text).unwrap().text(), text);
        }
    }

    #[test]
    fn overnight_and_malformed_windows_are_rejected() {
        let overnight = TimeWindow::parse("22:00-06:00").unwrap_err().to_string();
        assert!(overnight.contains("overnight"), "{overnight}");
        assert!(TimeWindow::parse("12:00-12:00").is_err());
        assert!(TimeWindow::parse("noon").is_err());
        assert!(TimeWindow::parse("25:00-").is_err());
    }

    #[test]
    fn windows_serialize_as_text() {
        let times = TripTimes {
            ret: after("12:00-"),
            ..TripTimes::default()
        };
        let json = serde_json::to_value(times).unwrap();
        assert_eq!(json["ret"]["depart"], "12:00-");
        let parsed: TripTimes =
            serde_json::from_value(serde_json::json!({"outbound": {"depart": "-09:00"}})).unwrap();
        assert_eq!(parsed.outbound.depart.before, Some(t("09:00")));
        assert!(parsed.ret.is_empty());
        assert!(
            serde_json::from_value::<TripTimes>(serde_json::json!({}))
                .unwrap()
                .is_empty()
        );
        assert!(
            serde_json::from_value::<TripTimes>(
                serde_json::json!({"ret": {"arrive": "20:00-08:00"}})
            )
            .is_err()
        );
    }

    #[test]
    fn minutes_outside_measures_early_and_late() {
        let window = TimeWindow::parse("08:00-20:00").unwrap();
        assert_eq!(window.minutes_outside(t("06:30")), 90);
        assert_eq!(window.minutes_outside(t("12:00")), 0);
        assert_eq!(window.minutes_outside(t("20:00")), 0);
        assert_eq!(window.minutes_outside(t("21:15")), 75);
    }

    #[test]
    fn distance_sums_depart_and_arrive() {
        let window = LegTimes {
            depart: TimeWindow::parse("08:00-").unwrap(),
            arrive: TimeWindow::parse("-18:00").unwrap(),
        };
        assert_eq!(window.distance(&flight("07:00", "19:30", 100)), 60 + 90);
        assert_eq!(window.distance(&flight("09:00", "17:00", 100)), 0);
        assert_eq!(
            LegTimes::default().distance(&flight("01:00", "23:59", 1)),
            0
        );
    }

    fn red_eye(depart: &str, arrive: &str) -> Itinerary {
        let at = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap();
        let mut it = flight("20:36", "23:00", 300);
        it.segments[0].depart = at(depart);
        it.segments[0].arrive = at(arrive);
        it
    }

    #[test]
    fn a_next_day_arrival_misses_a_same_day_arrival_bound() {
        let by_nine = LegTimes {
            arrive: TimeWindow::parse("-21:00").unwrap(),
            ..LegTimes::default()
        };
        let overnight = red_eye("2027-04-29T20:36", "2027-04-30T05:00");
        assert_eq!(by_nine.distance(&overnight), 8 * 60);
        assert_eq!(
            by_nine.outside_note(&overnight),
            "Outside your times: arrives 05:00 next day, 8h after 21:00"
        );
        let same_day = red_eye("2027-04-29T06:00", "2027-04-29T14:00");
        assert_eq!(by_nine.distance(&same_day), 0);
    }

    #[test]
    fn a_next_day_arrival_satisfies_an_arrive_after_bound() {
        let after_noon = LegTimes {
            arrive: TimeWindow::parse("12:00-").unwrap(),
            ..LegTimes::default()
        };
        let overnight = red_eye("2027-04-29T20:36", "2027-04-30T05:00");
        assert_eq!(after_noon.distance(&overnight), 0);
    }

    #[test]
    fn hard_window_drops_red_eyes_landing_the_next_day() {
        let by_nine = LegTimes {
            arrive: TimeWindow::parse("-21:00").unwrap(),
            ..LegTimes::default()
        };
        let mut late = ranked("06:00", 100);
        late.itinerary = red_eye("2027-04-29T20:36", "2027-04-30T05:00");
        let mut early = ranked("06:00", 300);
        early.itinerary = red_eye("2027-04-29T08:00", "2027-04-29T16:30");
        let (kept, fell_back) = apply_hard_window(vec![late, early], &by_nine);
        assert!(!fell_back);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].cost.effective, 300);
    }

    #[test]
    fn hard_window_keeps_only_fitting_options() {
        let options = vec![
            ranked("06:00", 100),
            ranked("13:00", 300),
            ranked("15:00", 200),
        ];
        let (kept, fell_back) = apply_hard_window(options, &after("12:00-"));
        assert!(!fell_back);
        let departs: Vec<String> = kept.iter().map(|r| r.itinerary.times_text()).collect();
        assert_eq!(kept.len(), 2, "{departs:?}");
        assert!(kept.iter().all(|r| r.cost.notes.is_empty()));
    }

    #[test]
    fn hard_window_falls_back_to_the_closest_three() {
        let options = vec![
            ranked("06:00", 100),
            ranked("10:00", 500),
            ranked("11:00", 900),
            ranked("11:00", 400),
            ranked("09:00", 50),
        ];
        let (kept, fell_back) = apply_hard_window(options, &after("12:00-"));
        assert!(fell_back);
        let order: Vec<i64> = kept.iter().map(|r| r.cost.effective).collect();
        assert_eq!(order, vec![400, 900, 500]);
        assert_eq!(
            kept[0].cost.notes,
            vec!["Outside your times: departs 11:00, 1h before 12:00".to_string()]
        );
    }

    #[test]
    fn empty_window_or_input_changes_nothing() {
        let options = vec![ranked("06:00", 100)];
        let (kept, fell_back) = apply_hard_window(options.clone(), &LegTimes::default());
        assert_eq!((kept, fell_back), (options, false));
        assert_eq!(apply_hard_window(vec![], &after("12:00-")), (vec![], false));
    }

    #[test]
    fn return_window_filters_trips_by_their_return_leg() {
        let trip = |ret_depart: &str, effective: i64| {
            let leg = ranked("13:00", effective);
            RankedTrip {
                trip: crate::trip::TripOption {
                    dates: crate::dates::DatePair {
                        depart: "2026-12-10".parse().unwrap(),
                        ret: Some("2026-12-17".parse().unwrap()),
                    },
                    outbound: leg.itinerary.clone(),
                    ret: Some(flight(ret_depart, "23:00", effective)),
                    price: leg.itinerary.price.clone(),
                    booking_url: String::new(),
                },
                cost: leg.cost,
            }
        };
        let (kept, fell_back) = apply_return_window(
            vec![trip("06:00", 100), trip("14:00", 300)],
            &after("12:00-"),
        );
        assert!(!fell_back);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].cost.effective, 300);
        let (kept, fell_back) = apply_return_window(vec![trip("06:00", 100)], &after("12:00-"));
        assert!(fell_back);
        assert_eq!(
            kept[0].cost.notes,
            vec!["Outside your times: departs 06:00, 6h before 12:00".to_string()]
        );
    }

    #[test]
    fn spans_read_in_hours_and_minutes() {
        assert_eq!(span_text(60), "1h");
        assert_eq!(span_text(90), "1h30");
        assert_eq!(span_text(45), "45m");
    }
}
