//! S2.3: one bounded budget per call, and a typed cancel (SPEC.md §6).
//!
//! A wedged renderer must not hold the execution lock past a budget, and a
//! client cancel must be answered immediately (the restore keeps running
//! behind the answer) instead of leaving the caller in silence.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

fn fixture(name: &str) -> String {
    let p = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    #[cfg(windows)]
    let p = p.replace('\\', "/");
    format!("file:///{p}")
}

fn scratch(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gladius-s23-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

struct Client {
    stdin: ChildStdin,
    rx: Receiver<String>,
    next_id: i64,
    child: Child,
}

impl Client {
    fn spawn(envs: &[(&str, &str)]) -> Self {
        let bin = env!("CARGO_BIN_EXE_gladius");
        let mut cmd = Command::new(bin);
        cmd.arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (k, v) in envs {
            cmd.env(k, v);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        let mut child = cmd.spawn().expect("spawn gladius mcp");
        let stdin = child.stdin.take().expect("child stdin");
        let stdout: ChildStdout = child.stdout.take().expect("child stdout");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                match r.read_line(&mut line) {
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

    fn send(&mut self, v: &Value) {
        let line = v.to_string();
        writeln!(self.stdin, "{line}").expect("write stdin");
        self.stdin.flush().expect("flush stdin");
    }

    fn next(&self, dur: Duration) -> Option<Value> {
        match self.rx.recv_timeout(dur) {
            Ok(line) => Some(
                serde_json::from_str(&line)
                    .unwrap_or_else(|_| panic!("non-JSON stdout line from server: {line:?}")),
            ),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                panic!("stdout channel disconnected (server gone)")
            }
        }
    }

    /// The next frame whose `id` is `id`, ignoring other frames (a cancel
    /// answer and a later response can interleave), up to `dur`.
    fn wait_id(&self, id: &Value, dur: Duration, what: &str) -> Value {
        let end = Instant::now() + dur;
        loop {
            let now = Instant::now();
            assert!(now < end, "timeout waiting for id {id} ({what})");
            if let Some(v) = self.next(end - now) {
                if v.get("id") == Some(id) {
                    return v;
                }
            }
        }
    }

    fn call_id(&mut self, id: Value, name: &str, args: Value) {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": name, "arguments": args}}));
    }

    fn call(&mut self, name: &str, args: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.call_id(json!(id), name, args);
        let resp = self.wait_id(&json!(id), Duration::from_secs(120), name);
        assert!(resp.get("error").is_none(), "{name} protocol error: {resp}");
        resp.get("result").cloned().unwrap_or(Value::Null)
    }

    fn initialize(&mut self) {
        let id = json!(0);
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": "initialize",
            "params": {"protocolVersion": "2025-06-18"}}));
        let init = self.wait_id(&id, Duration::from_secs(30), "initialize");
        assert!(init.get("error").is_none(), "initialize: {init}");
    }
}

fn code_of(v: &Value) -> String {
    v.pointer("/structuredContent/code")
        .and_then(|c| c.as_str())
        .unwrap_or("<none>")
        .to_string()
}

fn reason_of(v: &Value) -> String {
    v.pointer("/structuredContent/reason")
        .and_then(|c| c.as_str())
        .unwrap_or("<none>")
        .to_string()
}

