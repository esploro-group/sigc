# /// script
# requires-python = ">=3.10"
# dependencies = ["mcp>=2,<3"]
# ///
"""Compare three lookbacks before evaluating the winner on a sealed holdout.

    uv run examples/agents/research_session.py
    SIGC=target/debug/sigc uv run examples/agents/research_session.py
"""

import asyncio
import json
import os
from tempfile import TemporaryDirectory

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client

STRATEGY = """\
data:
  prices: load csv from "data/prices.csv"

signal momentum:
  emit ret(prices, periods={lookback})

portfolio main:
  weights = rank(momentum).long_short(top=0.2, bottom=0.2)
"""


async def call(session, tool, **arguments):
    result = await session.call_tool(tool, arguments)
    text = result.content[0].text
    if result.is_error:
        raise RuntimeError(f"{tool}: {text}")
    return json.loads(text)


async def research(session):
    started = await call(session, "start_session", holdout_start="2024-04-01")
    session_id = started["session_id"]
    sources = {}
    for lookback in (5, 10, 20):
        source = STRATEGY.format(lookback=lookback)
        run = await call(session, "run_backtest", source=source,
                         session_id=session_id, dataset="sample")
        sources[run["session"]["trial"]] = source

    report = await call(session, "session_report", session_id=session_id)
    best = report["best_trial"]
    holdout = await call(session, "unseal_holdout", session_id=session_id,
                         source=sources[best["trial"]], dataset="sample")
    record = holdout["record"]
    if record["matches_trial"] != best["trial"]:
        raise RuntimeError("Holdout strategy does not match the selected trial")

    print("Bundled sample (illustrative data)")
    print(f"Trials: {report['trials']} | Best raw Sharpe: {best['sharpe_ratio']:.2f} | "
          f"Deflated Sharpe (probability): {best['deflated_sharpe_ratio']:.2%} | "
          f"Holdout Sharpe: {record['result']['sharpe_ratio']:.2f}")


async def main():
    with TemporaryDirectory() as ledger:
        server = StdioServerParameters(
            command=os.environ.get("SIGC", "sigc"),
            args=["mcp", "--ledger-dir", ledger],
        )
        async with stdio_client(server) as (read, write):
            async with ClientSession(read, write) as session:
                await session.initialize()
                await research(session)


if __name__ == "__main__":
    asyncio.run(main())
