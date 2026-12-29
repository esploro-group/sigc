//! Cross-sectional operators work across assets on each date (#4), results do
//! not depend on the column order of the price file (#5), and every `data:`
//! source is loaded and lined up with the prices as of each date.

use std::collections::HashMap;

use polars::prelude::*;
use sig_runtime::{DataLoader, Runtime, SignalPanel};
use sig_types::BacktestPlan;

fn plan_for(body: &str) -> BacktestPlan {
    plan_with_sources(body, "")
}

fn plan_with_sources(body: &str, extra_sources: &str) -> BacktestPlan {
    let source = format!(
        "data:\n  px: load csv from \"unused.csv\"\n{extra_sources}\nsignal s:\n  emit {body}\n"
    );
    let ir = sig_compiler::Compiler::new()
        .compile(&source)
        .unwrap_or_else(|e| panic!("compile failed for {body:?}: {e}"));
    BacktestPlan {
        ir,
        start_date: String::new(),
        end_date: String::new(),
        universe: "default".into(),
        parameters: Default::default(),
    }
}

fn panel(plan: &BacktestPlan, prices: DataFrame) -> SignalPanel {
    Runtime::new()
        .signal_panel_with(plan, prices, &HashMap::new())
        .unwrap_or_else(|e| panic!("run failed: {e}"))
}

/// Equal, counting NaN as equal to NaN.
fn same(a: f64, b: f64) -> bool {
    (a.is_nan() && b.is_nan()) || a == b
}

/// Replace every price after row `t` with different (still positive) values.
fn change_future(prices: &DataFrame, t: usize) -> DataFrame {
    let mut cols: Vec<Column> = Vec::new();
    for c in prices.get_columns() {
        if c.name().as_str() == "date" {
            cols.push(c.clone());
            continue;
        }
        let v: Vec<f64> = c
            .f64()
            .unwrap()
            .into_iter()
            .enumerate()
            .map(|(i, x)| {
                let x = x.unwrap();
                if i > t {
                    x * (1.5 + 0.37 * ((i * 7 + c.name().len()) % 5) as f64)
                } else {
                    x
                }
            })
            .collect();
        cols.push(Column::new(c.name().clone(), v));
    }
    DataFrame::new(cols).unwrap()
}

/// Every expression here is evaluated on the prices, then on the same prices
/// with everything after row `t` changed. No signal or weight on or before
/// `t` may change: a value at `t` must depend only on data up to `t`.
const EXPRESSIONS: &[&str] = &[
    // Cross-sectional (#4): before the fix these normalised each asset over
    // its whole history, so every past value moved with the future.
    "zscore(px)",
    "rank(px)",
    "rank_pct(px)",
    "demean(px)",
    "scale(px)",
    "winsor(px, 0.1)",
    "quantile(px, 0.75)",
    "bucket(px, 3)",
    "median(px)",
    "mad(px)",
    "neutralize(px)",
    "zscore(ret(px, 5))",
    "-zscore(rolling_mean(px, 10))",
    "winsor(zscore(ret(px, 3)), 0.05)",
    // Time-series and element-wise.
    "ret(px, 5)",
    "lag(px, 2)",
    "delta(px, 3)",
    "rolling_mean(px, 10)",
    "rolling_std(px, 10)",
    "rolling_sum(px, 5)",
    "rolling_min(px, 5)",
    "rolling_max(px, 5)",
    "ema(px, 10)",
    "ts_rank(px, 10)",
    "ts_zscore(px, 10)",
    "cumsum(ret(px, 1))",
    "rsi(px, 14)",
    "log(px) * 2.0 - 1.0",
];

#[test]
fn changing_the_future_never_changes_an_earlier_signal() {
    let prices = DataLoader::sample_prices_seeded(80, 7, 11).unwrap();
    for expr in EXPRESSIONS {
        let plan = plan_for(expr);
        let base = panel(&plan, prices.clone());
        for t in [20, 45, 70] {
            let other = panel(&plan, change_future(&prices, t));
            for (j, asset) in base.assets.iter().enumerate() {
                for row in 0..=t {
                    let (a, b) = (base.signals[j][row], other.signals[j][row]);
                    assert!(
                        same(a, b),
                        "{expr}: signal of {asset} at row {row} changed from {a} to {b} \
                         when only rows after {t} changed"
                    );
                    let (a, b) = (base.weights[j][row], other.weights[j][row]);
                    assert!(
                        same(a, b),
                        "{expr}: weight of {asset} at row {row} changed from {a} to {b} \
                         when only rows after {t} changed"
                    );
                }
            }
        }
    }
}