/// S2.3 (a): a wedged `Runtime.evaluate` returns inside `_budgetMs` with a
/// typed `timeout`/`budget_exceeded`, and the execution lock is free
/// afterwards (a lock-taking call works).
#[test]
fn a_wedged_call_returns_typed_timeout_and_frees_the_lock() {
    let mut c = Client::spawn(&[]);
    c.initialize();
    let nav = c.call("navigate", json!({"url": fixture("wedge.html")}));
    assert!(nav.get("isError").is_none(), "navigate ok: {nav}");

    c.call_id(
        json!(10),
        "evaluate",
        json!({"expression": "window.wedge(6000)", "_budgetMs": 2000}),
    );
    let t0 = Instant::now();
    let timed_out = c.wait_id(&json!(10), Duration::from_secs(30), "wedged evaluate");
    let elapsed = t0.elapsed();
    assert!(
        elapsed < Duration::from_secs(4),
        "the wedged call returned inside its budget ({elapsed:?})"
    );
    let result = timed_out.get("result").cloned().unwrap_or(Value::Null);
    assert!(
        result.get("isError").and_then(|v| v.as_bool()) == Some(true),
        "the timeout is a tool failure, not a protocol error: {timed_out}"
    );
    assert_eq!(
        code_of(&result),
        "timeout",
        "the budget answer is typed timeout: {timed_out}"
    );
    assert_eq!(
        reason_of(&result),
        "budget_exceeded",
        "the reason is budget_exceeded: {timed_out}"
    );
    assert_eq!(
        result
            .pointer("/structuredContent/tool")
            .and_then(|v| v.as_str()),
        Some("evaluate"),
        "the answer names the tool: {timed_out}"
    );
    assert_eq!(
        result
            .pointer("/structuredContent/budgetMs")
            .and_then(|v| v.as_u64()),
        Some(2000),
        "the answer names the budget: {timed_out}"
    );

    let again = c.call("evaluate", json!({"expression": "1 + 1"}));
    assert!(
        again.get("isError").is_none(),
        "the exec lock is free after a budget timeout: {again}"
    );
    assert_eq!(
        again.pointer("/structuredContent/value"),
        Some(&json!(2)),
        "the page answers again: {again}"
    );
    let snap = c.call("snapshot", json!({}));
    assert!(
        snap.get("isError").is_none(),
        "snapshot after timeout: {snap}"
    );

    let _ = c.call("close", json!({}));
    drop(c.stdin);
    let mut child = c.child;
    for _ in 0..100 {
        match child.try_wait() {
            Ok(Some(status)) => {
                assert!(status.success(), "server exit status: {status}");
                return;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => panic!("try_wait: {e}"),
        }
    }
    child.kill().ok();
    panic!("server did not exit after stdin EOF");
}

/// Loopback HTTP server for the critical-wedge fixture: it answers every
/// request with a tiny page EXCEPT the `/never*` paths, which it accepts and
/// never answers. Those are the pending image loads that hold a deterministic
/// capture's settle wait open (the settle race gives each image 3 s and the
/// outer `SETTLE_CAP` bounds the phase at 5 s). The page itself is served from
/// the same origin, so no mixed-content rule can refuse the images.
fn start_loopback() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("loopback addr").port();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut s) = conn else { break };
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let mut req = Vec::new();
                if let Ok(n) = s.read(&mut buf) {
                    req.extend_from_slice(&buf[..n]);
                }
                let text = String::from_utf8_lossy(&req);
                let path = text.split_whitespace().nth(1).unwrap_or("/").to_string();
                if path.starts_with("/never") {
                    std::thread::sleep(Duration::from_secs(120));
                    return;
                }
                let body = "<!doctype html><html><body><p>settle wedge</p></body></html>";
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = s.flush();
            });
        }
    });
    port
}

