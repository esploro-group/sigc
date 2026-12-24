//! Unified configuration system for sigc runtime
//!
//! Provides a single configuration structure for all runtime components.
//!
//! # Where configuration comes from
//!
//! [`RuntimeConfig::resolve`] reads one TOML file, the first of:
//!
//! 1. the path given to `sigc --config`,
//! 2. the path in `SIGC_CONFIG`,
//! 3. `./sigc.toml`,
//! 4. `<config dir>/sigc/config.toml` (`~/.config/sigc/config.toml` on Linux),
//!
//! and then applies environment variables on top (see [`ENV_OVERRIDES`]).
//! A path given by `--config` or `SIGC_CONFIG` must exist.
//!
//! # Secrets
//!
//! `database.password` and `alerts.slack_webhook` are [`Secret`]s: they
//! never appear in `Debug` output, are never written by
//! [`RuntimeConfig::save`], and each can be given as a file through a
//! `*_FILE` variable (see [`crate::secret::secret_from_env`]).
//!
//! # Postgres
//!
//! The one place Postgres credentials come from is `[database]` plus the
//! `SIGC_DB_*` variables. The standard libpq variables (`PGHOST`, `PGPORT`,
//! `PGDATABASE`, `PGUSER`, `PGPASSWORD`) are accepted as aliases: each is
//! used only when its `SIGC_DB_*` counterpart is unset.

use crate::secret::{process_env, secret_from_env, EnvLookup, Secret, REDACTED};
use serde::{Deserialize, Serialize};
use sig_types::{Result, SigcError};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Environment variable that names the configuration file.
pub const CONFIG_ENV: &str = "SIGC_CONFIG";

/// The environment variables that override configuration keys, in the order
/// they are tried: `(key, variables, is_secret)`. The first variable that is
/// set wins. Secret variables also accept `<NAME>_FILE`.
pub const ENV_OVERRIDES: &[(&str, &[&str], bool)] = &[
    ("database.host", &["SIGC_DB_HOST", "PGHOST"], false),
    ("database.port", &["SIGC_DB_PORT", "PGPORT"], false),
    ("database.database", &["SIGC_DB_NAME", "PGDATABASE"], false),
    ("database.user", &["SIGC_DB_USER", "PGUSER"], false),
    (
        "database.password",
        &["SIGC_DB_PASSWORD", "PGPASSWORD"],
        true,
    ),
    ("execution.num_threads", &["SIGC_THREADS"], false),
    ("alerts.slack_webhook", &["SLACK_WEBHOOK_URL"], true),
    ("logging.level", &["SIGC_LOG_LEVEL"], false),
    ("logging.audit_path", &["SIGC_AUDIT_LOG"], false),
    ("cache.directory", &["SIGC_CACHE_DIR"], false),
];

/// Configuration keys whose values are secrets.
const SECRET_KEYS: &[&str] = &["database.password", "alerts.slack_webhook"];

/// Main runtime configuration
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RuntimeConfig {
    /// Database configuration
    pub database: DatabaseConfig,

    /// Execution configuration
    pub execution: ExecutionConfig,

    /// Data configuration
    pub data: DataConfig,

    /// Alerting configuration
    pub alerts: AlertConfig,

    /// Logging configuration
    pub logging: LoggingConfig,

    /// Cache configuration
    pub cache: CacheConfig,
}

/// Where a configuration value came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigSource {
    /// Built-in default.
    Default,
    /// The configuration file.
    File(PathBuf),
    /// An environment variable (for secrets, possibly `<NAME>_FILE`).
    Env(String),
}

impl ConfigSource {
    /// A short description: `default`, `file <path>` or `env <VARIABLE>`.
    pub fn describe(&self) -> String {
        match self {
            ConfigSource::Default => "default".to_string(),
            ConfigSource::File(p) => format!("file {}", p.to_string_lossy()),
            ConfigSource::Env(v) => format!("env {v}"),
        }
    }
}

/// A resolved configuration and where each value came from.
#[derive(Debug, Clone)]
pub struct LoadedConfig {
    pub config: RuntimeConfig,
    /// The configuration file that was read, if any.
    pub file: Option<PathBuf>,
    /// Dotted keys present in the file.
    file_keys: BTreeSet<String>,
    /// Dotted keys set from the environment, and the variable used.
    env_keys: BTreeMap<String, String>,
}

