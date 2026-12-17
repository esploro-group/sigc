//! Incremental computation support
//!
//! Enables efficient updates when new data arrives without full recomputation.

use crate::kernels;
use polars::prelude::*;
use sig_types::{Result, SigcError};
use std::collections::HashMap;

/// State for incremental rolling mean: each update returns what
/// `kernels::rolling_mean` gives at the same value. A TA-Lib SMA stream from
/// the first full window on.
///
/// Unlike batch, a window outside 1 to 100,000 is not an error: every mean
/// after the warm-up is NaN.
#[derive(Debug, Clone)]
pub struct RollingMeanState {
    window: usize,
    /// Finite values seen so far
    seen: usize,
    prefix: kernels::PrefixMean,
    history: Vec<f64>,
    stream: Option<ta_lib::SmaStream>,
    ended: bool,
    current: f64,
}

impl RollingMeanState {
    pub fn new(window: usize) -> Self {
        RollingMeanState {
            window,
            seen: 0,
            prefix: kernels::PrefixMean::default(),
            history: Vec::new(),
            stream: None,
            ended: kernels::ta_lib_period("rolling_mean", window, 1).is_err(),
            current: 0.0,
        }
    }

    pub fn window(&self) -> usize {
        self.window
    }

    /// Update with a new value and return the new mean
    pub fn update(&mut self, value: f64) -> f64 {
        if !value.is_finite() {
            return f64::NAN;
        }
        let index = self.seen;
        self.seen = self.seen.saturating_add(1);
        self.current = if index + 1 < self.window {
            if !self.ended {
                self.history.push(value);
            }
            self.prefix.push(value)
        } else if self.ended {
            f64::NAN
        } else if let Some(stream) = &mut self.stream {
            stream.update(value).unwrap_or_else(|_| {
                self.ended = true;
                f64::NAN
            })
        } else {
            self.history.push(value);
            let opened = ta_lib::Core::new().sma_open(&self.history, self.window as i32);
            self.history = Vec::new();
            match opened {
                Ok((stream, mean)) => {
                    self.stream = Some(stream);
                    mean
                }
                Err(_) => {
                    self.ended = true;
                    f64::NAN
                }
            }
        };
        self.current
    }

    /// Update with multiple values
    pub fn update_batch(&mut self, values: &[f64]) -> Vec<f64> {
        values.iter().map(|&v| self.update(v)).collect()
    }

    /// Get current mean without adding a value
    pub fn current(&self) -> f64 {
        self.current
    }
}

/// State for incremental rolling standard deviation: each update returns
/// what `kernels::rolling_std` gives at the same value. From window 2, a
/// TA-Lib STDDEV stream from the first full window on.
///
/// Unlike batch, a window outside 1 to 100,000 is not an error: every
/// standard deviation after the warm-up is NaN.
#[derive(Debug, Clone)]
pub struct RollingStdState {
    window: usize,
    /// Finite values seen so far
    seen: usize,
    prefix: kernels::PrefixStd,
    history: Vec<f64>,
    stream: Option<ta_lib::StddevStream>,
    ended: bool,
}

impl RollingStdState {
    pub fn new(window: usize) -> Self {
        RollingStdState {
            window,
            seen: 0,
            prefix: kernels::PrefixStd::default(),
            history: Vec::new(),
            stream: None,
            ended: kernels::rolling_std_period(window).is_err(),
        }
    }

    pub fn window(&self) -> usize {
        self.window
    }

    pub fn update(&mut self, value: f64) -> f64 {
        if !value.is_finite() {
            return f64::NAN;
        }
        if self.window == 1 {
            return 0.0;
        }
        let index = self.seen;
        self.seen = self.seen.saturating_add(1);
        if index + 1 < self.window {
            if !self.ended {
                self.history.push(value);
            }
            return self.prefix.push(value);
        }
        if self.ended {
            return f64::NAN;
        }
        if let Some(stream) = &mut self.stream {
            return stream.update(value).unwrap_or_else(|_| {
                self.ended = true;
                f64::NAN
            });
        }
        self.history.push(value);
        let opened = ta_lib::Core::new().stddev_open(&self.history, self.window as i32, 1.0);
        self.history = Vec::new();
        match opened {
            Ok((stream, std)) => {
                self.stream = Some(stream);
                std
            }
            Err(_) => {
                self.ended = true;
                f64::NAN
            }
        }
    }