#[test]
fn zscore_uses_the_cross_section_of_each_date() {
    let prices = DataLoader::sample_prices_seeded(30, 5, 3).unwrap();
    let p = panel(&plan_for("zscore(px)"), prices.clone());
    for row in [0, 12, 29] {
        let xs: Vec<f64> = p
            .assets
            .iter()
            .map(|a| prices.column(a).unwrap().f64().unwrap().get(row).unwrap())
            .collect();
        let m = xs.len() as f64;
        let mean = xs.iter().sum::<f64>() / m;
        let sd = (xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (m - 1.0)).sqrt();
        for (j, x) in xs.iter().enumerate() {
            let want = (x - mean) / sd;
            assert!((p.signals[j][row] - want).abs() < 1e-12);
        }
        let total: f64 = (0..xs.len()).map(|j| p.signals[j][row]).sum();
        assert!(total.abs() < 1e-9, "z-scores of a date sum to zero");
    }
}

/// The columns of `prices` in the order `perm` gives (date first).
fn reorder(prices: &DataFrame, perm: &[usize]) -> DataFrame {
    let assets: Vec<String> = prices
        .get_column_names()
        .iter()
        .filter(|n| n.as_str() != "date")
        .map(|s| s.to_string())
        .collect();
    let mut names = vec!["date".to_string()];
    names.extend(perm.iter().map(|&i| assets[i].clone()));
    prices.select(names).unwrap()
}

/// A small deterministic permutation generator (no extra dependencies).
fn permutations(n: usize, count: usize, seed: u64) -> Vec<Vec<usize>> {
    let mut state = seed;
    let mut out = vec![(0..n).rev().collect::<Vec<_>>()];
    for _ in 0..count {
        let mut p: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let j = (state >> 33) as usize % (i + 1);
            p.swap(i, j);
        }
        out.push(p);
    }
    out
}

#[test]
fn shuffling_the_price_columns_gives_identical_results() {
    // Ties in the signal are where column order used to leak in, so include
    // signals that tie: a constant, a bucketed score and a sign.
    let bodies = [
        "zscore(ret(px, 10))",
        "rank(ret(px, 5))",
        "bucket(ret(px, 5), 2)",
        "sign(ret(px, 1))",
        "1.0",
        "winsor(-zscore(rolling_mean(px, 5)), 0.1)",
    ];
    let prices = DataLoader::sample_prices_seeded(90, 8, 5).unwrap();
    for body in bodies {
        let plan = plan_for(body);
        let base_panel = panel(&plan, prices.clone());
        let base = Runtime::new()
            .execute_on_prices(&plan, prices.clone())
            .unwrap();
        for perm in permutations(8, 12, 99) {
            let shuffled = reorder(&prices, &perm);
            let p = panel(&plan, shuffled.clone());
            assert_eq!(p.assets, base_panel.assets, "{body}: asset order");
            for j in 0..p.assets.len() {
                for row in 0..prices.height() {
                    assert!(same(p.signals[j][row], base_panel.signals[j][row]));
                    assert!(same(p.weights[j][row], base_panel.weights[j][row]));
                }
            }
            let report = Runtime::new().execute_on_prices(&plan, shuffled).unwrap();
            assert_eq!(
                report.returns_series, base.returns_series,
                "{body}: returns changed under column order {perm:?}"
            );
            assert_eq!(
                report.metrics.sharpe_ratio.to_bits(),
                base.metrics.sharpe_ratio.to_bits(),
                "{body}: Sharpe changed under column order {perm:?}"
            );
        }
    }
}

