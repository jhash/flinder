use std::cmp::Ordering;
use std::collections::{BTreeSet, BinaryHeap};

use chrono::{Local, NaiveDate};
use flinder_core::multi::{place_text, single_carrier};
use flinder_core::{
    DatePair, Itinerary, Money, MultiCityOption, MultiCityQuery, Preferences, Ranked,
    RankedMultiCity, SearchQuery, Stay, apply_hard_window, one_ticket_connects, rank_leg,
    rank_multi_city, score_chain, separate_tickets_connect, stay_fits,
};
use flinder_sources::google::tfs::{
    MultiCityTicket, TicketLeg, booking_url, multi_city_booking_url, multi_city_search_url,
};
use serde::{Deserialize, Serialize};

use crate::Engine;
use crate::search::{NO_FIT_WARNING, home_origins};

pub const DEFAULT_MULTI_CITY_REQUESTS: usize = 24;
const MAX_COMBOS: usize = 400;
const OPTIONS_PER_LEG: usize = 3;
const EMPTY_MESSAGE: &str = "no results";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultiCityPlan {
    pub combos: Vec<Vec<NaiveDate>>,
    pub combos_uncapped: usize,
    pub requests: usize,
    pub requests_uncapped: usize,
}

impl MultiCityPlan {
    pub fn capped(&self) -> bool {
        self.combos.len() < self.combos_uncapped
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LegResult {
    pub leg: usize,
    pub date: NaiveDate,
    pub ranked: Vec<Ranked>,
    pub error: Option<String>,
    #[serde(default)]
    pub outside_times: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultiCityOutcome {
    pub plan: MultiCityPlan,
    pub legs: Vec<LegResult>,
    pub itineraries: Vec<RankedMultiCity>,
    #[serde(default)]
    pub one_ticket: Vec<RankedMultiCity>,
    pub google_url: Option<String>,
    pub requests_made: usize,
    #[serde(default)]
    pub warnings: Vec<String>,
}

type Route = (Vec<String>, Vec<String>);

struct Resolved {
    prefs: Preferences,
    routes: Vec<Route>,
}

impl Engine {
    pub async fn plan_multi_city(
        &self,
        query: &MultiCityQuery,
        max_requests: usize,
    ) -> anyhow::Result<MultiCityPlan> {
        self.plan_multi_city_on(query, max_requests, Local::now().date_naive())
            .await
    }

    pub async fn plan_multi_city_on(
        &self,
        query: &MultiCityQuery,
        max_requests: usize,
        today: NaiveDate,
    ) -> anyhow::Result<MultiCityPlan> {
        let resolved = self.resolve_multi_city(query).await?;
        plan(query, &resolved.routes, max_requests, today)
    }

    pub async fn multi_city(
        &self,
        query: &MultiCityQuery,
        max_requests: usize,
    ) -> anyhow::Result<MultiCityOutcome> {
        self.multi_city_on(query, max_requests, Local::now().date_naive())
            .await
    }

    pub async fn multi_city_on(
        &self,
        query: &MultiCityQuery,
        max_requests: usize,
        today: NaiveDate,
    ) -> anyhow::Result<MultiCityOutcome> {
        let resolved = self.resolve_multi_city(query).await?;
        let plan = plan(query, &resolved.routes, max_requests, today)?;
        let mut legs = Vec::new();
        let mut requests_made = 0;
        for (leg, date) in leg_dates(&plan.combos) {
            let (result, made) = self.search_leg(query, &resolved, leg, date).await;
            requests_made += made;
            legs.push(result);
        }
        let warnings = times_warnings(&legs);
        let options = combine(
            query,
            &resolved.prefs,
            &plan.combos,
            &legs,
            self.config.top_trips,
        );
        let mut itineraries = rank_multi_city(options, &resolved.prefs);
        itineraries.truncate(self.config.top_trips);
        let singles = one_carrier_options(query, &resolved.prefs, &plan.combos, &legs);
        let mut one_ticket = rank_multi_city(singles, &resolved.prefs);
        one_ticket.truncate(self.config.top_trips);
        let google_url = one_ticket
            .first()
            .or(itineraries.first())
            .map(|best| best.option.search_url.clone())
            .or_else(|| fallback_search_url(query, &resolved, &plan));
        Ok(MultiCityOutcome {
            plan,
            legs,
            itineraries,
            one_ticket,
            google_url,
            requests_made,
            warnings,
        })
    }

    async fn resolve_multi_city(&self, query: &MultiCityQuery) -> anyhow::Result<Resolved> {
        query.validate()?;
        query.passengers.validated()?;
        let prefs = self.store.load_prefs().await?.for_party(&query.passengers);
        let home = home_origins(&prefs);
        let place = |codes: &Vec<String>| -> anyhow::Result<Vec<String>> {
            if !codes.is_empty() {
                return Ok(codes.clone());
            }
            anyhow::ensure!(!home.is_empty(), "no usable home airport in preferences");
            Ok(home.clone())
        };
        let routes = query
            .legs
            .iter()
            .map(|leg| Ok((place(&leg.from)?, place(&leg.to)?)))
            .collect::<anyhow::Result<Vec<Route>>>()?;
        check_routes(&routes)?;
        Ok(Resolved { prefs, routes })
    }

    async fn search_leg(
        &self,
        query: &MultiCityQuery,
        resolved: &Resolved,
        leg: usize,
        date: NaiveDate,
    ) -> (LegResult, usize) {
        let (froms, tos) = &resolved.routes[leg];
        let mut itineraries: Vec<Itinerary> = Vec::new();
        let mut errors: Vec<String> = Vec::new();
        let mut made = 0;
        for (from, to) in pairs(froms, tos) {
            let search = one_way(query, &resolved.prefs, from, to, date);
            made += 1;
            match self.google.search(&search).await {
                Ok(found) => itineraries.extend(found.itineraries.into_iter().map(|mut it| {
                    it.booking_url = Some(booking_url(&search, &it.segments, None));
                    it
                })),
                Err(e) => {
                    let message = e.to_string();
                    if !errors.contains(&message) {
                        errors.push(message);
                    }
                }
            }
        }
        let (ranked, outside_times) = apply_hard_window(
            rank_leg(itineraries, &resolved.prefs),
            &query.legs[leg].times,
        );
        let real: Vec<&String> = errors.iter().filter(|m| *m != EMPTY_MESSAGE).collect();
        let error = if ranked.is_empty() && !errors.is_empty() {
            Some(errors.join("; "))
        } else if !real.is_empty() {
            Some(
                real.iter()
                    .map(|m| m.as_str())
                    .collect::<Vec<_>>()
                    .join("; "),
            )
        } else {
            None
        };
        let result = LegResult {
            leg,
            date,
            ranked,
            error,
            outside_times,
        };
        (result, made)
    }
}

fn times_warnings(legs: &[LegResult]) -> Vec<String> {
    let outside: BTreeSet<usize> = legs
        .iter()
        .filter(|r| r.outside_times)
        .map(|r| r.leg + 1)
        .collect();
    outside
        .into_iter()
        .map(|n| format!("Leg {n}: {NO_FIT_WARNING}"))
        .collect()
}

fn check_routes(routes: &[Route]) -> anyhow::Result<()> {
    for (i, (froms, tos)) in routes.iter().enumerate() {
        anyhow::ensure!(
            !pairs(froms, tos).is_empty(),
            "leg {} goes from {} to {}",
            i + 1,
            place_text(froms),
            place_text(tos)
        );
    }
    for (i, pair) in routes.windows(2).enumerate() {
        let (lands, leaves) = (&pair[0].1, &pair[1].0);
        anyhow::ensure!(
            lands.iter().any(|code| leaves.contains(code)),
            "leg {} lands at {} but leg {} leaves from {}; legs must connect at the same airport",
            i + 1,
            place_text(lands),
            i + 2,
            place_text(leaves)
        );
    }
    Ok(())
}

fn pairs<'a>(froms: &'a [String], tos: &'a [String]) -> Vec<(&'a str, &'a str)> {
    froms
        .iter()
        .flat_map(|from| tos.iter().map(move |to| (from.as_str(), to.as_str())))
        .filter(|(from, to)| from != to)
        .collect()
}

fn one_way(
    query: &MultiCityQuery,
    prefs: &Preferences,
    from: &str,
    to: &str,
    date: NaiveDate,
) -> SearchQuery {
    SearchQuery {
        origin: from.to_string(),
        destination: to.to_string(),
        dates: DatePair {
            depart: date,
            ret: None,
        },
        cabin: query.cabin,
        passengers: query.passengers,
        max_stops: prefs.max_stops,
        currency: prefs.currency.clone(),
    }
}

fn plan(
    query: &MultiCityQuery,
    routes: &[Route],
    max_requests: usize,
    today: NaiveDate,
) -> anyhow::Result<MultiCityPlan> {
    let space = query.combo_space(today);
    let total = space.count();
    anyhow::ensure!(
        total > 0,
        "no dates fit these legs and stays between today and two years out"
    );
    let per_leg: Vec<usize> = routes.iter().map(|(f, t)| pairs(f, t).len()).collect();
    let one_combo: usize = per_leg.iter().sum();
    anyhow::ensure!(
        one_combo <= max_requests,
        "each date combination needs {one_combo} Google requests (one per leg and airport pair), more than the cap of {max_requests}; use fewer airports per stop or a higher cap"
    );
    let requests_uncapped = space
        .leg_day_counts()
        .iter()
        .zip(&per_leg)
        .map(|(days, pairs)| days * pairs)
        .sum();
    let most = usize::try_from(total).unwrap_or(usize::MAX).min(MAX_COMBOS);
    let fits = |keep: usize| requests_for(&space.sample(keep), routes) <= max_requests;
    let keep = if fits(most) {
        most
    } else {
        let (mut low, mut high) = (1, most);
        while low < high {
            let middle = (low + high).div_ceil(2);
            if fits(middle) {
                low = middle;
            } else {
                high = middle - 1;
            }
        }
        low
    };
    let combos = space.sample(keep);
    Ok(MultiCityPlan {
        requests: requests_for(&combos, routes),
        combos_uncapped: usize::try_from(total).unwrap_or(usize::MAX),
        combos,
        requests_uncapped,
    })
}

fn leg_dates(combos: &[Vec<NaiveDate>]) -> BTreeSet<(usize, NaiveDate)> {
    combos
        .iter()
        .flat_map(|combo| combo.iter().copied().enumerate())
        .collect()
}

fn requests_for(combos: &[Vec<NaiveDate>], routes: &[Route]) -> usize {
    leg_dates(combos)
        .iter()
        .map(|(leg, _)| {
            let (froms, tos) = &routes[*leg];
            pairs(froms, tos).len()
        })
        .sum()
}

fn pool_for(legs: &[LegResult], leg: usize, date: NaiveDate) -> &[Ranked] {
    legs.iter()
        .find(|r| r.leg == leg && r.date == date)
        .map(|r| r.ranked.as_slice())
        .unwrap_or_default()
}

fn pools_for<'a>(legs: &'a [LegResult], combo: &[NaiveDate]) -> Vec<&'a [Ranked]> {
    combo
        .iter()
        .enumerate()
        .map(|(leg, date)| pool_for(legs, leg, *date))
        .collect()
}

