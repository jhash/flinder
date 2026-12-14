use std::ffi::OsStr;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, bail};
use chrono::NaiveDate;
use serde_json::{Map, Value, json};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::chat::{claude_env, locked_args};
use crate::pages::search::{JobStatus, SearchForm, window_phrase};
use crate::pages::{OptionRow, TripRow};
use crate::times_input::WINDOW_LABELS;

pub const TIMEOUT: Duration = Duration::from_secs(90);
pub const TOP_ROWS: usize = 5;
pub const TIMED_OUT: &str = "Claude did not answer in time";

const FIELDS: [(&str, &str); 13] = [
    ("from", "From"),
    ("to", "To"),
    ("depart", "Depart"),
    ("ret", "Return"),
    ("nights", "Nights"),
    ("min_nights", "Min nights"),
    ("adults", "Adults"),
    ("children", "Children"),
    ("infants", "Infants (lap)"),
    ("out_dep", WINDOW_LABELS[0]),
    ("out_arr", WINDOW_LABELS[1]),
    ("ret_dep", WINDOW_LABELS[2]),
    ("ret_arr", WINDOW_LABELS[3]),
];

const INSTRUCTIONS: &str = "You help refine a flight search in flinder. Read the user's latest message and decide which search fields to change.
- Change only the fields the user asked about; leave every other field out of `changes`.
- Use the text forms: airports as 3-letter codes; dates as YYYY-MM-DD, a range a..b, or date~N for ±N days; nights as N or N-M; time windows as HH:MM-HH:MM with either side optional (12:00- means after noon, -18:00 means before 6pm).
- Return and nights are alternatives: when you set one, set the other to an empty string.
- An empty string clears a field.
- When the user only asks a question, answer it from the results below and leave `changes` empty.
- Write `reply` as 1-2 plain sentences.";

#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub reply: String,
    pub changes: Map<String, Value>,
}

pub struct PromptInput<'a> {
    pub today: NaiveDate,
    pub form: &'a SearchForm,
    pub prefs: &'a str,
    pub rows: &'a [String],
    pub thread: &'a [(String, String)],
    pub message: &'a str,
}

pub fn schema() -> Value {
    let fields: Map<String, Value> = FIELDS
        .iter()
        .map(|(key, _)| (key.to_string(), json!({"type": "string"})))
        .collect();
    json!({
        "type": "object",
        "properties": {
            "reply": {"type": "string"},
            "changes": {"type": "object", "properties": fields, "additionalProperties": false}
        },
        "required": ["reply", "changes"]
    })
}

pub fn refine_args(model: Option<&str>) -> Vec<String> {
    let schema = schema().to_string();
    locked_args(&[], &["json", "--json-schema", &schema], model)
}

pub fn prompt(input: &PromptInput) -> String {
    let form = FIELDS
        .iter()
        .zip(field_values(input.form))
        .map(|((key, label), value)| format!("- {key} ({label}): {}", shown(value)))
        .collect::<Vec<_>>()
        .join("\n");
    let rows = if input.rows.is_empty() {
        "No results yet.".to_string()
    } else {
        input
            .rows
            .iter()
            .enumerate()
            .map(|(i, row)| format!("{}. {row}", i + 1))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let thread = if input.thread.is_empty() {
        "(none)".to_string()
    } else {
        input
            .thread
            .iter()
            .map(|(who, text)| format!("{}: {text}", speaker(who)))
            .collect::<Vec<_>>()
            .join("\n\n")
    };
    format!(
        "{INSTRUCTIONS}\n\nToday is {}.\n\nCurrent search:\n{form}\n\nSaved preferences:\n{}\n\nTop results (prices are totals for the party; effective adds the costs in the breakdown):\n{rows}\n\nConversation so far:\n{thread}\n\nUser: {}",
        input.today.format("%Y-%m-%d"),
        input.prefs,
        input.message
    )
}

fn speaker(who: &str) -> &'static str {
    match who {
        "user" => "User",
        "claude" => "Claude",
        _ => "Error",
    }
}

fn shown(value: &str) -> &str {
    if value.trim().is_empty() {
        "(empty)"
    } else {
        value
    }
}

fn field_values(form: &SearchForm) -> [&String; 13] {
    [
        &form.from,
        &form.to,
        &form.depart,
        &form.ret,
        &form.nights,
        &form.min_nights,
        &form.adults,
        &form.children,
        &form.infants,
        &form.out_dep,
        &form.out_arr,
        &form.ret_dep,
        &form.ret_arr,
    ]
}

