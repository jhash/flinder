use anyhow::{Context, Result, bail};
use chrono::{Days, Local, Months, NaiveDate};
use serde::{Deserialize, Serialize};

pub const MAX_SPAN_DAYS: i64 = 366;
pub const MAX_PLUS_MINUS: u16 = 30;
pub const MAX_NIGHTS: u16 = 60;
const MONTHS_AHEAD: u32 = 24;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "DateSpecRepr", into = "DateSpecRepr")]
pub enum DateSpec {
    Exact(NaiveDate),
    Range { from: NaiveDate, to: NaiveDate },
    Around { date: NaiveDate, plus_minus: u16 },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum DateSpecRepr {
    Exact { date: NaiveDate },
    Range { from: NaiveDate, to: NaiveDate },
    Around { date: NaiveDate, plus_minus: u16 },
}

impl TryFrom<DateSpecRepr> for DateSpec {
    type Error = String;

    fn try_from(repr: DateSpecRepr) -> Result<Self, String> {
        let spec = match repr {
            DateSpecRepr::Exact { date } => DateSpec::Exact(date),
            DateSpecRepr::Range { from, to } => DateSpec::Range { from, to },
            DateSpecRepr::Around { date, plus_minus } => DateSpec::Around { date, plus_minus },
        };
        spec.check_shape().map_err(|e| e.to_string())?;
        Ok(spec)
    }
}

impl From<DateSpec> for DateSpecRepr {
    fn from(spec: DateSpec) -> Self {
        match spec {
            DateSpec::Exact(date) => DateSpecRepr::Exact { date },
            DateSpec::Range { from, to } => DateSpecRepr::Range { from, to },
            DateSpec::Around { date, plus_minus } => DateSpecRepr::Around { date, plus_minus },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "ReturnSpecRepr", into = "ReturnSpecRepr")]
pub enum ReturnSpec {
    Dates(DateSpec),
    Length { min_nights: u16, max_nights: u16 },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ReturnSpecRepr {
    Dates { spec: DateSpec },
    Length { min_nights: u16, max_nights: u16 },
}

impl TryFrom<ReturnSpecRepr> for ReturnSpec {
    type Error = String;

