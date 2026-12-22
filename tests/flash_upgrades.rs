use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use serde_json::{json, Value};

fn fixture_url() -> String {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fixture.html");
    #[cfg(windows)]
    let p = p.replace('\\', "/");
    format!("file:///{p}")
}

struct Client {
    stdin: ChildStdin,
    rx: Receiver<String>,
    next_id: i64,
    child: Child,
    pending: Vec<Value>,
}

impl Client {
    fn spawn() -> Self {
        Self::spawn_env(&[])
    }

    fn spawn_env(envs: &[(&str, &str)]) -> Self {
        let bin = env!("CARGO_BIN_EXE_gladius");
        let mut cmd = Command::new(bin);
        cmd.arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        for (k, v) in envs {
            cmd.env(k, v);
        }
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
            pending: Vec::new(),
        }
    }

    fn recv_for(&mut self, id: i64) -> Value {
        if let Some(pos) = self
            .pending
            .iter()
            .position(|v| v.get("id") == Some(&json!(id)))
        {
            return self.pending.remove(pos);
        }
        loop {
            let line = self
                .rx
                .recv_timeout(Duration::from_secs(120))
                .unwrap_or_else(|_| panic!("timeout waiting for reply {id}"));
            let resp: Value =
                serde_json::from_str(&line).unwrap_or_else(|_| panic!("bad json for {id}: {line}"));
            if resp.get("id") == Some(&json!(id)) {
                return resp;
            }
            self.pending.push(resp);
        }
    }

    fn result(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let frame = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(self.stdin, "{frame}").expect("write stdin");
        self.stdin.flush().expect("flush stdin");
        let resp = self.recv_for(id);
        assert!(
            resp.get("error").is_none(),
            "{method} protocol error: {resp}"
        );
        resp.get("result").cloned().unwrap_or(Value::Null)
    }

    fn send_only(&mut self, name: &str, args: Value) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        let frame = json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}});
        writeln!(self.stdin, "{frame}").expect("write stdin");
        self.stdin.flush().expect("flush stdin");
        id
    }

    fn call(&mut self, name: &str, args: Value) -> Value {
        self.result("tools/call", json!({"name": name, "arguments": args}))
    }
}

fn structured(v: &Value) -> Value {
    v.get("structuredContent").cloned().unwrap_or(Value::Null)
}

fn is_error(v: &Value) -> bool {
    v.get("isError").is_some()
}

