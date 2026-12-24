//! The environment-variable reference lists exactly the variables the code
//! reads, and the configuration reference's example parses (issue #55).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Prefixes of the environment variables sigc reads. A string literal in
/// `crates/*/src` that starts with one of these and is all upper case is
/// taken to be an environment variable name.
const PREFIXES: &[&str] = &["SIGC_", "PG", "SLACK_", "STOOQ_", "AWS_", "RUST_", "RAYON_"];

/// Read by a library rather than through a literal in our code:
/// `RUST_LOG` by `tracing_subscriber::EnvFilter::try_from_default_env`.
const READ_BY_LIBRARIES: &[&str] = &["RUST_LOG"];

fn is_env_name(s: &str) -> bool {
    s.len() > 2
        && PREFIXES.iter().any(|p| s.starts_with(p))
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The contents of the string literals in Rust source `text`, skipping
/// comments and char literals and handling escapes and raw strings well
/// enough to find environment variable names.
fn literals(text: &str) -> Vec<String> {
    let c: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            '/' if c.get(i + 1) == Some(&'/') => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            '\'' => {
                if c.get(i + 1) == Some(&'\\') {
                    // '\n', '\'', '\\', '\u{..}'
                    i += 2;
                    while i < c.len() && c[i] != '\'' {
                        i += 1;
                    }
                    i += 1;
                } else if c.get(i + 2) == Some(&'\'') {
                    i += 3;
                } else {
                    i += 1; // a lifetime
                }
            }
            '"' => {
                // Raw string: r"..." or r#"..."#.
                let mut hashes = 0;
                while i > hashes && c[i - 1 - hashes] == '#' {
                    hashes += 1;
                }
                let raw = i > hashes && c[i - 1 - hashes] == 'r';
                let mut s = String::new();
                i += 1;
                while i < c.len() {
                    if !raw && c[i] == '\\' {
                        s.push(c[i]);
                        if let Some(&n) = c.get(i + 1) {
                            s.push(n);
                        }
                        i += 2;
                        continue;
                    }
                    if c[i] == '"' && (0..hashes).all(|h| c.get(i + 1 + h) == Some(&'#')) {
                        i += 1 + hashes;
                        break;
                    }
                    s.push(c[i]);
                    i += 1;
                }
                out.push(s);
            }
            _ => i += 1,
        }
    }
    out
}

/// The first string literal after each `secret_from_env(` call.
fn secret_names(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    for (i, _) in text.match_indices("secret_from_env(") {
        let rest = text[i + "secret_from_env(".len()..].trim_start();
        if let Some(rest) = rest.strip_prefix('"') {
            if let Some(end) = rest.find('"') {
                names.push(rest[..end].to_string());
            }
        }
    }
    names
}

fn variables_in_code() -> BTreeSet<String> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(repo_root().join("crates")).unwrap() {
        let src = entry.unwrap().path().join("src");
        if src.is_dir() {
            rust_files(&src, &mut files);
        }
    }
    let mut names: BTreeSet<String> = READ_BY_LIBRARIES.iter().map(|s| s.to_string()).collect();
    let mut secrets = BTreeSet::new();
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        for lit in literals(&text) {
            if is_env_name(&lit) {
                names.insert(lit);
            }
        }
        // Unit tests also call it with made-up names such as "X".
        secrets.extend(secret_names(&text).into_iter().filter(|n| is_env_name(n)));
    }
    for (_, vars, secret) in sig_runtime::config::ENV_OVERRIDES {
        if *secret {
            secrets.extend(vars.iter().map(|v| v.to_string()));
        }
    }
    // Every secret is also read as <NAME>_FILE.
    for s in secrets {
        names.insert(format!("{s}_FILE"));
    }
    names
}

/// Names in backticks in the first column of the reference table.
fn variables_in_docs() -> BTreeSet<String> {
    let doc = std::fs::read_to_string(
        repo_root().join("documentation/docs/reference/environment-variables.md"),
    )
    .unwrap();
    let mut names = BTreeSet::new();
    for line in doc.lines() {
        let Some(row) = line.strip_prefix('|') else {
            continue;
        };
        let first = row.split('|').next().unwrap_or_default();
        for (i, part) in first.split('`').enumerate() {
            if i % 2 == 1 {
                names.insert(part.to_string());
            }
        }
    }
    names
}

#[test]
fn environment_variable_reference_matches_code() {
    let code = variables_in_code();
    let docs = variables_in_docs();
    let undocumented: Vec<_> = code.difference(&docs).collect();
    let unread: Vec<_> = docs.difference(&code).collect();
    assert!(
        undocumented.is_empty(),
        "read by the code but missing from documentation/docs/reference/environment-variables.md: {undocumented:?}"
    );
    assert!(
        unread.is_empty(),
        "listed in documentation/docs/reference/environment-variables.md but not read by the code: {unread:?}"
    );
    // Guard against the scan silently finding nothing.
    for expected in [
        "SIGC_CONFIG",
        "SIGC_DB_PASSWORD_FILE",
        "PGPASSWORD_FILE",
        "SLACK_WEBHOOK_URL_FILE",
    ] {
        assert!(code.contains(expected), "{expected} not found in code");
    }
}

#[test]
fn configuration_reference_example_parses() {
    let doc =
        std::fs::read_to_string(repo_root().join("documentation/docs/reference/configuration.md"))
            .unwrap();
    let start = doc.find("```toml\n").expect("a ```toml block") + "```toml\n".len();
    let end = start + doc[start..].find("```").unwrap();
    let dir =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("env-docs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("sigc.toml");
    std::fs::write(&path, &doc[start..end]).unwrap();
    let config = sig_runtime::RuntimeConfig::from_file(&path).unwrap();
    assert_eq!(config.database.port, 5432);
    assert_eq!(config.logging.audit_path.as_deref(), Some("audit.jsonl"));
    let _ = std::fs::remove_dir_all(&dir);
}
