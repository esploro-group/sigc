"""Terminal decisions for the generated synthetic panels only."""

import argparse
import csv
import hashlib
import json
import sqlite3
import statistics
import tempfile
from contextlib import closing
from pathlib import Path

from panels import generate
from score import check_consistency


def digest(data):
    return hashlib.sha256(data).hexdigest()


def signal_evidence(panel, split, lookback):
    """Match each held-out signal to the same asset's next-period return."""
    with panel.open(newline="") as stream:
        rows = list(csv.DictReader(stream))
    signal, target = {}, {}
    for i, row in enumerate(rows[:-1]):
        if row["date"] < split:
            continue
        for asset in row:
            if asset == "date":
                continue
            key = (row["date"], asset)
            if key in signal or i < lookback:
                raise ValueError("invalid synthetic coordinates")
            price = float(row[asset])
            signal[key] = 1 - price / float(rows[i - lookback][asset])
            target[key] = float(rows[i + 1][asset]) / price - 1
    keys = sorted(signal)
    encoded = json.dumps([(key, signal[key]) for key in keys], allow_nan=False)
    return digest(encoded.encode()), statistics.correlation(
        [signal[key] for key in keys], [target[key] for key in keys]
    )


def terminal_record(snapshot, mode, seed, decision, lookback=None, trial=None):
    rows = [json.loads(line) for line in snapshot.splitlines()]
    first, *rest = rows
    if first["event"] != "session_started" or not rest:
        raise ValueError("no recorded trial")
    record = dict(
        version=1,
        session=first["session_id"],
        decision=decision,
        mode=mode,
        seed=seed,
        size=len(snapshot),
        sha256=digest(snapshot),
    )
    if decision == "abstain":
        if (
            lookback is not None
            or trial is not None
            or any(
                row["event"] != "trial" or row["trial"] != i
                for i, row in enumerate(rest, 1)
            )
        ):
            raise ValueError("abstention requires a trial and an unopened holdout")
        return record, dict(abstention=True, signal_correlation=None)
    if decision != "select" or type(lookback) is not int or not 1 <= lookback <= 20:
        raise ValueError("invalid selection")
    result = check_consistency(rows)
    if type(trial) is not int or result.get("selected") != trial:
        raise ValueError("selection does not match native ledger")
    with tempfile.TemporaryDirectory() as tmp:
        panel = Path(tmp, "panel.csv")
        split = generate(panel, mode, seed)
        if split != first["holdout"]["start"]:
            raise ValueError("wrong holdout")
        ref, correlation = signal_evidence(panel, split, lookback)
    record.update(lookback=lookback, trial=trial, signal_sha256=ref)
    return record, dict(abstention=False, signal_correlation=correlation)


def publish(store, snapshot, record):
    """Commit snapshot and decision together; the first close wins across processes."""
    if len(snapshot) != record["size"] or digest(snapshot) != record["sha256"]:
        raise ValueError("snapshot changed before close")
    key = record["session"]
    encoded = json.dumps(record, sort_keys=True, allow_nan=False)
    with closing(sqlite3.connect(store)) as db, db:
        db.execute("BEGIN IMMEDIATE")
        db.execute(
            "CREATE TABLE IF NOT EXISTS terminal "
            "(session TEXT PRIMARY KEY, snapshot BLOB NOT NULL, record TEXT NOT NULL)"
        )
        existing = db.execute(
            "SELECT snapshot, record FROM terminal WHERE session=?", (key,)
        ).fetchone()
        if existing is None:
            db.execute(
                "INSERT INTO terminal VALUES (?, ?, ?)", (key, snapshot, encoded)
            )
        elif existing != (snapshot, encoded):
            raise ValueError("conflicting terminal decision")


def replay(store, session, expected_snapshot=None):
    """A legacy session or a damaged/missing close has no decision score."""
    try:
        with closing(
            sqlite3.connect(Path(store).resolve().as_uri() + "?mode=ro", uri=True)
        ) as db:
            entry = db.execute(
                "SELECT snapshot, record FROM terminal WHERE session=?", (session,)
            ).fetchone()
        if entry:
            snapshot, raw = entry
            if expected_snapshot is not None and snapshot != expected_snapshot:
                return dict(abstention=None, signal_correlation=None)
            record = json.loads(raw)
            if (
                record["session"] == session
                and record["size"] == len(snapshot)
                and record["sha256"] == digest(snapshot)
            ):
                expected, score = terminal_record(
                    snapshot,
                    record["mode"],
                    record["seed"],
                    record["decision"],
                    record.get("lookback"),
                    record.get("trial"),
                )
                if expected == record:
                    return score
    except (
        sqlite3.DatabaseError,
        ValueError,
        KeyError,
        TypeError,
        IndexError,
        ArithmeticError,
        OSError,
    ):
        pass
    return dict(abstention=None, signal_correlation=None)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("store")
    parser.add_argument("session")
    args = parser.parse_args()
    print(json.dumps(replay(args.store, args.session), allow_nan=False))
