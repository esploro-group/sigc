# Python (pysigc)

`pysigc` is a PyO3 extension module that exposes the sigc compiler, backtester
and statistical-rigor functions to Python. It is not on PyPI yet; build it from
source with [maturin](https://www.maturin.rs/).

## Install from source

Requires a Rust toolchain and CPython 3.9 to 3.12 (the PyO3 version in use does
not support 3.13+ yet).

```bash
git clone https://github.com/esploro-group/sigc.git && cd sigc
uv venv --python 3.12 .venv && . .venv/bin/activate
uv pip install maturin
maturin develop --release -m crates/pysigc/Cargo.toml
python -c "import pysigc; print(pysigc.compile)"
```

## Compile and backtest

```python
import pysigc

source = """
data:
  prices: load csv from "docs/examples/data/sample_prices.csv"

params:
  lookback = 10

signal momentum:
  r = ret(prices, lookback)
  emit winsor(zscore(r), p=0.05)

portfolio main:
  weights = rank(momentum).long_short(top=0.2, bottom=0.2)
  backtest from 2024-01-01 to 2024-12-31
"""

compiled = pysigc.compile(source)
print(compiled)              # CompiledSignal(nodes=..., outputs=..., params=[('lookback', 10.0)])
print(compiled.data_sources) # [('prices', 'docs/examples/data/sample_prices.csv')]

result = pysigc.backtest(source)   # or compiled.backtest()
print(result.to_dict())            # total_return, annualized_return, sharpe_ratio, max_drawdown, turnover
returns = result.returns_series    # per-period portfolio returns (list[float])
```

Relative data paths resolve against the Python process's working directory.
If the data file cannot be found the runtime falls back to a deterministic
synthetic panel and logs a warning, so check the path when numbers look odd.

## Statistical rigor

```python
rigor = result.rigor(num_trials=20)   # you tried 20 variants
print(rigor.psr, rigor.deflated_sharpe, rigor.permutation_pvalue)

pysigc.probabilistic_sharpe_ratio(returns, benchmark_sr=0.0)
pysigc.deflated_sharpe_ratio(returns, num_trials=20, variance_of_trial_sr=0.0)
pysigc.bonferroni_haircut(returns, num_tests=20)
pysigc.holm_adjust([0.01, 0.04, 0.03])
pysigc.min_track_record_length(returns, benchmark_sr=0.0, confidence=0.95)
pysigc.pbo_cscv(matrix, n_splits=8)    # probability of backtest overfitting
```

## Jupyter

[`examples/notebooks/pysigc_quickstart.ipynb`](https://github.com/esploro-group/sigc/blob/main/examples/notebooks/pysigc_quickstart.ipynb)
compiles a strategy, runs a small parameter sweep, and reports deflated
Sharpe ratios for the sweep. It is executed in the repository's smoke tests,
so the saved outputs are real.

## Other routes from Python

- **CLI + JSON**: `sigc run strategy.sig --output report.json`, then load the
  JSON with `json`, pandas or DuckDB
  (see [`examples/duckdb`](https://github.com/esploro-group/sigc/tree/main/examples/duckdb)).
- **MCP**: drive `sigc mcp` with the official MCP SDK
  ([MCP server](mcp.md)).
