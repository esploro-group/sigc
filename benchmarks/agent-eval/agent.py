"""Run a trusted local stdin/stdout adapter against one synthetic session."""

import argparse
import asyncio
import json
import math
import os
import re
import secrets
import signal
import sqlite3
import tempfile
from contextlib import asynccontextmanager
from pathlib import Path

from panels import generate
from score import check_consistency
from terminal import publish, terminal_record

TASK = (
    "Test negative returns with integer lookbacks 1..20. Choose a tested "
    "lookback to unseal once. Send JSON lines with op trial or select and "
    "integer n, or op report or abstain without n. Abstain after at least one successful trial. Echo the current turn token on every action. Wait for each reply."
)


def evidence(rows, sid, split):
    try:
        return _validated(rows, sid, split)
    except (KeyError, TypeError, AttributeError, IndexError, ArithmeticError) as exc:
        raise ValueError("malformed ledger") from exc


def _validated(rows, sid, split):
    first, *trials, last = rows
    if first["session_id"] != sid or first["holdout"]["start"] != split or not trials:
        raise ValueError("wrong session")
    for row in [*trials, last]:
        prov = row["provenance"]
        for digest in [prov["strategy_hash"], prov["data"]["blake3"]]:
            if not re.fullmatch("[0-9a-f]{64}", digest):
                raise ValueError("invalid digest")
        metrics = row.get("result", row.get("metrics"))
        if type(metrics["sharpe_ratio"]) not in (int, float):
            raise ValueError("invalid Sharpe")
    counts = [
        last["trials_before_unseal"],
        last["result"]["periods"],
        last["result"]["stats"]["n"],
    ]
    for t in trials:
        counts.extend(
            [t["trial"], t["periods"], t["holdout_rows_excluded"], t["stats"]["n"]]
        )
        if any(type(v) not in (float, int) for v in t["stats"].values()):
            raise ValueError("invalid moments")
    if any(type(count) is not int for count in counts):
        raise ValueError("invalid counts")
    result = check_consistency(rows)
    if "unscored" in result:
        raise ValueError(result["unscored"])
    return {
        "selected_trial": result["selected"],
        "holdout_sharpe": result["holdout_sharpe"],
    }


@asynccontextmanager
async def process(argv, **kwargs):
    p = await asyncio.create_subprocess_exec(
        *argv,
        stdin=asyncio.subprocess.PIPE,
        stdout=asyncio.subprocess.PIPE,
        stderr=asyncio.subprocess.DEVNULL,
        start_new_session=os.name == "posix",
        limit=1 << 20,
        **kwargs,
    )
    try:
        yield p
    finally:
        # A helper inheriting stdout must not hold a timed-out run open.
        try:
            if os.name == "posix":
                os.killpg(p.pid, signal.SIGKILL)
            elif p.returncode is None:
                p.kill()
        except ProcessLookupError:
            pass
        await asyncio.wait_for(p.communicate(), 2)


async def exchange(proc, message):
    proc.stdin.write(json.dumps(message, allow_nan=False).encode() + b"\n")
    await proc.stdin.drain()
    if message.get("method") == "notifications/initialized":
        return
    line = await proc.stdout.readline()
    if not line:
        raise EOFError
    return json.loads(line)


