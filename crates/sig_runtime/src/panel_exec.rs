//! Panel execution: evaluate an IR graph over a dates x assets panel.
//!
//! Every node's value is either a scalar (a literal, a `params` value, or
//! arithmetic on them) or a panel: one column per asset, one row per date,
//! with `NaN` for a missing value. Operators fall into two kinds:
//!
//! - **Time-series and element-wise operators** (`ret`, `rolling_mean`,
//!   `+`, `log`, ...) run down each asset's column, through the same kernels
//!   as `Engine`.
//! - **Cross-sectional operators** (`rank`, `rank_pct`, `zscore`, `demean`,
//!   `scale`, `winsor`, `quantile`, `bucket`, `median`, `mad`, `neutralize`,
//!   `long_short`) run across the assets of each date, using only that date's
//!   values. Missing values are left out of the cross-section and stay
//!   missing.
//!
//! Nothing in a cross-sectional operator reads another date, so a signal's
//! value at date `t` depends only on data up to `t` (given causal time-series
//! kernels); `crates/sigc/tests/prefix.rs` checks this for every operator.
//!
//! Assets are kept in a canonical order (sorted by name) by the caller, and
//! no operator here depends on the order of the assets, so results do not
//! depend on the column order of the input files.

use std::collections::HashMap;

use polars::prelude::*;
use sig_types::{Ir, IrNode, Operator, Result, SigcError};

use crate::engine::Engine;

/// The value of one node.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Scalar(f64),
    /// Asset-major: `cols[asset][row]`.
    Panel(Vec<Vec<f64>>),
}

impl Value {
    /// The panel this value stands for, repeating a scalar.
    pub fn to_panel(&self, n_assets: usize, n_rows: usize) -> Vec<Vec<f64>> {
        match self {
            Value::Scalar(v) => vec![vec![*v; n_rows]; n_assets],
            Value::Panel(p) => p.clone(),
        }
    }
}

/// The inputs of a panel evaluation: each `data:` source as a panel over the
/// same assets and dates.
pub struct PanelInputs {
    pub n_assets: usize,
    pub n_rows: usize,
    /// Source name -> asset-major panel.
    pub sources: HashMap<String, Vec<Vec<f64>>>,
}

/// Whether an operator works across the assets of each date.
pub fn is_cross_sectional(op: &Operator) -> bool {
    matches!(
        op,
        Operator::Rank
            | Operator::RankPct
            | Operator::Zscore
            | Operator::Scale
            | Operator::Demean
            | Operator::Winsor { .. }
            | Operator::Neutralize { .. }
            | Operator::Quantile { .. }
            | Operator::Bucket { .. }
            | Operator::Median
            | Operator::Mad
            | Operator::LongShort { .. }
    )
}

fn series_to_vec(s: &Series, n_rows: usize) -> Result<Vec<f64>> {
    let f = s
        .cast(&DataType::Float64)
        .map_err(|e| SigcError::Runtime(format!("Cast to f64 failed: {}", e)))?;
    let ca = f
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast to f64 failed: {}", e)))?;
    let mut v: Vec<f64> = ca.into_iter().map(|x| x.unwrap_or(f64::NAN)).collect();
    if v.len() == 1 && n_rows > 1 {
        v = vec![v[0]; n_rows];
    }
    v.resize(n_rows, f64::NAN);
    Ok(v)
}

/// Evaluate `ir` over the panel inputs and return its outputs, in
/// `ir.outputs` order.
pub fn execute_panel(ir: &Ir, inputs: &PanelInputs) -> Result<Vec<Value>> {
    let (n_assets, n_rows) = (inputs.n_assets, inputs.n_rows);
    let mut values: HashMap<u64, Value> = HashMap::new();
    let mut missing: HashMap<u64, String> = HashMap::new();
    let mut next_id = 0u64;
    for p in &ir.metadata.parameters {
        values.insert(next_id, Value::Scalar(p.default_value));
        next_id += 1;
    }
    for d in &ir.metadata.data_sources {
        match inputs.sources.get(&d.name) {
            Some(panel) => {
                values.insert(next_id, Value::Panel(panel.clone()));
            }
            None => {
                missing.insert(next_id, d.name.clone());
            }
        }
        next_id += 1;
    }

    for node in &ir.nodes {
        let args: Vec<&Value> = node
            .inputs
            .iter()
            .map(|id| {
                values.get(id).ok_or_else(|| match missing.get(id) {
                    Some(name) => {
                        SigcError::Runtime(format!("data source '{}' was not loaded", name))
                    }
                    None => SigcError::Runtime(format!("Missing input node: {}", id)),
                })
            })
            .collect::<Result<_>>()?;
        let out = eval_node(node, &args, n_assets, n_rows)?;
        values.insert(node.id, out);
    }

    ir.outputs
        .iter()
        .map(|id| {
            values
                .get(id)
                .cloned()
                .ok_or_else(|| SigcError::Runtime(format!("Missing output node: {}", id)))
        })
        .collect()
}

