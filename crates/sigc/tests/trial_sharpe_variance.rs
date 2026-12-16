//! `sigc run --trials N --trial-sharpe-variance V` (issue #11).
//!
//! Each test runs the real binary on `examples/quickstart.sig` and reads the
//! JSON report, so the printed text, the JSON and the flag validation are all
//! checked. No network access.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Runs `sigc run examples/quickstart.sig <args> --output <json>`.
fn run(name: &str, args: &[&str]) -> (Output, Option<Value>) {
    let out_path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("trial-variance-{name}-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&out_path);
    // A private HOME gives each run its own cache, so parallel tests do not
    // fight over the cache lock.
    let home = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("trial-variance-home-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_sigc"))
        .current_dir(repo_root())
        .env("NO_COLOR", "1")
        .env("HOME", &home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .arg("run")
        .arg("examples/quickstart.sig")
        .args(args)
        .arg("--output")
        .arg(&out_path)
        .output()
        .expect("failed to start sigc");
    let json = std::fs::read_to_string(&out_path)
        .ok()
        .map(|s| serde_json::from_str(&s).expect("report is valid JSON"));
    (output, json)
}

fn stdout(o: &Output) -> String {
    // Drop ANSI colour codes so the assertions read the plain text.
    let raw = String::from_utf8_lossy(&o.stdout).to_string();
    let mut out = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for n in chars.by_ref() {
                if n == 'm' {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[test]
fn variance_deflates_the_sharpe_below_the_psr() {
    let (o, json) = run(
        "with",
        &["--trials", "100", "--trial-sharpe-variance", "0.0001"],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let rigor = &json.unwrap()["rigor"];
    assert_eq!(rigor["trials"], 100);
    assert_eq!(rigor["trial_sharpe_variance"], 0.0001);
    let psr = rigor["probabilistic_sharpe_ratio"].as_f64().unwrap();
    let dsr = rigor["deflated_sharpe_ratio"].as_f64().unwrap();
    assert!(dsr < psr, "deflated {dsr} should be below PSR {psr}");
    assert!(stdout(&o).contains("(deflated for 100 trials)"));
}

#[test]
fn a_thousand_trials_with_variance_deflate_strictly_below_the_psr() {
    let (o, json) = run(
        "thousand",
        &["--trials", "1000", "--trial-sharpe-variance", "0.0001"],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let rigor = &json.unwrap()["rigor"];
    assert_eq!(rigor["trials"], 1000);
    assert_eq!(rigor["trial_sharpe_variance"], 0.0001);
    let psr = rigor["probabilistic_sharpe_ratio"].as_f64().unwrap();
    let dsr = rigor["deflated_sharpe_ratio"].as_f64().unwrap();
    assert!(
        dsr < psr,
        "deflated {dsr} should be strictly below PSR {psr}"
    );
}

#[test]
fn many_trials_without_variance_report_no_deflated_value() {
    let (o, json) = run("without", &["--trials", "100"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let text = stdout(&o);
    assert!(text.contains("Deflated Sharpe:"), "{text}");
    assert!(text.contains("n/a"), "{text}");
    assert!(text.contains("--trial-sharpe-variance"), "{text}");
    assert!(!text.contains("deflated for 100 trials"), "{text}");
    let json = json.unwrap();
    let rigor = json["rigor"].as_object().unwrap();
    // Both keys are present (stable schema) and null.
    assert!(rigor
        .get("deflated_sharpe_ratio")
        .is_some_and(Value::is_null));
    assert!(rigor
        .get("trial_sharpe_variance")
        .is_some_and(Value::is_null));
    // The Bonferroni haircut only needs the number of trials, so it stays.
    assert!(!rigor["haircut_sharpe"].is_null());
    assert!(text.contains("Haircut Sharpe:"), "{text}");
}

#[test]
fn a_single_trial_needs_no_variance() {
    // Default (no --trials) and an explicit `--trials 1` behave the same, and
    // as before the change: no deflated line, DSR equal to the PSR.
    let mut psrs = Vec::new();
    for (name, args) in [("default", vec![]), ("explicit", vec!["--trials", "1"])] {
        let (o, json) = run(name, &args);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let text = stdout(&o);
        assert!(!text.contains("Deflated Sharpe:"), "{name}: {text}");
        let rigor = &json.unwrap()["rigor"];
        assert_eq!(rigor["trials"], 1, "{name}");
        assert!(rigor["trial_sharpe_variance"].is_null(), "{name}");
        assert_eq!(
            rigor["deflated_sharpe_ratio"], rigor["probabilistic_sharpe_ratio"],
            "{name}"
        );
        psrs.push(rigor["probabilistic_sharpe_ratio"].clone());
    }
    assert_eq!(psrs[0], psrs[1]);
}

#[test]
fn an_explicit_zero_variance_is_used_as_given() {
    let (o, json) = run("zero", &["--trials", "100", "--trial-sharpe-variance", "0"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let rigor = &json.unwrap()["rigor"];
    assert_eq!(rigor["trial_sharpe_variance"], 0.0);
    assert_eq!(
        rigor["deflated_sharpe_ratio"],
        rigor["probabilistic_sharpe_ratio"]
    );
}

#[test]
fn invalid_variances_are_rejected() {
    for bad in ["-0.1", "NaN", "inf", "abc"] {
        let (o, json) = run(
            &format!("bad-{bad}"),
            &["--trials", "100", "--trial-sharpe-variance", bad],
        );
        assert!(!o.status.success(), "`{bad}` should be rejected");
        assert!(json.is_none(), "no report for `{bad}`");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.contains("--trial-sharpe-variance"), "{bad}: {err}");
    }
}

#[test]
fn help_describes_the_flag() {
    let o = Command::new(env!("CARGO_BIN_EXE_sigc"))
        .args(["run", "--help"])
        .output()
        .unwrap();
    let help = String::from_utf8_lossy(&o.stdout);
    assert!(help.contains("--trial-sharpe-variance"), "{help}");
    assert!(help.contains("per-period"), "{help}");
}
