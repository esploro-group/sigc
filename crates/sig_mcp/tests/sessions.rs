//! Research sessions: the trial ledger, the sealed holdout and session-level
//! deflation (see docs/ai-native.md).

use std::path::{Path, PathBuf};

use serde_json::Value;
use sig_mcp::core::{Dataset, StrategyInput, Workspace};
use sig_mcp::session::Ledger;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn ledger(name: &str) -> Ledger {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("ledger-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    Ledger::new(dir)
}

fn strategy(body: &str, backtest: Option<&str>) -> StrategyInput {
    let mut s = format!(
        "data:\n  prices: load csv from \"x.csv\"\n\nparams:\n  n = 5\n\nsignal s:\n{body}\n"
    );
    if let Some(range) = backtest {
        s.push_str(&format!(
            "\nportfolio main:\n  weights = s.long_short(top=0.2, bottom=0.2)\n  backtest {range}\n"
        ));
    }
    StrategyInput::Source(s)
}

fn source_of(input: &StrategyInput) -> &str {
    match input {
        StrategyInput::Source(s) => s,
        StrategyInput::Path(_) => unreachable!(),
    }
}

fn ledger_lines(l: &Ledger, id: &str) -> Vec<Value> {
    std::fs::read_to_string(l.dir().join(format!("{id}.jsonl")))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn every_run_is_recorded_and_deflation_uses_the_session() {
    let l = ledger("record");
    let ws = Workspace::new(repo());
    let started = l
        .start(
            Some("t".into()),
            Some("short-term momentum".into()),
            None,
            None,
        )
        .unwrap();
    let id = started.session_id;

    let bodies = [
        "  emit ret(prices, n)",
        "  emit ret(prices, 10)",
        "  emit -ret(prices, 3)",
    ];
    let mut sharpes = Vec::new();
    for (i, body) in bodies.iter().enumerate() {
        let input = strategy(body, None);
        let out = l.backtest(&id, &ws, &input, Dataset::Sample, 1).unwrap();
        let session = out.session.as_ref().unwrap();
        assert_eq!(session.trial, i + 1);
        assert_eq!(
            out.rigor.trials,
            i + 1,
            "deflation counts every trial so far"
        );
        assert_eq!(
            out.rigor.trial_sharpe_variance,
            session.trial_sharpe_variance
        );
        assert_eq!(
            out.provenance.strategy_hash,
            blake3::hash(source_of(&input).as_bytes())
                .to_hex()
                .to_string()
        );
        sharpes.push(out.metrics.sharpe_ratio);
    }

    // The ledger holds one start event and one line per trial, with the
    // params, the strategy hash and the data fingerprint.
    let lines = ledger_lines(&l, &id);
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0]["event"], "session_started");
    assert_eq!(lines[0]["hypothesis"], "short-term momentum");
    let sample = std::fs::read(repo().join("docs/examples/data/sample_prices.csv")).unwrap();
    for t in &lines[1..] {
        assert_eq!(t["event"], "trial");
        assert_eq!(t["provenance"]["params"]["n"], 5.0);
        assert_eq!(t["provenance"]["data"]["method"], "file");
        assert_eq!(
            t["provenance"]["data"]["blake3"],
            blake3::hash(&sample).to_hex().to_string()
        );
    }

    let report = l.report(&id).unwrap();
    assert_eq!(report.trials, 3);
    assert_eq!(report.distinct_strategies, 3);
    let per_period: Vec<f64> = report
        .trial_list
        .iter()
        .map(|t| t.sharpe_per_period)
        .collect();
    let mean = per_period.iter().sum::<f64>() / 3.0;
    let var = per_period.iter().map(|s| (s - mean).powi(2)).sum::<f64>() / 2.0;
    assert!((report.trial_sharpe_variance - var).abs() < 1e-15);
    assert!(report.expected_max_sharpe_per_period > 0.0);
    let best = report.best_trial.unwrap();
    assert!(
        best.deflated_sharpe_ratio < best.probabilistic_sharpe_ratio,
        "three trials must deflate the best one"
    );
    assert_eq!(report.holdout_state, "none");

    // A server restart reads the same session back from disk.
    let reopened = Ledger::new(l.dir());
    assert_eq!(reopened.report(&id).unwrap().trials, 3);
}

