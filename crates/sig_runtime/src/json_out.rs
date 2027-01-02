//! Shared JSON output types and builders used by both the `sigc` CLI (`--json`)
//! and the `sig_mcp` server so field names and semantics cannot drift.

use std::collections::BTreeMap;
use std::path::Path;

use polars::prelude::DataFrame;
use serde::{Deserialize, Serialize};
use sig_types::{BacktestMetrics, BacktestReport, Ir};

use crate::RigorReport;

/// Default annualisation factor (daily US equity bars).
pub fn default_periods() -> u32 {
    252
}

/// Shared note attached to backtest JSON outputs.
pub const BACKTEST_NOTE: &str = "Historical simulation on the dataset above. Returns are \
fractions (0.05 = 5%). Not a forecast and not investment advice. Outside a research session, \
pass `trials` (variants tried) and `trial_sharpe_variance` (variance of their per-period Sharpe \
ratios) so the deflated Sharpe accounts for the search; inside one (`session_id`), both come \
from the session's ledger.";

// ---------------------------------------------------------------------------
// compile / check_strategy
// ---------------------------------------------------------------------------

/// A single structured compiler diagnostic.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DiagnosticOut {
    pub severity: String,
    pub message: String,
    /// 1-based line, when the compiler reported one.
    pub line: Option<usize>,
    /// 1-based column, when the compiler reported one.
    pub column: Option<usize>,
}

/// Structured output of compiling/checking a `.sig` strategy.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckOutput {
    pub ok: bool,
    pub file: Option<String>,
    pub diagnostics: Vec<DiagnosticOut>,
    /// Number of IR nodes (only when compilation succeeded).
    pub nodes: Option<usize>,
    pub outputs: Option<usize>,
    pub parameters: Vec<ParamOut>,
    pub data_sources: Vec<DataSourceOut>,
    /// The compiler's own human-readable report (with source excerpt), if any.
    pub rendered: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ParamOut {
    pub name: String,
    pub default: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DataSourceOut {
    pub name: String,
    pub path: String,
}

/// Split the compiler's error text into structured diagnostics.
///
/// The compiler renders each error as
/// `error: <message>\n  --> line L:C\n ...source excerpt...`.
pub fn parse_diagnostics(rendered: &str) -> Vec<DiagnosticOut> {
    let mut out: Vec<DiagnosticOut> = Vec::new();
    // Whether the last diagnostic is still collecting message lines (parser
    // messages can contain a literal newline, e.g. "Expected '\n' or ...").
    let mut open = false;
    for line in rendered.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("--> line ") {
            if let Some(d) = out.last_mut() {
                let mut it = rest.split(':');
                d.line = it.next().and_then(|v| v.trim().parse().ok());
                d.column = it.next().and_then(|v| v.trim().parse().ok());
            }
            open = false;
        } else if let Some(idx) = trimmed.find("error: ") {
            let mut msg = &trimmed[idx + "error: ".len()..];
            while let Some(m) = msg.strip_prefix("error: ") {
                msg = m;
            }
            out.push(DiagnosticOut {
                severity: "error".into(),
                message: msg.to_string(),
                line: None,
                column: None,
            });
            open = true;
        } else if open {
            if let Some(d) = out.last_mut() {
                d.message.push('\n');
                d.message.push_str(line);
            }
        }
    }
    if out.is_empty() && !rendered.trim().is_empty() {
        // Errors without the `error:` framing (e.g. type errors).
        out.push(DiagnosticOut {
            severity: "error".into(),
            message: rendered.trim().to_string(),
            line: None,
            column: None,
        });
    }
    out
}

