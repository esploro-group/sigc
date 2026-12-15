# Daemon Mode

Run sigc as a long-running service for production trading.

## Overview

Daemon mode provides:

- Persistent process for continuous operation
- RPC interface for external commands
- Automatic scheduling of signal computation
- Health monitoring and self-healing
- Graceful shutdown handling

## Starting the Daemon

### Basic Start

```bash
sigc daemon
```

This listens on `tcp://127.0.0.1:7240` with no authentication. Any process
on the same machine can call it, and `Run` requests may read any file or URL
the daemon's user can. Use it for local development only.

### With Configuration

```bash
sigc daemon --config sigc.yaml
```

### Background Process

```bash
sigc daemon --daemonize
```

### With PID File

```bash
sigc daemon --pid-file /var/run/sigc.pid
```

## Access control

`sigc daemon` speaks JSON over an nng REQ/REP socket. Requests are `Ping`,
`Compile`, `Run`, `Status` and `Shutdown`.

### Tokens and scopes

Pass `--token-file` to require a bearer token on every request:

```bash
sigc daemon --listen tcp://10.0.0.5:7240 --token-file /etc/sigc/tokens.toml
```

A token file ending in `.toml` looks like this:

```toml
[[token]]
token = "a-long-random-string-for-the-backtest-runner"
scopes = ["run"]

[[token]]
# SHA-256 of the token in hex, so the plain text need not be on disk:
#   printf %s "$TOKEN" | sha256sum
sha256 = "<64 hex characters>"
scopes = ["admin"]
```

Any other file uses one `token scope,scope` per line; blank lines and lines
starting with `#` are ignored:

```text
# token                                        scopes
a-long-random-string-for-the-backtest-runner   run
another-long-random-string-for-operations      admin
```

Plain-text tokens must be at least 16 characters. Generate them with, for
example, `openssl rand -hex 32`. The daemon keeps only SHA-256 hashes in
memory and compares them in constant time. Keep the token file readable by
the daemon's user only.

| Request    | Scope needed                       |
|------------|------------------------------------|
| `Ping`     | none (no token needed, for health checks) |
| `Status`   | any valid token                    |
| `Compile`  | `compile`, `run` or `admin`        |
| `Run`      | `run` or `admin`                   |
| `Shutdown` | `admin`                            |

A request with no token, an unknown token or too narrow a scope gets an
`Error` response, and the daemon logs the refusal (without the token).

The token travels in each message as a `token` field next to `type`, for
example `{"type":"Status","token":"..."}`. Clients that do not send `token`
still work against a daemon without `--token-file`.

### Sending a token

`sigc request` reads the token from `--token-file` (the first word of the
first non-comment line) or, failing that, from the `SIGC_TOKEN` environment
variable:

```bash
sigc request --addr tcp://10.0.0.5:7240 --token-file ~/.config/sigc/token status
SIGC_TOKEN="$(cat ~/.config/sigc/token)" sigc request --addr tcp://10.0.0.5:7240 run strategy.sig
```

### Listen addresses

Without `--token-file`, the daemon refuses to listen on anything other than a
loopback address (`127.0.0.1` or another `127.x` address, `::1`, `localhost`)
or a local `ipc://` socket, whose file permissions decide who can connect.
`tcp://0.0.0.0:7240` and other addresses need `--token-file`.

### Data access for `Run`

A `Run` request carries strategy source, and its `data` section names a file
path or an `s3://`, `http://` or `https://` URL that the daemon reads with
its own credentials. Restrict this with `--allow-data`, which you can repeat:

```bash
sigc daemon --token-file /etc/sigc/tokens.toml \
  --allow-data /srv/sigc/data \
  --allow-data s3://research-prices/daily/
```

- An entry containing `://` is a URL prefix. A data URL must start with it,
  at a `/` boundary, and may not contain `..`.
- Any other entry is a directory, resolved against the daemon's working
  directory. Data paths are resolved the same way, with symbolic links
  followed, and must fall under one of the directories.
- With `--token-file` and no `--allow-data`, the default is the daemon's
  working directory only, and every URL is refused.
- Without `--token-file` (loopback development mode) and no `--allow-data`,
  there is no restriction.

A refused data source gets an `Error` response before any data is read.

### What this protects against, and what it does not

It does:

