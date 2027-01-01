#!/usr/bin/env python3
"""End-to-end smoke test for `sigc mcp` over real stdio.

Speaks raw JSON-RPC (no third-party packages), exactly as an MCP client does:
initialize -> tools/list -> tools/call for each tool.

    python3 scripts/mcp_smoke.py [path/to/sigc]

Exits non-zero on the first failed expectation.
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SIGC = sys.argv[1] if len(sys.argv) > 1 else os.path.join(REPO, "target", "debug", "sigc")
LEDGER = tempfile.mkdtemp(prefix="sigc-ledger-")


class Server:
    def __init__(self):
        self.p = subprocess.Popen(
            [SIGC, "mcp", "--root", REPO, "--ledger-dir", LEDGER],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        self.next_id = 0

    def send(self, msg):
        self.p.stdin.write(json.dumps(msg) + "\n")
        self.p.stdin.flush()

    def request(self, method, params):
        self.next_id += 1
        self.send({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params})
        while True:
            line = self.p.stdout.readline()
            if not line:
                raise SystemExit("server exited: " + self.p.stderr.read())
            msg = json.loads(line)  # any non-JSON on stdout is a protocol bug
            if msg.get("id") == self.next_id:
                return msg

    def call(self, name, args):
        res = self.request("tools/call", {"name": name, "arguments": args})["result"]
        return res.get("isError", False), res["content"][0]["text"]

    def close(self):
        self.p.stdin.close()
        self.p.wait(timeout=10)


def check(cond, what):
    print(("ok   " if cond else "FAIL ") + what)
    if not cond:
        sys.exit(1)


def main():
    s = Server()
    init = s.request(
        "initialize",
        {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "smoke", "version": "0"}},
    )
    info = init["result"]["serverInfo"]
    check(info["name"] == "sigc", f"initialize -> {info['name']} {info['version']}")
    s.send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    tools = sorted(t["name"] for t in s.request("tools/list", {})["result"]["tools"])
    check(len(tools) == 10, "tools/list -> " + ", ".join(tools))

    err, text = s.call("check_strategy", {"path": "examples/leaky/future_return.sig"})
    out = json.loads(text)
    check(not err and out["ok"] is False and "look-ahead" in out["rendered"].lower(),
          "check_strategy flags look-ahead bias: " + out["diagnostics"][0]["message"][:70])

    err, text = s.call("check_strategy", {"path": "examples/realdata_parquet.sig"})
    check(not err and json.loads(text)["ok"], "check_strategy compiles examples/realdata_parquet.sig")

    err, text = s.call("run_backtest", {"path": "examples/realdata_parquet.sig", "dataset": "declared"})
    out = json.loads(text)
    check(not err and out["dataset"]["rows"] > 0,
          f"run_backtest (declared data/prices.parquet, {out['dataset']['rows']} rows) "
          f"sharpe={out['metrics']['sharpe_ratio']:.2f}")

    err, text = s.call("run_backtest", {"path": "examples/realdata.sig"})
    out = json.loads(text)
    check(not err and out["dataset"]["kind"] == "sample", f"run_backtest (bundled sample, {out['dataset']['rows']} rows)")

    err, text = s.call("explain_operator", {"name": "winsor"})
    check(not err and "winsor(x, p)" in text, "explain_operator winsor")

    err, text = s.call("list_examples", {})
    check(not err and len(json.loads(text)) >= 20, f"list_examples -> {len(json.loads(text))} strategies")

    err, text = s.call("get_example", {"name": "rsi_strategy"})
    check(not err and "signal" in text, "get_example rsi_strategy")

    err, text = s.call("language_reference", {})
    check(not err and "Language Reference" in text, "language_reference")

    err, text = s.call("start_session", {"name": "smoke", "holdout_start": "2024-04-01"})
    sid = json.loads(text)["session_id"]
    check(not err and sid, f"start_session -> {sid}")
    for lookback in (5, 10):
        src = (f'data:\n  prices: load csv from "x.csv"\n\nsignal s:\n  emit ret(prices, {lookback})\n')
        err, text = s.call("run_backtest", {"source": src, "session_id": sid})
        out = json.loads(text)
        check(not err and out["session"]["trial"] == lookback // 5 and out["session"]["holdout_rows_excluded"] > 0,
              f"run_backtest in session: trial {out['session']['trial']}, data ends {out['dataset']['last_date']}")
    err, text = s.call("list_sessions", {})
    ids = [x["session_id"] for x in json.loads(text)["sessions"]]
    check(not err and ids == [sid], f"list_sessions -> {ids}")
    err, text = s.call("session_report", {"session_id": sid})
    rep = json.loads(text)
    check(not err and rep["trials"] == 2 and rep["holdout_state"] == "sealed"
          and rep["pbo"]["probability"] is not None and rep["pbo"]["trials_used"] == 2,
          f"session_report: {rep['trials']} trials, DSR {rep['best_trial']['deflated_sharpe_ratio']:.2f}, "
          f"PBO {rep['pbo']['probability']:.2f}")
    err, text = s.call("unseal_holdout", {"session_id": sid, "source": src})
    check(not err and json.loads(text)["record"]["result"]["periods"] > 0, "unseal_holdout")
    err, text = s.call("unseal_holdout", {"session_id": sid, "source": src})
    check(err and "only once" in text, "unseal_holdout refuses a second time")
    check(set(os.listdir(LEDGER)) == {f"{sid}.jsonl", f"{sid}.returns.jsonl", f"{sid}.lock"},
          "ledger, returns sidecar, and session lock written to --ledger-dir")

    res_uris = [r["uri"] for r in s.request("resources/list", {})["result"]["resources"]]
    check("sigc://reference/language" in res_uris and f"sigc://sessions/{sid}" in res_uris,
          f"resources/list -> {len(res_uris)} resources")
    res_ref = s.request("resources/read", {"uri": "sigc://reference/language"})["result"]["contents"][0]["text"]
    check("Language Reference" in res_ref, "resources/read sigc://reference/language")
    res_rep = s.request("resources/read", {"uri": f"sigc://sessions/{sid}/report"})["result"]["contents"][0]["text"]
    check(json.loads(res_rep)["trials"] == 2, f"resources/read sigc://sessions/{sid}/report")
    res_bad = s.request("resources/read", {"uri": "sigc://sessions/../secret"})
    check("error" in res_bad, "resources/read rejects traversal URI")

    s.close()
    shutil.rmtree(LEDGER, ignore_errors=True)
    print("MCP smoke test passed")


if __name__ == "__main__":
    main()
