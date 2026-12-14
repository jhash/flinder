use leptos::prelude::*;
use serde::{Deserialize, Deserializer};

pub const WINDOW_LABELS: [&str; 4] = [
    "Out departs",
    "Out arrives",
    "Return departs",
    "Return arrives",
];

pub const WINDOW_KEYS: [&str; 4] = ["out_depart", "out_arrive", "ret_depart", "ret_arrive"];

pub fn split_window(text: &str) -> (String, String) {
    let (after, before) = text.split_once('-').unwrap_or((text, ""));
    (after.trim().to_string(), before.trim().to_string())
}

pub fn join_window(after: &str, before: &str) -> String {
    let (after, before) = (after.trim(), before.trim());
    if after.is_empty() && before.is_empty() {
        return String::new();
    }
    format!("{after}-{before}")
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Posted {
    Text(String),
    Bounds {
        #[serde(default)]
        after: String,
        #[serde(default)]
        before: String,
    },
}

pub fn window_text<'de, D: Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    Ok(match Posted::deserialize(input)? {
        Posted::Text(text) => text,
        Posted::Bounds { after, before } => join_window(&after, &before),
    })
}

#[derive(Clone, Copy)]
pub struct WindowBinding {
    pub value: Signal<String>,
    pub set: Callback<String>,
}

impl From<RwSignal<String>> for WindowBinding {
    fn from(signal: RwSignal<String>) -> Self {
        Self {
            value: signal.into(),
            set: Callback::new(move |next| signal.set(next)),
        }
    }
}

#[component]
pub fn TimeWindowsInput(
    rows: [WindowBinding; 4],
    #[prop(into)] name_prefix: String,
    #[prop(into)] id_prefix: String,
    #[prop(default = WINDOW_KEYS)] keys: [&'static str; 4],
    #[prop(optional, into)] messages: Option<Callback<usize, Option<String>>>,
) -> impl IntoView {
    let lines = rows
        .into_iter()
        .enumerate()
        .map(|(i, row)| {
            let name = format!("{name_prefix}[{}]", keys[i]);
            let id = format!("{id_prefix}-{i}");
            let message = Signal::derive(move || messages.and_then(|m| m.run(i)));
            let after = move || split_window(&row.value.get()).0;
            let before = move || split_window(&row.value.get()).1;
            let set_after = move |ev| {
                let (_, before) = split_window(&row.value.get_untracked());
                row.set.run(join_window(&event_target_value(&ev), &before));
            };
            let set_before = move |ev| {
                let (after, _) = split_window(&row.value.get_untracked());
                row.set.run(join_window(&after, &event_target_value(&ev)));
            };
            let invalid = move || message.get().is_some().then_some("true");
            let error_id = format!("{id}-error");
            let described = error_id.clone();
            view! {
                <fieldset class="time-window" aria-describedby=described>
                    <legend>{WINDOW_LABELS[i]}</legend>
                    <div class="pair">
                        <label class="unit-input">
                            <span class="unit">"after"</span>
                            <input
                                id=id.clone()
                                name=format!("{name}[after]")
                                type="time"
                                step="60"
                                aria-label=format!("{} after", WINDOW_LABELS[i])
                                aria-invalid=invalid
                                value=after
                                prop:value=after
                                on:input=set_after
                            />
                        </label>
                        <label class="unit-input">
                            <span class="unit">"before"</span>
                            <input
                                id=format!("{id}-before")
                                name=format!("{name}[before]")
                                type="time"
                                step="60"
                                aria-label=format!("{} before", WINDOW_LABELS[i])
                                aria-invalid=invalid
                                value=before
                                prop:value=before
                                on:input=set_before
                            />
                        </label>
                    </div>
                    <p class="field-error" id=error_id aria-live="polite">{move || message.get()}</p>
                </fieldset>
            }
        })
        .collect_view();
    view! { <div class="time-windows">{lines}</div> }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_text_splits_and_joins() {
        assert_eq!(split_window("07:00-"), ("07:00".into(), "".into()));
        assert_eq!(split_window("-18:00"), ("".into(), "18:00".into()));
        assert_eq!(split_window(""), ("".into(), "".into()));
        assert_eq!(join_window("08:00", "20:00"), "08:00-20:00");
        assert_eq!(join_window("", "18:00"), "-18:00");
        assert_eq!(join_window(" ", ""), "");
    }

    #[test]
    fn posted_windows_read_as_text_or_bounds() {
        #[derive(Deserialize)]
        struct Form {
            #[serde(deserialize_with = "window_text")]
            out: String,
        }
        let bounds: Form = serde_qs::from_str("out[after]=07%3A00&out[before]=").unwrap();
        assert_eq!(bounds.out, "07:00-");
        let text: Form = serde_qs::from_str("out=-18%3A00").unwrap();
        assert_eq!(text.out, "-18:00");
        let json: Form = serde_json::from_str(r#"{"out":"08:00-20:00"}"#).unwrap();
        assert_eq!(json.out, "08:00-20:00");
    }
}