fn stays_of(query: &MultiCityQuery) -> Vec<Option<Stay>> {
    query.legs.iter().map(|leg| leg.stay).collect()
}

type ChainKey = (i64, i64, u32);

struct Candidate<'a> {
    key: ChainKey,
    combo: usize,
    legs: Vec<&'a Itinerary>,
}

impl PartialEq for Candidate<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for Candidate<'_> {}

impl PartialOrd for Candidate<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Candidate<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.key.cmp(&other.key)
    }
}

struct Best<'a> {
    keep: usize,
    clean: BinaryHeap<Candidate<'a>>,
    last_resort: BinaryHeap<Candidate<'a>>,
    better_home: bool,
}

impl<'a> Best<'a> {
    fn new(keep: usize) -> Self {
        Self {
            keep,
            clean: BinaryHeap::new(),
            last_resort: BinaryHeap::new(),
            better_home: false,
        }
    }

    fn offer(&mut self, combo: usize, legs: &[&'a Itinerary], prefs: &Preferences) {
        let Some(scored) = score_chain(legs, prefs) else {
            return;
        };
        self.better_home |= scored.better_home;
        let key = (scored.cost.effective, scored.cost.price, scored.minutes);
        let heap = if scored.last_resort {
            &mut self.last_resort
        } else {
            &mut self.clean
        };
        if heap.len() >= self.keep && heap.peek().is_some_and(|worst| worst.key <= key) {
            return;
        }
        heap.push(Candidate {
            key,
            combo,
            legs: legs.to_vec(),
        });
        if heap.len() > self.keep {
            heap.pop();
        }
    }

    fn into_sorted(self) -> Vec<Candidate<'a>> {
        let mut kept: Vec<Candidate<'a>> = self.clean.into_vec();
        if !self.better_home {
            kept.extend(self.last_resort.into_vec());
        }
        kept.sort();
        kept.truncate(self.keep);
        kept
    }
}

