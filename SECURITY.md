# Security policy

## Reporting a vulnerability

Please **do not** open a public GitHub issue for security problems.

Email **hello@esploro.group** with:

- a description of the issue and its impact,
- the sigc version (`sigc --version`) or commit, and your platform,
- steps or a minimal `.sig` file / input that reproduces it.

We aim to acknowledge reports within 5 business days and to agree a fix and
disclosure timeline with you after that. We prefer coordinated disclosure:
please give us a chance to ship a fix before publishing details.

## Supported versions

sigc is pre-1.0. Security fixes land on `main` and in the next tagged release;
older releases are not patched.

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
- **The language server** (`sigc-lsp`) and the VS Code extension.

Out of scope: results of strategies you write (a backtest is a simulation,
not a guarantee), and misconfiguration of your own deployment, such as
exposing the daemon or Prometheus metrics port to the internet.

## Handling credentials

sigc reads broker, database and cloud credentials (Alpaca, PostgreSQL, S3)
from environment variables or your config file. Never commit them; the
repository `.gitignore` already excludes `*.env` files.
