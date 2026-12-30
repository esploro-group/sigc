//! Transport-independent logic behind the MCP tools.
//!
//! Everything here is synchronous and side-effect free apart from reading
//! files, so it can be unit-tested without an MCP client.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::library_index::STRATEGIES;
use crate::reference;

/// Bundled sample price panel (copy of `docs/examples/data/sample_prices.csv`).
pub const SAMPLE_PRICES_CSV: &str = include_str!("../assets/sample_prices.csv");
/// Bundled language reference (copy of `docs/language-reference.md`).
pub const LANGUAGE_REFERENCE: &str = include_str!("../assets/language-reference.md");

/// Where a strategy comes from: inline text or a `.sig` file.
#[derive(Debug, Clone)]
pub enum StrategyInput {
    Source(String),
    Path(PathBuf),
}

/// Resolves relative paths against a root directory.
#[derive(Debug, Clone)]
pub struct Workspace {
    root: PathBuf,
}

impl Workspace {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn resolve(&self, p: &str) -> PathBuf {
        let path = Path::new(p);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        }
    }

    /// Load strategy text. Only `.sig` files are read, so the tool cannot be
    /// used to read arbitrary files from disk.
    pub fn load(&self, input: &StrategyInput) -> Result<(String, Option<PathBuf>), String> {
        match input {
            StrategyInput::Source(s) => Ok((s.clone(), None)),
            StrategyInput::Path(p) => {
                let full = self.resolve(&p.to_string_lossy());
                if full.extension().and_then(|e| e.to_str()) != Some("sig") {
                    return Err(format!(
                        "refusing to read '{}': only .sig files can be loaded",
                        full.display()
                    ));
                }
                std::fs::read_to_string(&full)
                    .map(|s| (s, Some(full.clone())))
                    .map_err(|e| format!("failed to read '{}': {}", full.display(), e))
            }
        }
    }
}

/// Build a `StrategyInput` from the two optional tool arguments.
pub fn strategy_input(
    source: Option<String>,
    path: Option<String>,
) -> Result<StrategyInput, String> {
    match (source, path) {
        (Some(s), None) => Ok(StrategyInput::Source(s)),
        (None, Some(p)) => Ok(StrategyInput::Path(PathBuf::from(p))),
        (Some(_), Some(_)) => Err("pass either `source` or `path`, not both".into()),
        (None, None) => Err("pass `source` (strategy text) or `path` (a .sig file)".into()),
    }
}

// ---------------------------------------------------------------------------
// check_strategy
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DiagnosticOut {
    pub severity: String,
    pub message: String,
    /// 1-based line, when the compiler reported one.
    pub line: Option<usize>,
    /// 1-based column, when the compiler reported one.
    pub column: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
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

#[derive(Debug, Clone, Serialize)]
pub struct ParamOut {
    pub name: String,
    pub default: f64,
}

#[derive(Debug, Clone, Serialize)]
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

pub fn check(ws: &Workspace, input: &StrategyInput) -> Result<CheckOutput, String> {
    let (source, file) = ws.load(input)?;
    let file = file.map(|p| p.display().to_string());
    let compiler = sig_compiler::Compiler::new();
    match compiler.compile(&source) {
        Ok(ir) => Ok(CheckOutput {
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
        }),
        Err(e) => {
            let rendered = e.to_string();
            Ok(CheckOutput {
                ok: false,
                file,
                diagnostics: parse_diagnostics(&rendered),
                nodes: None,
                outputs: None,
                parameters: vec![],
                data_sources: vec![],
                rendered: Some(rendered),
            })
        }
    }
}

// ---------------------------------------------------------------------------
// run_backtest
// ---------------------------------------------------------------------------

/// Which price panel to run against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dataset {
    /// The bundled sample CSV (5 tickers, 105 trading days in 2024).
    Sample,
    /// Deterministic synthetic random walk (252 bars x 10 assets, fixed seed).
    Synthetic,
    /// The strategy's own `data:` sources (the first is the traded prices).
    Declared,
}

