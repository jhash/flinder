use std::future::Future;
use std::sync::Arc;

use anyhow::Context;
use flinder_analytics::Band;
use flinder_core::dates::{date_spec_text, parse_date_spec, parse_trip_dates};
use flinder_core::multi::{MAX_LEGS, attach_stays, parse_place, parse_stay};
use flinder_core::{
    Cabin, LegSpec, LegTimes, MultiCityQuery, Passengers, Preferences, RankedMultiCity, RankedTrip,
    ReturnSpec, TimeWindow, TripDates, TripTimes, check_stop_limit,
};
use flinder_engine::{
    DEFAULT_MULTI_CITY_REQUESTS, Engine, ExploreRequest, HistoryInsights, LatestBest,
    MultiCityOutcome, SearchOutcome, SearchRequest, latest_best, observed_price, prefs_edit,
};
use flinder_store::{NewTrip, Observation, Trip};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::{ServerHandler, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

const DEFAULT_LIMIT: usize = 5;

type ToolText = Result<String, String>;

#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CabinArg {
    #[default]
    Economy,
    PremiumEconomy,
    Business,
    First,
}

impl From<CabinArg> for Cabin {
    fn from(cabin: CabinArg) -> Self {
        match cabin {
            CabinArg::Economy => Cabin::Economy,
            CabinArg::PremiumEconomy => Cabin::PremiumEconomy,
            CabinArg::Business => Cabin::Business,
            CabinArg::First => Cabin::First,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchArgs {
    /// Destination airport code, for example LIS.
    pub to: String,
    /// Origin airport code. Omit to search from the user's home airports.
    pub from: Option<String>,
    /// Departure date spec: YYYY-MM-DD, a..b for a range, or date~N for plus or minus N days.
    pub depart: String,
    /// Return date spec, same format as depart. Omit for one way. Cannot be combined with nights.
    #[serde(rename = "return")]
    pub ret: Option<String>,
    /// Trip length in nights, either N or MIN-MAX. Cannot be combined with return.
    pub nights: Option<String>,
    pub cabin: Option<CabinArg>,
    /// Number of adult passengers, 1-9. Omit to use the user's saved default.
    pub adults: Option<u8>,
    /// Number of child passengers (2-11 years). Omit to use the user's saved default.
    pub children: Option<u8>,
    /// Maximum rows to return from search_flights, default 5.
    pub limit: Option<usize>,
    /// Minimum nights away, 1-60. Needs a return or nights.
    pub min_nights: Option<u16>,
    /// Hard time windows, for example {"outbound": {"depart": "12:00-"}, "ret": {"arrive": "-22:00"}}. Each window is HH:MM-HH:MM with either side optional; flights outside are dropped unless none fit.
    pub times: Option<TimesArg>,
    /// Most stops on each leg, 0-2 (0 is nonstop only). A hard limit: flights with more stops on either leg are never returned, and if none fit the results are empty with a warning. Omit to use the max_stops preference, which widens to more stops when nothing fits.
    pub max_stops: Option<u8>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExploreArgs {
    /// Departure date spec: YYYY-MM-DD, a..b for a range, or date~N for plus or minus N days.
    pub depart: String,
    /// Return date spec, same format as depart. Cannot be combined with nights.
    #[serde(rename = "return")]
    pub ret: Option<String>,
    /// Trip length in nights, either N or MIN-MAX. Cannot be combined with return.
    pub nights: Option<String>,
    /// Only include destinations at or below this price per person, in whole dollars.
    pub max_price: Option<i64>,
    /// Number of adult passengers, 1-9. Omit to use the user's saved default. Live and cached prices are both totals for the whole party.
    pub adults: Option<u8>,
    /// Number of child passengers (2-11 years). Omit to use the user's saved default.
    pub children: Option<u8>,
    /// Optional shortlist of destination airport codes, for example warm places like ["MIA", "SJU", "CUN"]. Only these are considered; cached prices are used where they exist and every listed destination without one is checked live on the first requested date pair.
    pub destinations: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TrackArgs {
    /// Destination airport code.
    pub to: String,
    /// Origin airport code. Omit to track from the user's home airports.
    pub from: Option<String>,
    /// Departure date spec: YYYY-MM-DD, a..b for a range, or date~N for plus or minus N days.
    pub depart: String,
    /// Return date spec, same format as depart. Cannot be combined with nights.
    #[serde(rename = "return")]
    pub ret: Option<String>,
    /// Trip length in nights, either N or MIN-MAX. Cannot be combined with return.
    pub nights: Option<String>,
    /// Display name for the trip.
    pub name: Option<String>,
    /// Alert when the total price for the party drops to or below this many whole dollars.
    pub target_price: Option<i64>,
    /// Number of adult passengers, 1-9. Omit to use the user's saved default.
    pub adults: Option<u8>,
    /// Number of child passengers (2-11 years). Omit to use the user's saved default.
    pub children: Option<u8>,
    /// Minimum nights away, 1-60. Needs a return or nights.
    pub min_nights: Option<u16>,
    /// Hard time windows, for example {"outbound": {"depart": "12:00-"}, "ret": {"arrive": "-22:00"}}. Each window is HH:MM-HH:MM with either side optional; flights outside are dropped unless none fit.
    pub times: Option<TimesArg>,
    /// Cabin class, default economy.
    pub cabin: Option<CabinArg>,
    /// Most stops on each leg for this trip, 0-2 (0 is nonstop only), as a hard limit on every check. Omit to follow the max_stops preference, which widens to more stops when nothing fits.
    pub max_stops: Option<u8>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateTripArgs {
    /// Id of the tracked trip to change, as returned by track_trip or list_trips.
    pub trip_id: i64,
    /// New display name.
    pub name: Option<String>,
    /// New origin airport code. Pass "" or "home" to track from the user's home airports.
    pub from: Option<String>,
    /// New destination airport code.
    pub to: Option<String>,
    /// New departure date spec: YYYY-MM-DD, a..b for a range, or date~N for plus or minus N days.
    pub depart: Option<String>,
    /// New return date spec, same format as depart. Replaces any nights.
    #[serde(rename = "return")]
    pub ret: Option<String>,
    /// New trip length in nights, N or MIN-MAX. Replaces any return.
    pub nights: Option<String>,
    /// true makes the trip one way, dropping its return and nights.
    pub one_way: Option<bool>,
    /// New minimum nights away, 1-60. Needs a return or nights.
    pub min_nights: Option<u16>,
    /// New number of adult passengers, 1-9, for example 1 to make the trip for one person.
    pub adults: Option<u8>,
    /// New number of child passengers (2-11 years).
    pub children: Option<u8>,
    pub cabin: Option<CabinArg>,
    /// New alert threshold for the party total in whole dollars, or null to remove it.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Option<i64>")]
    pub target_price: Option<Option<i64>>,
    /// New hard time windows, replacing the old ones entirely; {} removes them.
    pub times: Option<TimesArg>,
    /// New stop limit for this trip: most stops on each leg, 0-2, as a hard limit. null removes it so the trip follows the max_stops preference again; omit to keep the current limit.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Option<u8>")]
    pub max_stops: Option<Option<u8>>,
}

fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteTripArgs {
    /// One trip id to delete.
    pub trip_id: Option<i64>,
    /// Several trip ids to delete in one call, for example [12, 13, 14]. Each gets its own result.
    pub trip_ids: Option<Vec<i64>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetActiveArgs {
    /// One trip id.
    pub trip_id: Option<i64>,
    /// Several trip ids in one call, for example [12, 13, 14]. Each gets its own result.
    pub trip_ids: Option<Vec<i64>>,
    /// false pauses the trips (no scheduled checks or alerts), true resumes them.
    pub active: bool,
}

fn requested_ids(trip_id: Option<i64>, trip_ids: Option<&[i64]>) -> anyhow::Result<Vec<i64>> {
    let mut ids: Vec<i64> = Vec::new();
    for id in trip_id.iter().chain(trip_ids.into_iter().flatten()) {
        if !ids.contains(id) {
            ids.push(*id);
        }
    }
    anyhow::ensure!(!ids.is_empty(), "pass trip_id or trip_ids");
    Ok(ids)
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct LegTimesArg {
    /// Departure window, HH:MM-HH:MM, 12:00- or -09:00. Empty for none.
    pub depart: Option<String>,
    /// Arrival window in the same form. Empty for none.
    pub arrive: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct TimesArg {
    pub outbound: Option<LegTimesArg>,
    /// Return leg windows.
    pub ret: Option<LegTimesArg>,
}

fn trip_times(arg: Option<&TimesArg>) -> anyhow::Result<TripTimes> {
    let Some(arg) = arg else {
        return Ok(TripTimes::default());
    };
    Ok(TripTimes {
        outbound: leg_times(arg.outbound.as_ref())?,
        ret: leg_times(arg.ret.as_ref())?,
    })
}

fn leg_times(arg: Option<&LegTimesArg>) -> anyhow::Result<LegTimes> {
    let Some(arg) = arg else {
        return Ok(LegTimes::default());
    };
    Ok(LegTimes {
        depart: window(arg.depart.as_deref())?,
        arrive: window(arg.arrive.as_deref())?,
    })
}

fn window(text: Option<&str>) -> anyhow::Result<TimeWindow> {
    let window = TimeWindow::parse(text.unwrap_or_default())?;
    window.check()?;
    Ok(window)
}

fn trip_dates(
    depart: &str,
    ret: Option<&str>,
    nights: Option<&str>,
    min_nights: Option<u16>,
) -> anyhow::Result<TripDates> {
    let min_nights = min_nights.map(|n| n.to_string());
    parse_trip_dates(depart, ret, nights, min_nights.as_deref())
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TripArgs {
    /// Id of a tracked trip, as returned by track_trip or list_trips.
    pub trip_id: i64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetPreferencesArgs {
    /// The complete Preferences object, in the shape returned by get_preferences.
    pub preferences: Value,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MultiCityLegArg {
    /// Origin airport code, up to 3 separated by commas, or home. Omit for the user's home airports.
    pub from: Option<String>,
    /// Destination airport code, up to 3 separated by commas, or home. It must share an airport with the next leg's origin.
    pub to: String,
    /// Departure date spec: YYYY-MM-DD, a..b for a range, or date~N. Required on the first leg; later legs may omit it when a stay at their origin is given.
    pub depart: Option<String>,
    /// Hard time windows for this leg, for example {"depart": "07:00-12:00", "arrive": "-22:00"}. Flights outside are dropped unless none fit, and the Google links carry them as the Times filter.
    pub times: Option<LegTimesArg>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StayArg {
    /// Airport of the stop, which must be the origin of a later leg, for example LAX.
    pub at: String,
    /// Nights at that stop, N or MIN-MAX, counted from the day the previous leg lands.
    pub nights: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MultiCityArgs {
    /// Legs in travel order, 2 to 6.
    pub legs: Vec<MultiCityLegArg>,
    /// Stays between legs, for example a few nights with family in LAX.
    pub stays: Option<Vec<StayArg>>,
    /// Adult passengers, 1-9. Omit to use the user's saved default.
    pub adults: Option<u8>,
    /// Child passengers. Omit to use the user's saved default.
    pub children: Option<u8>,
    pub cabin: Option<CabinArg>,
    /// Maximum itineraries to return per list, default 5, at most 10.
    pub limit: Option<usize>,
}

const MAX_MULTI_CITY_ROWS: usize = 10;
const SEPARATE_TICKETS_WARNING: &str =
    "separate tickets: no protection if a leg is delayed; add buffer";
const ONE_TICKET_NOTE: &str = "Every leg is on one airline, so booking_url opens Google's multi-city booking page for exactly these flights as one ticket and Google shows that price (often below the separate-ticket total). flinder cannot price multi-city tickets itself, so price is null.";

#[derive(Clone)]
pub struct FlinderServer {
    engine: Arc<Engine>,
    tool_router: ToolRouter<Self>,
}

#[tool_router]
impl FlinderServer {
    pub fn new(engine: Arc<Engine>) -> Self {
        Self {
            engine,
            tool_router: Self::tool_router(),
        }
    }

    #[tool(
        description = "Search flights and return the best complete trips (outbound and return together), ranked by effective cost (price plus the value of time, stops, airline, red-eye and late-arrival preferences). Pass adults and children for the travelling party; omitted counts use the user's saved defaults. Prices are totals for the whole party (see prices and per_person), and the booking links open Google with the same party. The first result has best: true. Each result carries both legs, the round-trip price, the cost breakdown and a booking_url that opens Google's booking page for exactly that trip; always give the user the booking_url of each trip you recommend so they can book it in one click. When complete is false the return could not be chosen and the link opens Google with that outbound selected. google_url lists all flights on the route, with any times set as Google's Times filter (rounded out to whole hours). Optional min_nights skips shorter trips, and times sets hard windows: flights outside are dropped, and if none fit the closest are kept with an \"Outside your times\" note and a warning. max_stops (0-2) is a hard per-leg stop limit for this search: nothing with more stops on either leg comes back, and if nothing fits the results are empty with a warning; without it the user's max_stops preference applies and widens to more stops (with a warning) when nothing fits.",
        annotations(read_only_hint = true)
    )]
    async fn search_flights(&self, Parameters(args): Parameters<SearchArgs>) -> ToolText {
        into_tool_text(async {
            let limit = args.limit.unwrap_or(DEFAULT_LIMIT);
            let (party, outcome) = self.run_search(&args).await?;
            let results: Vec<Value> = outcome
                .trips
                .iter()
                .take(limit)
                .enumerate()
                .map(|(i, trip)| trip_result(trip, i == 0, &party))
                .collect();
            Ok(json!({
                "passengers": party,
                "prices": party.total_label(),
                "results": results,
                "errors": pair_errors(&outcome),
                "return_errors": outcome.trip_errors,
                "google_url": outcome.google_url,
                "warnings": outcome.warnings,
            }))
        })
        .await
    }

    #[tool(
        description = "Compare flexible dates for the travelling party (adults and children default to the user's saved defaults; prices are party totals): for every departure and return combination in the given specs, return the cheapest price, the top-ranked option and a booking_url for that pair, with the pair holding the overall best trip first (best: true) and the rest sorted by effective cost. Use this to find the cheapest days to fly, and give the user the booking_url of any pair you recommend. cheapest_days lists the cached Travelpayouts one-way price per adult per departure day across the requested months (date, price, stops, in_window, origin, destination); those prices can be days old and run below live fares, so treat them as a guide to which days are cheap, not as quotes. min_nights, times and max_stops work as in search_flights.",
        annotations(read_only_hint = true)
    )]
    async fn flexible_dates(&self, Parameters(args): Parameters<SearchArgs>) -> ToolText {
        into_tool_text(async {
            let (party, request) = self.search_request(&args).await?;
            let outcome = self.engine.search(&request).await?;
            let (cheapest_days, cheapest_days_error) =
                match self.engine.cheapest_days(&request).await {
                    Ok(days) => (days, None),
                    Err(e) => (Vec::new(), Some(format!("{e:#}"))),
                };
            let best_trip = outcome.trips.first();
            let mut pairs: Vec<_> = outcome.pairs.iter().collect();
            pairs.sort_by_key(|p| {
                (
                    best_trip.is_none_or(|t| t.trip.dates != p.dates),
                    p.ranked.is_empty(),
                    p.ranked.first().map(|r| r.cost.effective),
                )
            });
            let pairs: Vec<Value> = pairs
                .into_iter()
                .map(|p| {
                    let trip = outcome.trips.iter().find(|t| t.trip.dates == p.dates);
                    let booking_url = trip
                        .map(|t| t.trip.booking_url.as_str())
                        .or_else(|| p.ranked.first().and_then(|r| r.itinerary.link()));
                    json!({
                        "best": best_trip.is_some_and(|t| t.trip.dates == p.dates),
                        "dates": p.dates,
                        "cheapest": p.cheapest,
                        "top_option": p.ranked.first(),
                        "trip": trip.map(|t| trip_result(t, false, &party)),
                        "booking_url": booking_url,
                        "insight": p.insight,
                        "error": p.error,
                    })
                })
                .collect();
            Ok(json!({
                "passengers": party,
                "prices": party.total_label(),
                "pairs": pairs,
                "best": best_trip.map(|t| trip_result(t, true, &party)),
                "google_url": outcome.google_url,
                "warnings": outcome.warnings,
                "cheapest_days": cheapest_days,
                "cheapest_days_error": cheapest_days_error,
            }))
        })
        .await
    }

    #[tool(
        description = "Plan a multi-city trip, for example NYC to LAX for a few days with family, then somewhere warm, then home. Give legs in order (from omitted or home means the user's home airports) and stays at stops in nights, which derive the next leg's dates. Pass adults and children for the travelling party; omitted counts use the user's saved defaults, and prices are party totals with per_person figures. Each leg is searched as one-way flights ranked with the user's preferences. Two lists come back, best first. one_ticket: itineraries with every leg on one airline; booking_url opens Google's multi-city booking page for exactly those flights as a single ticket (Google shows that price; flinder cannot price it, so price is null and separate_tickets_price is the one-way total for comparison). separate_tickets: the best separate one-way tickets per leg with the summed price, cost breakdown, one booking_url per leg, and a warning that separate tickets have no protection if a leg is delayed (legs on separate tickets never share a day unless the user's separate_ticket_buffer_hours preference allows it). one_ticket_search_url opens Google's multi-city search for those dates to price any combination as one ticket. Each leg takes optional times (depart and arrive windows, HH:MM-HH:MM with either side optional): flights outside are dropped, and if none fit a leg the closest are kept with an \"Outside your times\" note and a warning. google_url, search_url and one_ticket_search_url open Google with those windows set as its Times filter for each leg, rounded out to whole hours (Google filters by the hour), so pass the user's preferred times (get_preferences times) as leg windows when they ask for a link with their times. Show both options side by side with their links and repeat the warning. requests counts the Google searches made.",
        annotations(read_only_hint = true)
    )]
    async fn multi_city(&self, Parameters(args): Parameters<MultiCityArgs>) -> ToolText {
        into_tool_text(async {
            let limit = args.limit.unwrap_or(DEFAULT_LIMIT).min(MAX_MULTI_CITY_ROWS);
            let party = self.engine.passengers(args.adults, args.children).await?;
            let query = multi_city_query(args, party)?;
            let outcome = self
                .engine
                .multi_city(&query, DEFAULT_MULTI_CITY_REQUESTS)
                .await?;
            Ok(multi_city_json(&outcome, &party, limit))
        })
        .await
    }

    #[tool(
        description = "Explore where to go: find the cheapest destinations from the user's home airports for the given dates, optionally under a maximum price, for the travelling party (adults and children default to the user's saved preferences). Cached Travelpayouts prices pick the candidates (any cached trip departing in the window counts, whatever its return); each is then checked live on the requested date pair closest to the cached dates (dates), with the cached trip in cached_dates. cached_price is the Travelpayouts per-person price times the adults and children and cache says how it relates: same_dates, other_dates (cached for cached_dates, a different trip length), month_fallback (nothing cached departs in the window, so the destination was picked from the month's cheapest and has no cached_price) or not_cached (a shortlisted place checked live only). Pass destinations to check a shortlist the user describes, such as warm places, in one call.",
        annotations(read_only_hint = true)
    )]
    async fn explore(&self, Parameters(args): Parameters<ExploreArgs>) -> ToolText {
        into_tool_text(async {
            let destinations = args.destinations.map(|list| {
                list.iter()
                    .map(|code| code.trim().to_ascii_uppercase())
                    .collect::<Vec<_>>()
            });
            if self.engine.calendar.is_none()
                && destinations.is_none()
                && self.engine.store.watchlist().await?.is_empty()
            {
                anyhow::bail!(
                    "explore needs cached prices: add travelpayouts_token to flinder's config.toml and restart this MCP server, or pass destinations to check a shortlist live"
                );
            }
            let party = self.engine.passengers(args.adults, args.children).await?;
            let request = ExploreRequest {
                dates: parse_trip_dates(&args.depart, args.ret.as_deref(), args.nights.as_deref(), None)?,
                max_price: args.max_price,
                destinations,
                adults: party.adults,
                children: party.children,
            };
            let hits = self.engine.explore(&request).await?;
            Ok(serde_json::to_value(hits)?)
        })
        .await
    }

    #[tool(
        description = "Start tracking a NEW trip so its price is checked on a schedule and the user is alerted to drops. Check list_trips first: to change an existing trip's dates, route, party (for example \"make this 1 person\"), cabin, times or target, use update_trip instead, and to stop watching one use set_trip_active or delete_trip, so duplicate trips don't pile up. The party (adults, children) defaults to the user's saved defaults and is used for every check and link; target_price compares against the party total. Optional min_nights and times (as in search_flights) apply to every check. Optional max_stops (0-2) is this trip's own hard stop limit per leg, used by every check instead of the user's max_stops preference and never widened; omit it to follow the preference. Returns the full created trip record, including its id (max_stops is null when the trip follows the preference)."
    )]
    async fn track_trip(&self, Parameters(args): Parameters<TrackArgs>) -> ToolText {
        into_tool_text(async {
            let dates = trip_dates(
                &args.depart,
                args.ret.as_deref(),
                args.nights.as_deref(),
                args.min_nights,
            )?;
            let times = trip_times(args.times.as_ref())?;
            let max_stops = args.max_stops.map(check_stop_limit).transpose()?;
            let passengers = self.engine.passengers(args.adults, args.children).await?;
            let origin = args.from.as_deref().map(origin_code).unwrap_or_default();
            let destination = args.to.trim().to_ascii_uppercase();
            let name = args
                .name
                .unwrap_or_else(|| default_trip_name(&origin, &destination));
            let id = self
                .engine
                .store
                .add_trip(NewTrip {
                    max_stops,
                    name,
                    origin,
                    destination,
                    dates,
                    cabin: args.cabin.unwrap_or_default().into(),
                    passengers,
                    target_price: args.target_price,
                    alert_below_typical: true,
                    alert_drop_pct: None,
                    times,
                })
                .await?;
            let trip = self.existing_trip(id).await?;
            Ok(trip_json(&trip, None))
        })
        .await
    }

    #[tool(
        description = "Read one tracked trip's full configuration (name, route, dates, min_nights, times, max_stops (null means it follows the max_stops preference), party, cabin, target_price, alert settings, active) plus the best price from its latest check. Use it to confirm what a trip watches before changing it. Unknown ids are an error.",
        annotations(read_only_hint = true)
    )]
    async fn get_trip(&self, Parameters(args): Parameters<TripArgs>) -> ToolText {
        into_tool_text(async {
            let (trip, observations) = self.trip_with_observations(args.trip_id).await?;
            Ok(trip_json(&trip, latest_best(&observations)))
        })
        .await
    }

    #[tool(
        description = "Edit an existing tracked trip in place. Use this, not track_trip, when the user wants to change the dates (\"move it to the 3rd\", \"make it 10 nights\"), the route, the party (\"make this 1 person\"), cabin, times, stop limit, target price or name of a trip they already track. Only the fields passed change; everything else is kept. return and nights replace each other, and one_way: true drops both. max_stops: 0-2 sets the trip's own hard stop limit per leg, max_stops: null removes it so the trip follows the user's max_stops preference again, and omitting max_stops keeps it. When the route, dates, party, cabin, times or max_stops change, the trip's old observations and sent-alert records are deleted (history_reset: true) because those prices are no longer comparable; renaming or changing target_price keeps them. Returns the updated trip, the fields that changed and history_reset. Unknown ids are an error."
    )]
    async fn update_trip(&self, Parameters(args): Parameters<UpdateTripArgs>) -> ToolText {
        into_tool_text(async {
            anyhow::ensure!(
                args.has_changes(),
                "nothing to update: pass at least one field to change besides trip_id"
            );
            let before = self.existing_trip(args.trip_id).await?;
            let after = updated_trip(&before, &args)?;
            let changed = changed_fields(&before, &after);
            let reset = history_breaks(&before, &after);
            let found = self
                .engine
                .store
                .update_trip(before.id, &after, reset)
                .await?;
            anyhow::ensure!(found, "no trip with id {}", before.id);
            let (trip, observations) = self.trip_with_observations(before.id).await?;
            Ok(json!({
                "trip": trip_json(&trip, latest_best(&observations)),
                "changed": changed,
                "history_reset": reset,
            }))
        })
        .await
    }

