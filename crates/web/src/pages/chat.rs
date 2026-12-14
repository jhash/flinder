use leptos::prelude::*;
use serde::{Deserialize, Serialize};

use super::ErrorNote;
#[cfg(feature = "hydrate")]
use super::error_text;
use crate::markdown::to_html;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    #[default]
    Starting,
    Thinking,
    Tool(String),
    Done,
    Failed,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolOutcome {
    pub ok: bool,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    pub id: String,
    pub label: String,
    pub call: String,
    pub outcome: Option<ToolOutcome>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChatStatus {
    pub elapsed_secs: u64,
    pub phase: Phase,
    pub activity: Vec<Activity>,
    pub partial: String,
    pub reply: Option<String>,
    pub error: Option<String>,
    pub finished: bool,
}

#[server(endpoint = "start_chat")]
pub async fn start_chat(turn: u64, prompt: String, history: String) -> Result<u64, ServerFnError> {
    let prompt = prompt.trim().to_string();
    if prompt.is_empty() {
        return Err(ServerFnError::new("Type a question first."));
    }
    let history: Vec<(String, String)> = if history.trim().is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(&history).map_err(|e| ServerFnError::new(e.to_string()))?
    };
    let hub = crate::server::chat_hub()?;
    Ok(hub.start(turn, move |job| crate::chat::run_turn(prompt, history, job)))
}

#[server(endpoint = "poll_chat")]
pub async fn poll_chat(job_id: u64) -> Result<Option<ChatStatus>, ServerFnError> {
    let hub = crate::server::chat_hub()?;
    Ok(hub
        .view(job_id)
        .map(|view| view.snapshot.status(view.elapsed)))
}

#[server(endpoint = "stop_chat")]
pub async fn stop_chat(job_id: u64) -> Result<bool, ServerFnError> {
    Ok(crate::server::chat_hub()?.stop(job_id))
}

pub fn enter_sends(key: &str, shift: bool, composing: bool) -> bool {
    key == "Enter" && !shift && !composing
}

