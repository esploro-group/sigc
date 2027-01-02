// LOOK-AHEAD BIAS. This program MUST fail to compile.
//
// With periods=-2, delta compares px[t] with px[t+2]. Ranking the
// differences still requires a price two bars ahead (peek = 2).

data:
  px: load parquet from "prices.parquet"

signal s:
  emit rank(delta(px, periods=-2))
