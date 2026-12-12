"""Tests for the pysigc bindings. Build first:
    maturin develop -m crates/pysigc/Cargo.toml && pytest crates/pysigc/tests
"""

import math
import os
import pathlib

import pytest

import pysigc

REPO = pathlib.Path(__file__).resolve().parents[3]
QUICKSTART = (REPO / "examples" / "quickstart.sig").read_text()


@pytest.fixture(autouse=True)
def _repo_cwd(monkeypatch):
    # Strategy data paths are relative to the repository root.
    monkeypatch.chdir(REPO)


def test_compile_reports_params_and_sources():
    c = pysigc.compile(QUICKSTART)
    assert c.nodes > 0 and c.outputs == 1
    assert c.parameters == []
    assert c.data_sources == [("prices", "docs/examples/data/sample_prices.csv")]


def test_backtest_is_deterministic_and_matches_compiled_path():
    a = pysigc.backtest(QUICKSTART).to_dict()
    b = pysigc.compile(QUICKSTART).backtest().to_dict()
    assert a == b
    assert set(a) == {"total_return", "annualized_return", "sharpe_ratio", "max_drawdown", "turnover"}
    assert all(math.isfinite(v) for v in a.values())


def test_rigor_deflates_with_more_trials():
    r = pysigc.backtest(QUICKSTART)
    one, many = r.rigor(num_trials=1), r.rigor(num_trials=50)
    assert 0.0 <= many.deflated_sharpe <= one.psr + 1e-12
    assert len(r.returns_series) > 0


def test_lookahead_is_a_compile_error():
    leaky = QUICKSTART.replace("ret(prices, periods=10)", "ret(prices, periods=-1)")
    with pytest.raises(RuntimeError, match="look-ahead"):
        pysigc.compile(leaky)


def test_standalone_rigor_functions():
    rets = [0.01, -0.005, 0.007, 0.002, -0.003, 0.004, 0.006, -0.001] * 10
    assert 0.0 <= pysigc.probabilistic_sharpe_ratio(rets, benchmark_sr=0.0) <= 1.0
    assert 0.0 <= pysigc.deflated_sharpe_ratio(rets, num_trials=10, variance_of_trial_sr=0.0) <= 1.0
    h = pysigc.bonferroni_haircut(rets, num_tests=10)
    assert h.p_adjusted >= h.p_single
    adj = pysigc.holm_adjust([0.01, 0.04, 0.03])
    assert len(adj) == 3 and all(a >= p for a, p in zip(adj, [0.01, 0.04, 0.03]))
    rep = pysigc.rigor_report(rets, num_trials=5)
    assert rep.n == len(rets)
