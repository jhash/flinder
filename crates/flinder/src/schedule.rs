use std::path::{Path, PathBuf};

pub struct Agent {
    pub label: &'static str,
    args: &'static [&'static str],
    log: &'static str,
    run: Run,
}

enum Run {
    Every { seconds: u32 },
    Always,
}

pub const CHECK: Agent = Agent {
    label: "com.jhash.flinder.check",
    args: &["check"],
    log: "logs/check.log",
    run: Run::Every { seconds: 3600 },
};

pub const WEB: Agent = Agent {
    label: "com.jhash.flinder.web",
    args: &["serve"],
    log: "logs/web.log",
    run: Run::Always,
};

impl Agent {
    pub fn plist(&self, binary: &Path, home: &Path, path: &str) -> String {
        let label = self.label;
        let program: String = std::iter::once(binary.display().to_string())
            .chain(self.args.iter().map(|arg| arg.to_string()))
            .map(|arg| format!("\n      <string>{}</string>", xml_escape(&arg)))
            .collect();
        let run = match self.run {
            Run::Every { seconds } => {
                format!("<key>StartInterval</key>\n    <integer>{seconds}</integer>")
            }
            Run::Always => "<key>KeepAlive</key>\n    <true/>\n    <key>ThrottleInterval</key>\n    <integer>10</integer>".to_string(),
        };
        let home_text = xml_escape(&home.display().to_string());
        let path_text = xml_escape(path);
        let log = xml_escape(&home.join(self.log).display().to_string());
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
  <dict>
    <key>Label</key>
    <string>{label}</string>
    <key>ProgramArguments</key>
    <array>{program}
    </array>
    {run}
    <key>RunAtLoad</key>
    <true/>
    <key>StandardOutPath</key>
    <string>{log}</string>
    <key>StandardErrorPath</key>
    <string>{log}</string>
    <key>EnvironmentVariables</key>
    <dict>
      <key>FLINDER_HOME</key>
      <string>{home_text}</string>
      <key>PATH</key>
      <string>{path_text}</string>
    </dict>
  </dict>
</plist>
"#
        )
    }

    pub fn plist_path(&self, user_home: &Path) -> PathBuf {
        user_home
            .join("Library/LaunchAgents")
            .join(format!("{}.plist", self.label))
    }

    pub fn bootstrap_args(&self, uid: u32, plist: &Path) -> Vec<String> {
        vec![
            "bootstrap".into(),
            format!("gui/{uid}"),
            plist.display().to_string(),
        ]
    }

    pub fn bootout_args(&self, uid: u32) -> Vec<String> {
        vec!["bootout".into(), self.target(uid)]
    }

    pub fn print_args(&self, uid: u32) -> Vec<String> {
        vec!["print".into(), self.target(uid)]
    }

    pub fn kickstart_args(&self, uid: u32) -> Vec<String> {
        vec!["kickstart".into(), "-k".into(), self.target(uid)]
    }

    fn target(&self, uid: u32) -> String {
        format!("gui/{uid}/{}", self.label)
    }
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use quick_xml::Reader;
    use quick_xml::events::Event;

    fn sample() -> String {
        CHECK.plist(
            Path::new("/opt/bin/flinder"),
            Path::new("/Users/me/Library/Application Support/flinder"),
            "/Users/me/.local/bin:/usr/bin",
        )
    }

    #[test]
    fn plist_is_well_formed_xml() {
        let text = sample();
        assert!(text.starts_with("<?xml"));
        let mut reader = Reader::from_str(&text);
        let mut depth = 0i32;
        loop {
            match reader.read_event().unwrap() {
                Event::Start(_) => depth += 1,
                Event::End(_) => depth -= 1,
                Event::Eof => break,
                _ => {}
            }
            assert!(depth >= 0);
        }
        assert_eq!(depth, 0);
    }

    #[test]
    fn plist_carries_label_interval_and_arguments() {
        let text = sample();
        assert!(text.contains("<string>com.jhash.flinder.check</string>"));
        assert!(text.contains("<key>StartInterval</key>\n    <integer>3600</integer>"));
        assert!(text.contains("<key>RunAtLoad</key>\n    <true/>"));
        assert!(text.contains(
            "<array>\n      <string>/opt/bin/flinder</string>\n      <string>check</string>\n    </array>"
        ));
    }

    #[test]
    fn plist_points_logs_and_env_at_home() {
        let text = sample();
        let log = "/Users/me/Library/Application Support/flinder/logs/check.log";
        assert!(text.contains(&format!(
            "<key>StandardOutPath</key>\n    <string>{log}</string>"
        )));
        assert!(text.contains(&format!(
            "<key>StandardErrorPath</key>\n    <string>{log}</string>"
        )));
        assert!(text.contains("<key>FLINDER_HOME</key>"));
        assert!(
            text.contains("<key>PATH</key>\n      <string>/Users/me/.local/bin:/usr/bin</string>")
        );
    }

    #[test]
    fn plist_escapes_xml_in_paths() {
        let text = CHECK.plist(Path::new("/a&b/<flinder>"), Path::new("/h"), "/a&b");
        assert!(text.contains("/a&amp;b/&lt;flinder&gt;"));
    }

    #[test]
    fn plist_path_is_in_launch_agents() {
        assert_eq!(
            CHECK.plist_path(Path::new("/Users/me")),
            Path::new("/Users/me/Library/LaunchAgents/com.jhash.flinder.check.plist")
        );
    }

    #[test]
    fn launchctl_args() {
        assert_eq!(
            CHECK.bootstrap_args(501, Path::new("/x/y.plist")),
            vec!["bootstrap", "gui/501", "/x/y.plist"]
        );
        assert_eq!(
            CHECK.bootout_args(501),
            vec!["bootout", "gui/501/com.jhash.flinder.check"]
        );
        assert_eq!(
            CHECK.print_args(501),
            vec!["print", "gui/501/com.jhash.flinder.check"]
        );
    }

    #[test]
    fn web_agent_keeps_serve_alive_and_logs_separately() {
        let text = WEB.plist(Path::new("/opt/bin/flinder"), Path::new("/h"), "/usr/bin");
        assert!(text.contains("<string>com.jhash.flinder.web</string>"));
        assert!(text.contains(
            "<array>\n      <string>/opt/bin/flinder</string>\n      <string>serve</string>\n    </array>"
        ));
        assert!(text.contains("<key>KeepAlive</key>\n    <true/>"));
        assert!(!text.contains("StartInterval"));
        assert!(text.contains("<string>/h/logs/web.log</string>"));
        assert_eq!(
            WEB.plist_path(Path::new("/Users/me")),
            Path::new("/Users/me/Library/LaunchAgents/com.jhash.flinder.web.plist")
        );
    }

    #[test]
    fn kickstart_restarts_the_running_agent() {
        assert_eq!(
            WEB.kickstart_args(501),
            vec!["kickstart", "-k", "gui/501/com.jhash.flinder.web"]
        );
    }
}