    #[tool(
        description = "Pause or resume tracked trips without deleting them. active: false is how to \"stop watching\", \"pause\" or \"mute\" a trip: paused trips skip every scheduled check and send no alerts, and keep their history. active: true resumes them. Pass trip_id for one trip or trip_ids for several at once. Returns a result per id with status updated, not_found or error; if no id succeeds the call is an error."
    )]
    async fn set_trip_active(&self, Parameters(args): Parameters<SetActiveArgs>) -> ToolText {
        into_tool_text(async {
            let ids = requested_ids(args.trip_id, args.trip_ids.as_deref())?;
            let mut results = Vec::with_capacity(ids.len());
            for id in ids {
                let result = match self.engine.store.set_trip_active(id, args.active).await {
                    Ok(true) => json!({"trip_id": id, "status": "updated", "active": args.active}),
                    Ok(false) => not_found(id),
                    Err(e) => error_result(id, &e),
                };
                results.push(result);
            }
            bulk_outcome(results, "updated")
        })
        .await
    }

    #[tool(
        description = "Permanently delete tracked trips: use this to \"remove\", \"delete\" or \"get rid of\" watchers, including duplicates. Deletes each trip with its observations and sent-alert records (Google's route price history is shared between trips and kept). Cannot be undone; to stop watching but keep the history, use set_trip_active with active: false. Pass trip_id for one trip or trip_ids for several at once. Returns a result per id with status deleted, not_found or error; if no id succeeds the call is an error.",
        annotations(destructive_hint = true)
    )]
    async fn delete_trip(&self, Parameters(args): Parameters<DeleteTripArgs>) -> ToolText {
        into_tool_text(async {
            let ids = requested_ids(args.trip_id, args.trip_ids.as_deref())?;
            let mut results = Vec::with_capacity(ids.len());
            for id in ids {
                let name = self
                    .engine
                    .store
                    .get_trip(id)
                    .await
                    .ok()
                    .flatten()
                    .map(|t| t.name);
                let result = match self.engine.store.delete_trip(id).await {
                    Ok(true) => json!({"trip_id": id, "status": "deleted", "name": name}),
                    Ok(false) => not_found(id),
                    Err(e) => error_result(id, &e),
                };
                results.push(result);
            }
            bulk_outcome(results, "deleted")
        })
        .await
    }

    #[tool(
        description = "List tracked trips with the best price found by each trip's most recent check.",
        annotations(read_only_hint = true)
    )]
    async fn list_trips(&self) -> ToolText {
        into_tool_text(async {
            let trips = self.engine.store.list_trips(false).await?;
            let mut rows = Vec::with_capacity(trips.len());
            for trip in &trips {
                let observations = self.engine.store.observations(trip.id).await?;
                rows.push(trip_json(trip, latest_best(&observations)));
            }
            Ok(Value::Array(rows))
        })
        .await
    }

    #[tool(
        description = "Price history for a tracked trip: a merged daily series of the lowest observed and Google-reported prices, plus the typical price band.",
        annotations(read_only_hint = true)
    )]
    async fn price_history(&self, Parameters(args): Parameters<TripArgs>) -> ToolText {
        into_tool_text(async {
            let (trip, observations) = self.trip_with_observations(args.trip_id).await?;
            let series = self.engine.trip_series(&trip, &observations).await?;
            let prices: Vec<i64> = observations.iter().filter_map(observed_price).collect();
            let typical = observations
                .iter()
                .rev()
                .find_map(|o| o.typical_low.zip(o.typical_high));
            let band: Option<Band> =
                flinder_analytics::band(typical.map(|t| t.0), typical.map(|t| t.1), &prices);
            Ok(json!({
                "trip": trip_json(&trip, latest_best(&observations)),
                "series": series,
                "band": band,
                "observations": observations.len(),
            }))
        })
        .await
    }

    #[tool(
        description = "Buying insights for a tracked trip: the best weekday to depart, the best weekday to purchase, the price-by-lead-time curve, and whether the current price is low, typical or high.",
        annotations(read_only_hint = true)
    )]
    async fn insights(&self, Parameters(args): Parameters<TripArgs>) -> ToolText {
        into_tool_text(async {
            let (trip, observations) = self.trip_with_observations(args.trip_id).await?;
            let insights = HistoryInsights::from(&observations);
            Ok(json!({
                "trip": trip_json(&trip, latest_best(&observations)),
                "best_depart_weekday": insights.depart_weekday,
                "best_purchase_weekday": insights.purchase_weekday,
                "lead_time": insights.lead_time,
                "current_level": insights.current_level,
                "google_band": insights.band,
            }))
        })
        .await
    }

    #[tool(
        description = "Read the user's saved preferences: home airports, time value, stop penalty, airline and red-eye rules, the arrival-before-bedtime rule (bedtime, bedtime_buffer_minutes, late_arrival_per_hour) used to rank flights, the preferred times windows and early_late_per_hour, the default party (default_adults, default_children) used when a search or track omits passengers, and strict. With strict false those rules only add cost; with strict true every flight that lands past the bedtime cutoff or misses a times window (when that rule's cost is above 0) is dropped, and the max_stops preference never widens to more stops. Money amounts are per traveller and are multiplied by the number of adults and children when ranking a party.",
        annotations(read_only_hint = true)
    )]
    async fn get_preferences(&self) -> ToolText {
        into_tool_text(async {
            let prefs = self.engine.store.load_prefs().await?;
            Ok(serde_json::to_value(prefs)?)
        })
        .await
    }

    #[tool(
        description = "Replace the user's saved preferences. Send the complete Preferences object as returned by get_preferences, modified. Before saving, airport and airline codes are uppercased and checked (3-character airports, 2-character airlines), at least one home airport must not be never, currency must be a three-letter code, bedtime is HH:MM home time, bedtime_buffer_minutes is 0-720, default_adults is 1-9 with at most 9 passengers including default_children, and penalties, time value, airline bonus and late_arrival_per_hour cannot be negative. Set strict to true only when the user wants flights that break their bedtime, times or stop rules hidden rather than ranked lower."
    )]
    async fn set_preferences(&self, Parameters(args): Parameters<SetPreferencesArgs>) -> ToolText {
        into_tool_text(async {
            let prefs: Preferences = serde_json::from_value(args.preferences)
                .context("preferences do not match the expected shape")?;
            let prefs = prefs_edit::validate(prefs)?;
            self.engine.store.save_prefs(&prefs).await?;
            Ok(serde_json::to_value(prefs)?)
        })
        .await
    }
}

