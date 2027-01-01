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

    // A persisted sidecar is neither a session nor a broken ledger.
    assert!(l.dir().join(format!("{id}.lock")).is_file());
    let listed = l.list().unwrap();
    assert_eq!(listed.sessions.len(), 1);
    assert!(listed.skipped.is_empty());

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

// --- Hash chain (#85) ---

/// A real ledger (a session with a holdout, three trials and an unseal),
/// committed so the canonical line format and its hashes cannot drift.
const FIXTURE_ID: &str = "s1798022655-a1b9164d";
const FIXTURE_HEAD: &str = "5593aac387ad98bc1e3b5f1eee71d2f1bb94ea10e9f0883fbb487e6c35f3d99b";

fn fixture_text() -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/{FIXTURE_ID}.jsonl")),
    )
    .unwrap()
}

/// A ledger dir holding the fixture's lines, transformed by `edit`.
fn tampered(name: &str, edit: impl FnOnce(&mut Vec<String>)) -> Ledger {
    let l = ledger(name);
    std::fs::create_dir_all(l.dir()).unwrap();
    let mut lines: Vec<String> = fixture_text().lines().map(String::from).collect();
    edit(&mut lines);
    let mut text = lines.join("\n");
    text.push('\n');
    std::fs::write(l.dir().join(format!("{FIXTURE_ID}.jsonl")), text).unwrap();
    l
}

fn load_err(l: &Ledger) -> String {
    let path = l.dir().join(format!("{FIXTURE_ID}.jsonl"));
    let before = std::fs::read(&path).unwrap();
    let err = l.load(FIXTURE_ID).unwrap_err();
    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "verifying must not modify the ledger"
    );
    err
}

fn strip_prev(line: &str) -> String {
    let mut v: Value = serde_json::from_str(line).unwrap();
    v.as_object_mut().unwrap().remove("prev").unwrap();
    serde_json::to_string(&v).unwrap()
}

#[test]
fn the_chain_format_is_pinned_by_a_fixture() {
    use sig_mcp::session::{chain_genesis, ledger_line, line_hash, Event};

    assert_eq!(
        chain_genesis(),
        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
        "the first line's prev is blake3 of the empty string"
    );
    // The chain hashes the bytes of each line as written; a reader never
    // re-serialises. That matters: serde_json does not parse every f64
    // back to the same bits, so re-serialising a trial line can change it.
    let text = fixture_text();
    let mut expected_prev = chain_genesis();
    for (i, line) in text.lines().enumerate() {
        let mut v: Value = serde_json::from_str(line).unwrap();
        let prev = v.as_object_mut().unwrap().remove("prev").unwrap();
        assert_eq!(prev, expected_prev.as_str());
        // `prev` is always the first key, followed by the event tag.
        assert!(line.starts_with(&format!("{{\"prev\":\"{expected_prev}\",\"event\":")));
        let event: Event = serde_json::from_value(v).unwrap();
        if i == 0 {
            // The start line has no floats, so the writer's exact output
            // is pinned here.
            assert_eq!(ledger_line(&event, Some(&expected_prev)).unwrap(), line);
        }
        expected_prev = line_hash(line);
    }
    assert_eq!(expected_prev, FIXTURE_HEAD);

    let l = Ledger::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures"));
    let session = l.load(FIXTURE_ID).unwrap();
    assert!(session.chain.chained);
    assert_eq!(session.chain.head, FIXTURE_HEAD);
    assert_eq!(session.trials.len(), 3);
    let report = l.report(FIXTURE_ID).unwrap();
    assert_eq!(report.ledger_chain, "chained");
    assert_eq!(report.ledger_head.as_deref(), Some(FIXTURE_HEAD));
}

