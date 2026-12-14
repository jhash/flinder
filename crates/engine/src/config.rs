use std::fmt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const HOME_ENV: &str = "FLINDER_HOME";
const CONFIG_FILE: &str = "config.toml";
const DB_FILE: &str = "flinder.db";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    #[serde(skip_serializing)]
    pub travelpayouts_token: Option<String>,
    pub port: u16,
    pub max_pairs: usize,
    pub prune_to: usize,
    pub explore_candidates: usize,
    pub booking_candidates: usize,
    pub top_trips: usize,
    pub claude_model: Option<String>,
    pub claude_config_dir: Option<PathBuf>,
    pub web_url: Option<String>,
    #[serde(skip_serializing)]
    pub mcp_token: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            travelpayouts_token: None,
            port: 3210,
            max_pairs: 60,
            prune_to: 12,
            explore_candidates: 15,
            booking_candidates: 4,
            top_trips: 5,
            claude_model: None,
            claude_config_dir: None,
            web_url: None,
            mcp_token: None,
        }
    }
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field(
                "travelpayouts_token",
                &self.travelpayouts_token.as_ref().map(|_| "<redacted>"),
            )
            .field("port", &self.port)
            .field("max_pairs", &self.max_pairs)
            .field("prune_to", &self.prune_to)
            .field("explore_candidates", &self.explore_candidates)
            .field("booking_candidates", &self.booking_candidates)
            .field("top_trips", &self.top_trips)
            .field("claude_model", &self.claude_model)
            .field("claude_config_dir", &self.claude_config_dir)
            .field("web_url", &self.web_url)
            .field("mcp_token", &self.mcp_token.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

impl Config {
    pub fn home_dir() -> PathBuf {
        if let Some(home) = std::env::var_os(HOME_ENV) {
            return PathBuf::from(home);
        }
        std::env::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Library/Application Support/flinder")
    }

    pub fn db_path() -> PathBuf {
        Self::home_dir().join(DB_FILE)
    }

    pub fn public_url(&self) -> String {
        match &self.web_url {
            Some(url) => url.trim_end_matches('/').to_string(),
            None => format!("http://127.0.0.1:{}", self.port),
        }
    }

    pub fn path() -> PathBuf {
        Self::home_dir().join(CONFIG_FILE)
    }

    pub fn load() -> anyhow::Result<Self> {
        Self::load_from(&Self::path())
    }

    pub fn load_from(path: &Path) -> anyhow::Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        warn_if_loose_permissions(path);
        let text = std::fs::read_to_string(path)?;
        Ok(toml::from_str(&text)?)
    }

    pub fn save_mcp_token(path: &Path, token: &str) -> anyhow::Result<()> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error.into()),
        };
        let mut document: toml_edit::DocumentMut = text.parse()?;
        document["mcp_token"] = toml_edit::value(token);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        write_private(path, &document.to_string())
    }
}

fn write_private(path: &Path, text: &str) -> anyhow::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.write_all(text.as_bytes())?;
    Ok(())
}

fn warn_if_loose_permissions(path: &Path) {
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    let mode = meta.permissions().mode() & 0o777;
    if mode != 0o600 {
        tracing::warn!(path = %path.display(), mode = format!("{mode:o}"), "config file should be mode 0600");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str, body: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("flinder-config-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(CONFIG_FILE);
        std::fs::write(&path, body).unwrap();
        path
    }

    #[test]
    fn missing_file_yields_defaults() {
        let config = Config::load_from(Path::new("/nonexistent/flinder/config.toml")).unwrap();
        assert_eq!(config, Config::default());
        assert_eq!(config.port, 3210);
        assert_eq!(config.max_pairs, 60);
        assert_eq!(config.prune_to, 12);
        assert_eq!(config.explore_candidates, 15);
        assert_eq!(config.booking_candidates, 4);
        assert_eq!(config.top_trips, 5);
    }

    #[test]
    fn partial_file_overrides_only_named_fields() {
        let path = temp_file("partial", "travelpayouts_token = \"abc\"\nport = 4000\n");
        let config = Config::load_from(&path).unwrap();
        assert_eq!(config.travelpayouts_token.as_deref(), Some("abc"));
        assert_eq!(config.port, 4000);
        assert_eq!(config.max_pairs, 60);
    }

    #[test]
    fn claude_model_defaults_to_none_and_reads_from_file() {
        assert_eq!(Config::default().claude_model, None);
        let path = temp_file("model", "claude_model = \"sonnet\"\n");
        let config = Config::load_from(&path).unwrap();
        assert_eq!(config.claude_model.as_deref(), Some("sonnet"));
    }

    #[test]
    fn claude_config_dir_defaults_to_none_and_reads_from_file() {
        assert_eq!(Config::default().claude_config_dir, None);
        let path = temp_file(
            "claude-dir",
            "claude_config_dir = \"/Users/me/.claude-personal\"\n",
        );
        let config = Config::load_from(&path).unwrap();
        assert_eq!(
            config.claude_config_dir.as_deref(),
            Some(Path::new("/Users/me/.claude-personal"))
        );
    }

    #[test]
    fn public_url_follows_the_port_unless_web_url_is_set() {
        let local = Config {
            port: 4000,
            ..Config::default()
        };
        assert_eq!(Config::default().public_url(), "http://127.0.0.1:3210");
        assert_eq!(local.public_url(), "http://127.0.0.1:4000");
        let path = temp_file(
            "web-url",
            "web_url = \"https://flinder.example.ts.net:8447/\"\n",
        );
        let config = Config::load_from(&path).unwrap();
        assert_eq!(config.public_url(), "https://flinder.example.ts.net:8447");
    }

    #[test]
    fn mcp_token_is_saved_without_disturbing_other_settings() {
        let path = temp_file(
            "mcp-token",
            "# my settings\nport = 4000\nmcp_token = \"old\"\n",
        );
        Config::save_mcp_token(&path, "fresh-token").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# my settings"));
        let config = Config::load_from(&path).unwrap();
        assert_eq!(config.port, 4000);
        assert_eq!(config.mcp_token.as_deref(), Some("fresh-token"));
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn mcp_token_creates_the_config_file_when_missing() {
        let dir = std::env::temp_dir().join(format!("flinder-config-{}-new", std::process::id()));
        let path = dir.join(CONFIG_FILE);
        let _ = std::fs::remove_file(&path);
        Config::save_mcp_token(&path, "abc").unwrap();
        assert_eq!(
            Config::load_from(&path).unwrap().mcp_token.as_deref(),
            Some("abc")
        );
    }

    #[test]
    fn invalid_toml_is_an_error() {
        let path = temp_file("invalid", "port = \"nope\"");
        assert!(Config::load_from(&path).is_err());
    }

    #[test]
    fn debug_redacts_token() {
        let config = Config {
            travelpayouts_token: Some("super-secret".into()),
            mcp_token: Some("mcp-secret".into()),
            ..Config::default()
        };
        let shown = format!("{config:?}");
        assert!(!shown.contains("super-secret"));
        assert!(!shown.contains("mcp-secret"));
        assert!(shown.contains("<redacted>"));
    }
}