impl LoadedConfig {
    /// Where the value of a dotted key (such as `database.host`) came from.
    pub fn source(&self, key: &str) -> ConfigSource {
        if let Some(var) = self.env_keys.get(key) {
            ConfigSource::Env(var.clone())
        } else if let (Some(file), true) = (&self.file, self.file_keys.contains(key)) {
            ConfigSource::File(file.clone())
        } else {
            ConfigSource::Default
        }
    }

    /// Every configuration key with its value rendered as TOML and its
    /// source, sorted by key. Secrets are shown as `"[redacted]"` when set.
    pub fn entries(&self) -> Result<Vec<(String, String, ConfigSource)>> {
        let value = toml::Value::try_from(&self.config)
            .map_err(|e| SigcError::Runtime(format!("Failed to serialize config: {}", e)))?;
        let mut leaves = BTreeMap::new();
        flatten("", &value, &mut leaves);
        for key in SECRET_KEYS {
            let set = match *key {
                "database.password" => !self.config.database.password.is_empty(),
                "alerts.slack_webhook" => self.config.alerts.slack_webhook.is_some(),
                _ => false,
            };
            let shown = if set {
                format!("\"{REDACTED}\"")
            } else {
                "\"\"".to_string()
            };
            leaves.insert(key.to_string(), shown);
        }
        Ok(leaves
            .into_iter()
            .map(|(k, v)| {
                let source = self.source(&k);
                (k, v, source)
            })
            .collect())
    }
}

/// Collect the leaves of a TOML value as `dotted.key -> rendered value`.
fn flatten(prefix: &str, value: &toml::Value, out: &mut BTreeMap<String, String>) {
    match value {
        toml::Value::Table(t) => {
            for (k, v) in t {
                let key = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                flatten(&key, v, out);
            }
        }
        other => {
            out.insert(prefix.to_string(), other.to_string());
        }
    }
}

/// The default configuration files, in the order they are tried.
pub fn default_config_paths() -> Vec<PathBuf> {
    let mut paths = vec![PathBuf::from("sigc.toml")];
    if let Some(dir) = dirs::config_dir() {
        paths.push(dir.join("sigc").join("config.toml"));
    }
    paths
}

impl RuntimeConfig {
    /// Load configuration from a TOML file
    pub fn from_file<P: AsRef<Path>>(path: P) -> Result<Self> {
        Self::read_file(path.as_ref()).map(|(config, _)| config)
    }

    /// Read and parse a TOML file, also returning the dotted keys it sets.
    fn read_file(path: &Path) -> Result<(Self, BTreeSet<String>)> {
        let content = std::fs::read_to_string(path).map_err(|e| {
            SigcError::Runtime(format!(
                "Failed to read config {}: {}",
                path.to_string_lossy(),
                e
            ))
        })?;
        let parse_err = |e: toml::de::Error| {
            SigcError::Runtime(format!(
                "Failed to parse config {}: {}",
                path.to_string_lossy(),
                e
            ))
        };
        let value: toml::Value = toml::from_str(&content).map_err(parse_err)?;
        let config: Self = toml::from_str(&content).map_err(parse_err)?;
        let mut leaves = BTreeMap::new();
        flatten("", &value, &mut leaves);
        Ok((config, leaves.into_keys().collect()))
    }

    /// Resolve the configuration the way the `sigc` CLI does: the file given
    /// as `explicit` (`--config`), else `SIGC_CONFIG`, else the first of
    /// [`default_config_paths`] that exists, then environment overrides.
    pub fn resolve(explicit: Option<&Path>) -> Result<LoadedConfig> {
        Self::resolve_with(explicit, &process_env, &default_config_paths())
    }