impl FlinderServer {
    async fn search_request(
        &self,
        args: &SearchArgs,
    ) -> anyhow::Result<(Passengers, SearchRequest)> {
        let passengers = self.engine.passengers(args.adults, args.children).await?;
        let request = SearchRequest {
            max_stops: args.max_stops,
            origins: args
                .from
                .iter()
                .map(|code| code.to_ascii_uppercase())
                .collect(),
            destination: args.to.to_ascii_uppercase(),
            dates: trip_dates(
                &args.depart,
                args.ret.as_deref(),
                args.nights.as_deref(),
                args.min_nights,
            )?,
            cabin: args.cabin.unwrap_or_default().into(),
            passengers,
            times: trip_times(args.times.as_ref())?,
        };
        Ok((passengers, request))
    }

    async fn run_search(&self, args: &SearchArgs) -> anyhow::Result<(Passengers, SearchOutcome)> {
        let (party, request) = self.search_request(args).await?;
        Ok((party, self.engine.search(&request).await?))
    }

    async fn existing_trip(&self, trip_id: i64) -> anyhow::Result<Trip> {
        self.engine
            .store
            .get_trip(trip_id)
            .await?
            .with_context(|| format!("no trip with id {trip_id}; list_trips shows the tracked ids"))
    }

    async fn trip_with_observations(
        &self,
        trip_id: i64,
    ) -> anyhow::Result<(Trip, Vec<Observation>)> {
        let trip = self.existing_trip(trip_id).await?;
        let observations = self.engine.store.observations(trip_id).await?;
        Ok((trip, observations))
    }
}

