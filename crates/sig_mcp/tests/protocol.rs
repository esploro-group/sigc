//! Drive the server over an in-memory pipe with raw JSON-RPC, the same bytes
//! an MCP client sends over stdio.

use rmcp::ServiceExt;
use serde_json::{json, Value};
use sig_mcp::SigcMcp;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

struct Client {
    w: tokio::io::WriteHalf<tokio::io::DuplexStream>,
    r: BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
    next_id: u64,
}

impl Client {
    async fn send(&mut self, v: Value) {
        let mut line = serde_json::to_vec(&v).unwrap();
        line.push(b'\n');
        self.w.write_all(&line).await.unwrap();
        self.w.flush().await.unwrap();
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await;
        loop {
            let mut buf = String::new();
            let n = self.r.read_line(&mut buf).await.unwrap();
            assert!(n > 0, "server closed the stream");
            let v: Value = serde_json::from_str(&buf).unwrap();
            if v.get("id") == Some(&json!(id)) {
                return v;
            }
        }
    }

    async fn call(&mut self, tool: &str, args: Value) -> (bool, String) {
        let resp = self
            .request("tools/call", json!({"name": tool, "arguments": args}))
            .await;
        let result = &resp["result"];
        assert!(result.is_object(), "no result: {resp}");
        let is_error = result["isError"].as_bool().unwrap_or(false);
        let text = result["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        (is_error, text)
    }
}

async fn start() -> Client {
    let (server_io, client_io) = tokio::io::duplex(1 << 20);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    tokio::spawn(async move {
        let svc = SigcMcp::new(root).serve(server_io).await.unwrap();
        let _ = svc.waiting().await;
    });
    let (r, w) = tokio::io::split(client_io);
    let mut c = Client {
        w,
        r: BufReader::new(r),
        next_id: 0,
    };
    let init = c
        .request(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "sig_mcp-test", "version": "0"}
            }),
        )
        .await;
    assert_eq!(init["result"]["serverInfo"]["name"], "sigc", "{init}");
    c.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
        .await;
    c
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_expected_tools() {
    let mut c = start().await;
    let resp = c.request("tools/list", json!({})).await;
    let tools = resp["result"]["tools"].as_array().expect("tools array");
    let mut names: Vec<String> = tools
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "check_strategy",
            "explain_operator",
            "get_example",
            "language_reference",
            "list_examples",
            "list_sessions",
            "run_backtest",
            "session_report",
            "start_session",
            "unseal_holdout"
        ]
    );
    for t in tools {
        let name = t["name"].as_str().unwrap();
        // Session tools and run_backtest (which records trials in a
        // session) write the ledger; unsealing cannot be undone.
        let writes = matches!(name, "run_backtest" | "start_session" | "unseal_holdout");
        assert_eq!(t["annotations"]["readOnlyHint"], !writes, "{name}");
        assert_eq!(
            t["annotations"]["destructiveHint"]
                .as_bool()
                .unwrap_or(false),
            name == "unseal_holdout",
            "{name}"
        );
        assert!(t["inputSchema"].is_object());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn check_backtest_and_reference_round_trip() {
    let mut c = start().await;

    let (err, text) = c
        .call(
            "check_strategy",
            json!({"path": "examples/leaky/future_return.sig"}),
        )
        .await;
    assert!(!err, "{text}");
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["ok"], false);
    assert!(v["rendered"]
        .as_str()
        .unwrap()
        .to_lowercase()
        .contains("look-ahead"));

    let (err, text) = c
        .call(
            "check_strategy",
            json!({"path": "examples/leaky/safe_momentum.sig"}),
        )
        .await;
    assert!(!err, "{text}");
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap()["ok"], true);

    let (err, text) = c
        .call(
            "run_backtest",
            json!({"path": "examples/realdata.sig", "trials": 5}),
        )
        .await;
    assert!(!err, "{text}");
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["dataset"]["kind"], "sample");
    assert_eq!(v["rigor"]["trials"], 5);
    assert!(v["metrics"]["sharpe_ratio"].as_f64().unwrap().is_finite());
    assert_eq!(v["weights"].as_array().unwrap().len(), 0);
    assert!(v["weights_total_rows"].as_u64().unwrap() > 0);
    assert!(v["weights_truncated"].as_bool().unwrap());
    assert!(!v["provenance_hash"].as_str().unwrap().is_empty());

    let (err, text) = c
        .call(
            "run_backtest",
            json!({
                "path": "examples/realdata.sig",
                "trials": 5,
                "max_weight_rows": 2,
            }),
        )
        .await;
    assert!(!err, "{text}");
    let rows: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(rows["weights"].as_array().unwrap().len(), 2);
    assert_eq!(rows["weights_total_rows"], v["weights_total_rows"]);
    assert!(rows["weights_truncated"].as_bool().unwrap());

    let (err, text) = c
        .call(
            "run_backtest",
            json!({"source": "nonsense", "dataset": "sample"}),
        )
        .await;
    assert!(err, "bad source should be a tool error: {text}");

    let (err, text) = c
        .call("explain_operator", json!({"name": "rolling_mean"}))
        .await;
    assert!(!err, "{text}");
    assert!(text.contains("rolling_mean(x, n)"));

    let (err, text) = c
        .call("list_examples", json!({"category": "volatility"}))
        .await;
    assert!(!err);
    assert!(text.contains("low_volatility"));

    let (err, text) = c
        .call("get_example", json!({"name": "low_volatility"}))
        .await;
    assert!(!err);
    assert!(text.starts_with("// strategies/volatility/low_volatility.sig"));

    let (err, text) = c.call("language_reference", json!({})).await;
    assert!(!err);
    assert!(text.contains("# sigc Language Reference"));

    let (err, _) = c
        .call("check_strategy", json!({"path": "Cargo.toml"}))
        .await;
    assert!(err, "non-.sig paths must be refused");
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_and_renders_prompts() {
    let mut c = start().await;
    let list = c.request("prompts/list", json!({})).await;
    let prompts = list["result"]["prompts"].as_array().expect("prompts array");
    let mut names: Vec<&str> = prompts
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["explain_result", "research_strategy", "review_strategy"]
    );
    for p in prompts {
        assert!(p["description"].as_str().is_some_and(|d| !d.is_empty()));
        let args = p["arguments"].as_array().expect("arguments array");
        assert!(!args.is_empty());
        for a in args {
            assert!(a["description"].as_str().is_some_and(|d| !d.is_empty()));
        }
    }

    let got = c
        .request(
            "prompts/get",
            json!({
                "name": "research_strategy",
                "arguments": {
                    "idea": "5-day reversal",
                    "holdout_start": "2024-04-01"
                }
            }),
        )
        .await;
    let text = got["result"]["messages"][0]["content"]["text"]
        .as_str()
        .expect("prompt text");
    assert!(text.contains("5-day reversal"));
    assert!(text.contains("2024-04-01"));
    assert!(text.contains("dataset: \"sample\""));

    let review = c
        .request(
            "prompts/get",
            json!({
                "name": "review_strategy",
                "arguments": { "path": "strategies/momentum/time_series_momentum.sig" }
            }),
        )
        .await;
    assert!(review["result"]["messages"][0]["content"]["text"]
        .as_str()
        .unwrap()
        .contains("time_series_momentum.sig"));

    let explain = c
        .request(
            "prompts/get",
            json!({
                "name": "explain_result",
                "arguments": { "session_id": "s123" }
            }),
        )
        .await;
    assert!(explain["result"]["messages"][0]["content"]["text"]
        .as_str()
        .unwrap()
        .contains("s123"));

    let missing = c
        .request(
            "prompts/get",
            json!({
                "name": "research_strategy",
                "arguments": { "idea": "5-day reversal" }
            }),
        )
        .await;
    assert!(missing["error"].is_object(), "expected error: {missing}");

    let unknown = c
        .request("prompts/get", json!({ "name": "no_such_prompt" }))
        .await;
    assert!(unknown["error"].is_object(), "expected error: {unknown}");

    // Single-pass substitution must not expand placeholder tokens inside user input.
    let literal = c
        .request(
            "prompts/get",
            json!({
                "name": "research_strategy",
                "arguments": {
                    "idea": "compare {dataset} against {holdout_start}",
                    "holdout_start": "2024-04-01"
                }
            }),
        )
        .await;
    let literal_text = literal["result"]["messages"][0]["content"]["text"]
        .as_str()
        .expect("literal prompt text");
    assert!(
        literal_text.contains("compare {dataset} against {holdout_start}"),
        "nested placeholders were expanded: {literal_text}"
    );
}

