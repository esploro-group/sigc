# sigc Language Reference

This document describes the syntax and semantics of the sigc DSL.

## Program Structure

A sigc program consists of six main sections (in order):

```
data:
  <data declarations>

params:
  <parameter definitions>

macro <name>(<typed params>):
  <macro body>

fn <name>(<params>):
  <expression>

signal <name>:
  <computations>
  emit <output>

portfolio <name>:
  <portfolio construction>
  backtest from <date> to <date>
```

## Data Section

Declare data sources:

```
data:
  prices: load csv from "data/prices.csv"
  volume: load parquet from "s3://bucket/volume.parquet"
```

Supported formats:
- `csv` - Comma-separated values
- `parquet` - Apache Parquet
- `arrow` - Apache Arrow IPC

## Parameters Section

Define tunable parameters with default values:

```
params:
  lookback = 10
  threshold = 0.5
  top_pct = 0.2
```

Parameters can be used anywhere in expressions and are optimizable via GridSearch.

## Macro Section

Define reusable signal patterns with typed parameters:

```
macro momentum_signal(px: expr, lookback: number = 20):
  let r = ret(px, lookback)
  let normalized = zscore(r)
  emit normalized
```

Parameter types:
- `expr` - Any expression (data, signals)
- `number` - Numeric value
- `string` - String literal
- `ident` - Identifier name

Macro body:
- `let name = expression` - Define intermediate variable
- `emit expression` - Final output; it must be the last statement

Calling a macro:

```
signal mom:
  a = momentum_signal(prices, 60)
  b = momentum_signal(prices)
  c = momentum_signal(px=prices, lookback=10)
  emit (a + b + c) / 3
```

Here `a` uses a 60-bar lookback, `b` the default of 20, and `c` passes both arguments by keyword.

- Arguments bind by position, then by keyword. A parameter left out takes its default; one with no default is a compile error.
- `number` arguments must be compile-time constants: a number, a `params:` name, or arithmetic on them. `string` arguments must be string literals and `ident` arguments plain names. A wrong argument is a compile error naming the macro and the parameter.
- The call expands in place: the result is the same as writing the body inline. Names defined with `let` are local to the macro, and a macro cannot call itself.
- Macros can call other macros and `fn` functions, and functions can call macros.

## Function Section

Define reusable single-expression functions:

```
fn sharpe_ratio(x, window=60):
  rolling_mean(ret(x, 1), window) / rolling_std(ret(x, 1), window)

fn volatility(x, window=20):
  rolling_std(ret(x, 1), window)
```

- Parameters can have default values
- Body is a single expression
- Functions can call other functions

## Signal Section

Define computed signals:

```
signal momentum:
  returns = ret(prices, lookback)
  normalized = zscore(returns)
  cleaned = winsor(normalized, p=0.01)
  emit cleaned
```

- Variable assignments: `name = expression`
- Final output: `emit expression`
- Each signal produces a time series

## Portfolio Section

Construct portfolio weights and run backtests:

```
portfolio main:
  weights = rank(momentum).long_short(top=0.2, bottom=0.2)
  backtest from 2024-01-01 to 2024-12-31
```

- `weights` must be `<signal>.long_short(top, bottom)`. The signal can be a signal name or an expression; `rank(...)` around it is optional, since `long_short` ranks across assets itself. `top` and `bottom` are the fractions of assets held long and short (default 0.2 each, together at most 1).
- `backtest from A to B` limits the backtest to dates A to B inclusive (`YYYY-MM-DD`). Without it, the whole data file is used.
- A program has at most one portfolio. Costs, `rebal=` schedules other than daily, and `benchmark=` are not supported yet and are compile errors.
- Without a portfolio block, the first emitted signal is traded 20% long, 20% short over the whole file.

## Operators

### Operator arguments

Data inputs come first, then the operator's settings. Settings bind by position, then by keyword, as in Python:

```
ret(prices, 10)          // periods = 10
ret(prices, periods=10)  // the same
ret(prices, lookback)    // the same, with `lookback = 10` in params:
macd(prices, 12, 26, 9)  // fast, slow, signal
```

A setting must be a compile-time constant: a number, a name from `params:`, a signal-local name assigned a number, or arithmetic on those. An unknown keyword (`period=10`), a setting given twice, too many arguments, or a value computed from data is a compile error that points at the argument. `sigc explain` shows every resolved setting.

### Time-Series Operators

| Operator | Signature | Description |
|----------|-----------|-------------|
| `ret(x, n)` | Series, int → Series | n-period returns |
| `lag(x, n)` | Series, int → Series | Lag by n periods |
| `delta(x, n)` | Series, int → Series | n-period difference |
| `rolling_mean(x, n)` | Series, int → Series | Rolling mean |
| `rolling_std(x, n)` | Series, int → Series | Rolling std deviation |
| `rolling_sum(x, n)` | Series, int → Series | Rolling sum |
| `rolling_min(x, n)` | Series, int → Series | Rolling minimum |
| `rolling_max(x, n)` | Series, int → Series | Rolling maximum |