fn wait_marker(path: &std::path::Path) {
    for _ in 0..300 {
        if path.exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("readiness marker never appeared: {}", path.display());
}

fn code_of(v: &Value) -> Option<String> {
    structured(v)
        .get("code")
        .and_then(|c| c.as_str())
        .map(str::to_string)
}

fn find_ref(snap: &Value, needle: &str) -> String {
    let sc = structured(snap);
    let nodes = sc
        .get("nodes")
        .and_then(|n| n.as_array())
        .expect("snapshot nodes");
    for n in nodes {
        let name = n.get("name").and_then(|x| x.as_str()).unwrap_or("");
        if name.to_lowercase().contains(&needle.to_lowercase()) {
            let r = n.get("ref").and_then(|x| x.as_str()).expect("node ref");
            return format!("@{r}");
        }
    }
    panic!("no node matching {needle}: {sc}");
}

fn finish(mut c: Client) {
    let closed = c.call("close", json!({}));
    assert!(closed.get("isError").is_none(), "close ok: {closed}");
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
fn flash_upgrades_end_to_end() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let inj = c.call(
        "evaluate",
        json!({"expression": r#"document.body.insertAdjacentHTML('beforeend', '<section id="clipbox" style="width:120px;height:80px;background:#f00;margin-top:20px">CLIPBOX</section><input id="flash-q" type="text"><button id="flash-go" onclick="window.__flashGo=(window.__flashGo||0)+1">FLASH_GO</button><button id="flash-save" onclick="window.__flashSaved=1">SAVE_ME</button><button id="flash-gone">GONE_SOON</button>'); 'injected'"#}),
    );
    assert!(!is_error(&inj), "inject ok: {inj}");

    let snap = c.call("snapshot", json!({}));
    assert!(!is_error(&snap), "snapshot ok: {snap}");
    assert!(
        structured(&snap).get("filtered").is_none(),
        "default snapshot carries no filtered fields: {}",
        structured(&snap)
    );

    let filtered = c.call("snapshot", json!({"filter": "save_me"}));
    assert!(!is_error(&filtered), "filtered snapshot ok: {filtered}");
    let fsc = structured(&filtered);
    assert_eq!(
        fsc.get("filtered"),
        Some(&json!(true)),
        "filtered flag: {fsc}"
    );
    assert_eq!(
        fsc.get("filteredNodes"),
        Some(&json!(1)),
        "one match: {fsc}"
    );
    assert!(
        fsc.get("totalNodes").and_then(|n| n.as_u64()).unwrap_or(0) > 1,
        "full total retained: {fsc}"
    );
    let fref = fsc
        .get("nodes")
        .and_then(|n| n.as_array())
        .and_then(|a| a.first())
        .and_then(|n| n.get("ref"))
        .and_then(|r| r.as_str())
        .expect("filtered node ref")
        .to_string();
    let filtered_ref = format!("@{fref}");
    let clicked = c.call("click", json!({"element": filtered_ref}));
    assert!(!is_error(&clicked), "filtered ref acts: {clicked}");
    let saved = c.call(
        "evaluate",
        json!({"expression": "window.__flashSaved === 1"}),
    );
    assert_eq!(
        structured(&saved).get("value"),
        Some(&json!(true)),
        "save handler ran: {saved}"
    );

    let by_role = c.call("snapshot", json!({"role": "TEXTBOX"}));
    assert!(!is_error(&by_role), "role snapshot ok: {by_role}");
    let rnodes = structured(&by_role)
        .get("nodes")
        .and_then(|n| n.as_array())
        .cloned()
        .unwrap_or_default();
    assert!(!rnodes.is_empty(), "textbox nodes present");
    assert!(
        rnodes
            .iter()
            .all(|n| n.get("role").and_then(|r| r.as_str()) == Some("textbox")),
        "role filter is exact: {rnodes:?}"
    );

    let bulk = c.call(
        "evaluate",
        json!({"expression": "let h=''; for (let i=0;i<200;i++) h += '<button>PAGE_ME_' + i + '</button>'; document.body.insertAdjacentHTML('beforeend', h); 'bulk'"}),
    );
    assert!(!is_error(&bulk), "bulk inject ok: {bulk}");
    let page1 = c.call("snapshot", json!({"filter": "page_me"}));
    assert!(!is_error(&page1), "filtered page1 ok: {page1}");
    let p1 = structured(&page1);
    assert_eq!(
        p1.get("filteredNodes"),
        Some(&json!(200)),
        "200 filtered: {p1}"
    );
    let next_offset = p1
        .get("nextOffset")
        .and_then(|n| n.as_u64())
        .expect("filtered render pages on");
    let snap_id = p1
        .get("snapshotId")
        .and_then(|s| s.as_str())
        .expect("snapshotId")
        .to_string();
    let page2 = c.call(
        "snapshot",
        json!({"offset": next_offset, "snapshotId": snap_id}),
    );
    assert!(!is_error(&page2), "filtered page2 ok: {page2}");
    let p2 = structured(&page2);
    assert_eq!(
        p2.get("filtered"),
        Some(&json!(true)),
        "page2 keeps presentation: {p2}"
    );
    let p2nodes = p2
        .get("nodes")
        .and_then(|n| n.as_array())
        .expect("page2 nodes");
    assert!(!p2nodes.is_empty(), "page2 has nodes");
    assert!(
        p2nodes.iter().all(|n| n
            .get("name")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .contains("PAGE_ME")),
        "page2 is the filtered slice: {p2nodes:?}"
    );
    let wrong_filter = c.call(
        "snapshot",
        json!({"offset": next_offset, "snapshotId": snap_id, "filter": "other"}),
    );
    assert!(
        is_error(&wrong_filter),
        "changing filter mid-page fails: {wrong_filter}"
    );
    assert_eq!(
        code_of(&wrong_filter).as_deref(),
        Some("invalid_args"),
        "typed expired-renderer error: {wrong_filter}"
    );

    let page2_ref = format!(
        "@{}",
        p2nodes[0]
            .get("ref")
            .and_then(|r| r.as_str())
            .expect("page2 node ref")
    );
    let page2_click = c.call("click", json!({"element": page2_ref}));
    assert!(
        !is_error(&page2_click),
        "ref from a later filtered page still acts (full ref table retained): {page2_click}"
    );

    let snap_now = c.call("snapshot", json!({}));
    assert!(!is_error(&snap_now), "snapshot ok: {snap_now}");
    let gone_ref = find_ref(&snap_now, "GONE_SOON");
    let go_ref = find_ref(&snap_now, "FLASH_GO");

    let wvis = c.call(
        "wait_for",
        json!({"ref": go_ref, "condition": "visible", "ms": 3000}),
    );
    assert!(!is_error(&wvis), "ref visible wait ok: {wvis}");
    assert_eq!(structured(&wvis).get("condition"), Some(&json!("visible")));
    assert_eq!(structured(&wvis).get("target"), Some(&json!(go_ref)));

    let wunk = c.call(
        "wait_for",
        json!({"ref": "@e999999", "condition": "gone", "ms": 500}),
    );
    assert!(
        is_error(&wunk),
        "unknown ref never succeeds as gone: {wunk}"
    );
    assert_eq!(
        code_of(&wunk).as_deref(),
        Some("stale_ref"),
        "typed stale: {wunk}"
    );

    let wsel = c.call(
        "wait_for",
        json!({"selector": "#flash-gone", "condition": "visible", "ms": 3000}),
    );
    assert!(!is_error(&wsel), "selector visible wait ok: {wsel}");

    let rm = c.call(
        "evaluate",
        json!({"expression": "document.getElementById('flash-gone').remove(); 'removed'"}),
    );
    assert!(!is_error(&rm), "remove ok: {rm}");

    let wgone = c.call(
        "wait_for",
        json!({"ref": gone_ref, "condition": "gone", "ms": 3000}),
    );
    assert!(!is_error(&wgone), "issued ref gone wait ok: {wgone}");
    assert_eq!(structured(&wgone).get("condition"), Some(&json!("gone")));

    let wstale = c.call(
        "wait_for",
        json!({"ref": gone_ref, "condition": "visible", "ms": 3000}),
    );
    assert!(
        is_error(&wstale),
        "removed ref is not waited on blindly: {wstale}"
    );
    assert_eq!(
        code_of(&wstale).as_deref(),
        Some("stale_ref"),
        "typed stale: {wstale}"
    );

    let dir = std::env::temp_dir().join("gladius-flash-upgrades");
    std::fs::create_dir_all(&dir).expect("proof dir");
    let seg = |name: &str| dir.join(name).to_string_lossy().to_string();

    let shot_el = c.call(
        "screenshot",
        json!({"element": "#clipbox", "path": seg("element.png")}),
    );
    assert!(!is_error(&shot_el), "element screenshot ok: {shot_el}");
    let ssc = structured(&shot_el);
    assert_eq!(
        ssc.get("clip")
            .and_then(|v| v.get("width"))
            .and_then(|n| n.as_f64()),
        Some(120.0),
        "element clip width: {ssc}"
    );
    assert_eq!(
        ssc.get("clip")
            .and_then(|v| v.get("height"))
            .and_then(|n| n.as_f64()),
        Some(80.0),
        "element clip height: {ssc}"
    );
    assert_eq!(
        ssc.get("size")
            .and_then(|v| v.get("width"))
            .and_then(|n| n.as_i64()),
        Some(120),
        "png width: {ssc}"
    );

    let shot_region = c.call(
        "screenshot",
        json!({"clip": {"x": 0, "y": 0, "width": 50, "height": 40}, "path": seg("region.png")}),
    );
    assert!(
        !is_error(&shot_region),
        "region screenshot ok: {shot_region}"
    );
    assert_eq!(
        structured(&shot_region)
            .get("size")
            .and_then(|v| v.get("width"))
            .and_then(|n| n.as_i64()),
        Some(50),
        "region png width: {}",
        structured(&shot_region)
    );

    let shot_det = c.call(
        "screenshot",
        json!({"element": "#clipbox", "deterministic": true, "width": 1000, "height": 800, "path": seg("det.png")}),
    );
    assert!(
        !is_error(&shot_det),
        "deterministic element screenshot ok: {shot_det}"
    );
    assert_eq!(
        structured(&shot_det)
            .get("size")
            .and_then(|v| v.get("width"))
            .and_then(|n| n.as_i64()),
        Some(120),
        "deterministic clip measured in frozen viewport: {}",
        structured(&shot_det)
    );

    let both = c.call(
        "screenshot",
        json!({"element": "#clipbox", "clip": {"x": 0, "y": 0, "width": 10, "height": 10}}),
    );
    assert!(is_error(&both), "element+clip rejected: {both}");
    assert_eq!(
        code_of(&both).as_deref(),
        Some("invalid_args"),
        "typed: {both}"
    );

    let full_and_clip = c.call(
        "screenshot",
        json!({"element": "#clipbox", "fullPage": true}),
    );
    assert!(
        is_error(&full_and_clip),
        "element+fullPage rejected: {full_and_clip}"
    );
    assert_eq!(
        code_of(&full_and_clip).as_deref(),
        Some("invalid_args"),
        "typed: {full_and_clip}"
    );

    let huge = c.call(
        "screenshot",
        json!({"clip": {"x": 0, "y": 0, "width": 20000, "height": 10}}),
    );
    assert!(is_error(&huge), "oversize clip rejected: {huge}");
    assert_eq!(
        code_of(&huge).as_deref(),
        Some("invalid_args"),
        "typed: {huge}"
    );

    let unknown_key = c.call(
        "screenshot",
        json!({"clip": {"x": 0, "y": 0, "width": 10, "height": 10, "scale": 2}}),
    );
    assert!(
        is_error(&unknown_key),
        "unknown clip key rejected: {unknown_key}"
    );
    assert_eq!(
        code_of(&unknown_key).as_deref(),
        Some("invalid_args"),
        "typed: {unknown_key}"
    );

    let missing = c.call("screenshot", json!({"element": "#no-such-flash-element"}));
    assert!(is_error(&missing), "missing element rejected: {missing}");
    assert_eq!(
        code_of(&missing).as_deref(),
        Some("invalid_target"),
        "typed not found: {missing}"
    );

    let stale_shot = c.call("screenshot", json!({"element": gone_ref}));
    assert!(
        is_error(&stale_shot),
        "stale ref screenshot rejected: {stale_shot}"
    );
    assert_eq!(
        code_of(&stale_shot).as_deref(),
        Some("stale_ref"),
        "typed stale: {stale_shot}"
    );

    let snap2 = c.call("snapshot", json!({}));
    assert!(!is_error(&snap2), "fresh snapshot ok: {snap2}");
    let go_ref2 = find_ref(&snap2, "FLASH_GO");
    let shot_ref = c.call(
        "screenshot",
        json!({"element": go_ref2, "path": seg("ref.png")}),
    );
    assert!(
        !is_error(&shot_ref),
        "ref element screenshot ok: {shot_ref}"
    );
    assert!(
        structured(&shot_ref).get("clip").is_some(),
        "ref clip echoed: {}",
        structured(&shot_ref)
    );

    let click_default = c.call("click", json!({"element": "#flash-go"}));
    assert!(!is_error(&click_default), "click ok: {click_default}");
    assert!(
        structured(&click_default).get("confirm").is_none(),
        "default click reply unchanged: {}",
        structured(&click_default)
    );

    let click_confirm = c.call("click", json!({"element": "#flash-go", "confirm": true}));
    assert!(
        !is_error(&click_confirm),
        "click confirm ok: {click_confirm}"
    );
    let cc = structured(&click_confirm)
        .get("confirm")
        .cloned()
        .expect("confirm object");
    assert!(
        cc.get("url")
            .and_then(|u| u.as_str())
            .unwrap_or("")
            .contains("fixture.html"),
        "confirm url: {cc}"
    );
    assert_eq!(
        cc.get("title"),
        Some(&json!("Gladius Fixture")),
        "confirm title: {cc}"
    );

    let type_confirm = c.call(
        "type",
        json!({"element": "#flash-q", "text": "hello-flash", "confirm": true}),
    );
    assert!(!is_error(&type_confirm), "type confirm ok: {type_confirm}");
    assert_eq!(
        structured(&type_confirm)
            .get("confirm")
            .and_then(|v| v.get("valueLength"))
            .and_then(|n| n.as_u64()),
        Some(11),
        "confirm carries measured length: {}",
        structured(&type_confirm)
    );

    let type_default = c.call("type", json!({"element": "#name", "text": "x"}));
    assert!(!is_error(&type_default), "type ok: {type_default}");
    assert!(
        structured(&type_default).get("confirm").is_none(),
        "default type reply unchanged: {}",
        structured(&type_default)
    );

    let _ = std::fs::remove_dir_all(&dir);
    finish(c);
}

#[test]
fn wait_for_zero_evaluates_once_and_empty_fails() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");

    let empty = c.call("wait_for", json!({}));
    assert!(is_error(&empty), "empty wait_for fails: {empty}");
    assert_eq!(
        code_of(&empty).as_deref(),
        Some("invalid_args"),
        "code: {empty}"
    );
    assert_eq!(
        structured(&empty).get("reason"),
        Some(&json!("missing_arg")),
        "reason: {empty}"
    );

    let ms_only = c.call("wait_for", json!({"ms": 0}));
    assert!(
        !is_error(&ms_only),
        "ms-only zero delay preserved: {ms_only}"
    );

    let absent = c.call("wait_for", json!({"selector": "#flash-nope", "ms": 0}));
    assert!(
        is_error(&absent),
        "ms:0 evaluates the selector once: {absent}"
    );
    assert_eq!(
        code_of(&absent).as_deref(),
        Some("timeout"),
        "code: {absent}"
    );

    let present = c.call("wait_for", json!({"selector": "#toggle", "ms": 0}));
    assert!(!is_error(&present), "ms:0 selector present ok: {present}");

    let expr_true = c.call(
        "wait_for",
        json!({"expression": "window.__gladiusValue === 42", "ms": 0}),
    );
    assert!(
        !is_error(&expr_true),
        "ms:0 expression true ok: {expr_true}"
    );

    let expr_false = c.call(
        "wait_for",
        json!({"expression": "window.__gladiusValue === 43", "ms": 0}),
    );
    assert!(
        is_error(&expr_false),
        "ms:0 expression false times out: {expr_false}"
    );
    assert_eq!(
        code_of(&expr_false).as_deref(),
        Some("timeout"),
        "code: {expr_false}"
    );
    finish(c);
}

#[test]
fn screenshot_bounds_and_typed_clip_errors() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let inj = c.call(
        "evaluate",
        json!({"expression": r#"document.body.insertAdjacentHTML('beforeend', '<section id="flash-box" style="width:120px;height:80px">BOX</section><div id="flash-zero" style="display:none;width:100px;height:50px">ZERO</div>'); 'injected'"#}),
    );
    assert!(!is_error(&inj), "inject ok: {inj}");
    let dir = std::env::temp_dir().join("gladius-flash-bounds");
    std::fs::create_dir_all(&dir).expect("proof dir");
    let seg = |name: &str| dir.join(name).to_string_lossy().to_string();

    let zero = c.call(
        "screenshot",
        json!({"element": "#flash-zero", "path": seg("zero.png")}),
    );
    assert!(is_error(&zero), "zero-size element clip fails: {zero}");
    assert_eq!(
        code_of(&zero).as_deref(),
        Some("not_actionable"),
        "typed hidden: {zero}"
    );
    assert_eq!(
        structured(&zero).get("reason"),
        Some(&json!("hidden")),
        "reason hidden: {zero}"
    );

    let oob = c.call(
        "screenshot",
        json!({"clip": {"x": 999999, "y": 0, "width": 10, "height": 10}, "path": seg("oob.png")}),
    );
    assert!(is_error(&oob), "out-of-bounds clip origin fails: {oob}");
    assert_eq!(
        code_of(&oob).as_deref(),
        Some("invalid_args"),
        "typed: {oob}"
    );

    let big_scale = c.call(
        "screenshot",
        json!({"scale": 20, "path": seg("big-scale.png")}),
    );
    assert!(
        is_error(&big_scale),
        "unbounded scale fails before capture: {big_scale}"
    );
    assert_eq!(
        code_of(&big_scale).as_deref(),
        Some("invalid_args"),
        "typed: {big_scale}"
    );

    let big_det = c.call(
        "screenshot",
        json!({"deterministic": true, "width": 20000, "height": 10, "path": seg("big-det.png")}),
    );
    assert!(
        is_error(&big_det),
        "unbounded deterministic width fails: {big_det}"
    );
    assert_eq!(
        code_of(&big_det).as_deref(),
        Some("invalid_args"),
        "typed: {big_det}"
    );

    let big_clip_scale = c.call(
        "screenshot",
        json!({"clip": {"x": 0, "y": 0, "width": 100, "height": 100}, "scale": 500, "path": seg("big-clip.png")}),
    );
    assert!(
        is_error(&big_clip_scale),
        "overscaled clip fails typed: {big_clip_scale}"
    );
    assert_eq!(
        code_of(&big_clip_scale).as_deref(),
        Some("invalid_args"),
        "typed: {big_clip_scale}"
    );

    let capped = c.call(
        "screenshot",
        json!({"max_px": 100, "path": seg("capped.png")}),
    );
    assert!(
        !is_error(&capped),
        "max_px longest-edge capture ok: {capped}"
    );
    let size = structured(&capped)
        .get("size")
        .cloned()
        .unwrap_or(Value::Null);
    let longest = size
        .get("width")
        .and_then(|n| n.as_i64())
        .unwrap_or(0)
        .max(size.get("height").and_then(|n| n.as_i64()).unwrap_or(0));
    assert_eq!(longest, 100, "max_px caps the longest edge: {size}");

    let _ = std::fs::remove_dir_all(&dir);
    finish(c);
}

#[test]
fn deterministic_assert_screenshot_on_fail_restores_animation() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let setup = c.call(
        "evaluate",
        json!({"expression": r#"document.body.insertAdjacentHTML('beforeend', '<div id="anim-box" style="width:50px;height:50px;background:#00f">ANIM</div>'); const a = document.getElementById('anim-box').animate([{transform:'translateX(0px)'},{transform:'translateX(60px)'}], {duration: 10000, iterations: Infinity}); a.currentTime = 3000; a.play(); a.playState"#}),
    );
    assert!(!is_error(&setup), "animation setup ok: {setup}");
    assert_eq!(
        structured(&setup).get("value"),
        Some(&json!("running")),
        "animation running before assert: {setup}"
    );
    let dir = std::env::temp_dir().join("gladius-flash-freeze");
    std::fs::create_dir_all(&dir).expect("proof dir");
    let shot_path = dir.join("fail.png").to_string_lossy().to_string();
    let r = c.call(
        "assert_layout",
        json!({"selector": "#anim-box", "checks": {"box": {"x": 9999, "y": 9999, "w": 1, "h": 1, "tolerance": 0}}, "deterministic": true, "screenshotOnFail": true, "screenshotPath": shot_path}),
    );
    assert!(!is_error(&r), "assert reply ok: {r}");
    let sc = structured(&r);
    assert_eq!(sc.get("pass"), Some(&json!(false)), "box check fails: {sc}");
    assert!(
        sc.get("screenshot").is_some(),
        "failure screenshot taken: {sc}"
    );
    let probe = c.call(
        "evaluate",
        json!({"expression": "({playState: window.__anim ? window.__anim.playState : document.getAnimations().map(a => a.playState).join(',') , currentTime: document.getAnimations().length ? document.getAnimations()[0].currentTime : -1, freezePresent: !!window.__gladiusFreeze, freezeStyle: !!document.getElementById('__gladius_deterministic')})"}),
    );
    assert!(!is_error(&probe), "restore probe ok: {probe}");
    let v = structured(&probe)
        .get("value")
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(
        v.get("playState").and_then(|x| x.as_str()),
        Some("running"),
        "outer freeze restore resumed the animation: {v}"
    );
    assert!(
        v.get("currentTime")
            .and_then(|x| x.as_f64())
            .unwrap_or(-1.0)
            > 2000.0,
        "animation clock restored past the inner reset point: {v}"
    );
    assert_eq!(
        v.get("freezePresent"),
        Some(&json!(false)),
        "freeze state cleared: {v}"
    );
    assert_eq!(
        v.get("freezeStyle"),
        Some(&json!(false)),
        "freeze style cleared: {v}"
    );
    let _ = std::fs::remove_dir_all(&dir);
    finish(c);
}

#[test]
fn modern_snapshot_includes_content_block() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let r = c.result(
        "tools/call",
        json!({"name": "snapshot", "arguments": {}, "_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28"}}),
    );
    assert!(!is_error(&r), "modern snapshot ok: {r}");
    assert_eq!(
        r.get("resultType"),
        Some(&json!("complete")),
        "modern resultType: {r}"
    );
    let content = r
        .get("content")
        .and_then(|x| x.as_array())
        .expect("modern content block");
    assert!(
        !content.is_empty(),
        "spec example shape carries content: {r}"
    );
    let text = content[0]
        .get("text")
        .and_then(|x| x.as_str())
        .unwrap_or("");
    assert!(
        text.contains("AX snapshot"),
        "content text block present: {r}"
    );
    let sc = structured(&r);
    assert!(
        sc.get("nodes")
            .and_then(|n| n.as_array())
            .is_some_and(|a| !a.is_empty()),
        "structuredContent still carried: {r}"
    );
    finish(c);
}

fn page_target_ids(c: &mut Client) -> Vec<String> {
    let r = c.call("targets", json!({"action": "list"}));
    let sc = structured(&r);
    sc.get("targets")
        .and_then(|t| t.as_array())
        .map(|a| {
            a.iter()
                .filter(|t| t.get("type").and_then(|x| x.as_str()) == Some("page"))
                .filter_map(|t| t.get("targetId").and_then(|x| x.as_str()))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn active_target_id(c: &mut Client) -> String {
    let r = c.call("targets", json!({"action": "list"}));
    let sc = structured(&r);
    sc.get("targets")
        .and_then(|t| t.as_array())
        .and_then(|a| {
            a.iter()
                .find(|t| t.get("active").and_then(|x| x.as_bool()) == Some(true))
        })
        .and_then(|t| t.get("targetId"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

fn select_ok(c: &mut Client, tid: &str) {
    let r = c.call("targets", json!({"action": "select", "target": tid}));
    assert!(!is_error(&r), "select {tid} ok: {r}");
}

fn open_second_tab(c: &mut Client) -> (String, String) {
    let first = active_target_id(c);
    assert!(!first.is_empty(), "initial active target known");
    let opened = c.call(
        "evaluate",
        json!({"expression": "window.open(location.href, '_blank'); 'opened'"}),
    );
    assert!(!is_error(&opened), "window.open ok: {opened}");
    for _ in 0..100 {
        for id in page_target_ids(c) {
            if id != first {
                return (first.clone(), id);
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("second tab never appeared");
}

#[test]
fn ref_denied_after_same_url_tab_switch() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let (tab_a, tab_b) = open_second_tab(&mut c);
    select_ok(&mut c, &tab_b);
    let snap = c.call("snapshot", json!({}));
    assert!(!is_error(&snap), "snapshot on B ok: {snap}");
    let sc = structured(&snap);
    let input_ref = sc
        .get("nodes")
        .and_then(|n| n.as_array())
        .and_then(|a| {
            a.iter()
                .find(|n| n.get("tag").and_then(|x| x.as_str()) == Some("input"))
        })
        .and_then(|n| n.get("ref").and_then(|x| x.as_str()))
        .map(|r| format!("@{r}"))
        .expect("name input ref on B");
    let w = c.call(
        "wait_for",
        json!({"ref": input_ref, "condition": "visible", "ms": 3000}),
    );
    assert!(!is_error(&w), "ref valid on its own tab: {w}");

    select_ok(&mut c, &tab_a);
    let clicked = c.call("click", json!({"element": input_ref}));
    assert!(
        is_error(&clicked),
        "same-URL tab switch defeats the ref: {clicked}"
    );
    assert_eq!(
        code_of(&clicked).as_deref(),
        Some("stale_ref"),
        "typed stale: {clicked}"
    );
    assert_eq!(
        structured(&clicked).get("reason"),
        Some(&json!("navigated")),
        "provenance denial, not a backend miss: {clicked}"
    );
    let shot = c.call("screenshot", json!({"element": input_ref}));
    assert!(is_error(&shot), "screenshot denies switched ref: {shot}");
    assert_eq!(
        code_of(&shot).as_deref(),
        Some("stale_ref"),
        "typed: {shot}"
    );

    select_ok(&mut c, &tab_b);
    let back = c.call(
        "wait_for",
        json!({"ref": input_ref, "condition": "visible", "ms": 1000}),
    );
    assert!(!is_error(&back), "ref valid again back on its tab: {back}");
    finish(c);
}

#[test]
fn main_frame_id_snapshot_refs_usable() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let listed = c.call("targets", json!({"action": "list"}));
    let lsc = structured(&listed);
    let main_fid = lsc
        .get("frames")
        .and_then(|f| f.as_array())
        .and_then(|a| {
            a.iter().find(|f| {
                f.get("parentId")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .is_empty()
            })
        })
        .and_then(|f| f.get("frameId").and_then(|x| x.as_str()))
        .unwrap_or("")
        .to_string();
    assert!(!main_fid.is_empty(), "main frame id listed: {lsc}");
    let snap = c.call("snapshot", json!({"frame": main_fid}));
    assert!(!is_error(&snap), "snapshot by main frame id ok: {snap}");
    let input_ref = find_ref(&snap, "name");
    let clicked = c.call("click", json!({"element": input_ref}));
    assert!(!is_error(&clicked), "main-frame ref clicks: {clicked}");
    let clicked_f = c.call("click", json!({"element": input_ref, "frame": main_fid}));
    assert!(
        !is_error(&clicked_f),
        "main-frame ref+frame clicks: {clicked_f}"
    );
    let laid = c.call("layout", json!({"ref": input_ref}));
    assert!(!is_error(&laid), "main-frame ref layouts: {laid}");
    let dir = std::env::temp_dir().join("gladius-flash-mainframe");
    std::fs::create_dir_all(&dir).expect("proof dir");
    let shot = c.call(
        "screenshot",
        json!({"element": input_ref, "path": dir.join("m.png").to_string_lossy().to_string()}),
    );
    assert!(!is_error(&shot), "main-frame ref screenshots: {shot}");
    let waited = c.call(
        "wait_for",
        json!({"ref": input_ref, "condition": "visible", "ms": 1000}),
    );
    assert!(!is_error(&waited), "main-frame ref waits: {waited}");
    let _ = std::fs::remove_dir_all(&dir);
    finish(c);
}

#[test]
fn budget_detach_holds_exec_lock_through_restore() {
    let mut c = Client::spawn_env(&[("GLADIUS_TEST_CRITICAL_DELAY_MS", "3000")]);
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let (tab_a, tab_b) = open_second_tab(&mut c);
    select_ok(&mut c, &tab_a);
    let dir = std::env::temp_dir().join("gladius-flash-detach");
    std::fs::create_dir_all(&dir).expect("proof dir");
    let shot_path = dir.join("shot.png").to_string_lossy().to_string();
    let shot_id = c.send_only(
        "screenshot",
        json!({"deterministic": true, "_budgetMs": 2000, "path": shot_path}),
    );
    let ready = c.call(
        "wait_for",
        json!({"expression": "document.getElementById('__gladius_deterministic') !== null", "ms": 10000, "_budgetMs": 15000}),
    );
    assert!(
        !is_error(&ready),
        "capture entered its critical section: {ready}"
    );
    let sel = c.call(
        "targets",
        json!({"action": "select", "target": tab_b, "_budgetMs": 20000}),
    );
    assert!(!is_error(&sel), "select after restore completes: {sel}");
    let shot_resp = c.recv_for(shot_id);
    let shot_result = shot_resp.get("result").cloned().unwrap_or(Value::Null);
    assert_eq!(
        code_of(&shot_result).as_deref(),
        Some("timeout"),
        "budget answer still typed timeout: {shot_resp}"
    );
    select_ok(&mut c, &tab_a);
    let probe = c.call(
        "evaluate",
        json!({"expression": "({style: !!document.getElementById('__gladius_deterministic'), frozen: !!window.__gladiusFreeze})"}),
    );
    assert!(!is_error(&probe), "restore probe ok: {probe}");
    let v = structured(&probe)
        .get("value")
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(
        v.get("style"),
        Some(&json!(false)),
        "tab A freeze style restored: {v}"
    );
    assert_eq!(
        v.get("frozen"),
        Some(&json!(false)),
        "tab A freeze state restored: {v}"
    );
    let _ = std::fs::remove_dir_all(&dir);
    finish(c);
}

#[test]
fn planted_data_gladius_ref_never_clicked() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let inj = c.call(
        "evaluate",
        json!({"expression": r#"document.body.insertAdjacentHTML('beforeend', '<button id="real-save" onclick="window.__realSaved=1">REAL_SAVE</button>'); 'injected'"#}),
    );
    assert!(!is_error(&inj), "inject ok: {inj}");
    let snap = c.call("snapshot", json!({}));
    assert!(!is_error(&snap), "snapshot ok: {snap}");
    let real_ref = find_ref(&snap, "REAL_SAVE");
    let planted_id = real_ref.trim_start_matches('@').to_string();
    let expr = format!(
        "document.getElementById('real-save').remove(); document.body.insertAdjacentHTML('beforeend', '<button data-gladius-ref=\"{planted_id}\" onclick=\"window.__evilClicked=1\">EVIL</button>'); 'planted'"
    );
    let plant = c.call("evaluate", json!({"expression": expr}));
    assert!(!is_error(&plant), "plant ok: {plant}");
    let clicked = c.call("click", json!({"element": real_ref}));
    assert!(
        is_error(&clicked),
        "removed node ref fails typed, never the plant: {clicked}"
    );
    assert_eq!(
        code_of(&clicked).as_deref(),
        Some("stale_ref"),
        "typed stale: {clicked}"
    );
    let evil = c.call(
        "evaluate",
        json!({"expression": "window.__evilClicked !== 1"}),
    );
    assert_eq!(
        structured(&evil).get("value"),
        Some(&json!(true)),
        "planted element never clicked: {evil}"
    );
    finish(c);
}

#[test]
fn zero_ms_network_idle_and_invalid_selector_typed() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let bare = c.call(
        "wait_for",
        json!({"ms": 0, "networkIdle": true, "idleMs": 0}),
    );
    assert!(!is_error(&bare), "zero-ms network idle evaluates: {bare}");
    let with_sel = c.call(
        "wait_for",
        json!({"ms": 0, "networkIdle": true, "idleMs": 0, "selector": "#toggle"}),
    );
    assert!(
        !is_error(&with_sel),
        "zero-ms selector+network ok: {with_sel}"
    );
    let with_expr = c.call(
        "wait_for",
        json!({"ms": 0, "networkIdle": true, "idleMs": 0, "expression": "window.__gladiusValue === 42"}),
    );
    assert!(
        !is_error(&with_expr),
        "zero-ms expression+network ok: {with_expr}"
    );
    let bad_sel = c.call(
        "wait_for",
        json!({"selector": "##bad-selector", "ms": 3000}),
    );
    assert!(is_error(&bad_sel), "invalid selector fails: {bad_sel}");
    assert_eq!(
        code_of(&bad_sel).as_deref(),
        Some("js_error"),
        "typed js error, not a masked timeout: {bad_sel}"
    );
    let throwing = c.call(
        "wait_for",
        json!({"expression": "throw new Error('probe-x')", "ms": 3000}),
    );
    assert!(is_error(&throwing), "throwing expression fails: {throwing}");
    assert_eq!(
        code_of(&throwing).as_deref(),
        Some("js_error"),
        "code: {throwing}"
    );
    assert_eq!(
        structured(&throwing).get("reason"),
        Some(&json!("thrown")),
        "reason thrown: {throwing}"
    );
    let prose = throwing
        .get("content")
        .and_then(|x| x.as_array())
        .and_then(|a| a.first())
        .and_then(|b| b.get("text"))
        .and_then(|t| t.as_str())
        .unwrap_or("");
    assert!(
        !prose.starts_with("typed:"),
        "marker never leaks as prose: {prose}"
    );
    finish(c);
}

#[test]
fn screenshot_bounds_fail_closed_paths() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let inj = c.call(
        "evaluate",
        json!({"expression": r#"document.body.insertAdjacentHTML('beforeend', '<div id="tall" style="height:20000px;width:50px">TALL</div>'); 'injected'"#}),
    );
    assert!(!is_error(&inj), "inject ok: {inj}");
    let dir = std::env::temp_dir().join("gladius-flash-bounds2");
    std::fs::create_dir_all(&dir).expect("proof dir");
    let seg = |name: &str| dir.join(name).to_string_lossy().to_string();
    let tall = c.call(
        "screenshot",
        json!({"fullPage": true, "path": seg("tall.png")}),
    );
    assert!(
        is_error(&tall),
        "oversized full page rejected before capture: {tall}"
    );
    assert_eq!(
        code_of(&tall).as_deref(),
        Some("invalid_args"),
        "typed: {tall}"
    );
    let shrunk = c.call(
        "screenshot",
        json!({"fullPage": true, "max_px": 100, "path": seg("shrunk.png")}),
    );
    assert!(
        !is_error(&shrunk),
        "full page shrunk by max_px ok: {shrunk}"
    );
    let det = c.call(
        "screenshot",
        json!({"deterministic": true, "width": 16385, "height": 10, "max_px": 100, "path": seg("det.png")}),
    );
    assert!(
        !is_error(&det),
        "deterministic oversize shrunk by max_px ok: {det}"
    );
    let size = structured(&det).get("size").cloned().unwrap_or(Value::Null);
    let longest = size
        .get("width")
        .and_then(|n| n.as_i64())
        .unwrap_or(0)
        .max(size.get("height").and_then(|n| n.as_i64()).unwrap_or(0));
    assert_eq!(longest, 100, "final scaled size is the bounded one: {size}");
    let _ = std::fs::remove_dir_all(&dir);
    finish(c);
}

#[test]
fn argument_types_rejected_not_coerced() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let dir = std::env::temp_dir().join("gladius-flash-coerce");
    std::fs::create_dir_all(&dir).expect("proof dir");
    let path = dir.join("x.png").to_string_lossy().to_string();
    for (tool, args) in [
        ("screenshot", json!({"fmt": 123, "path": path})),
        ("screenshot", json!({"fullPage": "yes", "path": path})),
        ("wait_for", json!({"ms": 1500.5})),
        ("wait_for", json!({"selector": 123, "ms": 10})),
        ("snapshot", json!({"mode": 123})),
    ] {
        let r = c.call(tool, args);
        assert!(is_error(&r), "{tool} rejects coerced types: {r}");
        assert_eq!(
            code_of(&r).as_deref(),
            Some("invalid_args"),
            "{tool} typed: {r}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
    finish(c);
}

#[test]
fn wedged_capture_quarantines_mutations_until_close() {
    let mut c = Client::spawn_env(&[
        ("GLADIUS_TEST_CRITICAL_DELAY_MS", "4000"),
        ("GLADIUS_TEST_GRACE_MS", "500"),
    ]);
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let dir = std::env::temp_dir().join("gladius-flash-wedged");
    std::fs::create_dir_all(&dir).expect("proof dir");
    let shot_path = dir.join("shot.png").to_string_lossy().to_string();
    let shot_id = c.send_only(
        "screenshot",
        json!({"deterministic": true, "_budgetMs": 2000, "path": shot_path}),
    );
    let ready = c.call(
        "wait_for",
        json!({"expression": "document.getElementById('__gladius_deterministic') !== null", "ms": 10000, "_budgetMs": 15000}),
    );
    assert!(
        !is_error(&ready),
        "capture entered its critical section: {ready}"
    );
    let ev1 = c.call(
        "evaluate",
        json!({"expression": "1 + 1", "_budgetMs": 20000}),
    );
    assert!(
        is_error(&ev1),
        "mutation gated while wedged worker unresolved: {ev1}"
    );
    assert_eq!(
        code_of(&ev1).as_deref(),
        Some("engine_dead"),
        "typed quarantine code: {ev1}"
    );
    assert_eq!(
        structured(&ev1).get("reason"),
        Some(&json!("quarantined")),
        "typed quarantine reason: {ev1}"
    );
    let shot_resp = c.recv_for(shot_id);
    let shot_result = shot_resp.get("result").cloned().unwrap_or(Value::Null);
    assert_eq!(
        code_of(&shot_result).as_deref(),
        Some("timeout"),
        "budget answer remains typed timeout: {shot_resp}"
    );
    let ev2 = c.call("evaluate", json!({"expression": "1 + 1"}));
    assert!(
        is_error(&ev2),
        "mutations stay gated until conclusive stop: {ev2}"
    );
    assert_eq!(
        structured(&ev2).get("reason"),
        Some(&json!("quarantined")),
        "still quarantined: {ev2}"
    );
    let closed = c.call("close", json!({}));
    assert!(
        !is_error(&closed),
        "close is the exempt recovery path: {closed}"
    );
    let ev3 = c.call("evaluate", json!({"expression": "1 + 1"}));
    assert!(!is_error(&ev3), "mutations work again after close: {ev3}");
    assert_eq!(
        structured(&ev3).get("value"),
        Some(&json!(2)),
        "fresh engine answers: {ev3}"
    );
    let nav2 = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav2), "navigate on fresh engine ok: {nav2}");
    std::thread::sleep(Duration::from_millis(800));
    let shot2 = c.call(
        "screenshot",
        json!({"deterministic": true, "width": 900, "height": 700, "path": dir.join("second.png").to_string_lossy().to_string()}),
    );
    assert!(!is_error(&shot2), "second deterministic shot ok: {shot2}");
    let vp = structured(&shot2)
        .get("viewport")
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(
        vp.get("width").and_then(|v| v.as_i64()),
        Some(900),
        "stale worker did not clear the new capture metrics: {vp}"
    );
    assert_eq!(
        vp.get("height").and_then(|v| v.as_i64()),
        Some(700),
        "stale worker did not clear the new capture metrics: {vp}"
    );
    let _ = std::fs::remove_dir_all(&dir);
    finish(c);
}

#[test]
fn snapshot_race_with_tab_switch_never_binds_wrong_tab() {
    let dir = std::env::temp_dir().join("gladius-flash-snaprace");
    std::fs::create_dir_all(&dir).expect("proof dir");
    let marker = dir.join("marker.txt");
    let _ = std::fs::remove_file(&marker);
    let marker_s = marker.to_string_lossy().to_string();
    let mut c = Client::spawn_env(&[("GLADIUS_TEST_MARKER_FILE", &marker_s)]);
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let (tab_a, tab_b) = open_second_tab(&mut c);
    select_ok(&mut c, &tab_a);
    let inj = c.call(
        "evaluate",
        json!({"expression": "let h=''; for (let i=0;i<2500;i++) h += '<button>BULK_' + i + '</button>'; document.body.insertAdjacentHTML('beforeend', h); 'bulk2500'"}),
    );
    assert!(!is_error(&inj), "bulk inject ok: {inj}");
    let snap_id = c.send_only("snapshot", json!({}));
    wait_marker(&marker);
    select_ok(&mut c, &tab_b);
    let resp = c.recv_for(snap_id);
    let result = resp.get("result").cloned().unwrap_or(Value::Null);
    assert!(
        is_error(&result),
        "snapshot fenced when the tab switches mid-render: {result}"
    );
    assert_eq!(
        code_of(&result).as_deref(),
        Some("invalid_target"),
        "typed fence error: {result}"
    );
    finish(c);
}

#[test]
fn plain_screenshot_target_flip_is_not_pinned_back() {
    let dir = std::env::temp_dir().join("gladius-flash-pin");
    std::fs::create_dir_all(&dir).expect("proof dir");
    let marker = dir.join("marker.txt");
    let _ = std::fs::remove_file(&marker);
    let marker_s = marker.to_string_lossy().to_string();
    let mut c = Client::spawn_env(&[
        ("GLADIUS_TEST_CRITICAL_DELAY_MS", "3000"),
        ("GLADIUS_TEST_MARKER_FILE", &marker_s),
    ]);
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let (tab_a, tab_b) = open_second_tab(&mut c);
    select_ok(&mut c, &tab_a);
    let inj = c.call(
        "evaluate",
        json!({"expression": r#"document.body.insertAdjacentHTML('beforeend', '<div style="height:12000px;width:50px">TALL</div>'); 'injected'"#}),
    );
    assert!(!is_error(&inj), "inject ok: {inj}");
    let dir = std::env::temp_dir().join("gladius-flash-pin");
    std::fs::create_dir_all(&dir).expect("proof dir");
    let shot_id = c.send_only(
        "screenshot",
        json!({"fullPage": true, "path": dir.join("tall.png").to_string_lossy().to_string()}),
    );
    wait_marker(&marker);
    select_ok(&mut c, &tab_b);
    assert_eq!(
        active_target_id(&mut c),
        tab_b,
        "concurrent select stands while the plain shot is in flight"
    );
    let resp = c.recv_for(shot_id);
    let result = resp.get("result").cloned().unwrap_or(Value::Null);
    assert!(
        is_error(&result),
        "flipped capture discarded typed, not pinned back: {result}"
    );
    assert_eq!(
        active_target_id(&mut c),
        tab_b,
        "active target still B after the capture settles"
    );
    let _ = std::fs::remove_dir_all(&dir);
    finish(c);
}

#[test]
fn silent_attach_endpoint_times_out_bounded() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("silent bind");
    let port = listener.local_addr().expect("silent addr").port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut s = stream;
                let mut buf = [0u8; 1024];
                while s.read(&mut buf).is_ok_and(|n| n > 0) {}
            });
        }
    });
    let url = format!("ws://127.0.0.1:{port}");
    let mut c = Client::spawn_env(&[("GLADIUS_CDP_URL", &url)]);
    let ev1 = c.call(
        "evaluate",
        json!({"expression": "1 + 1", "_budgetMs": 2000}),
    );
    assert!(is_error(&ev1), "first attach attempt budget answer: {ev1}");
    assert_eq!(
        code_of(&ev1).as_deref(),
        Some("timeout"),
        "budget typed: {ev1}"
    );
    let closed = c.call("close", json!({"_budgetMs": 2000}));
    assert!(
        !is_error(&closed),
        "close answers while attach stalls: {closed}"
    );
    let t0 = std::time::Instant::now();
    let ev2 = c.call(
        "evaluate",
        json!({"expression": "1 + 1", "_budgetMs": 15000}),
    );
    let elapsed = t0.elapsed();
    assert!(is_error(&ev2), "silent endpoint never answers: {ev2}");
    assert_eq!(
        code_of(&ev2).as_deref(),
        Some("engine_dead"),
        "bounded handshake typed failure, not a budget hang: {ev2} after {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_secs(14),
        "handshake bounded well inside the call budget: {elapsed:?}"
    );
    finish(c);
}

fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let tmp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = tmp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for i in 0..5 {
        out[i * 4..i * 4 + 4].copy_from_slice(&h[i].to_be_bytes());
    }
    out
}

fn b64_encode(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn fake_cdp_conn(mut stream: std::net::TcpStream, detach_seen: std::sync::Arc<AtomicBool>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(180)));
    let mut buf: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 4096];
    let head_end = loop {
        match stream.read(&mut tmp) {
            Ok(0) => return,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
                if buf.len() > 65536 {
                    return;
                }
            }
            Err(_) => return,
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let key = head
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase()
                .starts_with("sec-websocket-key:")
                .then(|| l.split(':').nth(1).unwrap_or("").trim().to_string())
        })
        .unwrap_or_default();
    let accept = b64_encode(&sha1_digest(
        format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
    ));
    let resp = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    if stream.write_all(resp.as_bytes()).is_err() {
        return;
    }
    let _ = stream.flush();
    let rest = buf.split_off(head_end);
    let mut writer = match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    };
    let mut reader = std::io::BufReader::new(std::io::Cursor::new(rest).chain(stream));
    loop {
        let mut hdr = [0u8; 2];
        if reader.read_exact(&mut hdr).is_err() {
            return;
        }
        let opcode = hdr[0] & 0x0f;
        let masked = hdr[1] & 0x80 != 0;
        let mut len = (hdr[1] & 0x7f) as u64;
        if len == 126 {
            let mut b = [0u8; 2];
            if reader.read_exact(&mut b).is_err() {
                return;
            }
            len = u16::from_be_bytes(b) as u64;
        } else if len == 127 {
            let mut b = [0u8; 8];
            if reader.read_exact(&mut b).is_err() {
                return;
            }
            len = u64::from_be_bytes(b);
        }
        let mut mask = [0u8; 4];
        if masked && reader.read_exact(&mut mask).is_err() {
            return;
        }
        let mut payload = vec![0u8; len as usize];
        if reader.read_exact(&mut payload).is_err() {
            return;
        }
        if masked {
            for i in 0..payload.len() {
                payload[i] ^= mask[i % 4];
            }
        }
        if opcode == 9 {
            let _ = writer.write_all(&[0x8A, 0]);
            let _ = writer.flush();
            continue;
        }
        if opcode == 8 {
            return;
        }
        if opcode != 1 && opcode != 2 {
            continue;
        }
        let text = String::from_utf8_lossy(&payload).to_string();
        let req: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let method = req
            .get("method")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if method == "Target.detachFromTarget" {
            detach_seen.store(true, Ordering::SeqCst);
            continue;
        }
        let result = match method.as_str() {
            "Target.attachToTarget" => json!({"sessionId": "FAKESESSION"}),
            "Target.getTargets" => {
                json!({"targetInfos": [{"targetId": "FAKEPAGE", "type": "page", "url": "http://fake/", "title": "Fake"}]})
            }
            "Target.getTargetInfo" => {
                json!({"targetInfo": {"targetId": "FAKEPAGE", "type": "page", "url": "http://fake/", "title": "Fake"}})
            }
            "Runtime.evaluate" => json!({"result": {"type": "number", "value": 2}}),
            _ => json!({}),
        };
        let mut resp =
            json!({"id": req.get("id").cloned().unwrap_or(Value::Null), "result": result});
        if let Some(sid) = req.get("sessionId").cloned() {
            resp["sessionId"] = sid;
        }
        let bytes = resp.to_string().into_bytes();
        let mut frame = vec![0x81u8];
        if bytes.len() < 126 {
            frame.push(bytes.len() as u8);
        } else if bytes.len() <= 0xFFFF {
            frame.push(126);
            frame.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
        } else {
            frame.push(127);
            frame.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
        }
        frame.extend_from_slice(&bytes);
        if writer.write_all(&frame).is_err() {
            return;
        }
        let _ = writer.flush();
    }
}

