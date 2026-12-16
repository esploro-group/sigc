data:
  px:   load price from "s3://example/prices.parquet" adjust=split_div
  sec:  load sector from "s3://example/sector.parquet" dtype=category

params:
  lookback = 126
  hold     = 21

signal momentum:
  ret = log(px / lag(px, lookback))
  xs  = as_xs(ret)
  xs  = zscore(xs)
  xs  = neutralize(xs, by=sec)
  emit winsor(xs, p=0.01)

// Position caps, transaction costs, rebalancing schedules and benchmarks
// are not supported by the backtester yet; the portfolio rebalances every
// bar without costs.
portfolio longshort:
  weights = rank(momentum).long_short(top=0.2, bottom=0.2)
  backtest from 2015-01-01 to 2024-12-31