#[test]
fn new_ledgers_are_chained_and_report_their_head() {
    let l = ledger("chain-new");
    let ws = Workspace::new(repo());
    let id = l.start(None, None, None, None).unwrap().session_id;
    assert_eq!(
        l.report(&id).unwrap().ledger_head.unwrap(),
        sig_mcp::session::line_hash(
            std::fs::read_to_string(l.dir().join(format!("{id}.jsonl")))
                .unwrap()
                .trim_end()
        )
    );
    for body in ["  emit ret(prices, n)", "  emit ret(prices, 10)"] {
        l.backtest(&id, &ws, &strategy(body, None), Dataset::Sample, 1)
            .unwrap();
    }
    let text = std::fs::read_to_string(l.dir().join(format!("{id}.jsonl"))).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let mut prev = sig_mcp::session::chain_genesis();
    for (line, v) in lines.iter().zip(ledger_lines(&l, &id)) {
        assert_eq!(v["prev"], prev.as_str());
        prev = sig_mcp::session::line_hash(line);
    }
    let report = l.report(&id).unwrap();
    assert_eq!(report.ledger_chain, "chained");
    assert_eq!(report.ledger_head.as_deref(), Some(prev.as_str()));
    assert!(report.note.contains("ledger_head"));
    assert_eq!(l.list().unwrap().sessions[0].ledger_chain, "chained");
}

#[test]
fn editing_a_line_breaks_the_chain() {
    let l = tampered("chain-edit", |lines| {
        // Lower trial 2's Sharpe ratio. The JSON stays valid.
        let mut v: Value = serde_json::from_str(&lines[2]).unwrap();
        v["stats"]["sharpe"] = Value::from(-0.5);
        lines[2] = serde_json::to_string(&v).unwrap();
    });
    let err = load_err(&l);
    assert!(err.contains(":4: ledger hash chain broken"), "{err}");
    assert!(l.report(FIXTURE_ID).is_err());
}

#[test]
fn deleting_a_line_breaks_the_chain() {
    let l = tampered("chain-delete", |lines| {
        lines.remove(2);
    });
    let err = load_err(&l);
    assert!(err.contains(":3: ledger hash chain broken"), "{err}");

    // Deleting the first line is caught too: the new first line's prev is
    // not the genesis hash.
    let l = tampered("chain-delete-first", |lines| {
        lines.remove(0);
    });
    let err = load_err(&l);
    assert!(err.contains(":1: ledger hash chain broken"), "{err}");
    assert!(err.contains("deleted from the start"), "{err}");
}

#[test]
fn reordering_lines_breaks_the_chain() {
    let l = tampered("chain-reorder", |lines| lines.swap(1, 2));
    let err = load_err(&l);
    assert!(err.contains(":2: ledger hash chain broken"), "{err}");
}

#[test]
fn inserting_a_line_breaks_the_chain() {
    let l = tampered("chain-insert", |lines| {
        let copy = lines[2].clone();
        lines.insert(3, copy);
    });
    let err = load_err(&l);
    assert!(err.contains(":4: ledger hash chain broken"), "{err}");
}

#[test]
fn stripping_prev_from_some_lines_breaks_the_chain() {
    let l = tampered("chain-mixed", |lines| lines[3] = strip_prev(&lines[3]));
    let err = load_err(&l);
    assert!(err.contains(":4:"), "{err}");
    assert!(err.contains("mixed"), "{err}");
}

#[test]
fn a_broken_ledger_is_listed_as_skipped() {
    let l = tampered("chain-list", |lines| lines.swap(1, 2));
    let out = l.list().unwrap();
    assert!(out.sessions.is_empty());
    assert_eq!(out.skipped.len(), 1);
    assert!(out.skipped[0].error.contains("hash chain broken"));
}

#[test]
fn cutting_lines_from_the_end_is_caught_only_by_the_head() {
    // A known limit of any hash chain: the shorter ledger is still a valid
    // chain. Only a head hash quoted elsewhere reveals the cut.
    let l = tampered("chain-truncate", |lines| {
        lines.truncate(3);
    });
    let session = l.load(FIXTURE_ID).unwrap();
    assert!(session.chain.chained);
    assert_eq!(session.trials.len(), 2);
    assert_ne!(session.chain.head, FIXTURE_HEAD);
}

#[test]
fn old_unchained_ledgers_load_and_stay_unchained() {
    let ws = Workspace::new(repo());
    let l = tampered("chain-legacy", |lines| {
        // Drop the unseal so the session is still open, and remove every
        // prev, as a ledger written before the chain looks.
        lines.pop();
        for line in lines.iter_mut() {
            *line = strip_prev(line);
        }
    });
    let session = l.load(FIXTURE_ID).unwrap();
    assert!(!session.chain.chained);
    assert_eq!(session.trials.len(), 3);
    let report = l.report(FIXTURE_ID).unwrap();
    assert_eq!(report.ledger_chain, "unchained");
    assert_eq!(report.ledger_head, None);
    assert!(report.note.contains("predates the hash chain"));
    assert_eq!(l.list().unwrap().sessions[0].ledger_chain, "unchained");

    // Appending keeps it unchained rather than mixing the two forms.
    l.backtest(
        FIXTURE_ID,
        &ws,
        &strategy("  emit ret(prices, 7)", None),
        Dataset::Sample,
        1,
    )
    .unwrap();
    let lines = ledger_lines(&l, FIXTURE_ID);
    assert_eq!(lines.len(), 5);
    assert!(lines.iter().all(|v| v.get("prev").is_none()));
    assert_eq!(l.report(FIXTURE_ID).unwrap().trials, 4);
}

