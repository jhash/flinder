use std::collections::BTreeSet;

use anyhow::{Context, Result, bail};
use chrono::{Days, NaiveDate, TimeDelta};
use serde::{Deserialize, Serialize};

use crate::dates::{DateSpec, MAX_NIGHTS, parse_date_spec_on, parse_nights, searchable_window};
use crate::itinerary::{Cabin, Itinerary, Passengers};
use crate::money::Money;
use crate::prefs::Preferences;
use crate::rank::{CostBreakdown, Direction, Leg, Ranked, is_better_home, score, uses_last_resort};
use crate::times::LegTimes;

pub const MIN_LEGS: usize = 2;
pub const MAX_LEGS: usize = 6;
pub const HOME: &str = "home";
pub const MAX_AIRPORTS_PER_PLACE: usize = 3;
pub const ONE_TICKET_MIN_CONNECTION_HOURS: i64 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Stay {
    pub min_nights: u16,
    pub max_nights: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LegSpec {
    pub from: Vec<String>,
    pub to: Vec<String>,
    pub depart: Option<DateSpec>,
    pub stay: Option<Stay>,
    #[serde(default)]
    pub times: LegTimes,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MultiCityQuery {
    pub legs: Vec<LegSpec>,
    pub cabin: Cabin,
    pub passengers: Passengers,
}

impl MultiCityQuery {
    pub fn validate(&self) -> Result<()> {
        let count = self.legs.len();
        if !(MIN_LEGS..=MAX_LEGS).contains(&count) {
            bail!("a multi-city trip needs {MIN_LEGS} to {MAX_LEGS} legs, got {count}");
        }
        for (i, leg) in self.legs.iter().enumerate() {
            let n = i + 1;
            if let Some(spec) = &leg.depart {
                spec.check_shape()?;
            }
            if let Some(stay) = leg.stay {
                check_stay(stay)?;
            }
            leg.times.depart.check()?;
            leg.times.arrive.check()?;
            if leg.from.is_empty() && leg.to.is_empty() {
                bail!("leg {n} goes from home to home");
            }
            if !leg.from.is_empty() && leg.from.iter().all(|code| leg.to.contains(code)) {
                bail!(
                    "leg {n} goes from {} to {}",
                    place_text(&leg.from),
                    place_text(&leg.to)
                );
            }
            if i == 0 && leg.depart.is_none() {
                bail!("leg 1 needs a departure date");
            }
            if i > 0 && leg.depart.is_none() && leg.stay.is_none() {
                bail!("leg {n} needs a departure date or a stay before it");
            }
        }
        for (i, pair) in self.legs.windows(2).enumerate() {
            let (before, after) = (&pair[0], &pair[1]);
            check_chain(i + 1, before, after)?;
        }
        Ok(())
    }

    pub fn combo_space(&self, today: NaiveDate) -> ComboSpace<'_> {
        ComboSpace::new(self, today)
    }
}

fn check_chain(n: usize, before: &LegSpec, after: &LegSpec) -> Result<()> {
    let explicit = !before.to.is_empty() && !after.from.is_empty();
    if explicit && !before.to.iter().any(|code| after.from.contains(code)) {
        bail!(
            "leg {n} lands at {} but leg {} leaves from {}; legs must connect at the same airport",
            place_text(&before.to),
            n + 1,
            place_text(&after.from)
        );
    }
    let ends = |spec: &Option<DateSpec>| spec.as_ref().map(DateSpec::days);
    if after.stay.is_none()
        && let (Some(earlier), Some(later)) = (ends(&before.depart), ends(&after.depart))
        && let (Some(first), Some(last)) = (earlier.first(), later.last())
        && last < first
    {
        bail!("leg {} departs before leg {n}", n + 1);
    }
    Ok(())
}

pub struct ComboSpace<'a> {
    query: &'a MultiCityQuery,
    window: (NaiveDate, NaiveDate),
    layers: Vec<Layer>,
}

struct Layer {
    days: Vec<NaiveDate>,
    ways: Vec<u128>,
    tail: Vec<u128>,
}

impl Layer {
    fn ways_on(&self, day: NaiveDate) -> u128 {
        self.days
            .binary_search(&day)
            .map_or(0, |index| self.ways[index])
    }

    fn first_on_or_after(&self, day: NaiveDate) -> usize {
        self.days.partition_point(|d| *d < day)
    }
}