#[test]
fn tied_signals_share_the_book_and_missing_signals_are_left_out() {
    // ret(px, 5) is missing for the first five rows: no positions there.
    let prices = DataLoader::sample_prices_seeded(40, 6, 2).unwrap();
    let p = panel(&plan_for("ret(px, 5)"), prices.clone());
    for row in 0..5 {
        assert!(p.weights.iter().all(|w| w[row] == 0.0), "row {row}");
    }
    // A constant signal ties every asset: the book is flat, rather than
    // long and short whichever columns come first and last.
    let p = panel(&plan_for("1.0"), prices);
    assert!(p.weights.iter().flatten().all(|w| *w == 0.0));
}

// ---------------------------------------------------------------------------
// Several data sources
// ---------------------------------------------------------------------------

fn tmp_csv(name: &str, body: &str) -> String {
    let dir = std::env::temp_dir().join(format!("sigc-panel-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    path.to_string_lossy().replace('\\', "/")
}

fn dated_prices() -> DataFrame {
    let dates = [
        "2024-01-02",
        "2024-01-03",
        "2024-01-04",
        "2024-01-05",
        "2024-01-08",
    ];
    df!(
        "date" => dates,
        "D" => [10.0, 11.0, 12.0, 13.0, 14.0],
        "A" => [1.0, 2.0, 3.0, 4.0, 5.0],
        "C" => [7.0, 7.5, 8.0, 8.5, 9.0],
        "B" => [3.0, 3.0, 3.0, 3.0, 3.0],
    )
    .unwrap()
}

#[test]
fn a_second_source_is_loaded_and_neutralises_by_group() {
    // A and B in sector 1, C and D in sector 2.
    let sectors = tmp_csv("sectors.csv", "date,A,B,C,D\n2024-01-01,1,1,2,2\n");
    let plan = plan_with_sources(
        "neutralize(px, by=sector)",
        &format!("  sector: load csv from \"{sectors}\"\n"),
    );
    let p = Runtime::new().signal_panel(&plan, dated_prices()).unwrap();
    assert_eq!(p.assets, ["A", "B", "C", "D"]);
    for row in 0..5 {
        let s = |j: usize| p.signals[j][row];
        assert!(
            (s(0) + s(1)).abs() < 1e-12,
            "sector 1 demeaned on row {row}"
        );
        assert!(
            (s(2) + s(3)).abs() < 1e-12,
            "sector 2 demeaned on row {row}"
        );
    }
    // Row 0: A=1, B=3 -> -1, +1; C=7, D=10 -> -1.5, +1.5.
    assert_eq!(
        (0..4).map(|j| p.signals[j][0]).collect::<Vec<_>>(),
        [-1.0, 1.0, -1.5, 1.5]
    );
}

fn neutralized_by(file: &str, sectors_csv: &str) -> Vec<Vec<f64>> {
    let sectors = tmp_csv(file, sectors_csv);
    let plan = plan_with_sources(
        "neutralize(px, by=sector)",
        &format!("  sector: load csv from \"{sectors}\"\n"),
    );
    Runtime::new()
        .signal_panel(&plan, dated_prices())
        .unwrap()
        .signals
}

fn same_panel(a: &[Vec<f64>], b: &[Vec<f64>]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.len() == y.len()
                && x.iter()
                    .zip(y)
                    .all(|(p, q)| p == q || (p.is_nan() && q.is_nan()))
        })
}

#[test]
fn text_group_labels_neutralise_like_numeric_codes() {
    // GICS codes and the same sectors by name; C changes sector on
    // 2024-01-05. The columns are not in asset order on purpose.
    let numeric = neutralized_by(
        "gics_codes.csv",
        "date,D,A,C,B\n2024-01-01,10,45,10,45\n2024-01-05,10,45,45,45\n",
    );
    let text = neutralized_by(
        "gics_names.csv",
        "date,D,A,C,B\n2024-01-01,Energy,Information Technology,Energy,Information Technology\n\
         2024-01-05,Energy,Information Technology,Information Technology,Information Technology\n",
    );
    assert!(same_panel(&numeric, &text), "{numeric:?} vs {text:?}");
    // Row 0: A=1, B=3 -> -1, +1; C=7, D=10 -> -1.5, +1.5.
    assert_eq!(
        (0..4).map(|j| text[j][0]).collect::<Vec<_>>(),
        [-1.0, 1.0, -1.5, 1.5]
    );
    // Row 3 (2024-01-05): A, B, C in one group, D alone.
    assert_eq!(text[3][3], 0.0);
    assert!(((0..3).map(|j| text[j][3]).sum::<f64>()).abs() < 1e-12);
}

