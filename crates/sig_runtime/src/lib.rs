//! Runtime execution engine for sigc
//!
//! Executes IR and manages data ingestion.

pub mod alerts;
pub mod attribution;
pub mod audit;
pub mod backtest;
pub mod benchmark;
pub mod config;
pub mod connectors;
pub mod connectors_async;
pub mod constraints;
pub mod corporate_actions;
pub mod costs;
pub mod data;
pub mod data_quality;
pub mod engine;
pub mod factors;
pub mod incremental;
pub mod integrations;
pub mod json_out;
pub mod kernels;
pub mod market_data;
pub mod metrics;
pub mod mmap_data;
pub mod optimize;
pub mod panel;
pub mod panel_exec;
pub mod parallel;
pub mod portfolio_opt;
pub mod regime;
pub mod reporting;
pub mod result_store;
pub mod rigor;
pub mod risk_models;
pub mod safety;
pub mod scheduler;
pub mod secret;
pub mod simd_kernels;
pub mod universe;
pub mod viz;
pub mod walk_forward;

use polars::prelude::*;
use sig_types::{BacktestPlan, BacktestReport, Ir, Result};
use std::collections::HashMap;

pub use alerts::{
    Alert, AlertManager, AlertRule, AlertSeverity, AlertSink, ConsoleAlertSink, MockAlertSink,
    SlackAlertSink,
};
pub use attribution::{AttributionAnalyzer, AttributionResult, BrinsonResult, SectorMapping};
pub use audit::{audit_log, init_audit_logger, AuditEntry, AuditEvent, AuditLogger};
pub use backtest::Backtester;
pub use benchmark::BenchmarkAnalyzer;
pub use config::{
    AlertConfig, BacktestConfig, CacheConfig, ConfigSource, DataConfig, DatabaseConfig,
    ExecutionConfig, LoadedConfig, LoggingConfig, RuntimeConfig, StrategyParams,
};
pub use connectors::{CloudConnector, Connector, ConnectorEnv, ConnectorRegistry, SqlConnector};
pub use connectors_async::{
    AsyncConnectorConfig, AsyncConnectorRegistry, AsyncPgConnector, PoolStats,
};
pub use constraints::{
    ConstraintEnforcer, ConstraintSet, PortfolioConstraint, PositionConstraint, SectorConstraint,
    TurnoverConstraint,
};
pub use corporate_actions::{
    ActionType, CorporateAction, CorporateActionAdjuster, CorporateActionStore, StandardAdjuster,
    SymbolMapper,
};
pub use costs::{CostModel, ImpactModel, PortfolioCost, PortfolioCostCalculator, TradeCost};
pub use data::{DataFormat, DataLoader, DataManager, DataSource, DateRange};
pub use data_quality::{
    DataIssue, DataQualityValidator, DataValidator, DuplicateCheck, FreshnessCheck, IssueSeverity,
    MissingDataCheck, OutlierCheck, OutlierMethod, ValidationResult,
};
pub use engine::Engine;
pub use factors::{
    analyze_factors, BarraModel, FactorAnalysis, FactorBuilder, FactorExposures, FamaFrench,
    ReturnDecomposition,
};
pub use incremental::{
    CumsumState, EmaState, IncrementalCompute, IncrementalProcessor, RollingMeanState,
    RollingStdState, RsiState,
};
pub use integrations::{IntegrationRegistry, MarketDataProvider, Quote, StreamingClient};
pub use market_data::{
    build_price_panel, fetch_stooq, fetch_stooq_panel, fetch_yahoo, fetch_yahoo_panel,
    parse_ken_french, parse_stooq_csv, parse_yahoo_chart_json, write_parquet, yyyymmdd_to_unix,
    Bars,
};
pub use metrics::{metrics, MetricsRegistry, Timer};
pub use mmap_data::{DataStream, MmapCache, MmapLoader};
pub use optimize::{GridSearch, OptimizationResult};
pub use panel::Panel;
pub use parallel::{execute_parallel, AssetResult, ParallelConfig, ParallelExecutor};
pub use portfolio_opt::{
    BlackLitterman, HierarchicalRiskParity, MeanVarianceOptimizer, OptimalPortfolio,
    PortfolioConstraints, RiskParityOptimizer, View,
};
pub use regime::{
    HiddenMarkovModel, KMeansRegime, MarketRegime, RegimeDetector, TrendRegime, VolatilityRegime,
};
pub use reporting::{Attribution, ReportExporter};
pub use result_store::{
    generate_result_id, load_performance_history, ComparisonWinner, MemoryResultStore,
    PerformanceHistory, PerformanceTrend, PostgresResultStore, ResultComparison, ResultId,
    ResultMetadata, ResultQuery, ResultStore, ResultStoreRegistry,
};
pub use rigor::{
    bhy_adjust, bonferroni_haircut, deflated_sharpe_ratio, deflated_sharpe_ratio_eff,
    effective_num_trials, expected_max_sharpe, expected_max_sharpe_eff, holm_adjust,
    min_track_record_length, norm_cdf, norm_ppf, pbo_cscv, permutation_sharpe_pvalue,
    probabilistic_sharpe_ratio, sketch_returns, Haircut, PboResult, ReturnStats, RigorReport,
    RETURN_SKETCH_LEN,
};
pub use risk_models::{
    component_var, generate_risk_report, CVaRCalculator, MarginalVaR, RiskReport, StressScenario,
    StressTest, VaRCalculator,
};
pub use safety::{
    activate_kill_switch, deactivate_kill_switch, is_kill_switch_active, CircuitBreaker,
    CircuitBreakerConfig, CircuitState, Order, OrderSide, OrderType, OrderValidationRules,
    OrderValidator, PositionLimitEnforcer, PositionLimits, RateLimiter, SafetyManager,
    SafetyStatus,
};
pub use scheduler::{
    CronScheduler, Job, JobResult, JobScheduler, JobStatus, MemoryScheduler, Schedule,
    SchedulerRegistry,
};
pub use secret::{process_env, secret_from_env, EnvLookup, EnvSecret, Secret};
pub use simd_kernels::{
    batch_rolling_mean, batch_rolling_std, cumsum_simd, ema_simd, rolling_mean_simd,
    rolling_std_simd, KernelConfig, KernelDispatcher,
};
pub use universe::{DynamicUniverse, MarketCapCategory, Universe, UniverseManager};
pub use viz::{ChartGenerator, ReportVisualizer};
pub use walk_forward::{FoldResult, WalkForward, WalkForwardConfig, WalkForwardResult};

