//! Backtesting engine for portfolio strategies

use polars::prelude::*;
use sig_types::{
    BacktestMetrics, BacktestPlan, BacktestReport, PositionHistory, Result, SigcError,
};

/// Backtester for evaluating portfolio strategies
pub struct Backtester {
    /// Transaction cost in basis points
    pub cost_bps: f64,
    /// Slippage model coefficient
    pub slippage_coef: f64,
}

impl Backtester {
    pub fn new() -> Self {
        Backtester {
            cost_bps: 5.0,
            slippage_coef: 0.1,
        }
    }

    /// Run a backtest given weights and prices
    pub fn run(
        &self,
        weights: &DataFrame,
        prices: &DataFrame,
        _plan: &BacktestPlan,
    ) -> Result<BacktestReport> {
        self.run_with_periods(weights, prices, _plan, 252)
    }

    /// Set the number of observations per year without changing the price calendar.
    pub fn run_with_periods(
        &self,
        weights: &DataFrame,
        prices: &DataFrame,
        _plan: &BacktestPlan,
        periods_per_year: u32,
    ) -> Result<BacktestReport> {
        if periods_per_year == 0 {
            return Err(SigcError::Runtime(
                "periods_per_year must be positive".into(),
            ));
        }
        let periods = f64::from(periods_per_year);
        // Calculate returns from prices
        let returns = self.calculate_returns(prices)?;

        // Calculate portfolio returns and turnover
        let (port_returns, turnover) =
            self.calculate_portfolio_returns(weights, &returns, periods)?;

        // Extract returns series as Vec
        let returns_series: Vec<f64> = port_returns
            .f64()
            .map(|ca| ca.into_iter().map(|v| v.unwrap_or(0.0)).collect())
            .unwrap_or_default();

        // Calculate metrics
        let metrics = self.calculate_metrics(&port_returns, turnover, periods)?;

        // Keep the weights and asset returns of every bar for export.
        let positions = self.build_position_history(weights, &returns)?;

        Ok(BacktestReport {
            plan_hash: String::new(),
            executed_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            metrics,
            positions: Some(positions),
            returns_series,
            benchmark_metrics: None,
        })
    }

    /// The weights and asset returns of every bar, in row order.
    fn build_position_history(
        &self,
        weights: &DataFrame,
        returns: &DataFrame,
    ) -> Result<PositionHistory> {
        let err = |m: String| SigcError::Runtime(m);
        // Frames without a `date` column (unit tests build them) keep empty dates.
        let dates: Vec<String> = match weights.column("date").or_else(|_| returns.column("date")) {
            Ok(date_col) => date_col
                .cast(&DataType::String)
                .map_err(|e| err(format!("Bad dates: {}", e)))?
                .str()
                .map_err(|e| err(format!("Bad dates: {}", e)))?
                .into_iter()
                .map(|v| v.unwrap_or_default().to_string())
                .collect(),
            Err(_) => Vec::new(),
        };

        let assets: Vec<String> = weights
            .get_column_names()
            .iter()
            .filter(|&name| *name != "date")
            .map(|s| s.to_string())
            .collect();

        let mut history = PositionHistory::new(assets.clone());
        for row in 0..weights.height() {
            let mut w = Vec::with_capacity(assets.len());
            let mut r = Vec::with_capacity(assets.len());
            for asset in &assets {
                w.push(bar_value(weights, asset, row));
                r.push(bar_value(returns, asset, row));
            }
            history.add_day(dates.get(row).cloned().unwrap_or_default(), w, r);
        }
        Ok(history)
    }

    fn calculate_returns(&self, prices: &DataFrame) -> Result<DataFrame> {
        let mut return_cols = Vec::new();

        for col in prices.get_columns() {
            if col.name().as_str() == "date" {
                return_cols.push(col.clone());
                continue;
            }

            let shifted = col.shift(1);
            let returns = (col / &shifted)
                .map_err(|e| SigcError::Runtime(format!("Return calc failed: {}", e)))?
                - 1.0;

            return_cols.push(returns.with_name(col.name().clone()));
        }

        DataFrame::new(return_cols)
            .map_err(|e| SigcError::Runtime(format!("DataFrame creation failed: {}", e)))
    }

