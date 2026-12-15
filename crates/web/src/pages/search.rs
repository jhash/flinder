use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use serde::{Deserialize, Serialize};

use super::chat::enter_sends;
use super::{
    BestPick, ErrorNote, OptionRow, OptionsTable, TripRow, TripsTable, error_text, price_detail,
};
use crate::charts::{DayCell, DayStrip};
use crate::markdown::to_html;
use crate::times_input::{
    TimeWindowsInput, WINDOW_LABELS, WindowBinding, join_window, split_window, window_text,
};

const TIME_KEYS: [&str; 4] = ["out_dep", "out_arr", "ret_dep", "ret_arr"];
pub const MESSAGE_LIMIT: usize = 2000;
pub const THREAD_LIMIT: usize = 10;
const DRAFT_LIMIT: usize = 4000;

type Thread = RwSignal<Vec<(String, String)>>;

#[cfg(feature = "ssr")]
const TOP_ROWS: usize = 15;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SearchForm {
    pub from: String,
    pub to: String,
    pub depart: String,
    pub ret: String,
    pub nights: String,
    #[serde(default)]
    pub adults: String,
    #[serde(default)]
    pub children: String,
    #[serde(default)]
    pub infants: String,
    #[serde(default)]
    pub min_nights: String,
    #[serde(default, deserialize_with = "window_text")]
    pub out_dep: String,
    #[serde(default, deserialize_with = "window_text")]
    pub out_arr: String,
    #[serde(default, deserialize_with = "window_text")]
    pub ret_dep: String,
    #[serde(default, deserialize_with = "window_text")]
    pub ret_arr: String,
}

impl SearchForm {
    fn is_ready(&self) -> bool {
        !self.to.trim().is_empty() && !self.depart.trim().is_empty()
    }

    fn from_query(q: &leptos_router::params::ParamsMap) -> Self {
        let field = |key: &str| q.get(key).unwrap_or_default();
        let window = |key: &str| {
            let bound = |side: &str| q.get(&format!("times[{key}][{side}]"));
            match (bound("after"), bound("before")) {
                (None, None) => field(key),
                (after, before) => {
                    join_window(&after.unwrap_or_default(), &before.unwrap_or_default())
                }
            }
        };
        SearchForm {
            from: field("from"),
            to: field("to"),
            depart: field("depart"),
            ret: field("ret"),
            nights: field("nights"),
            adults: field("adults"),
            children: field("children"),
            infants: field("infants"),
            min_nights: field("min_nights"),
            out_dep: window("out_dep"),
            out_arr: window("out_arr"),
            ret_dep: window("ret_dep"),
            ret_arr: window("ret_arr"),
        }
    }

    pub(crate) fn windows(&self) -> [&String; 4] {
        [&self.out_dep, &self.out_arr, &self.ret_dep, &self.ret_arr]
    }

    #[cfg(any(feature = "hydrate", test))]
    fn canonical_href(&self, all: bool) -> String {
        self.href_where(all, |_| true)
    }

    fn href_without(&self, dropped: &str, all: bool) -> String {
        self.href_where(all, |key| key != dropped)
    }

    fn href_where(&self, all: bool, keep: impl Fn(&str) -> bool) -> String {
        let all = all.then(|| ("all", "1".to_string()));
        let query = self
            .query_pairs()
            .into_iter()
            .chain(all)
            .filter(|(key, value)| keep(key) && !value.trim().is_empty())
            .map(|(key, value)| format!("{key}={}", query_escape(&value)))
            .collect::<Vec<_>>()
            .join("&");
        format!("/search?{query}")
    }

    fn chips(&self, all: bool) -> Vec<(String, String)> {
        let windows = TIME_KEYS
            .into_iter()
            .zip(self.windows())
            .zip(WINDOW_LABELS)
            .filter_map(|((key, text), label)| {
                window_phrase(text)
                    .map(|phrase| (format!("{label} {phrase}"), self.href_without(key, all)))
            });
        let min_nights = Some(self.min_nights.trim())
            .filter(|n| !n.is_empty())
            .map(|n| {
                (
                    format!("At least {n} nights"),
                    self.href_without("min_nights", all),
                )
            });
        windows.chain(min_nights).collect()
    }

    fn query_pairs(&self) -> Vec<(&'static str, String)> {
        vec![
            ("from", self.from.clone()),
            ("to", self.to.clone()),
            ("depart", self.depart.clone()),
            ("ret", self.ret.clone()),
            ("nights", self.nights.clone()),
            ("adults", self.adults.clone()),
            ("children", self.children.clone()),
            ("infants", self.infants.clone()),
            ("min_nights", self.min_nights.clone()),
            ("out_dep", self.out_dep.clone()),
            ("out_arr", self.out_arr.clone()),
            ("ret_dep", self.ret_dep.clone()),
            ("ret_arr", self.ret_arr.clone()),
        ]
    }

    #[cfg(feature = "ssr")]
    fn party(&self) -> anyhow::Result<(Option<u8>, Option<u8>, u8)> {
        party_counts(&self.adults, &self.children, &self.infants)
    }
}

