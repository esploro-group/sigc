# /// script
# requires-python = ">=3.10"
# dependencies = ["claude-agent-sdk>=0.2"]
# ///
"""A research agent that writes, checks and backtests a sigc strategy through
the sigc MCP server, using the Claude Agent SDK.

Needs the `claude` CLI (Claude Code) and credentials: `ant auth login`, or set
ANTHROPIC_API_KEY. This makes billed model calls.

    uv run examples/agents/claude_agent.py
    uv run examples/agents/claude_agent.py "Write a 20-day mean-reversion signal"
"""

import asyncio
import os
import sys

from claude_agent_sdk import AssistantMessage, ClaudeAgentOptions, ResultMessage, TextBlock, query

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

TASK = sys.argv[1] if len(sys.argv) > 1 else (
    "Write a cross-sectional momentum strategy in sigc with a 10-day lookback (write window arguments as literal keywords, e.g. ret(prices, periods=10)). "
    "Check that it compiles, fix any errors, then backtest it on the bundled sample data "
    "and summarise the metrics, naming the dataset they come from."
)

options = ClaudeAgentOptions(
    model="claude-opus-5-5",
    system_prompt=(
        "You are a quant research assistant. Use the sigc tools to look up syntax, "
        "check strategies and run backtests. Report numbers with the dataset they came from. "
        "Do not give investment advice."
    ),
    mcp_servers={
        "sigc": {
            "type": "stdio",
            "command": os.environ.get("SIGC", "sigc"),
            "args": ["mcp", "--root", REPO],
        }
    },
    # Only the sigc tools: every one of them is read-only.
    allowed_tools=[
        "mcp__sigc__language_reference",
        "mcp__sigc__explain_operator",
        "mcp__sigc__list_examples",
        "mcp__sigc__get_example",
        "mcp__sigc__check_strategy",
        "mcp__sigc__run_backtest",
    ],
    tools=[],  # no built-in file/shell tools
    max_turns=12,
)


async def main() -> None:
    async for message in query(prompt=TASK, options=options):
        if isinstance(message, AssistantMessage):
            for block in message.content:
                if isinstance(block, TextBlock):
                    print(block.text)
        elif isinstance(message, ResultMessage):
            print(f"\n[done in {message.num_turns} turns]")


if __name__ == "__main__":
    asyncio.run(main())
