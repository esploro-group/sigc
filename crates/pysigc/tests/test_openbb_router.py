"""Integration checks against the installed optional OpenBB extension."""

from math import log

import pysigc
import pytest

pytest.importorskip("openbb_core")
from fastapi import FastAPI
from openbb_core.app.model.obbject import OBBject
from openbb_core.app.router import RouterLoader
from pysigc import openbb_router as commands

RETURNS = [0.008, -0.007, 0.005, 0, -0.005, 0.002, 0.004, -0.003] * 10
P = [0.01, 0.04, 0.03, 0.005]


def test_discovery():
    app = FastAPI()
    app.include_router(RouterLoader.from_extensions().api_router)
    paths = app.openapi()["paths"]
    for name in (
        "probabilistic_sharpe_ratio",
        "deflated_sharpe_ratio",
        "min_track_record_length",
        "pbo_cscv",
        "holm_adjust",
        "bhy_adjust",
    ):
        assert "post" in paths[f"/sigc/{name}"]


@pytest.mark.parametrize(
    "name, args, expected",
    [
        ("probabilistic_sharpe_ratio", (0.0,), 0.8178996),
        ("probabilistic_sharpe_ratio", (0.1,), 0.5091651),
        ("deflated_sharpe_ratio", (10, 0.01), 0.3137647),
        ("deflated_sharpe_ratio", (100, 0.01), 0.0916421),
        ("min_track_record_length", (0.0, 0.95), 260.59367),
        ("min_track_record_length", (0.0, 0.99), 520.26482),
    ],
)
def test_scores(name, args, expected):
    response = getattr(commands, name)(RETURNS, *args)
    assert isinstance(response, OBBject)
    value = response.results[0][name]
    assert value == getattr(pysigc, name)(RETURNS, *args)
    assert value == pytest.approx(expected, abs=1e-4)


def test_unavailable_length():
    assert commands.min_track_record_length(RETURNS, 1.0).results == [
        {"min_track_record_length": None}
    ]


@pytest.mark.parametrize(
    "name, expected",
    [
        ("holm_adjust", [0.03, 0.06, 0.06, 0.02]),
        ("bhy_adjust", [0.0416667, 0.0833333, 0.0833333, 0.0416667]),
    ],
)
def test_preserve_order(name, expected):
    rows = getattr(commands, name)(P).results
    assert [r["pvalue"] for r in rows] == P
    adjusted = [r["adjusted"] for r in rows]
    assert adjusted == getattr(pysigc, name)(P)
    assert adjusted == pytest.approx(expected, abs=1e-7)


@pytest.mark.parametrize(
    "matrix, splits",
    [
        ([[1, 2], [1]], 2),
        ([[1, 2], [3, 4]], 3),
        ([[1, 2], [3, 4]], 4),
    ],
)
def test_matrix_errors(matrix, splits):
    with pytest.raises(RuntimeError):
        commands.pbo_cscv(matrix, splits)


def test_pbo_all_six_half_splits():
    matrix = [
        [0.003, 0.001, -0.002, 0.004, 0.001, -0.001, 0.002, -0.003],
        [0.001, 0.002, 0.004, -0.001, -0.003, 0.001, 0.002, 0.005],
        [-0.002, 0.005, 0.001, 0.001, 0.004, 0.002, -0.004, 0.001],
    ]
    row = commands.pbo_cscv(matrix, 4).results[0]
    # Four of the six in-sample winners finish last out of sample.
    assert row["pbo"] == pytest.approx(2 / 3)
    assert row["n_combinations"] == 6
    h = log(5)
    assert row["logits"] == pytest.approx([h, -h, -h, -h, -h, h])


@pytest.mark.parametrize("fn", [commands.holm_adjust, commands.bhy_adjust])
def test_adjustment_boundaries(fn):
    assert fn([]).results == []
    for bad in (float("nan"), -0.1, 1.1, float("inf")):
        with pytest.raises(ValueError):
            fn([0.2, bad])


@pytest.mark.parametrize("returns", [[], [0.1], [0.1, float("nan")]])
def test_invalid_returns(returns):
    with pytest.raises(ValueError):
        commands.probabilistic_sharpe_ratio(returns)


def test_limit_combinations():
    with pytest.raises(ValueError, match="16"):
        commands.pbo_cscv([[1.0] * 18] * 2, 18)


def test_generated_client():
    from openbb import obb

    result = obb.sigc.holm_adjust(pvalues=P)
    assert [row["adjusted"] for row in result.results] == pytest.approx(
        [0.03, 0.06, 0.06, 0.02]
    )