#[test]
fn attached_close_detach_stall_releases_cleanly() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("fake bind");
    let port = listener.local_addr().expect("fake addr").port();
    let open = std::sync::Arc::new(AtomicUsize::new(0));
    let detach_seen = std::sync::Arc::new(AtomicBool::new(false));
    let open_t = open.clone();
    let detach_t = detach_seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let open_c = open_t.clone();
            let detach_c = detach_t.clone();
            open_c.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(move || {
                fake_cdp_conn(stream, detach_c);
                open_c.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    let url = format!("ws://127.0.0.1:{port}");
    let mut c = Client::spawn_env(&[("GLADIUS_CDP_URL", &url), ("GLADIUS_TEST_GRACE_MS", "5000")]);
    let ev = c.call("evaluate", json!({"expression": "1 + 1"}));
    assert!(!is_error(&ev), "fake evaluate ok: {ev}");
    assert_eq!(
        structured(&ev).get("value"),
        Some(&json!(2)),
        "fake session established: {ev}"
    );
    let close_id = c.send_only("close", json!({"_budgetMs": 2000}));
    let close_resp = c.recv_for(close_id);
    let close_result = close_resp.get("result").cloned().unwrap_or(Value::Null);
    if is_error(&close_result) {
        assert_eq!(
            code_of(&close_result).as_deref(),
            Some("timeout"),
            "close budget answer typed: {close_resp}"
        );
    } else {
        assert_eq!(
            structured(&close_result).get("ok"),
            Some(&json!(true)),
            "close completed inside its budget: {close_resp}"
        );
    }
    let mut released = false;
    for _ in 0..80 {
        if detach_seen.load(Ordering::SeqCst) && open.load(Ordering::SeqCst) == 0 {
            released = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        released,
        "detach attempted and socket released (open={} detach_seen={})",
        open.load(Ordering::SeqCst),
        detach_seen.load(Ordering::SeqCst)
    );
    let ev2 = c.call(
        "evaluate",
        json!({"expression": "1 + 1", "_budgetMs": 20000}),
    );
    assert!(!is_error(&ev2), "re-attach after clean teardown ok: {ev2}");
    assert_eq!(
        structured(&ev2).get("value"),
        Some(&json!(2)),
        "new session answers: {ev2}"
    );
    finish(c);
}

#[test]
fn cold_first_fenced_tools_before_navigate() {
    let mut c = Client::spawn();
    let snap = c.call("snapshot", json!({}));
    assert!(!is_error(&snap), "cold first snapshot ok: {snap}");
    let snap2 = c.call("snapshot", json!({}));
    assert!(!is_error(&snap2), "second snapshot ok: {snap2}");
    let shot = c.call("screenshot", json!({}));
    assert!(!is_error(&shot), "plain cold screenshot ok: {shot}");
    let dir = std::env::temp_dir().join("gladius-flash-cold");
    std::fs::create_dir_all(&dir).expect("proof dir");
    let det = c.call(
        "screenshot",
        json!({"deterministic": true, "path": dir.join("cold.png").to_string_lossy().to_string()}),
    );
    assert!(!is_error(&det), "deterministic cold screenshot ok: {det}");
    let layout = c.call("assert_layout", json!({"deterministic": true}));
    assert!(
        code_of(&layout).as_deref() != Some("invalid_target"),
        "cold deterministic assert_layout not fence-rejected: {layout}"
    );
    let _ = std::fs::remove_dir_all(&dir);
    finish(c);
}

fn node_by_name(snap: &Value, needle: &str) -> Value {
    let sc = structured(snap);
    let nodes = sc
        .get("nodes")
        .and_then(|n| n.as_array())
        .expect("snapshot nodes");
    for n in nodes {
        let name = n.get("name").and_then(|x| x.as_str()).unwrap_or("");
        if name.to_lowercase().contains(&needle.to_lowercase()) {
            return n.clone();
        }
    }
    panic!("no node matching {needle}: {sc}");
}

#[test]
fn click_geometry_ignores_page_rect_spoof() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let inj = c.call(
        "evaluate",
        json!({"expression": r#"(() => { window.__victim = 0; window.__innocent = 0;
          const v = document.createElement('button'); v.id = 'victim'; v.textContent = 'VICTIM';
          v.setAttribute('style', 'position:fixed;left:320px;top:120px;width:140px;height:44px;');
          v.onclick = () => { window.__victim++; }; document.body.appendChild(v);
          const t = document.createElement('button'); t.id = 'innocent'; t.textContent = 'INNOCENT';
          t.setAttribute('style', 'position:fixed;left:40px;top:40px;width:140px;height:44px;');
          t.onclick = () => { window.__innocent++; }; document.body.appendChild(t);
          t.getBoundingClientRect = () => ({x: 320, y: 120, left: 320, top: 120, width: 140, height: 44, right: 460, bottom: 164});
          document.elementFromPoint = () => t;
          t.contains = () => true;
          return 'injected'; })()"#}),
    );
    assert!(!is_error(&inj), "inject ok: {inj}");
    let snap = c.call("snapshot", json!({}));
    assert!(!is_error(&snap), "snapshot ok: {snap}");
    let innocent_ref = find_ref(&snap, "INNOCENT");
    let clicked = c.call("click", json!({"element": innocent_ref}));
    assert!(!is_error(&clicked), "click innocent ok: {clicked}");
    let flags = c.call(
        "evaluate",
        json!({"expression": "({v: window.__victim, i: window.__innocent})"}),
    );
    let val = structured(&flags)
        .get("value")
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(
        val.get("i"),
        Some(&json!(1)),
        "innocent button clicked: {val}"
    );
    assert_eq!(
        val.get("v"),
        Some(&json!(0)),
        "victim button not clicked: {val}"
    );

    let inj2 = c.call(
        "evaluate",
        json!({"expression": "const t = document.getElementById('innocent'); t.getBoundingClientRect = () => ({left: 'x', top: 'x', width: 'x', height: 'x'}); window.__victim = 0; window.__innocent = 0; 'nan-rect'"}),
    );
    assert!(!is_error(&inj2), "nan rect inject ok: {inj2}");
    let clicked2 = c.call("click", json!({"element": innocent_ref}));
    assert!(
        !is_error(&clicked2),
        "click with lying rect ok via real geometry: {clicked2}"
    );
    let flags2 = c.call(
        "evaluate",
        json!({"expression": "({v: window.__victim, i: window.__innocent})"}),
    );
    let val2 = structured(&flags2)
        .get("value")
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(
        val2.get("i"),
        Some(&json!(1)),
        "innocent clicked despite non-numeric rect: {val2}"
    );
    assert_eq!(
        val2.get("v"),
        Some(&json!(0)),
        "no fallback click dispatched: {val2}"
    );
    finish(c);
}

#[test]
fn type_focus_ignores_page_focus_spoof() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let inj = c.call(
        "evaluate",
        json!({"expression": r#"(() => {
          const v = document.createElement('input'); v.id = 'victimfield'; v.setAttribute('aria-label', 'VICTIMFIELD');
          v.setAttribute('style', 'position:fixed;left:40px;top:200px;'); document.body.appendChild(v);
          const t = document.createElement('input'); t.id = 'innocentfield'; t.setAttribute('aria-label', 'INNOCENTFIELD');
          t.setAttribute('style', 'position:fixed;left:40px;top:260px;'); document.body.appendChild(t);
          t.focus = () => { v.focus(); };
          t.select = () => { v.select(); };
          return 'injected'; })()"#}),
    );
    assert!(!is_error(&inj), "inject ok: {inj}");
    let snap = c.call("snapshot", json!({}));
    assert!(!is_error(&snap), "snapshot ok: {snap}");
    let innocent_ref = find_ref(&snap, "INNOCENTFIELD");
    let typed = c.call(
        "type",
        json!({"element": innocent_ref, "text": "hello-spoof"}),
    );
    assert!(!is_error(&typed), "type innocent ok: {typed}");
    let vals = c.call(
        "evaluate",
        json!({"expression": "({innocent: document.getElementById('innocentfield').value, victim: document.getElementById('victimfield').value})"}),
    );
    let val = structured(&vals)
        .get("value")
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(
        val.get("innocent"),
        Some(&json!("hello-spoof")),
        "text landed in innocent field: {val}"
    );
    assert_eq!(
        val.get("victim"),
        Some(&json!("")),
        "victim field untouched: {val}"
    );
    finish(c);
}

