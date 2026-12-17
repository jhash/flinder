use flinder_core::places::{airline, search_airlines, search_airports, search_metros};
use flinder_core::{Alliance, Preferences};
use leptos::ev::MouseEvent;
use leptos::prelude::*;

use super::{ErrorNote, error_text};
use crate::amounts::{currency_symbol, money_in};
use crate::combobox::{Choice, Combobox, MultiSelect};
use crate::inputs::{FieldError, MoneyInput};
use crate::prefs_form::{AirportRow, CURRENCIES, Field, Issue, PrefsForm};
use crate::times_input::{TimeWindowsInput, WindowBinding};
use crate::weighting::{airline_edge, bedtime_example, stop_trade};

#[server]
pub async fn load_prefs() -> Result<PrefsForm, ServerFnError> {
    let engine = crate::server::engine()?;
    let prefs = engine
        .store
        .load_prefs()
        .await
        .map_err(crate::server::fail)?;
    Ok(PrefsForm::from_prefs(&prefs))
}

#[server]
pub async fn save_prefs(prefs: PrefsForm) -> Result<(), ServerFnError> {
    use flinder_engine::prefs_edit::validate;

    let engine = crate::server::engine()?;
    let current = engine
        .store
        .load_prefs()
        .await
        .map_err(crate::server::fail)?;
    let updated = prefs
        .apply(current)
        .map_err(|issues| ServerFnError::new(crate::prefs_form::issue_text(&issues)))?;
    let updated = validate(updated).map_err(crate::server::fail)?;
    engine
        .store
        .save_prefs(&updated)
        .await
        .map_err(crate::server::fail)
}

#[derive(Clone, Copy)]
struct Text {
    value: Signal<String>,
    set: Callback<String>,
}

fn text(
    form: RwSignal<PrefsForm>,
    get: fn(&PrefsForm) -> &String,
    set: fn(&mut PrefsForm) -> &mut String,
) -> Text {
    let value = Memo::new(move |_| form.with(|f| get(f).clone()));
    Text {
        value: value.into(),
        set: Callback::new(move |next| form.update(|f| *set(f) = next)),
    }
}

macro_rules! field {
    ($form:expr, $name:ident) => {
        text($form, |f| &f.$name, |f| &mut f.$name)
    };
}

fn row_text(
    form: RwSignal<PrefsForm>,
    index: usize,
    get: fn(&AirportRow) -> &String,
    set: fn(&mut AirportRow) -> &mut String,
) -> Text {
    let value = Memo::new(move |_| {
        form.with(|f| {
            f.airports
                .get(index)
                .map(|r| get(r).clone())
                .unwrap_or_default()
        })
    });
    Text {
        value: value.into(),
        set: Callback::new(move |next| {
            form.update(|f| {
                if let Some(row) = f.airports.get_mut(index) {
                    *set(row) = next;
                }
            })
        }),
    }
}

#[derive(Clone, Copy)]
struct Checks {
    issues: Memo<Vec<Issue>>,
}

impl Checks {
    fn message(self, field: Field) -> Signal<Option<String>> {
        Signal::derive(move || {
            self.issues.with(|all| {
                all.iter()
                    .find(|i| i.field == field)
                    .map(|i| i.message.clone())
            })
        })
    }

    fn invalid(self, field: Field) -> Signal<bool> {
        Signal::derive(move || self.issues.with(|all| all.iter().any(|i| i.field == field)))
    }
}

fn error_id(field: Field) -> String {
    format!("{}-error", field.id())
}

fn hint_id(field: Field) -> String {
    format!("{}-hint", field.id())
}

fn described(field: Field) -> String {
    format!("{} {}", hint_id(field), error_id(field))
}

fn airport_choices() -> Callback<String, Vec<Choice>> {
    Callback::new(|query: String| {
        search_airports(&query, 8)
            .into_iter()
            .map(|a| Choice {
                value: a.code.to_string(),
                label: a.label(),
                detail: a.place(),
            })
            .collect()
    })
}

fn airline_choices() -> Callback<String, Vec<Choice>> {
    Callback::new(|query: String| {
        search_airlines(&query, 8)
            .into_iter()
            .map(|a| Choice {
                value: a.code.to_string(),
                label: a.label(),
                detail: String::new(),
            })
            .collect()
    })
}

fn airline_label() -> Callback<String, String> {
    Callback::new(|code: String| airline(&code).map_or(code, |a| a.label()))
}

fn focus(id: &str) {
    use leptos::wasm_bindgen::JsCast;
    if let Some(element) = document()
        .get_element_by_id(id)
        .and_then(|e| e.dyn_into::<leptos::web_sys::HtmlElement>().ok())
    {
        _ = element.focus();
    }
}

