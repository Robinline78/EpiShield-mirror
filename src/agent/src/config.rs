use std::collections::HashMap;
use std::path::PathBuf;
use std::{env, fs, io};

const DEFAULT_SERVER_URL: &str = "http://localhost:8080";
const DEFAULT_PROC_PATH: &str = "/proc";
const DEFAULT_STATE_DIR: &str = "/var/lib/epishield";

pub struct Config {
    pub server_url: String,
    pub pairing_token: Option<String>,
    pub proc_path: PathBuf,
    pub state_dir: PathBuf,
    /// Directories watched by the FIM probe. Empty: the probe is not started.
    pub watch_paths: Vec<PathBuf>,
    /// Also watch the sub-directories of `watch_paths`.
    pub watch_recursive: bool,
}

impl Config {
    /// Reads the config from the environment variables.
    /// If `env_file` exists, its values are used as a fallback:
    /// a real environment variable always wins (Docker, systemd).
    pub fn from_env(env_file: &str) -> Result<Self, String> {
        let file_vars = match fs::read_to_string(env_file) {
            Ok(content) => parse_env_file(&content).map_err(|e| format!("{env_file}: {e}"))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => HashMap::new(),
            Err(e) => return Err(format!("failed to read {env_file}: {e}")),
        };

        Self::from_sources(|key| env::var(key).ok(), &file_vars)
    }

    /// An empty variable counts as unset, so the file value is used.
    fn from_sources(
        env_lookup: impl Fn(&str) -> Option<String>,
        file_vars: &HashMap<String, String>,
    ) -> Result<Self, String> {
        Self::from_lookup(|key| {
            env_lookup(key)
                .filter(|v| !v.trim().is_empty())
                .or_else(|| file_vars.get(key).cloned())
        })
    }

    /// Builds the config from any key -> value source (environment, map in tests).
    fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        // An empty variable counts as unset (compose passes `${VAR:-}` as "").
        let get = |key: &str| {
            lookup(key)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };

        let server_url = get("EPISHIELD_SERVER_URL").unwrap_or_else(|| DEFAULT_SERVER_URL.into());
        if !server_url.starts_with("http://") && !server_url.starts_with("https://") {
            return Err(format!(
                "EPISHIELD_SERVER_URL must start with http:// or https://, got \"{server_url}\""
            ));
        }

        Ok(Config {
            server_url,
            pairing_token: get("EPISHIELD_PAIRING_TOKEN"),
            proc_path: get("EPISHIELD_PROC_PATH")
                .unwrap_or_else(|| DEFAULT_PROC_PATH.into())
                .into(),
            state_dir: get("EPISHIELD_STATE_DIR")
                .unwrap_or_else(|| DEFAULT_STATE_DIR.into())
                .into(),
            watch_paths: get("EPISHIELD_WATCH_PATHS")
                .map(|paths| parse_path_list(&paths))
                .unwrap_or_default(),
            watch_recursive: match get("EPISHIELD_WATCH_RECURSIVE") {
                Some(value) => parse_bool("EPISHIELD_WATCH_RECURSIVE", &value)?,
                None => true,
            },
        })
    }
}

/// `:`-separated list, like `PATH`. Empty items are ignored.
fn parse_path_list(value: &str) -> Vec<PathBuf> {
    value
        .split(':')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// Strict on purpose: a typo must not silently disable an option.
fn parse_bool(key: &str, value: &str) -> Result<bool, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        _ => Err(format!(
            "{key} must be true or false (or 1/0, yes/no), got \"{value}\""
        )),
    }
}