    /// [`RuntimeConfig::resolve`] with the environment and default paths
    /// given explicitly.
    pub fn resolve_with(
        explicit: Option<&Path>,
        env: EnvLookup,
        default_paths: &[PathBuf],
    ) -> Result<LoadedConfig> {
        let file = match explicit {
            Some(p) => Some(p.to_path_buf()),
            None => match env(CONFIG_ENV).filter(|v| !v.is_empty()) {
                Some(p) => Some(PathBuf::from(p)),
                None => default_paths.iter().find(|p| p.is_file()).cloned(),
            },
        };
        let (mut config, file_keys) = match &file {
            Some(path) => Self::read_file(path)?,
            None => (Self::default(), BTreeSet::new()),
        };
        let env_keys = config.apply_env(env)?;
        Ok(LoadedConfig {
            config,
            file,
            file_keys,
            env_keys,
        })
    }

    /// Load from `SIGC_CONFIG` or the default locations, with environment
    /// overrides applied.
    pub fn load() -> Result<Self> {
        Self::resolve(None).map(|l| l.config)
    }

    /// The defaults with environment overrides applied.
    pub fn from_env() -> Result<Self> {
        Self::default().with_env()
    }

    /// Apply environment overrides on top of this configuration (env takes
    /// precedence).
    pub fn with_env(mut self) -> Result<Self> {
        self.apply_env(&process_env)?;
        Ok(self)
    }

    /// Apply every variable in [`ENV_OVERRIDES`] that is set. Returns the
    /// keys that were set and the variable each came from. A value that does
    /// not parse, or a secret file that cannot be read, is an error.
    pub fn apply_env(&mut self, env: EnvLookup) -> Result<BTreeMap<String, String>> {
        let mut set = BTreeMap::new();
        for (key, vars, secret) in ENV_OVERRIDES {
            if *secret {
                let mut found = None;
                for var in *vars {
                    if let Some(s) = secret_from_env(var, env)? {
                        found = Some(s);
                        break;
                    }
                }
                let Some(s) = found else { continue };
                match *key {
                    "database.password" => self.database.password = s.value,
                    "alerts.slack_webhook" => self.alerts.slack_webhook = Some(s.value),
                    _ => unreachable!("unknown secret key {key}"),
                }
                set.insert(key.to_string(), s.var);
                continue;
            }
            let Some((var, value)) = vars
                .iter()
                .find_map(|v| env(v).filter(|x| !x.is_empty()).map(|x| (*v, x)))
            else {
                continue;
            };
            let bad = |what: &str| SigcError::Runtime(format!("{var}={value:?} is not {what}"));
            match *key {
                "database.host" => self.database.host = value.clone(),
                "database.port" => {
                    self.database.port = value.parse().map_err(|_| bad("a port number"))?
                }
                "database.database" => self.database.database = value.clone(),
                "database.user" => self.database.user = value.clone(),
                "execution.num_threads" => {
                    self.execution.num_threads =
                        value.parse().map_err(|_| bad("a number of threads"))?
                }
                "logging.level" => self.logging.level = value.clone(),
                "logging.audit_path" => self.logging.audit_path = Some(value.clone()),
                "cache.directory" => self.cache.directory = PathBuf::from(&value),
                _ => unreachable!("unknown key {key}"),
            }
            set.insert(key.to_string(), var.to_string());
        }
        Ok(set)
    }

    /// Save configuration to a TOML file. Secrets are not written: give them
    /// through the environment or a `*_FILE` variable instead.
    pub fn save<P: AsRef<Path>>(&self, path: P) -> Result<()> {
        let content = toml::to_string_pretty(self)
            .map_err(|e| SigcError::Runtime(format!("Failed to serialize config: {}", e)))?;

        std::fs::write(path.as_ref(), content)
            .map_err(|e| SigcError::Runtime(format!("Failed to write config: {}", e)))
    }
}

/// Database configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabaseConfig {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    /// Never serialized and redacted in `Debug`.
    #[serde(skip_serializing)]
    pub password: Secret,
    pub max_connections: u32,
    pub min_connections: u32,
    #[serde(with = "humantime_serde")]
    pub connect_timeout: Duration,
    #[serde(with = "humantime_serde")]
    pub query_timeout: Duration,
}

impl DatabaseConfig {
    /// Postgres settings from the environment only (`SIGC_DB_*`, or the
    /// `PG*` aliases), on top of the defaults. `Ok(None)` when no host is set
    /// (neither `SIGC_DB_HOST` nor `PGHOST`).
    pub fn from_env() -> Result<Option<Self>> {
        Self::from_env_with(&process_env)
    }