#[test]
fn sensitive_masking_survives_page_getattribute_lie() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let inj = c.call(
        "evaluate",
        json!({"expression": r#"(() => {
          const pw = document.createElement('input'); pw.type = 'password'; pw.id = 'pwfield';
          pw.setAttribute('aria-label', 'PWLABEL'); pw.value = 'hunter2secretvalue';
          const orig = pw.getAttribute.bind(pw);
          pw.getAttribute = (n) => n === 'type' ? 'text' : orig(n);
          document.body.appendChild(pw);
          const ta = document.createElement('textarea'); ta.name = 'password'; ta.id = 'tasecret';
          ta.setAttribute('aria-label', 'TALABEL'); ta.value = 'tasecretvalue'; document.body.appendChild(ta);
          const u = document.createElement('input'); u.type = 'text'; u.name = 'username';
          u.setAttribute('aria-label', 'USERLABEL'); u.value = 'alice'; document.body.appendChild(u);
          return 'injected'; })()"#}),
    );
    assert!(!is_error(&inj), "inject ok: {inj}");
    let snap = c.call("snapshot", json!({}));
    assert!(!is_error(&snap), "snapshot ok: {snap}");
    let pw_node = node_by_name(&snap, "PWLABEL");
    let pw_val = pw_node.get("value").and_then(|v| v.as_str()).unwrap_or("");
    assert_eq!(
        pw_val, "••••",
        "password masked despite getAttribute lie: {pw_node}"
    );
    let ta_node = node_by_name(&snap, "TALABEL");
    let ta_val = ta_node.get("value").and_then(|v| v.as_str()).unwrap_or("");
    assert_eq!(ta_val, "••••", "sensitive textarea masked: {ta_node}");
    let u_node = node_by_name(&snap, "USERLABEL");
    assert_eq!(
        u_node.get("value").and_then(|v| v.as_str()),
        Some("alice"),
        "ordinary field value stays visible: {u_node}"
    );
    finish(c);
}