/// S2.3 (c): the budget releases the exec lock AND the semaphore permit even
/// when the wedged call is a CRITICAL one - a deterministic capture stuck in
/// its settle phase, which holds the section gate as well as the exec lock.
///
/// The wedge is deterministic: two images whose requests are accepted and never
/// answered keep the settle wait open until `SETTLE_CAP` (5 s), and the call is
/// given a 2 s budget, so the budget fires inside the settle wait. The
/// assertions that follow are what the defect breaks: a read-only `snapshot`
/// (positive control: the engine is still usable), an exec-locked `evaluate`
/// (the lock must be free) and four concurrent calls (all four permits must be
/// free, otherwise the fourth is refused `-32603 Server busy`).
#[test]
fn a_wedged_critical_call_returns_typed_timeout_and_frees_the_lock() {
    let port = start_loopback();
    let mut c = Client::spawn(&[]);
    c.initialize();
    let nav = c.call(
        "navigate",
        json!({"url": format!("http://127.0.0.1:{port}/page")}),
    );
    assert!(nav.get("isError").is_none(), "navigate ok: {nav}");

    let inject = format!(
        "(() => {{ for (let i = 0; i < 2; i++) {{ const img = \
         document.createElement('img'); img.src = 'http://127.0.0.1:{port}/never' + i + \
         '.png'; document.body.appendChild(img); }} return document.images.length; }})()"
    );
    let injected = c.call("evaluate", json!({"expression": inject}));
    assert_eq!(
        injected.pointer("/structuredContent/value"),
        Some(&json!(2)),
        "both pending images are in the document: {injected}"
    );

    c.call_id(
        json!(10),
        "screenshot",
        json!({"deterministic": true, "_budgetMs": 2000}),
    );
    let t0 = Instant::now();
    let timed_out = c.wait_id(&json!(10), Duration::from_secs(30), "wedged capture");
    let elapsed = t0.elapsed();
    assert!(
        elapsed < Duration::from_secs(4),
        "the wedged capture returned inside its budget ({elapsed:?})"
    );
    let result = timed_out.get("result").cloned().unwrap_or(Value::Null);
    assert!(
        result.get("isError").and_then(|v| v.as_bool()) == Some(true),
        "the timeout is a tool failure, not a protocol error: {timed_out}"
    );
    assert_eq!(
        code_of(&result),
        "timeout",
        "the budget answer is typed timeout: {timed_out}"
    );
    assert_eq!(
        reason_of(&result),
        "budget_exceeded",
        "the reason is budget_exceeded: {timed_out}"
    );
    assert_eq!(
        result
            .pointer("/structuredContent/tool")
            .and_then(|v| v.as_str()),
        Some("screenshot"),
        "the answer names the tool: {timed_out}"
    );
    assert_eq!(
        result
            .pointer("/structuredContent/budgetMs")
            .and_then(|v| v.as_u64()),
        Some(2000),
        "the answer names the budget: {timed_out}"
    );

    let t1 = Instant::now();
    c.call_id(json!(11), "snapshot", json!({}));
    let snap = c.wait_id(
        &json!(11),
        Duration::from_secs(10),
        "snapshot after timeout",
    );
    let snap_latency = t1.elapsed();
    assert!(
        snap.get("error").is_none(),
        "snapshot is not a protocol error: {snap}"
    );
    assert!(
        snap_latency < Duration::from_secs(2),
        "snapshot after the budget timeout ({snap_latency:?})"
    );

    let t2 = Instant::now();
    c.call_id(json!(12), "evaluate", json!({"expression": "1 + 1"}));
    let ev = c.wait_id(
        &json!(12),
        Duration::from_secs(10),
        "evaluate after timeout",
    );
    let ev_latency = t2.elapsed();
    assert!(
        ev.get("error").is_none(),
        "the exec lock is free after a budget timeout: {ev}"
    );
    assert_eq!(
        ev.pointer("/result/structuredContent/value"),
        Some(&json!(2)),
        "the page answers again: {ev}"
    );
    assert!(
        ev_latency < Duration::from_secs(10),
        "an exec-locked call ran after the wedged capture restored ({ev_latency:?})"
    );

    for id in 20..24 {
        c.call_id(
            json!(id),
            "wait_for",
            json!({"expression": "false", "ms": 3000}),
        );
    }
    let mut got: std::collections::HashMap<i64, Value> = std::collections::HashMap::new();
    let end = Instant::now() + Duration::from_secs(30);
    while got.len() < 4 {
        let now = Instant::now();
        assert!(
            now < end,
            "timeout waiting for the four permit probes; got {got:?}"
        );
        if let Some(v) = c.next(end - now) {
            if let Some(id) = v.get("id").and_then(|i| i.as_i64()) {
                got.insert(id, v);
            }
        }
    }
    for id in 20..24 {
        let r = got.get(&id).expect("every permit probe answered");
        assert!(
            r.get("error").is_none(),
            "all four permits are free after a budget timeout (id {id}): {r}"
        );
        assert!(
            r.get("result").is_some(),
            "the admitted call answered with a tool result (id {id}): {r}"
        );
    }

    let _ = c.call("close", json!({}));
    drop(c.stdin);
    let mut child = c.child;
    for _ in 0..100 {
        match child.try_wait() {
            Ok(Some(status)) => {
                assert!(status.success(), "server exit status: {status}");
                return;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => panic!("try_wait: {e}"),
        }
    }
    child.kill().ok();
    panic!("server did not exit after stdin EOF");
}

/// S2.3 (b): a `notifications/cancelled` during a deterministic capture gets
/// no response, while the page's viewport override is still restored.
#[test]
fn cancelled_call_is_silent() {
    const STATE: &str = "[window.innerWidth, window.innerHeight, \
        document.getElementById('__gladius_deterministic') === null]";
    let dir = scratch("cancel");
    let mut c = Client::spawn(&[("GLADIUS_TEST_CRITICAL_DELAY_MS", "1500")]);
    c.initialize();
    let nav = c.call("navigate", json!({"url": fixture("layout.html")}));
    assert!(nav.get("isError").is_none(), "navigate ok: {nav}");
    let pre = c.call("evaluate", json!({"expression": STATE}));
    let pre_arr = pre
        .pointer("/structuredContent/value")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    c.call_id(
        json!(10),
        "screenshot",
        json!({"deterministic": true, "width": 640, "height": 480}),
    );
    std::thread::sleep(Duration::from_millis(400));
    c.send(
        &json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
        "params": {"requestId": 10}}),
    );
    let mut unexpected = Vec::new();
    let end = Instant::now() + Duration::from_millis(500);
    while Instant::now() < end {
        if let Some(v) = c.next(end.saturating_duration_since(Instant::now())) {
            unexpected.push(v);
        }
    }
    assert!(
        unexpected.is_empty(),
        "a cancellation notification must not answer: {unexpected:?}"
    );

    let state = c.call("evaluate", json!({"expression": STATE}));
    assert!(
        state.get("isError").is_none(),
        "the page answers after the cancel: {state}"
    );
    let arr = state
        .pointer("/structuredContent/value")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        arr.first().and_then(|v| v.as_f64()),
        pre_arr.first().and_then(|v| v.as_f64()),
        "innerWidth restored after the cancel: {state}"
    );
    assert_eq!(
        arr.get(1).and_then(|v| v.as_f64()),
        pre_arr.get(1).and_then(|v| v.as_f64()),
        "innerHeight restored after the cancel: {state}"
    );
    assert_eq!(
        arr.get(2).and_then(|v| v.as_bool()),
        Some(true),
        "no freeze stylesheet left behind: {state}"
    );

    let _ = c.call("close", json!({}));
    std::fs::remove_dir_all(&dir).ok();
    drop(c.stdin);
    let mut child = c.child;
    for _ in 0..100 {
        match child.try_wait() {
            Ok(Some(status)) => {
                assert!(status.success(), "server exit status: {status}");
                return;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => panic!("try_wait: {e}"),
        }
    }
    child.kill().ok();
    panic!("server did not exit after stdin EOF");
}

