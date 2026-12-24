//! Access control for `sigc daemon`: bearer tokens with scopes, the
//! loopback-only rule for unauthenticated daemons, and the data allow-list
//! that `Run` requests are checked against.

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};
use subtle::ConstantTimeEq;

/// Shortest plain-text token accepted in a token file.
pub const MIN_TOKEN_LEN: usize = 16;

/// What a token may do. `Admin` implies the others; `Run` implies `Compile`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Compile,
    Run,
    Admin,
}

impl Scope {
    fn parse(s: &str) -> Result<Self> {
        match s.trim() {
            "compile" => Ok(Scope::Compile),
            "run" => Ok(Scope::Run),
            "admin" => Ok(Scope::Admin),
            other => bail!("unknown scope '{other}' (expected compile, run or admin)"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Compile => "compile",
            Scope::Run => "run",
            Scope::Admin => "admin",
        }
    }
}

struct TokenEntry {
    hash: [u8; 32],
    scopes: Vec<Scope>,
}

impl TokenEntry {
    fn grants(&self, needed: Scope) -> bool {
        self.scopes.iter().any(|&s| {
            s == needed || s == Scope::Admin || (s == Scope::Run && needed == Scope::Compile)
        })
    }
}

/// Why a request was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum AuthError {
    MissingToken,
    InvalidToken,
    MissingScope(Scope),
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AuthError::MissingToken => write!(f, "unauthorised: this daemon requires a token"),
            AuthError::InvalidToken => write!(f, "unauthorised: invalid token"),
            AuthError::MissingScope(s) => {
                write!(f, "forbidden: token lacks the '{}' scope", s.as_str())
            }
        }
    }
}

/// Tokens the daemon accepts. Only SHA-256 hashes are kept in memory.
pub struct TokenStore {
    entries: Vec<TokenEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TomlTokens {
    #[serde(default)]
    token: Vec<TomlToken>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TomlToken {
    /// Plain-text token.
    token: Option<String>,
    /// Hex SHA-256 of the token, so the plain text need not be on disk.
    sha256: Option<String>,
    scopes: Vec<String>,
}

fn sha256(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

fn parse_hex_hash(s: &str) -> Result<[u8; 32]> {
    let s = s.trim();
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("sha256 must be 64 hex characters");
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&s[2 * i..2 * i + 2], 16)?;
    }
    Ok(out)
}

fn plain_token_hash(token: &str) -> Result<[u8; 32]> {
    if token.chars().count() < MIN_TOKEN_LEN {
        bail!("tokens must be at least {MIN_TOKEN_LEN} characters");
    }
    Ok(sha256(token))
}

fn parse_scopes<'a>(scopes: impl Iterator<Item = &'a str>) -> Result<Vec<Scope>> {
    let scopes = scopes
        .filter(|s| !s.trim().is_empty())
        .map(Scope::parse)
        .collect::<Result<Vec<_>>>()?;
    if scopes.is_empty() {
        bail!("each token needs at least one scope");
    }
    Ok(scopes)
}

impl TokenStore {
    /// Load a token file. Files ending in `.toml` use
    ///
    /// ```toml
    /// [[token]]
    /// token = "..."          # or: sha256 = "<64 hex chars>"
    /// scopes = ["run"]
    /// ```
    ///
    /// Any other file has one `token scope,scope` per line; blank lines and
    /// lines starting with `#` are ignored.
    pub fn from_file(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading token file {}", path.display()))?;
        let is_toml = path.extension().is_some_and(|e| e == "toml");
        let store = if is_toml {
            Self::parse_toml(&text)
        } else {
            Self::parse_lines(&text)
        }
        .with_context(|| format!("parsing token file {}", path.display()))?;
        if store.entries.is_empty() {
            bail!("token file {} defines no tokens", path.display());
        }
        Ok(store)
    }

    fn parse_toml(text: &str) -> Result<Self> {
        let parsed: TomlTokens = toml::from_str(text)?;
        let mut entries = Vec::new();
        for (i, t) in parsed.token.into_iter().enumerate() {
            let n = i + 1;
            let hash = match (t.token, t.sha256) {
                (Some(tok), None) => {
                    plain_token_hash(&tok).with_context(|| format!("token {n}"))?
                }
                (None, Some(h)) => parse_hex_hash(&h).with_context(|| format!("token {n}"))?,
                _ => bail!("token {n}: set exactly one of `token` or `sha256`"),
            };
            let scopes = parse_scopes(t.scopes.iter().map(String::as_str))
                .with_context(|| format!("token {n}"))?;
            entries.push(TokenEntry { hash, scopes });
        }
        Ok(TokenStore { entries })
    }

