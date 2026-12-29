//! SIMD-accelerated kernel implementations

use polars::prelude::*;
use sig_types::{Result, SigcError};

/// Compute lagged values
pub fn lag(series: &Series, periods: i32) -> Result<Series> {
    Ok(series.shift(periods as i64))
}

/// Compute returns over a period
pub fn ret(series: &Series, periods: i32) -> Result<Series> {
    let lagged = lag(series, periods)?;
    let current = series.clone();

    // (current / lagged) - 1
    let ratio =
        (&current / &lagged).map_err(|e| SigcError::Runtime(format!("Division failed: {}", e)))?;

    Ok(&ratio - 1.0)
}

/// Rolling mean: TA-Lib's SMA from the first full window on, and the mean of
/// the values so far before it.
///
/// A non-finite value is skipped: its mean is NaN and the windows after it
/// hold the last `window` finite values. `window` must be 1 to 100,000.
pub fn rolling_mean(series: &Series, window: usize) -> Result<Series> {
    let f64_series = series
        .cast(&DataType::Float64)
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;

    let ca = f64_series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;

    let values: Vec<f64> = ca.into_iter().map(|v| v.unwrap_or(0.0)).collect();
    let period = ta_lib_period("rolling_mean", window, 1)?;
    let result = skip_non_finite(&values, |finite| {
        let warm_up = finite.len().min(window - 1);
        let mut prefix = PrefixMean::default();
        let mut out: Vec<f64> = finite[..warm_up].iter().map(|&v| prefix.push(v)).collect();
        out.resize(finite.len(), 0.0);
        if finite.len() >= window {
            ta_lib::Core::new()
                .sma(0, finite.len() - 1, finite, period, &mut out[window - 1..])
                .map_err(|e| ta_lib_error("rolling_mean", e))?;
        }
        Ok(out)
    })?;
    Ok(Series::new(series.name().clone(), result))
}

/// Rolling population standard deviation (dividing by the number of values):
/// TA-Lib's STDDEV with one deviation from the first full window on, and the
/// standard deviation of the values so far before it. Window 1 is 0.0.
///
/// A non-finite value is skipped: its standard deviation is NaN and the
/// windows after it hold the last `window` finite values. `window` must be
/// 1 to 100,000.
pub fn rolling_std(series: &Series, window: usize) -> Result<Series> {
    let f64_series = series
        .cast(&DataType::Float64)
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;

    let ca = f64_series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;

    let values: Vec<f64> = ca.into_iter().map(|v| v.unwrap_or(0.0)).collect();
    let period = rolling_std_period(window)?;
    let result = skip_non_finite(&values, |finite| {
        if window == 1 {
            return Ok(vec![0.0; finite.len()]);
        }
        let warm_up = finite.len().min(window - 1);
        let mut prefix = PrefixStd::default();
        let mut out: Vec<f64> = finite[..warm_up].iter().map(|&v| prefix.push(v)).collect();
        out.resize(finite.len(), 0.0);
        if finite.len() >= window {
            ta_lib::Core::new()
                .stddev(
                    0,
                    finite.len() - 1,
                    finite,
                    period,
                    1.0,
                    &mut out[window - 1..],
                )
                .map_err(|e| ta_lib_error("rolling_std", e))?;
        }
        Ok(out)
    })?;
    Ok(Series::new(series.name().clone(), result))
}

/// TA-Lib's STDDEV starts at 2. Window 1 has its own path.
pub(crate) fn rolling_std_period(window: usize) -> Result<i32> {
    ta_lib_period("rolling_std", window, 1)?;
    ta_lib_period("rolling_std", window.max(2), 2)
}

/// Cross-sectional z-score (standardize across assets at each time)
pub fn zscore(series: &Series) -> Result<Series> {
    let mean = series.mean().unwrap_or(0.0);
    let std = series.std(1).unwrap_or(1.0);

    if std == 0.0 {
        return Ok(series.clone() * 0.0);
    }

    let centered = series - mean;
    Ok(&centered / std)
}

/// Cross-sectional rank (0 to 1)
pub fn rank(series: &Series) -> Result<Series> {
    let n = series.len() as f64;
    if n <= 1.0 {
        return Ok(series.clone());
    }

    // Simple rank implementation
    let f64_series = series
        .cast(&DataType::Float64)
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;

    let ca = f64_series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;

    // Get values with indices
    let mut indexed: Vec<(usize, f64)> = ca
        .into_iter()
        .enumerate()
        .map(|(i, v)| (i, v.unwrap_or(f64::NAN)))
        .collect();

    // Sort by value
    indexed.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));

    // Assign ranks
    let mut ranks = vec![0.0; indexed.len()];
    for (rank, (idx, _)) in indexed.iter().enumerate() {
        ranks[*idx] = (rank + 1) as f64 / n;
    }

    Ok(Series::new(series.name().clone(), ranks))
}

/// Winsorize values at percentiles
pub fn winsor(series: &Series, lower_pct: f64, upper_pct: f64) -> Result<Series> {
    let sorted = series
        .sort(SortOptions::default())
        .map_err(|e| SigcError::Runtime(format!("Sort failed: {}", e)))?;

    let n = series.len();
    let lower_idx = (n as f64 * lower_pct) as usize;
    let upper_idx = (n as f64 * upper_pct) as usize;

    let lower_val = sorted
        .get(lower_idx.min(n.saturating_sub(1)))
        .map_err(|e| SigcError::Runtime(format!("Get lower failed: {}", e)))?;
    let upper_val = sorted
        .get(upper_idx.min(n.saturating_sub(1)))
        .map_err(|e| SigcError::Runtime(format!("Get upper failed: {}", e)))?;

    // Extract f64 values
    let lower_f = match lower_val {
        AnyValue::Float64(v) => v,
        AnyValue::Float32(v) => v as f64,
        AnyValue::Int64(v) => v as f64,
        AnyValue::Int32(v) => v as f64,
        _ => 0.0,
    };
    let upper_f = match upper_val {
        AnyValue::Float64(v) => v,
        AnyValue::Float32(v) => v as f64,
        AnyValue::Int64(v) => v as f64,
        AnyValue::Int32(v) => v as f64,
        _ => 0.0,
    };

    // Clip values
    clip(series, lower_f, upper_f)
}

/// Clip values to range
pub fn clip(series: &Series, min: f64, max: f64) -> Result<Series> {
    let result = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?
        .apply(|v| v.map(|x| x.max(min).min(max)))
        .into_series();

    Ok(result)
}

/// Long-short portfolio weights
pub fn long_short(series: &Series, long_pct: f64, short_pct: f64, cap: f64) -> Result<Series> {
    let ranked = rank(series)?;
    let n = series.len();

    // Top long_pct get positive weights, bottom short_pct get negative
    let weights = ranked
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?
        .apply(|v| {
            v.map(|r| {
                if r >= 1.0 - long_pct {
                    // Long position
                    (cap).min(1.0 / (n as f64 * long_pct))
                } else if r <= short_pct {
                    // Short position
                    (-cap).max(-1.0 / (n as f64 * short_pct))
                } else {
                    0.0
                }
            })
        })
        .into_series();

    Ok(weights)
}

/// Absolute value
pub fn abs(series: &Series) -> Result<Series> {
    let result = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?
        .apply(|v| v.map(|x| x.abs()))
        .into_series();
    Ok(result)
}

/// Sign function (-1, 0, or 1)
pub fn sign(series: &Series) -> Result<Series> {
    let result = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?
        .apply(|v| {
            v.map(|x| {
                if x > 0.0 {
                    1.0
                } else if x < 0.0 {
                    -1.0
                } else {
                    0.0
                }
            })
        })
        .into_series();
    Ok(result)
}

/// Natural logarithm
pub fn log(series: &Series) -> Result<Series> {
    let result = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?
        .apply(|v| v.map(|x| x.ln()))
        .into_series();
    Ok(result)
}

/// Exponential
pub fn exp(series: &Series) -> Result<Series> {
    let result = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?
        .apply(|v| v.map(|x| x.exp()))
        .into_series();
    Ok(result)
}

/// Power
pub fn pow(series: &Series, exponent: f64) -> Result<Series> {
    let result = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?
        .apply(|v| v.map(|x| x.powf(exponent)))
        .into_series();
    Ok(result)
}

/// Square root
pub fn sqrt(series: &Series) -> Result<Series> {
    let result = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?
        .apply(|v| v.map(|x| x.sqrt()))
        .into_series();
    Ok(result)
}

/// Floor
pub fn floor(series: &Series) -> Result<Series> {
    let result = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?
        .apply(|v| v.map(|x| x.floor()))
        .into_series();
    Ok(result)
}

/// Ceiling
pub fn ceil(series: &Series) -> Result<Series> {
    let result = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?
        .apply(|v| v.map(|x| x.ceil()))
        .into_series();
    Ok(result)
}

/// Round to decimals
pub fn round(series: &Series, decimals: i32) -> Result<Series> {
    let factor = 10f64.powi(decimals);
    let result = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?
        .apply(|v| v.map(|x| (x * factor).round() / factor))
        .into_series();
    Ok(result)
}

/// Element-wise minimum of two series
pub fn min_series(a: &Series, b: &Series) -> Result<Series> {
    let a_f64 = a
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let b_f64 = b
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;

    let result: Vec<f64> = a_f64
        .into_iter()
        .zip(b_f64.into_iter())
        .map(|(x, y)| match (x, y) {
            (Some(a), Some(b)) => a.min(b),
            _ => f64::NAN,
        })
        .collect();

    Ok(Series::new(a.name().clone(), result))
}

