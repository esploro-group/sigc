# sigc MCP server

`sigc mcp` serves the [Model Context Protocol](https://modelcontextprotocol.io)
over stdio so AI assistants can check, explain and backtest sigc strategies.
Source: [`crates/sig_mcp`](../crates/sig_mcp). Full guide:
<https://docs.esploro.group/sigc/integrations/mcp/>.

## Files

| File | Purpose |
|------|---------|
| `server.json` | Manifest for the [official MCP registry](https://registry.modelcontextprotocol.io), name `io.github.esploro-group/sigc`. Validates against the 2025-09-29 `server.schema.json`. |

## Install

The `mcp` subcommand ships in `sigc` built from `main`. The 0.1.0 release on
crates.io predates it, so install from git for now:

```bash
cargo install --git https://github.com/esploro-group/sigc sigc
```

## Client configuration

**Claude Code**

```bash
claude mcp add sigc -- sigc mcp
```

**Claude Desktop** (`claude_desktop_config.json`)

```json
{
  "mcpServers": {
    "sigc": { "command": "sigc", "args": ["mcp", "--root", "/path/to/strategies"] }
  }
}
```

**Cursor** (`.cursor/mcp.json`)

```json
{
  "mcpServers": {
    "sigc": { "command": "sigc", "args": ["mcp"] }
  }
}
```

**VS Code** (`.vscode/mcp.json`)

```json
{
  "servers": {
    "sigc": { "type": "stdio", "command": "sigc", "args": ["mcp", "--root", "${workspaceFolder}"] }
  }
}
```

## Before submitting to the registry

The `oci` package in `server.json` points at `ghcr.io/esploro-group/sigc:0.1.0`.
That image does not exist yet: the release workflow publishes to that path from
the next tagged release. Before running `mcp-publisher publish`:

- [ ] Tag a release whose image carries the
      `io.modelcontextprotocol.server.name` label (set in the `Dockerfile`).
- [ ] Set `version` and `packages[0].version` to that release.
- [ ] Check the tool list in `_meta` matches `cargo test -p sig_mcp` (`lists_expected_tools`).
