//! Long-format weights of `run_backtest`: the row cap and the provenance hash.

use std::path::{Path, PathBuf};

use sig_mcp::core::{backtest, cap_weight_rows, Dataset, StrategyInput, Workspace};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn strategy() -> StrategyInput {
    StrategyInput::Source(
        "data:\n  prices: load csv from \"x.csv\"\n\nparams:\n  n = 5\n\nsignal s:\n  emit ret(prices, 5)\n"
            .to_string(),
    )
}

#[test]
fn weights_are_capped_and_report_the_total() {
    let ws = Workspace::new(repo());
    let out = backtest(&ws, &strategy(), Dataset::Sample, 1, 0.0).unwrap();
    assert!(out.weights_total_rows > 2);
    let total = out.weights_total_rows;
    assert!(!out.weights_truncated);

    let capped = cap_weight_rows(out, 2);
    assert_eq!(capped.weights.len(), 2);
    assert!(capped.weights_truncated);
    assert_eq!(capped.weights_total_rows, total);
}

#[test]
fn weights_rows_carry_the_report_provenance_hash() {
    let ws = Workspace::new(repo());
    let out = backtest(&ws, &strategy(), Dataset::Sample, 1, 0.0).unwrap();
    assert!(!out.weights.is_empty());
    assert!(!out.provenance_hash.is_empty());
    assert!(out
        .weights
        .iter()
        .all(|w| w.provenance == out.provenance_hash));
}
