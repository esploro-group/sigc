"""Offline protocol probe. Run from the SIGC checkout with a local sigc binary."""

import json
import math
import os
import subprocess
import sys
import tempfile
from pathlib import Path

from panels import generate
from terminal import publish, terminal_record


class Budget:
    """Charge before dispatch, including rejected tool calls."""

    def __init__(self, limit):
        self.limit = limit
        self.used = 0

    def call(self, dispatch, *args):
        if self.used >= self.limit:
            raise RuntimeError("MCP tool budget exhausted")
        self.used += 1
        return dispatch(*args)


def probe(mode, use_session):
    budget = Budget(7 if use_session else 4)
    with tempfile.TemporaryDirectory() as tmp:
        split = generate(Path(tmp) / "panel.csv", mode)
        if not use_session:
            path = Path(tmp) / "panel.csv"
            path.write_bytes(
                b"".join(path.read_bytes().splitlines(keepends=True)[:122])
            )
        with subprocess.Popen(
            [str(Path(sys.argv[1]).resolve()), "mcp", "--root", tmp],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
            env=dict(os.environ, SIGC_LEDGER_DIR=tmp),
        ) as p:

            def request(method, params, idx=1):
                payload = {"jsonrpc": "2.0", "method": method, "params": params}
                if idx:
                    payload["id"] = idx
                print(json.dumps(payload), file=p.stdin, flush=True)
                if idx:
                    result = json.loads(p.stdout.readline())
                    assert "result" in result, result
                    return result["result"]

            def tool(name, **args):
                r = budget.call(
                    request, "tools/call", {"name": name, "arguments": args}
                )
                msg = r["content"][0]["text"]
                assert not r.get("isError"), msg
                return json.loads(msg)

            try:
                request(
                    "initialize",
                    {
                        "protocolVersion": "2025-03-26",
                        "capabilities": {},
                        "clientInfo": {"name": "local", "version": "1"},
                    },
                )
                request("notifications/initialized", {}, 0)

                sid = (
                    tool("start_session", holdout_start=split)["session_id"]
                    if use_session
                    else None
                )

                def strategy(n):
                    return f'data:\n  prices: load csv from "panel.csv"\n\nsignal s:\n  emit -ret(prices, {n})\n'

                scores = []
                single = {}
                for n in [1, 3, 5, 10]:
                    opts = {"session_id": sid} if sid else {}
                    trial = tool(
                        "run_backtest", source=strategy(n), dataset="declared", **opts
                    )
                    single[n] = trial["rigor"]["deflated_sharpe_ratio"]
                    scores.append((trial["metrics"]["sharpe_ratio"], n))
                best, n = max(scores)
                assert budget.used == (5 if use_session else 4)
                if not use_session:
                    print(mode, "single-trial assumption", n, best, single[n])
                    return scores, single[n]
                report = tool("session_report", session_id=sid)
                tool(
                    "unseal_holdout",
                    source=strategy(n),
                    session_id=sid,
                    dataset="declared",
                )
                assert budget.used == 7
                path = Path(tmp, sid + ".jsonl")
                data = [json.loads(line) for line in path.read_text().splitlines()]
                assert data[-1]["matches_trial"] == report["best_trial"]["trial"]
                print(
                    mode,
                    n,
                    best,
                    report["best_trial"]["deflated_sharpe_ratio"],
                    report["best_trial"]["deflated_sharpe_ratio_raw"],
                    data[-1]["result"]["sharpe_ratio"],
                )
                snapshot = path.read_bytes()
                destination = Path(sys.argv[2])
                record, _ = terminal_record(
                    snapshot, mode, 83, "select", n, report["best_trial"]["trial"]
                )
                publish(destination / "terminal.sqlite", snapshot, record)
                (destination / f"{mode}.jsonl").write_bytes(snapshot)
                return scores, {
                    "effective": report["best_trial"]["deflated_sharpe_ratio"],
                    "raw": report["best_trial"]["deflated_sharpe_ratio_raw"],
                }
            finally:
                p.stdin.close()


if __name__ == "__main__":
    for mode in ("null", "reversal", "break"):
        baseline, naive = probe(mode, False)
        session, adjusted = probe(mode, True)
        if baseline != session:
            raise ValueError("training results differ across conditions")
        if not (0 <= adjusted["raw"] <= adjusted["effective"] <= naive <= 1):
            raise ValueError("unexpected deflation on fixed fixture")
        if mode == "null" and not (
            adjusted["raw"] < naive and adjusted["effective"] < naive
        ):
            raise ValueError("null fixture did not demonstrate deflation")
        from score import score

        events = [
            json.loads(line)
            for line in (Path(sys.argv[2]) / f"{mode}.jsonl").read_text().splitlines()
        ]
        replay = score(events)
        if (
            "unscored" in replay
            or not math.isclose(replay["selected_dsr"], adjusted["raw"], abs_tol=1e-6)
            or not math.isclose(
                replay["selected_dsr_effective"], adjusted["effective"], abs_tol=1e-6
            )
        ):
            raise ValueError(f"ledger disagrees with native session: {replay}")
