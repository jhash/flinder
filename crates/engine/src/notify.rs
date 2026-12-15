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

pub const FALLBACK_FIX: &str = "turn on Flinder in System Settings > Notifications, or run scripts/notifier to install Flinder.app";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    App,
    Fallback { helper_error: String },
}

pub struct MacNotifier {
    helper: PathBuf,
    fallback: PathBuf,
}

impl MacNotifier {
    pub fn new(helper: PathBuf) -> Self {
        Self {
            helper,
            fallback: PathBuf::from("osascript"),
        }
    }

    pub fn installed() -> Self {
        let home = std::env::home_dir().unwrap_or_default();
        Self::new(home.join(HELPER_BINARY))
    }

    pub fn helper(&self) -> &Path {
        &self.helper
    }

    pub fn send(&self, note: &Notification) -> anyhow::Result<Delivery> {
        let helper_error = match self.post_with_helper(note) {
            Ok(()) => return Ok(Delivery::App),
            Err(e) => format!("{e:#}"),
        };
        tracing::warn!(
            helper_error = %helper_error,
            fix = FALLBACK_FIX,
            "Flinder.app could not post the notification, sending it through osascript, which shows as Script Editor and ignores clicks"
        );
        run(&self.fallback, &osascript_args(note))?;
        Ok(Delivery::Fallback { helper_error })
    }

    fn post_with_helper(&self, note: &Notification) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.helper.is_file(),
            "{} is not installed",
            self.helper.display()
        );
        run(&self.helper, &helper_args(note))
    }
}

impl Notifier for MacNotifier {
    fn notify(&self, note: &Notification) -> anyhow::Result<()> {
        self.send(note).map(|_| ())
    }
}

fn run(program: &Path, args: &[String]) -> anyhow::Result<()> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| anyhow::anyhow!("could not run {}: {e}", program.display()))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    match stderr.trim() {
        "" => anyhow::bail!("{} exited with {}", program.display(), output.status),
        message => anyhow::bail!(
            "{} exited with {}: {message}",
            program.display(),
            output.status
        ),
    }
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

    fn script(name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir =
            std::env::temp_dir().join(format!("flinder-notify-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("flinder-notify");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn notifier(helper: PathBuf) -> MacNotifier {
        MacNotifier {
            helper,
            fallback: PathBuf::from("true"),
        }
    }

    #[test]
    fn a_working_helper_delivers_through_the_app() {
        let helper = script("ok", "exit 0");
        let delivery = notifier(helper).send(&note("t", "b", None)).unwrap();
        assert_eq!(delivery, Delivery::App);
    }

    #[test]
    fn a_denied_helper_falls_back_and_reports_its_error() {
        let helper = script(
            "denied",
            "echo 'notifications are off for Flinder' >&2; exit 1",
        );
        let delivery = notifier(helper).send(&note("t", "b", None)).unwrap();
        let Delivery::Fallback { helper_error } = delivery else {
            panic!("expected the osascript fallback");
        };
        assert!(helper_error.ends_with("exit status: 1: notifications are off for Flinder"));
    }

    #[test]
    fn a_missing_helper_falls_back_and_says_so() {
        let helper = PathBuf::from("/nonexistent/Flinder.app/Contents/MacOS/flinder-notify");
        let delivery = notifier(helper).send(&note("t", "b", None)).unwrap();
        assert_eq!(
            delivery,
            Delivery::Fallback {
                helper_error:
                    "/nonexistent/Flinder.app/Contents/MacOS/flinder-notify is not installed".into()
            }
        );
    }

    #[test]
    fn a_failing_fallback_is_an_error() {
        let notifier = MacNotifier {
            helper: PathBuf::from("/nonexistent/flinder-notify"),
            fallback: PathBuf::from("false"),
        };
        assert!(notifier.notify(&note("t", "b", None)).is_err());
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