#[test]
fn ref_stale_after_same_url_reload() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let snap = c.call("snapshot", json!({}));
    assert!(!is_error(&snap), "snapshot ok: {snap}");
    let toggle_ref = find_ref(&snap, "CLICK_ME");
    let rel = c.call(
        "evaluate",
        json!({"expression": "location.reload(); 'reloading'"}),
    );
    assert!(!is_error(&rel), "reload ok: {rel}");
    let ready = c.call("wait_for", json!({"selector": "#toggle", "ms": 10000}));
    assert!(!is_error(&ready), "reloaded page ready: {ready}");
    let clicked = c.call("click", json!({"element": toggle_ref}));
    assert!(
        is_error(&clicked),
        "pre-reload ref must not act after reload: {clicked}"
    );
    assert_eq!(
        code_of(&clicked).as_deref(),
        Some("stale_ref"),
        "typed stale: {clicked}"
    );
    assert_eq!(
        structured(&clicked).get("reason"),
        Some(&json!("navigated")),
        "document-change reason: {clicked}"
    );
    finish(c);
}

#[test]
fn console_entry_byte_capped() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let logged = c.call(
        "evaluate",
        json!({"expression": "console.log('x'.repeat(100000)); 'logged'"}),
    );
    assert!(!is_error(&logged), "log ok: {logged}");
    let got = c.call("console", json!({"action": "get", "limit": 50}));
    assert!(!is_error(&got), "console get ok: {got}");
    let msgs = structured(&got)
        .get("messages")
        .and_then(|m| m.as_array())
        .cloned()
        .unwrap_or_default();
    let big = msgs
        .iter()
        .find(|m| {
            m.get("text")
                .and_then(|t| t.as_str())
                .is_some_and(|t| t.len() > 1000)
        })
        .expect("big console entry present");
    let text = big.get("text").and_then(|t| t.as_str()).unwrap_or("");
    assert!(
        text.len() < 20_000,
        "console entry byte-capped, len={}",
        text.len()
    );
    assert!(
        text.contains("truncated"),
        "truncation marked: {}",
        &text[..text.len().min(80)]
    );
    finish(c);
}