    fn calculate_portfolio_returns(
        &self,
        weights: &DataFrame,
        returns: &DataFrame,
        periods_per_year: f64,
    ) -> Result<(Series, f64)> {
        let n_rows = returns.height();
        if n_rows == 0 {
            return Ok((Series::new("port_returns".into(), vec![0.0f64]), 0.0));
        }

        let mut port_returns = vec![0.0f64; n_rows];
        let mut total_turnover = 0.0;
        let mut prev_weights: Option<Vec<f64>> = None;

        // Get asset names from weights (excluding date)
        let weight_cols: Vec<String> = weights
            .get_column_names()
            .iter()
            .filter(|&name| *name != "date")
            .map(|s| s.to_string())
            .collect();

        // One-bar execution lag: the position decided at the close of bar
        // t can only earn the return from bar t+1, so portfolio return at
        // bar t is `weights[t-1] . returns[t]`. Using same-bar weights *and*
        // returns would be the textbook look-ahead bias.
        for t in 0..n_rows {
            let mut current_weights = Vec::with_capacity(weight_cols.len());
            for col_name in &weight_cols {
                let weight = weights
                    .column(col_name)
                    .ok()
                    .and_then(|c| c.f64().ok())
                    .and_then(|ca| ca.get(t))
                    .unwrap_or(0.0);
                current_weights.push(weight);
            }

            if let Some(ref prev) = prev_weights {
                // Earn returns at bar t on the position held from bar t-1.
                let mut period_return = 0.0;
                for (i, col_name) in weight_cols.iter().enumerate() {
                    let ret = returns
                        .column(col_name)
                        .ok()
                        .and_then(|c| c.f64().ok())
                        .and_then(|ca| ca.get(t))
                        .unwrap_or(0.0);
                    period_return += prev[i] * ret;
                }
                // Trading cost on the t-1 -> t rebalance.
                let turnover: f64 = current_weights
                    .iter()
                    .zip(prev.iter())
                    .map(|(curr, prev)| (curr - prev).abs())
                    .sum();
                total_turnover += turnover;
                period_return -= turnover * self.cost_bps / 10000.0;
                port_returns[t] = period_return;
            } else {
                // Bar 0: no prior position to earn anything.
                port_returns[t] = 0.0;
            }

            prev_weights = Some(current_weights);
        }

        // Annualize mean turnover per bar
        let annualized_turnover = if n_rows > 1 {
            total_turnover / n_rows as f64 * periods_per_year
        } else {
            0.0
        };

        Ok((
            Series::new("port_returns".into(), port_returns),
            annualized_turnover,
        ))
    }

