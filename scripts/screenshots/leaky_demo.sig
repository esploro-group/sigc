data:
  prices: load csv from "docs/examples/data/sample_prices.csv"

signal next_day:
  fwd = ret(prices, periods=-1)
  emit zscore(fwd)

portfolio main:
  weights = rank(next_day).long_short(top=0.2, bottom=0.2)
  backtest from 2024-01-01 to 2024-12-31