/// Runtime execution context
pub struct Runtime {
    #[allow(dead_code)]
    cache: Option<sig_cache::Cache>,
    backtester: Backtester,
    periods_per_year: u32,
}

impl Runtime {
    /// Create a new runtime instance
    pub fn new() -> Self {
        Runtime {
            cache: None,
            periods_per_year: 252,
            backtester: Backtester::new(),
        }
    }

    /// Create a runtime with caching enabled
    pub fn with_cache(cache: sig_cache::Cache) -> Self {
        Runtime {
            cache: Some(cache),
            periods_per_year: 252,
            backtester: Backtester::new(),
        }
    }

    /// Set the annualisation basis without resampling the input.
    pub fn with_periods_per_year(mut self, periods: std::num::NonZeroU32) -> Self {
        self.periods_per_year = periods.get();
        self
    }

    /// Execute IR and produce a backtest report (loads data per the plan).
    pub fn execute(&mut self, plan: &BacktestPlan) -> Result<BacktestReport> {
        tracing::info!("Executing backtest plan");
        let prices = self.load_prices_for(plan)?;
        tracing::info!(
            "Loaded {} rows x {} columns of price data",
            prices.height(),
            prices.width()
        );
        self.execute_on_prices(plan, prices)
    }

    /// Load the price panel referenced by the plan (its first data source;
    /// `load_extra_sources` loads the others),
    /// restricted to the plan's date range.
    ///
    /// A source that cannot be loaded is an error that names its path. There
    /// is no fallback to synthetic data: a backtest of random prices must be
    /// asked for explicitly (`sigc run --synthetic`, or
    /// `DataLoader::sample_prices` with `execute_on_prices`).
    pub fn load_prices_for(&self, plan: &BacktestPlan) -> Result<DataFrame> {
        let source = plan.ir.metadata.data_sources.first().ok_or_else(|| {
            sig_types::SigcError::Runtime(
                "the program declares no data source; add a `data:` block \
                 (or use synthetic data explicitly with `sigc run --synthetic`)"
                    .to_string(),
            )
        })?;
        tracing::info!("Loading data from: {}", source.path);

        let loader = DataLoader::new();
        let df = loader.load(&source.path).map_err(|e| {
            sig_types::SigcError::Runtime(format!(
                "failed to load data source '{}' from '{}': {}",
                source.name, source.path, e
            ))
        })?;

        let date_range = DateRange {
            start: Some(plan.start_date.clone()).filter(|d| !d.is_empty()),
            end: Some(plan.end_date.clone()).filter(|d| !d.is_empty()),
        };
        if date_range.start.is_none() && date_range.end.is_none() {
            return Ok(df);
        }
        if df.column("date").is_err() {
            tracing::warn!(
                "'{}' has no `date` column, so the backtest range {}..{} cannot be applied; \
                 using every row",
                source.path,
                plan.start_date,
                plan.end_date
            );
            return Ok(df);
        }
        let filtered = loader.filter_dates(df, "date", &date_range)?;
        tracing::info!(
            "Loaded {} rows x {} columns from {} (filtered by date)",
            filtered.height(),
            filtered.width(),
            source.path
        );
        if filtered.height() == 0 {
            return Err(sig_types::SigcError::Runtime(format!(
                "no rows of '{}' fall in the backtest range {}..{}",
                source.path, plan.start_date, plan.end_date
            )));
        }
        Ok(filtered)
    }