    pub fn update_batch(&mut self, values: &[f64]) -> Vec<f64> {
        values.iter().map(|&v| self.update(v)).collect()
    }
}

/// State for incremental EMA: each update returns what `kernels::ema` gives
/// at the same value. A TA-Lib EMA stream, seeded with the first value, from
/// bar `span - 1` on.
///
/// Unlike batch, a span outside 1 to 100,000 is not an error: every EMA after
/// the warm-up is NaN.
#[derive(Debug, Clone)]
pub struct EmaState {
    span: usize,
    /// Finite values seen so far
    seen: usize,
    prefix: kernels::PrefixEma,
    history: Vec<f64>,
    stream: Option<ta_lib::EmaStream>,
    ended: bool,
}

impl EmaState {
    pub fn new(span: usize) -> Self {
        EmaState {
            span,
            seen: 0,
            prefix: kernels::PrefixEma::new(span),
            history: Vec::new(),
            stream: None,
            ended: kernels::ta_lib_period("ema", span, 1).is_err(),
        }
    }

    pub fn span(&self) -> usize {
        self.span
    }

    pub fn update(&mut self, value: f64) -> f64 {
        if !value.is_finite() {
            return f64::NAN;
        }
        let index = self.seen;
        self.seen = self.seen.saturating_add(1);
        if index + 1 < self.span {
            if !self.ended {
                self.history.push(value);
            }
            return self.prefix.push(value);
        }
        if self.ended {
            return f64::NAN;
        }
        if let Some(stream) = &mut self.stream {
            return stream.update(value).unwrap_or_else(|_| {
                self.ended = true;
                f64::NAN
            });
        }
        self.history.push(value);
        let opened = kernels::first_bar_seed_core().and_then(|core| {
            core.ema_open(&self.history, self.span as i32)
                .map_err(|e| kernels::ta_lib_error("ema", e))
        });
        self.history = Vec::new();
        match opened {
            Ok((stream, ema)) => {
                self.stream = Some(stream);
                ema
            }
            Err(_) => {
                self.ended = true;
                f64::NAN
            }
        }
    }

    pub fn update_batch(&mut self, values: &[f64]) -> Vec<f64> {
        values.iter().map(|&v| self.update(v)).collect()
    }
}

/// State for incremental cumulative sum
#[derive(Debug, Clone)]
pub struct CumsumState {
    pub sum: f64,
}

impl CumsumState {
    pub fn new() -> Self {
        CumsumState { sum: 0.0 }
    }

    pub fn update(&mut self, value: f64) -> f64 {
        self.sum += value;
        self.sum
    }

    pub fn update_batch(&mut self, values: &[f64]) -> Vec<f64> {
        values.iter().map(|&v| self.update(v)).collect()
    }
}

impl Default for CumsumState {
    fn default() -> Self {
        Self::new()
    }
}

/// State for incremental RSI (Wilder): each update returns what `kernels::rsi`
/// gives at the same price. From window 2, a TA-Lib RSI stream once `window + 1`
/// finite prices have arrived.
///
/// Unlike batch, a window above 100,000 is not an error: every RSI after the
/// warm-up is NaN.
#[derive(Debug, Clone)]
pub struct RsiState {
    window: usize,
    /// Finite prices seen so far
    seen: usize,
    history: Vec<f64>,
    stream: Option<ta_lib::RsiStream>,
    prev_value: f64,
    ended: bool,
}

impl RsiState {
    pub fn new(window: usize) -> Self {
        RsiState {
            window,
            seen: 0,
            history: Vec::new(),
            stream: None,
            prev_value: 0.0,
            ended: kernels::rsi_period(window).is_err(),
        }
    }

    pub fn window(&self) -> usize {
        self.window
    }