impl<'a> ComboSpace<'a> {
    fn new(query: &'a MultiCityQuery, today: NaiveDate) -> Self {
        let (_, latest) = searchable_window(today);
        let window = (today, latest);
        let mut reachable: Vec<Vec<NaiveDate>> = Vec::with_capacity(query.legs.len());
        for (i, leg) in query.legs.iter().enumerate() {
            let days = match reachable.last() {
                None => first_days(leg, window),
                Some(previous) => next_days(leg, previous, window),
            };
            reachable.push(days);
            if i > 0 && reachable[i].is_empty() {
                break;
            }
        }
        reachable.resize(query.legs.len(), Vec::new());
        let mut layers: Vec<Layer> = Vec::with_capacity(reachable.len());
        for (i, days) in reachable.into_iter().enumerate().rev() {
            let ways: Vec<u128> = match layers.last() {
                None => vec![1; days.len()],
                Some(next) => days
                    .iter()
                    .map(|day| completions(&query.legs[i + 1], *day, next, window))
                    .collect(),
            };
            let mut tail = vec![0u128; ways.len() + 1];
            for k in (0..ways.len()).rev() {
                tail[k] = tail[k + 1].saturating_add(ways[k]);
            }
            layers.push(Layer { days, ways, tail });
        }
        layers.reverse();
        Self {
            query,
            window,
            layers,
        }
    }

    pub fn count(&self) -> u128 {
        self.layers.first().map_or(0, |first| first.tail[0])
    }

    pub fn leg_day_counts(&self) -> Vec<usize> {
        let mut alive: Vec<Vec<NaiveDate>> = Vec::with_capacity(self.layers.len());
        for (i, layer) in self.layers.iter().enumerate() {
            let days: Vec<NaiveDate> = match alive.last() {
                None => live_days(layer).collect(),
                Some(previous) => {
                    let candidates = next_days(&self.query.legs[i], previous, self.window);
                    candidates
                        .into_iter()
                        .filter(|day| layer.ways_on(*day) > 0)
                        .collect()
                }
            };
            alive.push(days);
        }
        alive.iter().map(Vec::len).collect()
    }

    pub fn sample(&self, keep: usize) -> Vec<Vec<NaiveDate>> {
        let total = self.count();
        if total == 0 || keep == 0 {
            return Vec::new();
        }
        let keep = u128::try_from(keep).unwrap_or(u128::MAX);
        let indices: Vec<u128> = if total <= keep {
            (0..total).collect()
        } else if keep == 1 {
            vec![0]
        } else {
            let (last, steps) = (total - 1, keep - 1);
            (0..keep).map(|i| (i * last + steps / 2) / steps).collect()
        };
        indices
            .into_iter()
            .map(|index| self.unrank(index))
            .collect()
    }

    fn unrank(&self, mut index: u128) -> Vec<NaiveDate> {
        let mut combo = Vec::with_capacity(self.layers.len());
        for (i, layer) in self.layers.iter().enumerate() {
            let candidates: Vec<NaiveDate> = match combo.last() {
                None => layer.days.clone(),
                Some(previous) => {
                    leg_candidates(&self.query.legs[i], *previous, layer, self.window)
                }
            };
            for day in candidates {
                let ways = layer.ways_on(day);
                if index < ways {
                    combo.push(day);
                    break;
                }
                index -= ways;
            }
        }
        combo
    }
}

fn live_days(layer: &Layer) -> impl Iterator<Item = NaiveDate> + '_ {
    layer
        .days
        .iter()
        .zip(&layer.ways)
        .filter(|(_, ways)| **ways > 0)
        .map(|(day, _)| *day)
}

fn in_window(day: NaiveDate, window: (NaiveDate, NaiveDate)) -> bool {
    (window.0..=window.1).contains(&day)
}

fn first_days(leg: &LegSpec, window: (NaiveDate, NaiveDate)) -> Vec<NaiveDate> {
    leg.depart
        .as_ref()
        .map(|spec| {
            spec.days_from(window.0)
                .take_while(|day| *day <= window.1)
                .collect()
        })
        .unwrap_or_default()
}

const OVERNIGHT_SLACK_DAYS: u16 = 1;

fn stay_days(
    leg: &LegSpec,
    stay: Stay,
    previous: NaiveDate,
    window: (NaiveDate, NaiveDate),
) -> impl Iterator<Item = NaiveDate> + '_ {
    (stay.min_nights..=stay.max_nights.saturating_add(OVERNIGHT_SLACK_DAYS))
        .filter_map(move |nights| previous.checked_add_days(Days::new(u64::from(nights))))
        .filter(move |day| in_window(*day, window))
        .filter(|day| leg.depart.as_ref().is_none_or(|spec| spec.contains(*day)))
}

fn next_days(
    leg: &LegSpec,
    previous: &[NaiveDate],
    window: (NaiveDate, NaiveDate),
) -> Vec<NaiveDate> {
    let Some(earliest) = previous.first() else {
        return Vec::new();
    };
    match leg.stay {
        Some(stay) => {
            let days: BTreeSet<NaiveDate> = previous
                .iter()
                .flat_map(|day| stay_days(leg, stay, *day, window))
                .collect();
            days.into_iter().collect()
        }
        None => first_days(leg, (*earliest.max(&window.0), window.1)),
    }
}

