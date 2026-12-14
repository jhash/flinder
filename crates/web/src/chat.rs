use std::ffi::OsString;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, bail};
use flinder_engine::Config;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command};

use crate::chat_stream::{StreamEvent, call_summary, parse_line, result_summary, tool_label};
use crate::jobs::{Job, JobHub, Outcome, Snapshot};
use crate::pages::chat::{Activity, ChatStatus, Phase};

const MCP_CONFIG_FILE: &str = "chat-mcp.json";
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
pub const UNWATCHED_LIMIT: Duration = Duration::from_secs(3 * 60);
const ERROR_TAIL_CHARS: usize = 600;
const CLAUDE_CONFIG_DIR_ENV: &str = "CLAUDE_CONFIG_DIR";
const CLAUDE_ENV_ALLOWLIST: [&str; 11] = [
    "HOME",
    "USER",
    "LOGNAME",
    "PATH",
    "SHELL",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TMPDIR",
    "TERM",
    CLAUDE_CONFIG_DIR_ENV,
];

pub type ChatHub = JobHub<u64, ChatSnapshot>;

pub fn new_chat_hub() -> ChatHub {
    ChatHub::with_unwatched_limit(UNWATCHED_LIMIT)
}
pub type ChatJob = Job<ChatSnapshot>;

#[derive(Debug, Clone, Default)]
pub struct ChatSnapshot {
    pub phase: Phase,
    pub activity: Vec<Activity>,
    pub partial: String,
    pub reply: Option<String>,
    pub error: Option<String>,
    pub finished: bool,
    pub last_activity: Option<String>,
    pub cost_usd: Option<f64>,
}

impl ChatSnapshot {
    pub fn apply(&mut self, event: StreamEvent) {
        match event {
            StreamEvent::Started => {
                self.phase = Phase::Thinking;
                self.last_activity = Some("Claude started".to_string());
            }
            StreamEvent::Text(text) => {
                if !self.partial.is_empty() {
                    self.partial.push_str("\n\n");
                }
                self.partial.push_str(text.trim());
                self.phase = Phase::Thinking;
                self.last_activity = Some("Claude wrote part of the reply".to_string());
            }
            StreamEvent::ToolUse { id, name, input } => {
                let label = tool_label(&name);
                let call = call_summary(&name, &input);
                self.last_activity = Some(format!("{label} ({call})"));
                self.phase = Phase::Tool(label.clone());
                self.activity.push(Activity {
                    id,
                    label,
                    call,
                    outcome: None,
                });
            }
            StreamEvent::ToolResult {
                id,
                is_error,
                content,
            } => {
                let outcome = result_summary(is_error, &content);
                if let Some(item) = self.activity.iter_mut().find(|item| item.id == id) {
                    let verb = if outcome.ok { "returned" } else { "failed:" };
                    self.last_activity = Some(format!("{} {verb} {}", item.label, outcome.summary));
                    item.outcome = Some(outcome);
                }
                self.phase = Phase::Thinking;
            }
            StreamEvent::Finished {
                text,
                is_error,
                subtype,
                cost_usd,
                ..
            } => {
                self.cost_usd = cost_usd;
                if is_error {
                    self.error =
                        Some(text.unwrap_or_else(|| format!("claude stopped early ({subtype})")));
                } else {
                    self.reply = text.or_else(|| self.written());
                }
            }
        }
    }

    fn written(&self) -> Option<String> {
        (!self.partial.is_empty()).then(|| self.partial.clone())
    }

    fn answered(&self) -> bool {
        self.reply.is_some() || self.error.is_some()
    }

    pub fn status(&self, elapsed: Duration) -> ChatStatus {
        ChatStatus {
            elapsed_secs: elapsed.as_secs(),
            phase: self.phase.clone(),
            activity: self.activity.clone(),
            partial: self.partial.clone(),
            reply: self.reply.clone(),
            error: self.error.clone(),
            finished: self.finished,
        }
    }
}