/// Element-wise maximum of two series
pub fn max_series(a: &Series, b: &Series) -> Result<Series> {
    let a_f64 = a
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let b_f64 = b
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;

    let result: Vec<f64> = a_f64
        .into_iter()
        .zip(b_f64.into_iter())
        .map(|(x, y)| match (x, y) {
            (Some(a), Some(b)) => a.max(b),
            _ => f64::NAN,
        })
        .collect();

    Ok(Series::new(a.name().clone(), result))
}

/// Compute difference over a period
pub fn delta(series: &Series, periods: i32) -> Result<Series> {
    let lagged = lag(series, periods)?;
    (series - &lagged).map_err(|e| SigcError::Runtime(format!("Delta failed: {}", e)))
}

// Comparison operators (return 0.0 or 1.0)

/// Greater than
pub fn gt(a: &Series, b: &Series) -> Result<Series> {
    let a_f64 = a
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let b_f64 = b
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let result: Vec<f64> = a_f64
        .into_iter()
        .zip(b_f64.into_iter())
        .map(|(x, y)| match (x, y) {
            (Some(a), Some(b)) => {
                if a > b {
                    1.0
                } else {
                    0.0
                }
            }
            _ => f64::NAN,
        })
        .collect();
    Ok(Series::new(a.name().clone(), result))
}

/// Less than
pub fn lt(a: &Series, b: &Series) -> Result<Series> {
    let a_f64 = a
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let b_f64 = b
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let result: Vec<f64> = a_f64
        .into_iter()
        .zip(b_f64.into_iter())
        .map(|(x, y)| match (x, y) {
            (Some(a), Some(b)) => {
                if a < b {
                    1.0
                } else {
                    0.0
                }
            }
            _ => f64::NAN,
        })
        .collect();
    Ok(Series::new(a.name().clone(), result))
}

/// Greater or equal
pub fn ge(a: &Series, b: &Series) -> Result<Series> {
    let a_f64 = a
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let b_f64 = b
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let result: Vec<f64> = a_f64
        .into_iter()
        .zip(b_f64.into_iter())
        .map(|(x, y)| match (x, y) {
            (Some(a), Some(b)) => {
                if a >= b {
                    1.0
                } else {
                    0.0
                }
            }
            _ => f64::NAN,
        })
        .collect();
    Ok(Series::new(a.name().clone(), result))
}

/// Less or equal
pub fn le(a: &Series, b: &Series) -> Result<Series> {
    let a_f64 = a
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let b_f64 = b
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let result: Vec<f64> = a_f64
        .into_iter()
        .zip(b_f64.into_iter())
        .map(|(x, y)| match (x, y) {
            (Some(a), Some(b)) => {
                if a <= b {
                    1.0
                } else {
                    0.0
                }
            }
            _ => f64::NAN,
        })
        .collect();
    Ok(Series::new(a.name().clone(), result))
}

/// Equal
pub fn eq_series(a: &Series, b: &Series) -> Result<Series> {
    let a_f64 = a
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let b_f64 = b
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let result: Vec<f64> = a_f64
        .into_iter()
        .zip(b_f64.into_iter())
        .map(|(x, y)| match (x, y) {
            (Some(a), Some(b)) => {
                if (a - b).abs() < 1e-10 {
                    1.0
                } else {
                    0.0
                }
            }
            _ => f64::NAN,
        })
        .collect();
    Ok(Series::new(a.name().clone(), result))
}

/// Not equal
pub fn ne_series(a: &Series, b: &Series) -> Result<Series> {
    let a_f64 = a
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let b_f64 = b
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let result: Vec<f64> = a_f64
        .into_iter()
        .zip(b_f64.into_iter())
        .map(|(x, y)| match (x, y) {
            (Some(a), Some(b)) => {
                if (a - b).abs() >= 1e-10 {
                    1.0
                } else {
                    0.0
                }
            }
            _ => f64::NAN,
        })
        .collect();
    Ok(Series::new(a.name().clone(), result))
}

/// Logical and (treats non-zero as true)
pub fn and_series(a: &Series, b: &Series) -> Result<Series> {
    let a_f64 = a
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let b_f64 = b
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let result: Vec<f64> = a_f64
        .into_iter()
        .zip(b_f64.into_iter())
        .map(|(x, y)| match (x, y) {
            (Some(a), Some(b)) => {
                if a != 0.0 && b != 0.0 {
                    1.0
                } else {
                    0.0
                }
            }
            _ => f64::NAN,
        })
        .collect();
    Ok(Series::new(a.name().clone(), result))
}

/// Logical or
pub fn or_series(a: &Series, b: &Series) -> Result<Series> {
    let a_f64 = a
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let b_f64 = b
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let result: Vec<f64> = a_f64
        .into_iter()
        .zip(b_f64.into_iter())
        .map(|(x, y)| match (x, y) {
            (Some(a), Some(b)) => {
                if a != 0.0 || b != 0.0 {
                    1.0
                } else {
                    0.0
                }
            }
            _ => f64::NAN,
        })
        .collect();
    Ok(Series::new(a.name().clone(), result))
}

/// Logical not
pub fn not_series(series: &Series) -> Result<Series> {
    let result = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?
        .apply(|v| v.map(|x| if x == 0.0 { 1.0 } else { 0.0 }))
        .into_series();
    Ok(result)
}

/// Conditional select: where(cond, x, y) returns x where cond != 0, else y
pub fn where_series(cond: &Series, x: &Series, y: &Series) -> Result<Series> {
    let c = cond
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let x_f64 = x
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let y_f64 = y
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;

    let result: Vec<f64> = c
        .into_iter()
        .zip(x_f64.into_iter())
        .zip(y_f64.into_iter())
        .map(|((c, x), y)| match (c, x, y) {
            (Some(cond), Some(xv), Some(yv)) => {
                if cond != 0.0 {
                    xv
                } else {
                    yv
                }
            }
            _ => f64::NAN,
        })
        .collect();
    Ok(Series::new(cond.name().clone(), result))
}

// Data handling

/// Check for NaN (returns 1.0 if NaN, 0.0 otherwise)
pub fn is_nan(series: &Series) -> Result<Series> {
    let result = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?
        .apply(|v| v.map(|x| if x.is_nan() { 1.0 } else { 0.0 }))
        .into_series();
    Ok(result)
}

/// Fill NaN values with a constant
pub fn fill_nan(series: &Series, value: f64) -> Result<Series> {
    let result = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?
        .apply(|v| v.map(|x| if x.is_nan() { value } else { x }))
        .into_series();
    Ok(result)
}

/// Coalesce: return first non-NaN value from two series
pub fn coalesce(a: &Series, b: &Series) -> Result<Series> {
    let a_f64 = a
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let b_f64 = b
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let result: Vec<f64> = a_f64
        .into_iter()
        .zip(b_f64.into_iter())
        .map(|(x, y)| match (x, y) {
            (Some(av), _) if !av.is_nan() => av,
            (_, Some(bv)) => bv,
            _ => f64::NAN,
        })
        .collect();
    Ok(Series::new(a.name().clone(), result))
}

/// Cumulative sum
pub fn cumsum(series: &Series) -> Result<Series> {
    let ca = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let values: Vec<f64> = ca.into_iter().map(|v| v.unwrap_or(0.0)).collect();
    let mut result = vec![0.0; values.len()];
    let mut sum = 0.0;
    for (i, &v) in values.iter().enumerate() {
        sum += v;
        result[i] = sum;
    }
    Ok(Series::new(series.name().clone(), result))
}

/// Cumulative product
pub fn cumprod(series: &Series) -> Result<Series> {
    let ca = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let values: Vec<f64> = ca.into_iter().map(|v| v.unwrap_or(1.0)).collect();
    let mut result = vec![0.0; values.len()];
    let mut prod = 1.0;
    for (i, &v) in values.iter().enumerate() {
        prod *= v;
        result[i] = prod;
    }
    Ok(Series::new(series.name().clone(), result))
}

/// Cumulative maximum
pub fn cummax(series: &Series) -> Result<Series> {
    let ca = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let values: Vec<f64> = ca
        .into_iter()
        .map(|v| v.unwrap_or(f64::NEG_INFINITY))
        .collect();
    let mut result = vec![0.0; values.len()];
    let mut max_val = f64::NEG_INFINITY;
    for (i, &v) in values.iter().enumerate() {
        max_val = max_val.max(v);
        result[i] = max_val;
    }
    Ok(Series::new(series.name().clone(), result))
}

/// Cumulative minimum
pub fn cummin(series: &Series) -> Result<Series> {
    let ca = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let values: Vec<f64> = ca.into_iter().map(|v| v.unwrap_or(f64::INFINITY)).collect();
    let mut result = vec![0.0; values.len()];
    let mut min_val = f64::INFINITY;
    for (i, &v) in values.iter().enumerate() {
        min_val = min_val.min(v);
        result[i] = min_val;
    }
    Ok(Series::new(series.name().clone(), result))
}

/// Rolling sum: TA-Lib's SUM from the first full window on, and the sum of
/// the values so far before it.
///
/// A non-finite value is skipped: its sum is NaN and the windows after it
/// hold the last `window` finite values. `window` must be 1 to 100,000.
pub fn rolling_sum(series: &Series, window: usize) -> Result<Series> {
    let f64_series = series
        .cast(&DataType::Float64)
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let ca = f64_series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;

    let values: Vec<f64> = ca.into_iter().map(|v| v.unwrap_or(0.0)).collect();
    let period = ta_lib_period("rolling_sum", window, 1)?;
    let result = skip_non_finite(&values, |finite| {
        if window == 1 {
            return Ok(finite.to_vec());
        }
        let warm_up = finite.len().min(window - 1);
        let mut sum = 0.0;
        let mut out: Vec<f64> = finite[..warm_up]
            .iter()
            .map(|&v| {
                sum += v;
                sum
            })
            .collect();
        out.resize(finite.len(), 0.0);
        if finite.len() >= window {
            ta_lib::Core::new()
                .sum(0, finite.len() - 1, finite, period, &mut out[window - 1..])
                .map_err(|e| ta_lib_error("rolling_sum", e))?;
        }
        Ok(out)
    })?;

    Ok(Series::new(series.name().clone(), result))
}