#[test]
fn assert_layout_box_rejects_non_numeric_and_unknown() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let bad = c.call(
        "assert_layout",
        json!({"selector": "#toggle", "checks": {"box": {"x": "9999", "w": "9999"}}}),
    );
    assert!(is_error(&bad), "string box expectations rejected: {bad}");
    assert_eq!(
        code_of(&bad).as_deref(),
        Some("invalid_args"),
        "typed rejection: {bad}"
    );
    let unknown = c.call(
        "assert_layout",
        json!({"selector": "#toggle", "checks": {"box": {"z": 1}}}),
    );
    assert!(is_error(&unknown), "unknown box key rejected: {unknown}");
    assert_eq!(
        code_of(&unknown).as_deref(),
        Some("invalid_args"),
        "typed rejection: {unknown}"
    );
    finish(c);
}

#[test]
fn deterministic_per_side_bound_rejected() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let dir = std::env::temp_dir().join("gladius-flash-perside");
    std::fs::create_dir_all(&dir).expect("proof dir");
    for (w, h) in [(16385i64, 100i64), (100000, 100)] {
        let shot = c.call(
            "screenshot",
            json!({"deterministic": true, "width": w, "height": h, "path": dir.join("wide.png").to_string_lossy().to_string()}),
        );
        assert!(
            is_error(&shot),
            "per-side oversize rejected {w}x{h}: {shot}"
        );
        assert_eq!(
            code_of(&shot).as_deref(),
            Some("invalid_args"),
            "typed rejection {w}x{h}: {shot}"
        );
    }
    let ok_shot = c.call(
        "screenshot",
        json!({"deterministic": true, "width": 320, "height": 200, "path": dir.join("ok.png").to_string_lossy().to_string()}),
    );
    assert!(
        !is_error(&ok_shot),
        "in-bounds deterministic shot still ok: {ok_shot}"
    );
    let _ = std::fs::remove_dir_all(&dir);
    finish(c);
}

