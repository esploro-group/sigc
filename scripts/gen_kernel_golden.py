"""Regenerate from the repository root (no Rust or market data needed).

uv run --no-project --with pandas==2.2.3 --with numpy==2.1.3 python scripts/gen_kernel_golden.py
"""
from pathlib import Path

import numpy as np
import pandas as pd

WINDOW = 5
OUTPUT = Path(__file__).resolve().parents[1] / "crates/sig_runtime/tests/fixtures/kernels_golden.csv"


def wilder(prices, window):
    changes = prices.diff().iloc[1:]
    gains = changes.clip(lower=0)
    losses = (-changes).clip(lower=0)

    def smooth(values):
        # Seed with the mean of the first window of *changes*.
        seeded = values.iloc[window - 1:].copy()
        seeded.iloc[0] = values.iloc[:window].mean()
        return seeded.ewm(alpha=1 / window, adjust=False).mean()

    up, down = smooth(gains), smooth(losses)
    total = up + down
    return (100 * up / total).where(total > 0, 0).reindex(prices.index, fill_value=50)


def moment(values, order):
    std = values.std(ddof=0)
    if std <= 1e-10:
        return 0.0
    return np.mean(((values - values.mean()) / std) ** order) - (3 if order == 4 else 0)


def reference(raw):
    # A blank input represents a Polars null. See the operators table for
    # per-kernel conventions. Keep the original series for rank and extrema.
    x = raw.fillna(0)
    roll = x.rolling(WINDOW, min_periods=1)
    observed = raw.rolling(WINDOW, min_periods=1)
    std = roll.std(ddof=0)
    size = pd.Series(np.arange(1, len(x) + 1)).clip(upper=WINDOW)
    rank = (observed.rank(method="min") - 1) / (size - 1).clip(lower=1)
    return pd.DataFrame({
        "input": raw,
        "rolling_mean": roll.mean(),
        "rolling_std": std,
        "rolling_sum": roll.sum(),
        "rolling_min": observed.min(),
        "rolling_max": observed.max(),
        "ema": x.ewm(span=WINDOW, adjust=False).mean(),
        "decay_linear": roll.apply(
            lambda v: np.average(v, weights=np.arange(1, len(v) + 1)), raw=True
        ),
        "rsi": wilder(x, WINDOW),
        "ts_zscore": ((x - roll.mean()) / std).where(std > 1e-10, 0),
        "ts_rank": rank.fillna(0),
        "ts_skew": roll.apply(moment, args=(3,), raw=True),
        "ts_kurt": roll.apply(moment, args=(4,), raw=True),
        "cumsum": x.cumsum(),
        "cumprod": raw.fillna(1).cumprod(),
        "cummax": raw.cummax().ffill(),
        "cummin": raw.cummin().ffill(),
    })


if __name__ == "__main__":
    if (pd.__version__, np.__version__) != ("2.2.3", "2.1.3"):
        raise SystemExit("Use pandas 2.2.3 and numpy 2.1.3 as specified above")
    series = pd.Series([
        2, 1, 3, 2, 4, 3, 1, 1, 1, 1,
        1, 1, -2, -1, -3, -2, -1, -1, -4, -2,
        1, 0.5, 2, 1, -1, 2, 0.5, 1, 3, -1,
        2, None, 1, -3, 3, 2, 1, -1, 1, 0.5,
        -1, 2, 2, 1, 1, 0.5, 2, 1, -1, 0.5,
        4, -1, 2, 1, 0.5, -2, 0, 2, -1, 3,
    ], dtype=float)
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    reference(series).to_csv(OUTPUT, index=False, float_format="%.12g", lineterminator="\n")