impl Dataset {
    pub fn parse(s: Option<&str>) -> Result<Self, String> {
        match s.unwrap_or("sample") {
            "sample" => Ok(Dataset::Sample),
            "synthetic" => Ok(Dataset::Synthetic),
            "declared" => Ok(Dataset::Declared),
            other => Err(format!(
                "unknown dataset '{other}': use 'sample', 'synthetic' or 'declared'"
            )),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DatasetInfo {
    pub kind: String,
    pub description: String,
    pub path: Option<String>,
    pub rows: usize,
    pub assets: Vec<String>,
    pub first_date: Option<String>,
    pub last_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq)]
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

#[derive(Debug, Clone, Serialize)]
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

#[derive(Debug, Clone, Serialize)]
pub struct BacktestOutput {
    pub file: Option<String>,
    pub dataset: DatasetInfo,
    pub periods: usize,
    pub metrics: MetricsOut,
    pub rigor: RigorOut,
    pub provenance: Provenance,
    /// Present when the run was recorded in a research session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<crate::session::TrialSummary>,
    /// Long-format weights (date, asset, signal, weight, provenance) for every
    /// bar; `run_backtest` returns none unless `max_weight_rows` asks for up to
    /// 5000 rows.
    pub weights: Vec<WeightRow>,
    /// Provenance hash of the run (the same value on every weight row).
    pub provenance_hash: String,
    /// Number of long-format weight rows before the cap.
    pub weights_total_rows: usize,
    /// True when `weights` was truncated to the cap; use `sigc run --weights-out`
    /// for the full table.
    pub weights_truncated: bool,
    pub note: String,
}

/// One row of the long-format weights table.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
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

fn finite_or_none(v: f64) -> Option<f64> {
    if v.is_finite() {
        Some(v)
    } else {
        None
    }
}

/// The weights of a report as long-format rows, one per date and asset.
pub(crate) fn weight_rows(report: &sig_types::BacktestReport) -> Vec<WeightRow> {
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

fn column_as_strings(df: &polars::prelude::DataFrame, name: &str) -> Option<(String, String)> {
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

fn describe(
    kind: Dataset,
    description: String,
    path: Option<String>,
    df: &polars::prelude::DataFrame,
) -> DatasetInfo {
    let assets = df
        .get_column_names()
        .iter()
        .filter(|n| n.as_str() != "date")
        .map(|n| n.to_string())
        .collect();
    let dates = column_as_strings(df, "date");
    DatasetInfo {
        kind: match kind {
            Dataset::Sample => "sample",
            Dataset::Synthetic => "synthetic",
            Dataset::Declared => "declared",
        }
        .into(),
        description,
        path,
        rows: df.height(),
        assets,
        first_date: dates.as_ref().map(|d| d.0.clone()),
        last_date: dates.map(|d| d.1),
    }
}

/// Load a file the way `sigc run` does (`Runtime::load_prices_for`): the
/// plan's date range is applied when the file has a `date` column, and a
/// file that cannot be read is an error, never a synthetic stand-in.
fn load_like_cli(
    path: &str,
    plan: &sig_types::BacktestPlan,
) -> Result<polars::prelude::DataFrame, String> {
    let loader = sig_runtime::DataLoader::new();
    let df = loader
        .load(path)
        .map_err(|e| format!("failed to load data from '{path}': {e}"))?;
    let range = sig_runtime::DateRange {
        start: Some(plan.start_date.clone()).filter(|d| !d.is_empty()),
        end: Some(plan.end_date.clone()).filter(|d| !d.is_empty()),
    };
    if (range.start.is_none() && range.end.is_none()) || df.column("date").is_err() {
        return Ok(df);
    }
    loader
        .filter_dates(df, "date", &range)
        .map_err(|e| format!("failed to apply the backtest range to '{path}': {e}"))
}

fn sample_csv_path() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!("sig_mcp-{}", env!("CARGO_PKG_VERSION")));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("sample_prices.csv");
    let needs_write = std::fs::read_to_string(&path)
        .map(|s| s != SAMPLE_PRICES_CSV)
        .unwrap_or(true);
    if needs_write {
        std::fs::write(&path, SAMPLE_PRICES_CSV).map_err(|e| e.to_string())?;
    }
    Ok(path)
}

/// Content hash of a price panel. Local files are hashed byte for byte;
/// panels that are not a local file (remote URLs, the synthetic panel) are
/// hashed over their column names and values.
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq)]
pub struct DataFingerprint {
    /// blake3, hex.
    pub blake3: String,
    /// "file" (bytes of the file) or "content" (column names and values).
    pub method: String,
}

fn fingerprint(path: Option<&Path>, df: &polars::prelude::DataFrame) -> DataFingerprint {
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

/// What produced a result: enough to tell two results apart and to rerun
/// one. Present on every `run_backtest` result.
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq)]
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