    pub fn update(&mut self, value: f64) -> f64 {
        if self.window == 0 {
            return kernels::RSI_NEUTRAL;
        }
        if !value.is_finite() {
            return f64::NAN;
        }
        let index = self.seen;
        self.seen = self.seen.saturating_add(1);
        if self.window == 1 {
            let previous = std::mem::replace(&mut self.prev_value, value);
            return if index == 0 {
                kernels::RSI_NEUTRAL
            } else {
                kernels::rsi_of_one_change(value - previous)
            };
        }
        if index < self.window {
            if !self.ended {
                self.history.push(value);
            }
            return kernels::RSI_NEUTRAL;
        }
        if self.ended {
            return f64::NAN;
        }
        if let Some(stream) = &mut self.stream {
            return stream.update(value).unwrap_or_else(|_| {
                self.ended = true;
                f64::NAN
            });
        }
        self.history.push(value);
        let opened = kernels::rsi_period(self.window)
            .ok()
            .and_then(|period| ta_lib::Core::new().rsi_open(&self.history, period).ok());
        self.history = Vec::new();
        match opened {
            Some((stream, rsi)) => {
                self.stream = Some(stream);
                rsi
            }
            None => {
                self.ended = true;
                f64::NAN
            }
        }
    }
}

/// Incremental computation manager
pub struct IncrementalCompute {
    /// Named states for different computations
    rolling_means: HashMap<String, RollingMeanState>,
    rolling_stds: HashMap<String, RollingStdState>,
    emas: HashMap<String, EmaState>,
    cumsums: HashMap<String, CumsumState>,
    rsis: HashMap<String, RsiState>,
}

impl IncrementalCompute {
    pub fn new() -> Self {
        IncrementalCompute {
            rolling_means: HashMap::new(),
            rolling_stds: HashMap::new(),
            emas: HashMap::new(),
            cumsums: HashMap::new(),
            rsis: HashMap::new(),
        }
    }

    /// Register a rolling mean computation
    pub fn register_rolling_mean(&mut self, name: &str, window: usize) {
        self.rolling_means
            .insert(name.to_string(), RollingMeanState::new(window));
    }

    /// Register a rolling std computation
    pub fn register_rolling_std(&mut self, name: &str, window: usize) {
        self.rolling_stds
            .insert(name.to_string(), RollingStdState::new(window));
    }

    /// Register an EMA computation
    pub fn register_ema(&mut self, name: &str, span: usize) {
        self.emas.insert(name.to_string(), EmaState::new(span));
    }

    /// Register a cumsum computation
    pub fn register_cumsum(&mut self, name: &str) {
        self.cumsums.insert(name.to_string(), CumsumState::new());
    }

    /// Register an RSI computation
    pub fn register_rsi(&mut self, name: &str, window: usize) {
        self.rsis.insert(name.to_string(), RsiState::new(window));
    }

    /// Update rolling mean with new value
    pub fn update_rolling_mean(&mut self, name: &str, value: f64) -> Result<f64> {
        self.rolling_means
            .get_mut(name)
            .map(|state| state.update(value))
            .ok_or_else(|| SigcError::Runtime(format!("Rolling mean '{}' not found", name)))
    }

    /// Update rolling std with new value
    pub fn update_rolling_std(&mut self, name: &str, value: f64) -> Result<f64> {
        self.rolling_stds
            .get_mut(name)
            .map(|state| state.update(value))
            .ok_or_else(|| SigcError::Runtime(format!("Rolling std '{}' not found", name)))
    }

    /// Update EMA with new value
    pub fn update_ema(&mut self, name: &str, value: f64) -> Result<f64> {
        self.emas
            .get_mut(name)
            .map(|state| state.update(value))
            .ok_or_else(|| SigcError::Runtime(format!("EMA '{}' not found", name)))
    }

    /// Update cumsum with new value
    pub fn update_cumsum(&mut self, name: &str, value: f64) -> Result<f64> {
        self.cumsums
            .get_mut(name)
            .map(|state| state.update(value))
            .ok_or_else(|| SigcError::Runtime(format!("Cumsum '{}' not found", name)))
    }

    /// Update RSI with new value
    pub fn update_rsi(&mut self, name: &str, value: f64) -> Result<f64> {
        self.rsis
            .get_mut(name)
            .map(|state| state.update(value))
            .ok_or_else(|| SigcError::Runtime(format!("RSI '{}' not found", name)))
    }

