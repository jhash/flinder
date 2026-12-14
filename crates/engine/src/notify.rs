use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

const HELPER_BINARY: &str = "Applications/Flinder.app/Contents/MacOS/flinder-notify";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub title: String,
    pub body: String,
    pub group: String,
    pub url: Option<String>,
}

pub trait Notifier: Send + Sync {
    fn notify(&self, note: &Notification) -> anyhow::Result<()>;
}

pub struct MacNotifier {
    helper: PathBuf,
}

impl MacNotifier {
    pub fn new(helper: PathBuf) -> Self {
        Self { helper }
    }

    pub fn installed() -> Self {
        let home = std::env::home_dir().unwrap_or_default();
        Self::new(home.join(HELPER_BINARY))
    }
}

impl Notifier for MacNotifier {
    fn notify(&self, note: &Notification) -> anyhow::Result<()> {
        if self.helper.is_file() {
            match run(&self.helper, &helper_args(note)) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    tracing::warn!(error = %e, "Flinder.app could not notify, using osascript")
                }
            }
        }
        run(Path::new("osascript"), &osascript_args(note))
    }
}

fn run(program: &Path, args: &[String]) -> anyhow::Result<()> {
    let status = Command::new(program).args(args).status()?;
    anyhow::ensure!(
        status.success(),
        "{} exited with {status}",
        program.display()
    );
    Ok(())
}

#[derive(Default)]
pub struct RecordingNotifier(pub Mutex<Vec<Notification>>);

impl Notifier for RecordingNotifier {
    fn notify(&self, note: &Notification) -> anyhow::Result<()> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("notifier lock poisoned"))?
            .push(note.clone());
        Ok(())
    }
}

pub fn helper_args(note: &Notification) -> Vec<String> {
    let mut args = vec![
        "--title".to_string(),
        note.title.clone(),
        "--body".to_string(),
        note.body.clone(),
        "--group".to_string(),
        note.group.clone(),
    ];
    if let Some(url) = &note.url {
        args.extend(["--url".to_string(), url.clone()]);
    }
    args
}

pub fn osascript_args(note: &Notification) -> Vec<String> {
    let script = format!(
        "display notification \"{}\" with title \"flinder: {}\"",
        escape(&note.body),
        escape(&note.title)
    );
    vec!["-e".to_string(), script]
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(title: &str, body: &str, url: Option<&str>) -> Notification {
        Notification {
            title: title.into(),
            body: body.into(),
            group: "trip-7".into(),
            url: url.map(str::to_string),
        }
    }

    #[test]
    fn osascript_args_escape_quotes_and_backslashes() {
        let args = osascript_args(&note("\"Trip\"", "a\\b \"c\"", None));
        assert_eq!(args[0], "-e");
        assert_eq!(
            args[1],
            r#"display notification "a\\b \"c\"" with title "flinder: \"Trip\"""#
        );
        assert_eq!(args.len(), 2);
    }

    #[test]
    fn helper_args_pass_text_verbatim_with_group_and_url() {
        let args = helper_args(&note(
            "--body \"Tokyo\"",
            "JFK→HND $812\nline two",
            Some("http://127.0.0.1:3210/trips/7"),
        ));
        assert_eq!(
            args,
            [
                "--title",
                "--body \"Tokyo\"",
                "--body",
                "JFK→HND $812\nline two",
                "--group",
                "trip-7",
                "--url",
                "http://127.0.0.1:3210/trips/7",
            ]
        );
    }

    #[test]
    fn helper_args_leave_out_a_missing_url() {
        let args = helper_args(&note("t", "b", None));
        assert!(!args.contains(&"--url".to_string()));
        assert_eq!(args.len(), 6);
    }

    #[test]
    fn recording_notifier_keeps_the_whole_notification() {
        let notifier = RecordingNotifier::default();
        let sent = note("t", "b", Some("http://127.0.0.1:3210/trips/7"));
        notifier.notify(&sent).unwrap();
        assert_eq!(*notifier.0.lock().unwrap(), vec![sent]);
    }
}