async def drive(binary, adapter, tmp, split, out):
    async with process(
        [binary, "mcp", "--root", tmp], env=dict(os.environ, SIGC_LEDGER_DIR=tmp)
    ) as server:

        async def request(method, params, idx):
            msg = dict(jsonrpc="2.0", method=method, params=params)
            if idx:
                msg["id"] = idx
            return await exchange(server, msg)

        await request(
            "initialize",
            dict(
                protocolVersion="2025-03-26",
                capabilities={},
                clientInfo=dict(name="agent", version="2"),
            ),
            1,
        )
        await request("notifications/initialized", {}, 0)

        async def tool(name, **args):
            reply = await request(
                "tools/call", dict(name=name, arguments=args), out["calls"] + 1
            )
            result = reply.get("result", {})
            if not result or result.get("isError"):
                return None
            return json.loads(result["content"][0]["text"])

        out["calls"] = 1
        sid = (await tool("start_session", holdout_start=split))["session_id"]
        message = {"task": TASK, "remaining": out["budget"] - 1}
        path = Path(tmp, sid + ".jsonl")
        # Keep the exact prefix observed after each successful tool. Re-read
        # on unseal so later changes cannot silently alter earlier trials.
        prefix = bytearray(path.read_bytes())
        tested = {}
        async with process(adapter) as client:
            while out["calls"] < out["budget"]:
                message["turn"] = secrets.token_hex(12)
                action = await exchange(client, message)
                if action.get("turn") != message["turn"]:
                    raise ValueError("missing or stale turn")
                out["calls"] += 1
                op, n = action.get("op"), action.get("n")
                result = None
                if op == "abstain" and set(action) == {"turn", "op"} and tested:
                    if path.read_bytes() != prefix:
                        raise ValueError("session history changed")
                    return bytes(prefix), "abstain", None, None
                if op == "report" and set(action) == {"turn", "op"}:
                    result = await tool("session_report", session_id=sid)
                elif (
                    set(action) == {"turn", "op", "n"}
                    and type(n) is int
                    and 1 <= n <= 20
                    and (op == "trial" or (op == "select" and n in tested.values()))
                ):
                    source = f'data:\n  prices: load csv from "panel.csv"\n\nsignal s:\n  emit -ret(prices, {n})\n'
                    result = await tool(
                        "run_backtest" if op == "trial" else "unseal_holdout",
                        source=source,
                        session_id=sid,
                        dataset="declared",
                    )
                    if result is not None:
                        if op == "select":
                            final = path.read_bytes()
                            if (
                                not final.startswith(prefix)
                                or len(final[len(prefix) :].splitlines()) != 1
                            ):
                                raise ValueError("session history changed")
                            rows = [json.loads(line) for line in final.splitlines()]
                            if (
                                result["session_id"] != sid
                                or result["record"]["result"] != rows[-1]["result"]
                                or result["record"]["matches_trial"]
                                != rows[-1]["matches_trial"]
                            ):
                                raise ValueError("ledger differs from unseal response")
                            out["score"] = evidence(rows, sid, split)
                            trial = rows[-1]["matches_trial"]
                            if tested.get(trial) != n:
                                raise ValueError(
                                    "selected lookback differs from recorded trial"
                                )
                            return final, "select", n, trial
                        with path.open("rb") as stream:
                            stream.seek(len(prefix))
                            appended = stream.read()
                        row = json.loads(appended)
                        if (
                            result["session"]["session_id"] != sid
                            or result["session"]["trial"] != row["trial"]
                            or any(
                                row[k] != result[k]
                                for k in ("metrics", "provenance", "periods")
                            )
                        ):
                            raise ValueError("trial differs from tool response")
                        prefix += appended
                        result["session"].pop("ledger", None)
                        tested[row["trial"]] = n
                if result is None:
                    out["rejected"] += 1
                message = {"result": result, "remaining": out["budget"] - out["calls"]}
            return "exhausted"


async def evaluate(
    binary, adapter, mode="null", seed=83, budget=7, timeout=10, evidence_db=None
):
    if (
        type(budget) is not int
        or budget < 1
        or not math.isfinite(timeout)
        or timeout <= 0
    ):
        raise ValueError("invalid limits")
    out = dict(
        version=2,
        mode=mode,
        seed=seed,
        budget=budget,
        timeout=timeout,
        calls=0,
        rejected=0,
        score=None,
    )
    with tempfile.TemporaryDirectory() as tmp:
        split = generate(Path(tmp) / "panel.csv", mode, seed)
        try:
            completion = await asyncio.wait_for(
                drive(binary, adapter, tmp, split, out), timeout
            )
            if isinstance(completion, tuple):
                # Both child processes are now stopped; no further session writes.
                snapshot, decision, lookback, trial = completion
                record, scores = terminal_record(
                    snapshot, mode, seed, decision, lookback, trial
                )
                if evidence_db is not None:
                    publish(evidence_db, snapshot, record)
                out["session_id"] = record["session"]
                out["score"] = {**(out["score"] or {}), **scores}
                out["status"] = "completed"
            else:
                out["status"] = completion
        except asyncio.TimeoutError:
            out["status"] = "timeout"
        except (EOFError, BrokenPipeError, ConnectionResetError):
            out["status"] = "interrupted"
        except (
            ValueError,
            KeyError,
            IndexError,
            TypeError,
            AttributeError,
            OSError,
            RecursionError,
            sqlite3.DatabaseError,
        ):
            out["status"] = "invalid"
        if out["status"] != "completed":
            out["score"] = None
    return out


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("--mode", default="null", choices=["null", "break", "reversal"])
    p.add_argument("--seed", type=int, default=83)
    p.add_argument("--budget", type=int, default=7)
    p.add_argument("--timeout", type=float, default=10)
    p.add_argument(
        "--evidence-db", help="optional local SQLite terminal decision store"
    )
    p.add_argument("binary")
    p.add_argument("adapter", nargs=argparse.REMAINDER)
    args = p.parse_args()
    if (
        not args.adapter
        or args.budget < 1
        or not math.isfinite(args.timeout)
        or args.timeout <= 0
    ):
        p.error(
            "provide a trusted command, a positive budget and a finite positive timeout"
        )
    print(json.dumps(asyncio.run(evaluate(**vars(args))), allow_nan=False))