fn rolling_extremum(
    func: &str,
    series: &Series,
    window: usize,
    identity: f64,
    fold_fn: fn(f64, f64) -> f64,
    ta_lib_fn: fn(
        &ta_lib::Core,
        usize,
        usize,
        &[f64],
        i32,
        &mut [f64],
    ) -> std::result::Result<ta_lib::OutRange, ta_lib::RetCode>,
) -> Result<Series> {
    let f64_series = series
        .cast(&DataType::Float64)
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let ca = f64_series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;

    let period = ta_lib_period(func, window, 1)?;
    let result = if ca.null_count() > 0 {
        // Preserve scripts/gen_kernel_golden.py's observed.min()/max() rule:
        // Polars nulls are ignored within the window instead of filled with 0.
        let values: Vec<f64> = ca.into_iter().map(|v| v.unwrap_or(f64::NAN)).collect();
        (0..values.len())
            .map(|i| {
                let start = i.saturating_sub(window - 1);
                values[start..=i].iter().copied().fold(identity, fold_fn)
            })
            .collect()
    } else {
        let values: Vec<f64> = ca.into_iter().map(|v| v.unwrap_or(f64::NAN)).collect();
        skip_non_finite(&values, |finite| {
            if window == 1 {
                return Ok(finite.to_vec());
            }
            let warm_up = finite.len().min(window - 1);
            let mut acc = identity;
            let mut out: Vec<f64> = finite[..warm_up]
                .iter()
                .map(|&v| {
                    acc = fold_fn(acc, v);
                    acc
                })
                .collect();
            out.resize(finite.len(), 0.0);
            if finite.len() >= window {
                ta_lib_fn(
                    &ta_lib::Core::new(),
                    0,
                    finite.len() - 1,
                    finite,
                    period,
                    &mut out[window - 1..],
                )
                .map_err(|e| ta_lib_error(func, e))?;
            }
            Ok(out)
        })?
    };

    Ok(Series::new(series.name().clone(), result))
}

/// Rolling minimum: TA-Lib's MIN from the first full window on, and the
/// minimum of the values so far before it.
///
/// On null-free series, non-finite values are skipped (NaN at that bar, later
/// windows hold the last `window` finite values). Polars nulls follow the
/// `observed.min()` convention and are ignored inside the rolling window.
/// `window` must be 1 to 100,000.
pub fn rolling_min(series: &Series, window: usize) -> Result<Series> {
    rolling_extremum(
        "rolling_min",
        series,
        window,
        f64::INFINITY,
        f64::min,
        ta_lib::Core::min,
    )
}

/// Rolling maximum: TA-Lib's MAX from the first full window on, and the
/// maximum of the values so far before it.
///
/// On null-free series, non-finite values are skipped (NaN at that bar, later
/// windows hold the last `window` finite values). Polars nulls follow the
/// `observed.max()` convention and are ignored inside the rolling window.
/// `window` must be 1 to 100,000.
pub fn rolling_max(series: &Series, window: usize) -> Result<Series> {
    rolling_extremum(
        "rolling_max",
        series,
        window,
        f64::NEG_INFINITY,
        f64::max,
        ta_lib::Core::max,
    )
}

/// Linearly weighted moving average: TA-Lib's WMA from the first full window
/// on (oldest weight 1, newest weight `window`), and the same linear weights
/// `1..=k` divided by `k (k + 1) / 2` before it so a constant series stays
/// constant during the warm-up.
///
/// A non-finite value is skipped: its output is NaN and the windows after it
/// hold the last `window` finite values. `window` must be 1 to 100,000.
pub fn decay_linear(series: &Series, window: usize) -> Result<Series> {
    let f64_series = series
        .cast(&DataType::Float64)
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let ca = f64_series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;

    let values: Vec<f64> = ca.into_iter().map(|v| v.unwrap_or(0.0)).collect();
    let period = ta_lib_period("decay_linear", window, 1)?;
    let result = skip_non_finite(&values, |finite| {
        if window == 1 {
            return Ok(finite.to_vec());
        }
        let warm_up = finite.len().min(window - 1);
        let mut out = Vec::with_capacity(finite.len());
        let mut weighted_sum = 0.0;
        for (i, &val) in finite[..warm_up].iter().enumerate() {
            let k = (i + 1) as f64;
            weighted_sum += val * k;
            let weight_sum = k * (k + 1.0) / 2.0;
            out.push(weighted_sum / weight_sum);
        }
        out.resize(finite.len(), 0.0);
        if finite.len() >= window {
            ta_lib::Core::new()
                .wma(0, finite.len() - 1, finite, period, &mut out[window - 1..])
                .map_err(|e| ta_lib_error("decay_linear", e))?;
        }
        Ok(out)
    })?;

    Ok(Series::new(series.name().clone(), result))
}

/// Exponential moving average with smoothing `2 / (span + 1)`, seeded with
/// the first value: TA-Lib's EMA with its first-bar seed from bar `span - 1`
/// on, and the same recursion written out before it.
///
/// A non-finite value is skipped: its EMA is NaN and the next value continues
/// from the last finite one. `span` must be 1 to 100,000.
pub fn ema(series: &Series, span: usize) -> Result<Series> {
    let f64_series = series
        .cast(&DataType::Float64)
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let ca = f64_series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;

    let values: Vec<f64> = ca.into_iter().map(|v| v.unwrap_or(0.0)).collect();
    let period = ta_lib_period("ema", span, 1)?;
    let core = first_bar_seed_core()?;
    let result = skip_non_finite(&values, |finite| {
        let warm_up = finite.len().min(span - 1);
        let mut prefix = PrefixEma::new(span);
        let mut out: Vec<f64> = finite[..warm_up].iter().map(|&v| prefix.push(v)).collect();
        out.resize(finite.len(), 0.0);
        if finite.len() >= span {
            core.ema(0, finite.len() - 1, finite, period, &mut out[span - 1..])
                .map_err(|e| ta_lib_error("ema", e))?;
        }
        Ok(out)
    })?;
    Ok(Series::new(series.name().clone(), result))
}

/// TA-Lib seeds its EMA with the mean of the first `span` values by default;
/// sigc's `ema` starts from the first value.
pub(crate) fn first_bar_seed_core() -> Result<ta_lib::Core> {
    ta_lib::Core::builder()
        .ema_variation(ta_lib::EMAVariation::FirstBarSeed)
        .build()
        .map_err(|e| ta_lib_error("ema", e))
}

fn rolling_extrema_index(
    func: &str,
    series: &Series,
    window: usize,
    is_better_or_tie: fn(f64, f64) -> bool,
    ta_lib_fn: fn(
        &ta_lib::Core,
        usize,
        usize,
        &[f64],
        i32,
        &mut [i32],
    ) -> std::result::Result<ta_lib::OutRange, ta_lib::RetCode>,
) -> Result<Series> {
    let f64_series = series
        .cast(&DataType::Float64)
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let ca = f64_series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;

    let values: Vec<f64> = ca.into_iter().map(|v| v.unwrap_or(f64::NAN)).collect();
    let period = ta_lib_period(func, window, 1)?;
    let result = skip_non_finite(&values, |finite| {
        if window == 1 {
            return Ok(vec![0.0; finite.len()]);
        }
        let warm_up = finite.len().min(window - 1);
        let mut out = Vec::with_capacity(finite.len());
        let mut best_idx = 0usize;
        let mut best_val = finite.first().copied().unwrap_or(0.0);
        for (i, &v) in finite[..warm_up].iter().enumerate() {
            if i == 0 || is_better_or_tie(v, best_val) {
                best_idx = i;
                best_val = v;
            }
            out.push(best_idx as f64);
        }
        if finite.len() >= window {
            let mut abs_indices = vec![0_i32; finite.len() - window + 1];
            ta_lib_fn(
                &ta_lib::Core::new(),
                0,
                finite.len() - 1,
                finite,
                period,
                &mut abs_indices,
            )
            .map_err(|e| ta_lib_error(func, e))?;
            for (k, abs_idx) in abs_indices.into_iter().enumerate() {
                out.push((abs_idx as usize - k) as f64);
            }
        }
        Ok(out)
    })?;
    Ok(Series::new(series.name().clone(), result))
}

/// Index of max value in rolling window (0-indexed from window start), using
/// TA-Lib's MAXINDEX from the first full window on. Ties return the newest
/// bar (unlike pandas `idxmax`, which returns the first).
///
/// A non-finite value is skipped: its output is NaN and later windows hold
/// the last `window` finite values. `window` must be 1 to 100,000.
pub fn ts_argmax(series: &Series, window: usize) -> Result<Series> {
    rolling_extrema_index(
        "ts_argmax",
        series,
        window,
        |a, b| a >= b,
        ta_lib::Core::maxindex,
    )
}

/// Index of min value in rolling window (0-indexed from window start), using
/// TA-Lib's MININDEX from the first full window on. Ties return the newest
/// bar (unlike pandas `idxmin`, which returns the first).
///
/// A non-finite value is skipped: its output is NaN and later windows hold
/// the last `window` finite values. `window` must be 1 to 100,000.
pub fn ts_argmin(series: &Series, window: usize) -> Result<Series> {
    rolling_extrema_index(
        "ts_argmin",
        series,
        window,
        |a, b| a <= b,
        ta_lib::Core::minindex,
    )
}

