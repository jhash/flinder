use leptos::ev::{FocusEvent, KeyboardEvent};
use leptos::prelude::*;

#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub value: String,
    pub label: String,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Move {
    Next,
    Previous,
}

fn step(active: Option<usize>, len: usize, direction: Move) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match (active, direction) {
        (None, Move::Next) => 0,
        (None, Move::Previous) => len - 1,
        (Some(i), Move::Next) => (i + 1) % len,
        (Some(i), Move::Previous) => (i + len - 1) % len,
    })
}

fn select_all(ev: &FocusEvent) {
    use leptos::wasm_bindgen::JsCast;
    if let Some(input) = ev
        .target()
        .and_then(|t| t.dyn_into::<leptos::web_sys::HtmlInputElement>().ok())
    {
        input.select();
    }
}

#[component]
pub fn Combobox(
    #[prop(into)] id: String,
    #[prop(into)] text: Signal<String>,
    #[prop(into)] set_text: Callback<String>,
    #[prop(into)] search: Callback<String, Vec<Choice>>,
    #[prop(into)] on_pick: Callback<Choice>,
    #[prop(optional, into)] name: MaybeProp<String>,
    #[prop(optional, into)] placeholder: MaybeProp<String>,
    #[prop(optional, into)] described_by: MaybeProp<String>,
    #[prop(optional, into)] invalid: Signal<bool>,
    #[prop(optional, into)] on_empty_backspace: Option<Callback<()>>,
    #[prop(optional, into)] empty_hint: MaybeProp<String>,
) -> impl IntoView {
    let open = RwSignal::new(false);
    let active = RwSignal::new(None::<usize>);
    let list_id = format!("{id}-list");
    let option_id = {
        let id = id.clone();
        move |i: usize| format!("{id}-opt-{i}")
    };
    let results = Memo::new(move |_| {
        if open.get() {
            search.run(text.get())
        } else {
            Vec::new()
        }
    });
    let pick = move |choice: Choice| {
        open.set(false);
        active.set(None);
        on_pick.run(choice);
    };
    let on_keydown = move |ev: KeyboardEvent| {
        let len = results.with(Vec::len);
        match ev.key().as_str() {
            "ArrowDown" | "ArrowUp" => {
                ev.prevent_default();
                let direction = if ev.key() == "ArrowDown" {
                    Move::Next
                } else {
                    Move::Previous
                };
                if !open.get_untracked() {
                    open.set(true);
                    active.set(Some(0));
                    return;
                }
                active.update(|a| *a = step(*a, len, direction));
            }
            "Enter" => {
                if !open.get_untracked() {
                    return;
                }
                let chosen = active
                    .get_untracked()
                    .and_then(|i| results.with_untracked(|r| r.get(i).cloned()));
                if let Some(choice) = chosen {
                    ev.prevent_default();
                    pick(choice);
                }
            }
            "Escape" if open.get_untracked() => {
                ev.prevent_default();
                open.set(false);
            }
            "Tab" => open.set(false),
            "Backspace" if text.with_untracked(String::is_empty) => {
                if let Some(callback) = on_empty_backspace {
                    callback.run(());
                }
            }
            _ => {}
        }
    };
    let options = {
        let option_id = option_id.clone();
        move || {
            let found = results.get();
            if found.is_empty() {
                let hint = if text.with(String::is_empty) {
                    empty_hint.get().unwrap_or_else(|| "Type to search".into())
                } else {
                    "No matches".to_string()
                };
                return view! { <li class="combo-empty" role="presentation">{hint}</li> }
                    .into_any();
            }
            found
                .into_iter()
                .enumerate()
                .map(|(i, choice)| {
                    let is_active = move || active.get() == Some(i);
                    let picked = choice.clone();
                    view! {
                        <li
                            id=option_id(i)
                            role="option"
                            class="combo-option"
                            class:active=is_active
                            aria-selected=move || is_active().to_string()
                            on:mousedown=|ev| ev.prevent_default()
                            on:click=move |_| pick(picked.clone())
                        >
                            <span class="combo-label">{choice.label}</span>
                            <span class="combo-detail">{choice.detail}</span>
                        </li>
                    }
                })
                .collect_view()
                .into_any()
        }
    };
    let active_id = move || active.get().map(&option_id);
    view! {
        <div class="combo" class:open=move || open.get()>
            <input
                id=id.clone()
                type="text"
                role="combobox"
                autocomplete="off"
                autocapitalize="off"
                spellcheck="false"
                aria-autocomplete="list"
                aria-controls=list_id.clone()
                aria-expanded=move || open.get().to_string()
                aria-activedescendant=active_id
                aria-describedby=move || described_by.get()
                aria-invalid=move || invalid.get().then_some("true")
                name=move || name.get()
                placeholder=move || placeholder.get()
                value=move || text.get()
                prop:value=move || text.get()
                on:input=move |ev| {
                    set_text.run(event_target_value(&ev));
                    open.set(true);
                    active.set(Some(0));
                }
                on:focus=move |ev| {
                    select_all(&ev);
                    open.set(true);
                    active.set(None);
                }
                on:click=move |_| open.set(true)
                on:blur=move |_| open.set(false)
                on:keydown=on_keydown
            />
            <ul id=list_id class="combo-list" role="listbox" hidden=move || !open.get()>
                {options}
            </ul>
        </div>
    }
}

