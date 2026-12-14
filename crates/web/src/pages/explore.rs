use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use serde::{Deserialize, Serialize};

use super::{ErrorNote, Level, LevelBadge, error_text};
use crate::charts::money;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ExploreForm {
    pub depart: String,
    pub ret: String,
    pub nights: String,
    pub max_price: String,
    #[serde(default)]
    pub adults: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExploreRow {
    pub destination: String,
    pub dates: String,
    pub cached: Option<i64>,
    pub cached_note: Option<String>,
    pub price: Option<i64>,
    pub effective: Option<i64>,
    pub airline: String,
    pub stops: Option<u32>,
    pub level: Option<Level>,
    pub search_href: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExploreView {
    pub configured: bool,
    pub watchlist: Vec<String>,
    pub hits: Option<Vec<ExploreRow>>,
    pub price_note: Option<String>,
}

#[server]
pub async fn explore_flights(form: ExploreForm) -> Result<ExploreView, ServerFnError> {
    let engine = crate::server::engine()?;
    run_explore(&engine, &form)
        .await
        .map_err(crate::server::fail)
}

#[cfg(feature = "ssr")]
fn cached_note(hit: &flinder_engine::ExploreHit) -> Option<String> {
    use flinder_core::dates::pair_text;
    use flinder_engine::CacheMatch;

    match (hit.cache, hit.cached_dates) {
        (CacheMatch::OtherDates, Some(cached)) => Some(format!("for {}", pair_text(&cached))),
        (CacheMatch::MonthFallback, _) => Some("none cached in your window".to_string()),
        (CacheMatch::NotCached, _) => Some("no cached price".to_string()),
        _ => None,
    }
}

#[cfg(feature = "ssr")]
fn party_note(party: &flinder_core::Passengers) -> Option<String> {
    let scale = party.price_scale();
    (scale > 1).then(|| {
        format!(
            "Prices are the {}. Cached prices are Travelpayouts per-person fares multiplied by {scale}.",
            party.total_label()
        )
    })
}

#[cfg(feature = "ssr")]
async fn run_explore(
    engine: &flinder_engine::Engine,
    form: &ExploreForm,
) -> anyhow::Result<ExploreView> {
    use anyhow::Context;
    use flinder_core::dates::{pair_text, parse_trip_dates};
    use flinder_engine::ExploreRequest;

    use crate::server::optional;

    let configured = engine.calendar.is_some();
    let watchlist = engine.store.watchlist().await?;
    let Some(depart) = optional(&form.depart) else {
        return Ok(ExploreView {
            configured,
            watchlist,
            hits: None,
            price_note: None,
        });
    };
    let max_price = optional(&form.max_price)
        .map(|text| text.trim_start_matches('$').parse::<i64>())
        .transpose()
        .context("max price must be a whole number")?;
    let adults = optional(&form.adults)
        .map(|text| text.parse::<u8>())
        .transpose()
        .context("adults must be a whole number")?;
    let party = engine.passengers(adults, None).await?;
    let request = ExploreRequest {
        dates: parse_trip_dates(depart, optional(&form.ret), optional(&form.nights), None)?,
        max_price,
        destinations: None,
        adults: party.adults,
        children: party.children,
    };
    let hits = engine.explore(&request).await?;
    let rows = hits
        .into_iter()
        .map(|hit| {
            let live = hit.live.as_ref();
            let level = live.and_then(|l| hit.insight.as_ref().and_then(|i| i.level(l.cost.price)));
            let ret = hit.dates.ret.map(|d| d.to_string()).unwrap_or_default();
            ExploreRow {
                search_href: format!(
                    "/search?to={}&depart={}&ret={ret}&adults={}&children={}",
                    hit.destination, hit.dates.depart, party.adults, party.children
                ),
                dates: pair_text(&hit.dates),
                cached: hit.cached_price,
                cached_note: cached_note(&hit),
                price: live.map(|l| l.cost.price),
                effective: live.map(|l| l.cost.effective),
                airline: live.map(|l| l.itinerary.airline_text()).unwrap_or_default(),
                stops: live.map(|l| l.itinerary.stops()),
                level: crate::server::level(level),
                destination: hit.destination,
            }
        })
        .collect();
    Ok(ExploreView {
        configured,
        watchlist,
        hits: Some(rows),
        price_note: party_note(&party),
    })
}

#[component]
pub fn ExplorePage() -> impl IntoView {
    let query = use_query_map();
    let form = move || {
        let q = query.read();
        let field = |key: &str| q.get(key).unwrap_or_default();
        ExploreForm {
            depart: field("depart"),
            ret: field("ret"),
            nights: field("nights"),
            max_price: field("max_price"),
            adults: field("adults"),
        }
    };
    let results = Resource::new(form, explore_flights);
    view! {
        <h1>"Explore"</h1>
        {move || view! { <ExploreFields form=form() /> }}
        <Suspense fallback=|| view! { <p class="muted">"Looking for cheap destinations…"</p> }>
            {move || Suspend::new(async move {
                match results.await {
                    Ok(view) => view! { <ExploreResults view /> }.into_any(),
                    Err(e) => view! { <ErrorNote message=error_text(&e) /> }.into_any(),
                }
            })}
        </Suspense>
    }
}

#[component]
fn ExploreFields(form: ExploreForm) -> impl IntoView {
    view! {
        <form class="card form-grid" method="get" action="/explore">
            <label>"Depart" <input name="depart" value=form.depart placeholder="2026-12-01..2026-12-31" required /></label>
            <label>"Return" <input name="ret" value=form.ret placeholder="optional" /></label>
            <label>"Or nights" <input name="nights" value=form.nights placeholder="5-7 (optional)" inputmode="numeric" /></label>
            <label>"Max price" <input name="max_price" value=form.max_price placeholder="400" inputmode="numeric" /></label>
            <label>"Adults" <input name="adults" value=form.adults placeholder="1" inputmode="numeric" /></label>
            <div class="form-actions"><button type="submit">"Explore"</button></div>
        </form>
    }
}

#[component]
fn ExploreResults(view: ExploreView) -> impl IntoView {
    let notice = (!view.configured).then(|| {
        let watching = if view.watchlist.is_empty() {
            "Your watchlist is empty, so there is nothing to explore yet.".to_string()
        } else {
            format!("Until then, explore checks only your watchlist: {}.", view.watchlist.join(", "))
        };
        view! {
            <section class="notice" role="status">
                <h2>"Travelpayouts is not configured"</h2>
                <p>
                    "Add " <code>"travelpayouts_token = \"…\""</code> " to "
                    <code>"config.toml"</code> " in flinder's data folder to find the cheapest destinations from your home airports. "
                    {watching}
                </p>
            </section>
        }
    });
    let results = match view.hits {
        None => None,
        Some(hits) if hits.is_empty() => Some(
            view! { <p class="empty">"No destinations matched these dates and price."</p> }
                .into_any(),
        ),
        Some(hits) => {
            let party = view
                .price_note
                .clone()
                .map(|note| view! { <p class="muted small">{note}</p> });
            Some(view! { {party} <ExploreTable hits /> }.into_any())
        }
    };
    view! {
        {notice}
        {results}
    }
}

#[component]
fn ExploreTable(hits: Vec<ExploreRow>) -> impl IntoView {
    let rows = hits
        .into_iter()
        .map(|hit| {
            let price = hit.price.map_or_else(|| "–".to_string(), money);
            let effective = hit.effective.map_or_else(|| "–".to_string(), money);
            let stops = hit.stops.map_or_else(String::new, |s| s.to_string());
            view! {
                <tr>
                    <td data-label="To" class="strong"><a href=hit.search_href.clone()>{hit.destination.clone()}</a></td>
                    <td data-label="Dates">{hit.dates.clone()}</td>
                    <td data-label="Cached" class="num">{hit.cached.map(money)} " " {hit.cached_note.clone().map(|d| view! { <span class="muted small cached-dates">{d}</span> })}</td>
                    <td data-label="Live" class="num">{price} " " <LevelBadge level=hit.level /></td>
                    <td data-label="Effective" class="num strong">{effective}</td>
                    <td data-label="Airline">{hit.airline.clone()}</td>
                    <td data-label="Stops" class="num">{stops}</td>
                </tr>
            }
        })
        .collect_view();
    view! {
        <div class="table-wrap">
            <table class="options">
                <thead>
                    <tr>
                        <th scope="col">"To"</th>
                        <th scope="col">"Dates"</th>
                        <th scope="col" class="num">"Cached"</th>
                        <th scope="col" class="num">"Live"</th>
                        <th scope="col" class="num">"Effective"</th>
                        <th scope="col">"Airline"</th>
                        <th scope="col" class="num">"Stops"</th>
                    </tr>
                </thead>
                <tbody>{rows}</tbody>
            </table>
        </div>
    }
}