/// Rank within rolling window (0 to 1)
pub fn ts_rank(series: &Series, window: usize) -> Result<Series> {
    let ca = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let values: Vec<f64> = ca.into_iter().map(|v| v.unwrap_or(f64::NAN)).collect();
    let mut result = vec![0.0; values.len()];
    for i in 0..values.len() {
        let start = i.saturating_sub(window - 1);
        let slice = &values[start..=i];
        let current = values[i];
        let rank = slice.iter().filter(|&&x| x < current).count() as f64;
        result[i] = rank / (slice.len() as f64 - 1.0).max(1.0);
    }
    Ok(Series::new(series.name().clone(), result))
}

/// Rolling skewness
pub fn ts_skew(series: &Series, window: usize) -> Result<Series> {
    let ca = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let values: Vec<f64> = ca.into_iter().map(|v| v.unwrap_or(0.0)).collect();
    let mut result = vec![0.0; values.len()];
    for i in 0..values.len() {
        let start = i.saturating_sub(window - 1);
        let slice = &values[start..=i];
        let n = slice.len() as f64;
        let mean = slice.iter().sum::<f64>() / n;
        let variance = slice.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n;
        let std = variance.sqrt();
        if std > 1e-10 {
            let m3 = slice
                .iter()
                .map(|x| ((x - mean) / std).powi(3))
                .sum::<f64>()
                / n;
            result[i] = m3;
        }
    }
    Ok(Series::new(series.name().clone(), result))
}

/// Rolling kurtosis
pub fn ts_kurt(series: &Series, window: usize) -> Result<Series> {
    let ca = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let values: Vec<f64> = ca.into_iter().map(|v| v.unwrap_or(0.0)).collect();
    let mut result = vec![0.0; values.len()];
    for i in 0..values.len() {
        let start = i.saturating_sub(window - 1);
        let slice = &values[start..=i];
        let n = slice.len() as f64;
        let mean = slice.iter().sum::<f64>() / n;
        let variance = slice.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n;
        let std = variance.sqrt();
        if std > 1e-10 {
            let m4 = slice
                .iter()
                .map(|x| ((x - mean) / std).powi(4))
                .sum::<f64>()
                / n;
            result[i] = m4 - 3.0; // excess kurtosis
        }
    }
    Ok(Series::new(series.name().clone(), result))
}

/// Rolling product
pub fn ts_product(series: &Series, window: usize) -> Result<Series> {
    let ca = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let values: Vec<f64> = ca.into_iter().map(|v| v.unwrap_or(1.0)).collect();
    let mut result = vec![0.0; values.len()];
    for i in 0..values.len() {
        let start = i.saturating_sub(window - 1);
        result[i] = values[start..=i].iter().product();
    }
    Ok(Series::new(series.name().clone(), result))
}

/// Rolling z-score (time series, not cross-sectional)
pub fn ts_zscore(series: &Series, window: usize) -> Result<Series> {
    let ca = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let values: Vec<f64> = ca.into_iter().map(|v| v.unwrap_or(0.0)).collect();
    let mut result = vec![0.0; values.len()];
    for i in 0..values.len() {
        let start = i.saturating_sub(window - 1);
        let slice = &values[start..=i];
        let mean = slice.iter().sum::<f64>() / slice.len() as f64;
        let variance = slice.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / slice.len() as f64;
        let std = variance.sqrt();
        if std > 1e-10 {
            result[i] = (values[i] - mean) / std;
        }
    }
    Ok(Series::new(series.name().clone(), result))
}

/// Percentile rank (0 to 100)
pub fn rank_pct(series: &Series) -> Result<Series> {
    let ranked = rank(series)?;
    Ok(&ranked * 100.0)
}

/// Scale to sum to 1
pub fn scale(series: &Series) -> Result<Series> {
    let sum = series.sum::<f64>().unwrap_or(1.0);
    if sum.abs() < 1e-10 {
        return Ok(series.clone());
    }
    Ok(series / sum)
}

/// Demean (subtract mean)
pub fn demean(series: &Series) -> Result<Series> {
    let mean = series.mean().unwrap_or(0.0);
    Ok(series - mean)
}

/// Cross-sectional quantile value
pub fn quantile(series: &Series, q: f64) -> Result<Series> {
    let sorted = series
        .sort(SortOptions::default())
        .map_err(|e| SigcError::Runtime(format!("Sort failed: {}", e)))?;
    let n = series.len();
    let idx = ((n as f64 - 1.0) * q) as usize;
    let val = sorted
        .get(idx.min(n.saturating_sub(1)))
        .map_err(|e| SigcError::Runtime(format!("Get failed: {}", e)))?;
    let q_val = match val {
        AnyValue::Float64(v) => v,
        AnyValue::Float32(v) => v as f64,
        AnyValue::Int64(v) => v as f64,
        AnyValue::Int32(v) => v as f64,
        _ => 0.0,
    };
    // Return series of same length with the quantile value
    Ok(Series::new(series.name().clone(), vec![q_val; n]))
}

/// Assign to N equal-sized buckets (1 to N)
pub fn bucket(series: &Series, n: usize) -> Result<Series> {
    let ranked = rank(series)?;
    let result = ranked
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?
        .apply(|v| v.map(|r| ((r * n as f64).ceil()).max(1.0).min(n as f64)))
        .into_series();
    Ok(result)
}

/// Cross-sectional median
pub fn median(series: &Series) -> Result<Series> {
    let med = series.median().unwrap_or(0.0);
    let n = series.len();
    Ok(Series::new(series.name().clone(), vec![med; n]))
}

/// Median absolute deviation
pub fn mad(series: &Series) -> Result<Series> {
    let med = series.median().unwrap_or(0.0);
    let ca = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let deviations: Vec<f64> = ca
        .into_iter()
        .map(|v| (v.unwrap_or(0.0) - med).abs())
        .collect();
    let dev_series = Series::new("dev".into(), deviations);
    let mad_val = dev_series.median().unwrap_or(0.0);
    let n = series.len();
    Ok(Series::new(series.name().clone(), vec![mad_val; n]))
}

// Kernels computed by TA-Lib

/// The largest period TA-Lib accepts.
pub(crate) const TA_LIB_MAX_WINDOW: usize = 100_000;

/// `window` as TA-Lib's period, or an error outside `min..=TA_LIB_MAX_WINDOW`.
pub(crate) fn ta_lib_period(func: &str, window: usize, min: usize) -> Result<i32> {
    if (min..=TA_LIB_MAX_WINDOW).contains(&window) {
        Ok(window as i32)
    } else {
        Err(SigcError::Runtime(format!(
            "{}: window {} is outside {}..={}",
            func, window, min, TA_LIB_MAX_WINDOW
        )))
    }
}

pub(crate) fn ta_lib_error(func: &str, e: ta_lib::RetCode) -> SigcError {
    SigcError::Runtime(format!("{}: TA-Lib returned {:?}", func, e))
}

/// TA-Lib's output is undefined on non-finite input. Runs `compute` on the
/// finite values only and returns NaN at each non-finite one, so every later
/// value is computed as if the non-finite ones were absent.
pub(crate) fn skip_non_finite(
    values: &[f64],
    compute: impl FnOnce(&[f64]) -> Result<Vec<f64>>,
) -> Result<Vec<f64>> {
    // `fold`, not `all`: an early exit keeps the scan from vectorizing.
    if values.iter().fold(true, |all, v| all & v.is_finite()) {
        return compute(values);
    }
    let finite: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    let mut computed = compute(&finite)?.into_iter();
    Ok(values
        .iter()
        .map(|v| {
            if v.is_finite() {
                computed.next().unwrap_or(f64::NAN)
            } else {
                f64::NAN
            }
        })
        .collect())
}

/// Mean of the values pushed so far: `rolling_mean` before its first full
/// window. Shared with `RollingMeanState` so both give the same bits.
#[derive(Debug, Clone, Default)]
pub(crate) struct PrefixMean {
    sum: f64,
    count: usize,
}

impl PrefixMean {
    pub(crate) fn push(&mut self, value: f64) -> f64 {
        self.sum += value;
        self.count += 1;
        self.sum / self.count as f64
    }
}

/// Population standard deviation of the values pushed so far (Welford):
/// `rolling_std` before its first full window. Shared with `RollingStdState`
/// so both give the same bits.
#[derive(Debug, Clone, Default)]
pub(crate) struct PrefixStd {
    count: usize,
    mean: f64,
    m2: f64,
}

impl PrefixStd {
    pub(crate) fn push(&mut self, value: f64) -> f64 {
        self.count += 1;
        let delta = value - self.mean;
        self.mean += delta / self.count as f64;
        self.m2 += delta * (value - self.mean);
        (self.m2 / self.count as f64).sqrt()
    }
}

/// The EMA recursion from the first value pushed: `ema` before bar
/// `span - 1`. Shared with `EmaState` so both give the same bits.
#[derive(Debug, Clone)]
pub(crate) struct PrefixEma {
    alpha: f64,
    value: Option<f64>,
}

impl PrefixEma {
    pub(crate) fn new(span: usize) -> Self {
        PrefixEma {
            alpha: 2.0 / (span as f64 + 1.0),
            value: None,
        }
    }

    pub(crate) fn push(&mut self, value: f64) -> f64 {
        let next = match self.value {
            None => value,
            Some(prev) => self.alpha * value + (1.0 - self.alpha) * prev,
        };
        self.value = Some(next);
        next
    }
}