    fn try_from(repr: ReturnSpecRepr) -> Result<Self, String> {
        let spec = match repr {
            ReturnSpecRepr::Dates { spec } => ReturnSpec::Dates(spec),
            ReturnSpecRepr::Length {
                min_nights,
                max_nights,
            } => ReturnSpec::Length {
                min_nights,
                max_nights,
            },
        };
        spec.check_shape().map_err(|e| e.to_string())?;
        Ok(spec)
    }
}

impl From<ReturnSpec> for ReturnSpecRepr {
    fn from(spec: ReturnSpec) -> Self {
        match spec {
            ReturnSpec::Dates(spec) => ReturnSpecRepr::Dates { spec },
            ReturnSpec::Length {
                min_nights,
                max_nights,
            } => ReturnSpecRepr::Length {
                min_nights,
                max_nights,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TripDates {
    pub depart: DateSpec,
    pub ret: Option<ReturnSpec>,
    #[serde(default)]
    pub min_nights: Option<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DatePair {
    pub depart: NaiveDate,
    pub ret: Option<NaiveDate>,
}

impl DateSpec {
    pub fn days(&self) -> Vec<NaiveDate> {
        self.days_from(NaiveDate::MIN).collect()
    }

    pub fn days_from(&self, earliest: NaiveDate) -> impl Iterator<Item = NaiveDate> + use<> {
        let (first, last) = self.saturating_bounds();
        std::iter::successors(Some(first.max(earliest)), NaiveDate::succ_opt)
            .take_while(move |day| *day <= last)
    }

    pub fn contains(&self, day: NaiveDate) -> bool {
        match self {
            DateSpec::Exact(date) => *date == day,
            DateSpec::Range { from, to } => (*from..=*to).contains(&day),
            DateSpec::Around { date, plus_minus } => {
                (day - *date).num_days().abs() <= i64::from(*plus_minus)
            }
        }
    }

    pub fn check_shape(&self) -> Result<()> {
        match self {
            DateSpec::Exact(_) => {}
            DateSpec::Range { from, to } => {
                if from > to {
                    bail!("range start {from} is after end {to}");
                }
                let span = (*to - *from).num_days();
                if span > MAX_SPAN_DAYS {
                    bail!("date range spans {span} days; the limit is {MAX_SPAN_DAYS}");
                }
            }
            DateSpec::Around { date, plus_minus } => {
                if *plus_minus > MAX_PLUS_MINUS {
                    bail!("±{plus_minus} days is too wide; the limit is ±{MAX_PLUS_MINUS}");
                }
                let spread = Days::new(u64::from(*plus_minus));
                if date.checked_sub_days(spread).is_none()
                    || date.checked_add_days(spread).is_none()
                {
                    bail!("{date}~{plus_minus} runs past the supported calendar");
                }
            }
        }
        Ok(())
    }

    fn check_window(&self, today: NaiveDate) -> Result<()> {
        let (earliest, latest) = searchable_window(today);
        for date in self.anchor_dates() {
            if date < earliest || date > latest {
                bail!("{date} is outside the searchable window {earliest} to {latest}");
            }
        }
        Ok(())
    }

    fn anchor_dates(&self) -> Vec<NaiveDate> {
        match self {
            DateSpec::Exact(date) | DateSpec::Around { date, .. } => vec![*date],
            DateSpec::Range { from, to } => vec![*from, *to],
        }
    }

    fn saturating_bounds(&self) -> (NaiveDate, NaiveDate) {
        match self {
            DateSpec::Exact(date) => (*date, *date),
            DateSpec::Range { from, to } => (*from, *to),
            DateSpec::Around { date, plus_minus } => {
                let spread = Days::new(u64::from(*plus_minus));
                (
                    date.checked_sub_days(spread).unwrap_or(NaiveDate::MIN),
                    date.checked_add_days(spread).unwrap_or(NaiveDate::MAX),
                )
            }
        }
    }
}

impl ReturnSpec {
    pub fn check_shape(&self) -> Result<()> {
        match self {
            ReturnSpec::Dates(spec) => spec.check_shape(),
            ReturnSpec::Length {
                min_nights,
                max_nights,
            } => check_nights(*min_nights, *max_nights),
        }
    }

    fn days_after(&self, depart: NaiveDate) -> Box<dyn Iterator<Item = NaiveDate>> {
        match self {
            ReturnSpec::Dates(spec) => Box::new(spec.days_from(depart)),
            ReturnSpec::Length {
                min_nights,
                max_nights,
            } => Box::new(
                (*min_nights..=*max_nights)
                    .map_while(move |nights| depart.checked_add_days(Days::new(u64::from(nights)))),
            ),
        }
    }
}

impl TripDates {
    pub fn expand(&self, cap: usize) -> Vec<DatePair> {
        self.expand_from(Local::now().date_naive(), cap)
    }

    pub fn validate(&self, today: NaiveDate) -> Result<()> {
        self.depart.check_shape()?;
        self.depart.check_window(today)?;
        if let Some(ret) = &self.ret {
            ret.check_shape()?;
            if let ReturnSpec::Dates(spec) = ret {
                spec.check_window(today)?;
            }
        }
        self.check_min_nights()
    }

    fn check_min_nights(&self) -> Result<()> {
        let Some(min) = self.min_nights else {
            return Ok(());
        };
        check_nights(min, min.max(1))?;
        match &self.ret {
            None => bail!("min nights needs a return"),
            Some(ReturnSpec::Length { max_nights, .. }) if min > *max_nights => {
                bail!("min nights {min} is more than the {max_nights} night maximum")
            }
            _ => Ok(()),
        }
    }

    fn long_enough(&self, pair: &DatePair) -> bool {
        match (self.min_nights, pair.ret) {
            (Some(min), Some(ret)) => (ret - pair.depart).num_days() >= i64::from(min),
            _ => true,
        }
    }

    pub fn accepts(&self, pair: &DatePair) -> bool {
        if !self.depart.contains(pair.depart) || !self.long_enough(pair) {
            return false;
        }
        match (&self.ret, pair.ret) {
            (None, None) => true,
            (Some(ReturnSpec::Dates(spec)), Some(ret)) => spec.contains(ret),
            (
                Some(ReturnSpec::Length {
                    min_nights,
                    max_nights,
                }),
                Some(ret),
            ) => {
                let nights = (ret - pair.depart).num_days();
                (i64::from(*min_nights)..=i64::from(*max_nights)).contains(&nights)
            }
            _ => false,
        }
    }

    fn expand_from(&self, today: NaiveDate, cap: usize) -> Vec<DatePair> {
        let pairs = self.depart.days_from(today).flat_map(|depart| {
            let returns: Box<dyn Iterator<Item = Option<NaiveDate>>> = match &self.ret {
                None => Box::new(std::iter::once(None)),
                Some(ret) => Box::new(ret.days_after(depart).map(Some)),
            };
            returns.map(move |ret| DatePair { depart, ret })
        });
        let mut expanded: Vec<DatePair> = Vec::new();
        for pair in pairs {
            if expanded.len() >= cap {
                break;
            }
            if self.long_enough(&pair) && expanded.last() != Some(&pair) {
                expanded.push(pair);
            }
        }
        expanded
    }
}

pub fn searchable_window(today: NaiveDate) -> (NaiveDate, NaiveDate) {
    let earliest = today.checked_sub_days(Days::new(1)).unwrap_or(today);
    let latest = today
        .checked_add_months(Months::new(MONTHS_AHEAD))
        .unwrap_or(NaiveDate::MAX);
    (earliest, latest)
}

fn check_nights(min: u16, max: u16) -> Result<()> {
    if min == 0 {
        bail!("nights must be at least 1");
    }
    if max > MAX_NIGHTS {
        bail!("{max} nights is too long; the limit is {MAX_NIGHTS}");
    }
    if min > max {
        bail!("nights range {min}-{max} is backwards");
    }
    Ok(())
}

pub fn parse_date_spec(text: &str) -> Result<DateSpec> {
    parse_date_spec_on(text, Local::now().date_naive())
}

pub fn parse_date_spec_on(text: &str, today: NaiveDate) -> Result<DateSpec> {
    let spec = parse_date_spec_shape(text)?;
    spec.check_shape()?;
    spec.check_window(today)?;
    Ok(spec)
}

fn parse_date_spec_shape(text: &str) -> Result<DateSpec> {
    if let Some((from, to)) = text.split_once("..") {
        return Ok(DateSpec::Range {
            from: parse_day(from)?,
            to: parse_day(to)?,
        });
    }
    if let Some((date, spread)) = text.split_once('~') {
        let plus_minus = spread
            .parse()
            .with_context(|| format!("invalid day spread {spread:?}"))?;
        return Ok(DateSpec::Around {
            date: parse_day(date)?,
            plus_minus,
        });
    }
    Ok(DateSpec::Exact(parse_day(text)?))
}

pub fn parse_nights(text: &str) -> Result<(u16, u16)> {
    let (min, max) = match text.split_once('-') {
        Some((min, max)) => (parse_night_count(min)?, parse_night_count(max)?),
        None => {
            let nights = parse_night_count(text)?;
            (nights, nights)
        }
    };
    check_nights(min, max)?;
    Ok((min, max))
}

pub fn parse_trip_dates(
    depart: &str,
    ret: Option<&str>,
    nights: Option<&str>,
    min_nights: Option<&str>,
) -> Result<TripDates> {
    parse_trip_dates_on(depart, ret, nights, min_nights, Local::now().date_naive())
}

pub fn parse_trip_dates_on(
    depart: &str,
    ret: Option<&str>,
    nights: Option<&str>,
    min_nights: Option<&str>,
    today: NaiveDate,
) -> Result<TripDates> {
    let ret = match (ret, nights) {
        (Some(_), Some(_)) => bail!("give either return or nights, not both"),
        (Some(spec), None) => Some(ReturnSpec::Dates(parse_date_spec_on(spec, today)?)),
        (None, Some(text)) => {
            let (min_nights, max_nights) = parse_nights(text)?;
            Some(ReturnSpec::Length {
                min_nights,
                max_nights,
            })
        }
        (None, None) => None,
    };
    let dates = TripDates {
        depart: parse_date_spec_on(depart, today)?,
        ret,
        min_nights: min_nights.map(parse_night_count).transpose()?,
    };
    dates.check_min_nights()?;
    Ok(fold_min_into_length(dates))
}

fn fold_min_into_length(mut dates: TripDates) -> TripDates {
    if let (Some(min), Some(ReturnSpec::Length { min_nights, .. })) =
        (dates.min_nights, &mut dates.ret)
    {
        *min_nights = (*min_nights).max(min);
        dates.min_nights = None;
    }
    dates
}

pub fn date_spec_text(spec: &DateSpec) -> String {
    match spec {
        DateSpec::Exact(date) => date.to_string(),
        DateSpec::Range { from, to } => format!("{from}..{to}"),
        DateSpec::Around { date, plus_minus } => format!("{date}~{plus_minus}"),
    }
}

pub fn trip_dates_text(dates: &TripDates) -> String {
    let text = return_text(dates);
    match dates.min_nights {
        Some(min) => format!("{text}, at least {min} nights"),
        None => text,
    }
}

fn return_text(dates: &TripDates) -> String {
    let depart = date_spec_text(&dates.depart);
    match &dates.ret {
        None => depart,
        Some(ReturnSpec::Dates(spec)) => format!("{depart} -> {}", date_spec_text(spec)),
        Some(ReturnSpec::Length {
            min_nights,
            max_nights,
        }) if min_nights == max_nights => format!("{depart} + {min_nights} nights"),
        Some(ReturnSpec::Length {
            min_nights,
            max_nights,
        }) => format!("{depart} + {min_nights}-{max_nights} nights"),
    }
}

pub fn pair_text(pair: &DatePair) -> String {
    match pair.ret {
        Some(ret) => format!("{} -> {ret}", pair.depart),
        None => pair.depart.to_string(),
    }
}

fn parse_night_count(text: &str) -> Result<u16> {
    text.parse()
        .with_context(|| format!("invalid nights {text:?}"))
}

fn parse_day(text: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .with_context(|| format!("invalid date {text:?}, expected YYYY-MM-DD"))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }
    const TODAY: &str = "2026-10-14";

    #[test]
    fn around_expands_both_sides() {
        let spec = DateSpec::Around {
            date: d("2026-12-20"),
            plus_minus: 1,
        };
        assert_eq!(
            spec.days(),
            vec![d("2026-12-19"), d("2026-12-20"), d("2026-12-21")]
        );
    }

    #[test]
    fn fixed_departure_with_return_window() {
        let trip = TripDates {
            depart: DateSpec::Exact(d("2026-12-20")),
            ret: Some(ReturnSpec::Dates(DateSpec::Range {
                from: d("2027-01-02"),
                to: d("2027-01-04"),
            })),
            min_nights: None,
        };
        let pairs = trip.expand_from(d(TODAY), 60);
        assert_eq!(pairs.len(), 3);
        assert_eq!(
            pairs[0],
            DatePair {
                depart: d("2026-12-20"),
                ret: Some(d("2027-01-02"))
            }
        );
    }

    #[test]
    fn length_mode_and_cap() {
        let trip = TripDates {
            depart: DateSpec::Range {
                from: d("2026-11-01"),
                to: d("2026-11-30"),
            },
            ret: Some(ReturnSpec::Length {
                min_nights: 3,
                max_nights: 5,
            }),
            min_nights: None,
        };
        assert_eq!(trip.expand_from(d(TODAY), 10).len(), 10);
        assert_eq!(trip.expand_from(d(TODAY), 1000).len(), 90);
    }

    #[test]
    fn drops_past_and_inverted_pairs() {
        let trip = TripDates {
            depart: DateSpec::Range {
                from: d("2026-10-12"),
                to: d("2026-10-16"),
            },
            ret: Some(ReturnSpec::Dates(DateSpec::Exact(d("2026-10-15")))),
            min_nights: None,
        };
        let pairs = trip.expand_from(d(TODAY), 60);
        assert_eq!(
            pairs.iter().map(|p| p.depart).collect::<Vec<_>>(),
            vec![d("2026-10-14"), d("2026-10-15")]
        );
    }

    #[test]
    fn serde_shape() {
        let spec: DateSpec =
            serde_json::from_str(r#"{"kind":"around","date":"2026-12-20","plus_minus":2}"#)
                .unwrap();
        assert_eq!(
            spec,
            DateSpec::Around {
                date: d("2026-12-20"),
                plus_minus: 2
            }
        );
    }

    #[test]
    fn trip_dates_round_trip_through_json() {
        let trip = TripDates {
            depart: DateSpec::Exact(d("2026-12-20")),
            ret: Some(ReturnSpec::Dates(DateSpec::Exact(d("2027-01-02")))),
            min_nights: None,
        };
        let json = serde_json::to_string(&trip).unwrap();
        assert_eq!(serde_json::from_str::<TripDates>(&json).unwrap(), trip);
        let length = ReturnSpec::Length {
            min_nights: 3,
            max_nights: 5,
        };
        let json = serde_json::to_string(&length).unwrap();
        assert_eq!(serde_json::from_str::<ReturnSpec>(&json).unwrap(), length);
    }

    fn pair(depart: &str, ret: Option<&str>) -> DatePair {
        DatePair {
            depart: d(depart),
            ret: ret.map(d),
        }
    }

    fn length_trip() -> TripDates {
        TripDates {
            depart: DateSpec::Range {
                from: d("2026-11-01"),
                to: d("2026-11-10"),
            },
            ret: Some(ReturnSpec::Length {
                min_nights: 3,
                max_nights: 5,
            }),
            min_nights: None,
        }
    }

    #[test]
    fn accepts_length_in_range() {
        let trip = length_trip();
        assert!(trip.accepts(&pair("2026-11-02", Some("2026-11-05"))));
        assert!(trip.accepts(&pair("2026-11-02", Some("2026-11-07"))));
        assert!(!trip.accepts(&pair("2026-11-02", Some("2026-11-04"))));
        assert!(!trip.accepts(&pair("2026-11-02", Some("2026-11-08"))));
    }

    #[test]
    fn accepts_rejects_depart_outside_spec() {
        assert!(!length_trip().accepts(&pair("2026-11-11", Some("2026-11-15"))));
    }

    #[test]
    fn accepts_return_dates_spec() {
        let trip = TripDates {
            depart: DateSpec::Exact(d("2026-12-20")),
            ret: Some(ReturnSpec::Dates(DateSpec::Range {
                from: d("2027-01-02"),
                to: d("2027-01-04"),
            })),
            min_nights: None,
        };
        assert!(trip.accepts(&pair("2026-12-20", Some("2027-01-03"))));
        assert!(!trip.accepts(&pair("2026-12-20", Some("2027-01-05"))));
    }

    #[test]
    fn round_trip_spec_rejects_one_way_pair() {
        assert!(!length_trip().accepts(&pair("2026-11-02", None)));
    }

    #[test]
    fn one_way_spec_accepts_only_one_way_pair() {
        let trip = TripDates {
            depart: DateSpec::Exact(d("2026-12-20")),
            ret: None,
            min_nights: None,
        };
        assert!(trip.accepts(&pair("2026-12-20", None)));
        assert!(!trip.accepts(&pair("2026-12-20", Some("2026-12-27"))));
    }
}

#[cfg(test)]
mod parse_tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn parse_date_spec(text: &str) -> Result<DateSpec> {
        parse_date_spec_on(text, d(2026, 10, 14))
    }

    fn parse_trip_dates(
        depart: &str,
        ret: Option<&str>,
        nights: Option<&str>,
    ) -> Result<TripDates> {
        parse_trip_dates_on(depart, ret, nights, None, d(2026, 10, 14))
    }

    fn parse_with_min(ret: Option<&str>, nights: Option<&str>, min: &str) -> Result<TripDates> {
        parse_trip_dates_on("2026-12-20", ret, nights, Some(min), d(2026, 10, 14))
    }

    #[test]
    fn min_nights_skips_short_pairs_of_a_return_window() {
        let dates = parse_with_min(Some("2026-12-21..2026-12-27"), None, "5").unwrap();
        assert_eq!(dates.min_nights, Some(5));
        let returns: Vec<_> = dates
            .expand_from(d(2026, 10, 14), 60)
            .into_iter()
            .map(|p| p.ret.unwrap())
            .collect();
        assert_eq!(
            returns,
            vec![d(2026, 12, 25), d(2026, 12, 26), d(2026, 12, 27)]
        );
        let pair = |ret| DatePair {
            depart: d(2026, 12, 20),
            ret: Some(ret),
        };
        assert!(!dates.accepts(&pair(d(2026, 12, 24))));
        assert!(dates.accepts(&pair(d(2026, 12, 25))));
        assert_eq!(
            trip_dates_text(&dates),
            "2026-12-20 -> 2026-12-21..2026-12-27, at least 5 nights"
        );
    }

    #[test]
    fn min_nights_raises_the_lower_end_of_a_nights_range() {
        let dates = parse_with_min(None, Some("3-7"), "5").unwrap();
        assert_eq!(
            dates.ret,
            Some(ReturnSpec::Length {
                min_nights: 5,
                max_nights: 7
            })
        );
        assert_eq!(trip_dates_text(&dates), "2026-12-20 + 5-7 nights");
        let lower = parse_with_min(None, Some("6-7"), "5").unwrap();
        assert_eq!(trip_dates_text(&lower), "2026-12-20 + 6-7 nights");
    }

    #[test]
    fn min_nights_errors() {
        let error = |ret, nights, min| parse_with_min(ret, nights, min).unwrap_err().to_string();
        assert_eq!(error(None, None, "3"), "min nights needs a return");
        assert!(error(None, Some("3-7"), "8").contains("more than"));
        assert!(parse_with_min(Some("2026-12-27"), None, "0").is_err());
        assert!(parse_with_min(Some("2026-12-27"), None, "61").is_err());
        assert!(parse_with_min(Some("2026-12-27"), None, "x").is_err());
        let stored = TripDates {
            depart: DateSpec::Exact(d(2026, 12, 20)),
            ret: None,
            min_nights: Some(3),
        };
        assert!(stored.validate(d(2026, 10, 14)).is_err());
    }

    #[test]
    fn min_nights_defaults_to_none_in_stored_json() {
        let dates = parse_trip_dates("2026-12-20", Some("2026-12-27"), None).unwrap();
        let mut json = serde_json::to_value(&dates).unwrap();
        json.as_object_mut().unwrap().remove("min_nights");
        assert_eq!(serde_json::from_value::<TripDates>(json).unwrap(), dates);
    }

    #[test]
    fn exact_date() {
        assert_eq!(
            parse_date_spec("2026-12-20").unwrap(),
            DateSpec::Exact(d(2026, 12, 20))
        );
    }

    #[test]
    fn date_range() {
        assert_eq!(
            parse_date_spec("2026-12-20..2026-12-28").unwrap(),
            DateSpec::Range {
                from: d(2026, 12, 20),
                to: d(2026, 12, 28)
            }
        );
    }

    #[test]
    fn around_date() {
        assert_eq!(
            parse_date_spec("2026-12-20~3").unwrap(),
            DateSpec::Around {
                date: d(2026, 12, 20),
                plus_minus: 3
            }
        );
    }

    #[test]
    fn bad_date_specs_are_errors() {
        for bad in [
            "",
            "tomorrow",
            "2026-13-01",
            "2026-12-20..",
            "2026-12-28..2026-12-20",
            "2026-12-20~x",
            "2026-12-20~",
        ] {
            assert!(parse_date_spec(bad).is_err(), "{bad} should fail");
        }
    }

    #[test]
    fn nights_range_and_single() {
        assert_eq!(parse_nights("3-5").unwrap(), (3, 5));
        assert_eq!(parse_nights("4").unwrap(), (4, 4));
    }

    #[test]
    fn bad_nights_are_errors() {
        for bad in ["", "5-3", "a-b", "3-", "-3", "0"] {
            assert!(parse_nights(bad).is_err(), "{bad} should fail");
        }
    }

    #[test]
    fn date_spec_text_round_trips_through_parser() {
        for text in ["2026-12-20", "2026-12-20..2026-12-28", "2026-12-20~3"] {
            assert_eq!(date_spec_text(&parse_date_spec(text).unwrap()), text);
        }
    }

    #[test]
    fn trip_dates_text_describes_length() {
        let dates = parse_trip_dates("2026-12-20", None, Some("3-5")).unwrap();
        assert_eq!(trip_dates_text(&dates), "2026-12-20 + 3-5 nights");
    }

    #[test]
    fn trip_dates_parse_return_or_nights_but_not_both() {
        let dates = parse_trip_dates("2026-12-20", Some("2026-12-27"), None).unwrap();
        assert_eq!(trip_dates_text(&dates), "2026-12-20 -> 2026-12-27");
        assert!(parse_trip_dates("2026-12-20", Some("2026-12-27"), Some("7")).is_err());
        assert!(parse_trip_dates("soon", None, None).is_err());
    }
}

#[cfg(test)]
mod bounds_tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    const TODAY: &str = "2026-10-14";

    fn parse_on(text: &str) -> Result<DateSpec> {
        parse_date_spec_on(text, d(TODAY))
    }

    #[test]
    fn range_span_is_capped_at_366_days() {
        assert!(parse_on("2026-11-01..2027-11-02").is_ok());
        let err = parse_on("2026-11-01..2027-11-03").unwrap_err();
        assert!(err.to_string().contains("366"), "{err}");
    }

    #[test]
    fn around_spread_is_capped_at_30_days() {
        assert!(parse_on("2026-12-20~30").is_ok());
        assert!(parse_on("2026-12-20~31").is_err());
    }

    #[test]
    fn dates_must_fall_between_yesterday_and_two_years_out() {
        assert!(parse_on("2026-10-13").is_ok());
        assert!(parse_on("2026-10-12").is_err());
        assert!(parse_on("2028-10-14").is_ok());
        assert!(parse_on("2028-10-15").is_err());
        assert!(parse_on("2026-10-13..2026-10-20").is_ok());
        assert!(parse_on("2026-10-01..2026-10-20").is_err());
        assert!(parse_on("+262000-01-01").is_err());
    }

    #[test]
    fn nights_are_capped_at_60() {
        assert_eq!(parse_nights("60").unwrap(), (60, 60));
        assert!(parse_nights("1-61").is_err());
    }

    #[test]
    fn trip_dates_check_the_return_spec_too() {
        let today = d(TODAY);
        assert!(parse_trip_dates_on("2026-12-20", Some("2026-12-27"), None, None, today).is_ok());
        assert!(
            parse_trip_dates_on(
                "2026-12-20",
                Some("2026-12-01..2028-01-01"),
                None,
                None,
                today
            )
            .is_err()
        );
        assert!(parse_trip_dates_on("2026-12-20", Some("2030-01-01"), None, None, today).is_err());
    }

    #[test]
    fn json_rejects_oversized_specs() {
        for bad in [
            r#"{"kind":"range","from":"2026-01-01","to":"2036-01-01"}"#,
            r#"{"kind":"range","from":"2026-02-01","to":"2026-01-01"}"#,
            r#"{"kind":"around","date":"2026-12-20","plus_minus":31}"#,
            r#"{"kind":"around","date":"+262142-12-31","plus_minus":5}"#,
        ] {
            assert!(serde_json::from_str::<DateSpec>(bad).is_err(), "{bad}");
        }
        for bad in [
            r#"{"kind":"length","min_nights":0,"max_nights":3}"#,
            r#"{"kind":"length","min_nights":3,"max_nights":61}"#,
            r#"{"kind":"length","min_nights":5,"max_nights":3}"#,
        ] {
            assert!(serde_json::from_str::<ReturnSpec>(bad).is_err(), "{bad}");
        }
        let trip =
            r#"{"depart":{"kind":"range","from":"2026-01-01","to":"2036-01-01"},"ret":null}"#;
        assert!(serde_json::from_str::<TripDates>(trip).is_err());
    }

    #[test]
    fn json_keeps_past_stored_dates_loadable() {
        let old = r#"{"depart":{"kind":"exact","date":"2020-01-01"},"ret":null}"#;
        assert!(serde_json::from_str::<TripDates>(old).is_ok());
    }

    #[test]
    fn expansion_near_the_calendar_edge_does_not_panic() {
        let edge = DateSpec::Around {
            date: NaiveDate::MAX,
            plus_minus: 2,
        };
        assert_eq!(edge.days().len(), 3);
        let trip = TripDates {
            depart: DateSpec::Exact(NaiveDate::MAX),
            ret: Some(ReturnSpec::Length {
                min_nights: 1,
                max_nights: 3,
            }),
            min_nights: None,
        };
        assert!(trip.expand_from(d(TODAY), 10).is_empty());
    }

    #[test]
    fn expansion_of_an_unbounded_in_memory_spec_stops_at_the_cap() {
        let trip = TripDates {
            depart: DateSpec::Range {
                from: NaiveDate::MIN,
                to: NaiveDate::MAX,
            },
            ret: Some(ReturnSpec::Length {
                min_nights: 1,
                max_nights: u16::MAX,
            }),
            min_nights: None,
        };
        let pairs = trip.expand_from(d(TODAY), 3);
        assert_eq!(pairs.len(), 3);
        assert_eq!(pairs[0].depart, d(TODAY));
        assert_eq!(pairs[2].ret, Some(d("2026-10-17")));
    }

    #[test]
    fn accepts_does_not_materialise_the_spec() {
        let trip = TripDates {
            depart: DateSpec::Range {
                from: NaiveDate::MIN,
                to: NaiveDate::MAX,
            },
            ret: None,
            min_nights: None,
        };
        let pair = DatePair {
            depart: d(TODAY),
            ret: None,
        };
        let started = std::time::Instant::now();
        for _ in 0..1000 {
            assert!(trip.accepts(&pair));
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
    }
}