#[test]
fn duplicate_id_supersede_waits_for_critical_restore() {
    let mut c = Client::spawn(&[("GLADIUS_TEST_CRITICAL_DELAY_MS", "1500")]);
    c.initialize();
    let nav = c.call("navigate", json!({"url": fixture("layout.html")}));
    assert!(nav.get("isError").is_none(), "navigate ok: {nav}");
    const STATE: &str = "[window.innerWidth, window.innerHeight, \
        document.getElementById('__gladius_deterministic') === null]";
    let pre = c.call("evaluate", json!({"expression": STATE}));
    let pre_arr = pre
        .pointer("/structuredContent/value")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    c.call_id(
        json!(10),
        "screenshot",
        json!({"deterministic": true, "width": 640, "height": 480}),
    );
    c.call_id(json!(10), "evaluate", json!({"expression": "1 + 1"}));
    let ev = c.wait_id(&json!(10), Duration::from_secs(30), "superseding evaluate");
    assert_eq!(
        ev.pointer("/result/structuredContent/value"),
        Some(&json!(2)),
        "superseding call answers after the critical restore: {ev}"
    );
    let state = c.call("evaluate", json!({"expression": STATE}));
    let arr = state
        .pointer("/structuredContent/value")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        arr.first().and_then(|v| v.as_f64()),
        pre_arr.first().and_then(|v| v.as_f64()),
        "innerWidth restored, never dropped mid-capture: {state}"
    );
    assert_eq!(
        arr.get(2).and_then(|v| v.as_bool()),
        Some(true),
        "no freeze stylesheet left behind: {state}"
    );
    let _ = c.call("close", json!({}));
    drop(c.stdin);
    let mut child = c.child;
    for _ in 0..100 {
        match child.try_wait() {
            Ok(Some(status)) => {
                assert!(status.success(), "server exit status: {status}");
                return;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => panic!("try_wait: {e}"),
        }
    }
    child.kill().ok();
    panic!("server did not exit after stdin EOF");
}