/// A strategy compiled and its data loaded, ready to run.
pub(crate) struct Prepared {
    pub file: Option<PathBuf>,
    pub ir: sig_types::Ir,
    pub plan: sig_types::BacktestPlan,
    pub prices: polars::prelude::DataFrame,
    pub info: DatasetInfo,
    pub provenance: Provenance,
}

/// Compile a strategy and load its dataset. With `apply_range` false the
/// strategy's `backtest from .. to ..` range is not applied (used to
/// evaluate a holdout that lies outside it).
pub(crate) fn prepare(
    ws: &Workspace,
    input: &StrategyInput,
    dataset: Dataset,
    apply_range: bool,
    requested: Option<u32>,
) -> Result<Prepared, String> {
    let (source, file) = ws.load(input)?;
    let compiler = sig_compiler::Compiler::new();
    let mut ir = compiler
        .compile(&source)
        .map_err(|e| format!("compilation failed:\n{e}"))?;
    // The runtime loads every source after the first (fundamentals, sector
    // codes, ...) itself; resolve their paths against the workspace, as for
    // the declared price file.
    for d in ir.metadata.data_sources.iter_mut().skip(1) {
        if !d.path.contains("://") {
            d.path = ws.resolve(&d.path).to_string_lossy().into_owned();
        }
    }

    // Same plan `sigc run` builds in `Runtime::run_ir`: the date range of
    // the portfolio block, or the whole file.
    let mut plan = sig_types::BacktestPlan::for_ir(&ir);
    if !apply_range {
        plan.start_date.clear();
        plan.end_date.clear();
    }

    let (prices, info, data_path) = match dataset {
        Dataset::Sample => {
            let path = sample_csv_path()?;
            let df = load_like_cli(&path.to_string_lossy(), &plan)?;
            let info = describe(
                dataset,
                "Bundled illustrative sample (docs/examples/data/sample_prices.csv): \
                 5 large-cap tickers, daily closes. For trying the toolchain, not for \
                 judging a strategy."
                    .into(),
                Some("docs/examples/data/sample_prices.csv".into()),
                &df,
            );
            (df, info, Some(path))
        }
        Dataset::Synthetic => {
            // The synthetic panel has its own integer dates; the strategy's
            // range does not apply to it.
            plan.start_date.clear();
            plan.end_date.clear();
            let df = sig_runtime::DataLoader::sample_prices(252, 10).map_err(|e| e.to_string())?;
            let info = describe(
                dataset,
                "Deterministic synthetic random walk (252 bars x 10 assets, fixed seed); \
                 the same panel `sigc run --synthetic` uses."
                    .into(),
                None,
                &df,
            );
            (df, info, None)
        }
        Dataset::Declared => {
            let declared = ir
                .metadata
                .data_sources
                .first()
                .ok_or("the strategy declares no data source")?;
            let p = &declared.path;
            let (resolved, local) = if p.contains("://") {
                (p.clone(), None)
            } else {
                // Relative paths resolve against the strategy file's directory
                // tree root (the workspace), like running `sigc run` from it.
                let r = ws.resolve(p);
                if !r.exists() {
                    return Err(format!(
                        "declared data file '{}' not found (resolved to '{}'). \
                         Use dataset='sample' or start the server with --root <dir>.",
                        p,
                        r.display()
                    ));
                }
                (r.to_string_lossy().into_owned(), Some(r))
            };
            let df = load_like_cli(&resolved, &plan)?;
            let info = describe(
                dataset,
                format!("Data source '{}' declared in the strategy", declared.name),
                Some(resolved),
                &df,
            );
            (df, info, local)
        }
    };

    let provenance = Provenance {
        periods_per_year: sig_types::resolve_periods(&ir, requested)?,
        sigc_version: env!("CARGO_PKG_VERSION").to_string(),
        ir_format_version: sig_types::IR_FORMAT_VERSION,
        strategy_hash: blake3::hash(source.as_bytes()).to_hex().to_string(),
        params: ir
            .metadata
            .parameters
            .iter()
            .map(|p| (p.name.clone(), p.default_value))
            .collect(),
        dataset: info.kind.clone(),
        data: fingerprint(data_path.as_deref(), &prices),
        start_date: plan.start_date.clone(),
        end_date: plan.end_date.clone(),
    };

    Ok(Prepared {
        file,
        ir,
        plan,
        prices,
        info,
        provenance,
    })
}

pub(crate) fn default_periods() -> u32 {
    252
}