    /// Execute the IR over a pre-loaded price frame. Used by `execute` and by
    /// walk-forward to evaluate fold slices honestly. The plan's date fields
    /// are not re-applied here — slice the frame before calling.
    pub fn execute_on_prices(
        &mut self,
        plan: &BacktestPlan,
        prices: DataFrame,
    ) -> Result<BacktestReport> {
        let extras = self.load_extra_sources(plan)?;
        let panel = self.signal_panel_with(plan, prices, &extras)?;
        let mut report = self.backtester.run_with_periods(
            &panel.weights_frame()?,
            &panel.prices,
            plan,
            self.periods_per_year,
        )?;
        // A stable hash of the plan the report was made from: it matches a
        // weights table to its report.
        report.plan_hash = plan_hash(plan);
        // The backtester only sees the weights frame; carry the raw signals
        // of every bar into the position history as well.
        if let Some(positions) = report.positions.as_mut() {
            positions.signals = (0..positions.dates.len())
                .map(|row| {
                    panel
                        .signals
                        .iter()
                        .map(|signal| signal.get(row).copied().unwrap_or(f64::NAN))
                        .collect()
                })
                .collect();
        }

        tracing::info!(
            "Backtest complete: return={:.2}%, sharpe={:.2}, drawdown={:.2}%",
            report.metrics.total_return * 100.0,
            report.metrics.sharpe_ratio,
            report.metrics.max_drawdown * 100.0
        );

        Ok(report)
    }

    /// The traded signal and the weights built from it, for every date and
    /// asset of `prices`, without running the backtest. Loads the plan's
    /// other `data:` sources as `execute_on_prices` does.
    pub fn signal_panel(&mut self, plan: &BacktestPlan, prices: DataFrame) -> Result<SignalPanel> {
        let extras = self.load_extra_sources(plan)?;
        self.signal_panel_with(plan, prices, &extras)
    }