fn field_mut<'a>(form: &'a mut SearchForm, key: &str) -> Option<&'a mut String> {
    Some(match key {
        "from" => &mut form.from,
        "to" => &mut form.to,
        "depart" => &mut form.depart,
        "ret" => &mut form.ret,
        "nights" => &mut form.nights,
        "min_nights" => &mut form.min_nights,
        "adults" => &mut form.adults,
        "children" => &mut form.children,
        "infants" => &mut form.infants,
        "out_dep" => &mut form.out_dep,
        "out_arr" => &mut form.out_arr,
        "ret_dep" => &mut form.ret_dep,
        "ret_arr" => &mut form.ret_arr,
        _ => return None,
    })
}

pub fn apply_changes(
    form: &SearchForm,
    changes: &Map<String, Value>,
) -> anyhow::Result<(SearchForm, Vec<String>)> {
    if let Some(unknown) = changes
        .keys()
        .find(|key| !FIELDS.iter().any(|(k, _)| k == key))
    {
        bail!("Claude tried to change an unknown field: {unknown}");
    }
    let mut next = form.clone();
    let mut changed = Vec::new();
    for (key, _) in FIELDS {
        let Some(value) = changes.get(key) else {
            continue;
        };
        let text = match value {
            Value::String(text) => text.trim().to_string(),
            Value::Number(number) => number.to_string(),
            Value::Null => String::new(),
            other => bail!("Claude gave {key} an unreadable value: {other}"),
        };
        let Some(field) = field_mut(&mut next, key) else {
            continue;
        };
        if *field != text {
            *field = text;
            changed.push(change_line(key, field));
        }
    }
    Ok((next, changed))
}

fn change_line(key: &str, value: &str) -> String {
    let label = FIELDS
        .iter()
        .find(|(k, _)| *k == key)
        .map_or(key, |(_, label)| label);
    let is_window = matches!(key, "out_dep" | "out_arr" | "ret_dep" | "ret_arr");
    let text = if value.is_empty() {
        "cleared".to_string()
    } else if is_window {
        window_phrase(value).unwrap_or_else(|| value.to_string())
    } else {
        value.to_string()
    };
    format!("{label}: {text}")
}

pub fn result_rows(status: &JobStatus) -> Vec<String> {
    let best = status.best.iter().map(trip_line);
    if !status.trips.is_empty() || status.best_final {
        return best
            .chain(status.trips.iter().map(trip_line))
            .take(TOP_ROWS)
            .collect();
    }
    best.chain(status.rows.iter().map(option_line))
        .take(TOP_ROWS)
        .collect()
}