#[test]
fn annual_basis_survives_restart_and_conflicts_leave_the_holdout_sealed() {
    let l = ledger("basis");
    let ws = Workspace::new(repo());
    let base = strategy("  emit ret(prices, n)", None);
    let declared = |n: &str| {
        StrategyInput::Source(
            source_of(&base).replace("n = 5", &format!("n = 5\n  periods_per_year = {n}")),
        )
    };
    assert!(l
        .start_with_periods(None, None, None, None, Some(0))
        .is_err());
    for n in ["0", "1.5"] {
        assert!(sig_mcp::core::backtest(&ws, &declared(n), Dataset::Sample, 1, 0.).is_err());
    }
    let standalone =
        sig_mcp::core::backtest(&ws, &declared("365"), Dataset::Sample, 1, 0.).unwrap();
    assert_eq!(standalone.provenance.periods_per_year, 365);
    let id = l
        .start_with_periods(None, None, Some("2024-05-01".into()), None, Some(365))
        .unwrap()
        .session_id;
    let l = Ledger::new(l.dir().to_owned());
    let first = l.backtest(&id, &ws, &base, Dataset::Sample, 1).unwrap();
    assert_eq!(first.provenance.periods_per_year, 365);
    let same = l
        .backtest(&id, &ws, &declared("365"), Dataset::Sample, 1)
        .unwrap();
    assert_eq!(same.metrics.sharpe_ratio, first.metrics.sharpe_ratio);
    let read = || std::fs::read(l.dir().join(format!("{id}.jsonl"))).unwrap();
    let before = read();
    for (strategy, request) in [(&base, Some(252)), (&declared("252"), None)] {
        assert!(l
            .backtest_with_periods(&id, &ws, strategy, Dataset::Sample, 1, request)
            .unwrap_err()
            .contains("conflicting"));
        assert_eq!(read(), before);
        assert!(l
            .unseal_with_periods(&id, &ws, strategy, Dataset::Sample, request)
            .unwrap_err()
            .contains("conflicting"));
        assert_eq!(read(), before);
        assert_eq!(l.report(&id).unwrap().holdout_state, "sealed");
    }
    let out = l.unseal(&id, &ws, &base, Dataset::Sample).unwrap();
    assert_eq!(out.record.provenance.periods_per_year, 365);
    let h = out.record.result;
    assert!((h.sharpe_ratio - h.stats.sharpe * 365f64.sqrt()).abs() < 1e-12);
    assert!(l.unseal(&id, &ws, &base, Dataset::Sample).is_err());
    assert_eq!(l.report(&id).unwrap().periods_per_year, 365);
    assert_eq!(l.list().unwrap().sessions[0].periods_per_year, 365);
    let old = Ledger::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures"));
    assert_eq!(old.report(FIXTURE_ID).unwrap().periods_per_year, 252);
}

#[test]
fn mixed_basis_ledger_cannot_be_extended() {
    let l = ledger("mixed");
    let ws = Workspace::new(repo());
    let id = l
        .start_with_periods(None, None, Some("2024-05-01".into()), None, Some(365))
        .unwrap()
        .session_id;
    let input = strategy("  emit ret(prices, n)", None);
    l.backtest(&id, &ws, &input, Dataset::Sample, 1).unwrap();
    let path = l.dir().join(format!("{id}.jsonl"));
    let original = std::fs::read_to_string(&path).unwrap();
    let (prefix, trial) = original.split_once('\n').unwrap();
    let mixed = format!(
        "{prefix}\n{}",
        trial.replace("\"periods_per_year\":365", "\"periods_per_year\":252")
    );
    assert_ne!(original, mixed);
    std::fs::write(&path, &mixed).unwrap();
    assert!(l
        .unseal(&id, &ws, &input, Dataset::Sample)
        .unwrap_err()
        .contains("conflicting"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), mixed);
}