fn completions(
    leg: &LegSpec,
    day: NaiveDate,
    next: &Layer,
    window: (NaiveDate, NaiveDate),
) -> u128 {
    match leg.stay {
        Some(stay) => stay_days(leg, stay, day, window)
            .map(|candidate| next.ways_on(candidate))
            .fold(0u128, u128::saturating_add),
        None => next.tail[next.first_on_or_after(day)],
    }
}

fn leg_candidates(
    leg: &LegSpec,
    previous: NaiveDate,
    layer: &Layer,
    window: (NaiveDate, NaiveDate),
) -> Vec<NaiveDate> {
    match leg.stay {
        Some(stay) => stay_days(leg, stay, previous, window).collect(),
        None => layer.days[layer.first_on_or_after(previous)..].to_vec(),
    }
}

fn check_stay(stay: Stay) -> Result<()> {
    if stay.min_nights == 0 {
        bail!("a stay must be at least 1 night");
    }
    if stay.max_nights > MAX_NIGHTS {
        bail!(
            "{} nights is too long; the limit is {MAX_NIGHTS}",
            stay.max_nights
        );
    }
    if stay.min_nights > stay.max_nights {
        bail!(
            "stay {}-{} nights is backwards",
            stay.min_nights,
            stay.max_nights
        );
    }
    Ok(())
}

pub fn parse_leg(text: &str) -> Result<LegSpec> {
    parse_leg_on(text, chrono::Local::now().date_naive())
}

pub fn parse_leg_on(text: &str, today: NaiveDate) -> Result<LegSpec> {
    let (route, depart) = match text.trim().split_once('@') {
        Some((route, date)) => (route, Some(parse_date_spec_on(date.trim(), today)?)),
        None => (text.trim(), None),
    };
    let parts: Vec<&str> = route.split('-').collect();
    let [from, to] = parts.as_slice() else {
        bail!("leg must look like FROM-TO@DATE, got {text:?}");
    };
    Ok(LegSpec {
        from: parse_place(from)?,
        to: parse_place(to)?,
        depart,
        stay: None,
        times: LegTimes::default(),
    })
}

pub fn parse_place(text: &str) -> Result<Vec<String>> {
    let text = text.trim();
    if text.eq_ignore_ascii_case(HOME) {
        return Ok(Vec::new());
    }
    let codes: Vec<String> = text.split(',').map(parse_airport).collect::<Result<_>>()?;
    if codes.len() > MAX_AIRPORTS_PER_PLACE {
        bail!(
            "at most {MAX_AIRPORTS_PER_PLACE} airports per stop, got {}",
            codes.len()
        );
    }
    Ok(codes)
}

fn parse_airport(text: &str) -> Result<String> {
    let code = text.trim().to_ascii_uppercase();
    if code.len() != 3 || !code.chars().all(|c| c.is_ascii_alphabetic()) {
        bail!("expected a three-letter airport code or home, got {text:?}");
    }
    Ok(code)
}

pub fn parse_stay(text: &str) -> Result<(String, Stay)> {
    let (at, nights) = text
        .split_once('=')
        .with_context(|| format!("stay must look like LAX=2-4, got {text:?}"))?;
    let (min_nights, max_nights) = parse_nights(nights.trim())?;
    Ok((
        parse_airport(at)?,
        Stay {
            min_nights,
            max_nights,
        },
    ))
}

pub fn attach_stays(legs: &mut [LegSpec], stays: Vec<(String, Stay)>) -> Result<()> {
    for (at, stay) in stays {
        let leg = legs
            .iter_mut()
            .skip(1)
            .find(|leg| leg.stay.is_none() && leg.from.contains(&at))
            .with_context(|| format!("no leg leaves {at} after an earlier leg"))?;
        leg.stay = Some(stay);
    }
    Ok(())
}

pub fn place_text(codes: &[String]) -> String {
    if codes.is_empty() {
        HOME.to_string()
    } else {
        codes.join(",")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultiCityOption {
    pub dates: Vec<NaiveDate>,
    pub legs: Vec<Itinerary>,
    pub price: Money,
    pub one_ticket_url: String,
    pub search_url: String,
}

impl MultiCityOption {
    pub fn carrier(&self) -> Option<&str> {
        single_carrier(self.legs.iter())
    }
}

pub fn single_carrier<'a>(legs: impl IntoIterator<Item = &'a Itinerary>) -> Option<&'a str> {
    let mut carriers = legs
        .into_iter()
        .flat_map(|leg| &leg.segments)
        .map(|s| s.carrier.as_str());
    let first = carriers.next()?;
    carriers.all(|c| c == first).then_some(first)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RankedMultiCity {
    pub option: MultiCityOption,
    pub cost: CostBreakdown,
}

fn direction(it: &Itinerary, prefs: &Preferences) -> Direction {
    let home = |code: &str| prefs.home.tier_of(code).is_some();
    if !home(it.origin()) && home(it.destination()) {
        Direction::Return
    } else {
        Direction::Outbound
    }
}

fn as_leg<'a>(itinerary: &'a Itinerary, prefs: &Preferences) -> Leg<'a> {
    Leg {
        itinerary,
        direction: direction(itinerary, prefs),
    }
}

