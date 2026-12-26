// LOOK-AHEAD BIAS. This program MUST fail to compile.
//
// The trailing mean includes fwd[t], which is px[t+1]. Averaging it
// with the previous 19 values keeps that future read (peek = 1).

data:
  px: load parquet from "prices.parquet"

signal s:
  fwd = lag(px, periods=-1)
  emit rolling_mean(fwd, window=20)
