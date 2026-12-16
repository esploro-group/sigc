# Quickstart

Run the bundled example, see the look-ahead check reject a leaky signal, and look at what the compiler produces.

!!! tip "Prerequisites"
    [Build and install sigc](installation.md) first. Run the commands below from the root of your clone, because the example's data path is relative to it.

!!! warning "The backtest numbers are not meaningful yet"
    The backtester does not yet compute what the language describes. Cross-sectional operators such as `zscore` and `rank` read future data ([#4](https://github.com/esploro-group/sigc/issues/4)), results depend on the column order of the price file ([#5](https://github.com/esploro-group/sigc/issues/5)), and the `portfolio` block is ignored ([#3](https://github.com/esploro-group/sigc/issues/3)). Use the steps below to see the tool working, not to judge a strategy.

## Step 1: Look at the example

`examples/quickstart.sig`:

```sig
data:
  prices: load csv from "docs/examples/data/sample_prices.csv"

signal momentum:
  r = ret(prices, periods=10)
  emit winsor(zscore(r), p=0.05)

portfolio main:
  weights = rank(momentum).long_short(top=0.2, bottom=0.2)
  backtest from 2024-01-01 to 2024-12-31
```

The data file is a wide price panel: a `date` column and one column per ticker (5 tickers, 105 daily rows from 2024-01-02 to 2024-05-31).

!!! note "Write arguments as literal keywords"
    Window and period arguments are only applied when written as literal keyword arguments, such as `ret(prices, periods=10)`. `ret(prices, 10)` and `ret(prices, lookback)` with `lookback` from a `params` block are accepted by the compiler but silently use the default ([#1](https://github.com/esploro-group/sigc/issues/1)).

## Step 2: Compile

```bash
sigc compile examples/quickstart.sig
```

The last line should read `✓ Compiled 3 nodes, 1 outputs`. The compiler has parsed the program, checked types, and checked that the emitted signal reads no future bars.

## Step 3: See the look-ahead check fail

```bash
sigc compile examples/leaky/future_return.sig
```

This program uses `ret(px, periods=-1)`, which reads tomorrow's price. Compilation fails with a look-ahead bias error that names the signal and how many bars it leaks. The other files in `examples/leaky/` show more cases.

## Step 4: Print the compiled graph

```bash
sigc explain examples/quickstart.sig
```

```
Node Graph:
  #1: Ret { periods: 10 } [#0] -> Float64
  #2: Zscore [#1] -> Float64
  #3: Winsor { lower: 0.05, upper: 0.95 } [#2] -> Float64
```

Node `#0` is the loaded price panel. `explain` is the quickest way to check that an argument you wrote reached the operator: `ret(prices, 10)` would show `Ret { periods: 1 }`.

## Step 5: Run

```bash
sigc run examples/quickstart.sig
sigc run examples/quickstart.sig -o report.json   # or report.csv
```

`sigc run` prints a results section (total and annualised return, Sharpe ratio, maximum drawdown, turnover) and a statistical rigor section (probabilistic Sharpe ratio, permutation p-value, minimum track record length; with `--trials N`, also a Bonferroni haircut, and a deflated Sharpe ratio when you also pass `--trial-sharpe-variance V`, the variance of the trials' per-period Sharpe ratios). The rigor statistics are computed correctly from the return series, but the return series itself is affected by the issues above, so treat the output as a demonstration of the report format.

If the data file is missing, `sigc run` currently falls back to synthetic data instead of failing ([#9](https://github.com/esploro-group/sigc/issues/9)), so watch for a `Falling back to synthetic sample data` warning.

## Next steps

- [Language reference](../language/index.md)
- [Operators](../operators/index.md)
- [Strategy library](../strategies/index.md): 23 example strategies. Most of them do not run yet ([#2](https://github.com/esploro-group/sigc/issues/2)), but all of them compile.
- [Issues](https://github.com/esploro-group/sigc/issues) and the [roadmap board](https://github.com/orgs/esploro-group/projects/1), if you would like to help fix the above.
