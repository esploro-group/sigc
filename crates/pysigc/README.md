# pysigc

Python bindings for [sigc](https://github.com/esploro-group/sigc): compile and
backtest `.sig` strategies, and compute statistical-rigor measures
(probabilistic and deflated Sharpe ratio, multiple-testing haircuts,
probability of backtest overfitting) from Python.

Not yet on PyPI. Build from a checkout of the repository (CPython 3.8 to 3.12):

```bash
pip install maturin
maturin develop --release -m crates/pysigc/Cargo.toml
```

```python
import pysigc

result = pysigc.backtest(open("examples/quickstart.sig").read())
print(result.to_dict())
print(result.rigor(num_trials=10))
```

## Optional OpenBB commands

In a Python 3.10–3.12 virtual environment, run
`maturin develop -m crates/pysigc/Cargo.toml --extras openbb` from the
repository root. Run `openbb-build` to refresh an existing OpenBB client.

```python
from openbb import obb

rows = obb.sigc.holm_adjust(pvalues=[0.01, 0.04, 0.03]).results
print([row["adjusted"] for row in rows])
```

The router exposes `deflated_sharpe_ratio`, `probabilistic_sharpe_ratio`,
`min_track_record_length`, `holm_adjust`, `bhy_adjust` and `pbo_cscv`.
Use finite observations and at least two values for Sharpe statistics.
Each matrix row is a strategy. The router limits CSCV to 16 splits
because the number of combinations grows rapidly. Use an even split count.
An unavailable track record length is returned as null. Adjusted p-values
keep their original order. Commands use local data only.

Documentation: https://docs.esploro.group/sigc/integrations/python/

Licensed under MIT or Apache-2.0, at your option.