fn trip_line(trip: &TripRow) -> String {
    let legs = trip
        .legs
        .iter()
        .map(|leg| {
            format!(
                "{} {} {} {} ({} stops)",
                leg.label, leg.airline, leg.route, leg.times, leg.stops
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    format!(
        "{}: {legs}; price ${}, effective ${} ({})",
        trip.dates, trip.price, trip.effective, trip.breakdown
    )
}

fn option_line(row: &OptionRow) -> String {
    let costs = [
        ("time", row.time_cost),
        ("stops", row.stop_cost),
        ("airport", row.airport_cost),
        ("red-eye", row.red_eye_cost),
        ("airline", -row.airline_bonus),
        ("late", row.late_cost),
    ]
    .into_iter()
    .filter(|(_, amount)| *amount != 0)
    .map(|(label, amount)| format!("{label} {amount:+}"))
    .collect::<Vec<_>>();
    let breakdown = if costs.is_empty() {
        "no adjustments".to_string()
    } else {
        costs.join(", ")
    };
    format!(
        "{}: Out {} {} {} ({} stops); price ${}, effective ${} ({breakdown})",
        row.dates, row.airline, row.route, row.times, row.stops, row.price, row.effective
    )
}

pub fn parse_result(output: &str) -> anyhow::Result<Answer> {
    let result: Value = serde_json::from_str(output.trim()).context("claude output is not JSON")?;
    if result["is_error"].as_bool().unwrap_or(false) {
        let text = result["result"].as_str().unwrap_or("no details");
        bail!("Claude failed: {text}");
    }
    let structured = &result["structured_output"];
    let reply = structured["reply"]
        .as_str()
        .context("Claude's answer had no reply")?
        .trim()
        .to_string();
    let changes = structured["changes"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    Ok(Answer { reply, changes })
}

pub async fn ask(
    binary: &OsStr,
    args: &[String],
    home: &Path,
    claude_config_dir: Option<&Path>,
    prompt: String,
    timeout: Duration,
) -> anyhow::Result<Answer> {
    let mut command = Command::new(binary);
    command
        .args(args)
        .env_clear()
        .envs(claude_env(std::env::vars_os(), claude_config_dir))
        .current_dir(home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .context("starting the claude CLI; is Claude Code installed and on PATH?")?;
    let mut stdin = child.stdin.take().context("claude stdin unavailable")?;
    let run = async move {
        stdin.write_all(prompt.as_bytes()).await?;
        drop(stdin);
        child.wait_with_output().await
    };
    let Ok(output) = tokio::time::timeout(timeout, run).await else {
        bail!(TIMED_OUT);
    };
    let output = output.context("running claude")?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if output.status.success() {
        return parse_result(&stdout);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if stdout.trim().is_empty() {
        bail!("claude exited with {}: {}", output.status, stderr.trim());
    }
    parse_result(&stdout)
        .with_context(|| format!("claude exited with {}: {}", output.status, stderr.trim()))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use super::*;
    use crate::pages::LegRow;

    const FIXTURE: &str = include_str!("../tests/fixtures/claude-refine.json");

    fn nye() -> SearchForm {
        SearchForm {
            to: "LAX".into(),
            depart: "2026-12-21".into(),
            ret: "2027-01-01".into(),
            ..Default::default()
        }
    }

    fn changes(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    fn trip() -> TripRow {
        let leg = |label: &str, route: &str, times: &str| LegRow {
            label: label.into(),
            airline: "Delta".into(),
            flights: "DL 1".into(),
            route: route.into(),
            times: times.into(),
            stops: 0,
        };
        TripRow {
            dates: "Dec 21 → Jan 1".into(),
            legs: vec![
                leg("Out", "JFK→LAX", "08:00–11:30"),
                leg("Return", "LAX→JFK", "06:00–14:20"),
            ],
            price: 412,
            price_label: "total".into(),
            per_person: None,
            effective: 487,
            reason: String::new(),
            breakdown: "times +$50".into(),
            notes: Vec::new(),
            link: None,
            bookable: true,
        }
    }

    #[test]
    fn the_prompt_holds_the_date_form_preferences_rows_and_thread() {
        let form = SearchForm {
            ret_dep: "07:00-".into(),
            ..nye()
        };
        let rows = vec!["Dec 21 → Jan 1: Out Delta".to_string()];
        let thread = vec![
            ("user".to_string(), "Why is Delta first?".to_string()),
            ("claude".to_string(), "It is the cheapest.".to_string()),
        ];
        let text = prompt(&PromptInput {
            today: NaiveDate::from_ymd_opt(2026, 10, 15).unwrap(),
            form: &form,
            prefs: "home: JFK",
            rows: &rows,
            thread: &thread,
            message: "Nothing before noon on Jan 1",
        });
        assert!(text.contains("Today is 2026-10-15."));
        assert!(text.contains("- to (To): LAX"));
        assert!(text.contains("- ret (Return): 2027-01-01"));
        assert!(text.contains("- ret_dep (Return departs): 07:00-"));
        assert!(text.contains("- nights (Nights): (empty)"));
        assert!(text.contains("home: JFK"));
        assert!(text.contains("1. Dec 21 → Jan 1: Out Delta"));
        assert!(text.contains("User: Why is Delta first?\n\nClaude: It is the cheapest."));
        assert!(text.ends_with("User: Nothing before noon on Jan 1"));
        assert!(text.contains("An empty string clears a field."));
        assert!(text.contains("1-2 plain sentences"));
    }

    #[test]
    fn rows_name_both_legs_with_times_price_and_breakdown() {
        let status = JobStatus {
            best: Some(trip()),
            best_final: true,
            trips: vec![trip(); 6],
            ..Default::default()
        };
        let rows = result_rows(&status);
        assert_eq!(rows.len(), 5);
        assert_eq!(
            rows[0],
            "Dec 21 → Jan 1: Out Delta JFK→LAX 08:00–11:30 (0 stops); Return Delta LAX→JFK 06:00–14:20 (0 stops); price $412, effective $487 (times +$50)"
        );
        assert!(result_rows(&JobStatus::default()).is_empty());
    }

    #[test]
    fn valid_changes_update_the_form_and_say_what_changed() {
        let (form, changed) = apply_changes(
            &nye(),
            &changes(json!({"ret_dep": "12:00-", "min_nights": 3, "to": "LAX"})),
        )
        .unwrap();
        assert_eq!(form.ret_dep, "12:00-");
        assert_eq!(form.min_nights, "3");
        assert_eq!(
            changed,
            vec![
                "Min nights: 3".to_string(),
                "Return departs: after 12:00".to_string()
            ]
        );
    }

    #[test]
    fn an_empty_string_clears_a_field() {
        let (form, changed) =
            apply_changes(&nye(), &changes(json!({"ret": "", "nights": "5-7"}))).unwrap();
        assert_eq!(form.ret, "");
        assert_eq!(form.nights, "5-7");
        assert_eq!(
            changed,
            vec!["Return: cleared".to_string(), "Nights: 5-7".to_string()]
        );
    }

    #[test]
    fn unknown_fields_and_odd_values_are_refused() {
        let unknown = apply_changes(&nye(), &changes(json!({"cabin": "first"}))).unwrap_err();
        assert_eq!(
            unknown.to_string(),
            "Claude tried to change an unknown field: cabin"
        );
        assert!(apply_changes(&nye(), &changes(json!({"to": ["LAX"]}))).is_err());
    }

    #[test]
    fn the_schema_lists_every_field_as_text() {
        let schema = schema();
        let fields = schema["properties"]["changes"]["properties"]
            .as_object()
            .unwrap();
        assert_eq!(fields.len(), 13);
        assert_eq!(fields["ret_arr"], json!({"type": "string"}));
        assert_eq!(schema["required"], json!(["reply", "changes"]));
    }

    #[test]
    fn refine_args_lock_claude_down_without_servers() {
        let args = refine_args(Some("sonnet"));
        let head: Vec<&str> = args.iter().take(13).map(String::as_str).collect();
        assert_eq!(
            head,
            [
                "-p",
                "--tools",
                "",
                "--strict-mcp-config",
                "--permission-mode",
                "default",
                "--setting-sources",
                "",
                "--no-session-persistence",
                "--output-format",
                "json",
                "--json-schema",
                &schema().to_string(),
            ]
        );
        assert_eq!(args[13..], ["--model".to_string(), "sonnet".to_string()]);
        assert!(
            !args
                .iter()
                .any(|a| a == "--mcp-config" || a == "--allowedTools")
        );
    }

    #[test]
    fn the_recorded_result_parses_into_a_reply_and_changes() {
        let answer = parse_result(FIXTURE).unwrap();
        assert_eq!(
            answer.reply,
            "Return flights now leave after noon on Jan 1."
        );
        assert_eq!(answer.changes, changes(json!({"ret_dep": "12:00-"})));
    }

    #[test]
    fn an_error_result_is_reported() {
        let error = parse_result(r#"{"type":"result","is_error":true,"result":"rate limited"}"#)
            .unwrap_err();
        assert_eq!(error.to_string(), "Claude failed: rate limited");
    }

    fn fake_claude(name: &str, body: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("flinder-refine-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[tokio::test]
    async fn a_fake_claude_answers_from_the_recorded_result() {
        let fixture =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/claude-refine.json");
        let script = fake_claude(
            "answers",
            &format!("cat > /dev/null; cat '{}'", fixture.display()),
        );
        let answer = ask(
            script.as_os_str(),
            &refine_args(None),
            &std::env::temp_dir(),
            None,
            "Nothing before noon".into(),
            TIMEOUT,
        )
        .await
        .unwrap();
        assert_eq!(answer.changes, changes(json!({"ret_dep": "12:00-"})));
    }

    #[tokio::test]
    async fn a_slow_claude_times_out() {
        let script = fake_claude("slow", "exec sleep 30");
        let started = std::time::Instant::now();
        let error = ask(
            script.as_os_str(),
            &[],
            &std::env::temp_dir(),
            None,
            String::new(),
            Duration::from_millis(300),
        )
        .await
        .unwrap_err();
        assert_eq!(error.to_string(), TIMED_OUT);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[tokio::test]
    async fn a_failing_claude_reports_its_stderr() {
        let script = fake_claude("fails", "cat > /dev/null; echo 'not logged in' >&2; exit 1");
        let error = ask(
            script.as_os_str(),
            &[],
            &std::env::temp_dir(),
            None,
            "hi".into(),
            TIMEOUT,
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("not logged in"), "{error}");
    }

    #[tokio::test]
    async fn a_failing_claude_with_unparseable_stdout_still_reports_its_stderr() {
        let script = fake_claude(
            "fails-noisy",
            "cat > /dev/null; echo 'oops' ; echo 'quota exceeded' >&2; exit 2",
        );
        let error = ask(
            script.as_os_str(),
            &[],
            &std::env::temp_dir(),
            None,
            "hi".into(),
            TIMEOUT,
        )
        .await
        .unwrap_err();
        assert!(format!("{error:#}").contains("quota exceeded"), "{error:#}");
    }
}