    /// Like `signal_panel`, with the other `data:` sources given by name
    /// (each a frame with a `date` column and one column per asset).
    pub fn signal_panel_with(
        &mut self,
        plan: &BacktestPlan,
        prices: DataFrame,
        extras: &HashMap<String, DataFrame>,
    ) -> Result<SignalPanel> {
        let err = |m: String| sig_types::SigcError::Runtime(m);
        tracing::info!(
            "Computing IR ({} outputs, {} nodes) on {} rows",
            plan.ir.outputs.len(),
            plan.ir.nodes.len(),
            prices.height()
        );

        // Canonical asset order: by name, whatever the file's column order.
        let mut assets: Vec<String> = prices
            .get_column_names()
            .iter()
            .filter(|&name| *name != "date")
            .map(|s| s.to_string())
            .collect();
        assets.sort();
        let mut order: Vec<String> = Vec::with_capacity(assets.len() + 1);
        if prices.column("date").is_ok() {
            order.push("date".to_string());
        }
        order.extend(assets.iter().cloned());
        let prices = prices
            .select(order)
            .map_err(|e| err(format!("Failed to order price columns: {}", e)))?;

        let n_assets = assets.len();
        let n_rows = prices.height();
        let mut price_cols = Vec::with_capacity(n_assets);
        for a in &assets {
            price_cols.push(column_values(&prices, a)?);
        }

        let mut sources: HashMap<String, Vec<Vec<f64>>> = HashMap::new();
        let mut declared = plan.ir.metadata.data_sources.iter();
        let primary = declared
            .next()
            .map(|d| d.name.clone())
            .unwrap_or_else(|| "prices".to_string());
        sources.insert(primary, price_cols);
        for d in declared {
            if let Some(df) = extras.get(&d.name) {
                sources.insert(d.name.clone(), align_asof(&prices, df, &d.name, &assets)?);
            }
        }

        let inputs = panel_exec::PanelInputs {
            n_assets,
            n_rows,
            sources,
        };
        let outputs = panel_exec::execute_panel(&plan.ir, &inputs)?;

        // The signal the portfolio trades, and its long/short fractions.
        // Without a portfolio block: the first emitted signal, 20% each side.
        let portfolio = plan.ir.metadata.portfolio.as_ref();
        let traded = portfolio.map(|p| p.output).unwrap_or(0);
        let (long_pct, short_pct) = portfolio
            .map(|p| (p.long_pct, p.short_pct))
            .unwrap_or((0.2, 0.2));
        let signals = outputs
            .get(traded)
            .map(|v| v.to_panel(n_assets, n_rows))
            .unwrap_or_else(|| vec![vec![f64::NAN; n_rows]; n_assets]);

        let mut weights = vec![vec![0.0; n_rows]; n_assets];
        let mut row = vec![0.0; n_assets];
        for t in 0..n_rows {
            for j in 0..n_assets {
                row[j] = signals[j][t];
            }
            let w = panel_exec::long_short_row(&row, long_pct, short_pct);
            for j in 0..n_assets {
                weights[j][t] = w[j];
            }
        }

        Ok(SignalPanel {
            assets,
            signals,
            weights,
            prices,
        })
    }

    /// Load every `data:` source after the first (the first is the traded
    /// price panel), each restricted to dates up to the plan's end date.
    pub fn load_extra_sources(&self, plan: &BacktestPlan) -> Result<HashMap<String, DataFrame>> {
        let loader = DataLoader::new();
        let mut out = HashMap::new();
        for source in plan.ir.metadata.data_sources.iter().skip(1) {
            tracing::info!(
                "Loading data source '{}' from: {}",
                source.name,
                source.path
            );
            let df = loader.load(&source.path).map_err(|e| {
                sig_types::SigcError::Runtime(format!(
                    "failed to load data source '{}' from '{}': {}",
                    source.name, source.path, e
                ))
            })?;
            out.insert(source.name.clone(), df);
        }
        Ok(out)
    }

    /// Execute IR with the plan its `portfolio` block describes (see
    /// `BacktestPlan::for_ir`): its date range, or the whole data file.
    pub fn run_ir(&mut self, ir: &Ir) -> Result<BacktestReport> {
        tracing::info!("Running IR with {} nodes", ir.nodes.len());
        self.execute(&BacktestPlan::for_ir(ir))
    }
}

/// The traded signal and weights of a run, one column per asset in
/// canonical (sorted) order; `prices` is the price frame in that order.
#[derive(Debug, Clone)]
pub struct SignalPanel {
    pub assets: Vec<String>,
    /// `signals[asset][row]`; `NaN` where the signal is missing.
    pub signals: Vec<Vec<f64>>,
    /// `weights[asset][row]`: the target weights the signal gives on that
    /// date (the backtester applies them one bar later).
    pub weights: Vec<Vec<f64>>,
    pub prices: DataFrame,
}

impl SignalPanel {
    /// The weights as a frame with one column per asset.
    pub fn weights_frame(&self) -> Result<DataFrame> {
        let cols: Vec<Column> = self
            .assets
            .iter()
            .zip(&self.weights)
            .map(|(a, w)| Column::new(a.clone().into(), w.clone()))
            .collect();
        DataFrame::new(cols)
            .map_err(|e| sig_types::SigcError::Runtime(format!("Failed to create weights: {}", e)))
    }
}

