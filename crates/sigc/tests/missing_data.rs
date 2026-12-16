//! A missing data file is an error, never a silent synthetic backtest (#9).
//! Before the fix, `sigc run` on a strategy whose data file did not exist
//! backtested a random panel, printed a believable report and exited 0.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const MISSING: &str = "does/not/exist.csv";

fn tmp(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("missing-data-{}-{name}", std::process::id()))
}

fn run_missing(name: &str, extra: &[&str]) -> (Output, PathBuf) {
    let strategy = tmp(&format!("{name}.sig"));
    std::fs::write(
        &strategy,
        format!(
            "data:\n  prices: load csv from \"{MISSING}\"\n\nsignal s:\n  emit ret(prices, 10)\n\n\
             portfolio main:\n  weights = rank(s).long_short(top=0.2, bottom=0.2)\n"
        ),
    )
    .unwrap();
    let home = tmp(&format!("{name}-home"));
    std::fs::create_dir_all(&home).unwrap();
    let report = tmp(&format!("{name}.json"));
    let _ = std::fs::remove_file(&report);
    let output = Command::new(env!("CARGO_BIN_EXE_sigc"))
        .current_dir(&home)
        .env("NO_COLOR", "1")
        .env("HOME", &home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .arg("run")
        .arg(&strategy)
        .args(extra)
        .arg("--output")
        .arg(&report)
        .output()
        .expect("failed to start sigc");
    (output, report)
}

#[test]
fn missing_data_file_fails_and_names_the_path() {
    let (output, report) = run_missing("plain", &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "sigc run should fail when the data file is missing"
    );
    assert!(
        stderr.contains(MISSING),
        "error should name the path: {stderr}"
    );
    assert!(!report.exists(), "no report should be written");
}

#[test]
fn synthetic_data_only_when_asked_and_labelled() {
    let (output, report) = run_missing("synthetic", &["--synthetic"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains("synthetic"),
        "the report should say so: {stdout}"
    );
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
    assert_eq!(json["data"]["synthetic"], true);
}

#[test]
fn runtime_refuses_to_fall_back() {
    let ir = sig_compiler::Compiler::new()
        .compile(&format!(
            "data:\n  prices: load csv from \"{MISSING}\"\n\nsignal s:\n  emit ret(prices, 10)\n"
        ))
        .unwrap();
    let err = sig_runtime::Runtime::new()
        .run_ir(&ir)
        .unwrap_err()
        .to_string();
    assert!(err.contains(MISSING) && err.contains("prices"), "{err}");
}