    /// [`DatabaseConfig::from_env`] with the environment given explicitly.
    pub fn from_env_with(env: EnvLookup) -> Result<Option<Self>> {
        let mut config = RuntimeConfig::default();
        let set = config.apply_env(env)?;
        Ok(set.contains_key("database.host").then_some(config.database))
    }
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        DatabaseConfig {
            host: "localhost".to_string(),
            port: 5432,
            database: "sigc".to_string(),
            user: "postgres".to_string(),
            password: Secret::default(),
            max_connections: 10,
            min_connections: 1,
            connect_timeout: Duration::from_secs(30),
            query_timeout: Duration::from_secs(300),
        }
    }
}

/// Execution configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ExecutionConfig {
    /// Number of threads (0 = auto)
    pub num_threads: usize,
    /// Chunk size for parallel processing
    pub chunk_size: usize,
    /// Use SIMD optimizations
    pub use_simd: bool,
    /// Minimum data size for SIMD
    pub simd_threshold: usize,
}

impl Default for ExecutionConfig {
    fn default() -> Self {
        ExecutionConfig {
            num_threads: 0,
            chunk_size: 100,
            use_simd: true,
            simd_threshold: 64,
        }
    }
}

/// Data configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DataConfig {
    /// Default data directory
    pub data_dir: PathBuf,
    /// Date column name
    pub date_column: String,
    /// Price columns
    pub price_columns: Vec<String>,
    /// Volume column
    pub volume_column: String,
    /// Adjust for corporate actions
    pub adjust_corporate_actions: bool,
    /// Validate data quality
    pub validate_quality: bool,
    /// Maximum missing data percentage
    pub max_missing_pct: f64,
}

impl Default for DataConfig {
    fn default() -> Self {
        DataConfig {
            data_dir: PathBuf::from("data"),
            date_column: "date".to_string(),
            price_columns: vec![
                "open".to_string(),
                "high".to_string(),
                "low".to_string(),
                "close".to_string(),
            ],
            volume_column: "volume".to_string(),
            adjust_corporate_actions: true,
            validate_quality: true,
            max_missing_pct: 5.0,
        }
    }
}

/// Alert configuration
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AlertConfig {
    /// Slack webhook URL. A secret: never serialized and redacted in `Debug`.
    #[serde(skip_serializing)]
    pub slack_webhook: Option<Secret>,
    /// Slack channel
    pub slack_channel: Option<String>,
    /// Email server
    pub email_server: Option<String>,
    /// Email recipients
    pub email_recipients: Vec<String>,
    /// Alert on backtest complete
    pub on_backtest_complete: bool,
    /// Alert on errors
    pub on_error: bool,
}

/// Logging configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LoggingConfig {
    /// Log level
    pub level: String,
    /// Log file path
    pub file: Option<String>,
    /// Audit log path
    pub audit_path: Option<String>,
    /// Enable JSON logging
    pub json: bool,
}

impl Default for LoggingConfig {
    fn default() -> Self {
        LoggingConfig {
            level: "info".to_string(),
            file: None,
            audit_path: None,
            json: false,
        }
    }
}

/// Cache configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CacheConfig {
    /// Cache directory
    pub directory: PathBuf,
    /// Enable caching
    pub enabled: bool,
    /// Maximum cache size in MB
    pub max_size_mb: u64,
    /// Cache TTL in seconds
    pub ttl_seconds: u64,
}

impl Default for CacheConfig {
    fn default() -> Self {
        CacheConfig {
            directory: dirs::cache_dir()
                .map(|p| p.join("sigc"))
                .unwrap_or_else(|| PathBuf::from(".cache/sigc")),
            enabled: true,
            max_size_mb: 1024,
            ttl_seconds: 86400,
        }
    }
}

/// Backtest-specific configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BacktestConfig {
    /// Initial capital
    pub initial_capital: f64,
    /// Trading costs in basis points
    pub cost_bps: f64,
    /// Slippage in basis points
    pub slippage_bps: f64,
    /// Rebalance frequency
    pub rebalance_frequency: String,
    /// Use leverage
    pub allow_leverage: bool,
    /// Maximum leverage
    pub max_leverage: f64,
}

