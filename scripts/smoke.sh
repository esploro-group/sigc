#!/usr/bin/env bash
# End-to-end smoke test of the sigc binary: compile, look-ahead rejection,
# backtest + JSON/CSV export, and the MCP server over stdio.
#
#   scripts/smoke.sh              # uses target/debug/sigc (builds it if missing)
#   SIGC=/path/to/sigc scripts/smoke.sh
set -euo pipefail
cd "$(dirname "$0")/.."

SIGC="${SIGC:-target/debug/sigc}"
if [ ! -x "$SIGC" ]; then
  cargo build -p sigc
fi
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

pass() { printf 'ok   %s\n' "$1"; }
fail() { printf 'FAIL %s\n' "$1"; exit 1; }

"$SIGC" --version >/dev/null && pass "sigc --version: $("$SIGC" --version)"

"$SIGC" compile examples/leaky/safe_momentum.sig >"$tmp/ok.txt" 2>&1 \
  && pass "compile examples/leaky/safe_momentum.sig" || fail "safe_momentum should compile"

"$SIGC" compile examples/quickstart.sig --emit "$tmp/quickstart.ir" >"$tmp/emit.txt" 2>&1 \
  || { cat "$tmp/emit.txt"; fail "compile --emit should succeed"; }
[ -s "$tmp/quickstart.ir" ] && grep -q "Wrote IR to " "$tmp/emit.txt" \
  && pass "compile --emit writes non-empty IR artifact" \
  || { cat "$tmp/emit.txt"; fail "expected non-empty IR artifact and 'Wrote IR to'"; }

if "$SIGC" compile examples/leaky/future_return.sig >"$tmp/leak.txt" 2>&1; then
  fail "future_return.sig must be rejected"
fi
grep -qi "look-ahead" "$tmp/leak.txt" && pass "compile rejects look-ahead bias in future_return.sig" \
  || { cat "$tmp/leak.txt"; fail "expected a look-ahead error"; }

"$SIGC" run examples/realdata_parquet.sig --output "$tmp/report.json" >"$tmp/run.txt" 2>&1 \
  || { cat "$tmp/run.txt"; fail "run examples/realdata_parquet.sig"; }
python3 -c 'import json,sys; m=json.load(open(sys.argv[1]))["metrics"]; assert "sharpe_ratio" in m' "$tmp/report.json" \
  && pass "run examples/realdata_parquet.sig -> JSON report"

"$SIGC" run examples/realdata.sig --output "$tmp/report.csv" >/dev/null 2>&1
head -1 "$tmp/report.csv" | grep -q "metric,value" && pass "run examples/realdata.sig -> CSV report"

if "$SIGC" run examples/quickstart.sig --output "$tmp/report.txt" >"$tmp/badext.txt" 2>&1; then
  fail "run --output report.txt must exit non-zero"
fi
grep -q "unsupported report format" "$tmp/badext.txt" && [ ! -e "$tmp/report.txt" ] \
  && pass "run --output report.txt is rejected" || { cat "$tmp/badext.txt"; fail "expected an unsupported format error"; }

python3 scripts/mcp_smoke.py "$SIGC"
echo "smoke test passed"
