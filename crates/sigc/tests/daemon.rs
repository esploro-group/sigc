//! End-to-end tests for `sigc daemon` access control (issue #51).
//!
//! Each test starts the real binary on a free loopback port and talks to it
//! over nng with raw JSON, so the wire format is tested too.

use nng::options::{Options, RecvTimeout, SendTimeout};
use nng::{Protocol, Socket};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const RUN_TOKEN: &str = "run-token-for-tests-0001";
const ADMIN_TOKEN: &str = "admin-token-for-tests-0001";
const COMPILE_TOKEN: &str = "compile-token-for-tests-01";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn scratch_dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("daemon-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A running daemon; killed on drop if a test fails half way.
struct DaemonProc {
    child: Child,
    addr: String,
    log: PathBuf,
}

impl Drop for DaemonProc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn sigc(dir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sigc"));
    cmd.current_dir(repo_root())
        // Keep the daemon's cache out of the user's cache directory.
        .env("XDG_CACHE_HOME", dir.join("cache"))
        .env("HOME", dir)
        .env("RUST_LOG", "info")
        .env_remove("SIGC_TOKEN");
    cmd
}

fn start_daemon(name: &str, extra: &[&str]) -> DaemonProc {
    let dir = scratch_dir(name);
    let addr = format!("tcp://127.0.0.1:{}", free_port());
    let log = dir.join("daemon.log");
    let child = sigc(&dir)
        .args(["daemon", "--workers", "1", "--listen", &addr])
        .args(extra)
        .stdout(std::fs::File::create(&log).unwrap())
        .stderr(std::fs::File::create(dir.join("daemon.err")).unwrap())
        .spawn()
        .unwrap();
    let daemon = DaemonProc { child, addr, log };
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(resp) = try_send(&daemon.addr, &json!({"type": "Ping"})) {
            assert_eq!(resp["type"], "Pong");
            return daemon;
        }
        assert!(
            Instant::now() < deadline,
            "daemon did not start: {:?}",
            std::fs::read_to_string(&daemon.log)
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn try_send(addr: &str, msg: &Value) -> Result<Value, String> {
    let socket = Socket::new(Protocol::Req0).map_err(|e| e.to_string())?;
    socket
        .set_opt::<SendTimeout>(Some(Duration::from_secs(2)))
        .unwrap();
    socket
        .set_opt::<RecvTimeout>(Some(Duration::from_secs(30)))
        .unwrap();
    socket.dial(addr).map_err(|e| e.to_string())?;
    socket
        .send(serde_json::to_vec(msg).unwrap().as_slice())
        .map_err(|(_, e)| e.to_string())?;
    let reply = socket.recv().map_err(|e| e.to_string())?;
    Ok(serde_json::from_slice(&reply).unwrap())
}

fn send(addr: &str, msg: Value) -> Value {
    try_send(addr, &msg).unwrap()
}

fn assert_refused(resp: &Value, needle: &str) {
    assert_eq!(
        resp["type"], "Error",
        "expected an Error response, got {resp}"
    );
    let message = resp["message"].as_str().unwrap();
    assert!(
        message.contains(needle),
        "'{message}' should contain '{needle}'"
    );
}

fn line_token_file(dir: &Path) -> PathBuf {
    let path = dir.join("tokens.txt");
    std::fs::write(
        &path,
        format!("# token scopes\n{RUN_TOKEN} run\n{ADMIN_TOKEN} admin\n{COMPILE_TOKEN} compile\n"),
    )
    .unwrap();
    path
}

fn shutdown_and_wait(mut daemon: DaemonProc) -> String {
    let resp = send(
        &daemon.addr,
        json!({"type": "Shutdown", "token": ADMIN_TOKEN}),
    );
    assert_eq!(resp["type"], "Shutdown");
    let deadline = Instant::now() + Duration::from_secs(10);
    while daemon.child.try_wait().unwrap().is_none() {
        assert!(
            Instant::now() < deadline,
            "daemon did not exit after Shutdown"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    std::fs::read_to_string(&daemon.log).unwrap()
}

fn strategy(data_path: &str) -> String {
    format!(
        r#"data:
  prices: load csv from "{data_path}"

signal momentum:
  r = ret(prices, periods=10)
  emit zscore(r)

portfolio main:
  weights = rank(momentum).long_short(top=0.2, bottom=0.2)
  backtest from 2024-01-01 to 2024-12-31
"#
    )
}

#[test]
fn missing_or_wrong_token_is_refused_and_logged() {
    let dir = scratch_dir("auth-files");
    let toml = dir.join("tokens.toml");
    std::fs::write(
        &toml,
        format!(
            "[[token]]\ntoken = \"{RUN_TOKEN}\"\nscopes = [\"run\"]\n\n\
             [[token]]\ntoken = \"{ADMIN_TOKEN}\"\nscopes = [\"admin\"]\n"
        ),
    )
    .unwrap();
    let daemon = start_daemon("auth", &["--token-file", toml.to_str().unwrap()]);
    let addr = daemon.addr.clone();

    // Ping stays open for health checks.
    assert_eq!(send(&addr, json!({"type": "Ping"}))["type"], "Pong");

    // No token, or a wrong one: refused.
    assert_refused(&send(&addr, json!({"type": "Status"})), "requires a token");
    assert_refused(
        &send(
            &addr,
            json!({"type": "Status", "token": "not-a-real-token-123"}),
        ),
        "invalid token",
    );
    assert_refused(
        &send(
            &addr,
            json!({"type": "Compile", "source": strategy("x.csv")}),
        ),
        "requires a token",
    );
    assert_refused(
        &send(&addr, json!({"type": "Shutdown"})),
        "requires a token",
    );

    // A valid token works.
    assert_eq!(
        send(&addr, json!({"type": "Status", "token": RUN_TOKEN}))["type"],
        "Status"
    );

    // The `sigc request` client: refused without a token, accepted with
    // --token-file or SIGC_TOKEN.
    let client_token = dir.join("run-token");
    std::fs::write(&client_token, format!("{RUN_TOKEN}\n")).unwrap();
    let out = sigc(&dir)
        .args(["request", "--addr", &addr, "status"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "status without a token should fail");
    assert!(String::from_utf8_lossy(&out.stderr).contains("requires a token"));
    let out = sigc(&dir)
        .args([
            "request",
            "--addr",
            &addr,
            "--token-file",
            client_token.to_str().unwrap(),
            "status",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("Daemon Status"));
    let out = sigc(&dir)
        .args(["request", "--addr", &addr, "status"])
        .env("SIGC_TOKEN", RUN_TOKEN)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let log = shutdown_and_wait(daemon);
    assert!(
        log.contains("Rejected Status request"),
        "refusals should be logged:\n{log}"
    );
    assert!(
        !log.contains("not-a-real-token-123"),
        "tokens must not be logged"
    );
}

#[test]
fn run_scoped_token_cannot_shutdown() {
    let dir = scratch_dir("scope-files");
    let tokens = line_token_file(&dir);
    let daemon = start_daemon("scope", &["--token-file", tokens.to_str().unwrap()]);
    let addr = daemon.addr.clone();

    assert_refused(
        &send(&addr, json!({"type": "Shutdown", "token": RUN_TOKEN})),
        "'admin' scope",
    );
    assert_refused(
        &send(&addr, json!({"type": "Shutdown", "token": COMPILE_TOKEN})),
        "'admin' scope",
    );
    assert_refused(
        &send(
            &addr,
            json!({"type": "Run", "source": strategy("x.csv"), "token": COMPILE_TOKEN}),
        ),
        "'run' scope",
    );
    let compiled = send(
        &addr,
        json!({"type": "Compile", "source": strategy("x.csv"), "token": COMPILE_TOKEN}),
    );
    assert_eq!(compiled["type"], "CompileResult");

    // Still running after the refused Shutdown.
    assert_eq!(send(&addr, json!({"type": "Ping"}))["type"], "Pong");
    shutdown_and_wait(daemon);
}

#[test]
fn non_loopback_refused_without_tokens() {
    for listen in [
        "tcp://0.0.0.0:{port}",
        "tcp://[::]:{port}",
        "tcp://*:{port}",
    ] {
        let dir = scratch_dir("bind");
        let listen = listen.replace("{port}", &free_port().to_string());
        let mut child = sigc(&dir)
            .args(["daemon", "--workers", "1", "--listen", &listen])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                panic!("daemon kept running on {listen} without tokens");
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let out = child.wait_with_output().unwrap();
        assert!(!status.success(), "{listen} should be refused");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("refusing to listen"), "{listen}: {stderr}");
    }
}

#[test]
fn run_refuses_data_outside_default_allow_list() {
    // With tokens and no --allow-data: working directory only, no URLs.
    let dir = scratch_dir("data-default-files");
    let tokens = line_token_file(&dir);
    let daemon = start_daemon("data-default", &["--token-file", tokens.to_str().unwrap()]);
    let addr = daemon.addr.clone();
    let run = |path: &str| {
        send(
            &addr,
            json!({"type": "Run", "source": strategy(path), "token": RUN_TOKEN}),
        )
    };

    for path in [
        "/etc/passwd",
        "../outside.csv",
        "https://data.example.com/prices.csv",
        "s3://bucket/prices.parquet",
    ] {
        assert_refused(&run(path), "allow-list");
    }
    // Inside the working directory: allowed (the run itself may succeed or
    // fail for other reasons, but it is not refused).
    assert_eq!(
        run("docs/examples/data/sample_prices.csv")["type"],
        "RunResult"
    );
    shutdown_and_wait(daemon);
}

#[test]
fn run_refuses_data_outside_explicit_allow_list() {
    let dir = scratch_dir("data-explicit-files");
    let tokens = line_token_file(&dir);
    let daemon = start_daemon(
        "data-explicit",
        &[
            "--token-file",
            tokens.to_str().unwrap(),
            "--allow-data",
            "docs/examples/data",
            "--allow-data",
            "https://data.example.com/prices/",
        ],
    );
    let addr = daemon.addr.clone();
    let run = |path: &str| {
        send(
            &addr,
            json!({"type": "Run", "source": strategy(path), "token": RUN_TOKEN}),
        )
    };

    assert_refused(&run("data/prices.csv"), "allow-list");
    assert_refused(
        &run("docs/examples/data/../../../data/prices.csv"),
        "allow-list",
    );
    assert_refused(
        &run("https://data.example.com/other/prices.csv"),
        "allow-list",
    );
    assert_refused(
        &run("https://data.example.com.evil.net/prices/x.csv"),
        "allow-list",
    );
    assert_eq!(
        run("docs/examples/data/sample_prices.csv")["type"],
        "RunResult"
    );
    shutdown_and_wait(daemon);
}