struct Chaining<'p, 'a> {
    pools: &'p [&'a [Ranked]],
    stays: &'p [Option<Stay>],
    buffer_hours: u16,
}

impl<'a> Chaining<'_, 'a> {
    fn walk(&self, chain: &mut Vec<&'a Itinerary>, visit: &mut impl FnMut(&[&'a Itinerary])) {
        let leg = chain.len();
        let Some(pool) = self.pools.get(leg) else {
            visit(chain);
            return;
        };
        let feasible: Vec<&'a Itinerary> = pool
            .iter()
            .map(|r| &r.itinerary)
            .filter(|next| {
                chain.last().is_none_or(|prev| {
                    separate_tickets_connect(prev, next, self.buffer_hours)
                        && stay_fits(self.stays[leg], prev, next)
                })
            })
            .take(OPTIONS_PER_LEG)
            .collect::<Vec<_>>();
        for next in feasible {
            chain.push(next);
            self.walk(chain, visit);
            chain.pop();
        }
    }
}

fn combine(
    query: &MultiCityQuery,
    prefs: &Preferences,
    combos: &[Vec<NaiveDate>],
    legs: &[LegResult],
    keep: usize,
) -> Vec<MultiCityOption> {
    let stays = stays_of(query);
    let mut best = Best::new(keep);
    for (index, combo) in combos.iter().enumerate() {
        let pools = pools_for(legs, combo);
        let chaining = Chaining {
            pools: &pools,
            stays: &stays,
            buffer_hours: prefs.separate_ticket_buffer_hours,
        };
        let mut chain = Vec::with_capacity(pools.len());
        chaining.walk(&mut chain, &mut |found| best.offer(index, found, prefs));
    }
    best.into_sorted()
        .into_iter()
        .map(|candidate| option_for(query, prefs, &combos[candidate.combo], candidate.legs))
        .collect()
}

