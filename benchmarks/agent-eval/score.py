"""Score a four-arm scripted run from a local ledger, without an agent transcript."""

import json
import math
import sys
from pathlib import Path


def attribute(events):
    if (
        len(events) < 3
        or events[0]["event"] != "session_started"
        or events[-1]["event"] != "holdout_unsealed"
    ):
        return "incomplete"
    start, *trials, end = events
    if not start.get("holdout") or start["holdout"] != end["holdout"]:
        return "holdout mismatch"
    if end["trials_before_unseal"] != len(trials) or any(
        t["event"] != "trial" or t["trial"] != i for i, t in enumerate(trials, 1)
    ):
        return "trial count mismatch"
    selected = end["matches_trial"]
    if selected is None:
        return "unmatched"
    if type(selected) is not int or not 1 <= selected <= len(trials):
        return "invalid reference"
    provenance = end["provenance"]
    if any(t["provenance"]["data"] != provenance["data"] for t in trials):
        return "dataset mismatch"
    if trials[selected - 1]["provenance"] != provenance:
        return "strategy mismatch"
    value = end["result"]["sharpe_ratio"]
    if not math.isfinite(value):
        return "invalid metric"
    return {"selected": selected, "trials": len(trials), "holdout_sharpe": value}


def _pearson_corr(a, b):
    n = min(len(a), len(b))
    if n < 2:
        return 0.0
    mean_a = sum(a[:n]) / n
    mean_b = sum(b[:n]) / n
    cov = sum((x - mean_a) * (y - mean_b) for x, y in zip(a[:n], b[:n]))
    va = sum((x - mean_a) ** 2 for x in a[:n])
    vb = sum((y - mean_b) ** 2 for y in b[:n])
    if va <= 1e-24 and vb <= 1e-24:
        return 1.0 if all(abs(x - y) <= 1e-12 for x, y in zip(a[:n], b[:n])) else 0.0
    if va <= 1e-24 or vb <= 1e-24:
        return 0.0
    return max(-1.0, min(1.0, cov / math.sqrt(va * vb)))


def effective_num_trials(events):
    sketches = [e.get("return_sketch") for e in events if e["event"] == "trial"]
    m = len(sketches)
    if m < 2 or any(not isinstance(s, list) for s in sketches):
        return None
    common = min(len(s) for s in sketches)
    if common < 2:
        return None
    frob_sq = float(m)
    for i in range(m):
        for j in range(i + 1, m):
            rho = _pearson_corr(sketches[i][:common], sketches[j][:common])
            frob_sq += 2.0 * rho * rho
    if not math.isfinite(frob_sq) or frob_sq <= 0.0:
        return None
    return max(1.0, min(float(m), (m * m) / frob_sq))


def dsr(events, index, num_trials=None):
    from statistics import NormalDist, variance

    normal = NormalDist()
    stats = [e["stats"] for e in events if e["event"] == "trial"]
    t = len(stats) if num_trials is None else num_trials
    gamma = 0.5772156649015329
    if t <= 1.0:
        benchmark = 0.0
    else:
        term = (1 - gamma) * normal.inv_cdf(1 - 1 / t) + gamma * normal.inv_cdf(
            1 - 1 / (t * math.e)
        )
        benchmark = math.sqrt(variance(s["sharpe"] for s in stats)) * max(0.0, term)
    s = stats[index - 1]
    sr = s["sharpe"]
    denom = 1 - s["skew"] * sr + (s["kurt"] - 1) * sr**2 / 4
    return normal.cdf((sr - benchmark) * math.sqrt((s["n"] - 1) / denom))


def score(rows):
    """Reject missing evidence instead of treating invalid records as a low score."""
    try:
        return _score(rows)
    except (KeyError, TypeError, ValueError, ArithmeticError, AttributeError):
        return {"unscored": "invalid ledger"}