fn eval_node(node: &IrNode, args: &[&Value], n_assets: usize, n_rows: usize) -> Result<Value> {
    if let Operator::Const { value } = node.operator {
        return Ok(Value::Scalar(value));
    }
    if is_cross_sectional(&node.operator) {
        let panels: Vec<Vec<Vec<f64>>> =
            args.iter().map(|a| a.to_panel(n_assets, n_rows)).collect();
        return cross_sectional(node, &panels, n_assets, n_rows).map(Value::Panel);
    }

    // Element-wise and time-series: run the kernel down each column.
    if args.iter().all(|a| matches!(a, Value::Scalar(_))) {
        let series: Vec<Series> = args
            .iter()
            .map(|a| match a {
                Value::Scalar(v) => Series::new("s".into(), vec![*v]),
                Value::Panel(_) => unreachable!(),
            })
            .collect();
        let out = series_to_vec(&Engine::apply(node, series)?, 1)?;
        return Ok(Value::Scalar(out.first().copied().unwrap_or(f64::NAN)));
    }
    let mut cols = Vec::with_capacity(n_assets);
    for j in 0..n_assets {
        let series: Vec<Series> = args
            .iter()
            .map(|a| match a {
                Value::Scalar(v) => Series::new("s".into(), vec![*v]),
                Value::Panel(p) => Series::new("s".into(), p[j].clone()),
            })
            .collect();
        cols.push(series_to_vec(&Engine::apply(node, series)?, n_rows)?);
    }
    Ok(Value::Panel(cols))
}

/// Apply a cross-sectional operator row by row.
fn cross_sectional(
    node: &IrNode,
    panels: &[Vec<Vec<f64>>],
    n_assets: usize,
    n_rows: usize,
) -> Result<Vec<Vec<f64>>> {
    let x = panels
        .first()
        .ok_or_else(|| SigcError::Runtime(format!("{} requires an input", node.operator.name())))?;
    let mut out = vec![vec![f64::NAN; n_rows]; n_assets];
    let mut row = vec![0.0; n_assets];
    for t in 0..n_rows {
        for j in 0..n_assets {
            row[j] = x[j][t];
        }
        let result = match &node.operator {
            Operator::Neutralize { .. } if panels.len() > 1 => {
                let groups: Vec<f64> = (0..n_assets).map(|j| panels[1][j][t]).collect();
                neutralize_row(&row, &groups)
            }
            op => xs_row(op, &row),
        };
        for j in 0..n_assets {
            out[j][t] = result[j];
        }
    }
    Ok(out)
}

/// Average 1-based ranks of the finite values; `NaN` elsewhere.
fn avg_ranks(row: &[f64]) -> (Vec<f64>, usize) {
    let mut idx: Vec<usize> = (0..row.len()).filter(|&j| row[j].is_finite()).collect();
    idx.sort_by(|&a, &b| row[a].total_cmp(&row[b]));
    let mut ranks = vec![f64::NAN; row.len()];
    let mut i = 0;
    while i < idx.len() {
        let mut k = i;
        while k + 1 < idx.len() && row[idx[k + 1]] == row[idx[i]] {
            k += 1;
        }
        let r = (i + k) as f64 / 2.0 + 1.0;
        for &j in &idx[i..=k] {
            ranks[j] = r;
        }
        i = k + 1;
    }
    (ranks, idx.len())
}

/// Linear-interpolated quantile of sorted finite values.
fn quantile_sorted(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let pos = q.clamp(0.0, 1.0) * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    sorted[lo] + (sorted[hi] - sorted[lo]) * (pos - lo as f64)
}