impl Default for BacktestConfig {
    fn default() -> Self {
        BacktestConfig {
            initial_capital: 1_000_000.0,
            cost_bps: 5.0,
            slippage_bps: 5.0,
            rebalance_frequency: "daily".to_string(),
            allow_leverage: false,
            max_leverage: 1.0,
        }
    }
}

/// Strategy parameters
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StrategyParams {
    /// Named parameters
    pub params: HashMap<String, f64>,
}

impl StrategyParams {
    pub fn new() -> Self {
        StrategyParams {
            params: HashMap::new(),
        }
    }

    pub fn set(&mut self, name: &str, value: f64) -> &mut Self {
        self.params.insert(name.to_string(), value);
        self
    }

    pub fn get(&self, name: &str) -> Option<f64> {
        self.params.get(name).copied()
    }

    pub fn get_or(&self, name: &str, default: f64) -> f64 {
        self.params.get(name).copied().unwrap_or(default)
    }
}

// Helper module for duration serialization
mod humantime_serde {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::time::Duration;

    pub fn serialize<S>(duration: &Duration, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let s = format!("{}s", duration.as_secs());
        serializer.serialize_str(&s)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Duration, D::Error>
    where
        D: Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        // Parse "30s", "5m", etc.
        let s = s.trim();
        if let Some(secs) = s.strip_suffix('s') {
            let n: u64 = secs.parse().map_err(serde::de::Error::custom)?;
            Ok(Duration::from_secs(n))
        } else if let Some(mins) = s.strip_suffix('m') {
            let n: u64 = mins.parse().map_err(serde::de::Error::custom)?;
            Ok(Duration::from_secs(n * 60))
        } else if let Some(hours) = s.strip_suffix('h') {
            let n: u64 = hours.parse().map_err(serde::de::Error::custom)?;
            Ok(Duration::from_secs(n * 3600))
        } else {
            // Assume seconds
            let n: u64 = s.parse().map_err(serde::de::Error::custom)?;
            Ok(Duration::from_secs(n))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAKE_PASSWORD: &str = "fake-db-password-for-tests";
    const FAKE_WEBHOOK: &str = "https://hooks.example.invalid/fake-webhook-for-tests";

    fn lookup(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name| map.get(name).cloned()
    }

    fn write(dir: &tempfile::TempDir, name: &str, contents: &str) -> PathBuf {
        let path = dir.path().join(name);
        std::fs::write(&path, contents).unwrap();
        path
    }

    #[test]
    fn test_default_config() {
        let config = RuntimeConfig::default();
        assert_eq!(config.database.port, 5432);
        assert_eq!(config.execution.chunk_size, 100);
        assert!(config.cache.enabled);
    }

    #[test]
    fn test_strategy_params() {
        let mut params = StrategyParams::new();
        params.set("window", 20.0).set("threshold", 0.5);

        assert_eq!(params.get("window"), Some(20.0));
        assert_eq!(params.get_or("missing", 10.0), 10.0);
    }

    #[test]
    fn test_config_serialization() {
        let config = RuntimeConfig::default();
        let toml = toml::to_string(&config).unwrap();
        assert!(toml.contains("[database]"));
        assert!(toml.contains("[execution]"));
    }

    #[test]
    fn config_env_overrides_defaults() {
        let env = lookup(&[("SIGC_LOG_LEVEL", "debug"), ("SIGC_THREADS", "3")]);
        let loaded = RuntimeConfig::resolve_with(None, &env, &[]).unwrap();
        assert_eq!(loaded.config.logging.level, "debug");
        assert_eq!(loaded.config.execution.num_threads, 3);
        assert_eq!(
            loaded.source("logging.level"),
            ConfigSource::Env("SIGC_LOG_LEVEL".into())
        );
        assert_eq!(loaded.source("database.host"), ConfigSource::Default);
        assert!(loaded.file.is_none());
    }

    #[test]
    fn config_partial_tables_parse() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(&dir, "c.toml", "[database]\nhost = \"db.internal\"\n");
        let config = RuntimeConfig::from_file(&path).unwrap();
        assert_eq!(config.database.host, "db.internal");
        assert_eq!(config.database.port, 5432);
    }

    #[test]
    fn config_precedence_explicit_then_env_var_then_default_paths() {
        let dir = tempfile::tempdir().unwrap();
        let explicit = write(&dir, "explicit.toml", "[logging]\nlevel = \"error\"\n");
        let from_env = write(&dir, "env.toml", "[logging]\nlevel = \"warn\"\n");
        let default = write(&dir, "default.toml", "[logging]\nlevel = \"trace\"\n");
        let missing = dir.path().join("missing.toml");
        let defaults = vec![missing.clone(), default.clone()];
        let env_path = from_env.to_string_lossy().into_owned();
        let env = lookup(&[("SIGC_CONFIG", &env_path)]);

        // --config wins over SIGC_CONFIG.
        let l = RuntimeConfig::resolve_with(Some(&explicit), &env, &defaults).unwrap();
        assert_eq!(l.config.logging.level, "error");
        assert_eq!(l.file.as_deref(), Some(explicit.as_path()));
        assert_eq!(l.source("logging.level"), ConfigSource::File(explicit));

        // SIGC_CONFIG wins over the default paths.
        let l = RuntimeConfig::resolve_with(None, &env, &defaults).unwrap();
        assert_eq!(l.config.logging.level, "warn");

        // The first default path that exists is used.
        let l = RuntimeConfig::resolve_with(None, &lookup(&[]), &defaults).unwrap();
        assert_eq!(l.config.logging.level, "trace");
        assert_eq!(l.file.as_deref(), Some(default.as_path()));

        // Nothing found: defaults.
        let l = RuntimeConfig::resolve_with(None, &lookup(&[]), &[missing]).unwrap();
        assert_eq!(l.config.logging.level, "info");
        assert!(l.file.is_none());
    }

    #[test]
    fn config_env_overrides_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(
            &dir,
            "c.toml",
            "[database]\nhost = \"from-file\"\nport = 6000\n",
        );
        let env = lookup(&[("SIGC_DB_HOST", "from-env")]);
        let l = RuntimeConfig::resolve_with(Some(&path), &env, &[]).unwrap();
        assert_eq!(l.config.database.host, "from-env");
        assert_eq!(l.config.database.port, 6000);
        assert_eq!(
            l.source("database.host"),
            ConfigSource::Env("SIGC_DB_HOST".into())
        );
        assert_eq!(l.source("database.port"), ConfigSource::File(path));
        assert_eq!(l.source("database.user"), ConfigSource::Default);
    }

