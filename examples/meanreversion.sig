data:
  px: load price from "s3://example/prices.parquet" adjust=split_div

params:
  fast = 5
  slow = 60

signal meanrev:
  r_fast = ret(px, fast)
  r_slow = ret(px, slow)
  z      = -zscore(as_xs(r_fast - r_slow))
  emit clip(z, -3, 3)

// Volatility targeting, rebalancing schedules and benchmarks are not
// supported by the backtester yet; this trades the signal long/short.
portfolio main:
  weights = rank(meanrev).long_short(top=0.2, bottom=0.2)
  backtest from 2018-01-01 to 2024-12-31