### Cross-Sectional Operators

| Operator | Signature | Description |
|----------|-----------|-------------|
| `zscore(x)` | Series → Series | Standardize to z-scores |
| `rank(x)` | Series → Series | Rank (0 to 1) |
| `demean(x)` | Series → Series | Remove mean |
| `scale(x)` | Series → Series | Scale to sum to 1 |
| `winsor(x, p)` | Series, float → Series | Winsorize at p percentile |
| `quantile(x, q)` | Series, float → Series | q-th quantile |
| `bucket(x, n)` | Series, int → Series | Assign to n buckets |
| `median(x)` | Series → Series | Median value |
| `mad(x)` | Series → Series | Median absolute deviation |

### Technical Indicators

| Operator | Signature | Description |
|----------|-----------|-------------|
| `rsi(x, n)` | Series, int → Series | Relative Strength Index |
| `macd(x, fast, slow, sig)` | Series, int, int, int → Series | MACD |
| `atr(high, low, close, n)` | Series, Series, Series, int → Series | TA-Lib Average True Range with Wilder smoothing. The first n valid bars return NaN. Bars with any non-finite price return NaN and are skipped. |
| `atr(close, n)` | Series, int → Series | Close-only approximation using the rolling mean of absolute close changes |
| `vwap(p, v)` | Series×2 → Series | Volume-Weighted Avg Price |

### Math Operators

| Operator | Signature | Description |
|----------|-----------|-------------|
| `abs(x)` | Series → Series | Absolute value |
| `sqrt(x)` | Series → Series | Square root |
| `floor(x)` | Series → Series | Floor |
| `ceil(x)` | Series → Series | Ceiling |
| `round(x)` | Series → Series | Round |
| `log(x)` | Series → Series | Natural logarithm |
| `exp(x)` | Series → Series | Exponential |

### Data Handling

| Operator | Signature | Description |
|----------|-----------|-------------|
| `is_nan(x)` | Series → Series | Check for NaN |
| `fill_nan(x, v)` | Series, float → Series | Fill NaN with value |
| `coalesce(x, y)` | Series×2 → Series | First non-NaN value |
| `cumsum(x)` | Series → Series | Cumulative sum |
| `cumprod(x)` | Series → Series | Cumulative product |
| `cummax(x)` | Series → Series | Cumulative maximum |
| `cummin(x)` | Series → Series | Cumulative minimum |

### Portfolio Construction

| Operator | Signature | Description |
|----------|-----------|-------------|
| `<signal>.long_short(top, bottom)` | Signal, float, float → Weights | Long/short weights (a portfolio method, not a function) |
| `neutralize(x, by=g)` | Series×2 → Series | Demean within groups of `g` (numeric codes or text labels) |
| `clip(x, lo, hi)` | Series, float, float → Series | Clip to range |

## Comments

Single-line comments start with `//`:

```
// This is a comment
signal example:
  x = ret(prices, 5)  // Inline comment
  emit x
```

## Examples

### Momentum Strategy

```
data:
  prices: load parquet from "prices.parquet"

params:
  lookback = 20
  top = 0.1

signal momentum:
  returns = ret(prices, lookback)
  score = zscore(returns)
  emit winsor(score, p=0.01)

portfolio strat:
  weights = rank(momentum).long_short(top=top, bottom=top)
  backtest from 2024-01-01 to 2024-12-31
```

### Mean Reversion Strategy

```
data:
  prices: load parquet from "prices.parquet"

params:
  window = 20
  entry = 2.0

signal mean_rev:
  ma = rolling_mean(prices, window)
  std = rolling_std(prices, window)
  zscore = (prices - ma) / std
  emit -1 * zscore  // Negative because we fade extremes

portfolio strat:
  weights = rank(mean_rev).long_short(top=0.2, bottom=0.2)
  backtest from 2024-01-01 to 2024-12-31
```

### Multi-Factor Combination

```
data:
  prices: load parquet from "prices.parquet"
  volume: load parquet from "volume.parquet"

params:
  mom_period = 20
  vol_period = 10

signal momentum:
  r = ret(prices, mom_period)
  emit zscore(r)

signal volume_trend:
  v = rolling_mean(volume, vol_period)
  emit zscore(v)

signal combined:
  m = momentum
  v = volume_trend
  emit (m + v) / 2

portfolio strat:
  weights = rank(combined).long_short(top=0.2, bottom=0.2)
  backtest from 2024-01-01 to 2024-12-31
```