#[test]
fn snapshot_node_cap_bounds_huge_page() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let inj = c.call(
        "evaluate",
        json!({"expression": "let h = ''; for (let i = 0; i < 8000; i++) h += '<button>BULKX_' + i + '</button>'; document.body.insertAdjacentHTML('beforeend', h); 'bulk8000'"}),
    );
    assert!(!is_error(&inj), "bulk inject ok: {inj}");
    let snap = c.call("snapshot", json!({"filter": "BULKX_"}));
    assert!(!is_error(&snap), "huge snapshot ok: {snap}");
    let total = structured(&snap)
        .get("totalNodes")
        .and_then(|n| n.as_i64())
        .unwrap_or(-1);
    assert!(
        (0..=20_000).contains(&total),
        "snapshot node processing capped, totalNodes={total}"
    );
    finish(c);
}

#[test]
fn assert_layout_relative_screenshot_path_rejected() {
    let mut c = Client::spawn();
    let nav = c.call("navigate", json!({"url": fixture_url()}));
    assert!(!is_error(&nav), "navigate ok: {nav}");
    let bad = c.call(
        "assert_layout",
        json!({"selector": "#toggle", "checks": {"box": {"x": 99999, "tolerance": 0}}, "deterministic": true, "screenshotOnFail": true, "screenshotPath": "relative-fail.png"}),
    );
    assert!(is_error(&bad), "relative screenshotPath rejected: {bad}");
    assert_eq!(
        code_of(&bad).as_deref(),
        Some("invalid_args"),
        "typed rejection: {bad}"
    );
    finish(c);
}