#[test]
fn a_missing_text_group_label_stays_missing() {
    // B has no sector (an empty cell) and D is "NA": both stay missing, as
    // a missing numeric code does, and A and C are demeaned on their own.
    let numeric = neutralized_by("missing_codes.csv", "date,A,B,C,D\n2024-01-01,10,,20,\n");
    let text = neutralized_by(
        "missing_names.csv",
        "date,A,B,C,D\n2024-01-01,Energy,,Financials,NA\n",
    );
    assert!(same_panel(&numeric, &text), "{numeric:?} vs {text:?}");
    for row in 0..5 {
        assert_eq!(text[0][row], 0.0, "A is alone in its group");
        assert!(text[1][row].is_nan(), "B has no group on row {row}");
        assert_eq!(text[2][row], 0.0, "C is alone in its group");
        assert!(text[3][row].is_nan(), "D has no group on row {row}");
    }
}

#[test]
fn a_numeric_source_with_a_stray_text_cell_keeps_its_numbers() {
    // "-" in B is not a label source: the numbers stay numbers (not group
    // codes) and only the "-" cell is missing. A warning names the source.
    let f = tmp_csv(
        "stray_dash.csv",
        "date,A,B,C,D\n2024-01-01,1.5,-,3,40\n2024-01-04,2.5,7,n.a.,40\n",
    );
    let plan = plan_with_sources("f * 1.0", &format!("  f: load csv from \"{f}\"\n"));
    let p = Runtime::new().signal_panel(&plan, dated_prices()).unwrap();
    let col = |j: usize| p.signals[j].clone();
    assert_eq!(col(0), [1.5, 1.5, 2.5, 2.5, 2.5]);
    assert!(
        col(1)[..2].iter().all(|v| v.is_nan()),
        "the - cell is missing"
    );
    assert_eq!(&col(1)[2..], [7.0, 7.0, 7.0]);
    assert_eq!(&col(2)[..2], [3.0, 3.0]);
    assert!(
        col(2)[2..].iter().all(|v| v.is_nan()),
        "the n.a. cell is missing"
    );
    assert_eq!(col(3), [40.0; 5]);
}

#[test]
fn a_second_source_is_used_as_of_each_date() {
    // `f` changes on 2024-01-05; before then it is 1 for every asset.
    // E is not traded, and D is not in the file (so it stays missing).
    let f = tmp_csv(
        "f.csv",
        "date,A,B,C,E\n2024-01-03,1,1,1,9\n2024-01-05,2,4,8,9\n",
    );
    let plan = plan_with_sources("f * 1.0", &format!("  f: load csv from \"{f}\"\n"));
    let p = Runtime::new().signal_panel(&plan, dated_prices()).unwrap();
    let col = |j: usize| p.signals[j].clone();
    // Nothing is known on 2024-01-02, before the first row of `f`.
    assert!(col(0)[0].is_nan());
    assert_eq!(&col(0)[1..], [1.0, 1.0, 2.0, 2.0]);
    assert_eq!(&col(1)[1..], [1.0, 1.0, 4.0, 4.0]);
    assert_eq!(&col(2)[1..], [1.0, 1.0, 8.0, 8.0]);
    assert!(col(3).iter().all(|v| v.is_nan()), "D is not in the file");
}

#[test]
fn a_missing_second_source_is_an_error_naming_it() {
    let plan = plan_with_sources(
        "neutralize(px, by=sector)",
        "  sector: load csv from \"does/not/exist.csv\"\n",
    );
    let err = Runtime::new()
        .signal_panel(&plan, dated_prices())
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("sector") && err.contains("does/not/exist.csv"),
        "{err}"
    );
}