impl Snapshot for ChatSnapshot {
    fn finish(&mut self, outcome: Outcome) {
        self.finished = true;
        match outcome {
            Outcome::Done => {
                if !self.answered() {
                    self.reply = self.written();
                }
                if !self.answered() {
                    self.error = Some("claude finished without a reply".to_string());
                }
                self.phase = if self.error.is_some() {
                    Phase::Failed
                } else {
                    Phase::Done
                };
            }
            Outcome::Failed(message) => {
                self.reply = None;
                self.error.get_or_insert(message);
                self.phase = Phase::Failed;
            }
            Outcome::Stopped => {
                self.reply = None;
                self.error = Some("Stopped.".to_string());
                self.phase = Phase::Stopped;
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Followed {
    Ended,
    Quiet,
}

pub async fn follow<R: AsyncBufRead + Unpin>(
    reader: R,
    idle: Duration,
    mut on_line: impl FnMut(&str),
) -> std::io::Result<Followed> {
    let mut lines = reader.lines();
    loop {
        match tokio::time::timeout(idle, lines.next_line()).await {
            Err(_) => return Ok(Followed::Quiet),
            Ok(Ok(Some(line))) => on_line(&line),
            Ok(Ok(None)) => return Ok(Followed::Ended),
            Ok(Err(e)) => return Err(e),
        }
    }
}

pub fn idle_message(idle: Duration, last_activity: Option<&str>) -> String {
    let last = last_activity.unwrap_or("none, it had not started");
    format!(
        "claude sent nothing for {}; last activity: {last}",
        duration_text(idle)
    )
}

fn duration_text(duration: Duration) -> String {
    let secs = duration.as_secs();
    if secs == 0 {
        return format!("{} ms", duration.as_millis());
    }
    if secs.is_multiple_of(60) {
        let minutes = secs / 60;
        return format!("{minutes} minute{}", if minutes == 1 { "" } else { "s" });
    }
    format!("{secs} seconds")
}

pub async fn run_claude(
    mut command: Command,
    input: Vec<u8>,
    idle: Duration,
    job: Arc<ChatJob>,
) -> anyhow::Result<()> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("starting the claude CLI; is Claude Code installed and on PATH?")?;
    let stdin = child.stdin.take().context("claude stdin unavailable")?;
    let stdout = child.stdout.take().context("claude stdout unavailable")?;
    let mut stderr = child.stderr.take().context("claude stderr unavailable")?;
    let errors = tokio::spawn(async move {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text).await;
        text
    });
    let reading = follow(BufReader::new(stdout), idle, |line| {
        for event in parse_line(line) {
            job.update(|snapshot| snapshot.apply(event));
        }
    });
    let followed = tokio::select! {
        followed = reading => followed?,
        () = feed(stdin, input) => unreachable!("feeding never finishes"),
    };
    if followed == Followed::Quiet {
        child.start_kill().ok();
        bail!(idle_message(idle, job.snapshot().last_activity.as_deref()));
    }
    let Ok(status) = tokio::time::timeout(idle, child.wait()).await else {
        child.start_kill().ok();
        bail!("claude closed its output but did not exit");
    };
    let status = status?;
    let stderr = errors.await.unwrap_or_default();
    if job.snapshot().answered() || status.success() {
        return Ok(());
    }
    bail!("claude exited with {status}: {}", tail(stderr.trim()))
}

async fn feed(mut stdin: ChildStdin, input: Vec<u8>) {
    let _ = stdin.write_all(&input).await;
    drop(stdin);
    std::future::pending::<()>().await
}

pub fn claude_env(
    parent: impl IntoIterator<Item = (OsString, OsString)>,
    config_dir: Option<&Path>,
) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = parent
        .into_iter()
        .filter(|(key, _)| CLAUDE_ENV_ALLOWLIST.iter().any(|allowed| key == allowed))
        .filter(|(key, _)| config_dir.is_none() || key != CLAUDE_CONFIG_DIR_ENV)
        .collect();
    if let Some(dir) = config_dir {
        env.push((CLAUDE_CONFIG_DIR_ENV.into(), dir.into()));
    }
    env
}

pub fn claude_args(mcp_config: &Path, model: Option<&str>) -> Vec<String> {
    let servers = [
        "--mcp-config".to_string(),
        mcp_config.display().to_string(),
        "--allowedTools".to_string(),
        "mcp__flinder__*".to_string(),
    ];
    locked_args(&servers, &["stream-json", "--verbose"], model)
}

pub fn locked_args(servers: &[String], output: &[&str], model: Option<&str>) -> Vec<String> {
    let strings = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let mut args = strings(&["-p", "--tools", "", "--strict-mcp-config"]);
    args.extend_from_slice(servers);
    args.extend(strings(&[
        "--permission-mode",
        "default",
        "--setting-sources",
        "",
        "--no-session-persistence",
        "--output-format",
    ]));
    args.extend(strings(output));
    if let Some(model) = model {
        args.push("--model".to_string());
        args.push(model.to_string());
    }
    args
}

pub fn claude_bin(configured: Option<OsString>) -> OsString {
    configured
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| "claude".into())
}

