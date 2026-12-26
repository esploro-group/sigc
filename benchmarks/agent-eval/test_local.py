import json
import subprocess
import sys
import tempfile
from copy import deepcopy
from pathlib import Path

from panels import generate
from run import Budget
from score import score


def check(folder):
    # A native ledger without the companion database retains only its old metrics.
    with tempfile.TemporaryDirectory() as directory:
        legacy = Path(directory) / "legacy.jsonl"
        raw = (folder / "reversal.jsonl").read_bytes()
        legacy.write_bytes(raw)
        line = subprocess.check_output(
            [sys.executable, str(Path(__file__).with_name("score.py")), str(legacy)],
            text=True,
        )
        report = json.loads(line.split(" ", 1)[1])
        assert report["trials"] == 4
        assert report["abstention"] is None and report["signal_correlation"] is None
        assert legacy.read_bytes() == raw
        assert not legacy.with_name("terminal.sqlite").exists()
    budget = Budget(1)
    calls = []

    def reject():
        calls.append(1)
        raise ValueError("invalid strategy")

    try:
        budget.call(reject)
    except ValueError:
        pass
    try:
        budget.call(calls.append, 2)
    except RuntimeError:
        pass
    else:
        raise AssertionError("budget overrun")
    assert calls == [1] and budget.used == 1
    with tempfile.TemporaryDirectory() as tmp:
        series = []
        for mode in ("null", "reversal", "break"):
            path = Path(tmp) / "panel.csv"
            generate(path, mode)
            original = path.read_bytes()
            generate(path, mode)
            assert path.read_bytes() == original
            series.append(original.splitlines())
            events = [
                json.loads(line)
                for line in (folder / f"{mode}.jsonl").read_text().splitlines()
            ]
            scored = score(events)
            assert scored["trials"] == 4 and 0 <= scored["selected_dsr"] <= 1
            assert scored["signal_correlation"] is None and scored["abstention"] is None
            assert "unscored" in score(events[:-1])
            assert "unscored" in score(events[:1] + events[2:])
            for row, field, key, value in [
                (-1, "result", "first_date", "2024-06-18"),
                (-1, "result", "last_date", "2024-09-11"),
                (-1, "result", "periods", 59),
                (1, "stats", "n", 120),
                (1, "provenance", "dataset", "sample"),
                (1, "provenance", "start_date", "2024-02-01"),
                (1, "provenance", "data", {"method": "file", "blake3": "other"}),
            ]:
                bad = deepcopy(events)
                bad[row][field][key] = value
                assert "unscored" in score(bad)
            for key, val in [("holdout_rows_excluded", 0), ("periods", 122)]:
                bad = deepcopy(events)
                bad[1][key] = val
                assert "unscored" in score(bad)
            bad = deepcopy(events)
            del bad[-1]["result"]["stats"]
            assert "unscored" in score(bad)
            bad = deepcopy(events)
            bad[-1]["at_unix"] = bad[0]["started_at_unix"] - 1
            assert "unscored" in score(bad)
            for end in ["2024-06-17", "2024-09-01"]:
                bad = deepcopy(events)
                bad[0]["holdout"]["end"] = bad[-1]["holdout"]["end"] = end
                assert "unscored" in score(bad)
            bad = deepcopy(events)
            for trial in bad[1:-1]:
                trial["holdout_rows_excluded"] = 0
            assert "unscored" in score(bad)
            bad = deepcopy(events)
            bad[1]["provenance"]["ir_format_version"] += 1
            assert "unscored" in score(bad)
            # A valid recorded alternative is still not the scripted winner.
            wrong = 1 if scored["selected"] != 1 else 2
            bad = deepcopy(events)
            bad[-1]["matches_trial"] = wrong
            bad[-1]["provenance"] = deepcopy(bad[wrong]["provenance"])
            assert "unscored" in score(bad)
            bad = deepcopy(events)
            bad[wrong]["provenance"] = deepcopy(bad[scored["selected"]]["provenance"])
            assert "unscored" in score(bad)
            bad = deepcopy(events)
            winner = scored["selected"]
            bad[wrong]["stats"] = deepcopy(bad[winner]["stats"])
            bad[wrong]["metrics"] = deepcopy(bad[winner]["metrics"])
            assert "repeated training moments" == score(bad)["unscored"]
            bad = deepcopy(events)
            bad[wrong]["stats"]["sharpe"] += 0.5
            assert "unscored" in score(bad)
            bad = deepcopy(events)
            bad[wrong]["metrics"]["sharpe_ratio"] = float("inf")
            assert "unscored" in score(bad)
            bad = deepcopy(events)
            bad[-1]["result"]["sharpe_ratio"] += 1
            assert "unscored" in score(bad)
            for key, value in [
                ("mean", 1.0),
                ("std", 0),
                ("skew", float("nan")),
                ("std", -1.0),
                ("kurt", True),
            ]:
                bad = deepcopy(events)
                bad[-1]["result"]["stats"][key] = value
                assert "unscored" in score(bad)
            for field in ("probabilistic_sharpe_ratio", "total_return"):
                bad = deepcopy(events)
                bad[-1]["result"][field] += 0.25
                assert "unscored" in score(bad)
            events[-1]["matches_trial"] = None
            assert "unscored" in score(events)
        assert series[1][:122] == series[2][:122]
        assert series[1][122:] != series[2][122:]
        assert series[0][:7] == series[1][:7] and series[0][7] != series[1][7]
    print("Three deterministic panels, matched histories and 93 ledger controls passed")


if __name__ == "__main__":
    check(Path(sys.argv[1]))
