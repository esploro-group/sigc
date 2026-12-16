// Quickstart: 10-day cross-sectional momentum on the bundled sample data.
// Run from the repository root:  sigc run examples/quickstart.sig
data:
  prices: load csv from "docs/examples/data/sample_prices.csv"

signal momentum:
  r = ret(prices, periods=10)
  emit winsor(zscore(r), p=0.05)

portfolio main:
  weights = rank(momentum).long_short(top=0.2, bottom=0.2)
  backtest from 2024-01-01 to 2024-12-31