#[tool_handler(
    router = self.tool_router,
    name = "flinder",
    instructions = "Flight search and price tracking for the user's home airports. Dates use YYYY-MM-DD, ranges a..b (at most 366 days), or date~N for ±N days (N at most 30), between yesterday and two years out; nights are 1-60. Times are HH:MM-HH:MM windows with either side optional. Prices are USD whole dollars, totals for the whole travelling party (adults and children default to the saved preferences). Rankings use the user's saved preferences; a max_stops given to search_flights, track_trip or update_trip is a hard per-leg stop limit that overrides the preference and never widens, while the preference's limit widens to more stops with a warning when nothing fits, unless the strict preference is on, which also hides flights that break the bedtime or times rules. Explain the cost breakdown when recommending, and give the user each recommended trip's booking_url so they can book it directly. For a trip with stops in several cities (open jaw, a family stop on the way, then somewhere else), use multi_city. Tracked trips can be read, edited, paused and deleted: check list_trips before track_trip, change an existing trip's dates, route, party or stop limit with update_trip, pause or resume with set_trip_active, and remove with delete_trip (both take several ids at once), instead of tracking a duplicate."
)]
impl ServerHandler for FlinderServer {}

async fn into_tool_text(work: impl Future<Output = anyhow::Result<Value>>) -> ToolText {
    match work.await {
        Ok(value) => Ok(value.to_string()),
        Err(error) => Err(format!("{error:#}")),
    }
}