- stop callers without a valid token from compiling, running, reading status
  or shutting the daemon down;
- stop a `run` or `compile` token from shutting the daemon down;
- stop `Run` requests from reading files or URLs outside the allow-list;
- stop an unauthenticated daemon from listening on a network interface.

It does not:

- **encrypt traffic.** Tokens, strategy source and results cross the network
  in plain text. Anyone who can watch the traffic can copy a token. Put the
  daemon behind a TLS-terminating proxy (for example stunnel, Envoy or
  HAProxy, ideally with client certificates), or reach it through an SSH
  tunnel (`ssh -L 7240:127.0.0.1:7240 host`) and keep it on loopback.
  Native `tls+tcp://` support is planned in
  [#51](https://github.com/esploro-group/sigc/issues/51);
- limit request size, rate or run time: a caller with a `run` token can still
  submit expensive backtests;
- protect `Ping`, which always answers;
- separate local users: on loopback without tokens, any local process can
  call the daemon, including `Shutdown`;
- rotate tokens while running: edit the file and restart the daemon.

## Configuration

```yaml
# sigc.yaml
daemon:
  # RPC settings
  rpc:
    address: "127.0.0.1:5555"
    # Authentication is set with --token-file; see "Access control" above.

  # Process settings
  pid_file: /var/run/sigc.pid
  work_dir: /var/lib/sigc

  # Resource limits
  max_memory_mb: 4096
  max_cpu_pct: 80

  # Logging
  log_file: /var/log/sigc/daemon.log
  log_level: info
```

## RPC Commands

The daemon exposes an RPC interface for control:

### Status

```bash
sigc status
```

Output:

```
sigc daemon status
==================
Status: running
PID: 12345
Uptime: 3d 14h 22m
Memory: 1.2 GB / 4 GB
CPU: 15%

Strategies:
  momentum_strategy: active
    Last run: 2024-01-15 09:00:00
    Next run: 2024-01-16 09:00:00
    Status: success

  value_strategy: active
    Last run: 2024-01-15 09:00:00
    Next run: 2024-01-16 09:00:00
    Status: success
```

### Run Strategy

```bash
# Run immediately
sigc run momentum_strategy.sig

# Dry run (no execution)
sigc run momentum_strategy.sig --dry-run

# Override date
sigc run momentum_strategy.sig --date 2024-01-15
```

### Pause/Resume

```bash
# Pause all strategies
sigc pause

# Pause specific strategy
sigc pause momentum_strategy

# Resume
sigc resume
sigc resume momentum_strategy
```

### Reload Configuration

```bash
sigc reload
```

Reloads configuration without restarting daemon.

### Stop

```bash
# Graceful stop
sigc stop

# Force stop
sigc stop --force

# Stop with timeout
sigc stop --timeout 30
```

## Signal Computation Lifecycle

```
┌─────────────────────────────────────────────────────────────┐
│                    Computation Lifecycle                    │
│                                                             │
│  ┌─────────┐    ┌─────────┐    ┌─────────┐    ┌─────────┐ │
│  │  Load   │───▶│ Compute │───▶│ Validate│───▶│ Execute │ │
│  │  Data   │    │ Signal  │    │ Weights │    │ Trades  │ │
│  └─────────┘    └─────────┘    └─────────┘    └─────────┘ │
│       │              │              │              │       │
│       ▼              ▼              ▼              ▼       │
│  ┌─────────────────────────────────────────────────────┐  │
│  │                    Audit Log                        │  │
│  └─────────────────────────────────────────────────────┘  │
└─────────────────────────────────────────────────────────────┘
```

## Data Caching

The daemon caches data for efficiency:

```yaml
daemon:
  cache:
    enabled: true
    directory: /var/cache/sigc
    max_size_gb: 10
    ttl_hours: 24
```

### Cache Management

```bash
# View cache status
sigc cache status

# Clear cache
sigc cache clear

# Clear specific data
sigc cache clear --pattern "prices_*"
```

## Health Monitoring

### Health Endpoint

```bash
curl http://localhost:8080/health
```

```json
{
  "status": "healthy",
  "checks": {
    "data_connection": "ok",
    "broker_connection": "ok",
    "memory": "ok",
    "disk": "ok"
  },
  "uptime_seconds": 302400
}
```

### Liveness Probe

```bash
curl http://localhost:8080/live
```

### Readiness Probe

```bash
curl http://localhost:8080/ready
```

## Graceful Shutdown

On SIGTERM or `sigc stop`:

1. Stop accepting new computations
2. Complete in-progress computations
3. Flush pending writes
4. Close connections
5. Exit cleanly

```yaml
daemon:
  shutdown:
    timeout_seconds: 60
    save_state: true
```

## Automatic Recovery

### Crash Recovery

Daemon automatically recovers from crashes:

```yaml
daemon:
  recovery:
    enabled: true
    max_restarts: 3
    restart_delay_seconds: 10
```

### State Persistence

Save state for recovery:

```yaml
daemon:
  state:
    persist: true
    file: /var/lib/sigc/state.json
```

## Systemd Integration

### Service File

```ini
# /etc/systemd/system/sigc.service
[Unit]
Description=sigc Trading Daemon
After=network.target

[Service]
Type=simple
User=sigc
Group=sigc
ExecStart=/usr/local/bin/sigc daemon --config /etc/sigc/sigc.yaml
ExecReload=/usr/local/bin/sigc reload
ExecStop=/usr/local/bin/sigc stop
Restart=on-failure
RestartSec=10
StandardOutput=journal
StandardError=journal

# Resource limits
MemoryLimit=4G
CPUQuota=80%

# Security
NoNewPrivileges=true
ProtectSystem=strict
ProtectHome=true
ReadWritePaths=/var/lib/sigc /var/log/sigc /var/cache/sigc

[Install]
WantedBy=multi-user.target
```

### Management

```bash
# Start
sudo systemctl start sigc

# Stop
sudo systemctl stop sigc

# Status
sudo systemctl status sigc

# Logs
journalctl -u sigc -f

# Enable on boot
sudo systemctl enable sigc
```

## Multiple Daemons

Run separate daemons for different purposes:

```bash
# Production daemon
sigc daemon --config sigc.prod.yaml --port 5555

# Paper trading daemon
sigc daemon --config sigc.paper.yaml --port 5556
```

## Resource Management

### Memory Limits

```yaml
daemon:
  limits:
    max_memory_mb: 4096
    gc_threshold_mb: 3072  # Trigger GC at 3GB
```

### CPU Limits

```yaml
daemon:
  limits:
    max_cpu_pct: 80
    worker_threads: 4
```

### Connection Pools

```yaml
daemon:
  connections:
    data_pool_size: 10
    broker_pool_size: 5
    timeout_seconds: 30
```

## Monitoring

### Prometheus Metrics

```yaml
daemon:
  metrics:
    enabled: true
    port: 9090
    path: /metrics
```

Exposed metrics:

```
sigc_daemon_uptime_seconds
sigc_daemon_memory_bytes
sigc_computation_duration_seconds
sigc_computation_total
sigc_computation_errors_total
sigc_positions_count
sigc_trades_total
```

## Troubleshooting

### Daemon Won't Start

```bash
# Check port availability
lsof -i :5555

# Check permissions
ls -la /var/run/sigc.pid

# Run in foreground for debugging
sigc daemon --foreground --log-level debug
```

### Connection Refused

```bash
# Check if daemon is running
sigc status

# Check RPC address
sigc status --address 127.0.0.1:5555
```

### High Memory Usage

```bash
# Check memory
sigc status --detailed

# Clear cache
sigc cache clear

# Restart daemon
sigc restart
```

## Best Practices

### 1. Use Systemd in Production

Provides automatic restart, logging, and resource management.

### 2. Set Resource Limits

```yaml
daemon:
  limits:
    max_memory_mb: 4096
    max_cpu_pct: 80
```

### 3. Enable Health Checks

```yaml
daemon:
  health:
    enabled: true
    interval_seconds: 30
```

### 4. Monitor Metrics

Set up Prometheus/Grafana for visibility.

### 5. Test Shutdown/Recovery

```bash
# Test graceful shutdown
sigc stop
sigc daemon

# Test crash recovery
kill -9 $(cat /var/run/sigc.pid)
# Daemon should restart via systemd
```

## Next Steps

- [Configuration](configuration.md) - Full configuration reference
- [Scheduling](scheduling.md) - Automated scheduling
- [Monitoring](monitoring.md) - Prometheus metrics