    #[test]
    fn config_named_file_must_exist() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope.toml");
        assert!(RuntimeConfig::resolve_with(Some(&missing), &lookup(&[]), &[]).is_err());
        let m = missing.to_string_lossy().into_owned();
        assert!(RuntimeConfig::resolve_with(None, &lookup(&[("SIGC_CONFIG", &m)]), &[]).is_err());
    }

    #[test]
    fn config_bad_number_is_an_error() {
        let env = lookup(&[("SIGC_DB_PORT", "not-a-port")]);
        let err = RuntimeConfig::resolve_with(None, &env, &[])
            .unwrap_err()
            .to_string();
        assert!(err.contains("SIGC_DB_PORT"), "{err}");
    }

    #[test]
    fn config_password_from_file_and_env() {
        let dir = tempfile::tempdir().unwrap();
        let file = write(&dir, "pw", &format!("{FAKE_PASSWORD}\n"));
        let file = file.to_string_lossy().into_owned();

        // File only.
        let env = lookup(&[("SIGC_DB_PASSWORD_FILE", &file)]);
        let l = RuntimeConfig::resolve_with(None, &env, &[]).unwrap();
        assert_eq!(l.config.database.password.expose(), FAKE_PASSWORD);
        assert_eq!(
            l.source("database.password"),
            ConfigSource::Env("SIGC_DB_PASSWORD_FILE".into())
        );

        // Env only.
        let env = lookup(&[("SIGC_DB_PASSWORD", FAKE_PASSWORD)]);
        let l = RuntimeConfig::resolve_with(None, &env, &[]).unwrap();
        assert_eq!(l.config.database.password.expose(), FAKE_PASSWORD);

        // Both: error.
        let env = lookup(&[
            ("SIGC_DB_PASSWORD", FAKE_PASSWORD),
            ("SIGC_DB_PASSWORD_FILE", &file),
        ]);
        assert!(RuntimeConfig::resolve_with(None, &env, &[]).is_err());

        // Missing file: error, even though PGPASSWORD is set.
        let missing = dir.path().join("missing").to_string_lossy().into_owned();
        let env = lookup(&[
            ("SIGC_DB_PASSWORD_FILE", &missing),
            ("PGPASSWORD", FAKE_PASSWORD),
        ]);
        assert!(RuntimeConfig::resolve_with(None, &env, &[]).is_err());
    }

    #[test]
    fn config_pg_variables_are_aliases() {
        let dir = tempfile::tempdir().unwrap();
        let file = write(&dir, "pw", FAKE_PASSWORD);
        let file = file.to_string_lossy().into_owned();
        let env = lookup(&[
            ("PGHOST", "pg-host"),
            ("PGPORT", "6543"),
            ("PGPASSWORD_FILE", &file),
        ]);
        let db = DatabaseConfig::from_env_with(&env).unwrap().unwrap();
        assert_eq!(db.host, "pg-host");
        assert_eq!(db.port, 6543);
        assert_eq!(db.password.expose(), FAKE_PASSWORD);

        // SIGC_DB_* wins over PG*.
        let env = lookup(&[
            ("PGHOST", "pg-host"),
            ("SIGC_DB_HOST", "sigc-host"),
            ("PGPASSWORD", "fake-pg-password"),
            ("SIGC_DB_PASSWORD", FAKE_PASSWORD),
        ]);
        let db = DatabaseConfig::from_env_with(&env).unwrap().unwrap();
        assert_eq!(db.host, "sigc-host");
        assert_eq!(db.password.expose(), FAKE_PASSWORD);

        // No host: no database configured from the environment.
        let env = lookup(&[("PGPASSWORD", FAKE_PASSWORD)]);
        assert!(DatabaseConfig::from_env_with(&env).unwrap().is_none());
    }

    #[test]
    fn config_secrets_never_printed() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(
            &dir,
            "c.toml",
            &format!("[database]\npassword = \"{FAKE_PASSWORD}\"\n"),
        );
        let env = lookup(&[("SLACK_WEBHOOK_URL", FAKE_WEBHOOK)]);
        let l = RuntimeConfig::resolve_with(Some(&path), &env, &[]).unwrap();
        assert_eq!(l.config.database.password.expose(), FAKE_PASSWORD);
        assert_eq!(
            l.config.alerts.slack_webhook.as_ref().unwrap().expose(),
            FAKE_WEBHOOK
        );

        let debug = format!("{:?} {:#?} {:?}", l.config, l.config, l);
        let toml = toml::to_string(&l.config).unwrap();
        let entries = format!("{:?}", l.entries().unwrap());
        for shown in [&debug, &toml, &entries] {
            assert!(!shown.contains(FAKE_PASSWORD), "{shown}");
            assert!(!shown.contains(FAKE_WEBHOOK), "{shown}");
        }
        assert!(debug.contains(REDACTED));
        assert!(entries.contains(REDACTED));

        let saved = dir.path().join("saved.toml");
        l.config.save(&saved).unwrap();
        let saved = std::fs::read_to_string(saved).unwrap();
        assert!(!saved.contains(FAKE_PASSWORD), "{saved}");
    }

    #[test]
    fn config_entries_list_sources() {
        let env = lookup(&[("SIGC_CACHE_DIR", "/tmp/sigc-cache-test")]);
        let l = RuntimeConfig::resolve_with(None, &env, &[]).unwrap();
        let entries = l.entries().unwrap();
        let cache = entries
            .iter()
            .find(|(k, _, _)| k == "cache.directory")
            .unwrap();
        assert_eq!(cache.1, "\"/tmp/sigc-cache-test\"");
        assert_eq!(cache.2, ConfigSource::Env("SIGC_CACHE_DIR".into()));
        let pw = entries
            .iter()
            .find(|(k, _, _)| k == "database.password")
            .unwrap();
        assert_eq!(pw.1, "\"\"");
    }
}