#[component]
pub fn PrefsPage() -> impl IntoView {
    let save = ServerAction::<SavePrefs>::new();
    let prefs = Resource::new(move || save.version().get(), |_| load_prefs());
    view! {
        <header class="page-head">
            <h1>"Preferences"</h1>
            <p class="lead">"These decide how every search and alert is ranked. You always pay the ticket price; the rest only sets the order."</p>
        </header>
        <Transition fallback=|| view! { <p class="muted">"Loading preferences…"</p> }>
            {move || Suspend::new(async move {
                match prefs.await {
                    Ok(initial) => view! { <PrefsEditor save initial /> }.into_any(),
                    Err(e) => view! { <ErrorNote message=error_text(&e) /> }.into_any(),
                }
            })}
        </Transition>
    }
}

#[component]
fn PrefsEditor(save: ServerAction<SavePrefs>, initial: PrefsForm) -> impl IntoView {
    let form = RwSignal::new(initial);
    let checks = Checks {
        issues: Memo::new(move |_| form.with(PrefsForm::issues)),
    };
    let applied = Memo::new(move |_| form.with(|f| f.apply(Preferences::default()).ok()));
    let symbol = Signal::derive(move || form.with(|f| currency_symbol(&f.currency).to_string()));
    let notice = RwSignal::new(None::<&'static str>);
    let on_save = move |ev: MouseEvent| {
        if let Some(field) = checks
            .issues
            .with_untracked(|all| all.first().map(|i| i.field))
        {
            ev.prevent_default();
            notice.set(Some("Fix the highlighted fields, then save."));
            focus(&field.id());
        } else {
            notice.set(None);
        }
    };
    let reset = move |_| {
        form.set(PrefsForm::from_prefs(&Preferences::default()));
        notice.set(Some("Defaults filled in. Save to keep them."));
    };
    let status = move || {
        if let Some(text) = notice.get() {
            return Some(view! { <p class="notice-inline" role="status">{text}</p> }.into_any());
        }
        match save.value().get() {
            Some(Ok(())) => Some(
                view! { <p class="success" role="status">"Saved. New searches use these now."</p> }
                    .into_any(),
            ),
            Some(Err(e)) => Some(view! { <ErrorNote message=error_text(&e) /> }.into_any()),
            None => None,
        }
    };
    view! {
        <ActionForm action=save attr:class="prefs-form" attr:novalidate=true>
            <HomeSection form checks symbol />
            <AirlineSection form checks symbol />
            <FlightSection form checks symbol />
            <BedtimeSection form checks symbol applied />
            <TimesSection form checks symbol />
            <StrictSection form />
            <CostSection form checks symbol />
            <Weighting applied form />
            <div class="form-actions prefs-actions">
                <button type="submit" on:click=on_save disabled=move || save.pending().get()>"Save preferences"</button>
                <button type="button" class="button secondary" on:click=reset>"Reset to defaults"</button>
                {status}
            </div>
        </ActionForm>
    }
    .into_any()
}

#[component]
fn Hint(field: Field, children: Children) -> impl IntoView {
    view! { <span class="hint" id=hint_id(field)>{children()}</span> }
}

#[component]
fn HomeSection(form: RwSignal<PrefsForm>, checks: Checks, symbol: Signal<String>) -> impl IntoView {
    let name = field!(form, home_name);
    let city_code = field!(form, city_code);
    let metro_query = RwSignal::new(String::new());
    let metros = Callback::new(|query: String| {
        search_metros(&query, 8)
            .into_iter()
            .map(|m| Choice {
                value: m.name.to_string(),
                label: m.name.to_string(),
                detail: m.airports.join(" · "),
            })
            .collect()
    });
    let fill = Callback::new(move |choice: Choice| {
        if let Some(metro) = flinder_core::places::metros()
            .iter()
            .find(|m| m.name == choice.value)
        {
            form.update(|f| f.fill_from_metro(metro));
        }
        metro_query.set(String::new());
    });
    let add = move |_| {
        form.update(|f| {
            f.airports.push(AirportRow {
                tier: "preferred".into(),
                ..AirportRow::default()
            })
        });
        let last = form.with_untracked(|f| f.airports.len()) - 1;
        request_animation_frame(move || focus(&Field::Airport(last).id()));
    };
    let rows = move || 0..form.with(|f| f.airports.len());
    view! {
        <section class="card prefs-section" aria-labelledby="home-title">
            <h2 id="home-title">"Home"</h2>
            <div class="field-row">
                <div class="field">
                    <label for=Field::HomeName.id()>"Name"</label>
                    <input
                        id=Field::HomeName.id()
                        name="prefs[home_name]"
                        autocomplete="off"
                        aria-describedby=error_id(Field::HomeName)
                        aria-invalid=move || checks.invalid(Field::HomeName).get().then_some("true")
                        value=move || name.value.get()
                        prop:value=move || name.value.get()
                        on:input=move |ev| name.set.run(event_target_value(&ev))
                    />
                    <FieldError id=error_id(Field::HomeName) message=checks.message(Field::HomeName) />
                </div>
                <div class="field">
                    <label for="pref-metro">"Fill from a city"</label>
                    <Combobox
                        id="pref-metro"
                        text=metro_query
                        set_text=Callback::new(move |t| metro_query.set(t))
                        search=metros
                        on_pick=fill
                        placeholder="New York, London, Tokyo…"
                        described_by="pref-metro-hint"
                        empty_hint="Type a city"
                    />
                    <span class="hint" id="pref-metro-hint">"Adds every airport in that city. Adjust each one below."</span>
                </div>
            </div>
            <input type="hidden" name="prefs[city_code]" value=move || city_code.value.get() prop:value=move || city_code.value.get() />
            <div class="airport-rows" id=Field::Airports.id() tabindex="-1" role="list" aria-label="Home airports">
                <For each=rows key=|i| *i let:index>
                    <AirportLine form checks symbol index />
                </For>
            </div>
            <FieldError id=error_id(Field::Airports) message=checks.message(Field::Airports) />
            <button type="button" class="button secondary add-row" on:click=add>"+ Add airport"</button>
            <dl class="tier-legend">
                <dt>"Preferred"</dt><dd>"No extra cost."</dd>
                <dt>"OK with an extra cost"</dt><dd>"Ranked as if the ticket cost that much more."</dd>
                <dt>"Last resort"</dt><dd>"Used only when no Preferred or extra-cost airport has a usable flight."</dd>
                <dt>"Never"</dt><dd>"Flights from or to it are skipped."</dd>
            </dl>
        </section>
    }
    .into_any()
}

const TIERS: [(&str, &str); 4] = [
    ("preferred", "Preferred"),
    ("extra", "OK with an extra cost"),
    ("last_resort", "Last resort"),
    ("never", "Never"),
];

#[component]
fn AirportLine(
    form: RwSignal<PrefsForm>,
    checks: Checks,
    symbol: Signal<String>,
    index: usize,
) -> impl IntoView {
    let airport = row_text(form, index, |r| &r.airport, |r| &mut r.airport);
    let tier = row_text(form, index, |r| &r.tier, |r| &mut r.tier);
    let extra = row_text(form, index, |r| &r.extra, |r| &mut r.extra);
    let code_field = Field::Airport(index);
    let extra_field = Field::AirportExtra(index);
    let base = format!("prefs[airports][{index}]");
    let pick = Callback::new(move |choice: Choice| airport.set.run(choice.label));
    let remove = move |_| {
        form.update(|f| {
            if index < f.airports.len() {
                f.airports.remove(index);
            }
        })
    };
    let options = TIERS
        .iter()
        .map(|(value, label)| {
            view! { <option value=*value selected=move || tier.value.get() == *value>{*label}</option> }
        })
        .collect_view();
    let tier_id = format!("pref-tier-{index}");
    view! {
        <div class="airport-row" role="listitem" class:has-extra=move || tier.value.get() == "extra">
            <div class="field airport-pick">
                <label for=code_field.id()>{format!("Airport {}", index + 1)}</label>
                <Combobox
                    id=code_field.id()
                    name=format!("{base}[airport]")
                    text=airport.value
                    set_text=airport.set
                    search=airport_choices()
                    on_pick=pick
                    placeholder="Code, name or city"
                    described_by=error_id(code_field)
                    invalid=checks.invalid(code_field)
                    empty_hint="Type a code, name or city"
                />
                <FieldError id=error_id(code_field) message=checks.message(code_field) />
            </div>
            <div class="field">
                <label for=tier_id.clone()>"How you feel about it"</label>
                <select
                    id=tier_id
                    name=format!("{base}[tier]")
                    prop:value=move || tier.value.get()
                    on:change=move |ev| tier.set.run(event_target_value(&ev))
                >
                    {options}
                </select>
            </div>
            <div class="field extra-field">
                <label for=extra_field.id()>"Extra cost"</label>
                <MoneyInput
                    id=extra_field.id()
                    name=format!("{base}[extra]")
                    value=extra.value
                    set_value=extra.set
                    symbol
                    label="Extra cost"
                    described_by=error_id(extra_field)
                    invalid=checks.invalid(extra_field)
                />
                <FieldError id=error_id(extra_field) message=checks.message(extra_field) />
            </div>
            <button type="button" class="button ghost remove-row" aria-label=format!("Remove airport {}", index + 1) title="Remove" on:click=remove>
                <span aria-hidden="true">"✕"</span>
            </button>
        </div>
    }
    .into_any()
}

#[component]
fn AirlineSection(
    form: RwSignal<PrefsForm>,
    checks: Checks,
    symbol: Signal<String>,
) -> impl IntoView {
    let preferred = Memo::new(move |_| form.with(|f| f.preferred_airlines.clone()));
    let avoided = Memo::new(move |_| form.with(|f| f.avoided_airlines.clone()));
    let bonus = field!(form, airline_bonus);
    let alliances = Alliance::ALL
        .iter()
        .enumerate()
        .map(|(i, alliance)| {
            let key = alliance.key();
            let checked = move || form.with(|f| f.alliances.iter().any(|a| a == key));
            let toggle = move |ev| {
                let on = event_target_checked(&ev);
                form.update(|f| {
                    f.alliances.retain(|a| a != key);
                    if on {
                        f.alliances.push(key.to_string());
                    }
                })
            };
            let members: Vec<String> = alliance
                .members()
                .iter()
                .map(|code| airline(code).map_or_else(|| code.to_string(), |a| a.name.to_string()))
                .collect();
            let count = format!("{} airlines", members.len());
            view! {
                <li class="alliance">
                    <label class="check">
                        <input
                            type="checkbox"
                            name=format!("prefs[alliances][{i}]")
                            value=key
                            checked=checked
                            prop:checked=checked
                            on:change=toggle
                        />
                        <span>{alliance.name()}</span>
                    </label>
                    <details class="members">
                        <summary>{count}</summary>
                        <p>{members.join(", ")}</p>
                    </details>
                </li>
            }
        })
        .collect_view();
    view! {
        <section class="card prefs-section" aria-labelledby="airlines-title">
            <h2 id="airlines-title">"Airlines"</h2>
            <div class="field">
                <label for=Field::PreferredAirlines.id()>"Preferred airlines"</label>
                <MultiSelect
                    id=Field::PreferredAirlines.id()
                    name="prefs[preferred_airlines]"
                    values=preferred
                    set_values=Callback::new(move |v| form.update(|f| f.preferred_airlines = v))
                    search=airline_choices()
                    label_of=airline_label()
                    placeholder="Add an airline"
                    described_by=described(Field::PreferredAirlines)
                    invalid=checks.invalid(Field::PreferredAirlines)
                />
                <Hint field=Field::PreferredAirlines>"They earn the airline bonus below when every flight on a trip is theirs."</Hint>
                <FieldError id=error_id(Field::PreferredAirlines) message=checks.message(Field::PreferredAirlines) />
            </div>
            <fieldset class="field">
                <legend>"Preferred alliances"</legend>
                <ul class="alliances">{alliances}</ul>
                <span class="hint">"Every member airline counts as preferred."</span>
            </fieldset>
            <div class="field narrow">
                <label for=Field::AirlineBonus.id()>"Preferred airline bonus"</label>
                <MoneyInput
                    id=Field::AirlineBonus.id()
                    name="prefs[airline_bonus]"
                    value=bonus.value
                    set_value=bonus.set
                    symbol
                    label="Bonus"
                    described_by=described(Field::AirlineBonus)
                    invalid=checks.invalid(Field::AirlineBonus)
                />
                <Hint field=Field::AirlineBonus>"Taken off the effective price of an all-preferred trip."</Hint>
                <FieldError id=error_id(Field::AirlineBonus) message=checks.message(Field::AirlineBonus) />
            </div>
            <div class="field">
                <label for=Field::AvoidedAirlines.id()>"Avoided airlines"</label>
                <MultiSelect
                    id=Field::AvoidedAirlines.id()
                    name="prefs[avoided_airlines]"
                    values=avoided
                    set_values=Callback::new(move |v| form.update(|f| f.avoided_airlines = v))
                    search=airline_choices()
                    label_of=airline_label()
                    placeholder="Add an airline"
                    described_by=described(Field::AvoidedAirlines)
                    invalid=checks.invalid(Field::AvoidedAirlines)
                />
                <Hint field=Field::AvoidedAirlines>"Trips with any flight on these airlines are skipped."</Hint>
                <FieldError id=error_id(Field::AvoidedAirlines) message=checks.message(Field::AvoidedAirlines) />
            </div>
        </section>
    }
    .into_any()
}

#[component]
fn CountField(
    form_field: Field,
    name: &'static str,
    label: &'static str,
    range: std::ops::RangeInclusive<u8>,
    text: Text,
    checks: Checks,
) -> impl IntoView {
    let options = move || {
        let current = text.value.get();
        range
            .clone()
            .map(|n| {
                let value = n.to_string();
                let selected = value == current;
                view! { <option value=value.clone() selected=selected>{value.clone()}</option> }
            })
            .collect_view()
    };
    view! {
        <div class="field">
            <label for=form_field.id()>{label}</label>
            <select
                id=form_field.id()
                name=name
                aria-describedby=error_id(form_field)
                aria-invalid=move || checks.invalid(form_field).get().then_some("true")
                prop:value=move || text.value.get()
                on:change=move |ev| text.set.run(event_target_value(&ev))
            >
                {options}
            </select>
            <FieldError id=error_id(form_field) message=checks.message(form_field) />
        </div>
    }
}

const RED_EYES: [(&str, &str); 3] = [
    ("allow", "Allow"),
    ("never", "Never"),
    ("long", "Only on long flights"),
];

const STOPS: [(&str, &str); 4] = [
    ("0", "Nonstop only"),
    ("1", "Up to 1 stop"),
    ("2", "Up to 2 stops"),
    ("any", "Any number"),
];

#[component]
fn FlightSection(
    form: RwSignal<PrefsForm>,
    checks: Checks,
    symbol: Signal<String>,
) -> impl IntoView {
    let adults = field!(form, adults);
    let children = field!(form, children);
    let gap = field!(form, separate_ticket_buffer);
    let red_eye = field!(form, red_eye);
    let hours = field!(form, red_eye_hours);
    let penalty = field!(form, red_eye_penalty);
    let stops = field!(form, max_stops);
    let radios = RED_EYES
        .iter()
        .enumerate()
        .map(|(i, (value, label))| {
            let checked = move || red_eye.value.get() == *value;
            let id = if i == 0 {
                Field::RedEye.id()
            } else {
                format!("pref-red-eye-{value}")
            };
            view! {
                <label class="segment">
                    <input
                        type="radio"
                        id=id
                        name="prefs[red_eye]"
                        value=*value
                        checked=checked
                        prop:checked=checked
                        on:change=move |_| red_eye.set.run(value.to_string())
                    />
                    <span>{*label}</span>
                </label>
            }
        })
        .collect_view();
    let stop_options = move || {
        let current = stops.value.get();
        let mut choices: Vec<(String, String)> = STOPS
            .iter()
            .map(|(v, l)| (v.to_string(), l.to_string()))
            .collect();
        if !choices.iter().any(|(v, _)| *v == current) {
            choices.insert(3, (current.clone(), format!("Up to {current} stops")));
        }
        choices
            .into_iter()
            .map(|(value, label)| {
                let selected = value == current;
                view! { <option value=value selected=selected>{label}</option> }
            })
            .collect_view()
    };
    view! {
        <section class="card prefs-section" aria-labelledby="flights-title">
            <h2 id="flights-title">"Flights"</h2>
            <div class="field-row">
                <CountField form_field=Field::Adults name="prefs[adults]" label="Adults" range=1..=9 text=adults checks />
                <CountField form_field=Field::Children name="prefs[children]" label="Children" range=0..=8 text=children checks />
            </div>
            <p class="hint">"Used when a search or tracked trip doesn't pick travellers. Every amount on this page is per traveller; a party of two counts each one twice, like the fare."</p>
            <fieldset class="field red-eye" aria-describedby=described(Field::RedEye)>
                <legend>"Red-eyes"</legend>
                <div class="segmented">{radios}</div>
                <Hint field=Field::RedEye>"A red-eye leaves 21:00–03:59 and lands the next day or before 08:00, local times."</Hint>
                <FieldError id=error_id(Field::RedEye) message=checks.message(Field::RedEye) />
                <div class="field-row long-only">
                    <div class="field">
                        <label for=Field::RedEyeHours.id()>"Only when the flight is at least"</label>
                        <div class="unit-input">
                            <input
                                id=Field::RedEyeHours.id()
                                name="prefs[red_eye_hours]"
                                type="number"
                                inputmode="numeric"
                                min="1"
                                max="24"
                                aria-describedby=error_id(Field::RedEyeHours)
                                aria-invalid=move || checks.invalid(Field::RedEyeHours).get().then_some("true")
                                value=move || hours.value.get()
                                prop:value=move || hours.value.get()
                                on:input=move |ev| hours.set.run(event_target_value(&ev))
                            />
                            <span class="unit">"hours"</span>
                        </div>
                        <FieldError id=error_id(Field::RedEyeHours) message=checks.message(Field::RedEyeHours) />
                    </div>
                    <div class="field">
                        <label for=Field::RedEyePenalty.id()>"Extra cost"</label>
                        <MoneyInput
                            id=Field::RedEyePenalty.id()
                            name="prefs[red_eye_penalty]"
                            value=penalty.value
                            set_value=penalty.set
                            symbol
                            step=25
                            label="Red-eye cost"
                            described_by=error_id(Field::RedEyePenalty)
                            invalid=checks.invalid(Field::RedEyePenalty)
                        />
                        <FieldError id=error_id(Field::RedEyePenalty) message=checks.message(Field::RedEyePenalty) />
                    </div>
                </div>
            </fieldset>
            <div class="field narrow">
                <label for=Field::SeparateTicketBuffer.id()>"Gap between separate tickets"</label>
                <div class="unit-input">
                    <input
                        id=Field::SeparateTicketBuffer.id()
                        name="prefs[separate_ticket_buffer]"
                        type="number"
                        inputmode="numeric"
                        min="0"
                        max="48"
                        aria-describedby=described(Field::SeparateTicketBuffer)
                        aria-invalid=move || checks.invalid(Field::SeparateTicketBuffer).get().then_some("true")
                        value=move || gap.value.get()
                        prop:value=move || gap.value.get()
                        on:input=move |ev| gap.set.run(event_target_value(&ev))
                    />
                    <span class="unit">"hours"</span>
                </div>
                <Hint field=Field::SeparateTicketBuffer>"Separate tickets on a multi-city trip need at least this gap, and never the same day."</Hint>
                <FieldError id=error_id(Field::SeparateTicketBuffer) message=checks.message(Field::SeparateTicketBuffer) />
            </div>
            <div class="field narrow">
                <label for=Field::MaxStops.id()>"Max stops"</label>
                <select
                    id=Field::MaxStops.id()
                    name="prefs[max_stops]"
                    prop:value=move || stops.value.get()
                    on:change=move |ev| stops.set.run(event_target_value(&ev))
                >
                    {stop_options}
                </select>
                <FieldError id=error_id(Field::MaxStops) message=checks.message(Field::MaxStops) />
            </div>
        </section>
    }
    .into_any()
}

#[component]
fn BedtimeSection(
    form: RwSignal<PrefsForm>,
    checks: Checks,
    symbol: Signal<String>,
    applied: Memo<Option<Preferences>>,
) -> impl IntoView {
    let bedtime = field!(form, bedtime);
    let hours = field!(form, buffer_hours);
    let minutes = field!(form, buffer_minutes);
    let late = field!(form, late_arrival);
    let summary = move || {
        let prefs = applied.get()?;
        let example = bedtime_example(&prefs);
        let elsewhere = example.elsewhere.map(|(zone, clock)| {
            let place = if zone == "Pacific" {
                "California"
            } else {
                "New York"
            };
            format!(" Flying to {place}, that's {clock} {zone} time when you land.")
        });
        Some(view! {
            <p class="derived" aria-live="polite">
                "Aim to land by "<strong class="num">{example.deadline}</strong>" home time."
                {elsewhere}
            </p>
        })
    };
    view! {
        <section class="card prefs-section" aria-labelledby="bedtime-title">
            <h2 id="bedtime-title">"Bedtime"</h2>
            <div class="field-row">
                <div class="field">
                    <label for=Field::Bedtime.id()>"Bedtime"</label>
                    <input
                        id=Field::Bedtime.id()
                        name="prefs[bedtime]"
                        type="time"
                        step="60"
                        aria-describedby=described(Field::Bedtime)
                        aria-invalid=move || checks.invalid(Field::Bedtime).get().then_some("true")
                        value=move || bedtime.value.get()
                        prop:value=move || bedtime.value.get()
                        on:input=move |ev| bedtime.set.run(event_target_value(&ev))
                    />
                    <Hint field=Field::Bedtime>"In home time."</Hint>
                    <FieldError id=error_id(Field::Bedtime) message=checks.message(Field::Bedtime) />
                </div>
                <fieldset class="field" aria-describedby=described(Field::Buffer)>
                    <legend>"Be home this long before"</legend>
                    <div class="pair">
                        <div class="unit-input">
                            <input
                                id=Field::Buffer.id()
                                name="prefs[buffer_hours]"
                                type="number"
                                inputmode="numeric"
                                min="0"
                                max="12"
                                aria-label="Hours"
                                aria-invalid=move || checks.invalid(Field::Buffer).get().then_some("true")
                                value=move || hours.value.get()
                                prop:value=move || hours.value.get()
                                on:input=move |ev| hours.set.run(event_target_value(&ev))
                            />
                            <span class="unit">"h"</span>
                        </div>
                        <div class="unit-input">
                            <input
                                id="pref-buffer-minutes"
                                name="prefs[buffer_minutes]"
                                type="number"
                                inputmode="numeric"
                                min="0"
                                max="59"
                                step="5"
                                aria-label="Minutes"
                                aria-invalid=move || checks.invalid(Field::Buffer).get().then_some("true")
                                value=move || minutes.value.get()
                                prop:value=move || minutes.value.get()
                                on:input=move |ev| minutes.set.run(event_target_value(&ev))
                            />
                            <span class="unit">"min"</span>
                        </div>
                    </div>
                    <Hint field=Field::Buffer>"Up to 12 hours."</Hint>
                    <FieldError id=error_id(Field::Buffer) message=checks.message(Field::Buffer) />
                </fieldset>
                <div class="field">
                    <label for=Field::LateArrival.id()>"Cost of each late hour"</label>
                    <MoneyInput
                        id=Field::LateArrival.id()
                        name="prefs[late_arrival]"
                        value=late.value
                        set_value=late.set
                        symbol
                        label="Late hour cost"
                        described_by=described(Field::LateArrival)
                        invalid=checks.invalid(Field::LateArrival)
                    />
                    <Hint field=Field::LateArrival>"Charged by the minute; 0 turns it off."</Hint>
                    <FieldError id=error_id(Field::LateArrival) message=checks.message(Field::LateArrival) />
                </div>
            </div>
            {summary}
            <p class="hint">"Home time is the clock at your home airport. Without a time zone database, flinder adds the flight time to the departure clock, so a 17:00 flight of 5h lands at 22:00 home time wherever it goes."</p>
        </section>
    }
    .into_any()
}

#[component]
fn TimesSection(
    form: RwSignal<PrefsForm>,
    checks: Checks,
    symbol: Signal<String>,
) -> impl IntoView {
    let binding = |text: Text| WindowBinding {
        value: text.value,
        set: text.set,
    };
    let rows = [
        binding(field!(form, out_depart)),
        binding(field!(form, out_arrive)),
        binding(field!(form, ret_depart)),
        binding(field!(form, ret_arrive)),
    ];
    let messages = Callback::new(move |i: usize| checks.message(Field::Window(i)).get());
    let early_late = field!(form, early_late);
    view! {
        <section class="card prefs-section" aria-labelledby="times-title">
            <h2 id="times-title">"Times"</h2>
            <p class="hint">"Flights outside these home-time windows still show, they just cost more. Leave a box empty for no limit."</p>
            <TimeWindowsInput rows name_prefix="prefs" id_prefix="pref-window" messages />
            <div class="field narrow">
                <label for=Field::EarlyLate.id()>"Cost outside your times"</label>
                <MoneyInput
                    id=Field::EarlyLate.id()
                    name="prefs[early_late]"
                    value=early_late.value
                    set_value=early_late.set
                    symbol
                    label="Cost outside your times"
                    described_by=described(Field::EarlyLate)
                    invalid=checks.invalid(Field::EarlyLate)
                />
                <Hint field=Field::EarlyLate>"Per hour outside a window, charged by the minute; 0 turns it off."</Hint>
                <FieldError id=error_id(Field::EarlyLate) message=checks.message(Field::EarlyLate) />
            </div>
        </section>
    }
    .into_any()
}

#[component]
fn StrictSection(form: RwSignal<PrefsForm>) -> impl IntoView {
    let checked = Memo::new(move |_| form.with(|f| f.strict));
    view! {
        <section class="card prefs-section" aria-labelledby="strict-title">
            <h2 id="strict-title">"Hard limits"</h2>
            <div class="field">
                <label class="check">
                    <input
                        type="checkbox"
                        id=Field::Strict.id()
                        name="prefs[strict]"
                        value="true"
                        aria-describedby=hint_id(Field::Strict)
                        checked=move || checked.get()
                        prop:checked=move || checked.get()
                        on:change=move |ev| form.update(|f| f.strict = event_target_checked(&ev))
                    />
                    <span>{Field::Strict.label()}</span>
                </label>
                <Hint field=Field::Strict>"Drops every flight that lands past your bedtime cutoff, misses one of your times, or has more stops than your max, and never falls back to flights with more stops. A rule whose cost is 0 stays off. Without this, those flights still show and just cost more."</Hint>
            </div>
        </section>
    }
    .into_any()
}

#[component]
fn CostSection(form: RwSignal<PrefsForm>, checks: Checks, symbol: Signal<String>) -> impl IntoView {
    let time_value = field!(form, time_value);
    let stop_penalty = field!(form, stop_penalty);
    let currency = field!(form, currency);
    let currency_options = move || {
        let current = currency.value.get();
        let mut codes: Vec<String> = CURRENCIES.iter().map(|c| c.to_string()).collect();
        if !current.is_empty() && !codes.contains(&current) {
            codes.push(current.clone());
        }
        codes
            .into_iter()
            .map(|code| {
                let selected = code == current;
                view! { <option value=code.clone() selected=selected>{code.clone()}</option> }
            })
            .collect_view()
    };
    view! {
        <section class="card prefs-section" aria-labelledby="costs-title">
            <h2 id="costs-title">"What time and stops cost you"</h2>
            <div class="field-row">
                <div class="field">
                    <label for=Field::TimeValue.id()>"Value of an hour"</label>
                    <MoneyInput
                        id=Field::TimeValue.id()
                        name="prefs[time_value]"
                        value=time_value.value
                        set_value=time_value.set
                        symbol
                        label="Hourly value"
                        described_by=described(Field::TimeValue)
                        invalid=checks.invalid(Field::TimeValue)
                    />
                    <Hint field=Field::TimeValue>"Added for every hour from takeoff to landing, layovers included."</Hint>
                    <FieldError id=error_id(Field::TimeValue) message=checks.message(Field::TimeValue) />
                </div>
                <div class="field">
                    <label for=Field::StopPenalty.id()>"Cost of a stop"</label>
                    <MoneyInput
                        id=Field::StopPenalty.id()
                        name="prefs[stop_penalty]"
                        value=stop_penalty.value
                        set_value=stop_penalty.set
                        symbol
                        step=25
                        label="Stop cost"
                        described_by=described(Field::StopPenalty)
                        invalid=checks.invalid(Field::StopPenalty)
                    />
                    <Hint field=Field::StopPenalty>"Added for each connection, on top of the extra time."</Hint>
                    <FieldError id=error_id(Field::StopPenalty) message=checks.message(Field::StopPenalty) />
                </div>
                <div class="field">
                    <label for=Field::Currency.id()>"Currency"</label>
                    <select
                        id=Field::Currency.id()
                        name="prefs[currency]"
                        prop:value=move || currency.value.get()
                        on:change=move |ev| currency.set.run(event_target_value(&ev))
                    >
                        {currency_options}
                    </select>
                    <FieldError id=error_id(Field::Currency) message=checks.message(Field::Currency) />
                </div>
            </div>
        </section>
    }
    .into_any()
}

#[component]
fn Weighting(applied: Memo<Option<Preferences>>, form: RwSignal<PrefsForm>) -> impl IntoView {
    let body = move || {
        let Some(prefs) = applied.get() else {
            return view! { <p class="muted">"Fix the highlighted fields to see the example again."</p> }.into_any();
        };
        let currency = form.with(|f| f.currency.clone());
        let cash = move |amount: i64| money_in(amount, &currency);
        let trade = stop_trade(&prefs);
        let edge = airline_edge(&prefs);
        let bedtime = bedtime_example(&prefs);
        let formula = format!(
            "ticket + hours × {} + stops × {} + airport extra + red-eye extra + late arrival − airline bonus",
            cash(prefs.time_value_per_hour),
            cash(prefs.stop_penalty)
        );
        let nonstop = trade.nonstop.clone();
        let example_table = match trade.one_stop.clone() {
            Some(one_stop) => view! {
                <table class="worked">
                    <thead>
                        <tr>
                            <th scope="col"><span class="sr-only">"Line"</span></th>
                            <th scope="col" class="num">{format!("Nonstop, {}h", nonstop.hours)}</th>
                            <th scope="col" class="num">{format!("1 stop, {}h", one_stop.hours)}</th>
                        </tr>
                    </thead>
                    <tbody>
                        <tr><th scope="row">"Ticket"</th><td class="num">{cash(nonstop.price)}</td><td class="num">{cash(one_stop.price)}</td></tr>
                        <tr><th scope="row">"Time"</th><td class="num">{format!("+{}", cash(nonstop.time_cost))}</td><td class="num">{format!("+{}", cash(one_stop.time_cost))}</td></tr>
                        <tr><th scope="row">"Stops"</th><td class="num">"—"</td><td class="num">{format!("+{}", cash(one_stop.stop_cost))}</td></tr>
                        <tr class="total"><th scope="row">"Effective"</th><td class="num win">{cash(nonstop.effective)}</td><td class="num">{cash(one_stop.effective)}</td></tr>
                    </tbody>
                </table>
            }
            .into_any(),
            None => view! { <p>"1-stop flights are hidden because Max stops is Nonstop only."</p> }.into_any(),
        };
        let verdict = if trade.one_stop.is_none() {
            None
        } else if trade.max_discount == 0 {
            Some("With time and stops free, the cheaper ticket always wins.".to_string())
        } else {
            Some(format!(
                "So a nonstop that's {}h shorter beats a 1-stop that's up to {} cheaper.",
                trade.hours_saved,
                cash(trade.max_discount)
            ))
        };
        let airline_line = edge.map(|edge| {
            format!(
                "{} can cost up to {} more than the same flight on another airline and still rank first.",
                edge.names,
                cash(edge.max_extra)
            )
        });
        let airport_lines: Vec<String> = prefs
            .home
            .airports
            .iter()
            .filter_map(|a| match &a.tier {
                flinder_core::AirportTier::Acceptable { penalty } => Some(format!(
                    "Using {} counts as {} extra.",
                    a.code,
                    cash(*penalty)
                )),
                flinder_core::AirportTier::LastResort => Some(format!(
                    "{} is used only when no better home airport has a flight.",
                    a.code
                )),
                _ => None,
            })
            .collect();
        let red_eye_line = match &prefs.red_eye {
            flinder_core::RedEyePolicy::Allow => "Red-eyes rank like any other flight.".to_string(),
            flinder_core::RedEyePolicy::Exclude => "Red-eyes are skipped.".to_string(),
            flinder_core::RedEyePolicy::ExcludeUnlessLong { min_hours, penalty } => format!(
                "Red-eyes under {min_hours}h are skipped; longer ones count {} extra.",
                cash(*penalty)
            ),
        };
        let late_line = format!(
            "Landing {} min after {} home time adds {}.",
            bedtime.late_minutes,
            bedtime.deadline,
            cash(bedtime.late_cost)
        );
        let lines = airline_line
            .into_iter()
            .chain(airport_lines)
            .chain([red_eye_line, late_line])
            .map(|line| view! { <li>{line}</li> })
            .collect_view();
        view! {
            <p class="formula"><span class="formula-label">"effective ="</span>" "{formula}</p>
            {example_table}
            {verdict.map(|v| view! { <p class="verdict">{v}</p> })}
            <ul class="rules">{lines}</ul>
        }
        .into_any()
    };
    view! {
        <aside class="card weighting" aria-labelledby="weighting-title">
            <h2 id="weighting-title">"Why paying more can rank first"</h2>
            <p>"Every option gets an "<strong>"effective price"</strong>": the ticket plus what its downsides cost you, minus a bonus for airlines you like. Lowest effective price ranks first; on a tie the cheaper ticket wins. The amounts below are for one traveller."</p>
            {body}
        </aside>
    }
    .into_any()
}
