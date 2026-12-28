"""Optional OpenBB commands. All statistical calculations stay in pysigc."""

from math import isfinite

from openbb_core.app.model.obbject import OBBject
from openbb_core.app.router import Router

from . import _native

router = Router(prefix="")


def _finite(values):
    if not all(isfinite(x) for x in values):
        raise ValueError("All inputs must be finite")


def _returns(returns, benchmark):
    _finite(returns)
    _finite([benchmark])
    if len(returns) < 2:
        raise ValueError("At least two returns are required")


@router.command(methods=["POST"])
def deflated_sharpe_ratio(
    returns: list[float], num_trials: int, variance_of_trial_sr: float
) -> OBBject[list[dict]]:
    """Deflate a strategy's Sharpe ratio using the trial count and Sharpe variance."""
    _returns(returns, variance_of_trial_sr)
    if num_trials < 1 or variance_of_trial_sr < 0:
        raise ValueError("Expected positive trial count and nonnegative variance")
    score = _native.deflated_sharpe_ratio(returns, num_trials, variance_of_trial_sr)
    return OBBject(results=[{"deflated_sharpe_ratio": score}])


@router.command(methods=["POST"])
def probabilistic_sharpe_ratio(
    returns: list[float], benchmark_sr: float = 0.0
) -> OBBject[list[dict]]:
    """Estimate the probability of beating the benchmark Sharpe ratio."""
    _returns(returns, benchmark_sr)
    score = _native.probabilistic_sharpe_ratio(returns, benchmark_sr)
    return OBBject(results=[{"probabilistic_sharpe_ratio": score}])


@router.command(methods=["POST"])
def min_track_record_length(
    returns: list[float], benchmark_sr: float = 0.0, confidence: float = 0.95
) -> OBBject[list[dict]]:
    """Return the minimum record length, or null if unavailable."""
    _returns(returns, benchmark_sr)
    if not 0 < confidence < 1:
        raise ValueError("Confidence must lie between zero and one")
    length = _native.min_track_record_length(returns, benchmark_sr, confidence)
    return OBBject(results=[{"min_track_record_length": length}])


@router.command(methods=["POST"])
def pbo_cscv(matrix: list[list[float]], n_splits: int) -> OBBject[list[dict]]:
    """Estimate overfitting from a matrix of strategies by observation."""
    # CSCV enumerates every half-split. Bound work before allocating combinations.
    if n_splits > 16:
        raise ValueError("OpenBB supports at most 16 splits")
    for row in matrix:
        _finite(row)
    result = _native.pbo_cscv(matrix, n_splits)
    return OBBject(
        results=[
            {
                "pbo": result.pbo,
                "n_combinations": result.n_combinations,
                "logits": result.logits,
            }
        ]
    )


def _check_pvalues(pvalues):
    if not all(0 <= p <= 1 for p in pvalues):
        raise ValueError("Expected a list of p-values between zero and one")


def _rows(pvalues, adjusted):
    return [{"pvalue": p, "adjusted": a} for p, a in zip(pvalues, adjusted)]


@router.command(methods=["POST"])
def holm_adjust(pvalues: list[float]) -> OBBject[list[dict]]:
    """Return Holm-adjusted p-values in input order."""
    _check_pvalues(pvalues)
    return OBBject(results=_rows(pvalues, _native.holm_adjust(pvalues)))


@router.command(methods=["POST"])
def bhy_adjust(pvalues: list[float]) -> OBBject[list[dict]]:
    """Return Benjamini-Hochberg-Yekutieli adjustments in input order."""
    _check_pvalues(pvalues)
    return OBBject(results=_rows(pvalues, _native.bhy_adjust(pvalues)))
