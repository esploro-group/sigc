#!/usr/bin/env python3
"""End-to-end smoke test for `sigc mcp` over real stdio.

Speaks raw JSON-RPC (no third-party packages), exactly as an MCP client does:
initialize -> tools/list -> tools/call for each tool.

    python3 scripts/mcp_smoke.py [path/to/sigc]

Exits non-zero on the first failed expectation.
"""

import json
import os
import subprocess
import sys

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SIGC = sys.argv[1] if len(sys.argv) > 1 else os.path.join(REPO, "target", "debug", "sigc")


class Server:
    def __init__(self):
        self.p = subprocess.Popen(
            [SIGC, "mcp", "--root", REPO],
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
    check(len(tools) == 6, "tools/list -> " + ", ".join(tools))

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

    s.close()
    print("MCP smoke test passed")


if __name__ == "__main__":
    main()