    fn parse_lines(text: &str) -> Result<Self> {
        let mut entries = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let n = i + 1;
            let mut parts = line.split_whitespace();
            let token = parts.next().unwrap_or_default();
            let scopes = parts.next().unwrap_or_default();
            if parts.next().is_some() {
                bail!("line {n}: expected `token scope,scope`");
            }
            let hash = plain_token_hash(token).with_context(|| format!("line {n}"))?;
            let scopes = parse_scopes(scopes.split(',')).with_context(|| format!("line {n}"))?;
            entries.push(TokenEntry { hash, scopes });
        }
        Ok(TokenStore { entries })
    }

    /// Check a presented token against the store. The hash of the presented
    /// token is compared with every stored hash in constant time.
    pub fn authorise(
        &self,
        presented: Option<&str>,
        needed: Option<Scope>,
    ) -> Result<(), AuthError> {
        let presented = presented.ok_or(AuthError::MissingToken)?;
        let hash = sha256(presented);
        let mut found: Option<&TokenEntry> = None;
        for entry in &self.entries {
            if bool::from(entry.hash.ct_eq(&hash)) {
                found = Some(entry);
            }
        }
        let entry = found.ok_or(AuthError::InvalidToken)?;
        match needed {
            Some(scope) if !entry.grants(scope) => Err(AuthError::MissingScope(scope)),
            _ => Ok(()),
        }
    }
}

/// Read the client token: `--token-file` first, then the file named by
/// `SIGC_TOKEN_FILE`, then `SIGC_TOKEN`. A token file holds the token as the
/// first word of its first non-comment line. Setting both `SIGC_TOKEN` and
/// `SIGC_TOKEN_FILE` is an error.
pub fn client_token(token_file: Option<&Path>) -> Result<Option<String>> {
    client_token_with(token_file, &sig_runtime::process_env)
}

fn client_token_with(
    token_file: Option<&Path>,
    env: sig_runtime::EnvLookup,
) -> Result<Option<String>> {
    let env_file = env("SIGC_TOKEN_FILE").map(PathBuf::from);
    if token_file.is_none() && env_file.is_some() && env("SIGC_TOKEN").is_some() {
        bail!("both SIGC_TOKEN and SIGC_TOKEN_FILE are set; set only one of them");
    }
    if let Some(path) = token_file.map(Path::to_path_buf).or(env_file) {
        let path = path.as_path();
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading token file {}", path.display()))?;
        let token = text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#'))
            .and_then(|l| l.split_whitespace().next())
            .with_context(|| format!("token file {} is empty", path.display()))?;
        return Ok(Some(token.to_string()));
    }
    match env("SIGC_TOKEN") {
        Some(t) if !t.trim().is_empty() => Ok(Some(t.trim().to_string())),
        _ => Ok(None),
    }
}