/// A column as `f64`, `NaN` where missing.
fn column_values(df: &DataFrame, name: &str) -> Result<Vec<f64>> {
    let err = |m: String| sig_types::SigcError::Runtime(m);
    let s = df
        .column(name)
        .map_err(|e| err(format!("Column not found: {}", e)))?
        .cast(&DataType::Float64)
        .map_err(|e| err(format!("Column '{}' is not numeric: {}", name, e)))?;
    Ok(s.f64()
        .map_err(|e| err(format!("Cast failed: {}", e)))?
        .into_iter()
        .map(|v| v.unwrap_or(f64::NAN))
        .collect())
}

/// Sortable date keys: strings as they are (ISO dates sort correctly),
/// numbers zero-padded so that they sort numerically.
fn date_keys(df: &DataFrame, what: &str) -> Result<Vec<Option<String>>> {
    let c = df.column("date").map_err(|_| {
        sig_types::SigcError::Runtime(format!(
            "{} has no `date` column, so it cannot be lined up with the prices",
            what
        ))
    })?;
    let numeric = c.dtype().is_numeric();
    let s = c
        .cast(&DataType::String)
        .map_err(|e| sig_types::SigcError::Runtime(format!("Bad dates in {}: {}", what, e)))?;
    Ok(s.str()
        .map_err(|e| sig_types::SigcError::Runtime(format!("Bad dates in {}: {}", what, e)))?
        .into_iter()
        .map(|v| {
            v.map(|d| {
                if numeric {
                    format!("{:0>24}", d)
                } else {
                    d.to_string()
                }
            })
        })
        .collect())
}

/// Line a secondary source up with the price dates: on each price date, the
/// latest row of `df` dated on or before it (as of that date). Assets the
/// source lacks are missing (`NaN`). Rows dated after a price date are never
/// used for it, so the source cannot leak future values.
fn align_asof(
    prices: &DataFrame,
    df: &DataFrame,
    name: &str,
    assets: &[String],
) -> Result<Vec<Vec<f64>>> {
    let what = format!("data source '{}'", name);
    let price_dates = date_keys(prices, "the price data")?;
    let src_dates = date_keys(df, &what)?;
    let mut idx: Vec<usize> = (0..src_dates.len())
        .filter(|&i| src_dates[i].is_some())
        .collect();
    idx.sort_by(|&a, &b| src_dates[a].cmp(&src_dates[b]));
    let sorted: Vec<&str> = idx
        .iter()
        .map(|&i| src_dates[i].as_deref().unwrap())
        .collect();

    // For each price row, the source row to use, if any.
    let pick: Vec<Option<usize>> = price_dates
        .iter()
        .map(|d| {
            let d = d.as_deref()?;
            let n = sorted.partition_point(|s| *s <= d);
            (n > 0).then(|| idx[n - 1])
        })
        .collect();

    let mut labels = label_codes(df, name, assets, &idx)?;
    let mut out = Vec::with_capacity(assets.len());
    for (j, a) in assets.iter().enumerate() {
        if df.column(a).is_err() {
            out.push(vec![f64::NAN; pick.len()]);
            continue;
        }
        let vals = match labels.as_mut() {
            Some(cols) => std::mem::take(&mut cols[j]),
            None => column_values(df, a)?,
        };
        out.push(
            pick.iter()
                .map(|p| p.map(|i| vals[i]).unwrap_or(f64::NAN))
                .collect(),
        );
    }
    Ok(out)
}

/// Text cells that mean "no value" in a column of group labels.
fn is_missing_label(s: &str) -> bool {
    matches!(
        s.to_ascii_lowercase().as_str(),
        "" | "na" | "n/a" | "nan" | "null" | "none"
    )
}

