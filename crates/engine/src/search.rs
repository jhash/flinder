use std::collections::HashMap;
use std::hash::Hash;

use chrono::{Datelike, NaiveDate};
use flinder_core::dates::pair_text;
use flinder_core::rank::without_stop_limit;
use flinder_core::{
    AirportTier, Cabin, CalendarQuery, DatePair, DatePrice, Itinerary, LegTimes, Passengers,
    Preferences, PriceInsight, Ranked, RankedTrip, SearchQuery, SourceError, TripDates, TripOption,
    TripTimes, apply_hard_window, apply_return_window, check_stop_limit, rank, rank_trips,
};
use flinder_sources::google::tfs::{booking_url, return_options_url, search_url_within};
use serde::{Deserialize, Serialize};

use crate::Engine;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchRequest {
    pub origins: Vec<String>,
    pub destination: String,
    pub dates: TripDates,
    pub cabin: Cabin,
    pub passengers: Passengers,
    #[serde(default)]
    pub times: TripTimes,
    #[serde(default)]
    pub max_stops: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairResult {
    pub dates: DatePair,
    pub ranked: Vec<Ranked>,
    pub cheapest: Option<i64>,
    pub insight: Option<PriceInsight>,
    pub error: Option<String>,
    #[serde(default)]
    pub google_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchOutcome {
    pub pairs: Vec<PairResult>,
    pub best: Option<(DatePair, Ranked)>,
    pub google_url: Option<String>,
    #[serde(default)]
    pub trips: Vec<RankedTrip>,
    #[serde(default)]
    pub trip_errors: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

impl SearchOutcome {
    pub fn from_pairs(pairs: Vec<PairResult>) -> Self {
        let best = best_pair(&pairs).map(|(dates, r)| (dates, r.clone()));
        let google_url = best_google_url(&pairs);
        Self {
            pairs,
            best,
            google_url,
            trips: Vec::new(),
            trip_errors: Vec::new(),
            warnings: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SearchShape<'a> {
    pub cabin: Cabin,
    pub passengers: Passengers,
    pub destination: &'a str,
    pub times: TripTimes,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Departure<'a> {
    pub airports: &'a [String],
    pub city: Option<&'a str>,
}

struct ChosenTrips {
    ranked: Vec<RankedTrip>,
    errors: Vec<String>,
    fell_back: bool,
    stops_relaxed: bool,
}

pub(crate) const NO_FIT_WARNING: &str = "No flights match your times; showing the closest";
pub(crate) const STRICT_WARNING: &str =
    "No trips fit your strict preferences (bedtime, times and stop limit), so nothing is shown";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairPlan {
    pub pairs: Vec<DatePair>,
    pub uncapped: usize,
    pub warning: Option<String>,
}

impl PairPlan {
    pub fn capped(&self) -> bool {
        self.pairs.len() < self.uncapped
    }
}

#[derive(Debug, Clone, Copy)]
pub enum SearchProgress<'a> {
    Planned(usize),
    Pair(&'a PairResult),
    ChoosingReturns(usize),
    ReturnsChecked(usize),
}

pub fn best_pair(pairs: &[PairResult]) -> Option<(DatePair, &Ranked)> {
    pairs
        .iter()
        .filter_map(|p| p.ranked.first().map(|r| (p.dates, r)))
        .min_by_key(|(_, r)| r.cost.effective)
}

fn timed_link(found: Option<String>, query: &SearchQuery, times: &TripTimes) -> Option<String> {
    if times.is_empty() {
        return found;
    }
    found.map(|_| search_url_within(query, times))
}

pub fn best_google_url(pairs: &[PairResult]) -> Option<String> {
    let best = pairs
        .iter()
        .filter(|p| p.google_url.is_some())
        .filter_map(|p| p.ranked.first().map(|r| (r.cost.effective, p)))
        .min_by_key(|(effective, _)| *effective)
        .map(|(_, p)| p);
    best.or_else(|| pairs.iter().find(|p| p.google_url.is_some()))
        .and_then(|p| p.google_url.clone())
}

const EMPTY_MESSAGE: &str = "no results";

pub(crate) struct Resolved {
    pub prefs: Preferences,
    origins: Vec<String>,
    from_home: bool,
}

impl Resolved {
    fn city_code(&self) -> Option<&str> {
        self.from_home
            .then(|| self.prefs.home.metro_code())
            .flatten()
    }

    fn city_entity(&self) -> Option<&str> {
        self.from_home
            .then(|| self.prefs.home.metro_entity())
            .flatten()
    }

    fn departure(&self) -> Departure<'_> {
        Departure {
            airports: &self.origins,
            city: self.city_entity(),
        }
    }

    pub(crate) fn whole_city_origins(&self) -> Vec<String> {
        match self.city_code() {
            Some(code) if self.prefs.home.metro_is_all_usable() => vec![code.to_string()],
            _ => self.origins.clone(),
        }
    }

    pub(crate) fn calendar_origins(&self) -> Vec<String> {
        match self.city_code() {
            Some(code) => vec![code.to_string()],
            None => self.origins.clone(),
        }
    }

    pub(crate) fn is_home_airport(&self, code: &str) -> bool {
        self.origins.iter().any(|o| o == code)
    }
}

impl Engine {
    pub async fn search(&self, req: &SearchRequest) -> anyhow::Result<SearchOutcome> {
        self.search_with_progress(req, |_| {}).await
    }

    pub async fn search_with_progress(
        &self,
        req: &SearchRequest,
        on_progress: impl FnMut(SearchProgress<'_>) + Send,
    ) -> anyhow::Result<SearchOutcome> {
        let plan = self.plan(req, None).await?;
        let mut outcome = self
            .search_pairs_with_progress(req, plan.pairs, on_progress)
            .await?;
        outcome.warnings.extend(plan.warning);
        Ok(outcome)
    }

    pub async fn plan_pairs(&self, req: &SearchRequest) -> anyhow::Result<Vec<DatePair>> {
        Ok(self.plan(req, None).await?.pairs)
    }

    pub async fn plan_pairs_capped(
        &self,
        req: &SearchRequest,
        cap: usize,
    ) -> anyhow::Result<PairPlan> {
        self.plan(req, Some(cap)).await
    }

    async fn plan(&self, req: &SearchRequest, cap: Option<usize>) -> anyhow::Result<PairPlan> {
        let resolved = self.resolve(req).await?;
        let expanded = req.dates.expand(self.config.max_pairs);
        let cap = cap.unwrap_or(usize::MAX);
        let needs_prices =
            self.calendar.is_some() && expanded.len() > self.config.prune_to.min(cap);
        let scored = if needs_prices {
            self.pair_scores(&expanded, &resolved, &req.destination)
                .await
        } else {
            Scored::default()
        };
        let scores = scored.by_pair;
        let full = if self.calendar.is_some() && expanded.len() > self.config.prune_to {
            choose(&expanded, &scores, self.config.prune_to)
        } else {
            expanded
        };
        let uncapped = full.len();
        let pairs = if uncapped <= cap {
            full
        } else {
            choose(&full, &scores, cap)
        };
        Ok(PairPlan {
            pairs,
            uncapped,
            warning: scored.lookups.failure().map(|e| {
                format!(
                    "Travelpayouts lookups failed ({e}), so date pairs were spread evenly instead of ranked by cached price"
                )
            }),
        })
    }

    pub async fn search_pairs_with_progress(
        &self,
        req: &SearchRequest,
        pairs: Vec<DatePair>,
        mut on_progress: impl FnMut(SearchProgress<'_>) + Send,
    ) -> anyhow::Result<SearchOutcome> {
        let resolved = self.resolve(req).await?;
        let mut strict = resolved.prefs.for_party(&req.passengers);
        strict.max_stops = req.max_stops.or(strict.max_stops);
        let any_stops = without_stop_limit(&strict).filter(|_| req.max_stops.is_none());
        let mut stops_relaxed = false;
        let trip = SearchShape {
            cabin: req.cabin,
            passengers: req.passengers,
            destination: &req.destination,
            times: req.times,
        };
        on_progress(SearchProgress::Planned(pairs.len()));
        let mut results = Vec::with_capacity(pairs.len());
        for dates in pairs {
            let prefs = chosen_prefs(&strict, any_stops.as_ref(), stops_relaxed);
            let mut result = self
                .search_pair(prefs, resolved.departure(), trip, dates)
                .await;
            let worth_widening = !stops_relaxed && nothing_usable(&result);
            if let Some(wider) = any_stops.as_ref().filter(|_| worth_widening) {
                let with_stops = self
                    .search_pair(wider, resolved.departure(), trip, dates)
                    .await;
                if !with_stops.ranked.is_empty() {
                    result = with_stops;
                    stops_relaxed = true;
                }
            }
            on_progress(SearchProgress::Pair(&within_window(
                &result,
                &req.times.outbound,
            )));
            results.push(result);
        }
        let outbounds_fell_back = keep_outbounds_within(&mut results, &req.times.outbound);
        let prefs = chosen_prefs(&strict, any_stops.as_ref(), stops_relaxed);
        let fallback = any_stops.as_ref().filter(|_| !stops_relaxed);
        let chosen = self
            .choose_trips(
                prefs,
                fallback,
                trip,
                &results,
                &req.times.ret,
                &mut on_progress,
            )
            .await;
        attach_booking_urls(&mut results, &chosen.ranked);
        let mut outcome = SearchOutcome::from_pairs(results);
        outcome.trips = chosen.ranked;
        outcome.trip_errors = chosen.errors;
        if outbounds_fell_back || chosen.fell_back {
            outcome.warnings.push(NO_FIT_WARNING.into());
        }
        if let Some(max) = strict
            .max_stops
            .filter(|_| stops_relaxed || chosen.stops_relaxed)
        {
            outcome.warnings.push(stops_warning(max));
        }
        if let Some(max) = req.max_stops.filter(|_| nothing_within_limit(&outcome)) {
            outcome.warnings.push(within_limit_warning(max));
        } else if strict.strict && nothing_within_limit(&outcome) {
            outcome.warnings.push(STRICT_WARNING.into());
        }
        Ok(outcome)
    }

    async fn choose_trips(
        &self,
        prefs: &Preferences,
        any_stops: Option<&Preferences>,
        trip: SearchShape<'_>,
        pairs: &[PairResult],
        ret_window: &LegTimes,
        on_progress: &mut (impl FnMut(SearchProgress<'_>) + Send),
    ) -> ChosenTrips {
        let round_trip = pairs.iter().any(|p| p.dates.ret.is_some());
        let keep = if round_trip {
            self.config.booking_candidates
        } else {
            self.config.top_trips
        };
        let candidates = top_outbounds(pairs, keep);
        if !round_trip {
            let options = candidates
                .iter()
                .map(|(d, r)| outbound_only(*d, r))
                .collect();
            return ChosenTrips {
                ranked: self.top_trips(options, prefs),
                errors: Vec::new(),
                fell_back: false,
                stops_relaxed: false,
            };
        }
        let (options, mut errors) = self
            .return_trips(prefs, trip, &candidates, on_progress)
            .await;
        let mut ranked = rank_trips(options, prefs);
        let mut stops_relaxed = false;
        if let Some(wider) = any_stops.filter(|_| ranked.is_empty()) {
            let (with_stops, wider_errors) = self
                .return_trips(wider, trip, &candidates, on_progress)
                .await;
            let wider_ranked = rank_trips(with_stops, wider);
            if !wider_ranked.is_empty() {
                (ranked, errors, stops_relaxed) = (wider_ranked, wider_errors, true);
            }
        }
        let (mut ranked, fell_back) = keep_returns_within(ranked, ret_window);
        ranked.truncate(self.config.top_trips);
        if ranked.is_empty() {
            let fallback = candidates
                .iter()
                .map(|(d, r)| outbound_only(*d, r))
                .collect();
            ranked = self.top_trips(fallback, prefs);
        }
        ChosenTrips {
            ranked,
            errors,
            fell_back,
            stops_relaxed,
        }
    }

    async fn return_trips(
        &self,
        prefs: &Preferences,
        trip: SearchShape<'_>,
        candidates: &[(DatePair, &Ranked)],
        on_progress: &mut (impl FnMut(SearchProgress<'_>) + Send),
    ) -> (Vec<TripOption>, Vec<String>) {
        on_progress(SearchProgress::ChoosingReturns(candidates.len()));
        let mut options = Vec::new();
        let mut errors = Vec::new();
        for (done, (dates, candidate)) in candidates.iter().enumerate() {
            let outbound = &candidate.itinerary;
            let query = query_for(prefs, outbound.origin(), trip, *dates);
            match self.google.return_options(&query, &outbound.segments).await {
                Ok(found) => options.extend(found.itineraries.into_iter().map(|ret| TripOption {
                    dates: *dates,
                    booking_url: booking_url(&query, &outbound.segments, Some(&ret.segments)),
                    outbound: outbound.clone(),
                    price: ret.price.clone(),
                    ret: Some(ret),
                })),
                Err(e) => errors.push(format!(
                    "{} {}: {e}",
                    pair_text(dates),
                    outbound.flight_numbers_text()
                )),
            }
            on_progress(SearchProgress::ReturnsChecked(done + 1));
        }
        (options, errors)
    }

    fn top_trips(&self, options: Vec<TripOption>, prefs: &Preferences) -> Vec<RankedTrip> {
        let mut ranked = rank_trips(options, prefs);
        ranked.truncate(self.config.top_trips);
        ranked
    }

    pub(crate) async fn resolve(&self, req: &SearchRequest) -> anyhow::Result<Resolved> {
        req.passengers.validated()?;
        req.max_stops.map(check_stop_limit).transpose()?;
        let prefs = self.store.load_prefs().await?;
        let from_home = req.origins.is_empty();
        let origins = if from_home {
            home_origins(&prefs)
        } else {
            req.origins.clone()
        };
        anyhow::ensure!(
            !origins.is_empty(),
            "no origin given and no usable home airport in preferences"
        );
        Ok(Resolved {
            prefs,
            origins,
            from_home,
        })
    }

    pub async fn passengers(
        &self,
        adults: Option<u8>,
        children: Option<u8>,
    ) -> anyhow::Result<Passengers> {
        let prefs = self.store.load_prefs().await?;
        Ok(prefs.passengers(adults, children).validated()?)
    }

    pub(crate) async fn search_pair(
        &self,
        prefs: &Preferences,
        from: Departure<'_>,
        trip: SearchShape<'_>,
        dates: DatePair,
    ) -> PairResult {
        if let Some(city) = from.city
            && let Some(found) = self
                .search_city(prefs, from.airports, city, trip, dates)
                .await
        {
            return found;
        }
        let mut itineraries: Vec<Itinerary> = Vec::new();
        let mut insights: Vec<(&str, PriceInsight)> = Vec::new();
        let mut google_url = None;
        let mut errors: Vec<String> = Vec::new();
        for origin in from.airports {
            let query = query_for(prefs, origin, trip, dates);
            match self.google.search(&query).await {
                Ok(found) => {
                    itineraries.extend(
                        found
                            .itineraries
                            .into_iter()
                            .map(|it| with_links(it, &query)),
                    );
                    insights.extend(found.insight.map(|i| (origin.as_str(), i)));
                    google_url = google_url.or(timed_link(found.google_url, &query, &trip.times));
                }
                Err(e) => {
                    let message = e.to_string();
                    if !errors.contains(&message) {
                        errors.push(message);
                    }
                }
            }
        }
        let ranked = rank(itineraries, prefs);
        let insight = insight_for(&ranked, insights);
        let cheapest = ranked.iter().map(|r| r.itinerary.price.amount).min();
        let real_failures = errors.iter().any(|m| m != EMPTY_MESSAGE);
        let error = if ranked.is_empty() && !errors.is_empty() {
            Some(errors.join("; "))
        } else if real_failures {
            let failures: Vec<&str> = errors
                .iter()
                .map(String::as_str)
                .filter(|m| *m != EMPTY_MESSAGE)
                .collect();
            Some(failures.join("; "))
        } else {
            None
        };
        PairResult {
            dates,
            ranked,
            cheapest,
            insight,
            error,
            google_url,
        }
    }

    async fn search_city(
        &self,
        prefs: &Preferences,
        airports: &[String],
        city: &str,
        trip: SearchShape<'_>,
        dates: DatePair,
    ) -> Option<PairResult> {
        let city_query = query_for(prefs, city, trip, dates);
        let found = match self.google.search(&city_query).await {
            Ok(found) => found,
            Err(e) => {
                tracing::info!(%city, error = %e, "city search failed, searching each home airport");
                return None;
            }
        };
        let mut itineraries: Vec<Itinerary> = found
            .itineraries
            .into_iter()
            .filter(|it| airports.iter().any(|a| a == it.origin()))
            .map(|it| {
                let query = query_for(prefs, it.origin(), trip, dates);
                with_links(it, &query)
            })
            .collect();
        if itineraries.is_empty() {
            return None;
        }
        let missing: Vec<&String> = airports
            .iter()
            .filter(|code| worth_its_own_search(prefs, code))
            .filter(|code| itineraries.iter().all(|it| it.origin() != code.as_str()))
            .collect();
        let mut errors = Vec::new();
        for origin in missing {
            let query = query_for(prefs, origin, trip, dates);
            match self.google.search(&query).await {
                Ok(more) => itineraries.extend(
                    more.itineraries
                        .into_iter()
                        .map(|it| with_links(it, &query)),
                ),
                Err(SourceError::Empty) => {}
                Err(e) => errors.push(format!("{origin}: {e}")),
            }
        }
        let ranked = rank(itineraries, prefs);
        Some(PairResult {
            dates,
            cheapest: ranked.iter().map(|r| r.itinerary.price.amount).min(),
            ranked,
            insight: found.insight,
            error: (!errors.is_empty()).then(|| errors.join("; ")),
            google_url: timed_link(found.google_url, &city_query, &trip.times),
        })
    }

    async fn pair_scores(
        &self,
        pairs: &[DatePair],
        resolved: &Resolved,
        destination: &str,
    ) -> Scored {
        let home = resolved.calendar_origins();
        let currency = &resolved.prefs.currency;
        let query = |origin: &str, to: &str, month: NaiveDate, round_trip: bool| CalendarQuery {
            origin: origin.to_string(),
            destination: Some(to.to_string()),
            month,
            round_trip,
            currency: currency.clone(),
        };
        let every = |months: &[NaiveDate], leg: &dyn Fn(&str, NaiveDate) -> CalendarQuery| {
            months
                .iter()
                .flat_map(|month| home.iter().map(|code| leg(code, *month)))
                .collect::<Vec<_>>()
        };
        let is_home = |code: &str| resolved.is_home_airport(code) || home.iter().any(|h| h == code);
        let leaving = |row: &DatePrice| is_home(&row.origin) && row.destination == destination;
        let returning = |row: &DatePrice| row.origin == destination && is_home(&row.destination);
        let mut lookups = Lookups::default();
        let round_trip = pairs.iter().any(|p| p.ret.is_some());
        let exact = if round_trip {
            let depart_months = months_of(pairs.iter().map(|p| p.depart));
            let rows = self
                .calendar_rows(
                    every(&depart_months, &|code, month| {
                        query(code, destination, month, true)
                    }),
                    &mut lookups,
                )
                .await;
            cheapest_by(&rows, leaving, |row| DatePair {
                depart: row.depart,
                ret: row.ret,
            })
        } else {
            HashMap::new()
        };
        let unpriced: Vec<DatePair> = pairs
            .iter()
            .filter(|p| !exact.contains_key(p))
            .copied()
            .collect();
        let out_months = months_of(unpriced.iter().map(|p| p.depart));
        let out_rows = self
            .calendar_rows(
                every(&out_months, &|code, month| {
                    query(code, destination, month, false)
                }),
                &mut lookups,
            )
            .await;
        let out = cheapest_by(&out_rows, leaving, |row| row.depart);
        let back_months = months_of(unpriced.iter().filter_map(|p| p.ret));
        let back_rows = self
            .calendar_rows(
                every(&back_months, &|code, month| {
                    query(destination, code, month, false)
                }),
                &mut lookups,
            )
            .await;
        let back = cheapest_by(&back_rows, returning, |row| row.depart);
        let by_pair: HashMap<DatePair, i64> = pairs
            .iter()
            .filter_map(|p| pair_score(p, &exact, &out, &back).map(|score| (*p, score)))
            .collect();
        tracing::info!(
            scored = by_pair.len(),
            exact = pairs.iter().filter(|p| exact.contains_key(p)).count(),
            total = pairs.len(),
            "date pairs scored from cached prices"
        );
        Scored { by_pair, lookups }
    }

    async fn calendar_rows(
        &self,
        queries: Vec<CalendarQuery>,
        lookups: &mut Lookups,
    ) -> Vec<DatePrice> {
        let Some(calendar) = &self.calendar else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        for query in queries {
            match calendar.calendar(&query).await {
                Ok(found) => {
                    lookups.succeeded += 1;
                    rows.extend(found);
                }
                Err(e) => {
                    tracing::warn!(
                        origin = %query.origin,
                        month = %query.month,
                        error = %e,
                        "calendar lookup failed during pruning"
                    );
                    lookups.first_error.get_or_insert_with(|| e.to_string());
                }
            }
        }
        rows
    }
}

#[derive(Debug, Default)]
pub(crate) struct Lookups {
    succeeded: usize,
    first_error: Option<String>,
}

impl Lookups {
    pub(crate) fn record(&mut self, outcome: Result<(), String>) {
        match outcome {
            Ok(()) => self.succeeded += 1,
            Err(e) => {
                self.first_error.get_or_insert(e);
            }
        }
    }

    pub(crate) fn failure(&self) -> Option<&str> {
        self.first_error.as_deref().filter(|_| self.succeeded == 0)
    }
}

#[derive(Debug, Default)]
struct Scored {
    by_pair: HashMap<DatePair, i64>,
    lookups: Lookups,
}

fn cheapest_by<K: Hash + Eq>(
    rows: &[DatePrice],
    keep: impl Fn(&DatePrice) -> bool,
    key: impl Fn(&DatePrice) -> K,
) -> HashMap<K, i64> {
    let mut best: HashMap<K, i64> = HashMap::new();
    for row in rows.iter().filter(|row| keep(row)) {
        let price = best.entry(key(row)).or_insert(row.price);
        *price = (*price).min(row.price);
    }
    best
}

fn pair_score(
    pair: &DatePair,
    exact: &HashMap<DatePair, i64>,
    out: &HashMap<NaiveDate, i64>,
    back: &HashMap<NaiveDate, i64>,
) -> Option<i64> {
    if let Some(price) = exact.get(pair) {
        return Some(*price);
    }
    let leaving = *out.get(&pair.depart)?;
    match pair.ret {
        None => Some(leaving),
        Some(ret) => back.get(&ret).map(|returning| leaving + returning),
    }
}

fn worth_its_own_search(prefs: &Preferences, code: &str) -> bool {
    matches!(
        prefs.home.tier_of(code),
        Some(AirportTier::Preferred | AirportTier::Acceptable { .. })
    )
}

fn chosen_prefs<'a>(
    strict: &'a Preferences,
    any_stops: Option<&'a Preferences>,
    stops_relaxed: bool,
) -> &'a Preferences {
    any_stops.filter(|_| stops_relaxed).unwrap_or(strict)
}

fn nothing_usable(pair: &PairResult) -> bool {
    pair.ranked.is_empty() && pair.error.as_deref().is_none_or(|e| e == EMPTY_MESSAGE)
}

fn stops_warning(max: u8) -> String {
    match max {
        0 => "No nonstop flights found, so these include stops".into(),
        1 => "No flights with at most 1 stop found, so these include more stops".into(),
        n => format!("No flights with at most {n} stops found, so these include more stops"),
    }
}

fn within_limit_warning(max: u8) -> String {
    match max {
        0 => "No nonstop trips found; this search is limited to nonstop flights".into(),
        1 => "No trips with at most 1 stop each way found; this search is limited to 1 stop".into(),
        n => format!(
            "No trips with at most {n} stops each way found; this search is limited to {n} stops"
        ),
    }
}

fn nothing_within_limit(outcome: &SearchOutcome) -> bool {
    let only_empty = |p: &PairResult| {
        p.error
            .as_deref()
            .is_none_or(|e| e == EMPTY_MESSAGE || e == NOTHING_IN_WINDOW)
    };
    outcome
        .trip_errors
        .iter()
        .all(|e| e.ends_with(EMPTY_MESSAGE))
        && outcome.pairs.iter().all(only_empty)
        && !outcome.trips.iter().any(|t| t.trip.is_complete())
}

fn query_for(
    prefs: &Preferences,
    origin: &str,
    trip: SearchShape<'_>,
    dates: DatePair,
) -> SearchQuery {
    SearchQuery {
        origin: origin.to_string(),
        destination: trip.destination.to_string(),
        dates,
        cabin: trip.cabin,
        passengers: trip.passengers,
        max_stops: prefs.max_stops,
        currency: prefs.currency.clone(),
    }
}

fn with_links(mut it: Itinerary, query: &SearchQuery) -> Itinerary {
    if query.dates.ret.is_some() {
        it.selected_url = Some(return_options_url(query, &it.segments));
    } else {
        it.booking_url = Some(booking_url(query, &it.segments, None));
    }
    it
}

fn keep_outbounds_within(pairs: &mut [PairResult], window: &LegTimes) -> bool {
    if window.is_empty() {
        return false;
    }
    let fits = |r: &Ranked| window.distance(&r.itinerary) == 0;
    let any_fit = pairs.iter().any(|p| p.ranked.iter().any(fits));
    let all: usize = pairs.iter().map(|p| p.ranked.len()).sum();
    if all == 0 {
        return false;
    }
    if any_fit {
        for pair in pairs.iter_mut() {
            let had_rows = !pair.ranked.is_empty();
            pair.ranked.retain(fits);
            refresh_after_window(pair, had_rows);
        }
        return false;
    }
    let mut closest: Vec<(i64, i64, usize, usize)> = pairs
        .iter()
        .enumerate()
        .flat_map(|(p, pair)| {
            pair.ranked
                .iter()
                .enumerate()
                .map(move |(i, r)| (window.distance(&r.itinerary), r.cost.effective, p, i))
        })
        .collect();
    closest.sort();
    closest.truncate(CLOSEST_KEPT);
    for (p, pair) in pairs.iter_mut().enumerate() {
        let had_rows = !pair.ranked.is_empty();
        let kept = std::mem::take(&mut pair.ranked)
            .into_iter()
            .enumerate()
            .filter(|(i, _)| closest.iter().any(|c| c.2 == p && c.3 == *i))
            .map(|(_, r)| r)
            .collect();
        pair.ranked = apply_hard_window(kept, window).0;
        refresh_after_window(pair, had_rows);
    }
    true
}

const CLOSEST_KEPT: usize = 3;
const NOTHING_IN_WINDOW: &str = "No flights in your times";

fn within_window(pair: &PairResult, window: &LegTimes) -> PairResult {
    let mut shown = pair.clone();
    if !window.is_empty() {
        let had_rows = !shown.ranked.is_empty();
        shown.ranked.retain(|r| window.distance(&r.itinerary) == 0);
        refresh_after_window(&mut shown, had_rows);
    }
    shown
}

fn refresh_after_window(pair: &mut PairResult, had_rows: bool) {
    pair.cheapest = pair.ranked.iter().map(|r| r.itinerary.price.amount).min();
    if had_rows && pair.ranked.is_empty() && pair.error.is_none() {
        pair.error = Some(NOTHING_IN_WINDOW.into());
    }
}

fn keep_returns_within(ranked: Vec<RankedTrip>, window: &LegTimes) -> (Vec<RankedTrip>, bool) {
    if window.is_empty() || ranked.is_empty() {
        return (ranked, false);
    }
    let mut groups: Vec<Vec<RankedTrip>> = Vec::new();
    for trip in ranked {
        let same_outbound = groups.iter_mut().find(|g| {
            g[0].trip.dates == trip.trip.dates
                && g[0].trip.outbound.segments == trip.trip.outbound.segments
        });
        match same_outbound {
            Some(group) => group.push(trip),
            None => groups.push(vec![trip]),
        }
    }
    let mut every_group_fell_back = true;
    let mut kept = Vec::new();
    for group in groups {
        let (within, fell_back) = apply_return_window(group, window);
        every_group_fell_back &= fell_back;
        kept.extend(within);
    }
    kept.sort_by_key(|r| {
        (
            r.cost.effective,
            r.trip.price.amount,
            r.trip.total_minutes(),
        )
    });
    (kept, every_group_fell_back)
}

fn top_outbounds(pairs: &[PairResult], keep: usize) -> Vec<(DatePair, &Ranked)> {
    let mut all: Vec<(DatePair, &Ranked)> = pairs
        .iter()
        .flat_map(|p| p.ranked.iter().map(move |r| (p.dates, r)))
        .collect();
    all.sort_by_key(|(_, r)| r.cost.effective);
    all.truncate(keep);
    all
}

fn outbound_only(dates: DatePair, ranked: &Ranked) -> TripOption {
    let outbound = &ranked.itinerary;
    TripOption {
        dates,
        booking_url: outbound.link().unwrap_or_default().to_string(),
        price: outbound.price.clone(),
        outbound: outbound.clone(),
        ret: None,
    }
}

fn attach_booking_urls(pairs: &mut [PairResult], trips: &[RankedTrip]) {
    for trip in trips.iter().filter(|t| t.trip.ret.is_some()) {
        let matching = pairs
            .iter_mut()
            .filter(|p| p.dates == trip.trip.dates)
            .flat_map(|p| p.ranked.iter_mut())
            .find(|r| r.itinerary.segments == trip.trip.outbound.segments);
        if let Some(ranked) = matching
            && ranked.itinerary.booking_url.is_none()
        {
            ranked.itinerary.booking_url = Some(trip.trip.booking_url.clone());
        }
    }
}

fn choose(pairs: &[DatePair], scores: &HashMap<DatePair, i64>, keep: usize) -> Vec<DatePair> {
    let mut scored: Vec<(i64, DatePair)> = pairs
        .iter()
        .filter_map(|p| scores.get(p).map(|score| (*score, *p)))
        .collect();
    scored.sort();
    scored.truncate(keep);
    let unscored: Vec<DatePair> = pairs
        .iter()
        .filter(|p| !scores.contains_key(p))
        .copied()
        .collect();
    let mut kept: Vec<DatePair> = scored.into_iter().map(|(_, p)| p).collect();
    kept.extend(evenly_spaced(&unscored, keep - kept.len()));
    kept.sort();
    kept
}

fn evenly_spaced(pairs: &[DatePair], keep: usize) -> Vec<DatePair> {
    if keep >= pairs.len() {
        return pairs.to_vec();
    }
    if keep <= 1 {
        return pairs.iter().take(keep).copied().collect();
    }
    let last = pairs.len() - 1;
    let steps = keep - 1;
    (0..keep)
        .map(|i| pairs[(i * last + steps / 2) / steps])
        .collect()
}

fn insight_for(ranked: &[Ranked], insights: Vec<(&str, PriceInsight)>) -> Option<PriceInsight> {
    let best_origin = ranked.first().map(|r| r.itinerary.origin());
    let from_best = insights
        .iter()
        .position(|(origin, _)| Some(*origin) == best_origin)
        .unwrap_or(0);
    insights
        .into_iter()
        .nth(from_best)
        .map(|(_, insight)| insight)
}

pub(crate) fn home_origins(prefs: &Preferences) -> Vec<String> {
    prefs
        .home
        .airports
        .iter()
        .filter(|a| a.tier != AirportTier::Never)
        .map(|a| a.code.clone())
        .collect()
}

pub(crate) fn distinct_months(pairs: &[DatePair]) -> Vec<NaiveDate> {
    months_of(pairs.iter().map(|p| p.depart))
}

pub(crate) fn months_of(days: impl Iterator<Item = NaiveDate>) -> Vec<NaiveDate> {
    let mut months: Vec<NaiveDate> = days.filter_map(|day| day.with_day(1)).collect();
    months.sort();
    months.dedup();
    months
}