/// Relative Strength Index, as defined by Wilder (1978), computed by TA-Lib.
///
/// The average gain and loss start as the simple mean of the first `window`
/// price changes, so the first RSI is at the price after `window` changes;
/// after that each average is smoothed with weight `1 / window`. Prices before
/// it are 50.0 (neutral), and every price is 50.0 when `window` is 0.
/// A non-finite price is skipped: its RSI is NaN and the next price is
/// compared with the last finite one. `window` above 100,000 is an error.
pub fn rsi(series: &Series, window: usize) -> Result<Series> {
    let ca = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let values: Vec<f64> = ca.into_iter().map(|v| v.unwrap_or(0.0)).collect();
    if window == 0 {
        return Ok(Series::new(
            series.name().clone(),
            vec![RSI_NEUTRAL; values.len()],
        ));
    }
    let period = rsi_period(window)?;
    let result = skip_non_finite(&values, |finite| {
        let mut out = vec![RSI_NEUTRAL; finite.len()];
        rsi_of_finite(finite, window, period, &mut out)?;
        Ok(out)
    })?;
    Ok(Series::new(series.name().clone(), result))
}

/// `out` starts neutral; fills it from index `window` on.
fn rsi_of_finite(values: &[f64], window: usize, period: i32, out: &mut [f64]) -> Result<()> {
    if window == 1 {
        for i in 1..values.len() {
            out[i] = rsi_of_one_change(values[i] - values[i - 1]);
        }
    } else if values.len() > window {
        ta_lib::Core::new()
            .rsi(0, values.len() - 1, values, period, &mut out[window..])
            .map_err(|e| ta_lib_error("rsi", e))?;
    }
    Ok(())
}

pub(crate) const RSI_NEUTRAL: f64 = 50.0;

/// TA-Lib's RSI starts at period 2. With one change per average, Wilder's
/// RSI is 100 on a rise, 0 on a fall and neutral when flat.
pub(crate) fn rsi_of_one_change(change: f64) -> f64 {
    if change > 0.0 {
        100.0
    } else if change < 0.0 {
        0.0
    } else {
        RSI_NEUTRAL
    }
}

/// TA-Lib's RSI starts at 2. Window 1 has its own path.
pub(crate) fn rsi_period(window: usize) -> Result<i32> {
    ta_lib_period("rsi", window.max(2), 2)
}

/// MACD line (fast EMA minus slow EMA), aligned with the signal line.
/// All three outputs start at finite index `max(fast, slow) + signal - 2`.
pub fn macd(series: &Series, fast: usize, slow: usize, signal: usize) -> Result<Series> {
    macd_output(series, fast, slow, signal, MacdOutput::Line)
}

/// SMA-seeded EMA of the MACD line.
pub fn macd_signal(series: &Series, fast: usize, slow: usize, signal: usize) -> Result<Series> {
    macd_output(series, fast, slow, signal, MacdOutput::Signal)
}

/// MACD line minus its signal line.
pub fn macd_hist(series: &Series, fast: usize, slow: usize, signal: usize) -> Result<Series> {
    macd_output(series, fast, slow, signal, MacdOutput::Histogram)
}

enum MacdOutput {
    Line,
    Signal,
    Histogram,
}

fn macd_output(
    series: &Series,
    fast: usize,
    slow: usize,
    signal: usize,
    output: MacdOutput,
) -> Result<Series> {
    let ca = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let values: Vec<f64> = ca.into_iter().map(|v| v.unwrap_or(0.0)).collect();
    let fast_period = ta_lib_period("macd", fast.min(slow), 1)?;
    let slow_period = ta_lib_period("macd", fast.max(slow), 1)?;
    let signal_period = ta_lib_period("macd", signal, 1)?;
    let start = fast.max(slow) - 1;
    let first = start + signal - 1;
    let result = skip_non_finite(&values, |finite| {
        let mut line = vec![f64::NAN; finite.len()];
        if finite.len() <= first {
            return Ok(line);
        }
        // Use TA-Lib's default SMA seed for both price EMAs and the signal.
        let core = ta_lib::Core::new();
        let mut sig = line.clone();
        let mut hist = line.clone();
        if fast_period == 1 {
            // sigc accepts a one-bar price EMA (the price itself), even
            // though TA-Lib's MACD price periods start at two.
            core.ema(0, finite.len() - 1, finite, slow_period, &mut line[start..])
                .map_err(|e| ta_lib_error("macd", e))?;
            for i in start..finite.len() {
                line[i] = finite[i] - line[i];
            }
            let diffs = &line[start..];
            core.ema(0, diffs.len() - 1, diffs, signal_period, &mut sig[first..])
                .map_err(|e| ta_lib_error("macd", e))?;
            line[start..first].fill(f64::NAN);
            for i in first..finite.len() {
                hist[i] = line[i] - sig[i];
            }
        } else {
            core.macd(
                0,
                finite.len() - 1,
                finite,
                fast_period,
                slow_period,
                signal_period,
                &mut line[first..],
                &mut sig[first..],
                &mut hist[first..],
            )
            .map_err(|e| ta_lib_error("macd", e))?;
        }
        Ok(match output {
            MacdOutput::Line => line,
            MacdOutput::Signal => sig,
            MacdOutput::Histogram => hist,
        })
    })?;
    Ok(Series::new(series.name().clone(), result))
}

/// TA-Lib ATR needs a previous close and then `window` valid ranges.
/// Skip whole bars so high, low and close stay aligned across gaps.
pub fn atr_hlc(high: &Series, low: &Series, close: &Series, window: usize) -> Result<Series> {
    let period = ta_lib_period("atr", window, 1)?;
    let len = close.len();
    if high.len() != len || low.len() != len {
        return Err(SigcError::Runtime(
            "atr: high, low and close must have equal lengths".into(),
        ));
    }
    let cast_error = |e| SigcError::Runtime(format!("Cast failed: {}", e));
    let high = high.f64().map_err(cast_error)?;
    let low = low.f64().map_err(cast_error)?;
    let close = close.f64().map_err(cast_error)?;
    let mut highs = Vec::with_capacity(len);
    let mut lows = Vec::with_capacity(len);
    let mut closes = Vec::with_capacity(len);
    let mut indices = Vec::with_capacity(len);
    for (i, ((h, l), c)) in high.into_iter().zip(low).zip(close).enumerate() {
        if let (Some(h), Some(l), Some(c)) = (h, l, c) {
            if h.is_finite() && l.is_finite() && c.is_finite() {
                highs.push(h);
                lows.push(l);
                closes.push(c);
                indices.push(i);
            }
        }
    }

    let mut result = vec![f64::NAN; len];
    if closes.len() > window {
        let mut values = vec![0.0; closes.len() - window];
        let out = ta_lib::Core::new()
            .atr(
                0,
                closes.len() - 1,
                &highs,
                &lows,
                &closes,
                period,
                &mut values,
            )
            .map_err(|e| ta_lib_error("atr", e))?;
        if out.beg_idx > indices.len()
            || out.count > values.len()
            || out.count > indices.len() - out.beg_idx
        {
            return Err(SigcError::Runtime(
                "atr: TA-Lib returned invalid output bounds".into(),
            ));
        }
        for (&i, &value) in indices[out.beg_idx..].iter().zip(&values[..out.count]) {
            result[i] = value;
        }
    }
    Ok(Series::new(close.name().clone(), result))
}

/// Close-only ATR approximation: rolling mean of absolute close changes.
pub fn atr(series: &Series, window: usize) -> Result<Series> {
    let ca = series
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let values: Vec<f64> = ca.into_iter().map(|v| v.unwrap_or(0.0)).collect();
    let mut result = vec![0.0; values.len()];

    // True range proxy: |close - prev_close|
    let mut tr = vec![0.0; values.len()];
    for i in 1..values.len() {
        tr[i] = (values[i] - values[i - 1]).abs();
    }

    // Rolling mean of true range
    for i in 0..values.len() {
        let start = i.saturating_sub(window - 1);
        let slice = &tr[start..=i];
        result[i] = slice.iter().sum::<f64>() / slice.len() as f64;
    }
    Ok(Series::new(series.name().clone(), result))
}