/// Build a successful [`CheckOutput`] from a compiled [`Ir`].
pub fn check_output_ok(file: Option<String>, ir: &Ir) -> CheckOutput {
    CheckOutput {
        ok: true,
        file,
        diagnostics: vec![],
        nodes: Some(ir.nodes.len()),
        outputs: Some(ir.outputs.len()),
        parameters: ir
            .metadata
            .parameters
            .iter()
            .map(|p| ParamOut {
                name: p.name.clone(),
                default: p.default_value,
            })
            .collect(),
        data_sources: ir
            .metadata
            .data_sources
            .iter()
            .map(|d| DataSourceOut {
                name: d.name.clone(),
                path: d.path.clone(),
            })
            .collect(),
        rendered: None,
    }
}

/// Build a failed [`CheckOutput`] from the compiler's rendered error text.
pub fn check_output_err(file: Option<String>, rendered: String) -> CheckOutput {
    let diagnostics = parse_diagnostics(&rendered);
    CheckOutput {
        ok: false,
        file,
        diagnostics,
        nodes: None,
        outputs: None,
        parameters: vec![],
        data_sources: vec![],
        rendered: Some(rendered),
    }
}

// ---------------------------------------------------------------------------
// run / run_backtest
// ---------------------------------------------------------------------------

/// Metadata describing the price panel used in a backtest.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DatasetInfo {
    pub kind: String,
    pub description: String,
    pub path: Option<String>,
    pub rows: usize,
    pub assets: Vec<String>,
    pub first_date: Option<String>,
    pub last_date: Option<String>,
}

/// Performance metrics reported for a backtest.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MetricsOut {
    pub total_return: f64,
    pub annualized_return: f64,
    pub sharpe_ratio: f64,
    pub max_drawdown: f64,
    pub turnover: f64,
    pub sortino_ratio: f64,
    pub calmar_ratio: f64,
    pub win_rate: f64,
}

/// Multiple-testing and statistical rigor metrics reported for a backtest.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RigorOut {
    pub trials: usize,
    pub trial_sharpe_variance: f64,
    pub probabilistic_sharpe_ratio: f64,
    pub deflated_sharpe_ratio: f64,
    pub haircut_sharpe: f64,
    pub haircut_pct: f64,
    pub permutation_pvalue: f64,
    pub min_track_record_length: Option<f64>,
}

/// One row of the long-format weights table.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeightRow {
    pub date: String,
    pub asset: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signal: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
    /// The report's provenance hash (the same value on every row).
    pub provenance: String,
}

/// Content hash of a price panel. Local files are hashed byte for byte;
/// panels that are not a local file (remote URLs, the synthetic panel) are
/// hashed over their column names and values.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DataFingerprint {
    /// blake3, hex.
    pub blake3: String,
    /// "file" (bytes of the file) or "content" (column names and values).
    pub method: String,
}

/// What produced a result: enough to tell two results apart and to rerun
/// one. Present on every `run_backtest` and `sigc run --json` result.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Provenance {
    #[serde(default = "default_periods")]
    pub periods_per_year: u32,
    pub sigc_version: String,
    /// `sig_types::IR_FORMAT_VERSION`: changes when lowering rules change.
    pub ir_format_version: u32,
    /// blake3 of the strategy source text, hex.
    pub strategy_hash: String,
    /// Resolved `params:` values.
    pub params: BTreeMap<String, f64>,
    /// Dataset kind: sample, synthetic or declared.
    pub dataset: String,
    pub data: DataFingerprint,
    /// Date range applied to the data ("" = unbounded).
    pub start_date: String,
    pub end_date: String,
}

fn finite_or_none(v: f64) -> Option<f64> {
    if v.is_finite() {
        Some(v)
    } else {
        None
    }
}

/// Extract the first and last values of a column as trimmed strings.
pub fn column_as_strings(df: &DataFrame, name: &str) -> Option<(String, String)> {
    let col = df.column(name).ok()?;
    let n = col.len();
    if n == 0 {
        return None;
    }
    let first = col.get(0).ok()?.to_string();
    let last = col.get(n - 1).ok()?.to_string();
    Some((
        first.trim_matches('"').to_string(),
        last.trim_matches('"').to_string(),
    ))
}

