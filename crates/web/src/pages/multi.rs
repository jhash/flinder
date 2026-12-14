use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use leptos_router::params::ParamsMap;
use serde::{Deserialize, Serialize};

use super::search::{PartyPicker, passenger_defaults};
use super::{ErrorNote, LegRow, PriceCell, error_text, price_detail, stops_text};
use crate::charts::money;

const MIN_LEGS: usize = 2;
const MAX_LEGS: usize = 6;
const SEPARATE_TICKETS_WARNING: &str =
    "Separate tickets: no protection if a leg is delayed; add buffer.";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LegForm {
    pub from: String,
    pub to: String,
    pub depart: String,
    pub stay: String,
    #[serde(default)]
    pub depart_times: String,
    #[serde(default)]
    pub arrive_times: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MultiForm {
    pub legs: Vec<LegForm>,
    pub adults: String,
    #[serde(default)]
    pub children: String,
    #[serde(default)]
    pub infants: String,
}

impl MultiForm {
    pub fn from_params(params: &ParamsMap) -> (Self, bool) {
        let field = |key: String| params.get(&key).unwrap_or_default();
        let count = params
            .get("n")
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(MIN_LEGS)
            .clamp(MIN_LEGS, MAX_LEGS);
        let mut legs: Vec<LegForm> = (1..=count)
            .map(|i| LegForm {
                from: field(format!("from{i}")),
                to: field(format!("to{i}")),
                depart: field(format!("date{i}")),
                stay: field(format!("stay{i}")),
                depart_times: field(format!("dep{i}")),
                arrive_times: field(format!("arr{i}")),
            })
            .collect();
        let adding = params.get("add").is_some();
        let removing = params.get("remove").and_then(|i| i.parse::<usize>().ok());
        if adding && legs.len() < MAX_LEGS {
            let from = legs.last().map(|l| l.to.clone()).unwrap_or_default();
            legs.push(LegForm {
                from,
                ..LegForm::default()
            });
        }
        if let Some(i) = removing
            && legs.len() > MIN_LEGS
            && (1..=legs.len()).contains(&i)
        {
            legs.remove(i - 1);
        }
        let go = params.get("go").is_some_and(|v| v == "1") && !adding && removing.is_none();
        let form = Self {
            legs,
            adults: params.get("adults").unwrap_or_default(),
            children: params.get("children").unwrap_or_default(),
            infants: params.get("infants").unwrap_or_default(),
        };
        (form, go)
    }

    pub fn to_query(&self) -> String {
        let mut pairs = vec![("n".to_string(), self.legs.len().to_string())];
        for (i, leg) in self.legs.iter().enumerate() {
            let n = i + 1;
            pairs.push((format!("from{n}"), leg.from.clone()));
            pairs.push((format!("to{n}"), leg.to.clone()));
            pairs.push((format!("date{n}"), leg.depart.clone()));
            pairs.push((format!("stay{n}"), leg.stay.clone()));
            pairs.push((format!("dep{n}"), leg.depart_times.clone()));
            pairs.push((format!("arr{n}"), leg.arrive_times.clone()));
        }
        pairs.push(("adults".to_string(), self.adults.clone()));
        pairs.push(("children".to_string(), self.children.clone()));
        pairs.push(("infants".to_string(), self.infants.clone()));
        pairs
            .into_iter()
            .map(|(k, v)| format!("{k}={}", encode(&v)))
            .collect::<Vec<_>>()
            .join("&")
    }

    fn is_ready(&self) -> bool {
        self.legs.iter().all(|l| !l.to.trim().is_empty())
            && self
                .legs
                .first()
                .is_some_and(|l| !l.depart.trim().is_empty())
    }
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultiRow {
    pub dates: String,
    pub airline: String,
    pub legs: Vec<LegRow>,
    pub leg_prices: Vec<i64>,
    pub price: i64,
    pub per_person: Option<i64>,
    pub effective: i64,
    pub reason: String,
    pub notes: Vec<String>,
    pub one_ticket_url: Option<String>,
    pub search_url: String,
    pub leg_links: Vec<Option<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MultiView {
    pub price_label: String,
    pub one_ticket: Vec<MultiRow>,
    pub separate: Vec<MultiRow>,
    pub google_url: Option<String>,
    pub requests: usize,
    pub requests_uncapped: usize,
    pub combos: usize,
    pub combos_uncapped: usize,
    pub capped: bool,
    pub errors: Vec<String>,
}

#[server]
pub async fn multi_city_search(form: MultiForm) -> Result<MultiView, ServerFnError> {
    use super::search::{party_counts, party_passengers};

    let engine = crate::server::engine()?;
    let counts =
        party_counts(&form.adults, &form.children, &form.infants).map_err(crate::server::fail)?;
    let party = party_passengers(&engine, counts)
        .await
        .map_err(crate::server::fail)?;
    let query = multi_query(&form, party).map_err(crate::server::fail)?;
    let outcome = engine
        .multi_city(&query, flinder_engine::DEFAULT_MULTI_CITY_REQUESTS)
        .await
        .map_err(crate::server::fail)?;
    Ok(multi_view(&outcome, &party))
}

#[cfg(feature = "ssr")]
fn multi_query(
    form: &MultiForm,
    party: flinder_core::Passengers,
) -> anyhow::Result<flinder_core::MultiCityQuery> {
    use anyhow::Context;
    use flinder_core::dates::{parse_date_spec, parse_nights};
    use flinder_core::multi::parse_place;
    use flinder_core::{Cabin, LegSpec, LegTimes, MultiCityQuery, Stay, TimeWindow};

    use crate::server::optional;

    let legs = form
        .legs
        .iter()
        .enumerate()
        .map(|(i, leg)| {
            let to = optional(&leg.to).with_context(|| format!("leg {} needs a To", i + 1))?;
            let stay = optional(&leg.stay)
                .filter(|_| i > 0)
                .map(parse_nights)
                .transpose()?
                .map(|(min_nights, max_nights)| Stay {
                    min_nights,
                    max_nights,
                });
            Ok(LegSpec {
                from: parse_place(leg_origin(form, i))?,
                to: parse_place(to)?,
                depart: optional(&leg.depart).map(parse_date_spec).transpose()?,
                stay,
                times: LegTimes {
                    depart: TimeWindow::parse(&leg.depart_times)
                        .with_context(|| format!("leg {} departs", i + 1))?,
                    arrive: TimeWindow::parse(&leg.arrive_times)
                        .with_context(|| format!("leg {} arrives", i + 1))?,
                },
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let query = MultiCityQuery {
        legs,
        cabin: Cabin::Economy,
        passengers: party.validated()?,
    };
    query.validate()?;
    Ok(query)
}

#[cfg(feature = "ssr")]
fn leg_origin(form: &MultiForm, index: usize) -> &str {
    use crate::server::optional;

    let previous_stop = index
        .checked_sub(1)
        .and_then(|before| optional(&form.legs[before].to));
    optional(&form.legs[index].from)
        .or(previous_stop)
        .unwrap_or(flinder_core::multi::HOME)
}

#[cfg(feature = "ssr")]
fn multi_row(ranked: &flinder_core::RankedMultiCity, party: &flinder_core::Passengers) -> MultiRow {
    let option = &ranked.option;
    let dates: Vec<String> = option
        .dates
        .iter()
        .map(|d| d.format("%b %d").to_string())
        .collect();
    let legs = option
        .legs
        .iter()
        .enumerate()
        .map(|(i, it)| LegRow {
            label: format!("Leg {}", i + 1),
            airline: it.airline_text(),
            flights: it.flight_numbers_text(),
            route: it.route_text(),
            times: it.times_text(),
            stops: it.stops(),
        })
        .collect();
    MultiRow {
        dates: dates.join(" · "),
        airline: option
            .legs
            .first()
            .map(|l| l.airline_text())
            .unwrap_or_default(),
        legs,
        leg_prices: option.legs.iter().map(|l| l.price.amount).collect(),
        price: ranked.cost.price,
        per_person: party.per_person(ranked.cost.price),
        effective: ranked.cost.effective,
        reason: ranked.cost.reason(),
        notes: ranked.cost.notes.clone(),
        one_ticket_url: option
            .carrier()
            .is_some()
            .then(|| option.one_ticket_url.clone()),
        search_url: option.search_url.clone(),
        leg_links: option.legs.iter().map(|l| l.booking_url.clone()).collect(),
    }
}

#[cfg(feature = "ssr")]
fn multi_view(
    outcome: &flinder_engine::MultiCityOutcome,
    party: &flinder_core::Passengers,
) -> MultiView {
    let rows = |ranked: &[flinder_core::RankedMultiCity]| -> Vec<MultiRow> {
        ranked.iter().map(|r| multi_row(r, party)).collect()
    };
    MultiView {
        price_label: party.total_label(),
        one_ticket: rows(&outcome.one_ticket),
        separate: rows(&outcome.itineraries),
        google_url: outcome.google_url.clone(),
        requests: outcome.requests_made,
        requests_uncapped: outcome.plan.requests_uncapped,
        combos: outcome.plan.combos.len(),
        combos_uncapped: outcome.plan.combos_uncapped,
        capped: outcome.plan.capped(),
        errors: outcome
            .warnings
            .iter()
            .cloned()
            .chain(outcome.legs.iter().filter_map(|l| {
                l.error
                    .as_ref()
                    .map(|e| format!("leg {} on {}: {e}", l.leg + 1, l.date))
            }))
            .collect(),
    }
}

#[component]
pub fn MultiPage() -> impl IntoView {
    let query = use_query_map();
    let parsed = Memo::new(move |_| MultiForm::from_params(&query.read()));
    let wanted = Memo::new(move |_| {
        let (form, go) = parsed.get();
        (go && form.is_ready()).then_some(form)
    });
    let results = Resource::new(
        move || wanted.get(),
        |form| async move {
            match form {
                Some(form) => multi_city_search(form).await.map(Some),
                None => Ok(None),
            }
        },
    );
    let defaults = Resource::new(|| (), |_| passenger_defaults());
    view! {
        <h1>"Multi-city"</h1>
        <p class="muted">"Several stops on one trip. Leave the first From empty for your home airports; a later blank From leaves from the previous stop. Nights in From count from the day the previous leg lands."</p>
        <Suspense fallback=move || view! { <MultiFields form=parsed.get().0 defaults=(1, 0) /> }>
            {move || Suspend::new(async move {
                let defaults = defaults.await.unwrap_or((1, 0));
                view! { <MultiFields form=parsed.get().0 defaults /> }
            })}
        </Suspense>
        <Suspense fallback=|| view! { <p class="muted" role="status">"Searching every leg on Google Flights… this can take a minute."</p> }>
            {move || Suspend::new(async move {
                match results.await {
                    Ok(Some(found)) => view! { <MultiResults found /> }.into_any(),
                    Ok(None) => ().into_any(),
                    Err(e) => view! { <ErrorNote message=error_text(&e) /> }.into_any(),
                }
            })}
        </Suspense>
    }
}

#[component]
fn MultiFields(form: MultiForm, defaults: (u8, u8)) -> impl IntoView {
    let count = form.legs.len();
    let legs = form
        .legs
        .into_iter()
        .enumerate()
        .map(|(i, leg)| {
            let n = i + 1;
            let remove = (count > MIN_LEGS).then(|| {
                view! { <button type="submit" class="button secondary" name="remove" value=n.to_string() aria-label=format!("Remove leg {n}")>"Remove"</button> }
            });
            let stay = (i > 0).then(|| {
                view! { <label>"Nights in From" <input name=format!("stay{n}") value=leg.stay.clone() placeholder="2-4 (optional)" inputmode="numeric" /></label> }
            });
            let date_hint = if i == 0 { "2026-12-19~1" } else { "optional with a stay" };
            view! {
                <fieldset class="multi-leg">
                    <legend>{format!("Leg {n}")}</legend>
                    <label>"From" <input name=format!("from{n}") value=leg.from placeholder="home" autocapitalize="characters" /></label>
                    <label>"To" <input name=format!("to{n}") value=leg.to placeholder="LAX or home" autocapitalize="characters" /></label>
                    <label>"Depart" <input name=format!("date{n}") value=leg.depart placeholder=date_hint /></label>
                    {stay}
                    <label>"Departs" <input name=format!("dep{n}") value=leg.depart_times placeholder="07:00-12:00 (optional)" /></label>
                    <label>"Arrives" <input name=format!("arr{n}") value=leg.arrive_times placeholder="-22:00 (optional)" /></label>
                    {remove}
                </fieldset>
            }
        })
        .collect_view();
    let add = (count < MAX_LEGS)
        .then(|| view! { <button type="submit" class="button secondary" name="add" value="1">"Add leg"</button> });
    view! {
        <form class="card multi-form" method="get" action="/multi">
            <button type="submit" name="go" value="1" class="sr-only" tabindex="-1" aria-hidden="true">"Search"</button>
            <input type="hidden" name="n" value=count.to_string() />
            {legs}
            <PartyPicker adults=form.adults children=form.children infants=form.infants defaults />
            <div class="form-actions">
                {add}
                <button type="submit" name="go" value="1">"Search"</button>
            </div>
        </form>
    }
}

#[component]
fn MultiResults(found: MultiView) -> impl IntoView {
    let google = found.google_url.clone().map(|url| {
        view! { <a class="button secondary" href=url target="_blank" rel="noopener noreferrer">"Open in Google Flights"</a> }
    });
    let counts = format!(
        "Searched {} of {} date combinations with {} Google requests",
        found.combos, found.combos_uncapped, found.requests
    );
    let capped = found.capped.then(|| {
        format!(
            "; all of them would take {} requests, so the dates were spread evenly",
            found.requests_uncapped
        )
    });
    let errors = (!found.errors.is_empty()).then(|| {
        let count = found.errors.len();
        let items = found
            .errors
            .iter()
            .map(|e| view! { <li>{e.clone()}</li> })
            .collect_view();
        view! {
            <details class="warnings">
                <summary>{format!("{count} leg searches had problems")}</summary>
                <ul>{items}</ul>
            </details>
        }
    });
    let empty = (found.one_ticket.is_empty() && found.separate.is_empty()).then(
        || view! { <p class="empty">"No complete itineraries for these legs and dates."</p> },
    );
    let price_label = found.price_label.clone();
    let mut one_ticket = found.one_ticket.into_iter();
    let mut separate = found.separate.into_iter();
    let one_best = one_ticket.next();
    let separate_best = separate.next();
    let one_rest: Vec<MultiRow> = one_ticket.collect();
    let separate_rest: Vec<MultiRow> = separate.collect();
    view! {
        <section class="results">
            <div class="results-bar">
                <span class="muted">{counts}{capped}</span>
                {google}
            </div>
            {errors}
            {empty}
            <div class="multi-picks">
                <OneTicketCard row=one_best />
                <SeparateCard row=separate_best label=price_label />
            </div>
            <MultiTable title="More one-ticket options" rows=one_rest one_ticket=true />
            <MultiTable title="More separate-ticket itineraries" rows=separate_rest one_ticket=false />
        </section>
    }
}

#[component]
fn MultiLegs(legs: Vec<LegRow>, prices: Vec<i64>, links: Vec<Option<String>>) -> impl IntoView {
    legs.into_iter()
        .zip(prices)
        .zip(links.into_iter().chain(std::iter::repeat(None)))
        .map(|((leg, price), link)| {
            let book = link.map(|href| {
                view! { <a class="button book" href=href target="_blank" rel="noopener noreferrer">{format!("Book {}", leg.label.to_lowercase())}</a> }
            });
            view! {
                <div class="leg multi-leg-line">
                    <span class="leg-label">{leg.label.clone()}</span>
                    <span>{leg.times.clone()}</span>
                    <span class="muted">{format!("{} · {} · {} · {} · {}", leg.route, leg.airline, leg.flights, stops_text(leg.stops), money(price))}</span>
                    {book}
                </div>
            }
        })
        .collect_view()
}

#[component]
fn OneTicketCard(row: Option<MultiRow>) -> impl IntoView {
    let Some(row) = row else {
        return view! {
            <section class="card multi-pick" aria-label="One ticket">
                <span class="badge neutral">"One ticket"</span>
                <p class="muted">"No itinerary keeps every leg on one airline. Open the multi-city search on Google Flights to price a mixed itinerary as one ticket."</p>
            </section>
        }
        .into_any();
    };
    let book = row.one_ticket_url.clone().map(|href| {
        view! { <a class="button book large" href=href target="_blank" rel="noopener noreferrer">"Book as one ticket"</a> }
    });
    view! {
        <section class="card best-pick multi-pick" aria-label="One ticket">
            <div class="best-head">
                <span class="badge good">"One ticket"</span>
                <span class="muted">{row.dates.clone()}</span>
            </div>
            <div class="best-legs">
                <MultiLegs legs=row.legs prices=row.leg_prices links=vec![] />
            </div>
            <p class="best-reason">
                {format!("All legs on {}. Google prices the multi-city ticket on its booking page; as separate one-ways these flights total {}{}.", row.airline, money(row.price), row.per_person.map(|each| format!(" ({} per person)", money(each))).unwrap_or_default())}
            </p>
            {book}
            <a class="button secondary" href=row.search_url target="_blank" rel="noopener noreferrer">"Open in Google Flights"</a>
        </section>
    }
    .into_any()
}

#[component]
fn SeparateCard(row: Option<MultiRow>, label: String) -> impl IntoView {
    row.map(|row| {
        let notes = row.notes.join("; ");
        view! {
            <section class="card best-pick multi-pick" aria-label="Separate tickets">
                <div class="best-head">
                    <span class="badge critical">"Separate tickets"</span>
                    <span class="muted">{row.dates.clone()}</span>
                </div>
                <div class="best-body">
                    <div class="best-legs">
                        <MultiLegs legs=row.legs prices=row.leg_prices links=row.leg_links />
                    </div>
                    <div class="best-price">
                        <span class="price hero">{money(row.price)}</span>
                        {price_detail(&label, row.per_person).map(|text| view! { <span class="muted small-print">{text}</span> })}
                        <span class="muted">{format!("{} effective", money(row.effective))}</span>
                    </div>
                </div>
                <p class="best-reason">{row.reason}<span class="muted block">{notes}</span></p>
                <p class="warning-note" role="note">{SEPARATE_TICKETS_WARNING}</p>
                <a class="button secondary" href=row.search_url target="_blank" rel="noopener noreferrer">"Price as one ticket on Google"</a>
            </section>
        }
    })
}

#[component]
fn MultiTable(title: &'static str, rows: Vec<MultiRow>, one_ticket: bool) -> impl IntoView {
    (!rows.is_empty()).then(|| {
        let body = rows
            .into_iter()
            .map(|row| {
                let link = if one_ticket {
                    row.one_ticket_url.clone().map(|href| {
                        view! { <a class="button book" href=href target="_blank" rel="noopener noreferrer">"Book as one ticket"</a> }.into_any()
                    })
                } else {
                    Some(view! { <a class="button secondary" href=row.search_url.clone() target="_blank" rel="noopener noreferrer">"Price as one ticket"</a> }.into_any())
                };
                let links = if one_ticket { vec![] } else { row.leg_links.clone() };
                view! {
                    <tr>
                        <td data-label="Dates">{row.dates.clone()}</td>
                        <td data-label="Effective" class="num strong">{money(row.effective)}</td>
                        <td data-label="Price" class="num"><PriceCell price=row.price per_person=row.per_person /></td>
                        <td data-label="Flights"><div class="legs"><MultiLegs legs=row.legs prices=row.leg_prices links /></div></td>
                        <td data-label="Link">{link}</td>
                    </tr>
                }
            })
            .collect_view();
        let price_head = if one_ticket { "One-ways total" } else { "Price" };
        view! {
            <h2>{title}</h2>
            <div class="table-wrap">
                <table class="options">
                    <thead>
                        <tr>
                            <th scope="col">"Dates"</th>
                            <th scope="col" class="num">"Effective"</th>
                            <th scope="col" class="num">{price_head}</th>
                            <th scope="col">"Flights"</th>
                            <th scope="col"><span class="sr-only">"Link"</span></th>
                        </tr>
                    </thead>
                    <tbody>{body}</tbody>
                </table>
            </div>
        }
    })
}

#[cfg(test)]
mod tests {
    use leptos_router::params::ParamsMap;

    use super::*;

    fn params(pairs: &[(&'static str, &str)]) -> ParamsMap {
        let mut map = ParamsMap::new();
        for (key, value) in pairs {
            map.insert(*key, value.to_string());
        }
        map
    }

    fn holiday() -> ParamsMap {
        params(&[
            ("n", "3"),
            ("from1", "home"),
            ("to1", "LAX"),
            ("date1", "2026-12-19"),
            ("from2", "LAX"),
            ("to2", "HNL"),
            ("stay2", "2-4"),
            ("from3", "HNL"),
            ("to3", "home"),
            ("stay3", "9-10"),
            ("adults", "2"),
            ("children", "1"),
            ("go", "1"),
        ])
    }

    #[test]
    fn form_round_trips_through_the_url_query() {
        let (form, go) = MultiForm::from_params(&holiday());
        assert!(go);
        assert_eq!(form.legs.len(), 3);
        assert_eq!(form.legs[1].stay, "2-4");
        assert_eq!(form.adults, "2");
        assert_eq!(form.children, "1");
        let query = form.to_query();
        let reparsed: Vec<(String, String)> = query
            .split('&')
            .map(|pair| {
                let (k, v) = pair.split_once('=').unwrap();
                (k.to_string(), v.to_string())
            })
            .collect();
        let mut map = ParamsMap::new();
        for (k, v) in reparsed {
            map.insert(k, v);
        }
        let (again, _) = MultiForm::from_params(&map);
        assert_eq!(again, form);
    }

    #[test]
    fn add_and_remove_edit_the_legs_without_searching() {
        let mut adding = holiday();
        adding.insert("add", "1".to_string());
        let (added, go) = MultiForm::from_params(&adding);
        assert_eq!(added.legs.len(), 4);
        assert!(!go);
        let mut removing = holiday();
        removing.insert("remove", "2".to_string());
        let (removed, go) = MultiForm::from_params(&removing);
        assert!(!go);
        let routes: Vec<(&str, &str)> = removed
            .legs
            .iter()
            .map(|l| (l.from.as_str(), l.to.as_str()))
            .collect();
        assert_eq!(routes, vec![("home", "LAX"), ("HNL", "home")]);
    }

    #[test]
    fn leg_count_stays_between_two_and_six() {
        let (empty, go) = MultiForm::from_params(&ParamsMap::new());
        assert_eq!(empty.legs.len(), 2);
        assert!(!go);
        let (many, _) = MultiForm::from_params(&params(&[("n", "9")]));
        assert_eq!(many.legs.len(), 6);
        let mut two = params(&[("n", "2"), ("remove", "1")]);
        two.insert("to1", "LAX".to_string());
        assert_eq!(MultiForm::from_params(&two).0.legs.len(), 2);
    }

    #[cfg(feature = "ssr")]
    #[test]
    fn form_becomes_a_validated_multi_city_query() {
        let mut soon = holiday();
        let day = chrono::Local::now().date_naive() + chrono::Days::new(60);
        soon.insert("date1", day.to_string());
        let (form, _) = MultiForm::from_params(&soon);
        let party = flinder_core::Passengers::adults(2);
        let query = multi_query(&form, party).unwrap();
        assert!(query.legs[0].from.is_empty());
        assert_eq!(query.legs[0].to, vec!["LAX"]);
        assert_eq!(query.legs[1].stay.unwrap().max_nights, 4);
        assert_eq!(query.passengers.adults, 2);
        let crowded = flinder_core::Passengers::adults(10);
        assert!(multi_query(&form, crowded).is_err());
        let mut undated = form.clone();
        undated.legs[1].stay = String::new();
        assert!(multi_query(&undated, party).is_err());
    }

    #[cfg(feature = "ssr")]
    #[test]
    fn leg_time_windows_travel_in_the_url_and_reach_the_query() {
        let mut soon = holiday();
        let day = chrono::Local::now().date_naive() + chrono::Days::new(60);
        soon.insert("date1", day.to_string());
        soon.insert("dep1", "07:00-12:00".to_string());
        soon.insert("arr2", "-22:00".to_string());
        let (form, _) = MultiForm::from_params(&soon);
        assert!(form.to_query().contains("dep1=07%3A00-12%3A00"));
        assert!(form.to_query().contains("arr2=-22%3A00"));
        let party = flinder_core::Passengers::adults(2);
        let query = multi_query(&form, party).unwrap();
        assert_eq!(query.legs[0].times.depart.text(), "07:00-12:00");
        assert!(query.legs[0].times.arrive.is_empty());
        assert_eq!(query.legs[1].times.arrive.text(), "-22:00");
        let mut overnight = form.clone();
        overnight.legs[0].depart_times = "22:00-06:00".into();
        let error = format!("{:#}", multi_query(&overnight, party).unwrap_err());
        assert!(error.contains("leg 1 departs"), "{error}");
    }

    #[cfg(feature = "ssr")]
    #[test]
    fn a_blank_from_after_the_first_leg_leaves_from_the_previous_stop() {
        let mut soon = holiday();
        let day = chrono::Local::now().date_naive() + chrono::Days::new(60);
        soon.insert("date1", day.to_string());
        soon.insert("from1", String::new());
        soon.insert("from2", String::new());
        let (form, _) = MultiForm::from_params(&soon);
        let query = multi_query(&form, flinder_core::Passengers::adults(2)).unwrap();
        assert!(query.legs[0].from.is_empty());
        assert_eq!(query.legs[1].from, vec!["LAX"]);
    }

    #[cfg(feature = "ssr")]
    #[test]
    fn enter_in_the_form_searches_instead_of_adding_or_removing_a_leg() {
        let (form, _) = MultiForm::from_params(&holiday());
        let html = Owner::new().with(|| view! { <MultiFields form defaults=(1, 0) /> }.to_html());
        let first_submit = html
            .split("<button")
            .nth(1)
            .and_then(|rest| rest.split('>').next())
            .unwrap_or_default()
            .to_string();
        assert!(first_submit.contains(r#"name="go""#), "{first_submit}");
        assert!(first_submit.contains(r#"value="1""#), "{first_submit}");
    }

    #[cfg(feature = "ssr")]
    #[test]
    fn view_links_one_airline_tickets_and_each_separate_leg() {
        use flinder_core::{Money, MultiCityOption, Preferences, rank_multi_city};
        use flinder_engine::testing::flight;
        use flinder_engine::{MultiCityOutcome, MultiCityPlan};

        let option = |numbers: [&str; 2]| {
            let mut legs = vec![
                flight(
                    "JFK",
                    "LAX",
                    numbers[0],
                    "2030-03-10 09:00",
                    "2030-03-10 12:00",
                    250,
                ),
                flight(
                    "LAX",
                    "HNL",
                    numbers[1],
                    "2030-03-13 09:00",
                    "2030-03-13 12:00",
                    150,
                ),
            ];
            for leg in &mut legs {
                leg.booking_url = Some(format!("https://book.test/{}", leg.flight_numbers_text()));
            }
            MultiCityOption {
                dates: legs.iter().map(|l| l.segments[0].depart.date()).collect(),
                legs,
                price: Money {
                    amount: 400,
                    currency: "USD".into(),
                },
                one_ticket_url: "https://book.test/one".into(),
                search_url: "https://google.test/multi".into(),
            }
        };
        let prefs = Preferences::default();
        let outcome = MultiCityOutcome {
            plan: MultiCityPlan {
                combos: vec![],
                combos_uncapped: 4,
                requests: 5,
                requests_uncapped: 9,
            },
            legs: vec![],
            itineraries: rank_multi_city(vec![option(["DL1", "HA2"])], &prefs),
            one_ticket: rank_multi_city(vec![option(["DL1", "DL2"])], &prefs),
            google_url: Some("https://google.test/multi".into()),
            requests_made: 5,
            warnings: vec!["Leg 1: No flights match your times; showing the closest".into()],
        };

        let view = multi_view(&outcome, &flinder_core::Passengers::adults(2));

        let one = &view.one_ticket[0];
        assert_eq!(one.one_ticket_url.as_deref(), Some("https://book.test/one"));
        assert_eq!(one.legs.len(), 2);
        let separate = &view.separate[0];
        assert_eq!(separate.one_ticket_url, None);
        assert_eq!(separate.search_url, "https://google.test/multi");
        assert_eq!(
            separate.leg_links,
            vec![
                Some("https://book.test/DL1".to_string()),
                Some("https://book.test/HA2".to_string())
            ]
        );
        assert_eq!(separate.price, 400);
        assert_eq!(separate.per_person, Some(200));
        assert_eq!(view.price_label, "total for 2 adults");
        assert_eq!((view.requests, view.requests_uncapped), (5, 9));
        assert!(view.capped);
        assert_eq!(
            view.errors,
            vec!["Leg 1: No flights match your times; showing the closest".to_string()]
        );
    }
}
