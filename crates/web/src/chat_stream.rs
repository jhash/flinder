use serde::Deserialize;
use serde_json::Value;

use crate::pages::chat::ToolOutcome;

#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    Started,
    Text(String),
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        id: String,
        is_error: bool,
        content: Value,
    },
    Finished {
        text: Option<String>,
        is_error: bool,
        subtype: String,
        cost_usd: Option<f64>,
        duration_ms: Option<u64>,
    },
}

const CLIP_CHARS: usize = 120;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Line {
    System {
        #[serde(default)]
        subtype: String,
    },
    Assistant {
        message: Message,
    },
    User {
        message: Message,
    },
    Result {
        #[serde(default)]
        subtype: String,
        #[serde(default)]
        is_error: bool,
        result: Option<String>,
        total_cost_usd: Option<f64>,
        duration_ms: Option<u64>,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Message {
    #[serde(default)]
    content: Content,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Content {
    Blocks(Vec<Block>),
    Plain(String),
}

impl Default for Content {
    fn default() -> Self {
        Content::Blocks(Vec::new())
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Block {
    Text {
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
        #[serde(default)]
        input: Value,
    },
    ToolResult {
        tool_use_id: String,
        #[serde(default)]
        is_error: bool,
        #[serde(default)]
        content: Value,
    },
    #[serde(other)]
    Other,
}

impl Block {
    fn into_event(self) -> Option<StreamEvent> {
        match self {
            Block::Text { text } => Some(StreamEvent::Text(text)),
            Block::ToolUse { id, name, input } => Some(StreamEvent::ToolUse { id, name, input }),
            Block::ToolResult {
                tool_use_id,
                is_error,
                content,
            } => Some(StreamEvent::ToolResult {
                id: tool_use_id,
                is_error,
                content,
            }),
            Block::Other => None,
        }
    }
}

pub fn parse_line(line: &str) -> Vec<StreamEvent> {
    let Ok(parsed) = serde_json::from_str::<Line>(line) else {
        return Vec::new();
    };
    match parsed {
        Line::System { subtype } if subtype == "init" => vec![StreamEvent::Started],
        Line::Assistant { message } => message_events(message, true),
        Line::User { message } => message_events(message, false),
        Line::Result {
            subtype,
            is_error,
            result,
            total_cost_usd,
            duration_ms,
        } => vec![StreamEvent::Finished {
            text: result,
            is_error,
            subtype,
            cost_usd: total_cost_usd,
            duration_ms,
        }],
        Line::System { .. } | Line::Other => Vec::new(),
    }
}

fn message_events(message: Message, from_assistant: bool) -> Vec<StreamEvent> {
    match message.content {
        Content::Blocks(blocks) => blocks.into_iter().filter_map(Block::into_event).collect(),
        Content::Plain(text) if from_assistant => vec![StreamEvent::Text(text)],
        Content::Plain(_) => Vec::new(),
    }
}

fn split_tool_name(name: &str) -> (Option<&str>, &str) {
    match name
        .strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
    {
        Some((server, tool)) => (Some(server), tool),
        None => (None, name),
    }
}

pub fn tool_label(name: &str) -> String {
    let (server, tool) = split_tool_name(name);
    let known = match (server, tool) {
        (Some("flinder"), "explore") => Some("Exploring destinations"),
        (Some("flinder"), "search_flights") => Some("Searching flights"),
        (Some("flinder"), "flexible_dates") => Some("Comparing flexible dates"),
        (Some("flinder"), "get_preferences") => Some("Reading preferences"),
        (Some("flinder"), "set_preferences") => Some("Updating preferences"),
        (Some("flinder"), "track_trip") => Some("Tracking a trip"),
        (Some("flinder"), "list_trips") => Some("Listing tracked trips"),
        (Some("flinder"), "price_history") => Some("Reading price history"),
        (Some("flinder"), "insights") => Some("Reading buying insights"),
        _ => None,
    };
    known.map_or_else(|| sentence_case(&tool.replace('_', " ")), str::to_string)
}

fn sentence_case(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

pub fn call_summary(name: &str, input: &Value) -> String {
    let (server, tool) = split_tool_name(name);
    let mut parts: Vec<String> = server.into_iter().map(str::to_string).collect();
    parts.push(tool.to_string());
    let args = args_summary(input);
    if !args.is_empty() {
        parts.push(args);
    }
    clip(&parts.join(" · "))
}

fn args_summary(input: &Value) -> String {
    let Some(args) = input.as_object() else {
        return String::new();
    };
    let text = |key: &str| args.get(key).and_then(Value::as_str).map(str::trim);
    let mut parts = Vec::new();
    match (text("from"), text("to")) {
        (from, Some(to)) => parts.push(format!(
            "{} → {}",
            from.map_or_else(|| "home".to_string(), str::to_ascii_uppercase),
            to.to_ascii_uppercase()
        )),
        (_, None) if text("depart").is_some() => parts.push("from home".to_string()),
        _ => {}
    }
    if let Some(depart) = text("depart") {
        match (text("return"), text("nights")) {
            (Some(ret), _) => parts.push(format!("{depart} → {ret}")),
            (None, Some(nights)) => {
                parts.push(depart.to_string());
                parts.push(format!("{nights} nights"));
            }
            (None, None) => parts.push(depart.to_string()),
        }
    }
    if let Some(max) = args.get("max_price").and_then(Value::as_i64) {
        parts.push(format!("under ${max}"));
    }
    if let Some(trip) = args.get("trip_id").and_then(Value::as_i64) {
        parts.push(format!("trip {trip}"));
    }
    if parts.is_empty() {
        parts = args
            .iter()
            .filter_map(|(key, value)| scalar_text(value).map(|v| format!("{key}: {v}")))
            .collect();
    }
    parts.join(", ")
}

fn scalar_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(_) | Value::Bool(_) => Some(value.to_string()),
        _ => None,
    }
}

pub fn result_summary(is_error: bool, content: &Value) -> ToolOutcome {
    let text = content_text(content);
    if is_error {
        let first = text.lines().next().unwrap_or("").trim();
        return ToolOutcome {
            ok: false,
            summary: clip(if first.is_empty() {
                "tool failed"
            } else {
                first
            }),
        };
    }
    let summary = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|value| counted(&value))
        .unwrap_or_else(|| size_text(text.len()));
    ToolOutcome { ok: true, summary }
}

fn content_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn counted(value: &Value) -> Option<String> {
    let plural =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    if let Some(rows) = value.as_array() {
        return Some(plural(rows.len(), "result", "results"));
    }
    if let Some(rows) = value.get("results").and_then(Value::as_array) {
        return Some(plural(rows.len(), "result", "results"));
    }
    value
        .get("pairs")
        .and_then(Value::as_array)
        .map(|pairs| plural(pairs.len(), "date pair", "date pairs"))
}

fn size_text(bytes: usize) -> String {
    if bytes < 1000 {
        format!("{bytes} bytes")
    } else {
        format!("{:.1} kB", bytes as f64 / 1000.0)
    }
}

fn clip(text: &str) -> String {
    if text.chars().count() <= CLIP_CHARS {
        return text.to_string();
    }
    let kept: String = text.chars().take(CLIP_CHARS - 1).collect();
    format!("{kept}…")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const FIXTURE: &str = include_str!("../tests/fixtures/claude-stream.jsonl");

    fn fixture_events() -> Vec<StreamEvent> {
        FIXTURE.lines().flat_map(parse_line).collect()
    }

    #[test]
    fn the_recorded_stream_parses_into_ordered_events() {
        let prefs = r#"{"home":{"name":"Testville","airports":[{"code":"AAA","tier":{"kind":"preferred"}}]},"stop_penalty":75}"#;
        assert_eq!(
            fixture_events(),
            vec![
                StreamEvent::Started,
                StreamEvent::ToolUse {
                    id: "toolu_01QJNQcpotyXzL26bzomui8Z".into(),
                    name: "mcp__flinder__get_preferences".into(),
                    input: json!({}),
                },
                StreamEvent::ToolResult {
                    id: "toolu_01QJNQcpotyXzL26bzomui8Z".into(),
                    is_error: false,
                    content: json!([{"type": "text", "text": prefs}]),
                },
                StreamEvent::Text("Your home airport is AAA in Testville.".into()),
                StreamEvent::Finished {
                    text: Some("Your home airport is AAA in Testville.".into()),
                    is_error: false,
                    subtype: "success".into(),
                    cost_usd: Some(0.0242),
                    duration_ms: Some(2845),
                },
            ]
        );
    }

    #[test]
    fn unknown_and_malformed_lines_are_ignored() {
        assert!(parse_line(r#"{"type":"rate_limit_event","rate_limit_info":{}}"#).is_empty());
        assert!(parse_line(r#"{"type":"system","subtype":"compact_boundary"}"#).is_empty());
        assert!(parse_line(r#"{"type":"stream_event","event":{}}"#).is_empty());
        assert!(parse_line("not json").is_empty());
        assert!(parse_line("").is_empty());
        assert!(
            parse_line(r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"hm"}]}}"#)
                .is_empty()
        );
    }

    #[test]
    fn one_message_can_carry_several_blocks() {
        let line = r#"{"type":"assistant","message":{"content":[
            {"type":"text","text":"Let me look."},
            {"type":"tool_use","id":"a","name":"mcp__flinder__list_trips","input":{}},
            {"type":"tool_use","id":"b","name":"mcp__flinder__get_preferences"}
        ]}}"#
            .replace('\n', "");
        let events = parse_line(&line);
        assert_eq!(events.len(), 3);
        assert_eq!(events[0], StreamEvent::Text("Let me look.".into()));
        assert!(
            matches!(&events[2], StreamEvent::ToolUse { id, input, .. } if id == "b" && input.is_null())
        );
    }

    #[test]
    fn tool_errors_and_error_results_are_flagged() {
        let error = parse_line(
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"x","is_error":true,"content":"no such trip"}]}}"#,
        );
        assert_eq!(
            error,
            vec![StreamEvent::ToolResult {
                id: "x".into(),
                is_error: true,
                content: json!("no such trip"),
            }]
        );
        let failed = parse_line(
            r#"{"type":"result","subtype":"error_max_turns","is_error":true,"duration_ms":10}"#,
        );
        assert_eq!(
            failed,
            vec![StreamEvent::Finished {
                text: None,
                is_error: true,
                subtype: "error_max_turns".into(),
                cost_usd: None,
                duration_ms: Some(10),
            }]
        );
    }

    #[test]
    fn flinder_tools_get_plain_language_labels() {
        assert_eq!(
            tool_label("mcp__flinder__explore"),
            "Exploring destinations"
        );
        assert_eq!(
            tool_label("mcp__flinder__search_flights"),
            "Searching flights"
        );
        assert_eq!(
            tool_label("mcp__flinder__flexible_dates"),
            "Comparing flexible dates"
        );
        assert_eq!(
            tool_label("mcp__flinder__get_preferences"),
            "Reading preferences"
        );
        assert_eq!(
            tool_label("mcp__flinder__set_preferences"),
            "Updating preferences"
        );
        assert_eq!(tool_label("mcp__flinder__track_trip"), "Tracking a trip");
        assert_eq!(
            tool_label("mcp__flinder__list_trips"),
            "Listing tracked trips"
        );
        assert_eq!(
            tool_label("mcp__flinder__price_history"),
            "Reading price history"
        );
        assert_eq!(
            tool_label("mcp__flinder__insights"),
            "Reading buying insights"
        );
        assert_eq!(tool_label("mcp__other__do_thing"), "Do thing");
        assert_eq!(tool_label("Read"), "Read");
    }

    #[test]
    fn calls_summarise_route_dates_and_limits() {
        assert_eq!(
            call_summary(
                "mcp__flinder__explore",
                &json!({"depart": "2026-12-19..2026-12-21", "return": "2027-01-02..2027-01-03"})
            ),
            "flinder · explore · from home, 2026-12-19..2026-12-21 → 2027-01-02..2027-01-03"
        );
        assert_eq!(
            call_summary(
                "mcp__flinder__flexible_dates",
                &json!({"to": "lis", "depart": "2026-12-20~2", "nights": "5-7", "limit": 5})
            ),
            "flinder · flexible_dates · home → LIS, 2026-12-20~2, 5-7 nights"
        );
        assert_eq!(
            call_summary(
                "mcp__flinder__search_flights",
                &json!({"from": "JFK", "to": "LAX", "depart": "2026-12-03"})
            ),
            "flinder · search_flights · JFK → LAX, 2026-12-03"
        );
        assert_eq!(
            call_summary(
                "mcp__flinder__explore",
                &json!({"depart": "2026-12-04~1", "max_price": 300})
            ),
            "flinder · explore · from home, 2026-12-04~1, under $300"
        );
        assert_eq!(
            call_summary("mcp__flinder__price_history", &json!({"trip_id": 3})),
            "flinder · price_history · trip 3"
        );
        assert_eq!(
            call_summary("mcp__flinder__list_trips", &json!({})),
            "flinder · list_trips"
        );
        assert_eq!(
            call_summary(
                "mcp__flinder__set_preferences",
                &json!({"preferences": {"stop_penalty": 1}})
            ),
            "flinder · set_preferences"
        );
        assert_eq!(
            call_summary("mcp__other__lookup", &json!({"query": "x", "deep": true})),
            "other · lookup · deep: true, query: x"
        );
    }

    #[test]
    fn long_call_summaries_are_clipped() {
        let long = "x".repeat(300);
        let text = call_summary("mcp__other__lookup", &json!({ "query": long }));
        assert!(text.chars().count() <= 120, "{}", text.chars().count());
        assert!(text.ends_with('…'));
    }

    #[test]
    fn results_count_rows_or_report_size() {
        let text = |value: Value| json!([{"type": "text", "text": value.to_string()}]);
        let rows: Vec<Value> = (0..15).map(|i| json!({"to": i})).collect();
        assert_eq!(
            result_summary(false, &text(json!(rows))),
            ToolOutcome {
                ok: true,
                summary: "15 results".into()
            }
        );
        assert_eq!(
            result_summary(false, &text(json!({"results": [1], "errors": []}))).summary,
            "1 result"
        );
        assert_eq!(
            result_summary(false, &text(json!({"pairs": [1, 2, 3], "best": null}))).summary,
            "3 date pairs"
        );
        assert_eq!(
            result_summary(false, &text(json!({"id": 4, "name": "LIS"}))).summary,
            "21 bytes"
        );
        let big = json!({"blob": "y".repeat(2000)});
        assert_eq!(result_summary(false, &text(big)).summary, "2.0 kB");
    }

    #[test]
    fn errors_show_their_first_line() {
        assert_eq!(
            result_summary(true, &json!("depart: invalid date\nmore detail")),
            ToolOutcome {
                ok: false,
                summary: "depart: invalid date".into()
            }
        );
        let long = "e".repeat(400);
        let clipped = result_summary(true, &json!([{"type": "text", "text": long}])).summary;
        assert!(clipped.chars().count() <= 120);
    }
}