/// Describe a price panel for JSON output.
pub fn describe_dataset(
    kind: &str,
    description: String,
    path: Option<String>,
    df: &DataFrame,
) -> DatasetInfo {
    let assets = df
        .get_column_names()
        .iter()
        .filter(|n| n.as_str() != "date")
        .map(|n| n.to_string())
        .collect();
    let dates = column_as_strings(df, "date");
    DatasetInfo {
        kind: kind.into(),
        description,
        path,
        rows: df.height(),
        assets,
        first_date: dates.as_ref().map(|d| d.0.clone()),
        last_date: dates.map(|d| d.1),
    }
}

/// Compute the blake3 hex hash of a strategy source string.
pub fn hash_strategy(source: &str) -> String {
    blake3::hash(source.as_bytes()).to_hex().to_string()
}

/// Compute a blake3 fingerprint for a price panel.
pub fn fingerprint(path: Option<&Path>, df: &DataFrame) -> DataFingerprint {
    if let Some(bytes) = path.and_then(|p| std::fs::read(p).ok()) {
        return DataFingerprint {
            blake3: blake3::hash(&bytes).to_hex().to_string(),
            method: "file".into(),
        };
    }
    let mut h = blake3::Hasher::new();
    for col in df.get_columns() {
        h.update(col.name().as_bytes());
        h.update(&[0]);
        for i in 0..col.len() {
            if let Ok(v) = col.get(i) {
                h.update(v.to_string().as_bytes());
            }
            h.update(&[0x1f]);
        }
        h.update(&[0x1e]);
    }
    DataFingerprint {
        blake3: h.finalize().to_hex().to_string(),
        method: "content".into(),
    }
}

/// The weights of a report as long-format rows, one per date and asset.
pub fn weight_rows(report: &BacktestReport) -> Vec<WeightRow> {
    let Some(positions) = &report.positions else {
        return Vec::new();
    };
    let mut rows = Vec::with_capacity(positions.dates.len() * positions.assets.len());
    for (i, date) in positions.dates.iter().enumerate() {
        for (j, asset) in positions.assets.iter().enumerate() {
            rows.push(WeightRow {
                date: date.clone(),
                asset: asset.clone(),
                signal: positions
                    .signals
                    .get(i)
                    .and_then(|row| row.get(j))
                    .copied()
                    .and_then(finite_or_none),
                weight: positions
                    .weights
                    .get(i)
                    .and_then(|row| row.get(j))
                    .copied()
                    .and_then(finite_or_none),
                provenance: report.plan_hash.clone(),
            });
        }
    }
    rows
}

/// Convert [`BacktestMetrics`] into the shared JSON struct.
pub fn metrics_out(m: &BacktestMetrics) -> MetricsOut {
    MetricsOut {
        total_return: m.total_return,
        annualized_return: m.annualized_return,
        sharpe_ratio: m.sharpe_ratio,
        max_drawdown: m.max_drawdown,
        turnover: m.turnover,
        sortino_ratio: m.sortino_ratio,
        calmar_ratio: m.calmar_ratio,
        win_rate: m.win_rate,
    }
}

/// Compute statistical rigor metrics in the shared JSON struct.
pub fn rigor_at(
    returns: &[f64],
    trials: usize,
    trial_sharpe_variance: f64,
    periods: u32,
) -> RigorOut {
    let rigor = RigorReport::compute(
        returns,
        trials.max(1),
        trial_sharpe_variance,
        f64::from(periods),
    );
    RigorOut {
        trials: trials.max(1),
        trial_sharpe_variance,
        probabilistic_sharpe_ratio: rigor.psr,
        deflated_sharpe_ratio: rigor.deflated_sharpe,
        haircut_sharpe: rigor.haircut.haircut_sharpe,
        haircut_pct: rigor.haircut.haircut_pct,
        permutation_pvalue: rigor.permutation_pvalue,
        min_track_record_length: rigor.min_track_record,
    }
}
