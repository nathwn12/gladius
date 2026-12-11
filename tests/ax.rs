//! G3 real-AX snapshot: roles/names/states from Accessibility.getFullAXTree,
//! backend-id stamping, shadow DOM, password redaction, and frame snapshots.
//! Each test owns one server process and reaps its browser.
//! RED PROOF: on the pre-G3 tree `snapshot {"mode":"ax"}` falls back to the
//! legacy heuristic (no shadow piercing), so the shadow-button assertion
//! fails there and passes here.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use serde_json::{json, Value};

fn fixture_url(name: &str) -> String {
    let p = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    #[cfg(windows)]
    let p = p.replace('\\', "/");
    format!("file:///{p}")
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
            .stderr(Stdio::inherit());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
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

    fn recv(&self, what: &str) -> Value {
        let line = self
            .rx
            .recv_timeout(Duration::from_secs(120))
            .unwrap_or_else(|_| panic!("timeout waiting for reply to {what}"));
        serde_json::from_str(&line).unwrap_or_else(|_| panic!("bad json for {what}: {line}"))
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let frame = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(self.stdin, "{frame}").expect("write stdin");
        self.stdin.flush().expect("flush stdin");
        let resp = self.recv(method);
        assert_eq!(resp.get("id"), Some(&json!(id)), "id echo for {method}");
        resp
    }

    fn result(&mut self, method: &str, params: Value) -> Value {
        let resp = self.request(method, params);
        assert!(
            resp.get("error").is_none(),
            "{method} protocol error: {resp}"
        );
        resp.get("result").cloned().unwrap_or(Value::Null)
    }

    fn call(&mut self, name: &str, args: Value) -> Value {
        self.result("tools/call", json!({"name": name, "arguments": args}))
    }
}

fn content_text(v: &Value) -> String {
    v.get("content")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("text"))
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string()
}

fn is_error(v: &Value) -> bool {
    v.get("isError").is_some()
}

