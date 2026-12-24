//! `sigc --config`, `SIGC_CONFIG`, `*_FILE` secrets and `sigc config show`
//! (issue #55). Secrets must never reach stdout or the logs.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const FAKE_PASSWORD: &str = "fake-db-password-for-tests";

fn work_dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("config-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// `sigc` run in `dir`, with HOME and the XDG directories inside it so the
/// user's own configuration and cache are not read, and no sigc variables
/// inherited from the caller.
fn sigc(dir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sigc"));
    cmd.current_dir(dir)
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_CACHE_HOME", dir.join("cache"))
        .env_remove("RUST_LOG");
    for (key, _) in std::env::vars() {
        if key.starts_with("SIGC_") || key.starts_with("PG") || key.starts_with("SLACK_") {
            cmd.env_remove(key);
        }
    }
    cmd
}

fn text(o: &Output) -> (String, String) {
    (
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

#[test]
fn config_show_redacts_password_from_file() {
    let dir = work_dir("redact");
    let secret = dir.join("db_password");
    std::fs::write(&secret, format!("{FAKE_PASSWORD}\n")).unwrap();
    let o = sigc(&dir)
        .args(["--verbose", "config", "show"])
        .env("SIGC_DB_PASSWORD_FILE", &secret)
        .output()
        .unwrap();
    let (out, err) = text(&o);
    assert!(o.status.success(), "{out}\n{err}");
    assert!(!out.contains(FAKE_PASSWORD), "{out}");
    assert!(!err.contains(FAKE_PASSWORD), "{err}");
    let line = out
        .lines()
        .find(|l| l.starts_with("database.password"))
        .unwrap();
    assert!(line.contains("[redacted]"), "{line}");
    assert!(line.contains("env SIGC_DB_PASSWORD_FILE"), "{line}");
    // The debug log of the configuration (written to stdout by the CLI's
    // logger) is there, and redacted.
    assert!(out.contains("Configuration: RuntimeConfig"), "{out}");
    assert!(out.contains("[redacted]"), "{out}");
}

#[test]
fn debug_log_of_a_run_never_prints_the_password() {
    let dir = work_dir("run");
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let strategy = repo.join("examples/quickstart.sig").canonicalize().unwrap();
    let o = sigc(&dir)
        .current_dir(repo.canonicalize().unwrap())
        .args(["run", "--synthetic"])
        .arg(&strategy)
        .env("RUST_LOG", "debug")
        .env("SIGC_DB_PASSWORD", FAKE_PASSWORD)
        .output()
        .unwrap();
    let (out, err) = text(&o);
    assert!(o.status.success(), "{out}\n{err}");
    assert!(!out.contains(FAKE_PASSWORD), "{out}");
    assert!(!err.contains(FAKE_PASSWORD), "{err}");
}

#[test]
fn config_flag_then_sigc_config_then_default_file() {
    let dir = work_dir("precedence");
    std::fs::write(dir.join("flag.toml"), "[logging]\nlevel = \"error\"\n").unwrap();
    std::fs::write(dir.join("env.toml"), "[logging]\nlevel = \"warn\"\n").unwrap();
    std::fs::write(
        dir.join("sigc.toml"),
        "[database]\nhost = \"db-from-default\"\n",
    )
    .unwrap();

    let show = |cmd: &mut Command| {
        let o = cmd.output().unwrap();
        let (out, err) = text(&o);
        assert!(o.status.success(), "{out}\n{err}");
        out
    };
    let value = |out: &str, key: &str| {
        out.lines()
            .find(|l| l.starts_with(&format!("{key} = ")))
            .unwrap_or_else(|| panic!("{key} missing from {out}"))
            .to_string()
    };

    // ./sigc.toml is used when nothing is named.
    let out = show(sigc(&dir).args(["config", "show"]));
    assert!(
        value(&out, "database.host").contains("db-from-default"),
        "{out}"
    );
    assert!(
        value(&out, "database.host").contains("# file sigc.toml"),
        "{out}"
    );

    // SIGC_CONFIG beats ./sigc.toml.
    let out = show(
        sigc(&dir)
            .args(["config", "show"])
            .env("SIGC_CONFIG", "env.toml"),
    );
    assert!(value(&out, "logging.level").contains("\"warn\""), "{out}");
    assert!(
        value(&out, "database.host").contains("\"localhost\""),
        "{out}"
    );

    // --config beats SIGC_CONFIG.
    let out = show(
        sigc(&dir)
            .args(["--config", "flag.toml", "config", "show"])
            .env("SIGC_CONFIG", "env.toml"),
    );
    assert!(value(&out, "logging.level").contains("\"error\""), "{out}");

    // Environment variables beat the file.
    let out = show(
        sigc(&dir)
            .args(["--config", "flag.toml", "config", "show"])
            .env("SIGC_LOG_LEVEL", "debug"),
    );
    let line = value(&out, "logging.level");
    assert!(
        line.contains("\"debug\"") && line.contains("env SIGC_LOG_LEVEL"),
        "{line}"
    );
}

#[test]
fn missing_config_or_secret_file_is_an_error() {
    let dir = work_dir("missing");
    let o = sigc(&dir)
        .args(["--config", "nope.toml", "config", "show"])
        .output()
        .unwrap();
    assert!(!o.status.success());
    assert!(text(&o).1.contains("nope.toml"), "{:?}", text(&o));

    let o = sigc(&dir)
        .args(["config", "show"])
        .env("SIGC_DB_PASSWORD_FILE", dir.join("missing-secret"))
        .env("PGPASSWORD", FAKE_PASSWORD)
        .output()
        .unwrap();
    let (out, err) = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(err.contains("SIGC_DB_PASSWORD_FILE"), "{err}");
    assert!(!err.contains(FAKE_PASSWORD), "{err}");
}
