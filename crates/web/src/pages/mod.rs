pub mod chat;
pub mod explore;
pub mod multi;
pub mod prefs;
pub mod search;
pub mod trip;
pub mod trips;

use leptos::prelude::*;
use serde::{Deserialize, Serialize};

use crate::charts::money;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    Low,
    Typical,
    High,
}

impl Level {
    fn text(self) -> &'static str {
        match self {
            Level::Low => "Low",
            Level::Typical => "Typical",
            Level::High => "High",
        }
    }

    fn class(self) -> &'static str {
        match self {
            Level::Low => "badge good",
            Level::Typical => "badge neutral",
            Level::High => "badge critical",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Level::Low => "↓",
            Level::Typical => "•",
            Level::High => "↑",
        }
    }
}

#[component]
pub fn LevelBadge(level: Option<Level>) -> impl IntoView {
    level.map(|level| {
        view! {
            <span class=level.class() title="Compared with Google's typical price range">
                <span class="badge-icon" aria-hidden="true">{level.icon()}</span>
                {level.text()}
            </span>
        }
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OptionRow {
    pub dates: String,
    pub airline: String,
    pub route: String,
    pub times: String,
    pub stops: u32,
    pub price: i64,
    pub per_person: Option<i64>,
    pub time_cost: i64,
    pub stop_cost: i64,
    pub airport_cost: i64,
    pub red_eye_cost: i64,
    pub airline_bonus: i64,
    pub late_cost: i64,
    pub effective: i64,
    pub notes: Vec<String>,
    pub link: Option<String>,
    pub bookable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LegRow {
    pub label: String,
    pub airline: String,
    pub flights: String,
    pub route: String,
    pub times: String,
    pub stops: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TripRow {
    pub dates: String,
    pub legs: Vec<LegRow>,
    pub price: i64,
    pub price_label: String,
    pub per_person: Option<i64>,
    pub effective: i64,
    pub reason: String,
    pub breakdown: String,
    pub notes: Vec<String>,
    pub link: Option<String>,
    pub bookable: bool,
}

pub fn price_detail(label: &str, per_person: Option<i64>) -> Option<String> {
    match per_person {
        Some(each) => Some(format!("{label} · {} per person", money(each))),
        None if label != "total" => Some(label.to_string()),
        None => None,
    }
}

#[component]
fn PriceCell(price: i64, per_person: Option<i64>) -> impl IntoView {
    view! {
        <div>
            {money(price)}
            {per_person.map(|each| view! { <span class="muted block small-print">{format!("{} pp", money(each))}</span> })}
        </div>
    }
}

fn stops_text(stops: u32) -> String {
    match stops {
        0 => "nonstop".to_string(),
        1 => "1 stop".to_string(),
        n => format!("{n} stops"),
    }
}

#[component]
pub fn FlightLink(
    link: Option<String>,
    bookable: bool,
    #[prop(optional)] large: bool,
) -> impl IntoView {
    link.map(|href| {
        let (text, class) = match (bookable, large) {
            (true, true) => ("Book", "button book large"),
            (true, false) => ("Book", "button book"),
            (false, true) => ("Pick return", "button secondary large"),
            (false, false) => ("Pick return", "button secondary"),
        };
        view! { <a class=class href=href target="_blank" rel="noopener noreferrer">{text}</a> }
    })
}

#[component]
fn LegLine(leg: LegRow) -> impl IntoView {
    view! {
        <div class="leg">
            <span class="leg-label">{leg.label}</span>
            <span>{leg.times}</span>
            <span class="muted">{format!("{} · {} · {} · {}", leg.route, leg.airline, leg.flights, stops_text(leg.stops))}</span>
        </div>
    }
}

#[component]
pub fn BestPick(trip: TripRow, settled: bool) -> impl IntoView {
    let title = if settled { "Best pick" } else { "Best so far" };
    let legs = trip
        .legs
        .into_iter()
        .map(|leg| view! { <LegLine leg /> })
        .collect_view();
    let notes = trip.notes.join("; ");
    view! {
        <section class="card best-pick" aria-label=title>
            <div class="best-head">
                <span class="badge good">{title}</span>
                <span class="muted">{trip.dates}</span>
            </div>
            <div class="best-body">
                <div class="best-legs">{legs}</div>
                <div class="best-price">
                    <span class="price hero">{money(trip.price)}</span>
                    {price_detail(&trip.price_label, trip.per_person).map(|text| view! { <span class="muted small-print">{text}</span> })}
                    <span class="muted">{format!("{} effective", money(trip.effective))}</span>
                </div>
            </div>
            <p class="best-reason">{trip.reason}<span class="muted block">{notes}</span></p>
            <FlightLink link=trip.link bookable=trip.bookable large=true />
        </section>
    }
}

#[component]
pub fn TripsTable(trips: Vec<TripRow>, show_dates: bool) -> impl IntoView {
    let body = trips
        .into_iter()
        .map(|trip| {
            let notes = trip.notes.join("; ");
            let dates = show_dates.then(|| view! { <td data-label="Dates">{trip.dates.clone()}</td> });
            let legs = trip
                .legs
                .into_iter()
                .map(|leg| view! { <LegLine leg /> })
                .collect_view();
            view! {
                <tr>
                    {dates}
                    <td data-label="Effective" class="num strong">{money(trip.effective)}</td>
                    <td data-label="Price" class="num"><PriceCell price=trip.price per_person=trip.per_person /></td>
                    <td data-label="Flights"><div class="legs">{legs}</div></td>
                    <td data-label="Breakdown" class="breakdown"><div>{trip.breakdown}<span class="muted block">{notes}</span></div></td>
                    <td data-label="Link"><FlightLink link=trip.link bookable=trip.bookable /></td>
                </tr>
            }
        })
        .collect_view();
    let dates_head = show_dates.then(|| view! { <th scope="col">"Dates"</th> });
    view! {
        <div class="table-wrap">
            <table class="options">
                <thead>
                    <tr>
                        {dates_head}
                        <th scope="col" class="num">"Effective"</th>
                        <th scope="col" class="num">"Price"</th>
                        <th scope="col">"Flights"</th>
                        <th scope="col">"Breakdown"</th>
                        <th scope="col"><span class="sr-only">"Link"</span></th>
                    </tr>
                </thead>
                <tbody>{body}</tbody>
            </table>
        </div>
    }
}

fn signed(amount: i64) -> String {
    if amount > 0 {
        format!("+{}", money(amount))
    } else {
        money(amount)
    }
}

fn breakdown(row: &OptionRow) -> String {
    let parts = [
        ("time", row.time_cost),
        ("stops", row.stop_cost),
        ("airport", row.airport_cost),
        ("red-eye", row.red_eye_cost),
        ("airline", row.airline_bonus),
        ("late arrival", row.late_cost),
    ];
    let shown: Vec<String> = parts
        .iter()
        .filter(|(_, amount)| *amount != 0)
        .map(|(name, amount)| format!("{name} {}", signed(*amount)))
        .collect();
    if shown.is_empty() {
        "no adjustments".to_string()
    } else {
        shown.join(" · ")
    }
}

#[component]
pub fn OptionsTable(rows: Vec<OptionRow>, show_dates: bool) -> impl IntoView {
    let show_links = rows.iter().any(|row| row.link.is_some());
    let body = rows
        .into_iter()
        .map(|row| {
            let summary = breakdown(&row);
            let notes = row.notes.join("; ");
            let dates = show_dates.then(|| view! { <td data-label="Dates">{row.dates.clone()}</td> });
            let link = show_links.then(|| view! { <td data-label="Link"><FlightLink link=row.link.clone() bookable=row.bookable /></td> });
            view! {
                <tr>
                    {dates}
                    <td data-label="Effective" class="num strong">{money(row.effective)}</td>
                    <td data-label="Price" class="num"><PriceCell price=row.price per_person=row.per_person /></td>
                    <td data-label="Airline">{row.airline.clone()}</td>
                    <td data-label="Route"><div>{row.route.clone()}<span class="muted block">{row.times.clone()}</span></div></td>
                    <td data-label="Stops" class="num">{row.stops}</td>
                    <td data-label="Breakdown" class="breakdown"><div>{summary}<span class="muted block">{notes}</span></div></td>
                    {link}
                </tr>
            }
        })
        .collect_view();
    let dates_head = show_dates.then(|| view! { <th scope="col">"Dates"</th> });
    let link_head =
        show_links.then(|| view! { <th scope="col"><span class="sr-only">"Link"</span></th> });
    view! {
        <div class="table-wrap">
            <table class="options">
                <thead>
                    <tr>
                        {dates_head}
                        <th scope="col" class="num">"Effective"</th>
                        <th scope="col" class="num">"Price"</th>
                        <th scope="col">"Airline"</th>
                        <th scope="col">"Route"</th>
                        <th scope="col" class="num">"Stops"</th>
                        <th scope="col">"Breakdown"</th>
                        {link_head}
                    </tr>
                </thead>
                <tbody>{body}</tbody>
            </table>
        </div>
    }
}

#[component]
pub fn ErrorNote(message: String) -> impl IntoView {
    view! { <p class="error" role="alert">{message}</p> }
}

pub fn error_text(error: &ServerFnError) -> String {
    match error {
        ServerFnError::ServerError(message) => message.clone(),
        other => other.to_string(),
    }
}