#[test]
fn the_holdout_is_never_seen_by_research_runs() {
    let l = ledger("sealed");
    let ws = Workspace::new(repo());
    let id = l
        .start(None, None, Some("2024-04-01".into()), None)
        .unwrap()
        .session_id;
    let body = "  emit ret(prices, 5)";

    // No range: holdout rows are cut before the strategy runs, so the result
    // equals a run that stops before the holdout.
    let inside = l
        .backtest(&id, &ws, &strategy(body, None), Dataset::Sample, 1)
        .unwrap();
    let s = inside.session.as_ref().unwrap();
    assert!(s.holdout_rows_excluded > 0);
    assert!(inside.dataset.last_date.as_deref().unwrap() < "2024-04-01");
    let outside = sig_mcp::core::backtest(
        &ws,
        &strategy(body, Some("from 2024-01-01 to 2024-03-31")),
        Dataset::Sample,
        1,
        0.0,
    )
    .unwrap();
    assert_eq!(inside.periods, outside.periods);
    assert_eq!(inside.metrics.sharpe_ratio, outside.metrics.sharpe_ratio);

    // A range that reaches into the holdout is refused and not counted.
    let err = l
        .backtest(
            &id,
            &ws,
            &strategy(body, Some("from 2024-01-01 to 2024-12-31")),
            Dataset::Sample,
            1,
        )
        .unwrap_err();
    assert!(err.contains("sealed holdout"), "{err}");
    // A range that ends before it is fine.
    l.backtest(
        &id,
        &ws,
        &strategy(body, Some("from 2024-01-01 to 2024-03-15")),
        Dataset::Sample,
        1,
    )
    .unwrap();
    // The synthetic panel has no dates, so a holdout cannot be enforced.
    let err = l
        .backtest(&id, &ws, &strategy(body, None), Dataset::Synthetic, 1)
        .unwrap_err();
    assert!(err.contains("date"), "{err}");

    let report = l.report(&id).unwrap();
    assert_eq!(report.trials, 2, "refused runs are not trials");
    assert_eq!(report.holdout_state, "sealed");
}

#[test]
fn unsealing_happens_once_and_closes_the_session() {
    let l = ledger("unseal");
    let ws = Workspace::new(repo());
    let id = l
        .start(
            None,
            None,
            Some("2024-04-01".into()),
            Some("2024-05-31".into()),
        )
        .unwrap()
        .session_id;
    let body = "  emit ret(prices, 5)";
    l.backtest(
        &id,
        &ws,
        &strategy("  emit ret(prices, 20)", None),
        Dataset::Sample,
        1,
    )
    .unwrap();
    l.backtest(&id, &ws, &strategy(body, None), Dataset::Sample, 1)
        .unwrap();

    // Research rows are used only to warm up the signal; only holdout rows
    // are scored.
    let fin = strategy(body, None);
    let out = l.unseal(&id, &ws, &fin, Dataset::Sample).unwrap();
    let r = &out.record;
    assert_eq!(r.trials_before_unseal, 2);
    assert_eq!(r.matches_trial, Some(2));
    assert!(r.result.first_date.as_str() >= "2024-04-01");
    assert!(r.result.last_date.as_str() <= "2024-05-31");
    assert!(r.result.periods > 10);
    assert!(out.research_best_deflated_sharpe_ratio.is_some());

    let err = l.unseal(&id, &ws, &fin, Dataset::Sample).unwrap_err();
    assert!(err.contains("only once"), "{err}");
    let err = l
        .backtest(&id, &ws, &strategy(body, None), Dataset::Sample, 1)
        .unwrap_err();
    assert!(err.contains("closed"), "{err}");

    let report = l.report(&id).unwrap();
    assert_eq!(report.holdout_state, "unsealed");
    assert_eq!(report.holdout_result.unwrap().result, r.result);
    let lines = ledger_lines(&l, &id);
    assert_eq!(lines.last().unwrap()["event"], "holdout_unsealed");
}

#[test]
fn a_holdout_without_data_stays_sealed() {
    let l = ledger("empty");
    let ws = Workspace::new(repo());
    let id = l
        .start(None, None, Some("2030-01-01".into()), None)
        .unwrap()
        .session_id;
    let err = l
        .unseal(
            &id,
            &ws,
            &strategy("  emit ret(prices, 5)", None),
            Dataset::Sample,
        )
        .unwrap_err();
    assert!(err.contains("still sealed"), "{err}");
    assert_eq!(l.report(&id).unwrap().holdout_state, "sealed");
}

