//! MCP revision 2026-07-28 conformance, driven through the real binary's
//! stdio entry point. Every assertion here spawns `gladius mcp` and speaks
//! newline-delimited JSON-RPC; no handler is called in-process.

use std::io::{BufRead, BufReader, Write};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use serde_json::{json, Value};

const MODERN: &str = "2026-07-28";

fn modern_meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": MODERN,
        "io.modelcontextprotocol/clientCapabilities": {}
    })
}

struct Client {
    stdin: ChildStdin,
    rx: Receiver<String>,
    next_id: i64,
    child: Child,
}

impl Client {
    fn spawn() -> Self {
        let bin = env!("CARGO_BIN_EXE_gladius");
        let mut cmd = Command::new(bin);
        cmd.arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        let mut child = cmd.spawn().expect("spawn gladius mcp");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = child.stdout.take().expect("stdout");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) => {
                        let _ = tx.send(line.trim_end().to_string());
                    }
                    Err(_) => break,
                }
            }
        });
        Client {
            stdin,
            rx,
            next_id: 1,
            child,
        }
    }

    fn send(&mut self, frame: &Value) {
        writeln!(self.stdin, "{frame}").expect("write frame");
        self.stdin.flush().expect("flush frame");
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let frame = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.send(&frame);
        let line = self
            .rx
            .recv_timeout(Duration::from_secs(15))
            .unwrap_or_else(|_| panic!("timeout waiting for {method}"));
        let resp: Value = serde_json::from_str(&line)
            .unwrap_or_else(|_| panic!("bad JSON reply for {method}: {line}"));
        assert_eq!(resp.get("id"), Some(&json!(id)), "id echo for {method}");
        resp
    }

    fn result(&mut self, method: &str, params: Value) -> Value {
        let resp = self.request(method, params);
        assert!(resp.get("error").is_none(), "{method} error: {resp}");
        resp.get("result").cloned().unwrap_or(Value::Null)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

/// Changelog major 1, 5: https://modelcontextprotocol.io/specification/2026-07-28/changelog
/// "remove the initialize/notifications/initialized handshake", "Remove ping,
/// logging/setLevel". They are absent methods, not silent compatibility aliases.
#[test]
fn removed_methods_are_method_not_found() {
    let mut c = Client::spawn();
    for method in ["initialize", "ping", "logging/setLevel"] {
        let resp = c.request(method, json!({"_meta": modern_meta()}));
        assert_eq!(
            resp.get("error").and_then(|e| e.get("code")),
            Some(&json!(-32601)),
            "{method} must be method not found: {resp}"
        );
    }
    c.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    assert!(
        c.rx.recv_timeout(Duration::from_millis(500)).is_err(),
        "notifications/initialized must be silent"
    );
}

/// Existing users on 2025-06-18/2025-11-25 (and clients with no declared
/// version) keep the baseline handshake, ping and response shapes.
#[test]
fn legacy_clients_keep_baseline_protocol() {
    let mut c = Client::spawn();
    for version in ["2025-06-18", "2025-11-25"] {
        let init = c.result("initialize", json!({"protocolVersion": version}));
        assert_eq!(init.get("protocolVersion"), Some(&json!(version)), "legacy echo: {init}");
        let pong = c.result("ping", json!({}));
        assert_eq!(pong, json!({}), "legacy ping: {pong}");
    }
    let init = c.result("initialize", json!({}));
    assert_eq!(init.get("protocolVersion"), Some(&json!("2025-11-25")), "no-version echo: {init}");
    c.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    assert!(c.rx.recv_timeout(Duration::from_millis(500)).is_err(), "initialized notification stays silent");
    let list = c.result("tools/list", json!({}));
    assert!(list.get("resultType").is_none(), "legacy tools/list baseline shape: {list}");
    for method in ["initialize", "ping"] {
        let resp = c.request(method, json!({"_meta": modern_meta()}));
        assert_eq!(resp.get("error").and_then(|e| e.get("code")), Some(&json!(-32601)), "modern {method}: {resp}");
    }
}

/// Basic > General fields > _meta: protocolVersion and clientCapabilities are
/// required on every request; "the server MUST reject it with ... -32602".
/// https://modelcontextprotocol.io/specification/2026-07-28/basic
#[test]
fn modern_request_without_client_capabilities_is_invalid_params() {
    let mut c = Client::spawn();
    let resp = c.request(
        "tools/list",
        json!({"_meta": {"io.modelcontextprotocol/protocolVersion": MODERN}}),
    );
    assert_eq!(
        resp.get("error").and_then(|e| e.get("code")),
        Some(&json!(-32602)),
        "modern request missing clientCapabilities must be -32602: {resp}"
    );
    for params in [
        json!({"_meta": {"io.modelcontextprotocol/clientCapabilities": {}}}),
        json!({"_meta": {}}),
    ] {
        let resp = c.request("tools/list", params);
        assert!(resp.get("error").is_none(), "no declared version keeps legacy tolerance: {resp}");
    }
}

/// Changelog major 8 + minor 5; caching "MUST include caching hints on results
/// with resultType: complete" from server/discover, tools/list, resources/list,
/// resources/read. https://modelcontextprotocol.io/specification/2026-07-28/server/utilities/caching
#[test]
fn cacheable_results_carry_result_type_and_hints() {
    let mut c = Client::spawn();
    let discover = c.result("server/discover", json!({"_meta": modern_meta()}));
    let list = c.result("tools/list", json!({"_meta": modern_meta()}));
    let resources = c.result("resources/list", json!({"_meta": modern_meta()}));
    assert!(
        list.get("tools")
            .and_then(Value::as_array)
            .is_some_and(|t| !t.is_empty()),
        "tools/list has tools: {list}"
    );

    for (method, result) in [
        ("server/discover", &discover),
        ("tools/list", &list),
        ("resources/list", &resources),
    ] {
        assert_eq!(
            result.get("resultType"),
            Some(&json!("complete")),
            "{method}: {result}"
        );
        assert!(
            result.get("ttlMs").and_then(Value::as_u64).is_some(),
            "{method} ttlMs must be a non-negative integer: {result}"
        );
        assert!(
            matches!(
                result.get("cacheScope").and_then(Value::as_str),
                Some("public" | "private")
            ),
            "{method} cacheScope: {result}"
        );
    }
    assert_eq!(
        discover.get("cacheScope"),
        list.get("cacheScope"),
        "cacheScope must agree across results"
    );

    // The advertised skill resource is a real resources/read target; it is
    // cacheable too, so it must carry the same hints.
    let read = c.result(
        "resources/read",
        json!({"uri": "skill://sessions/SKILL.md", "_meta": modern_meta()}),
    );
    assert_eq!(
        read.get("resultType"),
        Some(&json!("complete")),
        "resources/read: {read}"
    );
    assert!(
        read.get("ttlMs").and_then(Value::as_u64).is_some(),
        "resources/read ttlMs: {read}"
    );
    assert_eq!(
        read.get("cacheScope"),
        Some(&json!("private")),
        "resources/read cacheScope: {read}"
    );
}

/// Versioning: only the declared revision is supported; an unknown version is
/// -32022 with data.supported listing exactly that revision.
#[test]
fn supported_versions_are_modern_only() {
    let mut c = Client::spawn();
    let discover = c.result("server/discover", json!({"_meta": modern_meta()}));
    assert_eq!(
        discover.get("supportedVersions"),
        Some(&json!([MODERN])),
        "supportedVersions: {discover}"
    );
    let resp = c.request(
        "tools/list",
        json!({"_meta": {
            "io.modelcontextprotocol/protocolVersion": "2025-11-25",
            "io.modelcontextprotocol/clientCapabilities": {}
        }}),
    );
    assert_eq!(
        resp.get("error").and_then(|e| e.get("code")),
        Some(&json!(-32022)),
        "legacy version must be unsupported: {resp}"
    );
    assert_eq!(
        resp.get("error")
            .and_then(|e| e.get("data"))
            .and_then(|d| d.get("supported")),
        Some(&json!([MODERN])),
        "data.supported: {resp}"
    );
}

/// The documented gate is a checker, not a server handler. Spec schema:
/// "Tool arguments are always JSON objects, so type: object is required at the
/// root. Beyond that, any JSON Schema 2020-12 keyword may appear alongside type
/// including composition keywords (oneOf, anyOf, allOf, not).
/// https://modelcontextprotocol.io/specification/2026-07-28/schema
/// A real stdio fixture process emits a root oneOf; the gate must accept it.
#[test]
fn gate_accepts_root_combinators_in_input_schema() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let script = root.join("scripts/mcp-conformance.mjs");
    let fixture = root.join("tests/fixtures/mcp-root-combinator-server.mjs");
    let cmd_file = std::env::temp_dir().join(format!(
        "gladius-mcp-root-combinator-{}-{}.json",
        std::process::id(),
        MODERN.replace('-', "")
    ));
    let argv = json!(["node", fixture.to_string_lossy()]);
    std::fs::write(&cmd_file, argv.to_string()).expect("write cmd file");

    let out = Command::new("node")
        .arg(&script)
        .arg("--cmd-file")
        .arg(&cmd_file)
        .current_dir(&root)
        .output()
        .expect("run mcp-conformance gate");
    let _ = std::fs::remove_file(&cmd_file);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "gate rejected a spec-legal root oneOf: exit {:?}, stdout={stdout}, stderr={stderr}",
        out.status.code()
    );
}