    fn calculate_metrics(
        &self,
        returns: &Series,
        turnover: f64,
        periods_per_year: f64,
    ) -> Result<BacktestMetrics> {
        let returns_f64 = returns
            .f64()
            .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;

        // Collect returns into vec for multiple passes
        let returns_vec: Vec<f64> = returns_f64.into_iter().map(|v| v.unwrap_or(0.0)).collect();

        // Total return (cumulative)
        let mut cum_return: f64 = 1.0;
        let mut max_cum: f64 = 1.0;
        let mut max_drawdown: f64 = 0.0;
        let mut sum = 0.0;
        let mut sum_sq = 0.0;
        let mut downside_sum_sq = 0.0;
        let mut wins = 0;
        let mut losses = 0;
        let mut win_total = 0.0;
        let mut loss_total = 0.0;

        for &val in &returns_vec {
            cum_return *= 1.0 + val;
            max_cum = max_cum.max(cum_return);
            let drawdown = 1.0 - cum_return / max_cum;
            max_drawdown = max_drawdown.max(drawdown);

            sum += val;
            sum_sq += val * val;

            // Downside deviation (for Sortino)
            if val < 0.0 {
                downside_sum_sq += val * val;
                losses += 1;
                loss_total += val.abs();
            } else if val > 0.0 {
                wins += 1;
                win_total += val;
            }
        }

        let count = returns_vec.len();
        let total_return = cum_return - 1.0;

        let years = count as f64 / periods_per_year;
        let annualized_return = if years > 0.0 {
            (1.0 + total_return).powf(1.0 / years) - 1.0
        } else {
            0.0
        };

        // Preserve the legacy default, including extreme samples with an
        // unrepresentable annualised return. New bases fail explicitly.
        if periods_per_year != 252.0 && !annualized_return.is_finite() {
            return Err(SigcError::Runtime(
                "annualized return is not finite for this observation frequency".into(),
            ));
        }

        // Sharpe ratio
        let mean = if count > 0 { sum / count as f64 } else { 0.0 };
        let variance = if count > 1 {
            (sum_sq - sum * sum / count as f64) / (count - 1) as f64
        } else {
            0.0
        };
        let std = variance.sqrt();
        let sharpe_ratio = if std > 0.0 {
            mean / std * periods_per_year.sqrt()
        } else {
            0.0
        };

        // Sortino ratio (downside deviation)
        let downside_std = if count > 0 {
            (downside_sum_sq / count as f64).sqrt()
        } else {
            0.0
        };
        let sortino_ratio = if downside_std > 0.0 {
            mean / downside_std * periods_per_year.sqrt()
        } else {
            0.0
        };

        // Calmar ratio (return / max drawdown)
        let calmar_ratio = if max_drawdown > 0.0 {
            annualized_return / max_drawdown
        } else {
            0.0
        };

        // Win rate
        let win_rate = if count > 0 {
            wins as f64 / count as f64
        } else {
            0.0
        };

        // Profit factor (gross profit / gross loss). None when there are no
        // losing periods: the ratio is undefined, and 0.0 would rank such a
        // strategy below every losing one.
        let profit_factor = if loss_total > 0.0 {
            Some(win_total / loss_total)
        } else {
            None
        };

        Ok(BacktestMetrics {
            total_return,
            annualized_return,
            sharpe_ratio,
            max_drawdown,
            turnover,
            sortino_ratio,
            calmar_ratio,
            win_rate,
            profit_factor,
        })
    }
}

impl Default for Backtester {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn execution_lag_prevents_same_bar_lookahead() {
        // Foresight strategy: take a +1 position only on the bar that spikes.
        // Same-bar trading would earn the 10% spike; the 1-bar lag must not.
        let weights = df!("A" => &[0.0, 1.0, 0.0]).unwrap();
        let returns = df!("A" => &[0.0, 0.10, 0.0]).unwrap();
        let bt = Backtester {
            cost_bps: 0.0,
            slippage_coef: 0.0,
        };
        let (port, _) = bt
            .calculate_portfolio_returns(&weights, &returns, 252.)
            .unwrap();
        let series: Vec<f64> = port
            .f64()
            .unwrap()
            .into_iter()
            .map(|v| v.unwrap())
            .collect();
        assert_eq!(series.len(), 3);
        let total: f64 = series.iter().sum();
        assert!(
            total.abs() < 1e-12,
            "execution lag must drop the same-bar look-ahead profit; got total {total}"
        );
    }

    #[test]
    fn execution_lag_earns_with_held_position() {
        // Holding A across bars 0..3 should earn the bar-1 and bar-2 returns,
        // proving the lag doesn't drop legitimate P&L.
        let weights = df!("A" => &[1.0, 1.0, 1.0]).unwrap();
        let returns = df!("A" => &[0.0, 0.10, 0.05]).unwrap();
        let bt = Backtester {
            cost_bps: 0.0,
            slippage_coef: 0.0,
        };
        let (port, _) = bt
            .calculate_portfolio_returns(&weights, &returns, 252.)
            .unwrap();
        let series: Vec<f64> = port
            .f64()
            .unwrap()
            .into_iter()
            .map(|v| v.unwrap())
            .collect();
        // bar 0: no prior position -> 0; bar 1: prev=1*ret=0.10; bar 2: prev=1*ret=0.05
        assert_eq!(series, vec![0.0, 0.10, 0.05]);
    }

