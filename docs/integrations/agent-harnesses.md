# Coding agents (Claude Code, Codex, Cursor, Gemini CLI)

The setup guide for using sigc from coding-agent harnesses lives with the other integration pages
in the documentation site source:
[documentation/docs/integrations/agent-harnesses.md](../../documentation/docs/integrations/agent-harnesses.md).

Quick start:

```bash
cargo install --git https://github.com/esploro-group/sigc sigc

# Claude Code
claude plugin marketplace add esploro-group/sigc
claude plugin install sigc@sigc

# Codex
codex plugin marketplace add esploro-group/sigc
codex plugin add sigc@sigc
```