    /// Batch update for multiple values
    pub fn update_batch(&mut self, name: &str, values: &[f64], op: &str) -> Result<Vec<f64>> {
        match op {
            "rolling_mean" => {
                let state = self.rolling_means.get_mut(name).ok_or_else(|| {
                    SigcError::Runtime(format!("Rolling mean '{}' not found", name))
                })?;
                Ok(state.update_batch(values))
            }
            "rolling_std" => {
                let state = self.rolling_stds.get_mut(name).ok_or_else(|| {
                    SigcError::Runtime(format!("Rolling std '{}' not found", name))
                })?;
                Ok(state.update_batch(values))
            }
            "ema" => {
                let state = self
                    .emas
                    .get_mut(name)
                    .ok_or_else(|| SigcError::Runtime(format!("EMA '{}' not found", name)))?;
                Ok(state.update_batch(values))
            }
            "cumsum" => {
                let state = self
                    .cumsums
                    .get_mut(name)
                    .ok_or_else(|| SigcError::Runtime(format!("Cumsum '{}' not found", name)))?;
                Ok(state.update_batch(values))
            }
            _ => Err(SigcError::Runtime(format!("Unknown operation: {}", op))),
        }
    }

    /// Reset a specific state
    pub fn reset(&mut self, name: &str, op: &str) {
        match op {
            "rolling_mean" => {
                if let Some(state) = self.rolling_means.get_mut(name) {
                    let window = state.window;
                    *state = RollingMeanState::new(window);
                }
            }
            "rolling_std" => {
                if let Some(state) = self.rolling_stds.get_mut(name) {
                    let window = state.window;
                    *state = RollingStdState::new(window);
                }
            }
            "ema" => {
                if let Some(state) = self.emas.get_mut(name) {
                    *state = EmaState::new(state.span);
                }
            }
            "cumsum" => {
                if let Some(state) = self.cumsums.get_mut(name) {
                    state.sum = 0.0;
                }
            }
            "rsi" => {
                if let Some(state) = self.rsis.get_mut(name) {
                    *state = RsiState::new(state.window);
                }
            }
            _ => {}
        }
    }

    /// Clear all states
    pub fn clear(&mut self) {
        self.rolling_means.clear();
        self.rolling_stds.clear();
        self.emas.clear();
        self.cumsums.clear();
        self.rsis.clear();
    }
}

impl Default for IncrementalCompute {
    fn default() -> Self {
        Self::new()
    }
}

/// Incremental DataFrame processor
pub struct IncrementalProcessor {
    /// Current state of the data
    current_data: Option<DataFrame>,
    /// Incremental compute states per column
    computes: HashMap<String, IncrementalCompute>,
}

impl IncrementalProcessor {
    pub fn new() -> Self {
        IncrementalProcessor {
            current_data: None,
            computes: HashMap::new(),
        }
    }

    /// Initialize with initial data
    pub fn initialize(&mut self, df: DataFrame) {
        self.current_data = Some(df);
    }

    /// Append new data and compute incremental updates
    pub fn append(&mut self, new_data: DataFrame) -> Result<()> {
        match &mut self.current_data {
            Some(current) => {
                *current = current
                    .vstack(&new_data)
                    .map_err(|e| SigcError::Runtime(format!("Failed to append: {}", e)))?;
            }
            None => {
                self.current_data = Some(new_data);
            }
        }
        Ok(())
    }

    /// Get current data
    pub fn data(&self) -> Option<&DataFrame> {
        self.current_data.as_ref()
    }

    /// Register a computation for a column
    pub fn register_computation(&mut self, column: &str, name: &str, op: &str, params: &[usize]) {
        let compute = self.computes.entry(column.to_string()).or_default();

        match op {
            "rolling_mean" => {
                compute.register_rolling_mean(name, params.first().copied().unwrap_or(20))
            }
            "rolling_std" => {
                compute.register_rolling_std(name, params.first().copied().unwrap_or(20))
            }
            "ema" => compute.register_ema(name, params.first().copied().unwrap_or(20)),
            "cumsum" => compute.register_cumsum(name),
            "rsi" => compute.register_rsi(name, params.first().copied().unwrap_or(14)),
            _ => {}
        }
    }

    /// Get number of rows
    pub fn len(&self) -> usize {
        self.current_data
            .as_ref()
            .map(|df| df.height())
            .unwrap_or(0)
    }

