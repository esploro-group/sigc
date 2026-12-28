"""Offline native runner, replay, crash and concurrent-close regression checks."""

import asyncio
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

from agent import evaluate
from terminal import publish, replay, terminal_record

UNSCORED = dict(abstention=None, signal_correlation=None)


async def check(binary, directory):
    store = directory / "terminal.sqlite"
    stub = Path(__file__).with_name("stub.py")

    async def run(case):
        return await evaluate(
            binary,
            [sys.executable, str(stub), case],
            mode="reversal",
            evidence_db=store,
        )

    assert (await run("stop"))["status"] == "interrupted" and not store.exists()
    assert replay(store, "legacy") == UNSCORED and not store.exists()
    abstain = await run("abstain")
    assert abstain["score"] == dict(abstention=True, signal_correlation=None)
    assert replay(store, abstain["session_id"]) == abstain["score"]
    select = await run("five")
    sid = select["session_id"]
    saved = replay(store, sid)
    assert saved["abstention"] is False
    assert abs(saved["signal_correlation"] - 0.360004) < 1e-6
    assert saved["signal_correlation"] == select["score"]["signal_correlation"]
    command = [sys.executable, str(stub.with_name("terminal.py")), str(store), sid]
    assert json.loads(subprocess.check_output(command)) == saved
    with sqlite3.connect(store) as db:
        data, raw = db.execute(
            "SELECT snapshot,record FROM terminal WHERE session=?", (sid,)
        ).fetchone()
    # Missing-field control using a synthetic record, not a historical release.
    legacy = directory / "legacy.sqlite"
    prior = json.loads(raw)
    del prior["decision"]
    with sqlite3.connect(legacy) as db:
        db.execute("CREATE TABLE terminal(session TEXT PRIMARY KEY, snapshot BLOB, record TEXT)")
        db.execute("INSERT INTO terminal VALUES(?,?,?)", (sid, data, json.dumps(prior)))
    original = legacy.read_bytes()
    assert replay(legacy, sid) == UNSCORED
    with sqlite3.connect(legacy) as db:
        assert db.execute("SELECT snapshot FROM terminal WHERE session=?", (sid,)).fetchone()[0] == data
    assert legacy.read_bytes() == original
    print("Missing-field record unchanged and unscored.")
    record = json.loads(raw)
    assert replay(store, sid, data[:-1]) == UNSCORED

    # A genuine abstention and a selection racing to close the same session.
    prefix = b"".join(data.splitlines(keepends=True)[:-1])
    alternative, _ = terminal_record(prefix, "reversal", 83, "abstain")
    race = directory / "race.sqlite"

    def close(pair):
        try:
            publish(race, *pair)
            return True
        except ValueError:
            return False

    with ThreadPoolExecutor(2) as pool:
        winners = list(pool.map(close, [(data, record), (prefix, alternative)]))
    assert winners.count(True) == 1
    winner = (data, record) if winners[0] else (prefix, alternative)
    publish(race, *winner)
    assert replay(race, sid) == (saved if winners[0] else abstain["score"])

    # A process exit between writing and committing must leave the previous close intact.
    crashed = subprocess.run(
        [
            sys.executable,
            "-c",
            "import sqlite3,sys,os; db=sqlite3.connect(sys.argv[1]); "
            "db.execute('DELETE FROM terminal'); os._exit(7)",
            str(store),
        ],
        check=False,
    )
    assert crashed.returncode == 7
    assert replay(store, sid) == saved
    with sqlite3.connect(store) as db:
        db.execute("UPDATE terminal SET snapshot=? WHERE session=?", (data[:-1], sid))
    assert replay(store, sid) == UNSCORED
    print(
        "Native select, abstain, interruption, legacy, fresh-process replay, "
        "concurrent close, retry, crash rollback and truncation checks passed."
    )


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        asyncio.run(check(sys.argv[1], Path(tmp)))
