"""Python bindings for sigc."""

import sys as _sys

from . import _native as pysigc
from ._native import (
    BacktestResult,
    CompiledSignal,
    Haircut,
    PboResult,
    RigorReport,
    backtest,
    bhy_adjust,
    bonferroni_haircut,
    compile,
    deflated_sharpe_ratio,
    holm_adjust,
    min_track_record_length,
    pbo_cscv,
    permutation_sharpe_pvalue,
    probabilistic_sharpe_ratio,
    rigor_report,
)

# Previously pickled native functions resolve through this module path.
_sys.modules[f"{__name__}.pysigc"] = pysigc

__all__ = [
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
]