fn shutdown(c: Client) {
    drop(c.stdin);
    let mut child = c.child;
    let mut exited = false;
    for _ in 0..100 {
        match child.try_wait() {
            Ok(Some(status)) => {
                assert!(status.success(), "server exit status: {status}");
                exited = true;
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => panic!("try_wait: {e}"),
        }
    }
    if !exited {
        child.kill().ok();
        panic!("server did not exit after stdin EOF");
    }
}

fn launch_on_ax() -> Client {
    let mut c = Client::spawn();
    c.result("initialize", json!({"protocolVersion": "2025-06-18"}));
    let nav = c.call("navigate", json!({"url": fixture_url("ax.html")}));
    assert!(nav.get("isError").is_none(), "navigate ok: {nav}");
    let w = c.call("wait_for", json!({"selector": "#ax-frame", "ms": 10000}));
    assert!(!is_error(&w), "frame element settled: {w}");
    for _ in 0..100 {
        let listed = c.call("targets", json!({}));
        if !is_error(&listed) {
            let t = content_text(&listed);
            if t.contains("ax_frame.html") {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    c
}

fn finish(mut c: Client) {
    let closed = c.call("close", json!({}));
    assert!(closed.get("isError").is_none(), "close ok: {closed}");
    shutdown(c);
}

fn find_ref(snap: &str, needle: &str) -> String {
    for line in snap.lines() {
        if line.contains(needle) {
            if let Some(a) = line.find("[@") {
                let rest = &line[a + 2..];
                if let Some(b) = rest.find(']') {
                    return format!("@{}", &rest[..b]);
                }
            }
        }
    }
    panic!("no ref found for {needle:?} in snapshot:\n{snap}");
}

#[test]
fn ax_real_roles_names_states() {
    let mut c = launch_on_ax();
    let snap = c.call("snapshot", json!({"mode": "ax"}));
    assert!(!is_error(&snap), "ax snapshot ok: {snap}");
    let t = content_text(&snap);
    assert!(t.contains("[@e"), "AX refs present, got:\n{t}");
    assert!(t.contains("[snapshot:"), "node-count footer, got tail");
    assert!(t.contains("AX_FIXTURE_MARKER_ax-67890"), "marker kept");
    assert!(
        t.contains("button") && t.contains("AX Real Button"),
        "button role+name:\n{t}"
    );
    assert!(
        t.contains("link") && t.contains("AX_LINK_LABEL_nav"),
        "link role+name:\n{t}"
    );
    assert!(
        t.contains("textbox") && t.contains("AX Name Field"),
        "textbox role+name:\n{t}"
    );
    assert!(
        t.contains("checkbox") && t.contains("AX Check Me"),
        "checkbox role+name:\n{t}"
    );
    assert!(
        t.contains("combobox") && t.contains("AX Choice"),
        "select role+name:\n{t}"
    );
    let dis_line = t
        .lines()
        .find(|l| l.contains("AX_DISABLED_BTN"))
        .unwrap_or_else(|| panic!("disabled button line missing:\n{t}"))
        .to_string();
    assert!(
        dis_line.contains("[disabled]"),
        "disabled state: {dis_line}"
    );
    assert!(t.chars().count() <= 8000, "bounded to 8000 chars");
    finish(c);
}

#[test]
fn ax_hidden_excluded_password_redacted_shadow() {
    let mut c = launch_on_ax();
    let snap = c.call("snapshot", json!({"mode": "ax"}));
    assert!(!is_error(&snap), "ax snapshot ok: {snap}");
    let t = content_text(&snap);
    assert!(
        !t.contains("AX_HIDDEN_SHOULD_NOT_APPEAR"),
        "hidden node excluded, got:\n{t}"
    );
    assert!(t.contains("••••"), "password mask present, got:\n{t}");
    assert!(!t.contains("supersecret123"), "raw password absent");
    assert!(
        t.contains("SHADOW_BTN_LABEL_inner-abc"),
        "shadow button present, got:\n{t}"
    );
    let r = find_ref(&t, "SHADOW_BTN_LABEL_inner-abc");
    assert!(r.starts_with("@e"), "shadow ref shape: {r}");
    let blocks = snap
        .get("content")
        .and_then(|cc| cc.as_array())
        .expect("content array");
    assert_eq!(blocks.len(), 2, "ax snapshot two blocks: {snap}");
    let second = blocks[1].get("text").and_then(|x| x.as_str()).unwrap_or("");
    let obj: Value = serde_json::from_str(second).expect("block2 parses");
    let nodes = obj.get("nodes").and_then(|n| n.as_array()).expect("nodes");
    let hit = nodes
        .iter()
        .find(|n| {
            n.get("name")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .contains("SHADOW_BTN_LABEL_inner-abc")
        })
        .unwrap_or_else(|| panic!("shadow node missing in block2: {second}"));
    assert_eq!(
        hit.get("role").and_then(|x| x.as_str()),
        Some("button"),
        "shadow role: {hit}"
    );
    finish(c);
}

#[test]
fn ax_frame_snapshot_works() {
    let mut c = launch_on_ax();
    let listed = c.call("targets", json!({}));
    assert!(!is_error(&listed), "targets ok: {listed}");
    let t = content_text(&listed);
    let obj: Value = serde_json::from_str(&t).expect("targets json");
    let frames = obj
        .get("frames")
        .and_then(|f| f.as_array())
        .expect("frames array");
    let child = frames
        .iter()
        .find(|f| {
            f.get("url")
                .and_then(|u| u.as_str())
                .unwrap_or("")
                .contains("ax_frame.html")
        })
        .unwrap_or_else(|| panic!("ax child frame missing: {obj}"));
    let fid = child.get("frameId").and_then(|v| v.as_str()).unwrap_or("");
    assert!(!fid.is_empty(), "child frameId present: {child}");
    let snap = c.call("snapshot", json!({"mode": "ax", "frame": fid}));
    assert!(!is_error(&snap), "frame ax snapshot ok: {snap}");
    let ft = content_text(&snap);
    assert!(
        ft.contains("FRAME_BTN_LABEL_in-frame"),
        "frame button in frame snapshot, got:\n{ft}"
    );
    assert!(
        ft.contains("AX_FRAME_MARKER_child-33333"),
        "frame text scoped to frame, got:\n{ft}"
    );
    assert!(
        !ft.contains("AX_HIDDEN_SHOULD_NOT_APPEAR"),
        "frame snapshot clean"
    );
    finish(c);
}

#[test]
fn default_ax_full_semantics() {
    let mut c = launch_on_ax();
    let def = content_text(&c.call("snapshot", json!({})));
    assert!(
        def.contains("button") && def.contains("AX Real Button"),
        "button role+name:\n{def}"
    );
    assert!(
        def.contains("link") && def.contains("AX_LINK_LABEL_nav"),
        "link role+name:\n{def}"
    );
    assert!(
        def.contains("textbox") && def.contains("AX Name Field"),
        "textbox role+name:\n{def}"
    );
    assert!(
        def.contains("checkbox") && def.contains("AX Check Me"),
        "checkbox role+name:\n{def}"
    );
    assert!(
        def.contains("combobox") && def.contains("AX Choice"),
        "combobox role+name:\n{def}"
    );
    let dis = def
        .lines()
        .find(|l| l.contains("AX_DISABLED_BTN"))
        .unwrap_or_else(|| panic!("disabled button line missing:\n{def}"))
        .to_string();
    assert!(dis.contains("[disabled]"), "disabled state: {dis}");
    assert!(
        !def.lines()
            .any(|l| l.starts_with("- ") && l.contains("AX_HIDDEN_SHOULD_NOT_APPEAR")),
        "hidden node absent from default node lines:\n{def}"
    );
    assert!(
        def.contains("SHADOW_BTN_LABEL_inner-abc"),
        "shadow present:\n{def}"
    );
    let r = find_ref(&def, "SHADOW_BTN_LABEL_inner-abc");
    assert!(r.starts_with("@e"), "shadow ref shape: {r}");
    assert!(def.contains("••••"), "password mask:\n{def}");
    assert!(!def.contains("supersecret123"), "raw password absent");
    assert!(def.chars().count() <= 8000, "bounded to 8000 chars");
    finish(c);
}

/// P1 structural: a ref inside an open shadow root is actionable. The old
/// `document.querySelector('[data-gladius-ref]')` resolver could not see into
/// the shadow root, so this click and type both returned a typed stale_ref.
#[test]
fn shadow_refs_are_actionable() {
    let mut c = launch_on_ax();
    c.call(
        "evaluate",
        json!({"expression": "(() => { const s = document.getElementById('shadow-host').shadowRoot; s.innerHTML += '<input id=\"shadow-input\" type=\"text\" aria-label=\"SHADOW_INPUT_LABEL\">'; s.getElementById('shadow-btn').addEventListener('click', () => { window.__shadowClicked = (window.__shadowClicked || 0) + 1; }); return 'ok'; })()"}),
    );
    let snap = c.call("snapshot", json!({}));
    assert!(!is_error(&snap), "shadow snapshot ok: {snap}");
    let t = content_text(&snap);
    let rb = find_ref(&t, "SHADOW_BTN_LABEL_inner-abc");
    let clk = c.call("click", json!({"element": rb}));
    assert!(!is_error(&clk), "click through a shadow ref: {clk}");
    let clicked = content_text(&c.call(
        "evaluate",
        json!({"expression": "window.__shadowClicked || 0"}),
    ));
    assert!(clicked.contains('1'), "shadow click fired: {clicked}");

    let ri = find_ref(&t, "SHADOW_INPUT_LABEL");
    let ty = c.call("type", json!({"element": ri, "text": "shadow-typed"}));
    assert!(!is_error(&ty), "type through a shadow ref: {ty}");
    let v = content_text(&c.call(
        "evaluate",
        json!({"expression": "document.getElementById('shadow-host').shadowRoot.getElementById('shadow-input').value"}),
    ));
    assert!(v.contains("shadow-typed"), "shadow type landed: {v}");
    finish(c);
}