#[component]
pub fn MultiSelect(
    #[prop(into)] id: String,
    #[prop(into)] name: String,
    #[prop(into)] values: Signal<Vec<String>>,
    #[prop(into)] set_values: Callback<Vec<String>>,
    #[prop(into)] search: Callback<String, Vec<Choice>>,
    #[prop(into)] label_of: Callback<String, String>,
    #[prop(optional, into)] placeholder: MaybeProp<String>,
    #[prop(optional, into)] described_by: MaybeProp<String>,
    #[prop(optional, into)] invalid: Signal<bool>,
) -> impl IntoView {
    let query = RwSignal::new(String::new());
    let remove = move |index: usize| {
        let mut next = values.get_untracked();
        if index < next.len() {
            next.remove(index);
            set_values.run(next);
        }
    };
    let filtered = Callback::new(move |q: String| {
        let chosen = values.get_untracked();
        search
            .run(q)
            .into_iter()
            .filter(|c| !chosen.contains(&c.value))
            .collect()
    });
    let add = Callback::new(move |choice: Choice| {
        let mut next = values.get_untracked();
        if !next.contains(&choice.value) {
            next.push(choice.value);
            set_values.run(next);
        }
        query.set(String::new());
    });
    let drop_last = Callback::new(move |()| {
        let len = values.with_untracked(Vec::len);
        if len > 0 {
            remove(len - 1);
        }
    });
    let chips = {
        let name = name.clone();
        move || {
            values
                .get()
                .into_iter()
                .enumerate()
                .map(|(i, value)| {
                    let label = label_of.run(value.clone());
                    let remove_label = format!("Remove {label}");
                    view! {
                        <li class="chip">
                            <span>{label}</span>
                            <button type="button" class="chip-remove" aria-label=remove_label on:click=move |_| remove(i)>
                                <span aria-hidden="true">"×"</span>
                            </button>
                            <input type="hidden" name=format!("{name}[{i}]") value=value />
                        </li>
                    }
                })
                .collect_view()
        }
    };
    let next_name = Signal::derive(move || format!("{name}[{}]", values.with(Vec::len)));
    view! {
        <div class="multi" class:invalid=move || invalid.get()>
            <ul class="chips">{chips}</ul>
            <Combobox
                id=id
                text=query
                set_text=Callback::new(move |t| query.set(t))
                search=filtered
                on_pick=add
                name=next_name
                placeholder=placeholder
                described_by=described_by
                invalid=invalid
                on_empty_backspace=drop_last
                empty_hint="Type a name or code"
            />
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_wrap_around_the_list() {
        assert_eq!(step(None, 3, Move::Next), Some(0));
        assert_eq!(step(None, 3, Move::Previous), Some(2));
        assert_eq!(step(Some(2), 3, Move::Next), Some(0));
        assert_eq!(step(Some(0), 3, Move::Previous), Some(2));
        assert_eq!(step(Some(1), 0, Move::Next), None);
    }
}