pub fn write_mcp_config(home: &Path, binary: &Path) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(home)?;
    let path = home.join(MCP_CONFIG_FILE);
    let config = serde_json::json!({
        "mcpServers": {
            "flinder": {"command": binary.display().to_string(), "args": ["mcp"]}
        }
    });
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&path)?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.write_all(serde_json::to_string_pretty(&config)?.as_bytes())?;
    Ok(path)
}

pub fn transcript_prompt(prompt: &str, history: &[(String, String)]) -> String {
    if history.is_empty() {
        return prompt.to_string();
    }
    let turns: Vec<String> = history
        .iter()
        .map(|(user, assistant)| format!("User: {user}\n\nAssistant: {assistant}"))
        .collect();
    format!(
        "Conversation so far:\n\n{}\n\nUser: {prompt}",
        turns.join("\n\n")
    )
}

pub async fn run_turn(
    prompt: String,
    history: Vec<(String, String)>,
    job: Arc<ChatJob>,
) -> anyhow::Result<()> {
    let config = Config::load()?;
    let home = Config::home_dir();
    let binary = std::env::current_exe().context("locating the flinder binary")?;
    let mcp_config = write_mcp_config(&home, &binary)?;
    let mut command = Command::new(claude_bin(std::env::var_os("FLINDER_CLAUDE_BIN")));
    command
        .args(claude_args(&mcp_config, config.claude_model.as_deref()))
        .env_clear()
        .envs(claude_env(
            std::env::vars_os(),
            config.claude_config_dir.as_deref(),
        ))
        .current_dir(&home);
    let input = transcript_prompt(&prompt, &history).into_bytes();
    run_claude(command, input, IDLE_TIMEOUT, job).await
}

