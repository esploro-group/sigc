# /// script
# requires-python = ">=3.10"
# dependencies = ["mcp>=1.10"]
# ///
"""Call the sigc MCP server from Python with the official MCP SDK.

No LLM involved: this is the plumbing any agent framework uses underneath.

    uv run examples/agents/mcp_client.py            # uses `sigc` on PATH
    SIGC=target/debug/sigc uv run examples/agents/mcp_client.py
"""

import asyncio
import json
import os

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

STRATEGY = """\
data:
  prices: load csv from "data/prices.csv"

signal momentum:
  r = ret(prices, periods=10)
  emit winsor(zscore(r), p=0.05)

portfolio main:
  weights = rank(momentum).long_short(top=0.2, bottom=0.2)
  backtest from 2024-01-01 to 2024-12-31
"""


async def main() -> None:
    server = StdioServerParameters(
        command=os.environ.get("SIGC", "sigc"),
        args=["mcp", "--root", REPO],
    )
    async with stdio_client(server) as (read, write):
        async with ClientSession(read, write) as session:
            await session.initialize()

            tools = await session.list_tools()
            print("tools:", ", ".join(t.name for t in tools.tools))

            check = await session.call_tool("check_strategy", {"source": STRATEGY})
            report = json.loads(check.content[0].text)
            print("compiles:", report["ok"], "| IR nodes:", report["nodes"])

            bt = await session.call_tool("run_backtest", {"source": STRATEGY, "trials": 3})
            result = json.loads(bt.content[0].text)
            d, m = result["dataset"], result["metrics"]
            print(f"dataset: {d['kind']} ({d['rows']} rows, {len(d['assets'])} assets, "
                  f"{d['first_date']}..{d['last_date']})")
            print(f"sharpe {m['sharpe_ratio']:.2f} | max drawdown {m['max_drawdown']:.2%} "
                  f"| deflated Sharpe (3 trials) {result['rigor']['deflated_sharpe_ratio']:.2f}")


if __name__ == "__main__":
    asyncio.run(main())