/// Parses `KEY=VALUE` lines. Ignores empty lines and `#` comments,
/// accepts an optional `export ` prefix and quotes around the value.
pub fn parse_env_file(content: &str) -> Result<HashMap<String, String>, String> {
    let mut vars = HashMap::new();

    for (i, line) in content.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| format!("line {}: expected KEY=VALUE", i + 1))?;
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
            .unwrap_or(value);
        vars.insert(key.trim().to_string(), value.to_string());
    }
    Ok(vars)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_from(pairs: &[(&str, &str)]) -> Result<Config, String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Config::from_lookup(|key| map.get(key).cloned())
    }

    #[test]
    fn defaults_when_nothing_is_set() {
        let config = config_from(&[]).unwrap();
        assert_eq!(config.server_url, DEFAULT_SERVER_URL);
        assert_eq!(config.pairing_token, None);
        assert_eq!(config.proc_path, PathBuf::from(DEFAULT_PROC_PATH));
        assert_eq!(config.state_dir, PathBuf::from(DEFAULT_STATE_DIR));
        assert!(config.watch_paths.is_empty());
        assert!(config.watch_recursive);
    }

    #[test]
    fn watch_paths_are_split_on_colons() {
        let config =
            config_from(&[("EPISHIELD_WATCH_PATHS", "/etc: /home/alice/docs::/watched:")]).unwrap();
        assert_eq!(
            config.watch_paths,
            [
                PathBuf::from("/etc"),
                PathBuf::from("/home/alice/docs"),
                PathBuf::from("/watched")
            ]
        );
    }

    #[test]
    fn watch_recursive_accepts_usual_booleans() {
        for (value, expected) in [
            ("true", true),
            ("YES", true),
            ("1", true),
            ("false", false),
            ("No", false),
            ("0", false),
        ] {
            let config = config_from(&[("EPISHIELD_WATCH_RECURSIVE", value)]).unwrap();
            assert_eq!(config.watch_recursive, expected, "{value}");
        }
    }

    #[test]
    fn invalid_watch_recursive_is_rejected() {
        assert!(config_from(&[("EPISHIELD_WATCH_RECURSIVE", "ture")]).is_err());
    }

    #[test]
    fn environment_wins_over_the_file_unless_empty() {
        let file_vars = HashMap::from([
            ("EPISHIELD_SERVER_URL".into(), "http://file:1".into()),
            ("EPISHIELD_PAIRING_TOKEN".into(), "from-file".into()),
        ]);
        let env_lookup = |key: &str| match key {
            "EPISHIELD_SERVER_URL" => Some("http://env:1".to_string()),
            "EPISHIELD_PAIRING_TOKEN" => Some(String::new()),
            _ => None,
        };

        let config = Config::from_sources(env_lookup, &file_vars).unwrap();
        assert_eq!(config.server_url, "http://env:1");
        assert_eq!(config.pairing_token.as_deref(), Some("from-file"));
    }

    #[test]
    fn spaces_around_values_are_ignored() {
        let config = config_from(&[("EPISHIELD_PAIRING_TOKEN", " token\n")]).unwrap();
        assert_eq!(config.pairing_token.as_deref(), Some("token"));
    }

    #[test]
    fn empty_token_is_none() {
        let config = config_from(&[("EPISHIELD_PAIRING_TOKEN", "")]).unwrap();
        assert_eq!(config.pairing_token, None);
    }

    #[test]
    fn values_are_read() {
        let config = config_from(&[
            ("EPISHIELD_SERVER_URL", "https://epishield.example"),
            ("EPISHIELD_PAIRING_TOKEN", "abc"),
            ("EPISHIELD_PROC_PATH", "/host/proc"),
            ("EPISHIELD_STATE_DIR", "./state"),
        ])
        .unwrap();
        assert_eq!(config.server_url, "https://epishield.example");
        assert_eq!(config.pairing_token.as_deref(), Some("abc"));
        assert_eq!(config.proc_path, PathBuf::from("/host/proc"));
        assert_eq!(config.state_dir, PathBuf::from("./state"));
    }

    #[test]
    fn invalid_server_url_is_rejected() {
        assert!(config_from(&[("EPISHIELD_SERVER_URL", "localhost:8080")]).is_err());
    }

    #[test]
    fn env_file_parsing() {
        let vars = parse_env_file(
            "# comment\n\nEPISHIELD_SERVER_URL=http://a:1\nexport EPISHIELD_PAIRING_TOKEN=\"tok\"\nEPISHIELD_STATE_DIR = './state'\n",
        )
        .unwrap();
        assert_eq!(vars["EPISHIELD_SERVER_URL"], "http://a:1");
        assert_eq!(vars["EPISHIELD_PAIRING_TOKEN"], "tok");
        assert_eq!(vars["EPISHIELD_STATE_DIR"], "./state");
    }

    #[test]
    fn env_file_bad_line_is_an_error() {
        assert!(parse_env_file("NOT_A_PAIR").is_err());
    }
}
