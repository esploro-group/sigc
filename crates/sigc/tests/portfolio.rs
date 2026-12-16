//! The `portfolio` block decides what is traded (#3): the signal it names,
//! the `long_short` fractions and the `backtest from .. to ..` range. Before
//! the fix it was parsed and ignored: the runtime traded the first emitted
//! signal, 20% per side, over a hard-coded 2020-2024 window.

use sig_runtime::{DataLoader, Runtime};
use sig_types::{BacktestPlan, BacktestReport, Ir};

const SAMPLE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../docs/examples/data/sample_prices.csv"
);

fn compile(source: &str) -> Result<Ir, String> {
    sig_compiler::Compiler::new()
        .compile(source)
        .map_err(|e| e.to_string())
}

fn run_synthetic(source: &str) -> BacktestReport {
    let ir = compile(source).unwrap();
    let prices = DataLoader::sample_prices_seeded(200, 10, 11).unwrap();
    Runtime::new()
        .execute_on_prices(&BacktestPlan::for_ir(&ir), prices)
        .unwrap()
}

fn program(signals: &str, portfolio: &str) -> String {
    format!("data:\n  prices: load csv from \"{SAMPLE}\"\n\n{signals}\n{portfolio}")
}

const MOMENTUM: &str = "signal mom:\n  emit ret(prices, 5)\n";

#[test]
fn long_short_fractions_change_the_weights() {
    let narrow = run_synthetic(&program(
        MOMENTUM,
        "portfolio main:\n  weights = rank(mom).long_short(top=0.2, bottom=0.2)\n",
    ));
    let wide = run_synthetic(&program(
        MOMENTUM,
        "portfolio main:\n  weights = rank(mom).long_short(top=0.4, bottom=0.4)\n",
    ));
    assert_ne!(narrow.returns_series, wide.returns_series);
    let wide_positional = run_synthetic(&program(
        MOMENTUM,
        "portfolio main:\n  weights = mom.long_short(0.4, 0.4)\n",
    ));
    assert_eq!(wide.returns_series, wide_positional.returns_series);
}

#[test]
fn the_portfolio_trades_the_signal_it_names() {
    let two = "signal up:\n  emit ret(prices, 5)\n\nsignal down:\n  emit -ret(prices, 5)\n";
    let trades_down = run_synthetic(&program(
        two,
        "portfolio main:\n  weights = rank(down).long_short(top=0.2, bottom=0.2)\n",
    ));
    let only_down = run_synthetic(&program(
        "signal down:\n  emit -ret(prices, 5)\n",
        "portfolio main:\n  weights = rank(down).long_short(top=0.2, bottom=0.2)\n",
    ));
    let only_up = run_synthetic(&program(
        "signal up:\n  emit ret(prices, 5)\n",
        "portfolio main:\n  weights = rank(up).long_short(top=0.2, bottom=0.2)\n",
    ));
    assert_eq!(trades_down.returns_series, only_down.returns_series);
    assert_ne!(trades_down.returns_series, only_up.returns_series);
}

#[test]
fn an_expression_can_be_traded_directly() {
    let ir = compile(&program(
        MOMENTUM,
        "portfolio main:\n  weights = (mom * 2).long_short(top=0.3, bottom=0.3)\n",
    ))
    .unwrap();
    let spec = ir.metadata.portfolio.unwrap();
    assert_eq!(spec.output, 1, "the traded expression becomes a new output");
    assert_eq!((spec.long_pct, spec.short_pct), (0.3, 0.3));
}

#[test]
fn the_backtest_range_comes_from_the_source() {
    let source = program(
        MOMENTUM,
        "portfolio main:\n  weights = rank(mom).long_short(top=0.2, bottom=0.2)\n  backtest from 2024-03-01 to 2024-03-31\n",
    );
    let ir = compile(&source).unwrap();
    let plan = BacktestPlan::for_ir(&ir);
    assert_eq!(plan.start_date, "2024-03-01");
    assert_eq!(plan.end_date, "2024-03-31");
    let march = Runtime::new().run_ir(&ir).unwrap();

    let whole = compile(&program(
        MOMENTUM,
        "portfolio main:\n  weights = rank(mom).long_short(top=0.2, bottom=0.2)\n",
    ))
    .unwrap();
    let plan = BacktestPlan::for_ir(&whole);
    assert!(plan.start_date.is_empty() && plan.end_date.is_empty());
    let all = Runtime::new().run_ir(&whole).unwrap();
    assert!(
        march.returns_series.len() < 25 && all.returns_series.len() > 100,
        "march: {} periods, whole file: {}",
        march.returns_series.len(),
        all.returns_series.len()
    );
}

#[test]
fn a_program_without_a_portfolio_uses_the_whole_file() {
    let ir = compile(&program(MOMENTUM, "")).unwrap();
    assert!(ir.metadata.portfolio.is_none());
    let report = Runtime::new().run_ir(&ir).unwrap();
    assert!(report.returns_series.len() > 100);
}

#[test]
fn unsupported_portfolio_features_are_compile_errors() {
    let cases = [
        (
            "portfolio p:\n  weights = rank(mom).long_short(top=0.2, bottom=0.2)\n  costs = tc.bps(5)\n",
            "`costs`",
        ),
        (
            "portfolio p:\n  weights = rank(mom).long_short(top=0.2, bottom=0.2)\n  backtest rebal=5d from 2024-01-01 to 2024-12-31\n",
            "rebal=5d",
        ),
        (
            "portfolio p:\n  weights = rank(mom).long_short(top=0.2, bottom=0.2)\n  backtest benchmark=SPY from 2024-01-01 to 2024-12-31\n",
            "benchmark=SPY",
        ),
        (
            "portfolio p:\n  weights = scale_vol(mom, target_ann_vol=0.1)\n",
            "weights must be",
        ),
        (
            "portfolio p:\n  weights = rank(mom).long_short(top=0.2, bottom=0.2, cap=0.02)\n",
            "unknown keyword 'cap'",
        ),
        (
            "portfolio p:\n  weights = rank(mom).long_short(top=0.6, bottom=0.6)\n",
            "at most 1",
        ),
        (
            "portfolio p:\n  weights = rank(mom).long_short(top=0.2, bottom=0.2)\n  backtest from 2024-12-31 to 2024-01-01\n",
            "starts",
        ),
        (
            "portfolio p:\n  weights = rank(mom).long_short(top=0.2, bottom=0.2)\n\nportfolio q:\n  weights = rank(mom).long_short(top=0.2, bottom=0.2)\n",
            "only one portfolio",
        ),
    ];
    for (portfolio, want) in cases {
        match compile(&program(MOMENTUM, portfolio)) {
            Ok(_) => panic!("should not compile:\n{portfolio}"),
            Err(e) => assert!(e.contains(want), "expected {want:?} in: {e}"),
        }
    }
}

#[test]
fn a_leaky_traded_expression_is_rejected() {
    let e = compile(&program(
        MOMENTUM,
        "portfolio main:\n  weights = lag(prices, -1).long_short(top=0.2, bottom=0.2)\n",
    ))
    .unwrap_err();
    assert!(e.contains("look-ahead"), "{e}");
}