fn finite_sorted(row: &[f64]) -> Vec<f64> {
    let mut v: Vec<f64> = row.iter().copied().filter(|x| x.is_finite()).collect();
    v.sort_by(|a, b| a.total_cmp(b));
    v
}

fn map_finite(row: &[f64], f: impl Fn(f64) -> f64) -> Vec<f64> {
    row.iter()
        .map(|&x| if x.is_finite() { f(x) } else { f64::NAN })
        .collect()
}

/// One cross-section of a cross-sectional operator.
pub fn xs_row(op: &Operator, row: &[f64]) -> Vec<f64> {
    let vals = finite_sorted(row);
    let m = vals.len();
    let mean = if m > 0 {
        vals.iter().sum::<f64>() / m as f64
    } else {
        f64::NAN
    };
    match op {
        Operator::Rank | Operator::RankPct => {
            let (ranks, m) = avg_ranks(row);
            map_finite(&ranks, |r| {
                if m > 1 {
                    (r - 1.0) / (m - 1) as f64
                } else {
                    0.5
                }
            })
        }
        Operator::Zscore => {
            let sd = if m > 1 {
                (vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (m - 1) as f64).sqrt()
            } else {
                0.0
            };
            map_finite(row, |x| if sd > 0.0 { (x - mean) / sd } else { 0.0 })
        }
        Operator::Demean | Operator::Neutralize { .. } => map_finite(row, |x| x - mean),
        Operator::Scale => {
            let gross: f64 = vals.iter().map(|v| v.abs()).sum();
            map_finite(row, |x| if gross > 0.0 { x / gross } else { 0.0 })
        }
        Operator::Winsor { lower, upper } => {
            let lo = quantile_sorted(&vals, *lower);
            let hi = quantile_sorted(&vals, *upper);
            map_finite(row, |x| x.clamp(lo, hi))
        }
        Operator::Quantile { q } => {
            let v = quantile_sorted(&vals, *q);
            map_finite(row, |_| v)
        }
        Operator::Median => {
            let v = quantile_sorted(&vals, 0.5);
            map_finite(row, |_| v)
        }
        Operator::Mad => {
            let med = quantile_sorted(&vals, 0.5);
            let devs = finite_sorted(&vals.iter().map(|v| (v - med).abs()).collect::<Vec<_>>());
            let v = quantile_sorted(&devs, 0.5);
            map_finite(row, |_| v)
        }
        Operator::Bucket { n } => {
            let (ranks, m) = avg_ranks(row);
            let n = *n as f64;
            map_finite(&ranks, |r| ((r / m as f64) * n).ceil().clamp(1.0, n))
        }
        Operator::LongShort {
            long_pct,
            short_pct,
        } => long_short_row(row, *long_pct, *short_pct),
        _ => row.to_vec(),
    }
}

/// Demean within each group (assets with equal group values). Assets with a
/// missing value or group stay missing.
fn neutralize_row(row: &[f64], groups: &[f64]) -> Vec<f64> {
    let mut sums: Vec<(f64, f64, usize)> = Vec::new();
    for (x, g) in row.iter().zip(groups) {
        if !x.is_finite() || !g.is_finite() {
            continue;
        }
        match sums.iter_mut().find(|(k, _, _)| k == g) {
            Some(e) => {
                e.1 += x;
                e.2 += 1;
            }
            None => sums.push((*g, *x, 1)),
        }
    }
    row.iter()
        .zip(groups)
        .map(|(x, g)| {
            if !x.is_finite() || !g.is_finite() {
                return f64::NAN;
            }
            let (_, s, c) = sums.iter().find(|(k, _, _)| k == g).unwrap();
            x - s / *c as f64
        })
        .collect()
}