    #[test]
    fn positions_carry_weights_and_returns_of_every_bar() {
        let prices = df!(
            "date" => &["2024-01-01", "2024-01-02", "2024-01-03"],
            "A" => &[100.0, 110.0, 121.0],
            "B" => &[50.0, 50.0, 55.0]
        )
        .unwrap();
        let weights = df!(
            "date" => &["2024-01-01", "2024-01-02", "2024-01-03"],
            "A" => &[1.0, 0.5, 0.0],
            "B" => &[0.0, 0.5, 1.0]
        )
        .unwrap();
        let ir = sig_compiler::Compiler::new()
            .compile(
                "data:\n  prices: load csv from \"prices.csv\"\n\nsignal s:\n  emit -ret(prices, 1)\n",
            )
            .unwrap();
        let plan = BacktestPlan {
            ir,
            start_date: String::new(),
            end_date: String::new(),
            universe: "default".into(),
            parameters: Default::default(),
        };

        let report = Backtester::new().run(&weights, &prices, &plan).unwrap();
        let positions = report.positions.expect("positions should be populated");
        assert_eq!(positions.assets, vec!["A".to_string(), "B".to_string()]);
        assert_eq!(
            positions.dates,
            vec!["2024-01-01", "2024-01-02", "2024-01-03"]
        );
        assert_eq!(
            positions.weights,
            vec![vec![1.0, 0.0], vec![0.5, 0.5], vec![0.0, 1.0]]
        );
        // bar 1: A +10%, B 0%; bar 2: A +10%, B +10%
        assert!((positions.asset_returns[1][0] - 0.10).abs() < 1e-12);
        assert!(positions.asset_returns[1][1].abs() < 1e-12);
        assert!((positions.asset_returns[2][1] - 0.10).abs() < 1e-12);
    }

    #[test]
    fn annualization_preserves_period_results() {
        let weights = df!("A"=> &[0.5,0.3,0.8,0.7,0.4]).unwrap();
        let returns = df!("A"=> &[0.0,0.01,-0.005,0.002,-0.001]).unwrap();
        let b = Backtester::new();
        let measure = |n| {
            let (r, t) = b
                .calculate_portfolio_returns(&weights, &returns, n)
                .unwrap();
            b.calculate_metrics(&r, t, n).unwrap()
        };
        let a = measure(252.);
        assert!(a.turnover > 0. && a.max_drawdown > 0. && a.sharpe_ratio.abs() > 0.);
        for n in [365., 8760.] {
            let x = measure(n);
            let k = n / 252.;
            assert_eq!(x.total_return, a.total_return);
            assert_eq!(x.max_drawdown, a.max_drawdown);
            assert!((x.turnover - a.turnover * k).abs() < 1e-10);
            assert!((x.sharpe_ratio - a.sharpe_ratio * k.sqrt()).abs() < 1e-10);
            assert!((x.sortino_ratio - a.sortino_ratio * k.sqrt()).abs() < 1e-10);
            assert!((x.annualized_return - (1. + a.total_return).powf(n / 5.) + 1.).abs() < 1e-10);
        }
    }

