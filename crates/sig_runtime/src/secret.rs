//! Secrets: values that must never appear in logs, `Debug` output or a saved
//! configuration file.
//!
//! Every secret sigc reads from the environment can also be given as a file,
//! the convention used by Docker and Kubernetes secrets: `NAME_FILE` holds the
//! path of a file whose contents are the value of `NAME`. See
//! [`secret_from_env`].

use serde::{Deserialize, Deserializer};
use sig_types::{Result, SigcError};
use std::fmt;

/// What a redacted secret looks like in `Debug` output and `sigc config show`.
pub const REDACTED: &str = "[redacted]";

/// A secret string. `Debug` prints `"[redacted]"` (or `""` when it is empty),
/// it has no `Serialize` and cannot be formatted with `{}`, so the value only leaves through
/// [`Secret::expose`].
#[derive(Clone, Default)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Secret(value.into())
    }

    /// The secret value. Call this only where the value is used, never to
    /// log or print it.
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            f.write_str("\"\"")
        } else {
            write!(f, "\"{REDACTED}\"")
        }
    }
}

impl From<String> for Secret {
    fn from(value: String) -> Self {
        Secret(value)
    }
}

impl From<&str> for Secret {
    fn from(value: &str) -> Self {
        Secret(value.to_string())
    }
}

impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        String::deserialize(deserializer).map(Secret)
    }
}

/// Looks up an environment variable. [`process_env`] reads the real
/// environment; tests pass a map instead.
pub type EnvLookup<'a> = &'a dyn Fn(&str) -> Option<String>;

/// Read a variable from the process environment. Unset, empty and non-UTF-8
/// values all count as unset.
pub fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// A secret read from the environment, and the variable it came from
/// (`NAME` or `NAME_FILE`).
#[derive(Debug, Clone)]
pub struct EnvSecret {
    pub value: Secret,
    pub var: String,
}

/// Read the secret `name` from the environment: either `name` itself, or the
/// file whose path is in `name_FILE`.
///
/// - Neither set (or both empty): `Ok(None)`.
/// - Only `name`: its value.
/// - Only `name_FILE`: the file's contents with trailing newlines (`\n`,
///   `\r\n`) removed. A file that cannot be read, or is empty, is an error,
///   never a silent fallback.
/// - Both set: an error, because it is unclear which one is meant.
///
/// Error messages name the variable and the path, never the value.
pub fn secret_from_env(name: &str, env: EnvLookup) -> Result<Option<EnvSecret>> {
    let file_var = format!("{name}_FILE");
    let direct = env(name).filter(|v| !v.is_empty());
    let file = env(&file_var).filter(|v| !v.is_empty());
    match (direct, file) {
        (Some(_), Some(_)) => Err(SigcError::Runtime(format!(
            "both {name} and {file_var} are set; set only one of them"
        ))),
        (Some(value), None) => Ok(Some(EnvSecret {
            value: Secret(value),
            var: name.to_string(),
        })),
        (None, Some(path)) => {
            let text = std::fs::read_to_string(&path).map_err(|e| {
                SigcError::Runtime(format!(
                    "{file_var} is set to {path}, but that file cannot be read: {e}"
                ))
            })?;
            let value = text.trim_end_matches(['\n', '\r']);
            if value.is_empty() {
                return Err(SigcError::Runtime(format!(
                    "{file_var} is set to {path}, but that file is empty"
                )));
            }
            Ok(Some(EnvSecret {
                value: Secret(value.to_string()),
                var: file_var,
            }))
        }
        (None, None) => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const FAKE: &str = "fake-password-for-tests";

    fn lookup(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name| map.get(name).cloned()
    }

    fn write_temp(dir: &tempfile::TempDir, contents: &str) -> String {
        let path = dir.path().join("secret");
        std::fs::write(&path, contents).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn secret_env_only() {
        let env = lookup(&[("SIGC_DB_PASSWORD", FAKE)]);
        let s = secret_from_env("SIGC_DB_PASSWORD", &env).unwrap().unwrap();
        assert_eq!(s.value.expose(), FAKE);
        assert_eq!(s.var, "SIGC_DB_PASSWORD");
    }

    #[test]
    fn secret_file_only_strips_trailing_newline() {
        let dir = tempfile::tempdir().unwrap();
        for contents in [
            FAKE.to_string(),
            format!("{FAKE}\n"),
            format!("{FAKE}\r\n"),
            format!("{FAKE}\n\n"),
        ] {
            let path = write_temp(&dir, &contents);
            let env = lookup(&[("SIGC_DB_PASSWORD_FILE", &path)]);
            let s = secret_from_env("SIGC_DB_PASSWORD", &env).unwrap().unwrap();
            assert_eq!(s.value.expose(), FAKE, "{contents:?}");
            assert_eq!(s.var, "SIGC_DB_PASSWORD_FILE");
        }
    }

    #[test]
    fn secret_file_keeps_inner_and_leading_whitespace() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_temp(&dir, " fake pass\n");
        let env = lookup(&[("X_FILE", &path)]);
        let s = secret_from_env("X", &env).unwrap().unwrap();
        assert_eq!(s.value.expose(), " fake pass");
    }

    #[test]
    fn secret_both_set_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_temp(&dir, FAKE);
        let env = lookup(&[("SIGC_DB_PASSWORD", FAKE), ("SIGC_DB_PASSWORD_FILE", &path)]);
        let err = secret_from_env("SIGC_DB_PASSWORD", &env)
            .unwrap_err()
            .to_string();
        assert!(err.contains("both SIGC_DB_PASSWORD and SIGC_DB_PASSWORD_FILE"));
        assert!(!err.contains(FAKE));
    }

    #[test]
    fn secret_missing_file_is_an_error_not_a_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("does-not-exist");
        let missing = missing.to_string_lossy();
        let env = lookup(&[("PGPASSWORD_FILE", &missing)]);
        let err = secret_from_env("PGPASSWORD", &env).unwrap_err().to_string();
        assert!(err.contains("PGPASSWORD_FILE"), "{err}");
        assert!(err.contains("cannot be read"), "{err}");
    }

    #[test]
    fn secret_empty_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_temp(&dir, "\n");
        let env = lookup(&[("SLACK_WEBHOOK_URL_FILE", &path)]);
        let err = secret_from_env("SLACK_WEBHOOK_URL", &env)
            .unwrap_err()
            .to_string();
        assert!(err.contains("empty"), "{err}");
    }

    #[test]
    fn secret_unset_and_empty_are_none() {
        let env = lookup(&[]);
        assert!(secret_from_env("X", &env).unwrap().is_none());
        let env = lookup(&[("X", ""), ("X_FILE", "")]);
        assert!(secret_from_env("X", &env).unwrap().is_none());
    }

    #[test]
    fn secret_debug_is_redacted() {
        let s = Secret::new(FAKE);
        let shown = format!("{s:?} {:?}", Some(s.clone()));
        assert!(!shown.contains(FAKE), "{shown}");
        assert!(shown.contains(REDACTED));
        assert_eq!(format!("{:?}", Secret::default()), "\"\"");
    }
}