/// Long/short weights for one date.
///
/// The rules (also in the backtesting docs):
/// - Assets with a missing signal get weight 0 and are left out of the
///   ranking.
/// - With fewer than two valid signals, or when all valid signals are equal,
///   the portfolio is flat.
/// - The long book holds `ceil(n * long_pct)` slots of `1 / slots` each,
///   filled from the highest signal down; the short book likewise from the
///   lowest, with weight `-1 / slots`. Assets tied at the edge of a book
///   share its remaining slots equally, so no tie is broken by position.
/// - An asset in both books (only possible through ties) nets its weights.
pub fn long_short_row(row: &[f64], long_pct: f64, short_pct: f64) -> Vec<f64> {
    let mut w = vec![0.0; row.len()];
    let valid: Vec<usize> = (0..row.len()).filter(|&j| row[j].is_finite()).collect();
    let n = valid.len();
    if n < 2 {
        return w;
    }
    let (min, max) = valid
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &j| {
            (a.min(row[j]), b.max(row[j]))
        });
    if min == max {
        return w;
    }
    let mut fill = |slots: usize, sign: f64, better: &dyn Fn(f64, f64) -> bool| {
        if slots == 0 {
            return;
        }
        // Sort by "better first" and find the value at the last slot.
        let mut order = valid.clone();
        order.sort_by(|&a, &b| {
            if better(row[a], row[b]) {
                std::cmp::Ordering::Less
            } else if better(row[b], row[a]) {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        });
        let edge = row[order[slots - 1]];
        let above: Vec<usize> = valid
            .iter()
            .copied()
            .filter(|&j| better(row[j], edge))
            .collect();
        let tied: Vec<usize> = valid.iter().copied().filter(|&j| row[j] == edge).collect();
        let per_slot = sign / slots as f64;
        for &j in &above {
            w[j] += per_slot;
        }
        let share = (slots - above.len()) as f64 / tied.len() as f64;
        for &j in &tied {
            w[j] += per_slot * share;
        }
    };
    let long_slots = ((n as f64 * long_pct).ceil() as usize).min(n);
    // Never more short slots than the assets the long book leaves.
    let short_slots = ((n as f64 * short_pct).ceil() as usize).min(n - long_slots);
    fill(long_slots, 1.0, &|a, b| a > b);
    fill(short_slots, -1.0, &|a, b| a < b);
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rank_is_cross_sectional_with_ties_and_nan() {
        let r = xs_row(&Operator::Rank, &[3.0, f64::NAN, 1.0, 3.0]);
        assert_eq!(r[2], 0.0);
        assert!(r[1].is_nan());
        assert_eq!(r[0], 0.75);
        assert_eq!(r[3], 0.75);
    }

    #[test]
    fn zscore_and_demean_use_the_row_only() {
        let z = xs_row(&Operator::Zscore, &[1.0, 2.0, 3.0]);
        assert_eq!(z, vec![-1.0, 0.0, 1.0]);
        assert_eq!(
            xs_row(&Operator::Demean, &[1.0, 2.0, 6.0]),
            vec![-2.0, -1.0, 3.0]
        );
        assert_eq!(xs_row(&Operator::Zscore, &[2.0, 2.0]), vec![0.0, 0.0]);
    }

    #[test]
    fn winsor_clips_to_row_quantiles() {
        let w = xs_row(
            &Operator::Winsor {
                lower: 0.25,
                upper: 0.75,
            },
            &[0.0, 1.0, 2.0, 3.0, 4.0],
        );
        assert_eq!(w, vec![1.0, 1.0, 2.0, 3.0, 3.0]);
    }

    #[test]
    fn neutralize_demeans_within_groups() {
        let n = neutralize_row(&[1.0, 3.0, 10.0, 20.0], &[1.0, 1.0, 2.0, 2.0]);
        assert_eq!(n, vec![-1.0, 1.0, -5.0, 5.0]);
    }

    #[test]
    fn long_short_ties_share_slots_and_flat_when_equal() {
        // 5 assets, 20% each side: one slot per book.
        let w = long_short_row(&[1.0, 2.0, 3.0, 4.0, 5.0], 0.2, 0.2);
        assert_eq!(w, vec![-1.0, 0.0, 0.0, 0.0, 1.0]);
        // Two assets tied for the top slot share it.
        let w = long_short_row(&[1.0, 2.0, 3.0, 5.0, 5.0], 0.2, 0.2);
        assert_eq!(w, vec![-1.0, 0.0, 0.0, 0.5, 0.5]);
        assert_eq!(long_short_row(&[2.0, 2.0, 2.0], 0.2, 0.2), vec![0.0; 3]);
        let w = long_short_row(&[f64::NAN, 1.0, 2.0], 0.5, 0.5);
        assert_eq!(w, vec![0.0, -1.0, 1.0]);
    }
}
