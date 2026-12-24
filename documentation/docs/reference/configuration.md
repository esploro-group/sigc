# Configuration Reference

sigc reads one configuration file, in TOML, and then applies
[environment variables](environment-variables.md) on top. Every key is
optional; anything left out keeps its default.

## Which file is read

The first of these, and only that one:

1. the path given with `--config <PATH>`,
2. the path in `SIGC_CONFIG`,
3. `./sigc.toml` in the working directory,
4. `sigc/config.toml` in the platform configuration directory
   (`~/.config/sigc/config.toml` on Linux).

A file named by `--config` or `SIGC_CONFIG` must exist; sigc stops with an
error otherwise. A file that does not parse is also an error. With no file,
the defaults below are used.

## Seeing the effective configuration

```bash
sigc config show
sigc --config deploy/sigc.toml config show
```

prints every key, its value and where the value came from (`default`,
`file <path>` or `env <VARIABLE>`). Secrets are shown as `"[redacted]"`.

## Keys

The CLI acts on the keys marked **CLI**. The others are read into
`sig_runtime::RuntimeConfig` and shown by `sigc config show`, for code that
uses `sig_runtime` as a library; no CLI command uses them yet.

```toml
[logging]
level = "info"          # CLI: log filter when RUST_LOG is unset (env SIGC_LOG_LEVEL)
audit_path = "audit.jsonl"  # env SIGC_AUDIT_LOG
json = false
# file = "sigc.log"

[execution]
num_threads = 0         # CLI: Rayon pool size, 0 = one per CPU (env SIGC_THREADS)
chunk_size = 100
use_simd = true
simd_threshold = 64

[cache]
directory = "/var/cache/sigc"   # CLI: compiled-IR cache (env SIGC_CACHE_DIR)
enabled = true
max_size_mb = 1024
ttl_seconds = 86400

[database]
host = "localhost"      # env SIGC_DB_HOST, alias PGHOST
port = 5432             # env SIGC_DB_PORT, alias PGPORT
database = "sigc"       # env SIGC_DB_NAME, alias PGDATABASE
user = "postgres"       # env SIGC_DB_USER, alias PGUSER
# password: give it with SIGC_DB_PASSWORD_FILE (or SIGC_DB_PASSWORD), not here
max_connections = 10
min_connections = 1
connect_timeout = "30s"
query_timeout = "300s"

[data]
data_dir = "data"
date_column = "date"
price_columns = ["open", "high", "low", "close"]
volume_column = "volume"
adjust_corporate_actions = true
validate_quality = true
max_missing_pct = 5.0

[alerts]
# slack_webhook: give it with SLACK_WEBHOOK_URL_FILE (or SLACK_WEBHOOK_URL)
# slack_channel = "#alerts"
# email_server = "smtp.example.com"
email_recipients = []
on_backtest_complete = false
on_error = false
```

Durations take a number with `s`, `m` or `h` (`"30s"`, `"5m"`), or a bare
number of seconds.

## Secrets

`database.password` and `alerts.slack_webhook` are secrets. A file may set
them, but it is better to keep them out of configuration files and give them
through `<NAME>_FILE` (for example `SIGC_DB_PASSWORD_FILE=/run/secrets/db`),
the convention used by Docker and Kubernetes secrets. Secrets never appear in
`Debug` output, logs or `sigc config show`, and `RuntimeConfig::save` does
not write them. See [Secrets from files](environment-variables.md#secrets-from-files).

## Precedence

Highest first:

1. Command-line flags (`--verbose` over `logging.level`, for example)
2. Environment variables
3. The configuration file
4. Built-in defaults

## See Also

- [Environment Variables](environment-variables.md)
- [CLI Reference](cli.md)