#[test]
fn bad_input_is_rejected() {
    let l = ledger("bad");
    assert!(l.start(None, None, Some("April".into()), None).is_err());
    assert!(l
        .start(
            None,
            None,
            Some("2024-04-01".into()),
            Some("2024-03-01".into())
        )
        .is_err());
    assert!(l
        .start(None, None, None, Some("2024-03-01".into()))
        .is_err());
    assert!(l.report("../../etc/passwd").is_err());
    assert!(l.report("s0-missing").unwrap_err().contains("no session"));
}

#[test]
fn list_returns_every_session_newest_first() {
    let l = ledger("list");
    let ws = Workspace::new(repo());
    let plain = l
        .start(Some("plain".into()), Some("momentum".into()), None, None)
        .unwrap()
        .session_id;
    let sealed = l
        .start(Some("sealed".into()), None, Some("2024-04-01".into()), None)
        .unwrap()
        .session_id;
    l.backtest(
        &plain,
        &ws,
        &strategy("  emit ret(prices, n)", None),
        Dataset::Sample,
        1,
    )
    .unwrap();
    std::fs::write(
        l.dir().join("s1000-old.jsonl"),
        "{\"event\":\"session_started\",\"session_id\":\"s1000-old\",\"started_at_unix\":1000,\"sigc_version\":\"0\"}\n",
    )
    .unwrap();
    std::fs::write(l.dir().join("s2000-bad.jsonl"), "not json\n").unwrap();
    std::fs::write(l.dir().join("notes.txt"), "not a ledger").unwrap();

    let out = l.list().unwrap();
    let ids: Vec<&str> = out.sessions.iter().map(|s| s.session_id.as_str()).collect();
    assert_eq!(ids.len(), 3, "{ids:?}");
    assert_eq!(ids[2], "s1000-old", "oldest last: {ids:?}");
    assert!(ids[..2].contains(&plain.as_str()) && ids[..2].contains(&sealed.as_str()));

    let p = out.sessions.iter().find(|s| s.session_id == plain).unwrap();
    assert_eq!(p.name.as_deref(), Some("plain"));
    assert_eq!(p.hypothesis.as_deref(), Some("momentum"));
    assert_eq!(p.trials, 1);
    assert_eq!(p.holdout_state, "none");
    let s = out
        .sessions
        .iter()
        .find(|s| s.session_id == sealed)
        .unwrap();
    assert_eq!(s.trials, 0);
    assert_eq!(s.holdout_state, "sealed");
    assert!(s.started_at_unix > 1000);

    assert_eq!(out.skipped.len(), 1, "{:?}", out.skipped);
    assert!(out.skipped[0].file.ends_with("s2000-bad.jsonl"));
    assert!(
        out.skipped[0].error.contains("corrupt"),
        "{}",
        out.skipped[0].error
    );
}

#[test]
fn list_orders_sessions_with_the_same_start_time_by_id() {
    let l = ledger("list-ties");
    std::fs::create_dir_all(l.dir()).unwrap();
    for id in ["s5-b", "s5-c", "s5-a", "s9-a"] {
        let started_at = if id == "s9-a" { 9 } else { 5 };
        std::fs::write(
            l.dir().join(format!("{id}.jsonl")),
            format!("{{\"event\":\"session_started\",\"session_id\":\"{id}\",\"started_at_unix\":{started_at},\"sigc_version\":\"0\"}}\n"),
        )
        .unwrap();
    }
    let ids: Vec<String> = l
        .list()
        .unwrap()
        .sessions
        .into_iter()
        .map(|s| s.session_id)
        .collect();
    assert_eq!(ids, ["s9-a", "s5-c", "s5-b", "s5-a"]);
}

#[test]
fn list_of_a_missing_ledger_dir_is_empty_and_creates_nothing() {
    let l = ledger("list-missing");
    let out = l.list().unwrap();
    assert!(out.sessions.is_empty());
    assert!(out.skipped.is_empty());
    assert!(!l.dir().exists());
}