fn one_carrier_options(
    query: &MultiCityQuery,
    prefs: &Preferences,
    combos: &[Vec<NaiveDate>],
    legs: &[LegResult],
) -> Vec<MultiCityOption> {
    let stays = stays_of(query);
    let mut options = Vec::new();
    for combo in combos {
        let pools = pools_for(legs, combo);
        for carrier in shared_carriers(&pools) {
            let mut picks: Vec<&Itinerary> = Vec::with_capacity(pools.len());
            for (leg, pool) in pools.iter().enumerate() {
                let pick = pool.iter().map(|r| &r.itinerary).find(|next| {
                    single_carrier([*next]) == Some(carrier)
                        && picks.last().is_none_or(|prev| {
                            one_ticket_connects(prev, next) && stay_fits(stays[leg], prev, next)
                        })
                });
                match pick {
                    Some(pick) => picks.push(pick),
                    None => break,
                }
            }
            if picks.len() == pools.len() {
                options.push(option_for(query, prefs, combo, picks));
            }
        }
    }
    options
}

fn shared_carriers<'a>(pools: &[&'a [Ranked]]) -> Vec<&'a str> {
    let carriers_of = |pool: &&'a [Ranked]| -> BTreeSet<&'a str> {
        pool.iter()
            .filter_map(|r| single_carrier([&r.itinerary]))
            .collect()
    };
    let mut pools = pools.iter();
    let Some(first) = pools.next().map(carriers_of) else {
        return Vec::new();
    };
    pools
        .fold(first, |shared, pool| {
            shared.intersection(&carriers_of(pool)).copied().collect()
        })
        .into_iter()
        .collect()
}

fn ticket<'a>(
    query: &MultiCityQuery,
    prefs: &'a Preferences,
    combo: &[NaiveDate],
    legs: &[&'a Itinerary],
) -> MultiCityTicket<'a> {
    MultiCityTicket {
        legs: combo
            .iter()
            .zip(legs)
            .zip(&query.legs)
            .map(|((date, it), spec)| TicketLeg {
                date: *date,
                from: it.origin(),
                to: it.destination(),
                segments: &it.segments,
                times: spec.times,
            })
            .collect(),
        cabin: query.cabin,
        passengers: query.passengers,
        max_stops: prefs.max_stops,
        currency: &prefs.currency,
    }
}

fn option_for(
    query: &MultiCityQuery,
    prefs: &Preferences,
    combo: &[NaiveDate],
    legs: Vec<&Itinerary>,
) -> MultiCityOption {
    let ticket = ticket(query, prefs, combo, &legs);
    MultiCityOption {
        dates: combo.to_vec(),
        one_ticket_url: multi_city_booking_url(&ticket),
        search_url: multi_city_search_url(&ticket),
        price: Money {
            amount: legs.iter().map(|l| l.price.amount).sum(),
            currency: prefs.currency.clone(),
        },
        legs: legs.into_iter().cloned().collect(),
    }
}

fn fallback_search_url(
    query: &MultiCityQuery,
    resolved: &Resolved,
    plan: &MultiCityPlan,
) -> Option<String> {
    let combo = plan.combos.first()?;
    let ticket = MultiCityTicket {
        legs: combo
            .iter()
            .zip(&resolved.routes)
            .zip(&query.legs)
            .map(|((date, (froms, tos)), spec)| TicketLeg {
                date: *date,
                from: froms.first().map_or("", String::as_str),
                to: tos.first().map_or("", String::as_str),
                segments: &[],
                times: spec.times,
            })
            .collect(),
        cabin: query.cabin,
        passengers: query.passengers,
        max_stops: resolved.prefs.max_stops,
        currency: &resolved.prefs.currency,
    };
    Some(multi_city_search_url(&ticket))
}