#[test]
fn two_servers_cannot_both_unseal() {
    let l = ledger("race365");
    let id = l
        .start_with_periods(None, None, Some("2024-05-01".into()), None, Some(365))
        .unwrap()
        .session_id;
    assert_eq!(ledger_lines(&l, &id)[0]["event"], "session_started_v2");
    let gate = std::sync::Barrier::new(2);
    let race = || {
        let other = Ledger::new(l.dir().to_owned());
        gate.wait();
        other.unseal(
            &id,
            &Workspace::new(repo()),
            &strategy("  emit ret(prices, n)", None),
            Dataset::Sample,
        )
    };
    std::thread::scope(|scope| {
        let a = scope.spawn(race);
        let b = scope.spawn(race);
        let results = [a.join().unwrap(), b.join().unwrap()];
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        assert!(results
            .into_iter()
            .find_map(Result::err)
            .unwrap()
            .contains("already unsealed"));
    });
    assert_eq!(ledger_lines(&l, &id).len(), 2);
}

#[test]
fn session_report_uses_effective_trials_and_shows_raw_side_by_side() {
    let l = ledger("effective_trials");
    let ws = Workspace::new(repo());
    let id = l.start(None, None, None, None).unwrap().session_id;

    for _ in 0..3 {
        l.backtest(
            &id,
            &ws,
            &strategy("  emit ret(prices, 5)", None),
            Dataset::Sample,
            1,
        )
        .unwrap();
    }

    let report = l.report(&id).unwrap();
    assert_eq!(report.trials, 3);
    assert_eq!(report.deflated_trial_count_basis, "effective");
    assert!(
        report.effective_trials >= 1.0 && report.effective_trials < 1.05,
        "identical trials should yield effective_trials near 1, got {}",
        report.effective_trials
    );
    assert!(report.expected_max_sharpe_per_period <= report.expected_max_sharpe_per_period_raw);
    let best = report.best_trial.unwrap();
    assert!(best.deflated_sharpe_ratio >= best.deflated_sharpe_ratio_raw);
    assert!(!report.deflated_trial_count_reason.is_empty());
}

#[test]
fn session_report_falls_back_to_raw_when_ledger_lacks_sketches() {
    let l = ledger("legacy_no_sketch");
    let ws = Workspace::new(repo());
    let id = l.start(None, None, None, None).unwrap().session_id;

    l.backtest(
        &id,
        &ws,
        &strategy("  emit ret(prices, 5)", None),
        Dataset::Sample,
        1,
    )
    .unwrap();
    l.backtest(
        &id,
        &ws,
        &strategy("  emit -ret(prices, 3)", None),
        Dataset::Sample,
        1,
    )
    .unwrap();

    // Rewrite ledger removing `return_sketch` while keeping the hash chain valid.
    let path = l.dir().join(format!("{id}.jsonl"));
    let raw = std::fs::read_to_string(&path).unwrap();
    let mut prev = sig_mcp::session::chain_genesis();
    let mut rebuilt = String::new();
    for line in raw.lines() {
        let mut v: serde_json::Value = serde_json::from_str(line).unwrap();
        let obj = v.as_object_mut().unwrap();
        obj.remove("return_sketch");
        obj.insert("prev".to_string(), serde_json::Value::String(prev));
        let encoded = serde_json::to_string(&v).unwrap();
        prev = sig_mcp::session::line_hash(&encoded);
        rebuilt.push_str(&encoded);
        rebuilt.push('\n');
    }
    std::fs::write(&path, rebuilt).unwrap();

    let report = l.report(&id).unwrap();
    assert_eq!(report.trials, 2);
    assert_eq!(report.deflated_trial_count_basis, "raw");
    assert_eq!(report.effective_trials, 2.0);
    assert_eq!(
        report.expected_max_sharpe_per_period,
        report.expected_max_sharpe_per_period_raw
    );
    let best = report.best_trial.unwrap();
    assert_eq!(best.deflated_sharpe_ratio, best.deflated_sharpe_ratio_raw);
    assert!(report
        .deflated_trial_count_reason
        .contains("return sketches"));
    assert!(report.pbo.probability.is_some());
    assert_eq!(report.pbo.trials_used, 2);
}

