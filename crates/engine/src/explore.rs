use std::collections::HashMap;

use chrono::Local;
use flinder_core::{
    Cabin, CalendarQuery, DatePair, DatePrice, Passengers, Preferences, PriceInsight, Ranked,
    TripDates, TripTimes,
};
use serde::{Deserialize, Serialize};

use crate::Engine;
use crate::search::{Departure, SearchShape, distinct_months, home_origins};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExploreRequest {
    pub dates: TripDates,
    pub max_price: Option<i64>,
    pub destinations: Option<Vec<String>>,
    #[serde(default = "one_adult")]
    pub adults: u8,
    #[serde(default)]
    pub children: u8,
}

impl ExploreRequest {
    pub fn party(&self) -> Passengers {
        Passengers {
            children: self.children,
            ..Passengers::adults(self.adults)
        }
    }

    fn above_max(&self, total: i64) -> bool {
        self.max_price
            .is_some_and(|max| total > max * self.party().price_scale())
    }
}

const MAX_ADULTS: u8 = 9;

fn one_adult() -> u8 {
    1
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheMatch {
    SameDates,
    OtherDates,
    MonthFallback,
    #[default]
    NotCached,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExploreHit {
    pub destination: String,
    pub dates: DatePair,
    #[serde(default)]
    pub cached_dates: Option<DatePair>,
    pub cached_price: Option<i64>,
    #[serde(default)]
    pub cache: CacheMatch,
    pub live: Option<Ranked>,
    pub insight: Option<PriceInsight>,
}

impl ExploreHit {
    fn sort_key(&self) -> (bool, Option<i64>) {
        let price = self
            .live
            .as_ref()
            .map(|l| l.cost.effective)
            .or(self.cached_price);
        (price.is_none(), price)
    }
}

struct Candidate {
    destination: String,
    cached: DatePair,
    price: i64,
}

struct Candidates {
    found: Vec<Candidate>,
    in_window: bool,
}

impl Engine {
    pub async fn explore(&self, req: &ExploreRequest) -> anyhow::Result<Vec<ExploreHit>> {
        let req = &ExploreRequest {
            adults: req.adults.clamp(1, MAX_ADULTS),
            ..req.clone()
        };
        let party = req.party().validated()?;
        let prefs = self.store.load_prefs().await?.for_party(&party);
        let mut hits = match &self.calendar {
            Some(_) => self.explore_calendar(req, &prefs).await?,
            None => self.explore_listed(req, &prefs).await?,
        };
        hits.sort_by_key(ExploreHit::sort_key);
        Ok(hits)
    }

    async fn explore_calendar(
        &self,
        req: &ExploreRequest,
        prefs: &Preferences,
    ) -> anyhow::Result<Vec<ExploreHit>> {
        let Candidates {
            found: mut candidates,
            in_window,
        } = self.cheapest_per_destination(req, prefs).await?;
        candidates.sort_by_key(|c| (c.price, c.destination.clone()));
        candidates.truncate(self.config.explore_candidates);
        let party = req.party().price_scale();

        let origins = home_origins(prefs);
        let requested = req.dates.expand(self.config.max_pairs);
        let mut hits = Vec::with_capacity(candidates.len());
        for c in candidates {
            let Some(dates) = closest(&requested, c.cached) else {
                continue;
            };
            let found = self
                .search_pair(
                    prefs,
                    home(prefs, &origins),
                    economy(&c.destination, req.party()),
                    dates,
                )
                .await;
            let live = found.ranked.into_iter().next();
            if live.as_ref().is_some_and(|l| req.above_max(l.cost.price)) {
                continue;
            }
            let cache = match (in_window, dates == c.cached) {
                (false, _) => CacheMatch::MonthFallback,
                (true, true) => CacheMatch::SameDates,
                (true, false) => CacheMatch::OtherDates,
            };
            hits.push(ExploreHit {
                destination: c.destination,
                dates,
                cached_dates: Some(c.cached),
                cached_price: in_window.then_some(c.price * party),
                cache,
                live,
                insight: found.insight,
            });
        }
        if let Some(list) = &req.destinations {
            let uncached: Vec<String> = list
                .iter()
                .filter(|d| hits.iter().all(|h| h.destination != **d))
                .take(self.config.explore_candidates.saturating_sub(hits.len()))
                .cloned()
                .collect();
            hits.extend(self.verify_live(req, prefs, uncached).await);
        }
        Ok(hits)
    }

    async fn cheapest_per_destination(
        &self,
        req: &ExploreRequest,
        prefs: &Preferences,
    ) -> anyhow::Result<Candidates> {
        let Some(calendar) = &self.calendar else {
            return Ok(Candidates {
                found: Vec::new(),
                in_window: false,
            });
        };
        let today = Local::now().date_naive();
        let window: Vec<DatePair> = req
            .dates
            .depart
            .days_from(today)
            .map(|depart| DatePair { depart, ret: None })
            .collect();
        let round_trip = req.dates.ret.is_some();
        let mut rows: Vec<DatePrice> = Vec::new();
        let watchlist = self.store.watchlist().await?;
        let mut first_error = None;
        let mut any_ok = false;
        for month in distinct_months(&window) {
            for origin in home_origins(prefs) {
                let wanted = std::iter::once(None).chain(watchlist.iter().cloned().map(Some));
                for destination in wanted {
                    let query = CalendarQuery {
                        origin: origin.clone(),
                        destination,
                        month,
                        round_trip,
                        currency: prefs.currency.clone(),
                    };
                    match calendar.calendar(&query).await {
                        Ok(found) => {
                            any_ok = true;
                            rows.extend(found.into_iter().filter(|row| wanted_row(req, row)));
                        }
                        Err(e) => {
                            tracing::warn!(%origin, %month, error = %e, "calendar lookup failed during explore");
                            first_error = first_error.or(Some(e));
                        }
                    }
                }
            }
        }
        if let Some(e) = first_error
            && !any_ok
        {
            anyhow::bail!("calendar lookup failed: {e}");
        }
        let in_window = rows.iter().any(|row| req.dates.depart.contains(row.depart));
        if in_window {
            rows.retain(|row| req.dates.depart.contains(row.depart));
        }
        Ok(Candidates {
            found: cheapest_by_destination(rows),
            in_window,
        })
    }

    async fn explore_listed(
        &self,
        req: &ExploreRequest,
        prefs: &Preferences,
    ) -> anyhow::Result<Vec<ExploreHit>> {
        let destinations = match &req.destinations {
            Some(list) => list.clone(),
            None => self.store.watchlist().await?,
        };
        let limited = destinations
            .into_iter()
            .take(self.config.explore_candidates)
            .collect();
        Ok(self.verify_live(req, prefs, limited).await)
    }

    async fn verify_live(
        &self,
        req: &ExploreRequest,
        prefs: &Preferences,
        destinations: Vec<String>,
    ) -> Vec<ExploreHit> {
        let Some(dates) = first_pair(&req.dates, self.config.max_pairs) else {
            return Vec::new();
        };
        let origins = home_origins(prefs);
        let mut hits = Vec::new();
        for destination in destinations {
            let found = self
                .search_pair(
                    prefs,
                    home(prefs, &origins),
                    economy(&destination, req.party()),
                    dates,
                )
                .await;
            let Some(live) = found.ranked.into_iter().next() else {
                continue;
            };
            let price = live.itinerary.price.amount;
            if req.above_max(price) {
                continue;
            }
            hits.push(ExploreHit {
                destination,
                dates,
                cached_dates: None,
                cached_price: None,
                cache: CacheMatch::NotCached,
                live: Some(live),
                insight: found.insight,
            });
        }
        hits
    }
}

fn wanted_row(req: &ExploreRequest, row: &DatePrice) -> bool {
    let listed = req
        .destinations
        .as_ref()
        .is_none_or(|list| list.contains(&row.destination));
    let affordable = req.max_price.is_none_or(|max| row.price <= max);
    listed && affordable
}

fn cheapest_by_destination(rows: Vec<DatePrice>) -> Vec<Candidate> {
    let mut best: HashMap<String, Candidate> = HashMap::new();
    for row in rows {
        let cheaper = best
            .get(&row.destination)
            .is_none_or(|current| row.price < current.price);
        if cheaper {
            best.insert(
                row.destination.clone(),
                Candidate {
                    cached: DatePair {
                        depart: row.depart,
                        ret: row.ret,
                    },
                    destination: row.destination,
                    price: row.price,
                },
            );
        }
    }
    best.into_values().collect()
}

fn closest(requested: &[DatePair], cached: DatePair) -> Option<DatePair> {
    requested
        .iter()
        .copied()
        .min_by_key(|pair| days_apart(*pair, cached))
}

fn days_apart(pair: DatePair, cached: DatePair) -> i64 {
    let depart = (pair.depart - cached.depart).num_days().abs();
    let ret = match (pair.ret, cached.ret) {
        (Some(a), Some(b)) => (a - b).num_days().abs(),
        _ => 0,
    };
    depart + ret
}

fn home<'a>(prefs: &'a Preferences, origins: &'a [String]) -> Departure<'a> {
    Departure {
        airports: origins,
        city: prefs.home.metro_entity(),
    }
}

fn economy(destination: &str, passengers: Passengers) -> SearchShape<'_> {
    SearchShape {
        cabin: Cabin::Economy,
        passengers,
        destination,
        times: TripTimes::default(),
    }
}

fn first_pair(dates: &TripDates, cap: usize) -> Option<DatePair> {
    dates.expand(cap).into_iter().next()
}
