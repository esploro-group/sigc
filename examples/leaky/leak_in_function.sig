// LOOK-AHEAD BIAS. This program MUST fail to compile.
//
// next_ret(px) reads px[t+1] inside the function. The caller still needs
// that future price to compute the z-score at bar t (peek = 1).

data:
  px: load parquet from "prices.parquet"

fn next_ret(x):
  ret(x, periods=-1)

signal s:
  emit zscore(next_ret(px))