fn trip_result(ranked: &RankedTrip, best: bool, party: &Passengers) -> Value {
    let trip = &ranked.trip;
    json!({
        "best": best,
        "dates": trip.dates,
        "outbound": trip.outbound,
        "return": trip.ret,
        "price": ranked.cost.price,
        "per_person": party.per_person(ranked.cost.price),
        "cost": ranked.cost,
        "reason": ranked.cost.reason(),
        "complete": trip.is_complete(),
        "booking_url": trip.booking_url,
    })
}

fn multi_city_query(args: MultiCityArgs, party: Passengers) -> anyhow::Result<MultiCityQuery> {
    let mut legs = args
        .legs
        .iter()
        .map(|leg| {
            Ok(LegSpec {
                from: leg
                    .from
                    .as_deref()
                    .map(parse_place)
                    .transpose()?
                    .unwrap_or_default(),
                to: parse_place(&leg.to)?,
                depart: leg.depart.as_deref().map(parse_date_spec).transpose()?,
                stay: None,
                times: leg_times(leg.times.as_ref())?,
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let stays = args.stays.unwrap_or_default();
    anyhow::ensure!(
        stays.len() < MAX_LEGS,
        "at most {} stays for {MAX_LEGS} legs, got {} stays",
        MAX_LEGS - 1,
        stays.len()
    );
    let stays = stays
        .iter()
        .map(|stay| parse_stay(&format!("{}={}", stay.at, stay.nights)))
        .collect::<anyhow::Result<Vec<_>>>()?;
    attach_stays(&mut legs, stays)?;
    let query = MultiCityQuery {
        legs,
        cabin: args.cabin.unwrap_or_default().into(),
        passengers: party.validated()?,
    };
    query.validate()?;
    Ok(query)
}

fn multi_city_json(outcome: &MultiCityOutcome, party: &Passengers, limit: usize) -> Value {
    type Shape = fn(&RankedMultiCity, bool, &Passengers) -> Value;
    let listed = |ranked: &[RankedMultiCity], shape: Shape| {
        ranked
            .iter()
            .take(limit)
            .enumerate()
            .map(|(i, r)| shape(r, i == 0, party))
            .collect::<Vec<Value>>()
    };
    let errors: Vec<Value> = outcome
        .legs
        .iter()
        .filter_map(|leg| {
            leg.error
                .as_ref()
                .map(|e| json!({"leg": leg.leg + 1, "date": leg.date, "error": e}))
        })
        .collect();
    json!({
        "prices": party.total_label(),
        "passengers": party,
        "one_ticket": listed(&outcome.one_ticket, one_ticket_result),
        "separate_tickets": listed(&outcome.itineraries, separate_tickets_result),
        "google_url": outcome.google_url,
        "requests": outcome.requests_made,
        "requests_uncapped": outcome.plan.requests_uncapped,
        "date_combos": outcome.plan.combos.len(),
        "date_combos_uncapped": outcome.plan.combos_uncapped,
        "errors": errors,
        "warnings": outcome.warnings,
    })
}

fn one_ticket_result(ranked: &RankedMultiCity, best: bool, party: &Passengers) -> Value {
    let option = &ranked.option;
    json!({
        "best": best,
        "dates": option.dates,
        "airline": option.carrier(),
        "legs": option.legs,
        "price": Value::Null,
        "separate_tickets_price": ranked.cost.price,
        "separate_tickets_per_person": party.per_person(ranked.cost.price),
        "cost": ranked.cost,
        "booking_url": option.one_ticket_url,
        "search_url": option.search_url,
        "note": ONE_TICKET_NOTE,
    })
}

fn separate_tickets_result(ranked: &RankedMultiCity, best: bool, party: &Passengers) -> Value {
    let option = &ranked.option;
    let links: Vec<Option<&str>> = option
        .legs
        .iter()
        .map(|leg| leg.booking_url.as_deref())
        .collect();
    json!({
        "best": best,
        "dates": option.dates,
        "legs": option.legs,
        "price": ranked.cost.price,
        "per_person": party.per_person(ranked.cost.price),
        "cost": ranked.cost,
        "reason": ranked.cost.reason(),
        "booking_urls": links,
        "one_ticket_search_url": option.search_url,
        "warning": SEPARATE_TICKETS_WARNING,
    })
}

fn pair_errors(outcome: &SearchOutcome) -> Vec<Value> {
    outcome
        .pairs
        .iter()
        .filter_map(|p| {
            p.error
                .as_ref()
                .map(|e| json!({"dates": p.dates, "error": e}))
        })
        .collect()
}

fn trip_json(trip: &Trip, latest: Option<LatestBest>) -> Value {
    json!({
        "id": trip.id,
        "name": trip.name,
        "origin": trip.origin,
        "destination": trip.destination,
        "dates": trip.dates,
        "cabin": trip.cabin,
        "passengers": trip.passengers,
        "target_price": trip.target_price,
        "alert_below_typical": trip.alert_below_typical,
        "alert_drop_pct": trip.alert_drop_pct,
        "times": trip.times,
        "max_stops": trip.max_stops,
        "active": trip.active,
        "created_at": trip.created_at,
        "latest_best": latest,
    })
}

fn origin_code(text: &str) -> String {
    let code = text.trim();
    if code.eq_ignore_ascii_case("home") {
        return String::new();
    }
    code.to_ascii_uppercase()
}

fn default_trip_name(origin: &str, destination: &str) -> String {
    let from = if origin.is_empty() { "home" } else { origin };
    format!("{from} to {destination}")
}

impl UpdateTripArgs {
    fn has_changes(&self) -> bool {
        self.name.is_some()
            || self.from.is_some()
            || self.to.is_some()
            || self.changes_dates()
            || self.adults.is_some()
            || self.children.is_some()
            || self.cabin.is_some()
            || self.target_price.is_some()
            || self.times.is_some()
            || self.max_stops.is_some()
    }

    fn changes_dates(&self) -> bool {
        self.depart.is_some()
            || self.ret.is_some()
            || self.nights.is_some()
            || self.one_way.is_some()
            || self.min_nights.is_some()
    }
}

fn updated_trip(trip: &Trip, args: &UpdateTripArgs) -> anyhow::Result<NewTrip> {
    let dates = if args.changes_dates() {
        merged_dates(&trip.dates, args)?
    } else {
        trip.dates.clone()
    };
    let passengers = Passengers {
        adults: args.adults.unwrap_or(trip.passengers.adults),
        children: args.children.unwrap_or(trip.passengers.children),
        ..trip.passengers
    }
    .validated()?;
    let times = match &args.times {
        Some(times) => trip_times(Some(times))?,
        None => trip.times,
    };
    let origin = match &args.from {
        Some(from) => origin_code(from),
        None => trip.origin.clone(),
    };
    let destination = match &args.to {
        Some(to) => to.trim().to_ascii_uppercase(),
        None => trip.destination.clone(),
    };
    Ok(NewTrip {
        max_stops: args
            .max_stops
            .unwrap_or(trip.max_stops)
            .map(check_stop_limit)
            .transpose()?,
        name: args.name.clone().unwrap_or_else(|| trip.name.clone()),
        origin,
        destination,
        dates,
        cabin: args.cabin.map_or(trip.cabin, Cabin::from),
        passengers,
        target_price: args.target_price.unwrap_or(trip.target_price),
        alert_below_typical: trip.alert_below_typical,
        alert_drop_pct: trip.alert_drop_pct,
        times,
    })
}

fn merged_dates(old: &TripDates, args: &UpdateTripArgs) -> anyhow::Result<TripDates> {
    let depart = args
        .depart
        .clone()
        .unwrap_or_else(|| date_spec_text(&old.depart));
    let new_return = args.ret.is_some() || args.nights.is_some();
    let (ret, nights) = if args.one_way == Some(true) {
        anyhow::ensure!(
            !new_return,
            "one_way cannot be combined with return or nights"
        );
        (None, None)
    } else if new_return {
        (args.ret.clone(), args.nights.clone())
    } else {
        return_texts(old)
    };
    let min_nights = match args.min_nights {
        Some(min) => Some(min),
        None if ret.is_none() && nights.is_none() => None,
        None => old.min_nights,
    };
    trip_dates(&depart, ret.as_deref(), nights.as_deref(), min_nights)
}

fn return_texts(dates: &TripDates) -> (Option<String>, Option<String>) {
    match &dates.ret {
        None => (None, None),
        Some(ReturnSpec::Dates(spec)) => (Some(date_spec_text(spec)), None),
        Some(ReturnSpec::Length {
            min_nights,
            max_nights,
        }) if min_nights == max_nights => (None, Some(min_nights.to_string())),
        Some(ReturnSpec::Length {
            min_nights,
            max_nights,
        }) => (None, Some(format!("{min_nights}-{max_nights}"))),
    }
}

fn changed_fields(before: &Trip, after: &NewTrip) -> Vec<&'static str> {
    [
        ("name", before.name != after.name),
        ("from", before.origin != after.origin),
        ("to", before.destination != after.destination),
        ("dates", before.dates != after.dates),
        ("passengers", before.passengers != after.passengers),
        ("cabin", before.cabin != after.cabin),
        ("times", before.times != after.times),
        ("max_stops", before.max_stops != after.max_stops),
        ("target_price", before.target_price != after.target_price),
    ]
    .into_iter()
    .filter_map(|(field, changed)| changed.then_some(field))
    .collect()
}

fn history_breaks(before: &Trip, after: &NewTrip) -> bool {
    before.origin != after.origin
        || before.destination != after.destination
        || before.dates != after.dates
        || before.passengers != after.passengers
        || before.cabin != after.cabin
        || before.times != after.times
        || before.max_stops != after.max_stops
}

fn not_found(id: i64) -> Value {
    json!({
        "trip_id": id,
        "status": "not_found",
        "error": format!("no trip with id {id}"),
    })
}

fn error_result(id: i64, error: &anyhow::Error) -> Value {
    json!({"trip_id": id, "status": "error", "error": format!("{error:#}")})
}

fn bulk_outcome(results: Vec<Value>, success: &str) -> anyhow::Result<Value> {
    let succeeded = results.iter().filter(|r| r["status"] == success).count();
    let body = json!({
        "succeeded": succeeded,
        "failed": results.len() - succeeded,
        "results": results,
    });
    anyhow::ensure!(succeeded > 0, "{body}");
    Ok(body)
}