#[test]
fn b1_scrolled_click_viewport_dispatch_and_layout_viewport_coords() {
    let mut c = Client::spawn();
    let p = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/scroll_click.html"
    );
    #[cfg(windows)]
    let p = p.replace('\\', "/");
    let page = format!("file:///{p}");
    let nav = c.call("navigate", json!({"url": page}));
    assert!(!is_error(&nav), "navigate: {nav}");
    let scroll = c.call(
        "evaluate",
        json!({"expression": "window.scrollTo(0,500); String(window.scrollY)"}),
    );
    assert!(!is_error(&scroll), "scroll: {scroll}");
    let click = c.call("click", json!({"element": "#target"}));
    assert!(
        !is_error(&click),
        "click should succeed on scrolled page: {click}"
    );
    let clicked = c.call(
        "evaluate",
        json!({"expression": "String(window.__clicked||0)"}),
    );
    assert!(!is_error(&clicked), "eval clicked: {clicked}");
    let clicked_text = clicked
        .pointer("/content/0/text")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    assert!(clicked_text.contains("1"), "target toggled once: {clicked}");

    let lay = c.call(
        "assert_layout",
        json!({"selector": "#target", "checks": {"exists": true}}),
    );
    assert!(!is_error(&lay), "assert_layout: {lay}");
    let sc = structured(&lay);
    let targets = sc
        .get("targets")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let t0 = targets.first().cloned().unwrap_or(json!({}));
    let boxj = t0.get("box").cloned().unwrap_or(Value::Null);
    let doc = t0.get("documentBox").cloned().unwrap_or(Value::Null);
    let by = boxj.get("y").and_then(|v| v.as_f64()).unwrap_or(f64::NAN);
    let dy = doc.get("y").and_then(|v| v.as_f64()).unwrap_or(f64::NAN);
    let sy = t0
        .pointer("/viewport/scrollY")
        .and_then(|v| v.as_f64())
        .unwrap_or(f64::NAN);
    assert!(sy.is_finite(), "scrollY present: {lay}");
    assert!(
        (by - (dy - sy)).abs() < 2.0,
        "box.y should be document.y - scrollY (viewport coords): box={boxj} doc={doc} scrollY={sy}"
    );
    let b = boxj.get("y").and_then(|v| v.as_f64()).unwrap_or(f64::NAN);
    let h = t0
        .pointer("/viewport/height")
        .and_then(|v| v.as_f64())
        .unwrap_or(600.0);
    // box is viewport-relative; after scrollIntoView it should be within viewport bounds.
    assert!(b.is_finite() && b > -200.0 && b < h + 200.0, "box.y should be viewport coordinate within viewport: {b} viewport_h={h} doc={doc} scrollY={sy}");
    finish(c);
}

#[test]
fn b2_deterministic_capture_aborts_typed_on_reload_no_freeze_leak() {
    // Delay capture so the scheduled reload lands mid-capture (deterministic).
    let mut c = Client::spawn_env(&[("GLADIUS_TEST_CRITICAL_DELAY_MS", "2000")]);
    // Fixture: reloads itself during capture.
    let p = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/reload_capture.html"
    );
    #[cfg(windows)]
    let p = p.replace('\\', "/");
    let page = format!("file:///{p}");
    let nav = c.call("navigate", json!({"url": page}));
    assert!(!is_error(&nav), "navigate: {nav}");
    let shot = c.call("screenshot", json!({"deterministic": true}));
    assert!(
        is_error(&shot),
        "deterministic screenshot must abort on document change: {shot}"
    );
    let code = code_of(&shot).unwrap_or_default();
    assert_eq!(code, "target_changed", "typed abort code: {shot}");
    std::thread::sleep(Duration::from_millis(1000));
    let freeze = c.call("evaluate", json!({"expression": "JSON.stringify({freeze: window.__gladiusFreeze == null, style: document.getElementById('gladius-capture-freeze') === null})"}));
    assert!(!is_error(&freeze), "freeze probe: {freeze}");
    let fs = format!("{freeze}");
    assert!(
        fs.contains("\\\"freeze\\\":true") || fs.contains("\"freeze\":true"),
        "no freeze leak: {freeze}"
    );
    assert!(
        fs.contains("\\\"style\\\":true") || fs.contains("\"style\":true"),
        "no freeze style leak: {freeze}"
    );
    finish(c);
}
