use leptos::ev::KeyboardEvent;
use leptos::prelude::*;

use crate::amounts::{nudge, tidy};

#[component]
pub fn MoneyInput(
    #[prop(into)] id: String,
    #[prop(into)] name: String,
    #[prop(into)] value: Signal<String>,
    #[prop(into)] set_value: Callback<String>,
    #[prop(into)] symbol: Signal<String>,
    #[prop(default = 5)] step: i64,
    #[prop(optional, into)] described_by: MaybeProp<String>,
    #[prop(optional, into)] invalid: Signal<bool>,
    #[prop(optional, into)] label: MaybeProp<String>,
) -> impl IntoView {
    let bump = move |delta: i64| set_value.run(nudge(&value.get_untracked(), delta));
    let on_keydown = move |ev: KeyboardEvent| {
        let size = if ev.shift_key() { step * 10 } else { step };
        match ev.key().as_str() {
            "ArrowUp" => {
                ev.prevent_default();
                bump(size);
            }
            "ArrowDown" => {
                ev.prevent_default();
                bump(-size);
            }
            _ => {}
        }
    };
    let less = move || format!("{} less", label.get().unwrap_or_default());
    let more = move || format!("{} more", label.get().unwrap_or_default());
    view! {
        <div class="money-input" class:invalid=move || invalid.get()>
            <span class="money-prefix" aria-hidden="true">{move || symbol.get()}</span>
            <input
                id=id
                name=name
                type="text"
                inputmode="numeric"
                autocomplete="off"
                aria-describedby=move || described_by.get()
                aria-invalid=move || invalid.get().then_some("true")
                value=move || value.get()
                prop:value=move || value.get()
                on:input=move |ev| set_value.run(event_target_value(&ev))
                on:blur=move |_| set_value.run(tidy(&value.get_untracked()))
                on:keydown=on_keydown
            />
            <button type="button" class="step-button" tabindex="-1" aria-label=less on:click=move |_| bump(-step)>
                <span aria-hidden="true">"−"</span>
            </button>
            <button type="button" class="step-button" tabindex="-1" aria-label=more on:click=move |_| bump(step)>
                <span aria-hidden="true">"+"</span>
            </button>
        </div>
    }
}

#[component]
pub fn FieldError(
    #[prop(into)] id: String,
    #[prop(into)] message: Signal<Option<String>>,
) -> impl IntoView {
    view! {
        <p class="field-error" id=id aria-live="polite">
            {move || message.get()}
        </p>
    }
}