    #[test]
    fn annualization_default_and_zero_guard() {
        let ir=sig_compiler::Compiler::new().compile("data:\n  prices: load csv from \"prices.csv\"\n\nsignal s:\n  emit -ret(prices, 1)\n").unwrap();
        let plan = BacktestPlan {
            ir,
            start_date: "2020-01-01".into(),
            end_date: "2020-01-05".into(),
            universe: "default".into(),
            parameters: Default::default(),
        };
        let weights = df!("A"=> &[0.5,0.3,0.8,0.7,0.4]).unwrap();
        let prices = df!("A"=> &[100.,101.,100.,102.,101.]).unwrap();
        let b = Backtester::new();
        let run = |n| b.run_with_periods(&weights, &prices, &plan, n);
        assert!(run(0).is_err());
        let a = b.run(&weights, &prices, &plan).unwrap();
        let x = run(252).unwrap();
        let y = run(365).unwrap();
        assert_eq!(a.returns_series, y.returns_series);
        assert_eq!(
            a.metrics.sharpe_ratio.to_bits(),
            x.metrics.sharpe_ratio.to_bits()
        );
        assert_eq!(a.metrics.turnover.to_bits(), x.metrics.turnover.to_bits());
        assert!(
            (y.metrics.sharpe_ratio / a.metrics.sharpe_ratio - (365_f64 / 252.).sqrt()).abs()
                < 1e-12
        );
    }

    #[test]
    fn legacy_overflow_does_not_discard_period_metrics() {
        let b = Backtester::new();
        let r = Series::new("returns".into(), vec![0., 99999.]);
        let m = b.calculate_metrics(&r, 0., 252.).unwrap();
        assert_eq!(m.total_return, 99999.);
        assert!(m.sharpe_ratio.is_finite());
        assert!(m.annualized_return.is_infinite());
        assert!(b.calculate_metrics(&r, 0., 365.).is_err());
    }

    #[test]
    fn reject_overflow_when_annualizing_short_samples() {
        let r = Series::new("returns".into(), vec![0., 0.5, 0.5, 0.5, 0.5, 0.5]);
        let b = Backtester::new();
        assert!(b
            .calculate_metrics(&r, 0., 252.)
            .unwrap()
            .annualized_return
            .is_finite());
        assert!(b.calculate_metrics(&r, 0., 8760.).is_err());
    }

    #[test]
    fn test_backtest_metrics() {
        let returns = Series::new("returns".into(), vec![0.01, -0.005, 0.02, -0.01, 0.015]);
        let backtester = Backtester::new();
        let metrics = backtester.calculate_metrics(&returns, 2.5, 252.).unwrap();

        assert!(metrics.total_return > 0.0);
        assert!(metrics.max_drawdown >= 0.0);
        assert_eq!(metrics.turnover, 2.5);
    }

    fn profit_factor_of(values: Vec<f64>) -> Option<f64> {
        let returns = Series::new("returns".into(), values);
        Backtester::new()
            .calculate_metrics(&returns, 0.0, 252.)
            .unwrap()
            .profit_factor
    }

    #[test]
    fn test_profit_factor_is_gross_profit_over_gross_loss() {
        // Wins 0.045, losses 0.015: 3.0 (average win / average loss would give 2.0).
        let pf = profit_factor_of(vec![0.01, -0.005, 0.02, -0.01, 0.015]).unwrap();
        assert!((pf - 3.0).abs() < 1e-12, "got {pf}");

        // Wins 0.15, losses 0.20: 0.75 (average win / average loss would give 0.375).
        let pf = profit_factor_of(vec![0.10, -0.20, 0.05]).unwrap();
        assert!((pf - 0.75).abs() < 1e-12, "got {pf}");
    }

    #[test]
    fn test_profit_factor_is_none_without_losing_periods() {
        assert_eq!(profit_factor_of(vec![0.01, 0.02, 0.03]), None);
        // No gains and no losses is also undefined.
        assert_eq!(profit_factor_of(vec![0.0, 0.0]), None);
    }
}

/// A cell as `f64`, `NaN` when the column or the row is missing.
fn bar_value(df: &DataFrame, name: &str, row: usize) -> f64 {
    let Ok(col) = df.column(name) else {
        return f64::NAN;
    };
    let Ok(cast) = col.cast(&DataType::Float64) else {
        return f64::NAN;
    };
    let Ok(ca) = cast.f64() else {
        return f64::NAN;
    };
    ca.get(row).unwrap_or(f64::NAN)
}
