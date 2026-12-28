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

## Optional OpenBB commands

For OpenBB, use CPython 3.10–3.12. In the activated environment above,
run these commands from the repository root. The extra installs the router
dependencies. Rebuild the OpenBB client so it discovers the commands.

```bash
maturin develop --release -m crates/pysigc/Cargo.toml --extras openbb
openbb-build
```

Check the generated client with three p-values. This example uses local
data and needs no market data provider.

```python
from openbb import obb

rows = obb.sigc.holm_adjust(pvalues=[0.01, 0.04, 0.03]).results
print([row["adjusted"] for row in rows])  # [0.03, 0.06, 0.06]
```

The other commands are `deflated_sharpe_ratio`, `probabilistic_sharpe_ratio`,
`min_track_record_length`, `bhy_adjust` and `pbo_cscv`. Skip this section
if you only need the Python bindings.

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
If the data file cannot be found, the backtest raises an error that names
the path.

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

## CrewAI guardrail

CrewAI support is optional. With the source-install environment activated,
build with the `crewai` extra. CrewAI 1.15.54 requires Python 3.10–3.13;
the source-install example above uses Python 3.12.

```bash
maturin develop -m crates/pysigc/Cargo.toml --extras crewai
```

The guardrail only requires a task output with a `.raw` string, so it can be
tested without installing CrewAI:

```python
from pathlib import Path
from types import SimpleNamespace

from pysigc.crewai import sigc_guardrail

source = Path("examples/quickstart.sig").read_text(encoding="utf-8").rstrip()
output = SimpleNamespace(raw=f"```sig\n{source}\n```")
passed, value = sigc_guardrail()(output)
```

When using CrewAI, attach the guardrail to a task with your configured `agent`:

```python
from crewai import Task

task = Task(
    description="Write a trading signal in a fenced ```sig block.",
    expected_output="A point-in-time-safe sigc signal.",
    agent=agent,
    guardrail=sigc_guardrail(),
)
```

Agent output may contain a fenced signal:

````text
```sig
data:
  prices: load csv from "docs/examples/data/sample_prices.csv"
...
```
````

The guardrail compiles the first `sig` block, or the complete unfenced output
when no matching block exists. A valid signal returns `(True, source)`. Compiler
errors return `(False, message)` with sigc's complete diagnostic and repair
guidance, allowing CrewAI to retry the task. Empty output asks for one fenced
`sig` block. Optional backtesting returns
`(True, {"source": source, "metrics": metrics})`, where `metrics` is the dictionary
from `BacktestResult.to_dict()`. An expected backtest error returns `(False, message)`:

```python
guardrail = sigc_guardrail(backtest=True)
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
