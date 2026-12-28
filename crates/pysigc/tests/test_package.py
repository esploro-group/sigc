"""Import and pickle compatibility for installed pysigc packages."""

import importlib
import pickle
import subprocess
import sys

import pysigc
import pytest

EXPORTS = (
    "BacktestResult",
    "CompiledSignal",
    "Haircut",
    "PboResult",
    "RigorReport",
    "backtest",
    "bhy_adjust",
    "bonferroni_haircut",
    "compile",
    "deflated_sharpe_ratio",
    "holm_adjust",
    "min_track_record_length",
    "pbo_cscv",
    "permutation_sharpe_pvalue",
    "probabilistic_sharpe_ratio",
    "rigor_report",
)
PATHS = ("pysigc", "pysigc.pysigc", "pysigc._native")


@pytest.mark.parametrize("module", PATHS)
@pytest.mark.parametrize("name", EXPORTS)
def test_import_paths(module, name):
    assert name in pysigc.__all__
    assert getattr(importlib.import_module(module), name) is getattr(pysigc, name)


@pytest.mark.parametrize("module", PATHS)
@pytest.mark.parametrize("name", EXPORTS)
def test_pickle_globals(module, name):
    # Resolve protocol-0 GLOBAL references, including pre-migration paths.
    ref = f"c{module}\n{name}\n.".encode("ascii")
    assert pickle.loads(ref) is getattr(pysigc, name)


def test_crewai_factory_pickle():
    from pysigc.crewai import sigc_guardrail

    assert pickle.loads(b"cpysigc.crewai\nsigc_guardrail\n.") is sigc_guardrail


def test_optional_imports_outside_checkout(tmp_path):
    subprocess.run(
        [
            sys.executable,
            "-I",
            "-c",
            """
import sys
import pysigc
from pysigc.crewai import sigc_guardrail
assert not any(m in sys.modules for m in ("openbb", "openbb_core", "crewai"))
""",
        ],
        cwd=tmp_path,
        check=True,
    )