pub(crate) fn execute_at(
    plan: &sig_types::BacktestPlan,
    prices: polars::prelude::DataFrame,
    periods: u32,
) -> Result<sig_types::BacktestReport, String> {
    let n = std::num::NonZeroU32::new(periods).ok_or("periods_per_year must be positive")?;
    sig_runtime::Runtime::new()
        .with_periods_per_year(n)
        .execute_on_prices(plan, prices)
        .map_err(|e| format!("execution failed: {e}"))
}

/// Truncate the long-format weights of a result to `cap` rows (the total row
/// count stays in `weights_total_rows`).
pub fn cap_weight_rows(mut out: BacktestOutput, cap: usize) -> BacktestOutput {
    out.weights_total_rows = out.weights.len();
    if out.weights.len() > cap {
        out.weights.truncate(cap);
        out.weights_truncated = true;
    }
    out
}

pub(crate) fn metrics_out(m: &sig_types::BacktestMetrics) -> MetricsOut {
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

pub(crate) fn rigor_at(
    returns: &[f64],
    trials: usize,
    trial_sharpe_variance: f64,
    periods: u32,
) -> RigorOut {
    let rigor = sig_runtime::RigorReport::compute(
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

pub(crate) const BACKTEST_NOTE: &str = "Historical simulation on the dataset above. Returns are \
fractions (0.05 = 5%). Not a forecast and not investment advice. Outside a research session, \
pass `trials` (variants tried) and `trial_sharpe_variance` (variance of their per-period Sharpe \
ratios) so the deflated Sharpe accounts for the search; inside one (`session_id`), both come \
from the session's ledger.";

/// Added to results of runs made outside a research session.
pub(crate) const NOT_COUNTED_NOTE: &str = " This run was not made in a research session, so no \
ledger counts it; pass a `session_id` from `start_session` to have it counted.";

pub fn backtest(
    ws: &Workspace,
    input: &StrategyInput,
    dataset: Dataset,
    trials: usize,
    trial_sharpe_variance: f64,
) -> Result<BacktestOutput, String> {
    backtest_requested(ws, input, dataset, trials, trial_sharpe_variance, None)
}

pub fn backtest_with_periods(
    ws: &Workspace,
    input: &StrategyInput,
    dataset: Dataset,
    trials: usize,
    trial_sharpe_variance: f64,
    periods: u32,
) -> Result<BacktestOutput, String> {
    backtest_requested(
        ws,
        input,
        dataset,
        trials,
        trial_sharpe_variance,
        Some(periods),
    )
}

pub(crate) fn backtest_requested(
    ws: &Workspace,
    input: &StrategyInput,
    dataset: Dataset,
    trials: usize,
    trial_sharpe_variance: f64,
    periods: Option<u32>,
) -> Result<BacktestOutput, String> {
    let prep = prepare(ws, input, dataset, true, periods)?;
    let periods = prep.provenance.periods_per_year;
    let report = execute_at(&prep.plan, prep.prices, periods)?;
    let weights = weight_rows(&report);
    let weights_total_rows = weights.len();
    Ok(BacktestOutput {
        file: prep.file.map(|p| p.display().to_string()),
        dataset: prep.info,
        periods: report.returns_series.len(),
        metrics: metrics_out(&report.metrics),
        rigor: rigor_at(
            &report.returns_series,
            trials,
            trial_sharpe_variance,
            periods,
        ),
        provenance: prep.provenance,
        session: None,
        provenance_hash: report.plan_hash.clone(),
        weights,
        weights_total_rows,
        weights_truncated: false,
        note: format!("{BACKTEST_NOTE}{NOT_COUNTED_NOTE}"),
    })
}

// ---------------------------------------------------------------------------
// Operators, language reference, examples
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct OperatorList {
    pub count: usize,
    pub categories: Vec<CategoryOut>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CategoryOut {
    pub category: String,
    pub operators: Vec<String>,
}

pub fn list_operators(category: Option<&str>) -> OperatorList {
    let ops = reference::operators();
    let mut cats: Vec<CategoryOut> = Vec::new();
    for op in ops {
        if let Some(c) = category {
            if !op.category.eq_ignore_ascii_case(c) {
                continue;
            }
        }
        match cats.iter_mut().find(|c| c.category == op.category) {
            Some(c) => c.operators.push(op.name.clone()),
            None => cats.push(CategoryOut {
                category: op.category.clone(),
                operators: vec![op.name.clone()],
            }),
        }
    }
    OperatorList {
        count: cats.iter().map(|c| c.operators.len()).sum(),
        categories: cats,
    }
}

pub fn explain_operator(name: &str) -> Result<Vec<reference::Operator>, String> {
    let wanted = name.trim().trim_matches('`').trim_end_matches("()");
    let matches: Vec<_> = reference::operators()
        .iter()
        .filter(|o| o.name.eq_ignore_ascii_case(wanted))
        .cloned()
        .collect();
    if !matches.is_empty() {
        return Ok(matches);
    }
    let close: Vec<String> = reference::operators()
        .iter()
        .filter(|o| o.name.contains(wanted) || wanted.contains(o.name.as_str()))
        .map(|o| o.name.clone())
        .take(8)
        .collect();
    Err(if close.is_empty() {
        format!("no operator named '{wanted}'. Call explain_operator without a name to list all operators.")
    } else {
        format!(
            "no operator named '{wanted}'. Did you mean: {}?",
            close.join(", ")
        )
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct ExampleSummary {
    pub name: String,
    pub category: String,
    pub description: String,
    pub repo_path: String,
}

fn header_comment(src: &str) -> String {
    src.lines()
        .take_while(|l| l.trim_start().starts_with("//"))
        .map(|l| l.trim_start().trim_start_matches('/').trim())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn list_examples(category: Option<&str>) -> Vec<ExampleSummary> {
    STRATEGIES
        .iter()
        .filter(|(c, _, _)| category.map(|w| c.eq_ignore_ascii_case(w)).unwrap_or(true))
        .map(|(c, n, src)| ExampleSummary {
            name: n.to_string(),
            category: c.to_string(),
            description: header_comment(src),
            repo_path: format!("strategies/{c}/{n}.sig"),
        })
        .collect()
}

pub fn get_example(name: &str) -> Result<(String, String, String), String> {
    let wanted = name.trim().trim_end_matches(".sig");
    let wanted = wanted.rsplit('/').next().unwrap_or(wanted);
    STRATEGIES
        .iter()
        .find(|(_, n, _)| *n == wanted)
        .map(|(c, n, s)| (c.to_string(), n.to_string(), s.to_string()))
        .ok_or_else(|| {
            format!("no example named '{wanted}'. Call list_examples to see the library.")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "data:\n  prices: load csv from \"data/prices.csv\"\n\nparams:\n  lookback = 5\n\nsignal momentum:\n  r = ret(prices, periods=5)\n  emit zscore(r)\n\nportfolio main:\n  weights = rank(momentum).long_short(top=0.2, bottom=0.2)\n  backtest from 2024-01-01 to 2024-12-31\n";

    fn ws() -> Workspace {
        Workspace::new(std::env::temp_dir())
    }

    #[test]
    fn check_ok() {
        let out = check(&ws(), &StrategyInput::Source(GOOD.into())).unwrap();
        assert!(out.ok, "{out:?}");
        assert!(out.nodes.unwrap() > 0);
        assert_eq!(out.parameters[0].name, "lookback");
        assert_eq!(out.data_sources[0].path, "data/prices.csv");
    }

    #[test]
    fn check_reports_lookahead_with_location() {
        let src = "data:\n  px: load csv from \"p.csv\"\n\nsignal leak:\n  fut = ret(px, periods=-1)\n  emit zscore(fut)\n";
        let out = check(&ws(), &StrategyInput::Source(src.into())).unwrap();
        assert!(!out.ok);
        assert!(!out.diagnostics.is_empty());
        assert!(out.rendered.unwrap().to_lowercase().contains("look-ahead"));
    }

    #[test]
    fn check_reports_parse_error_location() {
        let out = check(
            &ws(),
            &StrategyInput::Source("signal x:\n  emit zscore(\n".into()),
        )
        .unwrap();
        assert!(!out.ok);
        let d = &out.diagnostics[0];
        assert_eq!(d.severity, "error");
        assert!(d.line.is_some(), "expected a line number: {d:?}");
    }

    #[test]
    fn path_must_be_sig() {
        let err = ws()
            .load(&StrategyInput::Path("/etc/passwd".into()))
            .unwrap_err();
        assert!(err.contains("only .sig"));
    }

    #[test]
    fn parse_diagnostics_extracts_line_and_column() {
        let d = parse_diagnostics(
            "Parse error: error: Expected ')', found end of input\n  --> line 3:7\n   |\n",
        );
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].line, Some(3));
        assert_eq!(d[0].column, Some(7));
        assert_eq!(d[0].message, "Expected ')', found end of input");
    }

    #[test]
    fn backtest_on_sample_is_deterministic() {
        let a = backtest(
            &ws(),
            &StrategyInput::Source(GOOD.into()),
            Dataset::Sample,
            1,
            0.0,
        )
        .unwrap();
        let b = backtest(
            &ws(),
            &StrategyInput::Source(GOOD.into()),
            Dataset::Sample,
            1,
            0.0,
        )
        .unwrap();
        assert_eq!(a.dataset.rows, 105);
        assert_eq!(a.dataset.assets.len(), 5);
        assert!(a.metrics.sharpe_ratio.is_finite());
        assert_eq!(
            a.metrics.total_return.to_bits(),
            b.metrics.total_return.to_bits()
        );
    }

    #[test]
    fn standalone_frequency_and_legacy_provenance() {
        let run = |n| {
            backtest_with_periods(
                &ws(),
                &StrategyInput::Source(GOOD.into()),
                Dataset::Synthetic,
                10,
                0.0001,
                n,
            )
        };
        let a = run(252).unwrap();
        let b = run(365).unwrap();
        assert!(run(0).is_err());
        assert_eq!(b.provenance.periods_per_year, 365);
        assert_eq!(a.metrics.total_return, b.metrics.total_return);
        assert_eq!(a.rigor.deflated_sharpe_ratio, b.rigor.deflated_sharpe_ratio);
        assert!(
            (b.metrics.sharpe_ratio / a.metrics.sharpe_ratio - (365_f64 / 252.).sqrt()).abs()
                < 1e-10
        );
        let mut old = serde_json::to_value(&a.provenance).unwrap();
        old.as_object_mut().unwrap().remove("periods_per_year");
        assert_eq!(
            serde_json::from_value::<Provenance>(old).unwrap(),
            a.provenance
        );
    }

    #[test]
    fn backtest_synthetic() {
        let out = backtest(
            &ws(),
            &StrategyInput::Source(GOOD.into()),
            Dataset::Synthetic,
            10,
            0.0001,
        )
        .unwrap();
        assert_eq!(out.dataset.rows, 252);
        assert_eq!(out.dataset.assets.len(), 10);
        assert_eq!(out.rigor.trials, 10);
        assert!(out.rigor.deflated_sharpe_ratio <= out.rigor.probabilistic_sharpe_ratio);
    }

    #[test]
    fn backtest_declared_missing_file_errors_instead_of_faking_data() {
        let err = backtest(
            &ws(),
            &StrategyInput::Source(GOOD.replace("data/prices.csv", "definitely/missing.csv")),
            Dataset::Declared,
            1,
            0.0,
        )
        .unwrap_err();
        assert!(err.contains("not found"), "{err}");
    }

    #[test]
    fn backtest_loads_every_declared_source_from_the_workspace() {
        // The second source resolves against the workspace root, not the
        // server's working directory.
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let ws = Workspace::new(repo);
        let path = std::path::PathBuf::from("strategies/momentum/cross_sectional_momentum.sig");
        let out = backtest(&ws, &StrategyInput::Path(path), Dataset::Declared, 1, 0.0)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(out.metrics.total_return.is_finite());

        let src = GOOD.replace(
            "prices.csv\"\n",
            "prices.csv\"\n  sector: load csv from \"definitely/missing_sectors.csv\"\n",
        );
        let err = backtest(&ws, &StrategyInput::Source(src), Dataset::Sample, 1, 0.0).unwrap_err();
        assert!(err.contains("missing_sectors.csv"), "{err}");
    }

    #[test]
    fn operators_and_examples() {
        let all = list_operators(None);
        assert!(
            all.count > 50,
            "operator table looks truncated: {}",
            all.count
        );
        let z = explain_operator("zscore").unwrap();
        assert!(
            z[0].description.to_lowercase().contains("z-score") || !z[0].description.is_empty()
        );
        assert!(explain_operator("zscor").unwrap_err().contains("zscore"));
        let ex = list_examples(None);
        assert_eq!(ex.len(), STRATEGIES.len());
        let (_, _, src) = get_example("strategies/momentum/cross_sectional_momentum.sig").unwrap();
        assert!(src.contains("signal"));
    }

    #[test]
    fn every_bundled_example_compiles() {
        for (c, n, src) in STRATEGIES {
            let out = check(&ws(), &StrategyInput::Source(src.to_string())).unwrap();
            assert!(out.ok, "{c}/{n} failed: {:?}", out.diagnostics);
        }
    }
}