    /// Check if empty
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Default for IncrementalProcessor {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rolling_mean_state() {
        let mut state = RollingMeanState::new(3);

        assert_eq!(state.update(1.0), 1.0);
        assert_eq!(state.update(2.0), 1.5);
        assert_eq!(state.update(3.0), 2.0);
        assert_eq!(state.update(4.0), 3.0); // (2+3+4)/3
        assert_eq!(state.update(5.0), 4.0); // (3+4+5)/3
    }

    /// Feeds `prices` to a state and checks every value against batch, bit for bit.
    fn assert_stream_matches_batch(
        prices: &[f64],
        batch: impl Fn(&Series) -> Result<Series>,
        mut update: impl FnMut(f64) -> f64,
        label: &str,
    ) {
        let batch = batch(&Series::new("px".into(), prices.to_vec())).unwrap();
        let batch: Vec<f64> = batch.f64().unwrap().into_no_null_iter().collect();
        for (i, &p) in prices.iter().enumerate() {
            let v = update(p);
            assert_eq!(
                v.to_bits(),
                batch[i].to_bits(),
                "{label}, index {i}: {v} vs {}",
                batch[i]
            );
        }
    }

    #[test]
    fn test_rolling_mean_state_matches_batch() {
        // The 2,000-bar walk runs past TA-Lib's periodic recomputations.
        let series = [
            crate::kernels::tests::CHARTSCHOOL_CLOSES.to_vec(),
            crate::kernels::tests::random_walk(2_000),
        ];
        for (closes, bad) in series
            .iter()
            .flat_map(|c| [f64::NAN, f64::INFINITY, f64::NEG_INFINITY].map(|b| (c, b)))
        {
            // usize::MAX: no bad value
            for at in [usize::MAX, 0, 1, 4, 13, 14, 32] {
                let mut prices = closes.clone();
                if let Some(slot) = prices.get_mut(at) {
                    *slot = bad;
                }
                for window in [1usize, 2, 5, 14, 30, 40] {
                    let mut state = RollingMeanState::new(window);
                    assert_stream_matches_batch(
                        &prices,
                        |s| kernels::rolling_mean(s, window),
                        |p| state.update(p),
                        &format!("{bad} at {at}, window {window}"),
                    );
                }
            }
        }
    }

    #[test]
    fn test_rolling_mean_state_current_is_the_last_mean() {
        let mut state = RollingMeanState::new(3);
        assert_eq!(state.current(), 0.0);
        for p in [1.0, 2.0, 3.0, 4.0] {
            state.update(p);
        }
        assert_eq!(state.current(), 3.0);
        assert!(state.update(f64::NAN).is_nan());
        assert_eq!(state.current(), 3.0);
    }

    #[test]
    fn test_rolling_mean_state_above_the_window_limit_holds_no_history() {
        let mut state = RollingMeanState::new(100_001);
        for _ in 0..100_000 {
            assert_eq!(state.update(2.0), 2.0);
        }
        assert!(state.history.is_empty());
        assert!(state.update(2.0).is_nan());
        assert!(RollingMeanState::new(0).update(2.0).is_nan());
    }

    #[test]
    fn test_rolling_std_state() {
        let mut state = RollingStdState::new(3);

        state.update(1.0);
        state.update(2.0);
        let std = state.update(3.0);
        assert!((std - 0.816).abs() < 0.01); // std of [1,2,3]
    }

    #[test]
    fn test_rolling_std_state_matches_batch() {
        // The 2,000-bar walk runs past TA-Lib's periodic recomputations.
        let series = [
            crate::kernels::tests::CHARTSCHOOL_CLOSES.to_vec(),
            crate::kernels::tests::random_walk(2_000),
        ];
        for (closes, bad) in series
            .iter()
            .flat_map(|c| [f64::NAN, f64::INFINITY, f64::NEG_INFINITY].map(|b| (c, b)))
        {
            // usize::MAX: no bad value
            for at in [usize::MAX, 0, 1, 4, 13, 14, 32] {
                let mut prices = closes.clone();
                if let Some(slot) = prices.get_mut(at) {
                    *slot = bad;
                }
                for window in [1usize, 2, 5, 14, 30, 40] {
                    let mut state = RollingStdState::new(window);
                    assert_stream_matches_batch(
                        &prices,
                        |s| kernels::rolling_std(s, window),
                        |p| state.update(p),
                        &format!("{bad} at {at}, window {window}"),
                    );
                }
            }
        }
    }

    #[test]
    fn test_rolling_std_state_above_the_window_limit_holds_no_history() {
        let mut state = RollingStdState::new(100_001);
        for _ in 0..100_000 {
            assert_eq!(state.update(2.0), 0.0);
        }
        assert!(state.history.is_empty());
        assert!(state.update(2.0).is_nan());
        assert!(RollingStdState::new(0).update(2.0).is_nan());
    }

    #[test]
    fn test_ema_state() {
        let mut state = EmaState::new(3);

        let v1 = state.update(1.0);
        assert_eq!(v1, 1.0);

        let v2 = state.update(2.0);
        // EMA = 0.5 * 2 + 0.5 * 1 = 1.5
        assert!((v2 - 1.5).abs() < 0.01);
    }

    #[test]
    fn test_ema_state_matches_batch() {
        // The 2,000-bar walk runs past TA-Lib's periodic recomputations.
        let series = [
            crate::kernels::tests::CHARTSCHOOL_CLOSES.to_vec(),
            crate::kernels::tests::random_walk(2_000),
        ];
        for (closes, bad) in series
            .iter()
            .flat_map(|c| [f64::NAN, f64::INFINITY, f64::NEG_INFINITY].map(|b| (c, b)))
        {
            // usize::MAX: no bad value
            for at in [usize::MAX, 0, 1, 4, 13, 14, 32] {
                let mut prices = closes.clone();
                if let Some(slot) = prices.get_mut(at) {
                    *slot = bad;
                }
                for span in [1usize, 2, 5, 14, 30, 40] {
                    let mut state = EmaState::new(span);
                    assert_stream_matches_batch(
                        &prices,
                        |s| kernels::ema(s, span),
                        |p| state.update(p),
                        &format!("{bad} at {at}, span {span}"),
                    );
                }
            }
        }
    }

    #[test]
    fn test_ema_state_above_the_span_limit_holds_no_history() {
        let mut state = EmaState::new(100_001);
        for _ in 0..100_000 {
            assert_eq!(state.update(2.0), 2.0);
        }
        assert!(state.history.is_empty());
        assert!(state.update(2.0).is_nan());
        assert!(EmaState::new(0).update(2.0).is_nan());
    }

    #[test]
    fn test_ema_reset_keeps_span() {
        let mut compute = IncrementalCompute::new();
        compute.register_ema("ema", 3);
        for p in [1.0, 2.0, 3.0, 4.0, 5.0] {
            compute.update_ema("ema", p).unwrap();
        }
        compute.reset("ema", "ema");
        let after: Vec<f64> = [1.0, 2.0, 3.0, 2.0]
            .iter()
            .map(|&p| compute.update_ema("ema", p).unwrap())
            .collect();
        let mut fresh = EmaState::new(3);
        let want: Vec<f64> = [1.0, 2.0, 3.0, 2.0]
            .iter()
            .map(|&p| fresh.update(p))
            .collect();
        assert_eq!(after, want);
    }

    #[test]
    fn test_cumsum_state() {
        let mut state = CumsumState::new();

        assert_eq!(state.update(1.0), 1.0);
        assert_eq!(state.update(2.0), 3.0);
        assert_eq!(state.update(3.0), 6.0);
    }

    #[test]
    fn test_rsi_state() {
        let mut state = RsiState::new(14);

        // Wilder (1978): no RSI until 14 changes have been seen, i.e. the 15th price.
        for i in 0..14 {
            assert_eq!(state.update(100.0 + i as f64), 50.0);
        }
        let rsi = state.update(114.0);
        assert!(rsi > 50.0);
    }

    #[test]
    fn test_rsi_state_matches_batch() {
        // ChartSchool's 14-day RSI data set; batch values are checked against Wilder in kernels.rs.
        let closes = crate::kernels::tests::CHARTSCHOOL_CLOSES;
        for window in [1usize, 2, 14, 30] {
            let batch = kernels::rsi(&Series::new("px".into(), closes.to_vec()), window).unwrap();
            let batch: Vec<f64> = batch.f64().unwrap().into_no_null_iter().collect();
            let mut state = RsiState::new(window);
            for (i, &p) in closes.iter().enumerate() {
                let v = state.update(p);
                assert_eq!(
                    v.to_bits(),
                    batch[i].to_bits(),
                    "window {window}, index {i}"
                );
            }
        }
    }

    #[test]
    fn test_rsi_state_matches_batch_past_non_finite_prices() {
        let closes = crate::kernels::tests::CHARTSCHOOL_CLOSES;
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for at in [0usize, 1, 5, 14, 15, 32] {
                let mut prices = closes.to_vec();
                prices[at] = bad;
                for window in [0usize, 1, 2, 14, 30] {
                    let batch =
                        kernels::rsi(&Series::new("px".into(), prices.clone()), window).unwrap();
                    let batch: Vec<f64> = batch.f64().unwrap().into_no_null_iter().collect();
                    let mut state = RsiState::new(window);
                    for (i, &p) in prices.iter().enumerate() {
                        let v = state.update(p);
                        assert_eq!(
                            v.to_bits(),
                            batch[i].to_bits(),
                            "{bad} at {at}, window {window}, index {i}: {v} vs {}",
                            batch[i]
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn test_rsi_state_matches_batch_when_a_change_overflows() {
        let prices = [-1.7e308, 1.7e308, 1.0, 2.0];
        let batch = kernels::rsi(&Series::new("px".into(), prices.to_vec()), 1).unwrap();
        let batch: Vec<f64> = batch.f64().unwrap().into_no_null_iter().collect();
        let mut state = RsiState::new(1);
        let streamed: Vec<f64> = prices.iter().map(|&p| state.update(p)).collect();
        assert_eq!(streamed, batch);
        assert_eq!(batch, vec![50.0, 100.0, 0.0, 100.0]);
    }

    #[test]
    fn test_rsi_state_above_the_window_limit_holds_no_history() {
        let mut state = RsiState::new(200_000);
        for _ in 0..200_000 {
            assert_eq!(state.update(1.0), 50.0);
        }
        assert!(state.history.is_empty());
        assert!(state.update(1.0).is_nan());
    }

    #[test]
    fn test_rsi_reset_keeps_window() {
        let mut compute = IncrementalCompute::new();
        compute.register_rsi("rsi", 3);
        for p in [1.0, 2.0, 3.0, 4.0, 5.0] {
            compute.update_rsi("rsi", p).unwrap();
        }
        compute.reset("rsi", "rsi");
        let after: Vec<f64> = [1.0, 2.0, 3.0, 2.0]
            .iter()
            .map(|&p| compute.update_rsi("rsi", p).unwrap())
            .collect();
        assert_eq!(&after[..3], &[50.0, 50.0, 50.0]);
        assert!(after[3] < 100.0 && after[3] > 50.0);
    }

    #[test]
    fn test_incremental_compute() {
        let mut compute = IncrementalCompute::new();

        compute.register_rolling_mean("sma_20", 20);
        compute.register_ema("ema_10", 10);
        compute.register_cumsum("cumret");

        let result = compute.update_rolling_mean("sma_20", 100.0).unwrap();
        assert_eq!(result, 100.0);

        let result = compute.update_ema("ema_10", 100.0).unwrap();
        assert_eq!(result, 100.0);

        let result = compute.update_cumsum("cumret", 0.01).unwrap();
        assert_eq!(result, 0.01);
    }

    #[test]
    fn test_batch_update() {
        let mut compute = IncrementalCompute::new();
        compute.register_rolling_mean("test", 3);

        let values = vec![1.0, 2.0, 3.0, 4.0, 5.0];
        let results = compute
            .update_batch("test", &values, "rolling_mean")
            .unwrap();

        assert_eq!(results.len(), 5);
        assert_eq!(results[4], 4.0); // (3+4+5)/3
    }

    #[test]
    fn test_incremental_processor() {
        let mut processor = IncrementalProcessor::new();

        let df =
            DataFrame::new(vec![Column::new("close".into(), vec![100.0, 101.0, 102.0])]).unwrap();

        processor.initialize(df);
        assert_eq!(processor.len(), 3);

        let new_data =
            DataFrame::new(vec![Column::new("close".into(), vec![103.0, 104.0])]).unwrap();

        processor.append(new_data).unwrap();
        assert_eq!(processor.len(), 5);
    }
}