fn query_escape(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b':' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

pub(crate) fn window_phrase(text: &str) -> Option<String> {
    let (after, before) = split_window(text);
    match (after.is_empty(), before.is_empty()) {
        (true, true) => None,
        (false, true) => Some(format!("after {after}")),
        (true, false) => Some(format!("before {before}")),
        (false, false) => Some(format!("{after}\u{2013}{before}")),
    }
}

#[cfg(any(feature = "hydrate", test))]
fn has_posted_times(query: &leptos_router::params::ParamsMap) -> bool {
    TIME_KEYS.iter().any(|key| {
        query.get(&format!("times[{key}][after]")).is_some()
            || query.get(&format!("times[{key}][before]")).is_some()
    })
}

#[cfg(feature = "ssr")]
fn trip_times(form: &SearchForm) -> anyhow::Result<flinder_core::TripTimes> {
    use anyhow::Context;
    use flinder_core::{LegTimes, TimeWindow};

    let window = |i: usize| {
        TimeWindow::parse(form.windows()[i]).with_context(|| {
            format!(
                "{} must look like 12:00-, -18:00 or 08:00-20:00",
                WINDOW_LABELS[i]
            )
        })
    };
    Ok(flinder_core::TripTimes {
        outbound: LegTimes {
            depart: window(0)?,
            arrive: window(1)?,
        },
        ret: LegTimes {
            depart: window(2)?,
            arrive: window(3)?,
        },
    })
}

#[cfg(feature = "ssr")]
pub(crate) fn party_counts(
    adults: &str,
    children: &str,
    infants: &str,
) -> anyhow::Result<(Option<u8>, Option<u8>, u8)> {
    use anyhow::Context;

    let count = |name: &str, text: &str| {
        crate::server::optional(text)
            .map(str::parse::<u8>)
            .transpose()
            .with_context(|| format!("{name} must be a whole number from 0 to 9, got {text:?}"))
    };
    Ok((
        count("adults", adults)?,
        count("children", children)?,
        count("infants", infants)?.unwrap_or(0),
    ))
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct JobStatus {
    pub done: usize,
    pub total: usize,
    pub finished: bool,
    pub best: Option<TripRow>,
    pub best_final: bool,
    pub rows: Vec<OptionRow>,
    pub trips: Vec<TripRow>,
    pub returns_done: usize,
    pub returns_total: usize,
    pub errors: Vec<String>,
    #[serde(default)]
    pub notices: Vec<String>,
    pub google_url: Option<String>,
    pub pairs_total_before_cap: usize,
    pub capped: bool,
    pub failure: Option<String>,
    pub price_label: String,
}

#[cfg(feature = "ssr")]
pub const WEB_PAIR_CAP: usize = 6;

#[server(endpoint = "start_search")]
pub async fn start_search(form: SearchForm, all: bool) -> Result<u64, ServerFnError> {
    use crate::jobs::SearchKey;

    let engine = crate::server::engine()?;
    let hub = crate::server::hub()?;
    let passengers = form_passengers(&engine, &form)
        .await
        .map_err(crate::server::fail)?;
    let request = search_request(&form, passengers).map_err(crate::server::fail)?;
    Ok(
        hub.start(SearchKey::new(&form, passengers, all), move |job| {
            job.set_party(passengers);
            run_job(engine, request, all, job)
        }),
    )
}

#[server(endpoint = "search_status")]
pub async fn search_status(job_id: u64) -> Result<Option<JobStatus>, ServerFnError> {
    let hub = crate::server::hub()?;
    Ok(hub.status(job_id).map(|snapshot| status_view(&snapshot)))
}

#[server(endpoint = "passenger_defaults")]
pub async fn passenger_defaults() -> Result<(u8, u8), ServerFnError> {
    let engine = crate::server::engine()?;
    let party = engine
        .passengers(None, None)
        .await
        .map_err(crate::server::fail)?;
    Ok((party.adults, party.children))
}

#[server(endpoint = "cheapest_days")]
pub async fn cheapest_days(form: SearchForm) -> Result<Vec<DayCell>, ServerFnError> {
    let engine = crate::server::engine()?;
    let passengers = form_passengers(&engine, &form)
        .await
        .map_err(crate::server::fail)?;
    let request = search_request(&form, passengers).map_err(crate::server::fail)?;
    let days = engine
        .cheapest_days(&request)
        .await
        .map_err(crate::server::fail)?;
    Ok(day_cells(&days))
}

#[cfg(feature = "ssr")]
fn day_cells(days: &[flinder_engine::CheapestDay]) -> Vec<DayCell> {
    use chrono::Datelike;

    let Some(first) = days.first() else {
        return Vec::new();
    };
    let monday =
        first.date - chrono::Days::new(u64::from(first.date.weekday().num_days_from_monday()));
    days.iter()
        .map(|day| DayCell {
            date: day.date.to_string(),
            week: usize::try_from((day.date - monday).num_days() / 7).unwrap_or(0),
            weekday: day.date.weekday().num_days_from_monday() as usize,
            price: day.price,
            stops: day.stops,
            route: format!("{}→{}", day.origin, day.destination),
            in_window: day.in_window,
        })
        .collect()
}

#[cfg(feature = "ssr")]
async fn form_passengers(
    engine: &flinder_engine::Engine,
    form: &SearchForm,
) -> anyhow::Result<flinder_core::Passengers> {
    party_passengers(engine, form.party()?).await
}

#[cfg(feature = "ssr")]
pub(crate) async fn party_passengers(
    engine: &flinder_engine::Engine,
    (adults, children, infants_on_lap): (Option<u8>, Option<u8>, u8),
) -> anyhow::Result<flinder_core::Passengers> {
    let chosen = engine.passengers(adults, children).await?;
    Ok(flinder_core::Passengers {
        infants_on_lap,
        ..chosen
    }
    .validated()?)
}

#[cfg(feature = "ssr")]
fn search_request(
    form: &SearchForm,
    passengers: flinder_core::Passengers,
) -> anyhow::Result<flinder_engine::SearchRequest> {
    use flinder_core::Cabin;

    use crate::server::optional;

    let destination = form.to.trim().to_ascii_uppercase();
    anyhow::ensure!(!destination.is_empty(), "a destination is required");
    Ok(flinder_engine::SearchRequest {
        max_stops: None,
        times: trip_times(form)?,
        origins: optional(&form.from)
            .map(|code| vec![code.to_ascii_uppercase()])
            .unwrap_or_default(),
        destination,
        dates: trip_dates(form)?,
        cabin: Cabin::Economy,
        passengers,
    })
}

#[cfg(feature = "ssr")]
fn trip_dates(form: &SearchForm) -> anyhow::Result<flinder_core::TripDates> {
    use crate::server::optional;

    flinder_core::dates::parse_trip_dates(
        form.depart.trim(),
        optional(&form.ret),
        optional(&form.nights),
        optional(&form.min_nights),
    )
}

#[cfg(feature = "ssr")]
async fn run_job(
    engine: std::sync::Arc<flinder_engine::Engine>,
    request: flinder_engine::SearchRequest,
    all: bool,
    job: std::sync::Arc<crate::jobs::SearchJob>,
) -> anyhow::Result<()> {
    use flinder_engine::SearchProgress;

    let cap = if all { usize::MAX } else { WEB_PAIR_CAP };
    let plan = engine.plan_pairs_capped(&request, cap).await?;
    job.plan(plan.pairs.len(), plan.uncapped);
    if let Some(warning) = &plan.warning {
        job.warn(warning);
    }
    let outcome = engine
        .search_pairs_with_progress(&request, plan.pairs, |event| match event {
            SearchProgress::Planned(_) => {}
            SearchProgress::Pair(result) => job.record(result),
            SearchProgress::ChoosingReturns(total) => job.plan_returns(total),
            SearchProgress::ReturnsChecked(done) => job.return_checked(done),
        })
        .await?;
    for warning in &outcome.warnings {
        job.warn(warning);
    }
    job.set_trips(outcome.trips, outcome.trip_errors);
    Ok(())
}

#[cfg(feature = "ssr")]
fn status_view(snapshot: &crate::jobs::JobSnapshot) -> JobStatus {
    use flinder_core::dates::pair_text;

    use crate::server::{option_row, outbound_pick, trip_row};

    let party = &snapshot.passengers;
    let mut rows: Vec<_> = snapshot
        .pairs
        .iter()
        .flat_map(|p| p.ranked.iter().map(move |r| (p.dates, r)))
        .collect();
    rows.sort_by_key(|(_, r)| r.cost.effective);
    let leader = rows
        .first()
        .map(|(dates, ranked)| outbound_pick(dates, ranked, party));
    let rows: Vec<OptionRow> = rows
        .iter()
        .skip(1)
        .take(TOP_ROWS)
        .map(|(dates, ranked)| option_row(pair_text(dates), ranked, party))
        .collect();
    let mut trips = snapshot.trips.iter().map(|trip| trip_row(trip, party));
    let best_trip = trips.next();
    let best_final = best_trip.is_some();
    let pair_errors = snapshot.pairs.iter().filter_map(|p| {
        p.error
            .as_ref()
            .map(|e| format!("{}: {e}", pair_text(&p.dates)))
    });
    let return_errors = snapshot
        .trip_errors
        .iter()
        .map(|e| format!("return flights for {e}"));
    JobStatus {
        done: snapshot.pairs.len(),
        total: snapshot.total,
        finished: snapshot.finished,
        best: best_trip.or(leader),
        best_final,
        rows,
        trips: trips.collect(),
        returns_done: snapshot.returns_done,
        returns_total: snapshot.returns_total,
        errors: pair_errors.chain(return_errors).collect(),
        notices: snapshot.warnings.clone(),
        google_url: flinder_engine::best_google_url(&snapshot.pairs),
        pairs_total_before_cap: snapshot.uncapped,
        capped: snapshot.total < snapshot.uncapped,
        failure: snapshot.error.clone(),
        price_label: party.total_label(),
    }
}

#[server]
pub async fn track_trip(form: SearchForm, name: String) -> Result<i64, ServerFnError> {
    let engine = crate::server::engine()?;
    let id = add_trip(&engine, &form, &name)
        .await
        .map_err(crate::server::fail)?;
    leptos_axum::redirect(&format!("/trips/{id}"));
    Ok(id)
}

#[cfg(feature = "ssr")]
async fn add_trip(
    engine: &flinder_engine::Engine,
    form: &SearchForm,
    name: &str,
) -> anyhow::Result<i64> {
    let passengers = form_passengers(engine, form).await?;
    engine
        .store
        .add_trip(new_trip(form, name, passengers)?)
        .await
}

#[cfg(feature = "ssr")]
fn new_trip(
    form: &SearchForm,
    name: &str,
    passengers: flinder_core::Passengers,
) -> anyhow::Result<flinder_store::NewTrip> {
    use crate::server::optional;

    let origin = form.from.trim().to_ascii_uppercase();
    let destination = form.to.trim().to_ascii_uppercase();
    anyhow::ensure!(!destination.is_empty(), "a destination is required");
    let name = optional(name).map_or_else(
        || {
            let from = if origin.is_empty() { "home" } else { &origin };
            format!("{from} to {destination}")
        },
        str::to_string,
    );
    Ok(flinder_store::NewTrip {
        max_stops: None,
        times: trip_times(form)?,
        name,
        origin,
        destination,
        dates: trip_dates(form)?,
        cabin: flinder_core::Cabin::Economy,
        passengers,
        target_price: None,
        alert_below_typical: true,
        alert_drop_pct: None,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RefineReply {
    pub reply: String,
    pub form: SearchForm,
    pub changed: Vec<String>,
    pub error: Option<String>,
}

#[server(endpoint = "refine_search", input = leptos::server_fn::codec::Json)]
pub async fn refine_search(
    job_id: Option<u64>,
    form: SearchForm,
    thread: Vec<(String, String)>,
    message: String,
) -> Result<RefineReply, ServerFnError> {
    use flinder_engine::Config;

    use crate::refine;
    use crate::server::fail;

    let message = message.trim().to_string();
    if message.is_empty() {
        return Err(ServerFnError::new("Type a message first."));
    }
    if message.chars().count() > MESSAGE_LIMIT {
        return Err(ServerFnError::new(format!(
            "Keep the message under {MESSAGE_LIMIT} characters."
        )));
    }
    let engine = crate::server::engine()?;
    let hub = crate::server::hub()?;
    let prefs = engine.store.load_prefs().await.map_err(fail)?;
    let prefs = serde_json::to_string_pretty(&prefs).map_err(|e| fail(e.into()))?;
    let rows = job_id
        .and_then(|id| hub.status(id))
        .map(|snapshot| refine::result_rows(&status_view(&snapshot)))
        .unwrap_or_default();
    let prompt = refine::prompt(&refine::PromptInput {
        today: chrono::Local::now().date_naive(),
        form: &form,
        prefs: &prefs,
        rows: &rows,
        thread: recent(&thread),
        message: &message,
    });
    let config = Config::load().map_err(fail)?;
    let home = Config::home_dir();
    std::fs::create_dir_all(&home).map_err(|e| fail(e.into()))?;
    let answer = refine::ask(
        &crate::chat::claude_bin(std::env::var_os("FLINDER_CLAUDE_BIN")),
        &refine::refine_args(config.claude_model.as_deref()),
        &home,
        config.claude_config_dir.as_deref(),
        prompt,
        refine::TIMEOUT,
    )
    .await
    .map_err(fail)?;
    Ok(refined(&engine, form, answer).await)
}

#[cfg(feature = "ssr")]
async fn refined(
    engine: &flinder_engine::Engine,
    form: SearchForm,
    answer: crate::refine::Answer,
) -> RefineReply {
    let checked = async {
        let (next, _) = crate::refine::apply_changes(&form, &answer.changes)?;
        let passengers = form_passengers(engine, &next).await?;
        refinement(&form, &answer.changes, passengers)
    };
    match checked.await {
        Ok((next, changed)) => RefineReply {
            reply: answer.reply,
            form: next,
            changed,
            error: None,
        },
        Err(e) => RefineReply {
            reply: answer.reply,
            form,
            changed: Vec::new(),
            error: Some(format!("{e:#}")),
        },
    }
}

#[cfg(feature = "ssr")]
fn refinement(
    form: &SearchForm,
    changes: &serde_json::Map<String, serde_json::Value>,
    passengers: flinder_core::Passengers,
) -> anyhow::Result<(SearchForm, Vec<String>)> {
    let (next, changed) = crate::refine::apply_changes(form, changes)?;
    search_request(&next, passengers)?;
    Ok((next, changed))
}

pub fn recent(thread: &[(String, String)]) -> &[(String, String)] {
    &thread[thread.len().saturating_sub(THREAD_LIMIT)..]
}

pub fn reply_text(answer: &RefineReply) -> String {
    let mut text = answer.reply.clone();
    if !answer.changed.is_empty() {
        let lines: Vec<String> = answer.changed.iter().map(|c| format!("- {c}")).collect();
        text.push_str(&format!("\n\n{}", lines.join("\n")));
    }
    if let Some(error) = &answer.error {
        text.push_str(&format!("\n\nThe search was not changed: {error}"));
    }
    text
}

fn dig_prompt(form: &SearchForm, thread: &[(String, String)]) -> String {
    let fields = form
        .query_pairs()
        .into_iter()
        .filter(|(_, value)| !value.trim().is_empty())
        .map(|(key, value)| format!("- {key}: {value}"))
        .collect::<Vec<_>>()
        .join("\n");
    let head = format!("Help me dig into this flight search.\n\nSearch:\n{fields}");
    let said = |turns: &[(String, String)]| {
        turns
            .iter()
            .map(|(who, text)| format!("{}: {text}", if who == "user" { "Me" } else { "Claude" }))
            .collect::<Vec<_>>()
            .join("\n\n")
    };
    let text = (0..=thread.len())
        .map(|skip| match &thread[skip..] {
            [] => head.clone(),
            turns => format!("{head}\n\nWhat we said so far:\n\n{}", said(turns)),
        })
        .find(|text| text.chars().count() <= DRAFT_LIMIT)
        .unwrap_or_else(|| head.clone());
    text.chars().take(DRAFT_LIMIT).collect()
}

fn dig_href(form: &SearchForm, thread: &[(String, String)]) -> String {
    format!("/chat?draft={}", query_escape(&dig_prompt(form, thread)))
}

#[component]
pub fn SearchPage() -> impl IntoView {
    let query = use_query_map();
    let form = Memo::new(move |_| SearchForm::from_query(&query.read()));
    let all = Memo::new(move |_| wants_all(&query.read()));
    let defaults = Resource::new(|| (), |_| passenger_defaults());
    let status = RwSignal::new(None::<Result<JobStatus, String>>);
    let job = RwSignal::new(None::<u64>);
    let thread: Thread = RwSignal::new(Vec::new());
    #[cfg(feature = "hydrate")]
    poll::watch(form, all, status, job);
    #[cfg(feature = "hydrate")]
    tidy_posted_times(query);
    view! {
        <h1>"Search"</h1>
        <Suspense fallback=move || view! { <SearchFields form=form.get() defaults=(1, 0) thread /> }>
            {move || Suspend::new(async move {
                let defaults = defaults.await.unwrap_or((1, 0));
                view! { <SearchFields form=form.get() defaults thread /> }
            })}
        </Suspense>
        {move || {
            let form = form.get();
            if form.is_ready() {
                view! { <SearchResults form all=all.get() status job thread /> }.into_any()
            } else {
                view! {
                    <p class="empty">"Leave From empty to search from your home airports. Dates take YYYY-MM-DD, a range like 2026-12-18..2026-12-22, or 2026-12-20~2 for ±2 days."</p>
                }
                .into_any()
            }
        }}
    }
}

#[cfg(feature = "hydrate")]
fn tidy_posted_times(query: Memo<leptos_router::params::ParamsMap>) {
    let navigate = leptos_router::hooks::use_navigate();
    Effect::new(move |_| {
        let query = query.read();
        if has_posted_times(&query) {
            let href = SearchForm::from_query(&query).canonical_href(wants_all(&query));
            let replace = leptos_router::NavigateOptions {
                replace: true,
                ..Default::default()
            };
            navigate(&href, replace);
        }
    });
}

fn wants_all(query: &leptos_router::params::ParamsMap) -> bool {
    query.get("all").is_some_and(|v| v == "1" || v == "true")
}

#[cfg(feature = "hydrate")]
mod poll {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    use leptos::prelude::*;

    use super::{JobStatus, SearchForm, search_status, start_search};
    use crate::pages::error_text;

    const POLL_EVERY: Duration = Duration::from_millis(1500);

    type Status = RwSignal<Option<Result<JobStatus, String>>>;

    pub fn watch(
        form: Memo<SearchForm>,
        all: Memo<bool>,
        status: Status,
        job: RwSignal<Option<u64>>,
    ) {
        let generation = Arc::new(AtomicU64::new(0));
        on_cleanup({
            let generation = generation.clone();
            move || {
                generation.fetch_add(1, Ordering::SeqCst);
            }
        });
        Effect::new(move |_| {
            let form = form.get();
            let all = all.get();
            let mine = generation.fetch_add(1, Ordering::SeqCst) + 1;
            status.set(None);
            job.set(None);
            if form.is_ready() {
                let live = {
                    let generation = generation.clone();
                    move || generation.load(Ordering::SeqCst) == mine
                };
                leptos::task::spawn_local(run(form, all, status, job, live));
            }
        });
    }

    async fn run(
        form: SearchForm,
        all: bool,
        status: Status,
        shown: RwSignal<Option<u64>>,
        live: impl Fn() -> bool,
    ) {
        let mut job = None;
        while live() {
            let id = match job {
                Some(id) => id,
                None => match start_search(form.clone(), all).await {
                    Ok(id) => {
                        if live() {
                            shown.try_set(Some(id));
                        }
                        *job.insert(id)
                    }
                    Err(e) => return report(&live, status, Err(error_text(&e))),
                },
            };
            match search_status(id).await {
                Ok(Some(found)) if found.finished => return report(&live, status, Ok(found)),
                Ok(Some(found)) => report(&live, status, Ok(found)),
                Ok(None) => job = None,
                Err(e) => return report(&live, status, Err(error_text(&e))),
            }
            sleep(POLL_EVERY).await;
        }
    }

    fn report(live: &impl Fn() -> bool, status: Status, value: Result<JobStatus, String>) {
        if live() {
            status.try_set(Some(value));
        }
    }

    async fn sleep(duration: Duration) {
        let (done, wait) = futures::channel::oneshot::channel::<()>();
        set_timeout(
            move || {
                let _ = done.send(());
            },
            duration,
        );
        let _ = wait.await;
    }
}

#[component]
fn HiddenFields(form: SearchForm, #[prop(optional)] nested: bool) -> impl IntoView {
    form.query_pairs()
        .into_iter()
        .map(|(name, value)| {
            let name = if nested {
                format!("form[{name}]")
            } else {
                name.to_string()
            };
            view! { <input type="hidden" name=name value=value /> }
        })
        .collect_view()
}

fn chosen(text: &str, fallback: u8) -> u8 {
    text.trim().parse().unwrap_or(fallback)
}

#[component]
fn CountSelect(
    name: &'static str,
    label: &'static str,
    range: std::ops::RangeInclusive<u8>,
    selected: RwSignal<u8>,
) -> impl IntoView {
    let options = range
        .map(|n| view! { <option value=n.to_string() selected=move || selected.get() == n>{n}</option> })
        .collect_view();
    view! {
        <label>
            <span class="small-print">{label}</span>
            <select name=name on:change=move |ev| selected.set(event_target_value(&ev).parse().unwrap_or(0))>
                {options}
            </select>
        </label>
    }
}

#[component]
pub(crate) fn PartyPicker(
    adults: String,
    children: String,
    infants: String,
    defaults: (u8, u8),
) -> impl IntoView {
    let adults = RwSignal::new(chosen(&adults, defaults.0).clamp(1, 9));
    let children = RwSignal::new(chosen(&children, defaults.1).min(8));
    let infants = RwSignal::new(chosen(&infants, 0));
    let lap_options = move || {
        let most = adults.get();
        (0..=most)
            .map(|n| view! { <option value=n.to_string() selected=move || infants.get() == n>{n}</option> })
            .collect_view()
    };
    view! {
        <fieldset class="party">
            <legend>"Travellers"</legend>
            <CountSelect name="adults" label="Adults" range=1..=9 selected=adults />
            <CountSelect name="children" label="Children" range=0..=8 selected=children />
            <label title="Lap infants: under 2, sitting on an adult's lap">
                <span class="small-print">"Infants (lap)"</span>
                <select name="infants" on:change=move |ev| infants.set(event_target_value(&ev).parse().unwrap_or(0))>
                    {lap_options}
                </select>
            </label>
        </fieldset>
    }
}

#[component]
fn SearchFields(form: SearchForm, defaults: (u8, u8), thread: Thread) -> impl IntoView {
    let picker = view! {
        <PartyPicker adults=form.adults.clone() children=form.children.clone() infants=form.infants.clone() defaults />
    };
    let times = view! { <TimesPanel form=form.clone() /> };
    view! {
        <form class="card form-grid" method="get" action="/search" on:submit=move |_| thread.set(Vec::new())>
            <label>"From" <input name="from" value=form.from placeholder="home" maxlength="3" autocapitalize="characters" /></label>
            <label>"To" <input name="to" value=form.to placeholder="LAX" maxlength="3" required autocapitalize="characters" /></label>
            <label>"Depart" <input name="depart" value=form.depart placeholder="2026-12-20~2" required /></label>
            <label>"Return" <input name="ret" value=form.ret placeholder="2026-12-27 (optional)" /></label>
            <label>"Or nights" <input name="nights" value=form.nights placeholder="5-7 (optional)" inputmode="numeric" /></label>
            <label>"Min nights" <input name="min_nights" value=form.min_nights placeholder="optional" inputmode="numeric" /></label>
            {picker}
            {times}
            <div class="form-actions"><button type="submit">"Search"</button><a class="button secondary" href="/multi">"Multi-city"</a></div>
        </form>
    }
}

#[component]
fn TimesPanel(form: SearchForm) -> impl IntoView {
    let any_set = form.windows().iter().any(|text| !text.trim().is_empty());
    let rows: [WindowBinding; 4] = form
        .windows()
        .map(|text| RwSignal::new(text.clone()).into());
    view! {
        <details class="times-panel" open=any_set>
            <summary>"Times"</summary>
            <TimeWindowsInput rows name_prefix="times" id_prefix="search-window" keys=TIME_KEYS />
        </details>
    }
}

#[component]
fn Chips(form: SearchForm, all: bool) -> impl IntoView {
    let chips = form
        .chips(all)
        .into_iter()
        .map(|(label, href)| {
            let remove = format!("Remove {label}");
            view! {
                <li class="chip">
                    {label}
                    <a class="chip-remove" href=href aria-label=remove>"✕"</a>
                </li>
            }
        })
        .collect_view();
    view! { <ul class="chips">{chips}</ul> }
}

#[component]
fn SearchResults(
    form: SearchForm,
    all: bool,
    status: RwSignal<Option<Result<JobStatus, String>>>,
    job: RwSignal<Option<u64>>,
    thread: Thread,
) -> impl IntoView {
    let refine_form = form.clone();
    let track = ServerAction::<TrackTrip>::new();
    let current = move || status.get().and_then(Result::ok);
    let progress_form = form.clone();
    let progress = move || match status.get() {
        None => view! { <p class="muted" role="status">"Searching Google Flights…"</p> }.into_any(),
        Some(Err(message)) => view! { <ErrorNote message /> }.into_any(),
        Some(Ok(found)) => {
            view! { <SearchProgressLine form=progress_form.clone() found /> }.into_any()
        }
    };
    let google = move || {
        current().and_then(|found| found.google_url).map(|url| {
            view! { <a class="button secondary" href=url target="_blank" rel="noopener noreferrer">"All flights on Google"</a> }
                .into_any()
        })
    };
    let price_note = move || {
        current()
            .and_then(|found| price_detail(&found.price_label, None))
            .map(|label| view! { <p class="muted small" role="note">{format!("Prices shown are the {label}.")}</p> })
    };
    let notices = move || {
        current().map(|found| {
            found
                .notices
                .into_iter()
                .map(|notice| view! { <p class="warning-note" role="note">{notice}</p> })
                .collect_view()
        })
    };
    let errors = move || {
        current()
            .filter(|found| !found.errors.is_empty())
            .map(|found| {
                let count = found.errors.len();
                let items = found
                    .errors
                    .into_iter()
                    .map(|e| view! { <li>{e}</li> })
                    .collect_view();
                view! {
                    <details class="warnings">
                        <summary>{format!("{count} searches had problems")}</summary>
                        <ul>{items}</ul>
                    </details>
                }
                .into_any()
            })
    };
    let best = move || {
        current().and_then(|found| {
            let settled = found.best_final;
            found
                .best
                .map(|trip| view! { <BestPick trip settled /> }.into_any())
        })
    };
    let table = move || {
        current().map(|found| {
            let show_dates = found.total > 1;
            if !found.trips.is_empty() {
                view! { <TripsTable trips=found.trips show_dates /> }.into_any()
            } else if !found.best_final && !found.rows.is_empty() {
                view! { <OptionsTable rows=found.rows show_dates /> }.into_any()
            } else if found.best.is_none() && found.finished && found.failure.is_none() {
                view! { <p class="empty">"No flights found for these dates."</p> }.into_any()
            } else {
                ().into_any()
            }
        })
    };
    let days_form = form.clone();
    let days = Resource::new(|| (), move |_| cheapest_days(days_form.clone()));
    let track_error = move || {
        track
            .value()
            .get()
            .and_then(|result| result.err())
            .map(|e| view! { <ErrorNote message=error_text(&e) /> }.into_any())
    };
    view! {
        <section class="results">
            <Chips form=form.clone() all />
            {progress}
            <div class="results-bar">
                <ActionForm action=track attr:class="track-form">
                    <HiddenFields form=form.clone() nested=true />
                    <label>"Name" <input name="name" placeholder="optional" /></label>
                    <button type="submit" disabled=move || track.pending().get()>"Track this"</button>
                </ActionForm>
                {google}
            </div>
            {track_error}
            {price_note}
            {notices}
            {best}
            {errors}
            {table}
            <RefinePanel form=refine_form all job thread />
            <Suspense fallback=|| ()>
                {move || Suspend::new(async move {
                    match days.await {
                        Ok(cells) if !cells.is_empty() => view! { <CheapestDays cells /> }.into_any(),
                        Ok(_) => ().into_any(),
                        Err(e) => view! { <p class="muted small">{format!("Cheapest days are unavailable: {}", error_text(&e))}</p> }.into_any(),
                    }
                })}
            </Suspense>
        </section>
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(not(feature = "hydrate"), allow(dead_code))]
struct Refine {
    form: StoredValue<SearchForm>,
    all: bool,
    job: RwSignal<Option<u64>>,
    thread: Thread,
    draft: RwSignal<String>,
    busy: RwSignal<bool>,
}

#[cfg(feature = "hydrate")]
mod refine_live {
    use leptos::prelude::*;

    use super::{Refine, THREAD_LIMIT, Thread, recent, refine_search, reply_text};
    use crate::pages::error_text;

    pub fn send(refine: Refine, go: impl Fn(String) + 'static) {
        let message = refine.draft.get_untracked().trim().to_string();
        if message.is_empty() || refine.busy.get_untracked() {
            return;
        }
        let form = refine.form.get_value();
        let history = recent(&refine.thread.get_untracked()).to_vec();
        refine.busy.set(true);
        refine.draft.set(String::new());
        push(refine.thread, "user", message.clone());
        leptos::task::spawn_local(async move {
            let result =
                refine_search(refine.job.get_untracked(), form.clone(), history, message).await;
            refine.busy.try_set(false);
            match result {
                Ok(answer) => {
                    push(refine.thread, "claude", reply_text(&answer));
                    if answer.error.is_none() && answer.form != form {
                        go(answer.form.canonical_href(refine.all));
                    }
                }
                Err(e) => push(refine.thread, "error", error_text(&e)),
            }
        });
    }

    fn push(thread: Thread, who: &str, text: String) {
        thread.try_update(|turns| {
            turns.push((who.to_string(), text));
            let extra = turns.len().saturating_sub(THREAD_LIMIT);
            turns.drain(..extra);
        });
    }
}

#[cfg(not(feature = "hydrate"))]
mod refine_live {
    use super::Refine;

    pub fn send(_refine: Refine, _go: impl Fn(String) + 'static) {}
}

#[component]
fn RefinePanel(
    form: SearchForm,
    all: bool,
    job: RwSignal<Option<u64>>,
    thread: Thread,
) -> impl IntoView {
    let dig_form = form.clone();
    let refine = Refine {
        form: StoredValue::new(form),
        all,
        job,
        thread,
        draft: RwSignal::new(String::new()),
        busy: RwSignal::new(false),
    };
    let navigate = leptos_router::hooks::use_navigate();
    let send = move || {
        let navigate = navigate.clone();
        refine_live::send(refine, move |href| navigate(&href, Default::default()));
    };
    let send_on_enter = send.clone();
    let bubbles = move || {
        thread
            .get()
            .into_iter()
            .map(|(who, text)| match who.as_str() {
                "user" => view! { <li class="turn user"><span class="who">"You"</span><p>{text}</p></li> }.into_any(),
                "claude" => view! {
                    <li class="turn assistant">
                        <span class="who">"Claude"</span>
                        <div class="md" inner_html=to_html(&text)></div>
                    </li>
                }
                .into_any(),
                _ => view! { <li class="turn assistant"><span class="who">"Claude"</span><ErrorNote message=text /></li> }.into_any(),
            })
            .collect_view()
    };
    let pending = move || {
        refine.busy.get().then(|| {
            view! { <li class="turn assistant pending"><span class="who">"Claude"</span><p role="status">"Claude is reading…"</p></li> }
        })
    };
    let dig = move || thread.with(|turns| dig_href(&dig_form, turns));
    view! {
        <section class="card refine">
            <h2>"Refine"</h2>
            <p class="muted small">"Tell Claude how to change this search, like “nothing before noon on Jan 1”, or ask why a trip ranked first."</p>
            <ol class="transcript">{bubbles}{pending}</ol>
            <form
                class="chat-form"
                on:submit=move |ev| {
                    ev.prevent_default();
                    send();
                }
            >
                <label for="refine-message" class="sr-only">"Message"</label>
                <textarea
                    id="refine-message"
                    rows="2"
                    maxlength=MESSAGE_LIMIT
                    placeholder="We'll be out for New Year's Eve, nothing before noon on Jan 1"
                    aria-describedby="refine-hint"
                    prop:value=move || refine.draft.get()
                    on:input=move |ev| refine.draft.set(event_target_value(&ev))
                    on:keydown=move |ev| {
                        if enter_sends(&ev.key(), ev.shift_key(), ev.is_composing()) {
                            ev.prevent_default();
                            send_on_enter();
                        }
                    }
                ></textarea>
                <div class="form-actions">
                    <span id="refine-hint" class="muted hint">"Enter sends · Shift+Enter for a new line"</span>
                    <a class="button secondary" href=dig>"Dig deeper"</a>
                    <button type="submit" disabled=move || refine.busy.get()>"Send"</button>
                </div>
            </form>
        </section>
    }
}

#[component]
fn CheapestDays(cells: Vec<DayCell>) -> impl IntoView {
    view! {
        <section class="card cheapest-days">
            <h2>"Cheapest days"</h2>
            <p class="muted small">"Cached Travelpayouts one-way prices per adult, per departure day. They can be several days old and often sit below live fares, so use them to spot cheap days, not as quotes. Outlined days are the ones you searched."</p>
            <div class="grid-scroll">
                <DayStrip cells label="Cached cheapest one-way price per departure day".to_string() />
            </div>
        </section>
    }
}

#[component]
fn SearchProgressLine(form: SearchForm, found: JobStatus) -> impl IntoView {
    if let Some(message) = found.failure {
        return view! { <ErrorNote message /> }.into_any();
    }
    if !found.finished {
        let text = if found.returns_total > 0 {
            format!(
                "Choosing return flights… {} of {}",
                found.returns_done, found.returns_total
            )
        } else if found.total == 0 {
            "Searching… choosing date pairs".to_string()
        } else {
            format!("Searching… {} of {} date pairs", found.done, found.total)
        };
        return view! { <p class="muted" role="status">{text}</p> }.into_any();
    }
    if !found.capped {
        return ().into_any();
    }
    let all = found.pairs_total_before_cap;
    view! {
        <form class="search-cap" method="get" action="/search">
            <span class="muted">{format!("Searched {} of {all} date pairs", found.total)}</span>
            <HiddenFields form />
            <input type="hidden" name="all" value="1" />
            <button type="submit" class="button secondary">{format!("Search all {all}")}</button>
        </form>
    }
    .into_any()
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use flinder_core::{Passengers, Preferences, rank};
    use flinder_engine::PairResult;
    use flinder_engine::testing::{flight, itinerary, pair};

    use super::*;
    use crate::jobs::JobSnapshot;

    fn priced(day: &str, prices: &[i64], url: &str) -> PairResult {
        let itineraries = prices
            .iter()
            .map(|p| {
                let mut it = itinerary("JFK", "LAX", *p);
                it.selected_url = Some(format!("{url}/selected/{p}"));
                it
            })
            .collect();
        PairResult {
            dates: pair(day, None),
            ranked: rank(itineraries, &Preferences::default()),
            cheapest: prices.iter().min().copied(),
            insight: None,
            error: None,
            google_url: Some(url.into()),
        }
    }

    fn failed(day: &str, message: &str) -> PairResult {
        PairResult {
            dates: pair(day, None),
            ranked: vec![],
            cheapest: None,
            insight: None,
            error: Some(message.into()),
            google_url: None,
        }
    }

    #[test]
    fn status_ranks_rows_across_finished_pairs() {
        let snapshot = JobSnapshot {
            total: 6,
            uncapped: 20,
            pairs: vec![
                priced("2030-03-10", &[500, 300], "https://g/10"),
                failed("2030-03-11", "429 too many requests"),
                priced("2030-03-12", &[200], "https://g/12"),
            ],
            finished: false,
            ..JobSnapshot::default()
        };

        let status = status_view(&snapshot);

        assert_eq!((status.done, status.total), (3, 6));
        assert!(!status.finished);
        let best = status.best.as_ref().unwrap();
        assert_eq!(best.price, 200);
        assert!(!status.best_final);
        assert_eq!(best.legs.len(), 1);
        assert_eq!(best.link.as_deref(), Some("https://g/12/selected/200"));
        let prices: Vec<i64> = status.rows.iter().map(|r| r.price).collect();
        assert_eq!(prices, vec![300, 500]);
        assert_eq!(
            status.rows[0].link.as_deref(),
            Some("https://g/10/selected/300")
        );
        assert!(!status.rows[0].bookable);
        assert_eq!(status.google_url.as_deref(), Some("https://g/12"));
        assert_eq!(status.errors.len(), 1);
        assert!(status.errors[0].contains("429"), "{:?}", status.errors);
        assert_eq!(status.pairs_total_before_cap, 20);
        assert!(status.capped);
        assert!(status.failure.is_none());
    }

    #[test]
    fn status_keeps_the_top_fifteen_rows() {
        let prices: Vec<i64> = (1..=20).map(|p| p * 10).collect();
        let snapshot = JobSnapshot {
            total: 1,
            uncapped: 1,
            pairs: vec![priced("2030-03-10", &prices, "https://g/10")],
            finished: true,
            ..JobSnapshot::default()
        };

        let status = status_view(&snapshot);

        assert_eq!(status.best.as_ref().unwrap().price, 10);
        assert_eq!(status.rows.len(), TOP_ROWS);
        assert_eq!(status.rows[0].price, 20);
        assert!(!status.capped);
    }

    fn round_trip(out: &str, back: &str, price: i64) -> flinder_core::TripOption {
        let outbound = flight("JFK", "LAX", out, "2030-03-10 09:00", "2030-03-10 12:00", 0);
        let ret = flight(
            "LAX",
            "JFK",
            back,
            "2030-03-17 08:00",
            "2030-03-17 16:00",
            price,
        );
        flinder_core::TripOption {
            dates: pair("2030-03-10", Some("2030-03-17")),
            outbound,
            price: ret.price.clone(),
            ret: Some(ret),
            booking_url: format!("https://book.test/{out}-{back}"),
        }
    }

    #[test]
    fn status_shows_the_best_trip_and_the_rest_once_returns_are_chosen() {
        let trips = flinder_core::rank_trips(
            vec![
                round_trip("DL1", "DL2", 600),
                round_trip("DL1", "DL3", 650),
                round_trip("DL4", "DL5", 700),
            ],
            &Preferences::default(),
        );
        let snapshot = JobSnapshot {
            total: 1,
            uncapped: 1,
            pairs: vec![priced("2030-03-10", &[300], "https://g/10")],
            returns_total: 2,
            returns_done: 2,
            trips,
            trip_errors: vec!["2030-03-10 DL9: boom".into()],
            finished: true,
            ..JobSnapshot::default()
        };

        let status = status_view(&snapshot);

        assert!(status.best_final);
        let best = status.best.as_ref().unwrap();
        assert_eq!(best.price, 600);
        let flights: Vec<&str> = best.legs.iter().map(|l| l.flights.as_str()).collect();
        assert_eq!(flights, vec!["DL1", "DL2"]);
        assert_eq!(best.link.as_deref(), Some("https://book.test/DL1-DL2"));
        assert!(best.bookable);
        assert!(!best.reason.is_empty());
        let rest: Vec<i64> = status.trips.iter().map(|t| t.price).collect();
        assert_eq!(rest, vec![650, 700]);
        assert_eq!((status.returns_done, status.returns_total), (2, 2));
        assert!(
            status.errors.iter().any(|e| e.contains("DL9")),
            "{:?}",
            status.errors
        );
    }

    #[test]
    fn status_shows_warnings_as_notices_apart_from_failed_searches() {
        let snapshot = JobSnapshot {
            total: 1,
            uncapped: 1,
            pairs: vec![failed("2030-03-11", "429 too many requests")],
            warnings: vec!["No nonstop flights found, so these include stops".into()],
            ..JobSnapshot::default()
        };

        let status = status_view(&snapshot);

        assert_eq!(
            status.notices,
            vec!["No nonstop flights found, so these include stops"]
        );
        assert_eq!(status.errors.len(), 1);
        assert!(status.errors[0].contains("429"));
    }

    #[test]
    fn status_reports_a_job_failure() {
        let snapshot = JobSnapshot {
            finished: true,
            error: Some("no home airport".into()),
            ..JobSnapshot::default()
        };

        let status = status_view(&snapshot);

        assert!(status.finished);
        assert_eq!(status.failure.as_deref(), Some("no home airport"));
        assert!(status.rows.is_empty());
    }

    #[test]
    fn all_flag_comes_from_the_query() {
        let query = |text: &str| {
            let mut map = leptos_router::params::ParamsMap::new();
            map.insert("all", text.to_string());
            map
        };
        assert!(wants_all(&query("1")));
        assert!(wants_all(&query("true")));
        assert!(!wants_all(&query("0")));
        assert!(!wants_all(&leptos_router::params::ParamsMap::new()));
    }

    fn cheap_day(date: &str, price: i64, in_window: bool) -> flinder_engine::CheapestDay {
        flinder_engine::CheapestDay {
            date: date.parse().unwrap(),
            price,
            stops: 2,
            origin: "NYC".into(),
            destination: "ONT".into(),
            in_window,
        }
    }

    #[test]
    fn cheapest_days_land_on_a_monday_first_calendar() {
        let cells = day_cells(&[
            cheap_day("2026-12-01", 143, false),
            cheap_day("2026-12-07", 200, false),
            cheap_day("2026-12-19", 250, true),
        ]);

        let placed: Vec<(usize, usize)> = cells.iter().map(|c| (c.week, c.weekday)).collect();
        assert_eq!(placed, vec![(0, 1), (1, 0), (2, 5)]);
        assert_eq!(cells[2].date, "2026-12-19");
        assert_eq!(cells[2].price, 250);
        assert_eq!(cells[2].stops, 2);
        assert_eq!(cells[2].route, "NYC→ONT");
        assert!(cells[2].in_window);
        assert!(!cells[0].in_window);
    }

    #[test]
    fn search_request_normalises_and_validates_the_form() {
        let form = SearchForm {
            from: " jfk".into(),
            to: "lax ".into(),
            depart: " 2027-03-10 ".into(),
            ..SearchForm::default()
        };
        let party = Passengers::adults(2);
        let request = search_request(&form, party);
        let missing = search_request(&SearchForm::default(), party);

        let request = request.unwrap();
        assert_eq!(request.origins, vec!["JFK"]);
        assert_eq!(request.destination, "LAX");
        assert_eq!(request.passengers, party);
        assert!(missing.is_err());
    }

    fn params(pairs: &[(&'static str, String)]) -> leptos_router::params::ParamsMap {
        let mut map = leptos_router::params::ParamsMap::new();
        for (key, value) in pairs {
            map.insert(*key, value.clone());
        }
        map
    }

    #[test]
    fn the_party_round_trips_through_the_query() {
        let form = SearchForm {
            to: "LAX".into(),
            depart: "2027-03-10".into(),
            adults: "2".into(),
            children: "1".into(),
            infants: "1".into(),
            ..SearchForm::default()
        };
        let pairs = form.query_pairs();
        assert!(pairs.contains(&("adults", "2".to_string())));
        assert!(pairs.contains(&("children", "1".to_string())));
        assert_eq!(SearchForm::from_query(&params(&pairs)), form);
        let bare = SearchForm::from_query(&params(&[("to", "LAX".to_string())]));
        assert_eq!(bare.adults, "");
        assert_eq!(bare.party().unwrap(), (None, None, 0));
        assert_eq!(form.party().unwrap(), (Some(2), Some(1), 1));
    }

    #[test]
    fn unreadable_party_counts_are_errors_not_defaults() {
        for (field, value) in [
            ("adults", "256"),
            ("children", "-1"),
            ("infants", "256"),
            ("adults", "two"),
        ] {
            let mut form = SearchForm::default();
            match field {
                "adults" => form.adults = value.into(),
                "children" => form.children = value.into(),
                _ => form.infants = value.into(),
            }
            let error = form.party().unwrap_err().to_string();
            assert!(error.contains(field), "{field}={value}: {error}");
        }
    }

    #[test]
    fn party_prices_say_they_are_totals_with_a_per_person_figure() {
        assert_eq!(
            price_detail("total for 2 adults", Some(205)),
            Some("total for 2 adults · $205 per person".to_string())
        );
        assert_eq!(price_detail("total", None), None);
        assert_eq!(
            price_detail("total for 1 adult (infant fares not included)", None),
            Some("total for 1 adult (infant fares not included)".to_string())
        );
    }

    #[test]
    fn status_labels_prices_for_the_party() {
        let snapshot = JobSnapshot {
            total: 1,
            uncapped: 1,
            pairs: vec![priced("2030-03-10", &[410, 600], "https://g/10")],
            finished: true,
            passengers: Passengers::adults(2),
            ..JobSnapshot::default()
        };

        let status = status_view(&snapshot);

        assert_eq!(status.price_label, "total for 2 adults");
        let best = status.best.as_ref().unwrap();
        assert_eq!(best.per_person, Some(205));
        assert_eq!(best.price_label, "total for 2 adults");
        assert_eq!(status.rows[0].per_person, Some(300));
    }

    fn timed() -> SearchForm {
        SearchForm {
            to: "LAX".into(),
            depart: "2027-03-10".into(),
            ret: "2027-03-20".into(),
            min_nights: "4".into(),
            out_dep: "12:00-".into(),
            ret_dep: "12:00-18:00".into(),
            ret_arr: "-22:00".into(),
            ..SearchForm::default()
        }
    }

    #[test]
    fn times_and_min_nights_round_trip_through_the_query() {
        let form = timed();
        let pairs = form.query_pairs();
        assert!(pairs.contains(&("out_dep", "12:00-".to_string())));
        assert!(pairs.contains(&("min_nights", "4".to_string())));
        assert_eq!(SearchForm::from_query(&params(&pairs)), form);
    }

    #[test]
    fn posted_time_bounds_read_like_the_plain_text_form() {
        let posted = params(&[
            ("to", "LAX".to_string()),
            ("times[out_dep][after]", "12:00".to_string()),
            ("times[out_dep][before]", String::new()),
            ("times[ret_arr][after]", String::new()),
            ("times[ret_arr][before]", "22:00".to_string()),
        ]);
        let form = SearchForm::from_query(&posted);
        assert_eq!(form.out_dep, "12:00-");
        assert_eq!(form.ret_arr, "-22:00");
        assert_eq!(form.out_arr, "");
        assert!(has_posted_times(&posted));
        assert!(!has_posted_times(&params(&form.query_pairs())));
    }

    #[test]
    fn search_request_carries_times_and_min_nights() {
        let request = search_request(&timed(), Passengers::adults(1)).unwrap();
        assert_eq!(request.times.outbound.depart.text(), "12:00-");
        assert_eq!(request.times.ret.depart.text(), "12:00-18:00");
        assert_eq!(request.times.ret.arrive.text(), "-22:00");
        assert!(request.times.outbound.arrive.is_empty());
        assert_eq!(request.dates.min_nights, Some(4));

        let overnight = SearchForm {
            out_dep: "20:00-06:00".into(),
            ..timed()
        };
        let error = search_request(&overnight, Passengers::adults(1)).unwrap_err();
        assert!(format!("{error:#}").contains("Out departs"), "{error:#}");
        let garbled = SearchForm {
            ret_arr: "late".into(),
            ..timed()
        };
        assert!(search_request(&garbled, Passengers::adults(1)).is_err());
    }

    #[test]
    fn chips_name_each_active_refinement_and_link_without_it() {
        let chips = timed().chips(false);
        let labels: Vec<_> = chips.iter().map(|c| c.0.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Out departs after 12:00",
                "Return departs 12:00–18:00",
                "Return arrives before 22:00",
                "At least 4 nights",
            ]
        );
        let (_, href) = &chips[0];
        assert!(href.starts_with("/search?"), "{href}");
        assert!(!href.contains("out_dep"), "{href}");
        assert!(href.contains("ret_dep=12:00-18:00"), "{href}");
        assert!(href.contains("min_nights=4"), "{href}");
        assert!(!href.contains("from="), "{href}");
        assert!(SearchForm::default().chips(false).is_empty());
        assert_eq!(query_escape("2027-03-10~2 a&b"), "2027-03-10~2%20a%26b");
    }

    #[test]
    fn refining_after_search_all_stays_uncapped() {
        let form = timed();
        for (_, href) in form.chips(true) {
            assert!(href.ends_with("&all=1"), "{href}");
        }
        assert!(form.canonical_href(true).ends_with("&all=1"));
        assert!(!form.canonical_href(false).contains("all="));
        assert!(form.canonical_href(false).contains("out_dep=12:00-"));
    }

    #[test]
    fn tracking_keeps_times_and_min_nights() {
        let trip = new_trip(&timed(), "", Passengers::adults(2)).unwrap();
        assert_eq!(trip.name, "home to LAX");
        assert_eq!(trip.dates.min_nights, Some(4));
        assert_eq!(trip.times.outbound.depart.text(), "12:00-");
        assert_eq!(trip.times.ret.depart.text(), "12:00-18:00");
        assert_eq!(trip.times.ret.arrive.text(), "-22:00");
        assert_eq!(trip.passengers, Passengers::adults(2));
    }

    fn party() -> Passengers {
        Passengers {
            adults: 2,
            ..Default::default()
        }
    }

    fn nye() -> SearchForm {
        SearchForm {
            to: "LAX".into(),
            depart: "2027-12-21".into(),
            ret: "2028-01-01".into(),
            ..Default::default()
        }
    }

    fn changes(value: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn refinements_are_validated_like_the_form() {
        let (form, changed) = refinement(
            &nye(),
            &changes(serde_json::json!({"ret_dep": "12:00-"})),
            party(),
        )
        .unwrap();
        assert_eq!(form.ret_dep, "12:00-");
        assert_eq!(changed, vec!["Return departs: after 12:00".to_string()]);

        let bad_time = refinement(
            &nye(),
            &changes(serde_json::json!({"ret_dep": "noon"})),
            party(),
        )
        .unwrap_err();
        assert!(
            format!("{bad_time:#}").contains("Return departs must look like"),
            "{bad_time:#}"
        );
        let bad_date = refinement(
            &nye(),
            &changes(serde_json::json!({"depart": "Dec 21"})),
            party(),
        )
        .unwrap_err();
        assert!(!format!("{bad_date:#}").is_empty());
        let both = refinement(
            &nye(),
            &changes(serde_json::json!({"nights": "5"})),
            party(),
        )
        .unwrap_err();
        assert!(format!("{both:#}").contains("not both"), "{both:#}");
        let (cleared, _) = refinement(
            &nye(),
            &changes(serde_json::json!({"ret": "", "nights": "5-7"})),
            party(),
        )
        .unwrap();
        assert_eq!((cleared.ret.as_str(), cleared.nights.as_str()), ("", "5-7"));
    }

    #[test]
    fn replies_list_what_changed_or_why_nothing_did() {
        let mut answer = RefineReply {
            reply: "Returns now leave after noon.".into(),
            form: nye(),
            changed: vec!["Return departs: after 12:00".into()],
            error: None,
        };
        assert_eq!(
            reply_text(&answer),
            "Returns now leave after noon.\n\n- Return departs: after 12:00"
        );
        answer.changed.clear();
        answer.error = Some("Return departs must look like 12:00-".into());
        assert_eq!(
            reply_text(&answer),
            "Returns now leave after noon.\n\nThe search was not changed: Return departs must look like 12:00-"
        );
    }

    #[test]
    fn the_thread_keeps_the_last_ten_messages() {
        let thread: Vec<(String, String)> = (0..14)
            .map(|i| ("user".to_string(), i.to_string()))
            .collect();
        let kept = recent(&thread);
        assert_eq!(kept.len(), 10);
        assert_eq!(kept[0].1, "4");
        assert_eq!(recent(&thread[..3]).len(), 3);
    }

    #[test]
    fn dig_deeper_carries_the_search_and_thread_within_the_cap() {
        let thread = vec![
            ("user".to_string(), "Nothing before noon".to_string()),
            ("claude".to_string(), "Done.".to_string()),
        ];
        let text = dig_prompt(&nye(), &thread);
        assert!(text.contains("- to: LAX"));
        assert!(text.contains("Me: Nothing before noon\n\nClaude: Done."));
        let href = dig_href(&nye(), &thread);
        assert!(href.starts_with("/chat?draft=Help%20me"), "{href}");

        let long = vec![
            ("user".to_string(), "a".repeat(3000)),
            ("user".to_string(), "b".repeat(3000)),
        ];
        let text = dig_prompt(&nye(), &long);
        assert!(text.chars().count() <= DRAFT_LIMIT);
        assert!(text.contains("bbb") && !text.contains("aaa"));
        let huge = vec![("user".to_string(), "c".repeat(9000))];
        assert!(dig_prompt(&nye(), &huge).chars().count() <= DRAFT_LIMIT);
    }

    #[test]
    fn a_bad_window_from_claude_is_rejected_and_leaves_the_form_alone() {
        let form = SearchForm {
            to: "LAX".into(),
            depart: "2026-12-21".into(),
            ret: "2027-01-01".into(),
            ..Default::default()
        };
        let changes = serde_json::json!({"out_dep": "25:00-"});
        let result = refinement(&form, changes.as_object().unwrap(), Passengers::default());
        assert!(result.is_err());
        assert_eq!(form.out_dep, "");
    }
}