#[test]
fn session_report_pbo_low_for_dominant_strategy() {
    let l = ledger("pbo_dominant");
    let ws = Workspace::new(repo());
    let id = l.start(None, None, None, None).unwrap().session_id;

    for _ in 0..5 {
        l.backtest(
            &id,
            &ws,
            &strategy("  emit ret(prices, 5)", None),
            Dataset::Sample,
            1,
        )
        .unwrap();
    }

    // Replace the sidecar with deterministic series where trial 1 strongly
    // dominates in every split and trials 2..=5 are zero-mean oscillations.
    let report_before = l.report(&id).unwrap();
    let sidecar_path = l.dir().join(format!("{id}.returns.jsonl"));
    let orig_lines: Vec<serde_json::Value> = std::fs::read_to_string(&sidecar_path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let t_len = orig_lines[0]["returns"].as_array().unwrap().len();
    let mut rebuilt = String::new();
    for (idx, mut rec) in orig_lines.into_iter().enumerate() {
        let series: Vec<f64> = (0..t_len)
            .map(|t| {
                let wave = ((t as f64 * (idx as f64 + 1.3)).sin()) * 0.01;
                if idx == 0 {
                    0.02 + wave * 0.25
                } else {
                    wave
                }
            })
            .collect();
        rec["returns"] = serde_json::json!(series);
        rebuilt.push_str(&serde_json::to_string(&rec).unwrap());
        rebuilt.push('\n');
    }
    std::fs::write(&sidecar_path, rebuilt).unwrap();

    let report = l.report(&id).unwrap();
    assert_eq!(report.trials, report_before.trials);
    assert_eq!(report.pbo.trials_used, 5);
    assert_eq!(report.pbo.splits_used, 10);
    assert_eq!(report.pbo.combinations, 252);
    assert_eq!(report.pbo.periods_used, t_len);
    assert!(report.pbo.unavailable_reason.is_none());
    let p = report.pbo.probability.unwrap();
    assert!(p < 0.05, "dominant strategy should have low PBO, got {p}");

    // Sidecar must never show up as a skipped/corrupt session in Ledger::list().
    let listed = l.list().unwrap();
    assert!(
        listed.skipped.is_empty(),
        "sidecar leaked into skipped: {:?}",
        listed.skipped
    );
    assert_eq!(listed.sessions.len(), 1);
}

#[test]
fn session_report_pbo_near_half_for_pure_noise() {
    let l = ledger("pbo_noise");
    let ws = Workspace::new(repo());
    let id = l.start(None, None, None, None).unwrap().session_id;

    for _ in 0..6 {
        l.backtest(
            &id,
            &ws,
            &strategy("  emit ret(prices, 5)", None),
            Dataset::Sample,
            1,
        )
        .unwrap();
    }

    // Deterministic Box-Muller pseudo-Gaussian noise (same style as rigor.rs).
    let sidecar_path = l.dir().join(format!("{id}.returns.jsonl"));
    let orig_lines: Vec<serde_json::Value> = std::fs::read_to_string(&sidecar_path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let t_len = orig_lines[0]["returns"].as_array().unwrap().len();
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next_u = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((seed >> 11) as f64 / (1u64 << 53) as f64).max(1e-12)
    };
    let mut rebuilt = String::new();
    for mut rec in orig_lines {
        let series: Vec<f64> = (0..t_len)
            .map(|_| {
                let u1 = next_u();
                let u2 = next_u();
                (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos() * 0.01
            })
            .collect();
        rec["returns"] = serde_json::json!(series);
        rebuilt.push_str(&serde_json::to_string(&rec).unwrap());
        rebuilt.push('\n');
    }
    std::fs::write(&sidecar_path, rebuilt).unwrap();

    let report = l.report(&id).unwrap();
    let p = report.pbo.probability.unwrap();
    assert!(
        (0.2..=0.8).contains(&p),
        "pure-noise trials should yield PBO near 0.5, got {p}"
    );
}

#[test]
fn session_report_pbo_unavailable_for_legacy_ledger_without_sidecar() {
    let l = ledger("pbo_legacy_no_sidecar");
    let ws = Workspace::new(repo());
    let id = l.start(None, None, None, None).unwrap().session_id;

    l.backtest(
        &id,
        &ws,
        &strategy("  emit ret(prices, 5)", None),
        Dataset::Sample,
        1,
    )
    .unwrap();
    l.backtest(
        &id,
        &ws,
        &strategy("  emit -ret(prices, 3)", None),
        Dataset::Sample,
        1,
    )
    .unwrap();

    let sidecar_path = l.dir().join(format!("{id}.returns.jsonl"));
    assert!(sidecar_path.is_file());
    std::fs::remove_file(&sidecar_path).unwrap();

    let report = l.report(&id).unwrap();
    assert_eq!(report.trials, 2);
    assert!(report.pbo.probability.is_none());
    assert!(report
        .pbo
        .unavailable_reason
        .as_deref()
        .is_some_and(|r| r.contains("returns.jsonl")));
}

#[test]
fn session_report_pbo_unavailable_when_trials_not_comparable() {
    let l = ledger("pbo_incomparable");
    let ws = Workspace::new(repo());
    let id = l.start(None, None, None, None).unwrap().session_id;

    l.backtest(
        &id,
        &ws,
        &strategy("  emit ret(prices, 5)", None),
        Dataset::Sample,
        1,
    )
    .unwrap();
    // Single trial cannot form a CSCV matrix.
    let one = l.report(&id).unwrap();
    assert!(one.pbo.probability.is_none());
    assert!(one
        .pbo
        .unavailable_reason
        .as_deref()
        .is_some_and(|r| r.contains("fewer than two")));

    // Second trial on a different dataset hash should not be grouped with Sample.
    l.backtest(
        &id,
        &ws,
        &strategy("  emit ret(prices, 5)", None),
        Dataset::Synthetic,
        1,
    )
    .unwrap();
    let two = l.report(&id).unwrap();
    assert_eq!(two.trials, 2);
    assert!(two.pbo.probability.is_none());
    assert!(two
        .pbo
        .unavailable_reason
        .as_deref()
        .is_some_and(|r| r.contains("comparable")));
}

#[test]
fn session_report_survives_corrupt_sidecar_line() {
    let l = ledger("pbo_corrupt_sidecar");
    let ws = Workspace::new(repo());
    let id = l
        .start(Some("corrupt-sidecar".to_string()), None, None, None)
        .unwrap()
        .session_id;

    l.backtest(
        &id,
        &ws,
        &strategy("  emit ret(prices, 5)", None),
        Dataset::Sample,
        1,
    )
    .unwrap();
    l.backtest(
        &id,
        &ws,
        &strategy("  emit ret(prices, 10)", None),
        Dataset::Sample,
        1,
    )
    .unwrap();

    let clean_report = l.report(&id).unwrap();
    let clean_dsr = clean_report
        .best_trial
        .as_ref()
        .unwrap()
        .deflated_sharpe_ratio;
    assert!(clean_report.pbo.probability.is_some());

    // Simulate a process crash mid-append on trial 3: report and PBO stay healthy.
    let sidecar = l.dir().join(format!("{id}.returns.jsonl"));
    let original = std::fs::read_to_string(&sidecar).unwrap();
    std::fs::write(&sidecar, format!("{original}{{\"trial\":3,\"ret")).unwrap();
    let trailing_report = l.report(&id).unwrap();
    assert_eq!(
        trailing_report
            .best_trial
            .as_ref()
            .unwrap()
            .deflated_sharpe_ratio,
        clean_dsr
    );
    assert!(trailing_report.pbo.probability.is_some());

    // Simulate a cut-off line replacing trial 2's record: report still succeeds,
    // DSR is unchanged, and the unavailable reason names the bad line.
    let first_line = original.lines().next().unwrap();
    std::fs::write(
        &sidecar,
        format!("{first_line}\n{{\"trial\":2,\"returns\":[0.0"),
    )
    .unwrap();
    let damaged_report = l.report(&id).unwrap();
    assert_eq!(
        damaged_report
            .best_trial
            .as_ref()
            .unwrap()
            .deflated_sharpe_ratio,
        clean_dsr
    );
    assert!(damaged_report.pbo.probability.is_none());
    let reason = damaged_report
        .pbo
        .unavailable_reason
        .as_deref()
        .expect("expected unavailable_reason mentioning bad sidecar line");
    assert!(
        reason.contains("sidecar line 2"),
        "expected reason to name sidecar line 2, got: {reason}"
    );
}
