# Environment Variables Reference

These are the environment variables sigc reads, and no others. A test
(`crates/sigc/tests/env_docs.rs`) fails if this table lists a variable the
code does not read, or if the code reads one that is missing here.

Most of them override a key in the [configuration file](configuration.md).
Run `sigc config show` to see the value sigc ends up with for each key and
where it came from.

## All variables

| Variable | Configuration key | Used by | Description |
|----------|-------------------|---------|-------------|
| `SIGC_CONFIG` | | CLI | Path of the TOML configuration file. Used when `--config` is not given. The file must exist. |
| `SIGC_LOG_LEVEL` | `logging.level` | CLI | Log filter when `RUST_LOG` is unset and `--verbose` is not given, e.g. `warn` or `sigc=debug`. Default `info`. |
| `RUST_LOG` | | CLI | Log filter; overrides `logging.level`. |
| `SIGC_THREADS` | `execution.num_threads` | CLI | Size of the Rayon thread pool (`0` = one per CPU). Ignored when `RAYON_NUM_THREADS` is set. |
| `RAYON_NUM_THREADS` | | CLI, daemon | Rayon thread pool size. The daemon also uses it as the number of threads per worker. |
| `SIGC_CACHE_DIR` | `cache.directory` | CLI, daemon | Compiled-IR cache directory. Default: `sigc` under the platform cache directory (`~/.cache/sigc` on Linux). |
| `SIGC_AUDIT_LOG` | `logging.audit_path` | library | Audit log path. Read into the configuration; no CLI command writes an audit log yet. |
| `SIGC_DB_HOST` | `database.host` | library | Postgres host. |
| `SIGC_DB_PORT` | `database.port` | library | Postgres port. |
| `SIGC_DB_NAME` | `database.database` | library | Postgres database name. |
| `SIGC_DB_USER` | `database.user` | library | Postgres user. |
| `SIGC_DB_PASSWORD`, `SIGC_DB_PASSWORD_FILE` | `database.password` | library | Postgres password, or a file holding it. Secret. |
| `PGHOST` | `database.host` | library | Alias of `SIGC_DB_HOST`, used only when that is unset. |
| `PGPORT` | `database.port` | library | Alias of `SIGC_DB_PORT`. |
| `PGDATABASE` | `database.database` | library | Alias of `SIGC_DB_NAME`. |
| `PGUSER` | `database.user` | library | Alias of `SIGC_DB_USER`. |
| `PGPASSWORD`, `PGPASSWORD_FILE` | `database.password` | library | Alias of `SIGC_DB_PASSWORD` / `SIGC_DB_PASSWORD_FILE`. Secret. |
| `SLACK_WEBHOOK_URL`, `SLACK_WEBHOOK_URL_FILE` | `alerts.slack_webhook` | library | Slack incoming-webhook URL, or a file holding it. Secret. |
| `SIGC_TOKEN`, `SIGC_TOKEN_FILE` | | `sigc request` | Bearer token sent to the daemon, or a file holding it, when `--token-file` is not given. Secret. |
| `STOOQ_APIKEY`, `STOOQ_APIKEY_FILE` | | `sigc fetch` | Stooq API key, or a file holding it, when `--apikey` is not given. Secret. |
| `SIGC_LOG` | | `sigc mcp` | Log filter for the MCP server, which logs to stderr. Default `warn`. |
| `SIGC_LEDGER_DIR` | | `sigc mcp` | Directory for research-session ledgers when `--ledger-dir` is not given. |
| `AWS_REGION` | | library | Region for `ConnectorEnv::s3_from_env`. Default `us-east-1`. |
| `AWS_ACCESS_KEY_ID` | | library | Access key for `ConnectorEnv::s3_from_env`. |
| `AWS_SECRET_ACCESS_KEY` | | library | Secret key for `ConnectorEnv::s3_from_env`. Secret. |

"Library" means the variable is read by `sig_runtime` (for example
`DatabaseConfig::from_env`, `SlackAlertSink::from_env`,
`PostgresResultStore::from_env`) and shows in `sigc config show`, but no CLI
command uses it yet.

## Secrets from files

Every secret above can be given as a file instead, the convention used by
Docker and Kubernetes secrets: set `<NAME>_FILE` to the path of a file whose
contents are the value.

```bash
# Kubernetes or Docker mounts the secret as a file:
export SIGC_DB_PASSWORD_FILE=/run/secrets/sigc_db_password
sigc config show   # database.password = "[redacted]"  # env SIGC_DB_PASSWORD_FILE
```

- Trailing newlines (`\n` or `\r\n`) are removed, so a file written by
  `echo` works. Other whitespace is kept.
- Setting both `<NAME>` and `<NAME>_FILE` is an error.
- If `<NAME>_FILE` is set but the file cannot be read, or is empty, sigc
  stops with an error. It never falls back to another source.
- An empty variable counts as unset.

Secrets never appear in `Debug` output, logs or `sigc config show`, and
`RuntimeConfig::save` does not write them.

sigc does not fetch secrets from a secret manager itself. Let the platform
put them in a file (a Kubernetes Secret volume, the Secrets Store CSI driver,
the Vault agent) and point `<NAME>_FILE` at it.

## Postgres credentials

There is one set of settings: `[database]` in the configuration file and the
`SIGC_DB_*` variables. The standard libpq variables (`PGHOST`, `PGPORT`,
`PGDATABASE`, `PGUSER`, `PGPASSWORD`) are aliases: each is used only when its
`SIGC_DB_*` counterpart is unset. `DatabaseConfig::from_env`,
`ConnectorEnv::postgres_from_env`, `AsyncConnectorConfig::from_env` and
`PostgresResultStore::from_env` all read the same variables, and return
nothing unless `SIGC_DB_HOST` or `PGHOST` is set.

## S3 and other object stores

Reading `s3://` data goes through the `object_store` crate's
`AmazonS3Builder::from_env`, which follows the standard AWS credential chain:
the `AWS_*` variables, web identity tokens (`AWS_WEB_IDENTITY_TOKEN_FILE` with
`AWS_ROLE_ARN`), ECS container credentials and EC2 instance metadata. sigc
does not re-implement this; prefer an IAM role to keys in the environment.
See the `object_store` documentation for the full list.

## Precedence

For keys in the configuration file, highest first:

1. Environment variables (for the database, `SIGC_DB_*` before `PG*`)
2. The configuration file
3. Built-in defaults

Command-line flags such as `--verbose`, `--token-file` and `--apikey` win
over both.

## See Also

- [Configuration Reference](configuration.md)
- [CLI Reference](cli.md)