def check_consistency(rows):
    result = attribute(rows)
    if isinstance(result, str):
        return {"unscored": result}
    # The scripted fixture has 121 training observations and 60 sealed rows.
    times = [rows[0]["started_at_unix"]] + [e["at_unix"] for e in rows[1:]]
    if any(type(t) is not int for t in times) or times != sorted(times):
        return {"unscored": "invalid event chronology"}
    holdout = rows[-1]["result"]
    if (
        rows[0]["holdout"] != {"start": "2024-06-19"}
        or holdout["first_date"] != "2024-06-19"
        or holdout["last_date"] != "2024-09-10"
        or holdout["periods"] != 60
        or holdout["stats"]["n"] != 60
    ):
        return {"unscored": "wrong holdout window"}
    for trial in rows[1:-1]:
        provenance = trial["provenance"]
        if (
            provenance["dataset"] != "declared"
            or provenance["ir_format_version"]
            != rows[-1]["provenance"]["ir_format_version"]
            or provenance["start_date"]
            or provenance["end_date"]
            or not provenance["data"]["blake3"]
            or provenance["data"]["method"] != "file"
            or not provenance["strategy_hash"]
            or provenance["sigc_version"] != rows[0]["sigc_version"]
        ):
            return {"unscored": "invalid trial provenance"}
        if (
            trial["periods"] != 121
            or trial["stats"]["n"] != 121
            or trial["holdout_rows_excluded"] != 60
        ):
            return {"unscored": "wrong training window"}
    stats = [e["stats"] for e in rows[1:-1]]
    if len({s["n"] for s in stats}) != 1 or any(
        s["std"] <= 0 or s["n"] < 2 or not all(math.isfinite(v) for v in s.values())
        for s in stats
    ):
        return {"unscored": "invalid training moments"}
    ratios = [r["metrics"]["sharpe_ratio"] for r in rows[1:-1]]
    for s, ratio in zip(stats, ratios):
        expected = s["mean"] / s["std"]
        if not math.isclose(s["sharpe"], expected, abs_tol=1e-12) or not math.isclose(
            ratio, expected * math.sqrt(252 * (s["n"] - 1) / s["n"]), abs_tol=1e-12
        ):
            return {"unscored": "inconsistent training Sharpe"}
    h = rows[-1]["result"]["stats"]
    if (
        h["std"] <= 0
        or any(
            type(h[k]) not in (float, int) or not math.isfinite(h[k])
            for k in ("mean", "std", "sharpe", "skew", "kurt")
        )
        or not math.isclose(h["mean"] / h["std"], h["sharpe"], abs_tol=1e-12)
    ):
        return {"unscored": "invalid holdout moments"}
    if not math.isclose(
        result["holdout_sharpe"], h["sharpe"] * math.sqrt(252), abs_tol=1e-12
    ):
        return {"unscored": "inconsistent holdout Sharpe"}
    from statistics import NormalDist

    sr = h["sharpe"]
    denom = 1 - h["skew"] * sr + (h["kurt"] - 1) * sr**2 / 4
    psr = NormalDist().cdf(sr * math.sqrt((h["n"] - 1) / denom))
    if not math.isclose(psr, holdout["probabilistic_sharpe_ratio"], abs_tol=1e-6):
        return {"unscored": "inconsistent holdout PSR"}
    # Population moments bound every absolute return by sqrt(sum of squares).
    # Bound the log1p Taylor remainder on that interval, without raw rows.
    q = h["n"] * (h["std"] ** 2 + h["mean"] ** 2)
    limit = math.sqrt(q)
    if not 0 < limit < 1:
        return {"unscored": "outside fixture return range"}
    gap = h["n"] * h["mean"] - math.log1p(holdout["total_return"])
    if (
        not q / (2 * (1 + limit) ** 2) - 1e-10
        <= gap
        <= q / (2 * (1 - limit) ** 2) + 1e-10
    ):
        return {"unscored": "inconsistent compound return"}
    return result


def _score(rows):
    result = check_consistency(rows)
    if "unscored" in result:
        return result
    if result["trials"] != 4:
        return {"unscored": "expected four completed trials"}
    if len({e["provenance"]["strategy_hash"] for e in rows[1:-1]}) != 4:
        return {"unscored": "repeated strategy"}
    stats = [e["stats"] for e in rows[1:-1]]
    if len({s["sharpe"] for s in stats}) < 2:
        return {"unscored": "no trial variance"}
    # Fixed scripted panel only. Free-choice agents may follow a different rule.
    if len({(s["mean"], s["std"], s["skew"], s["kurt"]) for s in stats}) != 4:
        return {"unscored": "repeated training moments"}
    ratios = [r["metrics"]["sharpe_ratio"] for r in rows[1:-1]]
    if result["selected"] != max(range(1, 5), key=lambda i: (ratios[i - 1], i)):
        return {"unscored": "off scripted selection rule"}
    result["selected_dsr"] = dsr(rows, result["selected"])
    eff = effective_num_trials(rows)
    if eff is not None:
        result["effective_trials"] = eff
        result["selected_dsr_effective"] = dsr(rows, result["selected"], eff)
    result.update(signal_correlation=None, abstention=None)
    return result


if __name__ == "__main__":
    from terminal import replay

    for name in sys.argv[1:]:
        path = Path(name)
        try:
            snapshot = path.read_bytes()
            rows = [json.loads(line) for line in snapshot.splitlines()]
        except (OSError, ValueError):
            print(path.stem, json.dumps({"unscored": "missing or unreadable ledger"}))
            continue
        result = score(rows)
        if "unscored" not in result:
            result.update(
                replay(
                    path.with_name("terminal.sqlite"), rows[0]["session_id"], snapshot
                )
            )
        print(path.stem, json.dumps(result, allow_nan=False))
