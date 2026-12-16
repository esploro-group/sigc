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
pub mod kernels;
pub mod market_data;
pub mod metrics;
pub mod mmap_data;
pub mod optimize;
pub mod panel;
pub mod parallel;
pub mod portfolio_opt;
pub mod regime;
pub mod reporting;
pub mod result_store;
pub mod rigor;
pub mod risk_models;
pub mod safety;
pub mod scheduler;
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
    AlertConfig, BacktestConfig, CacheConfig, DataConfig, DatabaseConfig, ExecutionConfig,
    LoggingConfig, RuntimeConfig, StrategyParams,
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
pub use integrations::{
    AlpacaAccount, AlpacaBroker, AlpacaOrder, AlpacaOrderResponse, AlpacaPosition,
    IntegrationRegistry, MarketDataProvider, Quote, StreamingClient, YahooFinance,
};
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
    bhy_adjust, bonferroni_haircut, deflated_sharpe_ratio, expected_max_sharpe, holm_adjust,
    min_track_record_length, norm_cdf, norm_ppf, pbo_cscv, permutation_sharpe_pvalue,
    probabilistic_sharpe_ratio, Haircut, PboResult, ReturnStats, RigorReport,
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
    engine: Engine,
    backtester: Backtester,
}

impl Runtime {
    /// Create a new runtime instance
    pub fn new() -> Self {
        Runtime {
            cache: None,
            engine: Engine::new(),
            backtester: Backtester::new(),
        }
    }

    /// Create a runtime with caching enabled
    pub fn with_cache(cache: sig_cache::Cache) -> Self {
        Runtime {
            cache: Some(cache),
            engine: Engine::new(),
            backtester: Backtester::new(),
        }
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

    /// Load the price panel referenced by the plan (its first data source),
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
        let n_outputs = plan.ir.outputs.len();
        tracing::info!(
            "Computing IR ({} outputs, {} nodes) on {} rows",
            n_outputs,
            plan.ir.nodes.len(),
            prices.height()
        );

        // Get all price columns (exclude date)
        let col_names: Vec<String> = prices
            .get_column_names()
            .iter()
            .filter(|&name| *name != "date")
            .map(|s| s.to_string())
            .collect();

        let n_assets = col_names.len();
        let n_rows = prices.height();

        // Get input name from data source
        let input_name = plan
            .ir
            .metadata
            .data_sources
            .first()
            .map(|d| d.name.clone())
            .unwrap_or_else(|| "prices".to_string());

        // The signal the portfolio trades, and its long/short fractions.
        // Without a portfolio block: the first emitted signal, 20% each side.
        let portfolio = plan.ir.metadata.portfolio.as_ref();
        let traded = portfolio.map(|p| p.output).unwrap_or(0);
        let (long_pct, short_pct) = portfolio
            .map(|p| (p.long_pct, p.short_pct))
            .unwrap_or((0.2, 0.2));

        // Execute IR for each asset to get per-asset signals
        let mut asset_signals: Vec<Vec<f64>> = Vec::with_capacity(n_assets);

        for col_name in &col_names {
            let col = prices
                .column(col_name)
                .map_err(|e| sig_types::SigcError::Runtime(format!("Column not found: {}", e)))?;

            let values: Vec<f64> = col
                .f64()
                .map_err(|e| sig_types::SigcError::Runtime(format!("Cast failed: {}", e)))?
                .into_iter()
                .map(|v| v.unwrap_or(f64::NAN))
                .collect();

            let mut inputs: HashMap<String, Series> = HashMap::new();
            inputs.insert(
                input_name.clone(),
                Series::new(col_name.clone().into(), values),
            );

            // Execute IR graph for this asset
            let outputs = self.engine.execute(&plan.ir, &inputs)?;

            let mut signal: Vec<f64> = if let Some(output) = outputs.get(traded) {
                output
                    .f64()
                    .map(|ca| ca.into_iter().map(|v| v.unwrap_or(0.0)).collect())
                    .unwrap_or_else(|_| vec![0.0; n_rows])
            } else {
                vec![0.0; n_rows]
            };
            // A constant signal (`emit 1.0`) is a one-element series.
            if signal.len() == 1 && n_rows > 1 {
                signal = vec![signal[0]; n_rows];
            }
            signal.resize(n_rows, 0.0);

            asset_signals.push(signal);
        }

        // Convert signals to weights using cross-sectional ranking and long/short
        let mut weight_cols: Vec<Column> = Vec::with_capacity(n_assets);

        for t in 0..n_rows {
            // Get cross-section of signals at time t
            let mut xs: Vec<(usize, f64)> = asset_signals
                .iter()
                .enumerate()
                .map(|(i, signals)| (i, signals[t]))
                .collect();

            // Rank signals cross-sectionally
            xs.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));

            // Create long/short weights based on rank
            let mut weights_t = vec![0.0; n_assets];
            let top_n = ((n_assets as f64 * long_pct).ceil() as usize).min(n_assets);
            // Never hold an asset on both sides.
            let bottom_n = ((n_assets as f64 * short_pct).ceil() as usize).min(n_assets - top_n);

            // Short bottom ranked
            for i in 0..bottom_n {
                let asset_idx = xs[i].0;
                weights_t[asset_idx] = -1.0 / bottom_n as f64;
            }

            // Long top ranked
            for i in (n_assets.saturating_sub(top_n))..n_assets {
                let asset_idx = xs[i].0;
                weights_t[asset_idx] = 1.0 / top_n as f64;
            }

            // Store weights for this time period
            if t == 0 {
                for i in 0..n_assets {
                    weight_cols.push(Column::new(col_names[i].clone().into(), vec![weights_t[i]]));
                }
            } else {
                for i in 0..n_assets {
                    let col = weight_cols[i].as_series().ok_or_else(|| {
                        sig_types::SigcError::Runtime("Series conversion failed".to_string())
                    })?;
                    let mut values: Vec<f64> = col
                        .f64()
                        .map_err(|e| {
                            sig_types::SigcError::Runtime(format!("Cast to f64 failed: {}", e))
                        })?
                        .into_iter()
                        .map(|v| v.unwrap_or(0.0))
                        .collect();
                    values.push(weights_t[i]);
                    weight_cols[i] = Column::new(col_names[i].clone().into(), values);
                }
            }
        }

        let weights = DataFrame::new(weight_cols).map_err(|e| {
            sig_types::SigcError::Runtime(format!("Failed to create weights: {}", e))
        })?;

        // Run backtest
        let report = self.backtester.run(&weights, &prices, plan)?;

        tracing::info!(
            "Backtest complete: return={:.2}%, sharpe={:.2}, drawdown={:.2}%",
            report.metrics.total_return * 100.0,
            report.metrics.sharpe_ratio,
            report.metrics.max_drawdown * 100.0
        );

        Ok(report)
    }

    /// Execute IR with the plan its `portfolio` block describes (see
    /// `BacktestPlan::for_ir`): its date range, or the whole data file.
    pub fn run_ir(&mut self, ir: &Ir) -> Result<BacktestReport> {
        tracing::info!("Running IR with {} nodes", ir.nodes.len());
        self.execute(&BacktestPlan::for_ir(ir))
    }
}

impl Default for Runtime {
    fn default() -> Self {
        Self::new()
    }
}
