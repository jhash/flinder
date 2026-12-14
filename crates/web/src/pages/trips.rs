use leptos::prelude::*;
use serde::{Deserialize, Serialize};

use super::{ErrorNote, Level, LevelBadge, error_text};
use crate::charts::{Sparkline, money};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TripSummary {
    pub id: i64,
    pub name: String,
    pub route: String,
    pub dates: String,
    pub latest_best: Option<i64>,
    pub level: Option<Level>,
    pub spark: Vec<i64>,
    pub active: bool,
}

#[server]
pub async fn list_trips() -> Result<Vec<TripSummary>, ServerFnError> {
    let engine = crate::server::engine()?;
    summaries(&engine).await.map_err(crate::server::fail)
}

#[cfg(feature = "ssr")]
async fn summaries(engine: &flinder_engine::Engine) -> anyhow::Result<Vec<TripSummary>> {
    use flinder_core::dates::trip_dates_text;
    use flinder_engine::latest_best;

    let trips = engine.store.list_trips(false).await?;
    let mut out = Vec::with_capacity(trips.len());
    for trip in trips {
        let observations = engine.store.observations(trip.id).await?;
        let best = latest_best(&observations);
        let spark = engine.trip_series(&trip, &observations).await?;
        let from = if trip.origin.is_empty() {
            "home"
        } else {
            &trip.origin
        };
        out.push(TripSummary {
            id: trip.id,
            route: format!("{from} → {}", trip.destination),
            dates: trip_dates_text(&trip.dates),
            latest_best: best.as_ref().map(|b| b.price),
            level: crate::server::level(best.and_then(|b| b.level)),
            spark: spark.iter().map(|p| p.price).collect(),
            active: trip.active,
            name: trip.name,
        });
    }
    Ok(out)
}

#[component]
pub fn TripsPage() -> impl IntoView {
    let trips = Resource::new(|| (), |_| list_trips());
    view! {
        <h1>"Trips"</h1>
        <Suspense fallback=|| view! { <p class="muted">"Loading trips…"</p> }>
            {move || Suspend::new(async move {
                match trips.await {
                    Ok(list) if list.is_empty() => view! { <NoTrips /> }.into_any(),
                    Ok(list) => view! { <TripList trips=list /> }.into_any(),
                    Err(e) => view! { <ErrorNote message=error_text(&e) /> }.into_any(),
                }
            })}
        </Suspense>
    }
}

#[component]
fn NoTrips() -> impl IntoView {
    view! {
        <section class="empty-state">
            <h2>"No trips yet"</h2>
            <p>
                "Search for a flight and choose " <strong>"Track this"</strong>
                ", or run " <code>"flinder track LAX --depart 2026-12-20"</code> "."
            </p>
            <a class="button" href="/search">"Search flights"</a>
        </section>
    }
}

#[component]
fn TripList(trips: Vec<TripSummary>) -> impl IntoView {
    let cards = trips
        .into_iter()
        .map(|trip| {
            let price = trip.latest_best.map_or_else(|| "No price yet".to_string(), money);
            let status = (!trip.active).then(|| view! { <span class="badge neutral">"Paused"</span> });
            view! {
                <li class="card trip-card">
                    <div class="trip-main">
                        <a class="trip-name" href=format!("/trips/{}", trip.id)>{trip.name.clone()}</a>
                        <p class="muted">{trip.route.clone()} " · " {trip.dates.clone()}</p>
                    </div>
                    <div class="trip-price">
                        <span class="price">{price}</span>
                        <LevelBadge level=trip.level />
                        {status}
                    </div>
                    <Sparkline values=trip.spark.clone() />
                </li>
            }
        })
        .collect_view();
    view! { <ul class="trip-list">{cards}</ul> }
}