/// Volume-weighted average price (requires price and volume as two inputs)
pub fn vwap(price: &Series, volume: &Series) -> Result<Series> {
    let p = price
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;
    let v = volume
        .f64()
        .map_err(|e| SigcError::Runtime(format!("Cast failed: {}", e)))?;

    let mut cum_pv = 0.0;
    let mut cum_v = 0.0;
    let mut result = vec![0.0; price.len()];

    for (i, (pv, vv)) in p.into_iter().zip(v.into_iter()).enumerate() {
        let price_val = pv.unwrap_or(0.0);
        let vol_val = vv.unwrap_or(0.0);
        cum_pv += price_val * vol_val;
        cum_v += vol_val;
        if cum_v > 1e-10 {
            result[i] = cum_pv / cum_v;
        }
    }
    Ok(Series::new(price.name().clone(), result))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn test_lag() {
        let s = Series::new("test".into(), vec![1.0, 2.0, 3.0, 4.0, 5.0]);
        let lagged = lag(&s, 1).unwrap();
        assert_eq!(lagged.len(), 5);
    }

    #[test]
    fn test_zscore() {
        let s = Series::new("test".into(), vec![1.0, 2.0, 3.0, 4.0, 5.0]);
        let z = zscore(&s).unwrap();
        assert_eq!(z.len(), 5);
        // Mean should be ~0
        assert!(z.mean().unwrap().abs() < 1e-10);
    }

    #[test]
    fn test_rank() {
        let s = Series::new("test".into(), vec![3.0, 1.0, 4.0, 1.0, 5.0]);
        let r = rank(&s).unwrap();
        assert_eq!(r.len(), 5);
    }

    /// Closes of the 14-day RSI worked example in StockCharts ChartSchool,
    /// "Relative Strength Index (RSI)".
    pub(crate) const CHARTSCHOOL_CLOSES: [f64; 33] = [
        44.34, 44.09, 44.15, 43.61, 44.33, 44.83, 45.10, 45.42, 45.84, 46.08, 45.89, 46.03, 45.61,
        46.28, 46.28, 46.00, 46.03, 46.41, 46.22, 45.64, 46.21, 46.25, 45.71, 46.45, 45.78, 45.35,
        44.03, 44.18, 44.22, 44.57, 43.42, 42.66, 43.13,
    ];

    fn rsi_values(closes: &[f64], window: usize) -> Vec<f64> {
        let s = Series::new("px".into(), closes.to_vec());
        let r = rsi(&s, window).unwrap();
        r.f64().unwrap().into_no_null_iter().collect()
    }

    /// 2-decimal random-walk closes, so the test does not depend on a random seed crate.
    pub(crate) fn random_walk(n: usize) -> Vec<f64> {
        let mut state: u64 = 0x2545_F491_4F6C_DD1D;
        let mut cents: i64 = 10_000;
        (0..n)
            .map(|_| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                cents = (cents + ((state >> 33) % 201) as i64 - 100).max(100);
                cents as f64 / 100.0
            })
            .collect()
    }

    #[test]
    fn test_atr_hlc_matches_ta_lib() {
        let closes = random_walk(2_000);
        let highs: Vec<_> = closes.iter().map(|c| c + 0.25).collect();
        let lows: Vec<_> = closes.iter().map(|c| c - 0.4).collect();
        let high = Series::new("high".into(), &highs);
        let low = Series::new("low".into(), &lows);
        let close = Series::new("close".into(), &closes);
        for window in [1, 2, 14, 50] {
            let mut expected = vec![0.0; closes.len()];
            let out = ta_lib::Core::new()
                .atr(
                    0,
                    closes.len() - 1,
                    &highs,
                    &lows,
                    &closes,
                    window as i32,
                    &mut expected,
                )
                .unwrap();
            assert_eq!(out.beg_idx, window);
            assert_eq!(out.beg_idx + out.count, closes.len());
            let result = atr_hlc(&high, &low, &close, window).unwrap();
            let values = result.f64().unwrap();
            assert_eq!(values.len(), closes.len());
            assert!(values.into_no_null_iter().take(window).all(f64::is_nan));
            for (i, want) in (window..).zip(&expected[..out.count]) {
                let got = values.get(i).unwrap();
                assert!(
                    (got - want).abs() < 1e-9,
                    "atr({window}), index {i}: {got} vs {want}"
                );
            }
        }
    }

    #[test]
    fn test_atr_hlc_skips_incomplete_bars() {
        let high = Series::new("h".into(), [11., f64::NAN, 15., 13., 90., 80., 20.]);
        let low = Series::new("l".into(), [9., 70., 13., 11., f64::NEG_INFINITY, 70., 18.]);
        let close = Series::new("c".into(), [10., 75., 14., 12., 85., f64::INFINITY, 19.]);
        let result = atr_hlc(&high, &low, &close, 2).unwrap();
        let values = result.f64().unwrap();
        for i in [0, 1, 2, 4, 5] {
            assert!(values.get(i).unwrap().is_nan());
        }
        // Valid closes 10, 14, 12, 19 give true ranges 5, 3, 8.
        assert_eq!(values.get(3), Some(4.0));
        assert_eq!(values.get(6), Some(6.0));
    }

    #[test]
    fn test_atr_hlc_short_series_and_invalid_inputs() {
        let prices = Series::new("px".into(), [1., 2., 3.]);
        let result = atr_hlc(&prices, &prices, &prices, 3).unwrap();
        assert!(result.f64().unwrap().into_no_null_iter().all(f64::is_nan));
        for window in [0, 100_001] {
            assert!(atr_hlc(&prices, &prices, &prices, window).is_err());
        }
        assert!(atr_hlc(&prices.head(Some(2)), &prices, &prices, 1).is_err());
    }

    #[test]
    fn test_atr_close_only_uses_mean_absolute_changes() {
        let prices = Series::new("px".into(), [10., 14., 12., 19.]);
        let result = atr(&prices, 2).unwrap();
        let values: Vec<_> = result.f64().unwrap().into_no_null_iter().collect();
        assert_eq!(values, [0., 2., 3., 4.5]);
    }

    #[test]
    fn test_macd_matches_ta_lib() {
        let core = ta_lib::Core::new();
        let closes = random_walk(2_000);
        let prices = Series::new("px".into(), &closes);
        for (fast, slow, signal) in [(12, 26, 9), (5, 10, 3), (10, 5, 3), (2, 3, 1)] {
            let mut line = vec![0.0; closes.len()];
            let mut sig = vec![0.0; closes.len()];
            let mut hist = vec![0.0; closes.len()];
            let out = core
                .macd(
                    0,
                    closes.len() - 1,
                    &closes,
                    fast as i32,
                    slow as i32,
                    signal as i32,
                    &mut line,
                    &mut sig,
                    &mut hist,
                )
                .unwrap();
            assert_eq!(out.beg_idx, fast.max(slow) + signal - 2);
            assert_eq!(out.beg_idx + out.count, closes.len());
            for (name, ours, theirs) in [
                ("macd", macd(&prices, fast, slow, signal), line),
                ("macd_signal", macd_signal(&prices, fast, slow, signal), sig),
                ("macd_hist", macd_hist(&prices, fast, slow, signal), hist),
            ] {
                let ours = ours.unwrap();
                let values = ours.f64().unwrap();
                assert_eq!(values.len(), closes.len());
                assert!(values
                    .into_no_null_iter()
                    .take(out.beg_idx)
                    .all(f64::is_nan));
                for (i, want) in (out.beg_idx..).zip(&theirs[..out.count]) {
                    let got = values.get(i).unwrap();
                    assert!(
                        (got - want).abs() < 1e-9,
                        "{name}({fast}, {slow}, {signal}), index {i}: {got} vs {want}"
                    );
                }
            }
        }
    }

    #[test]
    fn test_macd_short_series_and_invalid_periods() {
        for kernel in [macd, macd_signal, macd_hist] {
            for len in [0, 2, 3] {
                let prices = Series::new("px".into(), &CHARTSCHOOL_CLOSES[..len]);
                let result = kernel(&prices, 2, 3, 2).unwrap();
                assert_eq!(result.len(), len);
                assert!(result.f64().unwrap().into_no_null_iter().all(f64::is_nan));
                assert!(kernel(&prices, 2, 3, 0).is_err());
                assert!(kernel(&prices, 100_001, 3, 2).is_err());
            }
        }
    }

    #[test]
    fn test_macd_signal_period_one() {
        let prices = Series::new("px".into(), [1.0, 2.0, 6.0, 4.0]);
        let line = macd(&prices, 2, 3, 1).unwrap();
        let signal = macd_signal(&prices, 2, 3, 1).unwrap();
        let hist = macd_hist(&prices, 2, 3, 1).unwrap();
        // The first difference is mean(2, 6) - mean(1, 2, 6).
        assert_eq!(line.f64().unwrap().get(2), Some(1.0));
        for i in 2..prices.len() {
            assert_eq!(signal.f64().unwrap().get(i), line.f64().unwrap().get(i));
            assert_eq!(hist.f64().unwrap().get(i), Some(0.0));
        }
    }

    #[test]
    fn test_macd_skips_non_finite_prices() {
        let prices = Series::new("px".into(), [1.0, f64::NAN, 2.0, 6.0, f64::INFINITY, 4.0]);
        let clean = Series::new("px".into(), [1.0, 2.0, 6.0, 4.0]);
        for kernel in [macd, macd_signal, macd_hist] {
            let result = kernel(&prices, 2, 3, 2).unwrap();
            let expected = kernel(&clean, 2, 3, 2).unwrap();
            let values = result.f64().unwrap();
            assert!(values.into_no_null_iter().take(5).all(f64::is_nan));
            assert_eq!(values.get(5), expected.f64().unwrap().get(3));
        }
    }

    #[test]
    fn test_macd_one_bar_price_ema() {
        let prices = Series::new("px".into(), [1.0, 3.0, 4.0]);
        // The two-bar EMA is 2 then 10/3, giving differences 1 and 2/3.
        let expected = [2.0 / 3.0, 5.0 / 6.0, -1.0 / 6.0];
        for (kernel, expected) in [macd, macd_signal, macd_hist].into_iter().zip(expected) {
            let result = kernel(&prices, 1, 2, 2).unwrap();
            let values = result.f64().unwrap();
            assert!(values.into_no_null_iter().take(2).all(f64::is_nan));
            assert!((values.get(2).unwrap() - expected).abs() < 1e-9);
        }
    }

    #[test]
    fn test_rsi_wilder_chartschool() {
        // Wilder, New Concepts in Technical Trading Systems (1978), evaluated
        // exactly (unrounded) on the ChartSchool closes. ChartSchool's own table
        // rounds intermediate values, so a few of its second decimals differ.
        let r = rsi_values(&CHARTSCHOOL_CLOSES, 14);
        assert!(r[..14].iter().all(|&v| v == 50.0));
        let expected = [
            (14, 70.46),
            (15, 66.25),
            (16, 66.48),
            (17, 69.35),
            (18, 66.29),
            (19, 57.92),
            (32, 37.79),
        ];
        for (i, want) in expected {
            assert!((r[i] - want).abs() < 0.01, "index {i}: {} vs {want}", r[i]);
        }
    }

    /// Wilder's RSI written out, independent of TA-Lib.
    fn wilder_rsi(closes: &[f64], window: usize) -> Vec<f64> {
        let mut out = vec![50.0; closes.len()];
        if closes.len() <= window {
            return out;
        }
        let w = window as f64;
        let change = |i: usize| closes[i] - closes[i - 1];
        let (mut gain, mut loss) = (0.0, 0.0);
        for i in 1..=window {
            gain += change(i).max(0.0);
            loss += (-change(i)).max(0.0);
        }
        gain /= w;
        loss /= w;
        for (i, rsi) in out.iter_mut().enumerate().skip(window) {
            if i > window {
                gain = (gain * (w - 1.0) + change(i).max(0.0)) / w;
                loss = (loss * (w - 1.0) + (-change(i)).max(0.0)) / w;
            }
            *rsi = if gain + loss > 0.0 {
                100.0 * gain / (gain + loss)
            } else {
                50.0
            };
        }
        out
    }

    #[test]
    fn test_rsi_matches_wilder() {
        let walk = random_walk(2_000);
        let flat_then_up: Vec<f64> = (0..60)
            .map(|i| if i < 30 { 10.0 } else { i as f64 })
            .collect();
        for closes in [&CHARTSCHOOL_CLOSES[..], &walk[..], &flat_then_up[..]] {
            for window in [1usize, 2, 14, 30] {
                let ours = rsi_values(closes, window);
                let want = wilder_rsi(closes, window);
                for (i, (a, b)) in ours.iter().zip(&want).enumerate() {
                    assert!(
                        (a - b).abs() < 1e-9,
                        "window {window}, index {i}: {a} vs {b}"
                    );
                }
            }
        }
    }

    #[test]
    fn test_rsi_skips_non_finite_prices() {
        assert_skips_non_finite(|v| rsi_values(v, 14));
    }

    fn kernel_values(
        kernel: fn(&Series, usize) -> Result<Series>,
        values: &[f64],
        window: usize,
    ) -> Vec<f64> {
        let s = Series::new("px".into(), values.to_vec());
        let r = kernel(&s, window).unwrap();
        r.f64().unwrap().into_no_null_iter().collect()
    }

    /// NaN and infinity inserted before the values at the given indices (200:
    /// after the last one), around a window of 14: NaN there, the rest as if
    /// they were absent.
    fn assert_skips_non_finite(kernel: impl Fn(&[f64]) -> Vec<f64>) {
        let walk = random_walk(200);
        let want = kernel(&walk);
        for gaps in [
            vec![0usize, 1, 2],
            vec![10],
            vec![13, 14, 15],
            vec![120],
            vec![200],
        ] {
            let mut values = Vec::new();
            for i in 0..=walk.len() {
                if gaps.contains(&i) {
                    values.push(f64::NAN);
                    values.push(f64::INFINITY);
                }
                if let Some(&v) = walk.get(i) {
                    values.push(v);
                }
            }
            let got = kernel(&values);
            let finite: Vec<f64> = got
                .iter()
                .zip(&values)
                .filter(|(_, v)| v.is_finite())
                .map(|(r, _)| *r)
                .collect();
            assert_eq!(finite, want, "gaps at {gaps:?}");
            assert!(got
                .iter()
                .zip(&values)
                .all(|(r, v)| v.is_finite() || r.is_nan()));
        }
    }

    /// Linearly weighted average of the last `window` values (oldest weight
    /// 1, newest weight `window`), or of all of them before the first full
    /// window, divided by the sum of the weights used.
    fn decay_linear_written_out(values: &[f64], window: usize) -> Vec<f64> {
        (0..values.len())
            .map(|i| {
                let w = &values[(i + 1).saturating_sub(window)..=i];
                let weighted: f64 = w.iter().zip(1..).map(|(v, k)| v * k as f64).sum();
                let weights: f64 = (1..=w.len()).map(|k| k as f64).sum();
                weighted / weights
            })
            .collect()
    }

    #[test]
    fn test_decay_linear_constant_series_stays_constant() {
        // A weighted average of a constant is that constant, warm-up included
        // (#39: this used to start at 10 x 1 / 6 = 1.6667).
        let ours = kernel_values(decay_linear, &[10.0; 5], 3);
        assert_eq!(ours, vec![10.0; 5]);
    }

    #[test]
    fn test_decay_linear_warm_up_and_full_window_values() {
        let ours = kernel_values(decay_linear, &[1.0, 2.0, 3.0, 4.0], 3);
        let want = [
            1.0,                                       // 1 x 1 / 1
            (1.0 * 1.0 + 2.0 * 2.0) / 3.0,             // (1 + 4) / 3 = 5/3
            (1.0 * 1.0 + 2.0 * 2.0 + 3.0 * 3.0) / 6.0, // (1 + 4 + 9) / 6 = 14/6
            (2.0 * 1.0 + 3.0 * 2.0 + 4.0 * 3.0) / 6.0, // (2 + 6 + 12) / 6 = 20/6
        ];
        for (i, (a, b)) in ours.iter().zip(&want).enumerate() {
            assert!((a - b).abs() <= 1e-12, "index {i}: {a} vs {b}");
        }
    }

    #[test]
    fn test_decay_linear_matches_definition() {
        let walk = random_walk(2_000);
        for values in [&CHARTSCHOOL_CLOSES[..], &walk[..]] {
            for window in [1usize, 2, 5, 20, 30, 40] {
                let ours = kernel_values(decay_linear, values, window);
                let want = decay_linear_written_out(values, window);
                for (i, (a, b)) in ours.iter().zip(&want).enumerate() {
                    assert!(
                        (a - b).abs() <= 1e-12 * b.abs(),
                        "window {window}, index {i}: {a} vs {b}"
                    );
                }
            }
        }
    }

    #[test]
    fn test_decay_linear_full_window_values_unchanged() {
        // From the first full window on, the weight sum was already
        // window (window + 1) / 2; only the warm-up changes.
        let walk = random_walk(200);
        let window = 10;
        let full = (window * (window + 1) / 2) as f64;
        let ours = kernel_values(decay_linear, &walk, window);
        for i in (window - 1)..walk.len() {
            let w = &walk[i + 1 - window..=i];
            let before: f64 = w.iter().zip(1..).map(|(v, k)| v * k as f64).sum::<f64>() / full;
            assert!(
                (ours[i] - before).abs() <= 1e-12 * before.abs(),
                "index {i}"
            );
        }
    }

    #[test]
    fn test_decay_linear_skips_non_finite_values() {
        assert_skips_non_finite(|v| kernel_values(decay_linear, v, 14));
    }

    #[test]
    fn test_decay_linear_window_outside_ta_lib_range_is_an_error() {
        let s = Series::new("px".into(), vec![1.0; 10]);
        for window in [0, 100_001] {
            assert!(decay_linear(&s, window).is_err(), "window {window}");
        }
        for window in [1, 100_000] {
            assert!(decay_linear(&s, window).is_ok(), "window {window}");
        }
    }

    /// The mean of the last `window` values, or of all of them before the
    /// first full window.
    fn mean_written_out(values: &[f64], window: usize) -> Vec<f64> {
        (0..values.len())
            .map(|i| {
                let w = &values[(i + 1).saturating_sub(window)..=i];
                w.iter().sum::<f64>() / w.len() as f64
            })
            .collect()
    }

    #[test]
    fn test_rolling_mean_matches_definition() {
        let walk = random_walk(2_000);
        for values in [&CHARTSCHOOL_CLOSES[..], &walk[..]] {
            for window in [1usize, 2, 5, 20, 30, 40] {
                let ours = kernel_values(rolling_mean, values, window);
                let want = mean_written_out(values, window);
                for (i, (a, b)) in ours.iter().zip(&want).enumerate() {
                    assert!(
                        (a - b).abs() <= 1e-12 * b.abs(),
                        "window {window}, index {i}: {a} vs {b}"
                    );
                }
            }
        }
    }

    /// Population standard deviation of the last `window` values, or of all
    /// of them before the first full window, two-pass.
    fn std_written_out(values: &[f64], window: usize) -> Vec<f64> {
        (0..values.len())
            .map(|i| {
                let w = &values[(i + 1).saturating_sub(window)..=i];
                let n = w.len() as f64;
                let mean = w.iter().sum::<f64>() / n;
                (w.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / n).sqrt()
            })
            .collect()
    }

    #[test]
    fn test_rolling_std_matches_definition() {
        let walk = random_walk(2_000);
        let far_from_zero: Vec<f64> = walk.iter().map(|v| v + 1e6).collect();
        let flat_then_up: Vec<f64> = (0..60)
            .map(|i| if i < 30 { 10.0 } else { i as f64 })
            .collect();
        for values in [
            &CHARTSCHOOL_CLOSES[..],
            &walk[..],
            &far_from_zero[..],
            &flat_then_up[..],
        ] {
            for window in [1usize, 2, 5, 20, 30, 40] {
                let ours = kernel_values(rolling_std, values, window);
                let want = std_written_out(values, window);
                for (i, (a, b)) in ours.iter().zip(&want).enumerate() {
                    assert!(
                        (a - b).abs() <= 1e-9,
                        "window {window}, index {i}: {a} vs {b}"
                    );
                }
            }
        }
    }

    #[test]
    fn test_rolling_std_skips_non_finite_values() {
        assert_skips_non_finite(|v| kernel_values(rolling_std, v, 14));
    }

    #[test]
    fn test_rolling_std_window_outside_ta_lib_range_is_an_error() {
        let s = Series::new("px".into(), vec![1.0; 10]);
        for window in [0, 100_001] {
            assert!(rolling_std(&s, window).is_err(), "window {window}");
        }
        for window in [1, 100_000] {
            assert!(rolling_std(&s, window).is_ok(), "window {window}");
        }
    }

    /// `alpha * value + (1 - alpha) * previous`, from the first value.
    fn ema_written_out(values: &[f64], span: usize) -> Vec<f64> {
        let alpha = 2.0 / (span as f64 + 1.0);
        let mut out: Vec<f64> = Vec::with_capacity(values.len());
        for &v in values {
            let next = out
                .last()
                .map_or(v, |&prev| alpha * v + (1.0 - alpha) * prev);
            out.push(next);
        }
        out
    }

    #[test]
    fn test_ema_matches_definition() {
        let walk = random_walk(2_000);
        for values in [&CHARTSCHOOL_CLOSES[..], &walk[..]] {
            for span in [1usize, 2, 5, 20, 30, 40] {
                let ours = kernel_values(ema, values, span);
                let want = ema_written_out(values, span);
                for (i, (a, b)) in ours.iter().zip(&want).enumerate() {
                    assert!(
                        (a - b).abs() <= 1e-12 * b.abs(),
                        "span {span}, index {i}: {a} vs {b}"
                    );
                }
            }
        }
    }

    #[test]
    fn test_ema_skips_non_finite_values() {
        assert_skips_non_finite(|v| kernel_values(ema, v, 14));
    }

    #[test]
    fn test_ema_span_outside_ta_lib_range_is_an_error() {
        let s = Series::new("px".into(), vec![1.0; 10]);
        for span in [0, 100_001] {
            assert!(ema(&s, span).is_err(), "span {span}");
        }
        for span in [1, 100_000] {
            assert!(ema(&s, span).is_ok(), "span {span}");
        }
    }

    #[test]
    fn test_rolling_mean_skips_non_finite_values() {
        assert_skips_non_finite(|v| kernel_values(rolling_mean, v, 14));
    }

    #[test]
    fn test_rolling_mean_window_outside_ta_lib_range_is_an_error() {
        let s = Series::new("px".into(), vec![1.0; 10]);
        for window in [0, 100_001] {
            assert!(rolling_mean(&s, window).is_err(), "window {window}");
        }
        for window in [1, 100_000] {
            assert!(rolling_mean(&s, window).is_ok(), "window {window}");
        }
    }

    /// The sum of the last `window` values, or of all of them before the
    /// first full window.
    fn sum_written_out(values: &[f64], window: usize) -> Vec<f64> {
        (0..values.len())
            .map(|i| {
                let w = &values[(i + 1).saturating_sub(window)..=i];
                w.iter().sum()
            })
            .collect()
    }

    #[test]
    fn test_rolling_sum_matches_definition() {
        let walk = random_walk(2_000);
        for values in [&CHARTSCHOOL_CLOSES[..], &walk[..]] {
            for window in [1usize, 2, 5, 20, 30, 40] {
                let ours = kernel_values(rolling_sum, values, window);
                let want = sum_written_out(values, window);
                for (i, (a, b)) in ours.iter().zip(&want).enumerate() {
                    assert!(
                        (a - b).abs() <= 1e-12 * b.abs().max(1.0),
                        "window {window}, index {i}: {a} vs {b}"
                    );
                }
            }
        }
    }

    #[test]
    fn test_rolling_sum_skips_non_finite_values() {
        assert_skips_non_finite(|v| kernel_values(rolling_sum, v, 14));
    }

    #[test]
    fn test_rolling_sum_window_outside_ta_lib_range_is_an_error() {
        let s = Series::new("px".into(), vec![1.0; 10]);
        for window in [0, 100_001] {
            assert!(rolling_sum(&s, window).is_err(), "window {window}");
        }
        for window in [1, 100_000] {
            assert!(rolling_sum(&s, window).is_ok(), "window {window}");
        }
    }

    fn min_written_out(values: &[f64], window: usize) -> Vec<f64> {
        (0..values.len())
            .map(|i| {
                let w = &values[(i + 1).saturating_sub(window)..=i];
                w.iter().copied().fold(f64::INFINITY, f64::min)
            })
            .collect()
    }

    fn max_written_out(values: &[f64], window: usize) -> Vec<f64> {
        (0..values.len())
            .map(|i| {
                let w = &values[(i + 1).saturating_sub(window)..=i];
                w.iter().copied().fold(f64::NEG_INFINITY, f64::max)
            })
            .collect()
    }

    #[test]
    fn test_rolling_min_max_matches_definition() {
        let walk = random_walk(2_000);
        for values in [&CHARTSCHOOL_CLOSES[..], &walk[..]] {
            for window in [1usize, 2, 5, 20, 30, 40] {
                let got_min = kernel_values(rolling_min, values, window);
                let want_min = min_written_out(values, window);
                assert_eq!(got_min, want_min, "min window {window}");

                let got_max = kernel_values(rolling_max, values, window);
                let want_max = max_written_out(values, window);
                assert_eq!(got_max, want_max, "max window {window}");
            }
        }
    }

    #[test]
    fn test_rolling_min_max_skips_non_finite_values() {
        assert_skips_non_finite(|v| kernel_values(rolling_min, v, 14));
        assert_skips_non_finite(|v| kernel_values(rolling_max, v, 14));
    }

    #[test]
    fn test_rolling_min_max_window_outside_ta_lib_range_is_an_error() {
        let s = Series::new("px".into(), vec![1.0; 10]);
        for window in [0, 100_001] {
            assert!(rolling_min(&s, window).is_err(), "min window {window}");
            assert!(rolling_max(&s, window).is_err(), "max window {window}");
        }
        for window in [1, 100_000] {
            assert!(rolling_min(&s, window).is_ok(), "min window {window}");
            assert!(rolling_max(&s, window).is_ok(), "max window {window}");
        }
    }

    #[test]
    fn test_rolling_min_max_ignores_polars_nulls_in_window() {
        let s = Series::new("px".into(), vec![Some(10.0), None, Some(12.0), Some(11.0)]);
        let min_out: Vec<f64> = rolling_min(&s, 2)
            .unwrap()
            .f64()
            .unwrap()
            .into_no_null_iter()
            .collect();
        let max_out: Vec<f64> = rolling_max(&s, 2)
            .unwrap()
            .f64()
            .unwrap()
            .into_no_null_iter()
            .collect();
        assert_eq!(min_out, vec![10.0, 10.0, 12.0, 11.0]);
        assert_eq!(max_out, vec![10.0, 10.0, 12.0, 12.0]);
    }

    fn extremum_index_written_out(
        values: &[f64],
        window: usize,
        is_better_or_tie: fn(f64, f64) -> bool,
    ) -> Vec<f64> {
        (0..values.len())
            .map(|i| {
                let w = &values[(i + 1).saturating_sub(window)..=i];
                let mut best_idx = 0usize;
                let mut best_val = w[0];
                for (j, &v) in w.iter().enumerate().skip(1) {
                    if is_better_or_tie(v, best_val) {
                        best_idx = j;
                        best_val = v;
                    }
                }
                best_idx as f64
            })
            .collect()
    }

    #[test]
    fn test_ts_argmax_argmin_matches_definition() {
        let walk = random_walk(2_000);
        for values in [&CHARTSCHOOL_CLOSES[..], &walk[..]] {
            for window in [1usize, 2, 5, 20, 30, 40] {
                assert_eq!(
                    kernel_values(ts_argmax, values, window),
                    extremum_index_written_out(values, window, |a, b| a >= b),
                    "argmax window {window}"
                );
                assert_eq!(
                    kernel_values(ts_argmin, values, window),
                    extremum_index_written_out(values, window, |a, b| a <= b),
                    "argmin window {window}"
                );
            }
        }
    }

    #[test]
    fn test_ts_argmax_argmin_ties_pick_newest() {
        let repeated = [5.0, 5.0, 2.0, 2.0, 5.0, 2.0];
        // window = 3:
        // [5] -> max 0, min 0
        // [5, 5] -> max 1, min 1
        // [5, 5, 2] -> max 1, min 2
        // [5, 2, 2] -> max 0, min 2
        // [2, 2, 5] -> max 2, min 1
        // [2, 5, 2] -> max 1, min 2
        assert_eq!(
            kernel_values(ts_argmax, &repeated, 3),
            vec![0.0, 1.0, 1.0, 0.0, 2.0, 1.0]
        );
        assert_eq!(
            kernel_values(ts_argmin, &repeated, 3),
            vec![0.0, 1.0, 2.0, 2.0, 1.0, 2.0]
        );
    }

    #[test]
    fn test_ts_argmax_argmin_skips_non_finite_values() {
        assert_skips_non_finite(|v| kernel_values(ts_argmax, v, 14));
        assert_skips_non_finite(|v| kernel_values(ts_argmin, v, 14));
    }

    #[test]
    fn test_ts_argmax_argmin_window_outside_ta_lib_range_is_an_error() {
        let s = Series::new("px".into(), vec![1.0; 10]);
        for window in [0, 100_001] {
            assert!(ts_argmax(&s, window).is_err(), "argmax window {window}");
            assert!(ts_argmin(&s, window).is_err(), "argmin window {window}");
        }
        for window in [1, 100_000] {
            assert!(ts_argmax(&s, window).is_ok(), "argmax window {window}");
            assert!(ts_argmin(&s, window).is_ok(), "argmin window {window}");
        }
    }

    #[test]
    fn test_rsi_does_not_depend_on_the_price_scale() {
        let walk = random_walk(500);
        let tiny: Vec<f64> = walk.iter().map(|p| p * 1e-12).collect();
        for window in [1usize, 2, 14] {
            let (a, b) = (rsi_values(&walk, window), rsi_values(&tiny, window));
            for (i, (x, y)) in a.iter().zip(&b).enumerate() {
                assert!(
                    (x - y).abs() < 1e-9,
                    "window {window}, index {i}: {x} vs {y}"
                );
            }
        }
    }

    #[test]
    fn test_rsi_window_above_ta_lib_limit_is_an_error() {
        for len in [10, 100_002] {
            let s = Series::new("px".into(), vec![1.0; len]);
            assert!(rsi(&s, 100_001).is_err(), "len {len}");
            assert!(rsi(&s, 100_000).is_ok(), "len {len}");
        }
    }

    #[test]
    fn test_rsi_short_series_is_neutral() {
        assert_eq!(rsi_values(&CHARTSCHOOL_CLOSES[..14], 14), vec![50.0; 14]);
        assert_eq!(rsi_values(&[], 14), Vec::<f64>::new());
    }
}
