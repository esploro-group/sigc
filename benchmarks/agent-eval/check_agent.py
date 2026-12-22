"""Run with python check_agent.py /path/to/sigc."""

import asyncio
import sys
import os
import time
from unittest.mock import patch
from panels import generate
from pathlib import Path

from agent import evaluate


async def check():
    previous = None
    for case, status, budget, mode in [
        ("normal", "completed", 4, "null"),
        ("normal", "completed", 4, "null"),
        ("retry", "completed", 5, "null"),
        ("retry", "exhausted", 4, "null"),
        ("double", "invalid", 7, "null"),
        ("report", "completed", 5, "null"),
        ("normal", "exhausted", 1, "null"),
        ("stop", "interrupted", 7, "null"),
        ("oversize", "invalid", 7, "null"),
        ("bad", "invalid", 7, "null"),
        ("wait", "timeout", 7, "null"),
        *([("helper", "timeout", 7, "null")] if os.name == "posix" else []),
        ("normal", "completed", 4, "reversal"),
        ("normal", "completed", 4, "break"),
    ]:
        started = time.monotonic()
        result = await evaluate(
            sys.argv[1],
            [sys.executable, str(Path(__file__).with_name("stub.py")), case],
            budget=budget,
            timeout=1 if status == "timeout" else 10,
            mode=mode,
        )
        if case == "helper":
            assert time.monotonic() - started < 8
        print(case, result["status"], result["calls"], flush=True)
        assert result["status"] == status
        assert result["calls"] <= budget
        assert result["rejected"] == int(case == "retry")
        if case == "double":
            assert result["calls"] == 2
        if status == "completed":
            assert result["score"]["selected_trial"] == 1
            if mode == "null":
                if previous:
                    assert previous == result["score"]
                previous = result["score"]
        else:
            assert result["score"] is None

    # A later edit to a recorded trial must invalidate the run.
    read = Path.read_bytes

    def changed(path):
        data = read(path)
        if path.suffix == ".jsonl" and b"holdout_unsealed" in data:
            return data.replace(b'"trial":1', b'"trial": 1', 1)
        return data

    with patch.object(Path, "read_bytes", changed):
        r = await evaluate(
            sys.argv[1],
            [sys.executable, str(Path(__file__).with_name("stub.py")), "normal"],
        )
        assert r["status"] == "invalid" and r["score"] is None
        print("edited history rejected")

    # Exercise a genuine MCP rejection, not just a refused selection.
    def missing(path, mode, seed):
        split = generate(path, mode, seed)
        path.unlink()
        return split

    with patch("agent.generate", missing):
        r = await evaluate(
            sys.argv[1],
            [sys.executable, str(Path(__file__).with_name("stub.py")), "normal"],
            budget=2,
        )
        assert (r["status"], r["calls"], r["rejected"], r["score"]) == (
            "exhausted",
            2,
            1,
            None,
        )
        print("missing panel rejection charged")


if __name__ == "__main__":
    asyncio.run(check())
