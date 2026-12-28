# Integrations

Connect sigc with external tools, languages, and services.

## Overview

sigc integrates with:

| Category | Integrations |
|----------|--------------|
| **AI assistants** | [MCP server](mcp.md) (Claude Code, Claude Desktop, Cursor, VS Code, agents); [coding agents](agent-harnesses.md) (Claude Code and Codex plugin, Cursor, Gemini CLI) |
| **Languages** | [Python](python.md) |
| **Data tools** | [DuckDB and Parquet](duckdb.md) |
| **IDEs** | [VSCode](vscode.md) |
| **Brokers** | None. [Alpaca is not supported](alpaca.md) |
| **Data** | [Yahoo Finance](yahoo-finance.md) (daily prices via `sigc fetch`) |
| **Streaming** | [Real-time data](streaming.md) |

## MCP server

`sigc mcp` lets AI assistants check, explain and backtest strategies over the
Model Context Protocol:

```bash
claude mcp add sigc -- sigc mcp
```

[Learn more →](mcp.md)

For Claude Code and Codex there is a plugin that adds research skills on top of the server:

```bash
claude plugin marketplace add esploro-group/sigc
claude plugin install sigc@sigc
```

[Coding agents →](agent-harnesses.md)

## Python Integration

Use sigc from Python for:

- Jupyter notebooks
- Custom analysis
- Integration with pandas/numpy
- Machine learning pipelines

```python
import pysigc

result = pysigc.backtest(open("examples/quickstart.sig").read())
print(f"Sharpe: {result.sharpe_ratio:.2f}")
print(result.rigor(num_trials=10))
```

[Learn more →](python.md)

## VSCode Extension

Full IDE support:

- Syntax highlighting
- Code completion
- Error diagnostics
- Hover documentation

```bash
# Build and install the extension (marketplace listing pending)
cd editors/vscode && npm ci && npm run package
code --install-extension sigc-0.1.0.vsix
```

[Learn more →](vscode.md)

## Brokers

sigc has no broker integration: it does not place or track orders. An
earlier Alpaca client returned fake order confirmations and was removed.

[Learn more →](alpaca.md)

## Yahoo Finance

Download real daily prices into Parquet, then load the file in a strategy:

```bash
sigc fetch --source yahoo --symbols "AAPL,MSFT,GOOGL" --start 20200101 --out data/prices.parquet
```

[Learn more →](yahoo-finance.md)

## Real-Time Streaming

Stream live data:

```yaml
data:
  type: streaming
  provider: polygon
  symbols: ["AAPL", "MSFT"]
```

[Learn more →](streaming.md)

## Integration Architecture

```
┌─────────────────────────────────────────────────────────────┐
│                         sigc Core                           │
│                                                             │
│  ┌─────────────┐    ┌─────────────┐    ┌─────────────┐    │
│  │   Parser    │    │   Runtime   │    │   Output    │    │
│  │   (DSL)     │    │  (Compute)  │    │  (Execute)  │    │
│  └─────────────┘    └─────────────┘    └─────────────┘    │
│         │                  │                  │            │
└─────────┼──────────────────┼──────────────────┼────────────┘
          │                  │                  │
    ┌─────▼─────┐      ┌─────▼─────┐      ┌─────▼─────┐
    │  VSCode   │      │  Python   │      │  Alpaca   │
    │ Extension │      │ (pysigc)  │      │  Broker   │
    └───────────┘      └───────────┘      └───────────┘
```

## Adding Custom Integrations

### Data Provider

```rust
// Implement DataProvider trait
impl DataProvider for MyProvider {
    fn fetch(&self, symbols: &[String], range: DateRange) -> DataFrame;
}
```

### Execution Provider

```rust
// Implement ExecutionProvider trait
impl ExecutionProvider for MyBroker {
    fn submit_order(&self, order: Order) -> OrderResult;
    fn get_positions(&self) -> Vec<Position>;
}
```

## Best Practices

### 1. Use Paper Trading First

```yaml
output:
  type: alpaca
  alpaca:
    paper: true  # Always start with paper
```

### 2. Handle Rate Limits

```yaml
data:
  provider: yahoo
  rate_limit:
    requests_per_minute: 30
```

### 3. Cache External Data

```yaml
data:
  cache:
    enabled: true
    ttl_hours: 24
```

### 4. Error Handling

```python
try:
    result = pysigc.backtest(source)
except RuntimeError as e:   # compile and runtime errors
    print(f"sigc error: {e}")
```

## Next Steps

- [Python](python.md) - Python bindings
- [VSCode](vscode.md) - IDE setup
- [Alpaca](alpaca.md) - Trading integration