pub fn clock(secs: u64) -> String {
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

pub fn phase_text(phase: &Phase) -> String {
    match phase {
        Phase::Starting => "Starting Claude…".to_string(),
        Phase::Thinking => "Thinking…".to_string(),
        Phase::Tool(label) => format!("{label}…"),
        Phase::Done => "Done".to_string(),
        Phase::Failed => "Failed".to_string(),
        Phase::Stopped => "Stopped".to_string(),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Running {
    pub prompt: String,
    pub started_ms: f64,
    pub job: Option<u64>,
    pub status: Option<ChatStatus>,
}

#[derive(Clone, Copy)]
pub struct ChatState {
    pub transcript: RwSignal<Vec<(String, String)>>,
    pub draft: RwSignal<String>,
    pub running: RwSignal<Option<Running>>,
    pub failure: RwSignal<Option<String>>,
    pub now_ms: RwSignal<f64>,
}

#[cfg(feature = "hydrate")]
mod live {
    use std::time::Duration;

    use leptos::prelude::*;

    use super::{ChatState, ChatStatus, Running, error_text, poll_chat, start_chat, stop_chat};

    const POLL_EVERY: Duration = Duration::from_secs(1);
    const TICK_EVERY: Duration = Duration::from_secs(1);
    const LARGEST_EXACT_INTEGER: f64 = 9_007_199_254_740_991.0;

    pub fn start_clock(now_ms: RwSignal<f64>) {
        now_ms.set(js_sys::Date::now());
        if let Ok(handle) = set_interval_with_handle(
            move || {
                now_ms.try_set(js_sys::Date::now());
            },
            TICK_EVERY,
        ) {
            on_cleanup(move || handle.clear());
        }
    }

    pub fn send(state: ChatState) {
        let prompt = state.draft.get_untracked().trim().to_string();
        if prompt.is_empty() || state.running.with_untracked(Option::is_some) {
            return;
        }
        let history = state.transcript.get_untracked();
        let turn = (js_sys::Math::random() * LARGEST_EXACT_INTEGER) as u64;
        let now = js_sys::Date::now();
        state.failure.set(None);
        state.draft.set(String::new());
        state.now_ms.set(now);
        state.running.set(Some(Running {
            prompt: prompt.clone(),
            started_ms: now,
            job: None,
            status: None,
        }));
        leptos::task::spawn_local(drive(state, turn, prompt, history));
    }

    pub fn stop(state: ChatState) {
        let job = state
            .running
            .with_untracked(|r| r.as_ref().and_then(|r| r.job));
        if let Some(id) = job {
            leptos::task::spawn_local(async move {
                let _ = stop_chat(id).await;
            });
        }
    }

    async fn drive(state: ChatState, turn: u64, prompt: String, history: Vec<(String, String)>) {
        let history = serde_json::to_string(&history).unwrap_or_default();
        let id = match start_chat(turn, prompt.clone(), history).await {
            Ok(id) => id,
            Err(e) => return fail(state, &prompt, error_text(&e)),
        };
        if update(state, |running| running.job = Some(id)).is_none() {
            return;
        }
        loop {
            match poll_chat(id).await {
                Ok(Some(status)) if status.finished => return settle(state, prompt, status),
                Ok(Some(status)) => {
                    if update(state, |running| running.status = Some(status)).is_none() {
                        return;
                    }
                }
                Ok(None) => {
                    return fail(
                        state,
                        &prompt,
                        "The server lost this chat turn.".to_string(),
                    );
                }
                Err(e) => return fail(state, &prompt, error_text(&e)),
            }
            sleep(POLL_EVERY).await;
        }
    }

    fn update(state: ChatState, change: impl FnOnce(&mut Running)) -> Option<()> {
        state.running.try_update(|running| {
            if let Some(running) = running {
                change(running);
            }
        })
    }

    fn settle(state: ChatState, prompt: String, status: ChatStatus) {
        match (status.reply, status.error) {
            (Some(reply), None) => {
                state
                    .transcript
                    .try_update(|turns| turns.push((prompt, reply)));
                state.running.try_set(None);
            }
            (_, error) => fail(
                state,
                &prompt,
                error.unwrap_or_else(|| "Claude returned no reply.".to_string()),
            ),
        }
    }

    fn fail(state: ChatState, prompt: &str, message: String) {
        state.running.try_set(None);
        state.failure.try_set(Some(message));
        state.draft.try_update(|draft| {
            if draft.trim().is_empty() {
                *draft = prompt.to_string();
            }
        });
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

#[cfg(not(feature = "hydrate"))]
mod live {
    use leptos::prelude::*;

    use super::ChatState;

    pub fn start_clock(_now_ms: RwSignal<f64>) {}

    pub fn send(_state: ChatState) {}

    pub fn stop(_state: ChatState) {}
}

#[component]
pub fn ChatPage() -> impl IntoView {
    let query = leptos_router::hooks::use_query_map();
    let prefill = query.with_untracked(|q| q.get("draft").unwrap_or_default());
    let state = ChatState {
        transcript: RwSignal::new(Vec::new()),
        draft: RwSignal::new(prefill.clone()),
        running: RwSignal::new(None),
        failure: RwSignal::new(None),
        now_ms: RwSignal::new(0.0),
    };
    live::start_clock(state.now_ms);
    let busy = move || state.running.with(Option::is_some);
    let turns = move || {
        state
            .transcript
            .get()
            .into_iter()
            .map(|(prompt, reply)| {
                view! {
                    <li class="turn user"><span class="who">"You"</span><p>{prompt}</p></li>
                    <li class="turn assistant">
                        <span class="who">"Claude"</span>
                        <div class="md" inner_html=to_html(&reply)></div>
                    </li>
                }
            })
            .collect_view()
    };
    let pending = move || {
        state.running.get().map(|running| {
            view! {
                <li class="turn user"><span class="who">"You"</span><p>{running.prompt.clone()}</p></li>
                <li class="turn assistant pending"><ChatProgress state running /></li>
            }
        })
    };
    let error = move || {
        state
            .failure
            .get()
            .map(|message| view! { <ErrorNote message /> })
    };
    let empty = move || {
        (state.transcript.with(Vec::is_empty) && !busy()).then(|| {
            view! {
                <p class="empty">
                    "Ask about your trips, price history, or where to go. Claude runs locally through your "
                    <code>"claude"</code> " CLI and can use only flinder's tools here."
                </p>
            }
        })
    };
    view! {
        <h1>"Chat"</h1>
        {empty}
        <ol class="transcript">{turns}{pending}</ol>
        {error}
        <form
            class="card chat-form"
            on:submit=move |ev| {
                ev.prevent_default();
                live::send(state);
            }
        >
            <label for="prompt" class="sr-only">"Message"</label>
            <textarea
                id="prompt"
                name="prompt"
                rows="3"
                placeholder="What's the cheapest week to fly to LAX in December?"
                aria-describedby="prompt-hint"
                prop:value=move || state.draft.get()
                on:input=move |ev| state.draft.set(event_target_value(&ev))
                on:keydown=move |ev| {
                    if enter_sends(&ev.key(), ev.shift_key(), ev.is_composing()) {
                        ev.prevent_default();
                        live::send(state);
                    }
                }
            >
                {prefill}
            </textarea>
            <div class="form-actions">
                <span id="prompt-hint" class="muted hint">"Enter sends · Shift+Enter for a new line"</span>
                <button type="submit" disabled=busy>"Send"</button>
            </div>
        </form>
    }
}

#[component]
fn ChatProgress(state: ChatState, running: Running) -> impl IntoView {
    let started = running.started_ms;
    let elapsed = move || {
        let secs = ((state.now_ms.get() - started) / 1000.0).max(0.0);
        clock(secs as u64)
    };
    let status = running.status.unwrap_or_default();
    let can_stop = running.job.is_some();
    let activity = status
        .activity
        .into_iter()
        .map(|item| {
            let (class, result) = match item.outcome {
                Some(outcome) if outcome.ok => ("ok", format!("✓ {}", outcome.summary)),
                Some(outcome) => ("failed", format!("✗ {}", outcome.summary)),
                None => ("running", "…".to_string()),
            };
            view! {
                <li class=class>
                    <span class="activity-label">{item.label}</span>
                    <span class="muted block">{item.call}</span>
                    <span class="activity-result">{result}</span>
                </li>
            }
        })
        .collect_view();
    let partial = (!status.partial.is_empty())
        .then(|| view! { <div class="md" inner_html=to_html(&status.partial)></div> });
    view! {
        <div class="chat-progress">
            <span class="who">"Claude"</span>
            <span class="phase" role="status">{phase_text(&status.phase)}</span>
            <span class="timer" role="timer" aria-label="Elapsed time">{elapsed}</span>
            <button
                type="button"
                class="button secondary stop"
                disabled=!can_stop
                on:click=move |_| live::stop(state)
            >
                "Stop"
            </button>
        </div>
        <ol class="activity" aria-live="polite">{activity}</ol>
        {partial}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_sends_but_shift_enter_and_composition_do_not() {
        assert!(enter_sends("Enter", false, false));
        assert!(!enter_sends("Enter", true, false));
        assert!(!enter_sends("Enter", false, true));
        assert!(!enter_sends("a", false, false));
        assert!(!enter_sends("Tab", false, false));
    }

    #[test]
    fn the_clock_reads_minutes_and_seconds() {
        assert_eq!(clock(0), "00:00");
        assert_eq!(clock(9), "00:09");
        assert_eq!(clock(75), "01:15");
        assert_eq!(clock(29 * 60 + 59), "29:59");
        assert_eq!(clock(125 * 60), "125:00");
    }

    #[test]
    fn phases_read_as_short_status_text() {
        assert_eq!(phase_text(&Phase::Starting), "Starting Claude…");
        assert_eq!(
            phase_text(&Phase::Tool("Exploring destinations".into())),
            "Exploring destinations…"
        );
        assert_eq!(phase_text(&Phase::Thinking), "Thinking…");
    }
}
