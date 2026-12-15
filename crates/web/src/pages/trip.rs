use leptos::prelude::*;
use leptos_router::hooks::use_params_map;
use serde::{Deserialize, Serialize};

use super::{ErrorNote, Level, LevelBadge, OptionRow, OptionsTable, error_text};
use crate::charts::{BarChart, DateGrid, GridCell, LineChart, money, money_f64};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Series {
    pub points: Vec<(f64, f64)>,
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bars {
    pub bars: Vec<(String, i64)>,
    pub best: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TripDetail {
    pub id: i64,
    pub name: String,
    pub route: String,
    pub dates: String,
    pub target: Option<i64>,
    pub observations: usize,
    pub latest_best: Option<i64>,
    pub party: String,
    pub stop_limit: String,
    pub price_label: String,
    pub per_person: Option<i64>,
    pub level: Option<Level>,
    pub price: Series,
    pub band: Option<(i64, i64)>,
    pub band_source: Option<String>,
    pub depart_weekdays: Bars,
    pub purchase_weekdays: Bars,
    pub lead_time: Series,
    pub grid: Vec<GridCell>,
    pub options: Vec<OptionRow>,
    pub google_url: Option<String>,
}

#[server]
pub async fn get_trip(id: i64) -> Result<Option<TripDetail>, ServerFnError> {
    let engine = crate::server::engine()?;
    detail(&engine, id).await.map_err(crate::server::fail)
}

#[cfg(feature = "ssr")]
const TOP_OPTIONS: usize = 10;

#[cfg(feature = "ssr")]
async fn detail(engine: &flinder_engine::Engine, id: i64) -> anyhow::Result<Option<TripDetail>> {
    use flinder_analytics::{BandSource, by_depart_weekday, by_purchase_weekday, date_grid};
    use flinder_core::dates::{pair_text, trip_dates_text};
    use flinder_engine::{HistoryInsights, latest_best, observed_price};

    let Some(trip) = engine.store.get_trip(id).await? else {
        return Ok(None);
    };
    let observations = engine.store.observations(id).await?;
    let insights = HistoryInsights::from(&observations);
    let priced: Vec<_> = observations
        .iter()
        .filter_map(|o| observed_price(o).map(|price| (o, price)))
        .collect();

    let series = engine.trip_series(&trip, &observations).await?;
    let first_day = series.first().map(|p| p.at);
    let price = Series {
        points: series
            .iter()
            .map(|p| {
                let offset = first_day.map_or(0, |first| (p.at - first).num_days());
                (offset as f64, p.price as f64)
            })
            .collect(),
        labels: series
            .iter()
            .map(|p| p.at.format("%b %-d").to_string())
            .collect(),
    };

    let depart_stats = by_depart_weekday(
        &priced
            .iter()
            .map(|(o, p)| (o.dates.depart, *p))
            .collect::<Vec<_>>(),
    );
    let purchase_stats = by_purchase_weekday(
        &priced
            .iter()
            .map(|(o, p)| (o.observed_at, *p))
            .collect::<Vec<_>>(),
    );
    let bars = |stats: &[flinder_analytics::WeekdayStat], best: Option<chrono::Weekday>| Bars {
        bars: stats
            .iter()
            .map(|s| (s.weekday.to_string(), s.median))
            .collect(),
        best: best.and_then(|w| stats.iter().position(|s| s.weekday == w)),
    };

    let lead_buckets: Vec<_> = insights.lead_time.iter().rev().collect();
    let lead_time = Series {
        points: lead_buckets
            .iter()
            .map(|p| (-(p.days_before as f64), p.median as f64))
            .collect(),
        labels: lead_buckets
            .iter()
            .map(|p| format!("{}+ days before", p.days_before))
            .collect(),
    };

    let latest_run = observations.iter().map(|o| o.run_id).max();
    let latest: Vec<_> = priced
        .iter()
        .filter(|(o, _)| Some(o.run_id) == latest_run)
        .collect();
    let grid = date_grid(
        latest
            .iter()
            .map(|(o, price)| flinder_analytics::GridCell {
                depart: o.dates.depart,
                ret: o.dates.ret,
                price: *price,
                source: o.source.clone(),
            })
            .collect(),
    )
    .into_iter()
    .map(|c| GridCell {
        depart: c.depart.to_string(),
        ret: c.ret.map(|d| d.to_string()),
        price: c.price,
    })
    .collect();

    let mut ranked: Vec<_> = latest
        .iter()
        .filter_map(|(o, _)| o.best.as_ref().map(|b| (o.dates, b)))
        .collect();
    ranked.sort_by_key(|(_, b)| b.cost.effective);
    let best = latest_best(&observations);
    let google_url = match ranked.first() {
        Some((dates, best)) => Some(google_link(engine, &trip, *dates, best).await?),
        None => None,
    };
    let options = ranked
        .iter()
        .take(TOP_OPTIONS)
        .map(|(dates, b)| crate::server::option_row(pair_text(dates), b, &trip.passengers))
        .collect();

    let from = if trip.origin.is_empty() {
        "home"
    } else {
        &trip.origin
    };
    let global_stops = engine.store.load_prefs().await?.max_stops;
    Ok(Some(TripDetail {
        stop_limit: stop_limit_text(trip.max_stops, global_stops),
        id: trip.id,
        route: format!("{from} → {}", trip.destination),
        dates: trip_dates_text(&trip.dates),
        target: trip.target_price,
        observations: observations.len(),
        latest_best: best.as_ref().map(|b| b.price),
        party: trip.passengers.summary(),
        price_label: trip.passengers.total_label(),
        per_person: best
            .as_ref()
            .and_then(|b| trip.passengers.per_person(b.price)),
        level: crate::server::level(best.and_then(|b| b.level)),
        price,
        band: insights.band.map(|b| (b.low, b.high)),
        band_source: insights.band.map(|b| {
            match b.source {
                BandSource::Google => "Google's typical range",
                BandSource::Observed => "middle half of observed prices",
            }
            .to_string()
        }),
        depart_weekdays: bars(&depart_stats, insights.depart_weekday),
        purchase_weekdays: bars(&purchase_stats, insights.purchase_weekday),
        lead_time,
        grid,
        options,
        google_url,
        name: trip.name,
    }))
}

#[cfg(feature = "ssr")]
async fn google_link(
    engine: &flinder_engine::Engine,
    trip: &flinder_store::Trip,
    dates: flinder_core::DatePair,
    best: &flinder_core::Ranked,
) -> anyhow::Result<String> {
    use flinder_core::SearchQuery;

    let prefs = engine.store.load_prefs().await?;
    let origin = if trip.origin.is_empty() {
        best.itinerary.origin().to_string()
    } else {
        trip.origin.clone()
    };
    let query = SearchQuery {
        origin,
        destination: trip.destination.clone(),
        dates,
        cabin: trip.cabin,
        passengers: trip.passengers,
        max_stops: trip.max_stops.or(prefs.max_stops),
        currency: prefs.currency,
    };
    Ok(flinder_sources::google::tfs::search_url_within(
        &query,
        &trip.times,
    ))
}

#[cfg(feature = "ssr")]
fn stop_limit_text(trip: Option<u8>, global: Option<u8>) -> String {
    let most = |max: u8| match max {
        0 => "Nonstop only".to_string(),
        1 => "At most 1 stop each way".to_string(),
        n => format!("At most {n} stops each way"),
    };
    match (trip, global) {
        (Some(max), _) => most(max),
        (None, Some(max)) => format!("{} (preference)", most(max)),
        (None, None) => "Any number of stops (preference)".to_string(),
    }
}

#[component]
pub fn TripPage() -> impl IntoView {
    let params = use_params_map();
    let id = move || {
        params
            .read()
            .get("id")
            .and_then(|id| id.parse::<i64>().ok())
    };
    let detail = Resource::new(id, |id| async move {
        match id {
            Some(id) => get_trip(id).await,
            None => Ok(None),
        }
    });
    view! {
        <Suspense fallback=|| view! { <p class="muted">"Loading trip…"</p> }>
            {move || Suspend::new(async move {
                match detail.await {
                    Ok(Some(trip)) => view! { <TripView trip /> }.into_any(),
                    Ok(None) => view! {
                        <section class="empty-state">
                            <h1>"Trip not found"</h1>
                            <a class="button" href="/">"Back to trips"</a>
                        </section>
                    }
                    .into_any(),
                    Err(e) => view! { <ErrorNote message=error_text(&e) /> }.into_any(),
                }
            })}
        </Suspense>
    }
}

#[component]
fn TripView(trip: TripDetail) -> impl IntoView {
    let header = view! {
        <header class="trip-header">
            <h1>{trip.name.clone()}</h1>
            <p class="muted">{trip.route.clone()} " · " {trip.dates.clone()} " · " {trip.party.clone()} " · " {trip.stop_limit.clone()}</p>
            <div class="trip-price">
                <span class="price hero">{trip.latest_best.map_or_else(|| "No price yet".to_string(), money)}</span>
                {trip.latest_best.and(super::price_detail(&trip.price_label, trip.per_person)).map(|text| view! { <span class="muted small-print">{text}</span> })}
                <LevelBadge level=trip.level />
                {trip.target.map(|t| view! { <span class="muted">"Target " {money(t)}</span> })}
            </div>
            {trip.google_url.clone().map(|url| view! {
                <a class="button secondary" href=url target="_blank" rel="noopener noreferrer">"All flights on Google"</a>
            })}
        </header>
    };
    if trip.observations == 0 {
        return view! {
            {header}
            <section class="empty-state">
                <h2>"No observations yet"</h2>
                <p>"Prices appear after the first scheduled check. Run " <code>"flinder check --force"</code> " to check now."</p>
            </section>
        }
        .into_any();
    }
    let band_note = trip
        .band_source
        .clone()
        .map(|source| format!("Shaded band: {source}."));
    view! {
        {header}
        <div class="chart-grid">
            <section class="card">
                <h2>"Price over time"</h2>
                <p class="muted small">"Cheapest observed fare per day. " {band_note}</p>
                <LineChart
                    points=trip.price.points.clone()
                    band=trip.band.map(|(low, high)| (low as f64, high as f64))
                    x_labels=trip.price.labels.clone()
                    y_fmt=money_f64
                    label="Cheapest observed fare per day".to_string()
                />
            </section>
            <section class="card">
                <h2>"Price by days before departure"</h2>
                <p class="muted small">"Median fare in weekly buckets."</p>
                <LineChart
                    points=trip.lead_time.points.clone()
                    band=None
                    x_labels=trip.lead_time.labels.clone()
                    y_fmt=money_f64
                    label="Median fare by days before departure".to_string()
                />
            </section>
            <section class="card">
                <h2>"Best day to fly"</h2>
                <p class="muted small">"Median fare by departure weekday; the cheapest day with three or more samples is highlighted."</p>
                <BarChart
                    bars=trip.depart_weekdays.bars.clone()
                    highlight=trip.depart_weekdays.best
                    label="Median fare by departure weekday".to_string()
                />
            </section>
            <section class="card">
                <h2>"Best day to buy"</h2>
                <p class="muted small">"Median fare by the weekday it was observed."</p>
                <BarChart
                    bars=trip.purchase_weekdays.bars.clone()
                    highlight=trip.purchase_weekdays.best
                    label="Median fare by purchase weekday".to_string()
                />
            </section>
        </div>
        <section class="card">
            <h2>"Date grid"</h2>
            <p class="muted small">"Latest cheapest fare per departure (rows) and return (columns). Colour runs from cheapest to priciest, as in the legend."</p>
            <div class="grid-scroll">
                <DateGrid cells=trip.grid.clone() label="Latest fare by departure and return date".to_string() />
            </div>
        </section>
        <section class="card">
            <h2>"Latest options"</h2>
            <p class="muted small">"Ranked by effective cost: price plus the value of time, stops, airport, red-eye, airline and late-arrival preferences. Book opens the trip on Google; Pick return opens Google with that outbound selected."</p>
            {if trip.options.is_empty() {
                view! { <p class="empty">"The latest check found no bookable options."</p> }.into_any()
            } else {
                view! { <OptionsTable rows=trip.options.clone() show_dates=true /> }.into_any()
            }}
        </section>
    }
    .into_any()
}