async fn start_with_ledger(ledger_dir: std::path::PathBuf) -> Client {
    let (server_io, client_io) = tokio::io::duplex(1 << 20);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    tokio::spawn(async move {
        let svc = SigcMcp::with_ledger_dir(root, ledger_dir)
            .serve(server_io)
            .await
            .unwrap();
        let _ = svc.waiting().await;
    });
    let (r, w) = tokio::io::split(client_io);
    let mut c = Client {
        w,
        r: BufReader::new(r),
        next_id: 0,
    };
    let init = c
        .request(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "sig_mcp-test", "version": "0"}
            }),
        )
        .await;
    assert_eq!(init["result"]["serverInfo"]["name"], "sigc", "{init}");
    assert!(
        init["result"]["capabilities"]["resources"].is_object(),
        "resources capability missing: {init}"
    );
    c.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
        .await;
    c
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_and_reads_resources_and_blocks_traversal() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base = std::env::temp_dir().join(format!("sigc-mcp-res-{nonce}"));
    let ledger_dir = base.join("ledger");
    std::fs::create_dir_all(&ledger_dir).unwrap();
    // Place an unrelated file outside the ledger dir to verify traversal is blocked.
    let secret_path = base.join("secret.jsonl");
    std::fs::write(&secret_path, "{\"secret\":true}\n").unwrap();

    let mut c = start_with_ledger(ledger_dir.clone()).await;

    // Create one real session via start_session so its ledger exists.
    let (err, text) = c
        .call("start_session", json!({"name": "resource-test"}))
        .await;
    assert!(!err, "{text}");
    let sid = serde_json::from_str::<Value>(&text).unwrap()["session_id"]
        .as_str()
        .unwrap()
        .to_string();

    // Unrelated non-session file inside ledger_dir must not be listed as a session.
    std::fs::write(ledger_dir.join("notes.txt"), "ignore me").unwrap();

    let list = c.request("resources/list", json!({})).await;
    let resources = list["result"]["resources"]
        .as_array()
        .expect("resources array");
    let uris: Vec<&str> = resources
        .iter()
        .map(|r| r["uri"].as_str().unwrap())
        .collect();
    assert!(uris.contains(&"sigc://reference/language"));
    assert!(uris.contains(&"sigc://reference/operators"));
    assert!(uris.contains(&"sigc://guide/agents"));
    assert!(uris.contains(&"sigc://examples/volatility/low_volatility"));
    assert!(uris.contains(&format!("sigc://sessions/{sid}").as_str()));
    assert!(uris.contains(&format!("sigc://sessions/{sid}/report").as_str()));
    assert!(!uris.iter().any(|u| u.contains("notes.txt")));
    assert!(!uris.iter().any(|u| u.contains("secret")));

    let templates = c.request("resources/templates/list", json!({})).await;
    let tpl_uris: Vec<&str> = templates["result"]["resourceTemplates"]
        .as_array()
        .expect("resourceTemplates array")
        .iter()
        .map(|t| t["uriTemplate"].as_str().unwrap())
        .collect();
    assert!(tpl_uris.contains(&"sigc://examples/{category}/{name}"));
    assert!(tpl_uris.contains(&"sigc://sessions/{session_id}"));
    assert!(tpl_uris.contains(&"sigc://sessions/{session_id}/report"));

    // Read parity: language_reference, get_example, session_report match tools.
    let (_, tool_ref) = c.call("language_reference", json!({})).await;
    let res_ref = c
        .request(
            "resources/read",
            json!({"uri": "sigc://reference/language"}),
        )
        .await;
    assert_eq!(
        res_ref["result"]["contents"][0]["text"].as_str().unwrap(),
        tool_ref
    );

    let res_ops = c
        .request(
            "resources/read",
            json!({"uri": "sigc://reference/operators"}),
        )
        .await;
    assert!(res_ops["result"]["contents"][0]["text"]
        .as_str()
        .unwrap()
        .contains("rolling_mean"));

    let res_guide = c
        .request("resources/read", json!({"uri": "sigc://guide/agents"}))
        .await;
    assert!(res_guide["result"]["contents"][0]["text"]
        .as_str()
        .unwrap()
        .contains("sigc"));

    let (_, tool_ex) = c
        .call("get_example", json!({"name": "low_volatility"}))
        .await;
    let res_ex = c
        .request(
            "resources/read",
            json!({"uri": "sigc://examples/volatility/low_volatility"}),
        )
        .await;
    assert_eq!(
        res_ex["result"]["contents"][0]["text"].as_str().unwrap(),
        tool_ex
    );

    let ledger_path = ledger_dir.join(format!("{sid}.jsonl"));
    let before_bytes = std::fs::read(&ledger_path).unwrap();
    let res_ledger = c
        .request(
            "resources/read",
            json!({"uri": format!("sigc://sessions/{sid}")}),
        )
        .await;
    let ledger_text = res_ledger["result"]["contents"][0]["text"]
        .as_str()
        .unwrap();
    assert!(ledger_text.contains("session_started"));
    assert_eq!(
        std::fs::read(&ledger_path).unwrap(),
        before_bytes,
        "reading a session resource must not mutate the ledger"
    );

    let (_, tool_rep) = c.call("session_report", json!({"session_id": sid})).await;
    let res_rep = c
        .request(
            "resources/read",
            json!({"uri": format!("sigc://sessions/{sid}/report")}),
        )
        .await;
    assert_eq!(
        res_rep["result"]["contents"][0]["text"].as_str().unwrap(),
        tool_rep
    );

    // Unknown and crafted traversal / absolute-path URIs must all error.
    let abs_secret = secret_path.display().to_string();
    let bad_uris = [
        "sigc://sessions/..",
        "sigc://sessions/../secret",
        "sigc://sessions/../../etc/passwd",
        "sigc://sessions//etc/passwd",
        "sigc://sessions/foo%2f..%2fsecret",
        "sigc://sessions/no_such_session",
        "sigc://examples/no_cat/no_name",
        "sigc://no_such/resource",
    ];
    for uri in bad_uris {
        let resp = c.request("resources/read", json!({"uri": uri})).await;
        assert!(
            resp["error"].is_object(),
            "expected error for '{uri}', got: {resp}"
        );
    }
    let abs_uri = format!("sigc://sessions/{abs_secret}");
    let abs_resp = c.request("resources/read", json!({"uri": abs_uri})).await;
    assert!(
        abs_resp["error"].is_object(),
        "expected error for absolute-path URI '{abs_uri}', got: {abs_resp}"
    );
    let abs_report_uri = format!("sigc://sessions/{abs_secret}/report");
    let abs_report_resp = c
        .request("resources/read", json!({"uri": abs_report_uri}))
        .await;
    assert!(
        abs_report_resp["error"].is_object(),
        "expected error for absolute-path report URI '{abs_report_uri}', got: {abs_report_resp}"
    );

    let _ = std::fs::remove_dir_all(&base);
}