/// True if an nng address can only be reached from this machine: TCP or
/// WebSocket on `127.0.0.0/8`, `::1` or `localhost`, or a local `ipc://` or
/// `inproc://` socket. Anything else, including unknown schemes, is false.
pub fn is_local_address(address: &str) -> bool {
    let Some((scheme, rest)) = address.split_once("://") else {
        return false;
    };
    match scheme {
        "ipc" | "inproc" | "abstract" => return true,
        "tcp" | "tcp4" | "tcp6" | "ws" | "ws4" | "ws6" => {}
        _ => return false,
    }
    // Drop any WebSocket path, then the port.
    let hostport = rest.split('/').next().unwrap_or_default();
    let host = if let Some(stripped) = hostport.strip_prefix('[') {
        match stripped.split_once(']') {
            Some((h, _)) => h,
            None => return false,
        }
    } else {
        match hostport.rsplit_once(':') {
            Some((h, _)) => h,
            None => hostport,
        }
    };
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Which data sources a `Run` request may name.
pub enum DataPolicy {
    /// Any path or URL (the default without tokens: loopback only).
    Unrestricted,
    /// Only paths under these directories and URLs under these prefixes.
    AllowList {
        roots: Vec<PathBuf>,
        url_prefixes: Vec<String>,
    },
}

fn is_url(s: &str) -> bool {
    s.contains("://")
}

/// Make a path absolute and remove `.` components without touching the
/// filesystem. Returns `None` if it contains `..`.
fn lexical_absolute(path: &Path, base: &Path) -> Option<PathBuf> {
    let mut out = if path.is_absolute() {
        PathBuf::new()
    } else {
        base.to_path_buf()
    };
    for c in path.components() {
        match c {
            Component::ParentDir => return None,
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    Some(out)
}

impl DataPolicy {
    /// Build an allow-list from `--allow-data` entries. Entries containing
    /// `://` are URL prefixes; the rest are directories, resolved against
    /// `base` and canonicalised (they must exist).
    pub fn allow_list(entries: &[String], base: &Path) -> Result<Self> {
        let mut roots = Vec::new();
        let mut url_prefixes = Vec::new();
        for e in entries {
            if is_url(e) {
                url_prefixes.push(e.clone());
            } else {
                let p = base.join(e);
                let root = p
                    .canonicalize()
                    .with_context(|| format!("--allow-data {e}: directory not found"))?;
                roots.push(root);
            }
        }
        Ok(DataPolicy::AllowList {
            roots,
            url_prefixes,
        })
    }

    /// Check one data source. `base` is the daemon's working directory.
    pub fn check(&self, source: &str, base: &Path) -> Result<(), String> {
        let (roots, url_prefixes) = match self {
            DataPolicy::Unrestricted => return Ok(()),
            DataPolicy::AllowList {
                roots,
                url_prefixes,
            } => (roots, url_prefixes),
        };
        let refused = || {
            Err(format!(
                "data source '{source}' is not in the daemon's allow-list"
            ))
        };
        if is_url(source) {
            let lower = source.to_ascii_lowercase();
            if lower.contains("..") || lower.contains("%2e") {
                return refused();
            }
            let ok = url_prefixes.iter().any(|p| {
                source.strip_prefix(p.as_str()).is_some_and(|rest| {
                    rest.is_empty() || p.ends_with('/') || rest.starts_with('/')
                })
            });
            return if ok { Ok(()) } else { refused() };
        }
        let path = Path::new(source);
        let resolved = match base.join(path).canonicalize() {
            Ok(p) => p,
            // Missing files are checked lexically so the error is the same.
            Err(_) => match lexical_absolute(path, base) {
                Some(p) => p,
                None => return refused(),
            },
        };
        if roots.iter().any(|r| resolved.starts_with(r)) {
            Ok(())
        } else {
            refused()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUN: &str = "run-token-0123456789";
    const ADMIN: &str = "admin-token-0123456789";

    fn env_of(vars: &[(&str, String)]) -> impl Fn(&str) -> Option<String> {
        let vars: Vec<(String, String)> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        move |name| vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
    }

    #[test]
    fn client_token_from_env_file_and_value() {
        let dir = std::env::temp_dir().join(format!("sigc-token-env-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("token");
        std::fs::write(&file, format!("{RUN}\n")).unwrap();
        let file_s = file.to_string_lossy().into_owned();

        let env = env_of(&[("SIGC_TOKEN_FILE", file_s.clone())]);
        assert_eq!(client_token_with(None, &env).unwrap().as_deref(), Some(RUN));

        let env = env_of(&[("SIGC_TOKEN", ADMIN.to_string())]);
        assert_eq!(
            client_token_with(None, &env).unwrap().as_deref(),
            Some(ADMIN)
        );

        let both = env_of(&[
            ("SIGC_TOKEN", ADMIN.to_string()),
            ("SIGC_TOKEN_FILE", file_s),
        ]);
        let err = client_token_with(None, &both).unwrap_err().to_string();
        assert!(err.contains("both SIGC_TOKEN and SIGC_TOKEN_FILE"), "{err}");
        assert!(!err.contains(ADMIN));
        // --token-file still wins over both.
        assert_eq!(
            client_token_with(Some(&file), &both).unwrap().as_deref(),
            Some(RUN)
        );

        let missing = env_of(&[(
            "SIGC_TOKEN_FILE",
            dir.join("missing").to_string_lossy().into_owned(),
        )]);
        assert!(client_token_with(None, &missing).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn store() -> TokenStore {
        TokenStore::parse_lines(&format!("# comment\n{RUN} run\n\n{ADMIN} admin\n")).unwrap()
    }

    #[test]
    fn tokens_and_scopes() {
        let s = store();
        assert_eq!(s.authorise(None, None), Err(AuthError::MissingToken));
        assert_eq!(
            s.authorise(Some("wrong-token-0123456789"), None),
            Err(AuthError::InvalidToken)
        );
        assert_eq!(s.authorise(Some(RUN), Some(Scope::Run)), Ok(()));
        assert_eq!(s.authorise(Some(RUN), Some(Scope::Compile)), Ok(()));
        assert_eq!(
            s.authorise(Some(RUN), Some(Scope::Admin)),
            Err(AuthError::MissingScope(Scope::Admin))
        );
        assert_eq!(s.authorise(Some(ADMIN), Some(Scope::Run)), Ok(()));
    }

    #[test]
    fn toml_tokens_with_hashes() {
        let hex: String = sha256(RUN).iter().map(|b| format!("{b:02x}")).collect();
        let text = format!(
            "[[token]]\nsha256 = \"{hex}\"\nscopes = [\"compile\"]\n\n[[token]]\ntoken = \"{ADMIN}\"\nscopes = [\"admin\"]\n"
        );
        let s = TokenStore::parse_toml(&text).unwrap();
        assert_eq!(s.authorise(Some(RUN), Some(Scope::Compile)), Ok(()));
        assert_eq!(
            s.authorise(Some(RUN), Some(Scope::Run)),
            Err(AuthError::MissingScope(Scope::Run))
        );
        assert_eq!(s.authorise(Some(ADMIN), Some(Scope::Admin)), Ok(()));
    }

    #[test]
    fn bad_token_files_are_rejected() {
        assert!(TokenStore::parse_lines("short run\n").is_err());
        assert!(TokenStore::parse_lines("run-token-0123456789 root\n").is_err());
        assert!(TokenStore::parse_lines("run-token-0123456789\n").is_err());
        assert!(TokenStore::parse_toml("[[token]]\nscopes = [\"run\"]\n").is_err());
    }

    #[test]
    fn local_addresses() {
        for a in [
            "tcp://127.0.0.1:7240",
            "tcp://localhost:7240",
            "tcp://[::1]:7240",
            "ws://127.0.0.1:8080/sigc",
            "ipc:///tmp/sigc.ipc",
        ] {
            assert!(is_local_address(a), "{a}");
        }
        for a in [
            "tcp://0.0.0.0:7240",
            "tcp://*:7240",
            "tcp://:7240",
            "tcp://[::]:7240",
            "tcp://192.168.1.5:7240",
            "tcp://example.com:7240",
            "tls+tcp://127.0.0.1:7240",
            "127.0.0.1:7240",
        ] {
            assert!(!is_local_address(a), "{a}");
        }
    }

    #[test]
    fn data_allow_list() {
        let base = std::env::current_dir().unwrap();
        let policy = DataPolicy::allow_list(
            &[".".into(), "https://data.example.com/prices/".into()],
            &base,
        )
        .unwrap();
        assert!(policy.check("Cargo.toml", &base).is_ok());
        assert!(policy.check("missing/but/inside.csv", &base).is_ok());
        assert!(policy.check("/etc/passwd", &base).is_err());
        assert!(policy.check("../outside.csv", &base).is_err());
        assert!(policy
            .check("https://data.example.com/prices/a.csv", &base)
            .is_ok());
        assert!(policy
            .check("https://data.example.com/prices/../secret", &base)
            .is_err());
        assert!(policy
            .check("https://evil.example.com/a.csv", &base)
            .is_err());
        assert!(policy.check("s3://bucket/key.parquet", &base).is_err());

        let host_only =
            DataPolicy::allow_list(&["https://data.example.com".into()], &base).unwrap();
        assert!(host_only
            .check("https://data.example.com/a.csv", &base)
            .is_ok());
        assert!(host_only
            .check("https://data.example.com.evil.net/a.csv", &base)
            .is_err());
    }
}