fn homes_of(itineraries: &[&Itinerary], prefs: &Preferences) -> Vec<String> {
    itineraries
        .iter()
        .map(|it| as_leg(it, prefs).home_airport().to_string())
        .collect()
}

fn drop_last_resort<T>(
    ranked: &mut Vec<T>,
    prefs: &Preferences,
    homes: impl Fn(&T) -> Vec<String>,
) {
    if ranked.iter().any(|r| is_better_home(prefs, &homes(r))) {
        ranked.retain(|r| !uses_last_resort(prefs, &homes(r)));
    }
}

pub fn rank_leg(itins: Vec<Itinerary>, prefs: &Preferences) -> Vec<Ranked> {
    let mut ranked: Vec<Ranked> = itins
        .into_iter()
        .filter_map(|itinerary| {
            let cost = score(&[as_leg(&itinerary, prefs)], itinerary.price.amount, prefs)?;
            Some(Ranked { itinerary, cost })
        })
        .collect();
    drop_last_resort(&mut ranked, prefs, |r| homes_of(&[&r.itinerary], prefs));
    ranked.sort_by_key(|r| {
        (
            r.cost.effective,
            r.itinerary.price.amount,
            r.itinerary.total_duration_min,
        )
    });
    ranked
}

pub fn rank_multi_city(options: Vec<MultiCityOption>, prefs: &Preferences) -> Vec<RankedMultiCity> {
    let mut ranked: Vec<RankedMultiCity> = options
        .into_iter()
        .filter_map(|option| {
            let legs: Vec<Leg<'_>> = option.legs.iter().map(|it| as_leg(it, prefs)).collect();
            let cost = score(&legs, option.price.amount, prefs)?;
            Some(RankedMultiCity { option, cost })
        })
        .collect();
    drop_last_resort(&mut ranked, prefs, |r| {
        homes_of(&r.option.legs.iter().collect::<Vec<_>>(), prefs)
    });
    ranked.sort_by_key(|r| {
        let minutes: u32 = r.option.legs.iter().map(|l| l.total_duration_min).sum();
        (r.cost.effective, r.option.price.amount, minutes)
    });
    ranked
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScoredChain {
    pub cost: CostBreakdown,
    pub minutes: u32,
    pub last_resort: bool,
    pub better_home: bool,
}

pub fn score_chain(legs: &[&Itinerary], prefs: &Preferences) -> Option<ScoredChain> {
    let price = legs.iter().map(|l| l.price.amount).sum();
    let scored: Vec<Leg<'_>> = legs.iter().map(|it| as_leg(it, prefs)).collect();
    let cost = score(&scored, price, prefs)?;
    let homes = homes_of(legs, prefs);
    Some(ScoredChain {
        cost,
        minutes: legs.iter().map(|l| l.total_duration_min).sum(),
        last_resort: uses_last_resort(prefs, &homes),
        better_home: is_better_home(prefs, &homes),
    })
}

fn same_airport(arriving: &Itinerary, departing: &Itinerary) -> bool {
    !arriving.destination().is_empty() && arriving.destination() == departing.origin()
}

fn gap_hours(arriving: &Itinerary, departing: &Itinerary) -> Option<TimeDelta> {
    let lands = arriving.segments.last()?;
    let leaves = departing.segments.first()?;
    Some(leaves.depart - lands.arrive)
}

pub fn separate_tickets_connect(
    arriving: &Itinerary,
    departing: &Itinerary,
    buffer_hours: u16,
) -> bool {
    let (Some(lands), Some(leaves)) = (arriving.segments.last(), departing.segments.first()) else {
        return false;
    };
    same_airport(arriving, departing)
        && leaves.depart.date() > lands.arrive.date()
        && gap_hours(arriving, departing)
            .is_some_and(|gap| gap >= TimeDelta::hours(i64::from(buffer_hours)))
}

pub fn one_ticket_connects(arriving: &Itinerary, departing: &Itinerary) -> bool {
    same_airport(arriving, departing)
        && gap_hours(arriving, departing)
            .is_some_and(|gap| gap >= TimeDelta::hours(ONE_TICKET_MIN_CONNECTION_HOURS))
}

pub fn stay_fits(stay: Option<Stay>, arriving: &Itinerary, departing: &Itinerary) -> bool {
    let Some(stay) = stay else {
        return true;
    };
    let (Some(lands), Some(leaves)) = (arriving.segments.last(), departing.segments.first()) else {
        return false;
    };
    let nights = (leaves.depart.date() - lands.arrive.date()).num_days();
    (i64::from(stay.min_nights)..=i64::from(stay.max_nights)).contains(&nights)
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDateTime;

    use super::*;
    use crate::airport::AirportTier;
    use crate::itinerary::Segment;
    use crate::prefs::RedEyePolicy;

    const TODAY: &str = "2026-10-14";

    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    fn today() -> NaiveDate {
        d(TODAY)
    }

    fn leg(text: &str) -> LegSpec {
        parse_leg_on(text, today()).unwrap()
    }

    fn query(legs: Vec<LegSpec>) -> MultiCityQuery {
        MultiCityQuery {
            legs,
            cabin: Cabin::Economy,
            passengers: Passengers {
                adults: 2,
                children: 0,
                infants_in_seat: 0,
                infants_on_lap: 0,
            },
        }
    }

    fn stay(min_nights: u16, max_nights: u16) -> Option<Stay> {
        Some(Stay {
            min_nights,
            max_nights,
        })
    }

    fn holiday() -> MultiCityQuery {
        let mut legs = vec![leg("home-LAX@2026-12-19"), leg("LAX-HNL"), leg("HNL-home")];
        legs[1].stay = stay(2, 4);
        legs[2].stay = stay(9, 10);
        query(legs)
    }

    fn days(combos: &[Vec<NaiveDate>]) -> Vec<String> {
        combos
            .iter()
            .map(|c| {
                c.iter()
                    .map(|day| day.format("%m-%d").to_string())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    }

    fn space(q: &MultiCityQuery) -> ComboSpace<'_> {
        q.combo_space(today())
    }

    #[test]
    fn stays_allow_one_extra_day_for_an_overnight_arrival() {
        let q = query(vec![leg("home-LAX@2026-12-19"), leg("LAX-home")]);
        let mut q = q;
        q.legs[1].stay = stay(2, 3);
        assert_eq!(
            days(&space(&q).sample(100)),
            vec!["12-19 12-21", "12-19 12-22", "12-19 12-23"]
        );
    }

    #[test]
    fn a_stay_and_a_date_spec_on_the_same_leg_intersect() {
        let mut q = holiday();
        q.legs[1].depart = Some(parse_date_spec_on("2026-12-22..2026-12-30", today()).unwrap());
        let combos = space(&q).sample(100);
        assert!(combos.iter().all(|c| c[1] >= d("2026-12-22")), "{combos:?}");
        assert_eq!(combos.len(), 3 * 3);
    }

    #[test]
    fn a_later_leg_with_only_dates_never_departs_before_the_previous_leg() {
        let q = query(vec![
            leg("home-LAX@2026-12-19..2026-12-20"),
            leg("LAX-home@2026-12-18..2026-12-20"),
        ]);
        assert_eq!(
            days(&space(&q).sample(100)),
            vec!["12-19 12-19", "12-19 12-20", "12-20 12-20"]
        );
    }

    fn wide() -> MultiCityQuery {
        let mut legs = vec![
            leg("home-LAX@2026-12-01..2026-12-20"),
            leg("LAX-HNL"),
            leg("HNL-home"),
        ];
        legs[1].stay = stay(2, 4);
        legs[2].stay = stay(2, 6);
        query(legs)
    }

    #[test]
    fn the_uncapped_count_is_the_whole_product_not_the_first_leaves() {
        let q = wide();
        let space = space(&q);
        assert_eq!(space.count(), 20 * 4 * 6);
        assert_eq!(space.leg_day_counts()[0], 20);
    }

    #[test]
    fn a_capped_sample_spreads_across_every_first_leg_day() {
        let q = wide();
        let sample = space(&q).sample(40);
        assert_eq!(sample.len(), 40);
        assert_eq!(sample.first().unwrap()[0], d("2026-12-01"));
        assert_eq!(sample.last().unwrap()[0], d("2026-12-20"));
        let firsts: std::collections::BTreeSet<NaiveDate> = sample.iter().map(|c| c[0]).collect();
        assert_eq!(firsts.len(), 20);
        assert!(sample.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn the_worst_case_space_plans_in_well_under_a_second() {
        let mut legs = vec![leg("home-LAX@2026-10-14..2027-10-14")];
        for _ in 0..5 {
            let mut next = leg("LAX-LAX");
            next.from = vec!["LAX".into()];
            next.stay = stay(1, 60);
            legs.push(next);
        }
        let q = query(legs);
        let started = std::time::Instant::now();
        let space = space(&q);
        let sample = space.sample(400);
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        assert!(space.count() > 1_000_000_000);
        assert_eq!(sample.len(), 400);
        assert!(sample.iter().all(|c| c.len() == 6));
    }

    #[test]
    fn derived_dates_stay_inside_the_two_year_window() {
        let mut legs = vec![leg("home-LAX@2028-10-01"), leg("LAX-home")];
        legs[1].stay = stay(1, 30);
        let q = query(legs);
        let combos = space(&q).sample(100);
        assert!(combos.iter().all(|c| c[1] <= d("2028-10-14")), "{combos:?}");
        assert_eq!(combos.len(), 13);
    }

    #[test]
    fn validation_checks_leg_count_and_that_every_leg_has_a_date() {
        assert!(holiday().validate().is_ok());
        assert!(query(vec![leg("home-LAX@2026-12-19")]).validate().is_err());
        let seven = (0..7)
            .map(|i| {
                leg(if i % 2 == 0 {
                    "JFK-LAX@2026-12-19"
                } else {
                    "LAX-JFK@2026-12-19"
                })
            })
            .collect();
        assert!(query(seven).validate().is_err());
        let undated_first = query(vec![leg("home-LAX"), leg("LAX-home@2026-12-28")]);
        assert!(undated_first.validate().is_err());
        let undated_later = query(vec![leg("home-LAX@2026-12-19"), leg("LAX-home")]);
        assert!(undated_later.validate().is_err());
        let mut long_stay = holiday();
        long_stay.legs[1].stay = stay(2, 61);
        assert!(long_stay.validate().is_err());
    }

    fn error(q: MultiCityQuery) -> String {
        q.validate().unwrap_err().to_string()
    }

    #[test]
    fn validation_rejects_legs_that_go_nowhere_or_back_in_time() {
        let same = error(query(vec![
            leg("LAX-LAX@2026-12-19"),
            leg("LAX-home@2026-12-22"),
        ]));
        assert!(same.contains("leg 1"), "{same}");
        let home_home = error(query(vec![
            leg("home-home@2026-12-19"),
            leg("home-LAX@2026-12-22"),
        ]));
        assert!(home_home.contains("home"), "{home_home}");
        let backwards = error(query(vec![
            leg("home-LAX@2026-12-19"),
            leg("LAX-home@2026-12-10..2026-12-12"),
        ]));
        assert!(backwards.contains("before leg 1"), "{backwards}");
    }

    #[test]
    fn validation_rejects_a_ground_gap_between_legs() {
        let gap = error(query(vec![
            leg("home-SFO@2026-12-19"),
            leg("LAX-home@2026-12-22"),
        ]));
        assert!(gap.contains("SFO") && gap.contains("LAX"), "{gap}");
        assert!(
            query(vec![
                leg("home-LAX,BUR@2026-12-19"),
                leg("BUR-home@2026-12-22")
            ])
            .validate()
            .is_ok()
        );
    }

    #[test]
    fn places_take_at_most_three_airports() {
        assert_eq!(parse_place("JFK,LGA,EWR").unwrap().len(), 3);
        assert!(parse_place("JFK,LGA,EWR,HPN").is_err());
    }

    #[test]
    fn legs_parse_home_airport_lists_and_optional_dates() {
        let first = leg("home-lax@2026-12-19~1");
        assert!(first.from.is_empty());
        assert_eq!(first.to, vec!["LAX"]);
        assert_eq!(
            first.depart,
            Some(DateSpec::Around {
                date: d("2026-12-19"),
                plus_minus: 1
            })
        );
        let pair = leg("JFK,lga-HNL");
        assert_eq!(pair.from, vec!["JFK", "LGA"]);
        assert_eq!(pair.depart, None);
        assert!(leg("HNL-HOME").to.is_empty());
        for bad in [
            "LAX",
            "LAX-",
            "-LAX",
            "LAXX-HNL",
            "LAX-HNL@soon",
            "LAX-HNL-SFO",
        ] {
            assert!(parse_leg_on(bad, today()).is_err(), "{bad}");
        }
    }

    #[test]
    fn stays_attach_to_the_leg_leaving_that_stop() {
        let mut legs = vec![leg("home-LAX@2026-12-19"), leg("LAX-HNL"), leg("HNL-home")];
        let stays = vec![parse_stay("lax=2-4").unwrap(), parse_stay("HNL=9").unwrap()];
        attach_stays(&mut legs, stays).unwrap();
        assert_eq!(legs[1].stay, stay(2, 4));
        assert_eq!(legs[2].stay, stay(9, 9));
        let mut legs = vec![leg("home-LAX@2026-12-19"), leg("LAX-home")];
        assert!(attach_stays(&mut legs, vec![parse_stay("SFO=2").unwrap()]).is_err());
        assert!(parse_stay("LAX").is_err());
        assert!(parse_stay("LAX=0").is_err());
    }

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    fn flight(
        from: &str,
        to: &str,
        depart: &str,
        arrive: &str,
        carrier: &str,
        price: i64,
    ) -> Itinerary {
        let minutes = (at(arrive) - at(depart)).num_minutes() as u32;
        Itinerary {
            segments: vec![Segment {
                from: from.into(),
                to: to.into(),
                depart: at(depart),
                arrive: at(arrive),
                duration_min: minutes,
                carrier: carrier.into(),
                flight_number: format!("{carrier}1"),
            }],
            airline_names: vec![],
            price: Money {
                amount: price,
                currency: "USD".into(),
            },
            total_duration_min: minutes,
            source: "test".into(),
            booking_url: None,
            selected_url: None,
        }
    }

    #[test]
    fn a_leg_into_home_is_scored_as_a_return() {
        let ranked = rank_leg(
            vec![
                flight(
                    "HNL",
                    "EWR",
                    "2027-01-02 08:00",
                    "2027-01-02 18:00",
                    "UA",
                    300,
                ),
                flight(
                    "HNL",
                    "LGA",
                    "2027-01-02 08:00",
                    "2027-01-02 18:00",
                    "UA",
                    400,
                ),
            ],
            &Preferences::default(),
        );
        assert_eq!(ranked.len(), 1, "EWR is dropped when LGA works");
        assert_eq!(ranked[0].cost.airport_cost, 25);
        assert!(
            ranked[0].cost.notes.iter().any(|n| n == "LGA return +$25"),
            "{:?}",
            ranked[0].cost.notes
        );
    }

    #[test]
    fn legs_take_the_return_window_only_when_arriving_home() {
        let mut prefs = Preferences::default();
        prefs.times.outbound.depart = crate::times::TimeWindow::parse("10:00-").unwrap();
        prefs.times.ret.depart = crate::times::TimeWindow::parse("09:00-").unwrap();
        let early = |from: &str, to: &str| {
            flight(from, to, "2027-01-02 08:00", "2027-01-02 14:00", "UA", 300)
        };
        let home = &rank_leg(vec![early("HNL", "JFK")], &prefs)[0].cost;
        assert_eq!(home.times_cost, 50);
        assert!(
            home.notes
                .contains(&"Return departs 08:00, 1h before 09:00".to_string()),
            "{:?}",
            home.notes
        );
        let middle = &rank_leg(vec![early("LAX", "HNL")], &prefs)[0].cost;
        assert_eq!(middle.times_cost, 100);
        assert!(
            middle
                .notes
                .contains(&"Departs 08:00, 2h before 10:00".to_string()),
            "{:?}",
            middle.notes
        );
    }

    #[test]
    fn a_leg_between_two_stops_has_no_airport_or_bedtime_cost() {
        let late = flight(
            "LAX",
            "HNL",
            "2026-12-22 18:00",
            "2026-12-22 23:50",
            "UA",
            200,
        );
        let ranked = rank_leg(vec![late], &Preferences::default());
        assert_eq!(ranked[0].cost.airport_cost, 0);
        assert_eq!(ranked[0].cost.late_cost, 0);
    }

    #[test]
    fn red_eye_rule_applies_to_middle_legs_too() {
        let red_eye = flight(
            "LAX",
            "HNL",
            "2026-12-22 23:00",
            "2026-12-23 02:00",
            "UA",
            99,
        );
        assert!(rank_leg(vec![red_eye.clone()], &Preferences::default()).is_empty());
        let relaxed = Preferences {
            red_eye: RedEyePolicy::Allow,
            ..Preferences::default()
        };
        assert_eq!(rank_leg(vec![red_eye], &relaxed).len(), 1);
    }

    #[test]
    fn bedtime_rule_charges_a_late_landing_at_home_on_the_last_leg() {
        let late = flight(
            "LAX",
            "JFK",
            "2027-01-02 15:00",
            "2027-01-02 23:30",
            "DL",
            300,
        );
        let ranked = rank_leg(vec![late], &Preferences::default());
        assert!(ranked[0].cost.late_cost > 0, "{:?}", ranked[0].cost);
    }

    fn option(legs: Vec<Itinerary>) -> MultiCityOption {
        let price = legs.iter().map(|l| l.price.amount).sum();
        MultiCityOption {
            dates: legs.iter().map(|l| l.segments[0].depart.date()).collect(),
            legs,
            price: Money {
                amount: price,
                currency: "USD".into(),
            },
            one_ticket_url: "https://one.test".into(),
            search_url: "https://search.test".into(),
        }
    }

    fn holiday_legs(home_out: &str, home_back: &str, carrier: &str) -> Vec<Itinerary> {
        vec![
            flight(
                home_out,
                "LAX",
                "2026-12-19 08:00",
                "2026-12-19 11:00",
                carrier,
                200,
            ),
            flight(
                "LAX",
                "HNL",
                "2026-12-22 09:00",
                "2026-12-22 12:00",
                carrier,
                150,
            ),
            flight(
                "HNL",
                home_back,
                "2027-01-01 08:00",
                "2027-01-01 18:00",
                carrier,
                350,
            ),
        ]
    }

    #[test]
    fn carrier_is_set_only_when_every_segment_shares_one_airline() {
        assert_eq!(
            option(holiday_legs("JFK", "JFK", "DL")).carrier(),
            Some("DL")
        );
        let mut mixed = holiday_legs("JFK", "JFK", "DL");
        mixed[1].segments[0].carrier = "HA".into();
        assert_eq!(option(mixed).carrier(), None);
    }

    #[test]
    fn itinerary_cost_adds_time_and_stops_for_every_leg_against_the_total() {
        let ranked = rank_multi_city(
            vec![option(holiday_legs("JFK", "JFK", "UA"))],
            &Preferences::default(),
        );
        let cost = &ranked[0].cost;
        assert_eq!(cost.price, 700);
        assert_eq!(cost.time_cost, (3 + 3 + 10) * 40);
        assert_eq!(cost.airline_bonus, 0);
    }

    #[test]
    fn airline_bonus_needs_every_leg_on_a_preferred_airline() {
        let ranked = rank_multi_city(
            vec![option(holiday_legs("JFK", "JFK", "DL"))],
            &Preferences::default(),
        );
        assert_eq!(ranked[0].cost.airline_bonus, -40);
    }

    #[test]
    fn ewr_itineraries_drop_out_when_a_better_home_airport_works() {
        let ranked = rank_multi_city(
            vec![
                option(holiday_legs("JFK", "EWR", "UA")),
                option(holiday_legs("JFK", "JFK", "UA")),
            ],
            &Preferences::default(),
        );
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].option.legs[2].destination(), "JFK");
    }

    #[test]
    fn last_resort_home_is_kept_when_it_is_the_only_way_back() {
        let mut prefs = Preferences::default();
        prefs.home.airports[0].tier = AirportTier::Never;
        let ranked = rank_multi_city(vec![option(holiday_legs("LGA", "EWR", "UA"))], &prefs);
        assert_eq!(ranked.len(), 1);
    }

    fn hop(from: &str, to: &str, depart: &str, arrive: &str) -> Itinerary {
        flight(from, to, depart, arrive, "DL", 1)
    }

    #[test]
    fn separate_tickets_need_a_later_day_and_the_buffer() {
        let lands = hop("JFK", "LAX", "2026-12-19 06:00", "2026-12-19 09:00");
        let same_day = hop("LAX", "HNL", "2026-12-19 23:00", "2026-12-20 02:00");
        let next_morning = hop("LAX", "HNL", "2026-12-20 07:00", "2026-12-20 10:00");
        assert!(!separate_tickets_connect(&lands, &same_day, 12));
        assert!(separate_tickets_connect(&lands, &next_morning, 12));
        let late = hop("JFK", "LAX", "2026-12-19 20:50", "2026-12-19 23:50");
        let after_midnight = hop("LAX", "HNL", "2026-12-20 00:10", "2026-12-20 03:00");
        assert!(!separate_tickets_connect(&late, &after_midnight, 12));
        assert!(!separate_tickets_connect(&late, &next_morning, 12));
        assert!(separate_tickets_connect(&late, &next_morning, 6));
    }

    #[test]
    fn legs_only_chain_at_the_same_airport() {
        let lands = hop("JFK", "SFO", "2026-12-19 06:00", "2026-12-19 09:00");
        let elsewhere = hop("LAX", "HNL", "2026-12-21 07:00", "2026-12-21 10:00");
        assert!(!separate_tickets_connect(&lands, &elsewhere, 12));
        assert!(!one_ticket_connects(&lands, &elsewhere));
        let here = hop("SFO", "HNL", "2026-12-19 11:00", "2026-12-19 14:00");
        assert!(one_ticket_connects(&lands, &here));
    }

    #[test]
    fn stays_count_nights_from_the_arrival_day() {
        let overnight = hop("LAX", "NRT", "2026-12-22 11:00", "2026-12-23 15:00");
        let six_later = hop("NRT", "JFK", "2026-12-29 17:00", "2026-12-29 16:00");
        assert!(stay_fits(stay(6, 6), &overnight, &six_later));
        assert!(!stay_fits(stay(7, 7), &overnight, &six_later));
        assert!(stay_fits(None, &overnight, &six_later));
    }
}