fn tail(text: &str) -> &str {
    let start = text
        .char_indices()
        .rev()
        .nth(ERROR_TAIL_CHARS)
        .map_or(0, |(i, _)| i);
    &text[start..]
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::json;
    use tokio::io::{AsyncWriteExt, DuplexStream};

    use super::*;
    use crate::pages::chat::ToolOutcome;

    const FIXTURE: &str = include_str!("../tests/fixtures/claude-stream.jsonl");

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn claude_args_lock_claude_to_flinder_tools() {
        let args = claude_args(Path::new("/tmp/chat-mcp.json"), None);
        assert_eq!(
            args,
            strings(&[
                "-p",
                "--tools",
                "",
                "--strict-mcp-config",
                "--mcp-config",
                "/tmp/chat-mcp.json",
                "--allowedTools",
                "mcp__flinder__*",
                "--permission-mode",
                "default",
                "--setting-sources",
                "",
                "--no-session-persistence",
                "--output-format",
                "stream-json",
                "--verbose",
            ])
        );
    }

    #[test]
    fn claude_args_append_model_when_configured() {
        let args = claude_args(Path::new("/tmp/chat-mcp.json"), Some("sonnet"));
        assert_eq!(args[args.len() - 2..], strings(&["--model", "sonnet"]));
        assert!(!args.contains(&"--bare".to_string()));
    }

    #[test]
    fn the_claude_binary_can_be_overridden() {
        assert_eq!(claude_bin(None), "claude");
        assert_eq!(claude_bin(Some("".into())), "claude");
        assert_eq!(claude_bin(Some("/tmp/fake".into())), "/tmp/fake");
    }

    #[test]
    fn write_mcp_config_points_at_binary_with_private_mode() {
        let home = std::env::temp_dir().join(format!("flinder-web-chat-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let path = write_mcp_config(&home, Path::new("/usr/local/bin/flinder")).unwrap();
        assert_eq!(path, home.join("chat-mcp.json"));
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "mcpServers": {
                    "flinder": {"command": "/usr/local/bin/flinder", "args": ["mcp"]}
                }
            })
        );
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn write_mcp_config_tightens_an_existing_loose_file() {
        let home =
            std::env::temp_dir().join(format!("flinder-web-chat-loose-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let path = home.join("chat-mcp.json");
        std::fs::write(&path, "{}").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_mcp_config(&home, Path::new("/bin/flinder")).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn claude_env_keeps_only_login_basics_so_the_subscription_is_used() {
        let parent = [
            ("HOME", "/Users/me"),
            ("PATH", "/usr/bin"),
            ("USER", "me"),
            ("LANG", "en_US.UTF-8"),
            ("ANTHROPIC_API_KEY", "sk-test"),
            ("ANTHROPIC_BASE_URL", "http://127.0.0.1:9"),
            ("ANTHROPIC_AUTH_TOKEN", "t"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "t"),
            ("CLAUDE_CODE_ENTRYPOINT", "sdk"),
            ("CLAUDECODE", "1"),
        ]
        .map(|(k, v)| (k.into(), v.into()));
        let mut kept: Vec<String> = claude_env(parent, None)
            .into_iter()
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        kept.sort();
        assert_eq!(kept, strings(&["HOME", "LANG", "PATH", "USER"]));
    }

    #[test]
    fn claude_env_passes_the_claude_config_dir_through() {
        let parent = [
            ("HOME", "/Users/me"),
            ("CLAUDE_CONFIG_DIR", "/Users/me/.claude-x"),
        ]
        .map(|(k, v)| (k.into(), v.into()));
        let env = claude_env(parent, None);
        assert!(env.contains(&("CLAUDE_CONFIG_DIR".into(), "/Users/me/.claude-x".into())));
    }

    #[test]
    fn configured_claude_config_dir_replaces_the_inherited_one() {
        let parent = [
            ("HOME", "/Users/me"),
            ("CLAUDE_CONFIG_DIR", "/Users/me/.claude-work"),
        ]
        .map(|(k, v)| (k.into(), v.into()));
        let env = claude_env(parent, Some(Path::new("/Users/me/.claude-personal")));
        let dirs: Vec<_> = env
            .iter()
            .filter(|(k, _)| k == "CLAUDE_CONFIG_DIR")
            .map(|(_, v)| v.clone())
            .collect();
        assert_eq!(dirs, vec![OsString::from("/Users/me/.claude-personal")]);
    }

    #[test]
    fn transcript_prompt_prefixes_history() {
        let history = vec![("Cheapest to LAX?".to_string(), "$212 on Dec 3.".to_string())];
        let text = transcript_prompt("And to SFO?", &history);
        assert_eq!(
            text,
            "Conversation so far:\n\nUser: Cheapest to LAX?\n\nAssistant: $212 on Dec 3.\n\nUser: And to SFO?"
        );
        assert_eq!(transcript_prompt("Hi", &[]), "Hi");
    }

    fn applied(lines: &str) -> ChatSnapshot {
        let mut snapshot = ChatSnapshot::default();
        for event in lines.lines().flat_map(parse_line) {
            snapshot.apply(event);
        }
        snapshot
    }

    #[test]
    fn the_recorded_turn_builds_activity_and_a_reply() {
        let mut snapshot = applied(FIXTURE);
        assert_eq!(
            snapshot.activity,
            vec![Activity {
                id: "toolu_01QJNQcpotyXzL26bzomui8Z".into(),
                label: "Reading preferences".into(),
                call: "flinder · get_preferences".into(),
                outcome: Some(ToolOutcome {
                    ok: true,
                    summary: "103 bytes".into()
                }),
            }]
        );
        assert_eq!(snapshot.partial, "Your home airport is AAA in Testville.");
        assert_eq!(
            snapshot.reply.as_deref(),
            Some("Your home airport is AAA in Testville.")
        );
        assert_eq!(snapshot.cost_usd, Some(0.0242));
        snapshot.finish(Outcome::Done);
        assert_eq!(snapshot.phase, Phase::Done);
        assert!(snapshot.finished);
        assert!(snapshot.error.is_none());
    }

    #[test]
    fn the_phase_follows_the_stream() {
        let mut snapshot = ChatSnapshot::default();
        assert_eq!(snapshot.phase, Phase::Starting);
        snapshot.apply(StreamEvent::Started);
        assert_eq!(snapshot.phase, Phase::Thinking);
        snapshot.apply(StreamEvent::ToolUse {
            id: "a".into(),
            name: "mcp__flinder__explore".into(),
            input: json!({"depart": "2026-12-19..2026-12-21", "return": "2027-01-02..2027-01-03"}),
        });
        assert_eq!(snapshot.phase, Phase::Tool("Exploring destinations".into()));
        assert_eq!(
            snapshot.last_activity.as_deref(),
            Some(
                "Exploring destinations (flinder · explore · from home, 2026-12-19..2026-12-21 → 2027-01-02..2027-01-03)"
            )
        );
        let rows: Vec<serde_json::Value> = (0..15).map(|i| json!({"to": i})).collect();
        snapshot.apply(StreamEvent::ToolResult {
            id: "a".into(),
            is_error: false,
            content: json!([{"type": "text", "text": json!(rows).to_string()}]),
        });
        assert_eq!(snapshot.phase, Phase::Thinking);
        assert_eq!(
            snapshot.activity[0].outcome,
            Some(ToolOutcome {
                ok: true,
                summary: "15 results".into()
            })
        );
        assert_eq!(
            snapshot.last_activity.as_deref(),
            Some("Exploring destinations returned 15 results")
        );
    }

    #[test]
    fn text_blocks_accumulate_as_partial_text() {
        let mut snapshot = ChatSnapshot::default();
        snapshot.apply(StreamEvent::Text("Checking.".into()));
        snapshot.apply(StreamEvent::Text("Found it.".into()));
        assert_eq!(snapshot.partial, "Checking.\n\nFound it.");
        assert!(snapshot.reply.is_none());
        snapshot.finish(Outcome::Done);
        assert_eq!(snapshot.reply.as_deref(), Some("Checking.\n\nFound it."));
    }

    #[test]
    fn error_results_and_failures_end_as_errors() {
        let mut failed = ChatSnapshot::default();
        failed.apply(StreamEvent::Finished {
            text: None,
            is_error: true,
            subtype: "error_max_turns".into(),
            cost_usd: None,
            duration_ms: None,
        });
        failed.finish(Outcome::Done);
        assert_eq!(failed.phase, Phase::Failed);
        assert!(failed.error.as_deref().unwrap().contains("error_max_turns"));

        let mut crashed = ChatSnapshot::default();
        crashed.finish(Outcome::Failed("claude exited with 1".into()));
        assert_eq!(crashed.phase, Phase::Failed);
        assert_eq!(crashed.error.as_deref(), Some("claude exited with 1"));

        let mut silent = ChatSnapshot::default();
        silent.finish(Outcome::Done);
        assert_eq!(silent.phase, Phase::Failed);
        assert!(silent.error.is_some());
    }

    #[test]
    fn stopping_keeps_the_partial_text_and_says_stopped() {
        let mut snapshot = ChatSnapshot::default();
        snapshot.apply(StreamEvent::Text("Halfway".into()));
        snapshot.finish(Outcome::Stopped);
        assert_eq!(snapshot.phase, Phase::Stopped);
        assert_eq!(snapshot.partial, "Halfway");
        assert_eq!(snapshot.error.as_deref(), Some("Stopped."));
    }

    #[test]
    fn idle_messages_say_how_long_and_what_happened_last() {
        assert_eq!(
            idle_message(
                IDLE_TIMEOUT,
                Some("Exploring destinations (flinder · explore · from home)")
            ),
            "claude sent nothing for 10 minutes; last activity: Exploring destinations (flinder · explore · from home)"
        );
        assert_eq!(
            idle_message(Duration::from_secs(90), None),
            "claude sent nothing for 90 seconds; last activity: none, it had not started"
        );
        assert_eq!(
            idle_message(Duration::from_millis(300), Some("Claude started")),
            "claude sent nothing for 300 ms; last activity: Claude started"
        );
    }

    async fn write_line(writer: &mut DuplexStream, line: &str) {
        writer
            .write_all(format!("{line}\n").as_bytes())
            .await
            .unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_stream_that_goes_quiet_ends_after_the_idle_timeout() {
        let (mut writer, reader) = tokio::io::duplex(1024);
        write_line(&mut writer, r#"{"type":"system","subtype":"init"}"#).await;
        let started = tokio::time::Instant::now();
        let mut lines = 0;
        let followed = follow(BufReader::new(reader), IDLE_TIMEOUT, |_| lines += 1)
            .await
            .unwrap();
        assert_eq!(followed, Followed::Quiet);
        assert_eq!(lines, 1);
        assert_eq!(started.elapsed(), IDLE_TIMEOUT);
        drop(writer);
    }

    #[tokio::test(start_paused = true)]
    async fn a_stream_that_keeps_talking_is_never_cut_off() {
        let (mut writer, reader) = tokio::io::duplex(1024);
        let talker = tokio::spawn(async move {
            for _ in 0..40 {
                tokio::time::sleep(IDLE_TIMEOUT - Duration::from_secs(30)).await;
                write_line(&mut writer, r#"{"type":"rate_limit_event"}"#).await;
            }
        });
        let started = tokio::time::Instant::now();
        let mut lines = 0;
        let followed = follow(BufReader::new(reader), IDLE_TIMEOUT, |_| lines += 1)
            .await
            .unwrap();
        talker.await.unwrap();
        assert_eq!(followed, Followed::Ended);
        assert_eq!(lines, 40);
        assert!(started.elapsed() > Duration::from_secs(6 * 60 * 60));
    }

    async fn finished(hub: &ChatHub, id: u64) -> ChatStatus {
        for _ in 0..500 {
            let view = hub.view(id).expect("job exists");
            if view.snapshot.finished {
                return view.snapshot.status(view.elapsed);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("job {id} did not finish");
    }

    fn shell(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.arg("-c").arg(script);
        command
    }

    #[tokio::test]
    async fn a_child_streaming_the_recorded_turn_produces_the_reply() {
        let hub = ChatHub::new();
        let id = hub.start(1, |job| {
            run_claude(
                Command::new("/bin/cat"),
                FIXTURE.as_bytes().to_vec(),
                IDLE_TIMEOUT,
                job,
            )
        });
        let status = finished(&hub, id).await;
        assert_eq!(status.error, None);
        assert_eq!(
            status.reply.as_deref(),
            Some("Your home airport is AAA in Testville.")
        );
        assert_eq!(status.activity.len(), 1);
        assert_eq!(status.phase, Phase::Done);
    }

    #[tokio::test]
    async fn a_failing_child_reports_its_stderr() {
        let hub = ChatHub::new();
        let id = hub.start(1, |job| {
            run_claude(
                shell("echo boom >&2; exit 3"),
                Vec::new(),
                IDLE_TIMEOUT,
                job,
            )
        });
        let status = finished(&hub, id).await;
        assert_eq!(status.phase, Phase::Failed);
        let error = status.error.unwrap();
        assert!(error.contains("boom"), "{error}");
    }

    #[tokio::test]
    async fn a_silent_child_that_never_reads_its_input_is_killed_when_idle() {
        let hub = ChatHub::new();
        let input = vec![b'x'; 4 << 20];
        let started = std::time::Instant::now();
        let id = hub.start(1, |job| {
            run_claude(
                shell("exec sleep 30"),
                input,
                Duration::from_millis(300),
                job,
            )
        });
        let status = finished(&hub, id).await;
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(
            status.error.as_deref(),
            Some("claude sent nothing for 300 ms; last activity: none, it had not started")
        );
    }

    fn process_gone(pid: &str) -> bool {
        let output = std::process::Command::new("/bin/ps")
            .args(["-o", "stat=", "-p", pid])
            .output()
            .unwrap();
        let stat = String::from_utf8_lossy(&output.stdout);
        stat.trim().is_empty() || stat.trim().starts_with('Z')
    }

    #[tokio::test]
    async fn stopping_a_turn_kills_the_child() {
        let dir = std::env::temp_dir().join(format!("flinder-chat-stop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pidfile = dir.join("pid");
        let _ = std::fs::remove_file(&pidfile);
        let hub = ChatHub::new();
        let script = format!("echo $$ > '{}'; exec sleep 30", pidfile.display());
        let id = hub.start(1, |job| {
            run_claude(shell(&script), Vec::new(), IDLE_TIMEOUT, job)
        });
        let mut pid = String::new();
        for _ in 0..500 {
            pid = std::fs::read_to_string(&pidfile)
                .unwrap_or_default()
                .trim()
                .to_string();
            if !pid.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(!pid.is_empty());
        assert!(!process_gone(&pid));

        assert!(hub.stop(id));
        let mut gone = false;
        for _ in 0..200 {
            if process_gone(&pid) {
                gone = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(gone, "child {pid} still running");
        assert_eq!(hub.status(id).unwrap().phase, Phase::Stopped);
    }

    #[tokio::test(start_paused = true)]
    async fn one_turn_runs_one_job_survives_background_tab_polling_and_is_killed_when_abandoned() {
        let hub = new_chat_hub();
        let runs = Arc::new(AtomicUsize::new(0));
        let start = |hub: &ChatHub, turn: u64| {
            let runs = runs.clone();
            hub.start(turn, move |_| {
                runs.fetch_add(1, Ordering::SeqCst);
                std::future::pending::<anyhow::Result<()>>()
            })
        };
        let first = start(&hub, 41);
        assert_eq!(start(&hub, 41), first);
        assert_ne!(start(&hub, 42), first);
        assert_eq!(runs.load(Ordering::SeqCst), 2);

        tokio::time::advance(Duration::from_secs(150)).await;
        hub.sweep();
        assert_eq!(hub.len(), 2);

        tokio::time::advance(Duration::from_secs(31)).await;
        hub.sweep();
        assert!(hub.status(first).is_none());
        assert!(hub.is_empty());
    }
}
