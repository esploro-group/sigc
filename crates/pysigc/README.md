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

Documentation: https://docs.esploro.group/sigc/integrations/python/

Licensed under MIT or Apache-2.0, at your option.
