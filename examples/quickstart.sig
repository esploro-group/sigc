// Quickstart: 10-day cross-sectional momentum on the bundled sample data.
// Run from the repository root:  sigc run examples/quickstart.sig
//
// Note: window and period arguments must currently be written as literal
// keyword arguments (periods=10). Positional arguments and `params` names
// in those positions are not yet applied by the compiler.
data:
  prices: load csv from "docs/examples/data/sample_prices.csv"

signal momentum:
  r = ret(prices, periods=10)
  emit winsor(zscore(r), p=0.05)

portfolio main:
  weights = rank(momentum).long_short(top=0.2, bottom=0.2)
  backtest from 2024-01-01 to 2024-12-31
