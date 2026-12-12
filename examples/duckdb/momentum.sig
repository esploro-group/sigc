// Reads the wide price panel that duckdb_pipeline.py writes with DuckDB.
data:
  prices: load parquet from "panel.parquet"

signal momentum:
  r = ret(prices, periods=10)
  emit winsor(zscore(r), p=0.05)

portfolio main:
  weights = rank(momentum).long_short(top=0.2, bottom=0.2)
  backtest from 2024-01-01 to 2024-12-31
