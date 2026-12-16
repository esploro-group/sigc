//! Numeric literals and unary minus must compile to real IR nodes and run
//! (#2). Before the fix a literal had no IR node, so `prices * 1.0` failed
//! with "Missing input node", and `-x` became a one-input `Mul`.

use sig_runtime::{DataLoader, Runtime};
use sig_types::{BacktestPlan, Operator};

fn run_signal(body: &str) -> sig_types::BacktestReport {
    let source = format!("data:\n  prices: load csv from \"unused.csv\"\n\nsignal s:\n{body}\n");
    let ir = sig_compiler::Compiler::new()
        .compile(&source)
        .unwrap_or_else(|e| panic!("compile failed for {body:?}: {e}"));
    let plan = BacktestPlan {
        ir,
        start_date: String::new(),
        end_date: String::new(),
        universe: "default".into(),
        parameters: Default::default(),
    };
    let prices = DataLoader::sample_prices_seeded(120, 6, 7).unwrap();
    Runtime::new()
        .execute_on_prices(&plan, prices)
        .unwrap_or_else(|e| panic!("run failed for {body:?}: {e}"))
}

#[test]
fn literal_times_series_runs() {
    let report = run_signal("  emit prices * 1.0");
    assert!(report.metrics.sharpe_ratio.is_finite());
}

#[test]
fn literal_on_the_left_runs() {
    let report = run_signal("  emit 0.5 * ret(prices, periods=5)");
    assert!(report.metrics.sharpe_ratio.is_finite());
}

#[test]
fn unary_minus_runs_and_flips_the_signal() {
    let pos = run_signal("  emit ret(prices, periods=5)");
    let neg = run_signal("  emit -ret(prices, periods=5)");
    // Negating the signal swaps the long and short books.
    assert!(
        (pos.metrics.total_return - neg.metrics.total_return).abs() > 1e-9,
        "negated signal should trade differently"
    );
}

#[test]
fn constant_signal_runs() {
    let report = run_signal("  emit 1.0");
    assert!(report.metrics.total_return.is_finite());
}

#[test]
fn literals_lower_to_const_and_minus_to_neg() {
    let ir = sig_compiler::Compiler::new()
        .compile("data:\n  prices: load csv from \"x.csv\"\n\nsignal s:\n  emit -(prices * 2.5)\n")
        .unwrap();
    assert!(ir
        .nodes
        .iter()
        .any(|n| n.operator == Operator::Const { value: 2.5 } && n.inputs.is_empty()));
    let neg = ir
        .nodes
        .iter()
        .find(|n| n.operator == Operator::Neg)
        .expect("unary minus should lower to Neg");
    assert_eq!(neg.inputs.len(), 1);
    // Every input of every node refers to a node, a param or a data source.
    let known: std::collections::HashSet<u64> = ir.nodes.iter().map(|n| n.id).collect();
    let preassigned = (ir.metadata.parameters.len() + ir.metadata.data_sources.len()) as u64;
    for n in &ir.nodes {
        for i in &n.inputs {
            assert!(known.contains(i) || *i < preassigned, "dangling input {i}");
        }
    }
}