/// Group labels as numeric codes, for sources such as `sector` that name
/// groups in text (`Energy`, `Financials`) rather than by number.
///
/// A source is read as labels only when it is all text: at least one of the
/// `assets`' cells is text, and none of the non-missing cells parses as a
/// number (missing cells are empty or a marker, see [`is_missing_label`]).
/// Otherwise this returns `None` and the values are used as numbers, as
/// before. A source that mixes numbers and text (a price file with a stray
/// `-` or `n.a.`, say) stays numeric, its text cells become `NaN`, and a
/// warning names the source and one such cell.
///
/// In a label source each distinct label gets a code: 1, 2, ... in the order
/// the labels first appear, walking the rows in date order (`rows`) and the
/// assets in canonical order. Missing cells are `NaN`, as they are for
/// numeric sources. Because a label's code depends only on rows dated up to
/// its first appearance, codes never carry information from later dates.
/// `neutralize` only compares groups for equality, so text labels and the
/// equivalent numeric codes give identical results.
fn label_codes(
    df: &DataFrame,
    name: &str,
    assets: &[String],
    rows: &[usize],
) -> Result<Option<Vec<Vec<f64>>>> {
    let err = |m: String| sig_types::SigcError::Runtime(m);
    let mut cols: Vec<Option<Vec<Option<String>>>> = Vec::with_capacity(assets.len());
    let mut first_text: Option<(String, String)> = None;
    let mut first_number: Option<(String, String)> = None;
    for a in assets {
        let Ok(c) = df.column(a) else {
            cols.push(None);
            continue;
        };
        if c.dtype().is_numeric() {
            // Typed as numbers by the reader: no text can be in it. If it
            // holds any number the source is not read as labels at all;
            // otherwise every cell is missing.
            if c.null_count() < c.len() && first_number.is_none() {
                first_number = Some((a.clone(), "numbers".to_string()));
            }
            cols.push(Some(vec![None; c.len()]));
            continue;
        }
        let s = c
            .cast(&DataType::String)
            .map_err(|e| err(format!("Column '{}' cannot be read as labels: {}", a, e)))?;
        let keys: Vec<Option<String>> = s
            .str()
            .map_err(|e| err(format!("Column '{}' cannot be read as labels: {}", a, e)))?
            .into_iter()
            .map(|v| {
                let v = v?.trim();
                if is_missing_label(v) {
                    return None;
                }
                let seen = if v.parse::<f64>().is_ok() {
                    &mut first_number
                } else {
                    &mut first_text
                };
                if seen.is_none() {
                    *seen = Some((a.clone(), format!("{:?}", v)));
                }
                Some(v.to_string())
            })
            .collect();
        cols.push(Some(keys));
    }
    let Some((text_col, text_cell)) = first_text else {
        return Ok(None);
    };
    if let Some((num_col, num_cell)) = first_number {
        tracing::warn!(
            "data source '{}' mixes numbers and text (column '{}' has {}, column '{}' has {}): \
             reading it as numbers, so its text cells are missing",
            name,
            text_col,
            text_cell,
            num_col,
            num_cell
        );
        return Ok(None);
    }
    let mut codes: HashMap<String, f64> = HashMap::new();
    for &i in rows {
        for keys in cols.iter().flatten() {
            if let Some(k) = &keys[i] {
                let next = codes.len() as f64 + 1.0;
                codes.entry(k.clone()).or_insert(next);
            }
        }
    }
    Ok(Some(
        cols.into_iter()
            .map(|keys| match keys {
                Some(keys) => keys
                    .iter()
                    .map(|k| {
                        k.as_ref()
                            .and_then(|k| codes.get(k).copied())
                            .unwrap_or(f64::NAN)
                    })
                    .collect(),
                None => Vec::new(),
            })
            .collect(),
    ))
}

impl Default for Runtime {
    fn default() -> Self {
        Self::new()
    }
}

/// A stable blake3 hash of the plan: source hash, dates, universe and the
/// sorted parameters. Matches a weights table to the report it came from.
fn plan_hash(plan: &BacktestPlan) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(plan.ir.metadata.source_hash.as_bytes());
    hasher.update(b"\0");
    hasher.update(plan.start_date.as_bytes());
    hasher.update(b"\0");
    hasher.update(plan.end_date.as_bytes());
    hasher.update(b"\0");
    hasher.update(plan.universe.as_bytes());
    hasher.update(b"\0");
    let mut params: Vec<(&String, &f64)> = plan.parameters.iter().collect();
    params.sort_by(|a, b| a.0.cmp(b.0));
    for (key, value) in params {
        hasher.update(key.as_bytes());
        hasher.update(b"=");
        hasher.update(value.to_string().as_bytes());
        hasher.update(b";");
    }
    hasher.finalize().to_hex().to_string()
}
