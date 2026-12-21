# Security policy

## Reporting a vulnerability

Please **do not** open a public GitHub issue for security problems.

You can report a vulnerability through either route:

1. **Email:** **hello@esploro.group**
2. **GitHub private vulnerability reporting:** use the repository's **Security → Advisories → Report a vulnerability** form (once enabled in repository settings).

Please include:

- a description of the issue and its impact,
- the sigc version (`sigc --version`) or commit, and your platform,
- steps or a minimal `.sig` file / input that reproduces it.

## Response targets

The timelines below are best-effort **targets** (not guarantees), categorized using [CVSS v4](https://www.first.org/cvss/v4.0/) severity ratings:

| Severity (CVSS v4) | Acknowledgement | Triage | Fix or mitigation | Coordinated disclosure |
| --- | --- | --- | --- | --- |
| **Critical** (9.0–10.0) | 2 business days | 3 business days | 14 days | Upon fix release (up to 90 days) |
| **High** (7.0–8.9) | 5 business days | 5 business days | 30 days | Upon fix release (up to 90 days) |
| **Medium** (4.0–6.9) | 5 business days | 10 business days | 60 days | Next minor release (up to 90 days) |
| **Low** (0.1–3.9) | 5 business days | 15 business days | Best effort | Next planned release |

We prefer coordinated disclosure: please give us a chance to ship a fix before publishing details.

## Advisory process

Confirmed vulnerabilities and their fixes are published as **GitHub Security Advisories** in this repository. Where a fix applies to a distinct security vulnerability affecting users, a CVE identifier is requested through the GitHub Security Advisory workflow.

## Supported versions

sigc is currently pre-1.0 (workspace version `0.1.0`). Security fixes land on `main` and in the latest `0.x` minor release. Once `1.0.0` is released, the latest minor release line and the immediately preceding minor release line will receive security backports until superseded.

| Version | Supported | Until |
| --- | --- | --- |
| Latest `0.x` minor | Yes | Next `0.x` minor release |
| Earlier `0.x` releases | No | End of support on release of next minor |

## Scope notes

Things we consider in scope include:

- **The compiler and runtime** (`sigc compile`, `sigc run`): crashes, hangs or
  memory blow-ups triggered by a crafted `.sig` file or data file.
- **The daemon** (`sigc daemon`): it listens on `tcp://127.0.0.1:7240` by
  default. Without `--token-file` it has **no authentication** and refuses to
  listen on anything but loopback or a local `ipc://` socket. With
  `--token-file`, every request except `Ping` needs a bearer token with the
  right scope (`compile`, `run`, `admin`), and `Run` may only read data under
  the working directory or the `--allow-data` roots and URL prefixes. The
  daemon does **not encrypt traffic**: tokens and strategies cross the
  network in plain text, so put it behind a TLS-terminating proxy or an SSH
  tunnel. It does not limit request size, rate or run time. In scope: a way
  to call the daemon without a valid token, to exceed a token's scope, to
  read data outside the allow-list, or to make an unauthenticated daemon
  reachable from another machine. See
  [Daemon mode](documentation/docs/production/daemon-mode.md#access-control).
- **The MCP server** (`sigc mcp`): it runs locally over stdio with the
  permissions of the user who launched it. Its tools are read-only. `path`
  arguments only read files ending in `.sig`, and the `declared` dataset
  option loads the data file named in the strategy. A way to make it read or
  write other files, run commands, or reach the network without being asked
  to is in scope.
- **Remote data sources** (`DataLoader::load_with_format` in
  `crates/sig_runtime/src/data.rs`): loading an `s3://` or `http(s)://` path
  that is explicitly declared in a strategy is expected behavior, not
  "reaching the network without being asked to." However, making `sigc mcp`
  or `sigc daemon` fetch a remote URL **outside** what the strategy explicitly
  declares or outside the daemon's `--allow-data` URL prefix allow-list **is**
  in scope.
- **The language server** (`sigc-lsp`) and the VS Code extension.

Out of scope: results of strategies you write (a backtest is a simulation,
not a guarantee), and misconfiguration of your own deployment, such as
exposing the daemon or Prometheus metrics port to the internet.

## Handling credentials

sigc reads broker, database and cloud credentials (Alpaca, PostgreSQL, S3)
from environment variables or your config file. Never commit them; the
repository `.gitignore` already excludes `*.env` files.
