use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use futures_util::FutureExt;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, Mutex, Semaphore};
use tokio::task::JoinHandle;

use crate::browser::Browser;
use crate::tools::{self, ToolCode, ToolReason};

const LEGACY_1: &str = "2025-06-18";
const LEGACY_2: &str = "2025-11-25";
const LATEST_LEGACY: &str = "2025-11-25";
const MODERN: &str = "2026-07-28";

const MAX_IN_FLIGHT_CALLS: usize = 4;

const DEFAULT_TOOL_BUDGET_MS: u64 = 90_000;
const MIN_TOOL_BUDGET_MS: u64 = 2_000;
const MAX_TOOL_BUDGET_MS: u64 = 600_000;

fn call_budget(args: &mut Value) -> Result<Duration, crate::tools::ToolErr> {
    if let Some(v) = args.as_object_mut().and_then(|o| o.remove("_budgetMs")) {
        return match v
            .as_u64()
            .filter(|ms| (MIN_TOOL_BUDGET_MS..=MAX_TOOL_BUDGET_MS).contains(ms))
        {
            Some(ms) => Ok(Duration::from_millis(ms)),
            None => Err(crate::tools::ToolErr::typed(
                format!(
                    "_budgetMs must be an integer number of milliseconds in \
                     {MIN_TOOL_BUDGET_MS}..={MAX_TOOL_BUDGET_MS}; got {v}"
                ),
                json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BudgetMismatch.as_str(), "arg": "_budgetMs"}),
            )),
        };
    }
    Ok(Duration::from_millis(
        std::env::var("GLADIUS_TOOL_BUDGET_MS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|ms| *ms > 0)
            .unwrap_or(DEFAULT_TOOL_BUDGET_MS),
    ))
}

fn budget_timeout(tool: &str, budget: Duration) -> Value {
    crate::tools::ToolErr::typed(
        format!(
            "{tool}: call exceeded its total budget of {} ms and was stopped; nothing it had \
             started is retried (raise `_budgetMs` for a legitimately long call)",
            budget.as_millis()
        ),
        json!({"code": ToolCode::Timeout.as_str(), "reason": ToolReason::BudgetExceeded.as_str(), "tool": tool,
               "budgetMs": budget.as_millis() as u64}),
    )
    .envelope()
}

fn with_result_type(mut result: Value, modern: bool) -> Value {
    if modern {
        if let Some(obj) = result.as_object_mut() {
            obj.insert("resultType".to_string(), json!("complete"));
        }
    }
    result
}

fn quarantine_envelope(tool: &str) -> Value {
    crate::tools::ToolErr::typed(
        format!("{tool}: not executed - a previous deterministic capture outcome is unknown (its worker wedged past the restore grace and the session was invalidated); nothing was started or retried; call close, then retry"),
        json!({"code": ToolCode::EngineDead.as_str(), "reason": ToolReason::Quarantined.as_str(), "tool": tool}),
    )
    .envelope()
}

const MAX_REGISTRY_ENTRIES: usize = 1024;

fn supported_versions() -> Value {
    json!([LEGACY_1, LEGACY_2, MODERN])
}

fn is_supported(v: &str) -> bool {
    v == LEGACY_1 || v == LEGACY_2 || v == MODERN
}

fn is_legacy(v: &str) -> bool {
    v == LEGACY_1 || v == LEGACY_2
}

fn negotiate(client: Option<&str>) -> String {
    match client {
        Some(v) if is_legacy(v) => v.to_string(),
        _ => LATEST_LEGACY.to_string(),
    }
}

fn capabilities() -> Value {
    json!({
        "tools": {"listChanged": false}
    })
}

fn instructions() -> &'static str {
    static INSTRUCTIONS: LazyLock<String> = LazyLock::new(|| {
        format!(
            "Gladius Flash drives two pinned Chromium engines: chrome-headless-shell is the default (lightweight, headless-only, no window); full Chromium is opt-in with GLADIUS_ENGINE=chromium (headless by default, or headed with GLADIUS_HEADED=1 / gladius mcp --engine chromium --headed, which opens a visible window). Always start with snapshot to get stable @eN refs, then act with @eN refs or CSS selectors. All {TOOL_COUNT} tools report typed errors (structuredContent code/reason alongside the prose); tool failures are results, never protocol errors. Everything rides CDP: no OS cursor, no OS keyboard, no focus stealing; the default owned shell never shows a window, and a headed full Chromium window is only ever opened by explicit opt-in. An engine you attached with GLADIUS_CDP_URL is yours and user-owned: gladius attaches only and close detaches without killing it. screenshot {{deterministic:true}}, assert_layout and layout prove pixels and geometry without a foreground tab; screenshot writes a file by default and returns path, bytes and checksum instead of inline image data. deterministic captures are frozen for CSS/WAAPI/SMIL/media in the main document and same-process frames; canvas, WebGL and cross-process iframes are sampled.",
            TOOL_COUNT = crate::tools::TOOL_COUNT
        )
    });
    &INSTRUCTIONS
}

fn server_info() -> Value {
    let info = crate::browser::backend_info();
    let mut m = serde_json::Map::new();
    m.insert("name".to_string(), json!("gladius"));
    m.insert("title".to_string(), json!("Gladius Flash"));
    m.insert("version".to_string(), json!(env!("CARGO_PKG_VERSION")));
    if let Some(b) = info.get("backend") {
        m.insert("backend".to_string(), b.clone());
    }
    if let Some(caps) = info.get("caps") {
        m.insert("caps".to_string(), caps.clone());
    }
    if let Some(url) = info.get("cdpUrl") {
        m.insert("cdpUrl".to_string(), url.clone());
    }
    if let Some(engine) = info.get("engine") {
        m.insert("engine".to_string(), engine.clone());
    }
    if let Some(mode) = info.get("mode") {
        m.insert("mode".to_string(), mode.clone());
    }
    m.insert("count".to_string(), json!(crate::tools::TOOL_COUNT));
    let mut gated = serde_json::Map::new();
    if info.get("caps").and_then(|c| c.as_str()) != Some("render") {
        gated.insert("screenshot".to_string(), json!("requires caps: render"));
    }
    m.insert("gated".to_string(), Value::Object(gated));
    Value::Object(m)
}

fn requested_version(req: &Value) -> Option<String> {
    req.get("params")?
        .as_object()?
        .get("_meta")?
        .as_object()?
        .get("io.modelcontextprotocol/protocolVersion")?
        .as_str()
        .map(|s| s.to_string())
}

fn id_key(id: &Value) -> String {
    serde_json::to_string(id).unwrap_or_default()
}

fn needs_exec_lock(name: &str, args: &Value) -> bool {
    match name {
        "navigate" | "click" | "type" | "evaluate" | "close" => true,
        "screenshot" => args
            .get("deterministic")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        "assert_layout" => {
            args.get("screenshotOnFail")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                || args
                    .get("deterministic")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
        }
        "targets" => {
            args.get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("list")
                != "list"
        }
        "network" | "console" => matches!(
            args.get("action").and_then(|v| v.as_str()).unwrap_or("get"),
            "drain" | "clear"
        ),
        _ => false,
    }
}

struct CallState {
    handle: Option<JoinHandle<()>>,
    gen: u64,
    cancelled: bool,
    emitted: bool,
    critical: Arc<Mutex<()>>,
}

const CANCEL_GRACE: Duration = Duration::from_secs(60);

fn needs_critical_section(name: &str, args: &Value) -> bool {
    match name {
        "close" => true,
        "screenshot" => args
            .get("deterministic")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        "assert_layout" => {
            args.get("screenshotOnFail")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                || args
                    .get("deterministic")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
        }
        _ => false,
    }
}

fn abort_after_critical(handle: JoinHandle<()>, critical: Arc<Mutex<()>>) {
    tokio::spawn(async move {
        match tokio::time::timeout(CANCEL_GRACE, critical.lock()).await {
            Ok(guard) => {
                if let Some(ms) = test_abort_hold_ms() {
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                }
                if test_abort_skip() {
                    drop(guard);
                    return;
                }
                handle.abort();
                drop(guard);
            }
            Err(_) => {
                crate::log::warn(
                    "gladius::mcp",
                    format_args!(
                        "cancelled call still inside its critical section after \
                         {CANCEL_GRACE:?}; aborting anyway (the page may need a reload)"
                    ),
                );
                handle.abort();
            }
        }
    });
}

fn test_abort_skip() -> bool {
    std::env::var("GLADIUS_TEST_ABORT_SKIP")
        .map(|v| !v.trim().is_empty() && v.trim() != "0")
        .unwrap_or(false)
}

fn test_abort_hold_ms() -> Option<u64> {
    std::env::var("GLADIUS_TEST_ABORT_HOLD_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|ms| *ms > 0)
}

fn test_entry_ms() -> Option<u64> {
    std::env::var("GLADIUS_TEST_ENTRY_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|ms| *ms > 0)
}

fn test_grace_ms() -> Option<u64> {
    std::env::var("GLADIUS_TEST_GRACE_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|ms| *ms > 0)
}

type Registry = Arc<Mutex<HashMap<String, CallState>>>;

fn evict_stale_locked(map: &mut HashMap<String, CallState>) {
    if map.len() <= MAX_REGISTRY_ENTRIES {
        return;
    }
    map.retain(|_, s| !(s.cancelled && s.handle.is_none()));
}

async fn is_live(registry: &Registry, key: &str, gen: u64) -> bool {
    matches!(
        registry.lock().await.get(key),
        Some(st) if st.gen == gen && !st.cancelled
    )
}

async fn remove_if_mine(registry: &Registry, key: &str, gen: u64) {
    let mut map = registry.lock().await;
    if matches!(map.get(key), Some(st) if st.gen == gen) {
        map.remove(key);
    }
}

async fn commit_emit(
    registry: &Registry,
    key: &str,
    gen: u64,
    resp: Value,
    tx: &mpsc::UnboundedSender<Value>,
) -> bool {
    let mut map = registry.lock().await;
    let live = matches!(
        map.get(key),
        Some(st) if st.gen == gen && !st.cancelled && !st.emitted
    );
    if !live {
        if matches!(map.get(key), Some(st) if st.gen == gen) {
            map.remove(key);
        }
        return false;
    }
    if let Some(st) = map.get_mut(key) {
        st.emitted = true;
    }
    let sent = tx.send(resp).is_ok();
    map.remove(key);
    sent
}

fn panic_response(id: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id,
        "error": {"code": -32603, "message": "internal error"}})
}

#[allow(clippy::too_many_arguments)]
async fn commit_budget(
    registry: &Registry,
    key: &str,
    gen: u64,
    id: &Value,
    tool: &str,
    budget: Duration,
    modern: bool,
    tx: &mpsc::UnboundedSender<Value>,
) {
    let resp = json!({"jsonrpc": "2.0", "id": id,
        "result": with_result_type(budget_timeout(tool, budget), modern)});
    commit_emit(registry, key, gen, resp, tx).await;
}

type WorkOutput = Result<Value, Box<dyn std::any::Any + Send>>;

struct CallWork(Option<JoinHandle<WorkOutput>>);

impl CallWork {
    fn spawn<F>(fut: F) -> Self
    where
        F: std::future::Future<Output = WorkOutput> + Send + 'static,
    {
        Self(Some(tokio::spawn(fut)))
    }

    fn handle(&mut self) -> &mut JoinHandle<WorkOutput> {
        self.0.as_mut().expect("work handle already taken")
    }
}

impl Drop for CallWork {
    fn drop(&mut self) {
        if let Some(h) = self.0.take() {
            h.abort();
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum FrameRead {
    Frame(String),
    NotUtf8,
    Eof,
}

async fn read_frame<R>(reader: &mut R) -> std::io::Result<FrameRead>
where
    R: tokio::io::AsyncBufRead + Unpin,
{
    let mut buf: Vec<u8> = Vec::with_capacity(8 * 1024);
    let n = reader.read_until(b'\n', &mut buf).await?;
    if n == 0 {
        return Ok(FrameRead::Eof);
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
        if buf.last() == Some(&b'\r') {
            buf.pop();
        }
    }
    match std::str::from_utf8(&buf) {
        Ok(frame) => Ok(FrameRead::Frame(frame.to_string())),
        Err(_) => Ok(FrameRead::NotUtf8),
    }
}

pub async fn serve() -> Result<(), String> {
    let browser = Arc::new(Browser::new());
    let exec = Arc::new(Mutex::new(()));
    let sem = Arc::new(Semaphore::new(MAX_IN_FLIGHT_CALLS));
    let registry: Registry = Arc::new(Mutex::new(HashMap::new()));
    let gen_ctr = Arc::new(AtomicU64::new(0));

    let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
    let (writer_done_tx, mut writer_done_rx) = oneshot::channel::<()>();
    let writer_handle: JoinHandle<()> = tokio::spawn(async move {
        let mut out = tokio::io::stdout();
        while let Some(v) = rx.recv().await {
            let mut s = v.to_string();
            s.push('\n');
            if out.write_all(s.as_bytes()).await.is_err() {
                crate::log::warn(
                    "gladius::mcp",
                    format_args!("stdout write failed; ending serve loop"),
                );
                break;
            }
            if out.flush().await.is_err() {
                crate::log::warn(
                    "gladius::mcp",
                    format_args!("stdout flush failed; ending serve loop"),
                );
                break;
            }
        }
        let _ = writer_done_tx.send(());
    });

    let mut reader = BufReader::new(tokio::io::stdin());
    loop {
        let next: FrameRead = tokio::select! {
            biased;
            _ = &mut writer_done_rx => {
                break;
            }
            next = read_frame(&mut reader) => {
                next.map_err(|e| format!("stdin: {e}"))?
            }
        };
        let line = match next {
            FrameRead::Eof => {
                crate::log::info("gladius::mcp", format_args!("stdin EOF; shutting down"));
                break;
            }
            FrameRead::NotUtf8 => {
                crate::log::debug("gladius::mcp", format_args!("non-UTF-8 frame discarded"));
                if send_resp(
                    &tx,
                    json!({"jsonrpc": "2.0", "id": null,
                           "error": {"code": -32700, "message": "parse error"}}),
                )
                .is_err()
                {
                    break;
                }
                continue;
            }
            FrameRead::Frame(s) => s,
        };
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => {
                crate::log::debug(
                    "gladius::mcp",
                    format_args!("unparseable JSON frame discarded"),
                );
                if send_resp(
                    &tx,
                    json!({"jsonrpc": "2.0", "id": null,
                           "error": {"code": -32700, "message": "parse error"}}),
                )
                .is_err()
                {
                    break;
                }
                continue;
            }
        };
        if req.is_array() || !req.is_object() {
            if send_resp(
                &tx,
                json!({"jsonrpc": "2.0", "id": null,
                       "error": {"code": -32600, "message": "invalid request"}}),
            )
            .is_err()
            {
                break;
            }
            continue;
        }
        let has_id = req
            .as_object()
            .map(|o| o.contains_key("id"))
            .unwrap_or(false);
        if req.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0") {
            let echo = match req.get("id") {
                Some(v) if v.is_string() || v.is_number() => v.clone(),
                _ => Value::Null,
            };
            if send_resp(
                &tx,
                json!({"jsonrpc": "2.0", "id": echo,
                       "error": {"code": -32600, "message": "invalid request"}}),
            )
            .is_err()
            {
                break;
            }
            continue;
        }
        if has_id {
            let raw = req.get("id").cloned().unwrap_or(Value::Null);
            if !(raw.is_string() || raw.is_number() || raw.is_null()) {
                if send_resp(
                    &tx,
                    json!({"jsonrpc": "2.0", "id": null,
                           "error": {"code": -32600, "message": "invalid request"}}),
                )
                .is_err()
                {
                    break;
                }
                continue;
            }
            let key = id_key(&raw);
            let mut map = registry.lock().await;
            let taken = match map.get_mut(&key) {
                Some(old) => {
                    old.cancelled = true;
                    old.handle.take().map(|h| (h, old.critical.clone()))
                }
                None => None,
            };
            map.remove(&key);
            drop(map);
            if let Some((h, critical)) = taken {
                abort_after_critical(h, critical);
            }
        }
        let method = req
            .get("method")
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string();
        if method == "notifications/cancelled" {
            handle_cancel(&req, &registry, &tx).await;
            if tx.is_closed() {
                break;
            }
            continue;
        }
        if method == "tools/call" {
            dispatch_call(req, &browser, &exec, &sem, &registry, &gen_ctr, &tx).await;
            if tx.is_closed() {
                break;
            }
            continue;
        }
        if let Some(resp) = handle_fast(&req, &browser).await {
            if send_resp(&tx, resp).is_err() {
                break;
            }
        }
    }

    {
        let mut map = registry.lock().await;
        for (_, mut st) in map.drain() {
            if let Some(h) = st.handle.take() {
                h.abort();
            }
        }
    }
    drop(tx);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), writer_handle).await;
    let _ = tokio::time::timeout(std::time::Duration::from_secs(10), browser.close()).await;
    Ok(())
}

fn send_resp(tx: &mpsc::UnboundedSender<Value>, v: Value) -> Result<(), ()> {
    tx.send(v).map_err(|_| ())
}

fn known_tool(name: &str) -> bool {
    crate::tools::list()
        .get("tools")
        .and_then(|t| t.as_array())
        .map(|a| {
            a.iter()
                .any(|t| t.get("name").and_then(|n| n.as_str()) == Some(name))
        })
        .unwrap_or(false)
}

async fn handle_cancel(req: &Value, registry: &Registry, _tx: &mpsc::UnboundedSender<Value>) {
    let Some(rid) = req.get("params").and_then(|p| p.get("requestId")) else {
        return;
    };
    let key = id_key(rid);
    let mut map = registry.lock().await;
    let Some(st) = map.get_mut(&key) else {
        return;
    };
    if st.emitted {
        return;
    }
    st.cancelled = true;
    st.emitted = true;
    let taken = st.handle.take().map(|h| (h, st.critical.clone()));
    map.remove(&key);
    evict_stale_locked(&mut map);
    drop(map);
    if let Some((h, critical)) = taken {
        abort_after_critical(h, critical);
    }
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_call(
    req: Value,
    browser: &Arc<Browser>,
    exec: &Arc<Mutex<()>>,
    sem: &Arc<Semaphore>,
    registry: &Registry,
    gen_ctr: &Arc<AtomicU64>,
    tx: &mpsc::UnboundedSender<Value>,
) {
    if !req
        .as_object()
        .map(|o| o.contains_key("id"))
        .unwrap_or(false)
    {
        return;
    }
    let raw_id = req.get("id").cloned().unwrap_or(Value::Null);
    if !(raw_id.is_string() || raw_id.is_number() || raw_id.is_null()) {
        let _ = send_resp(
            tx,
            json!({"jsonrpc": "2.0", "id": null,
                "error": {"code": -32600, "message": "invalid request"}}),
        );
        return;
    }
    let id = raw_id;
    let jsonrpc_ok = req.get("jsonrpc").and_then(|v| v.as_str()) == Some("2.0");
    if !jsonrpc_ok {
        let _ = send_resp(
            tx,
            json!({"jsonrpc": "2.0", "id": id,
                "error": {"code": -32600, "message": "invalid request"}}),
        );
        return;
    }
    let requested = requested_version(&req);
    if let Some(ref v) = requested {
        if !is_supported(v) {
            let _ = send_resp(
                tx,
                json!({"jsonrpc": "2.0", "id": id,
                    "error": {"code": -32022, "message": "unsupported protocol version",
                        "data": {"supported": supported_versions(), "requested": v}}}),
            );
            return;
        }
    }
    let modern = requested.as_deref() == Some(MODERN);
    let params = req.get("params").cloned().unwrap_or(json!({}));
    let name = params
        .get("name")
        .and_then(|n| n.as_str())
        .unwrap_or("")
        .to_string();
    if name.is_empty() {
        let _ = send_resp(
            tx,
            json!({"jsonrpc": "2.0", "id": id,
                "error": {"code": -32602, "message": "missing tool name"}}),
        );
        return;
    }
    if !known_tool(&name) {
        let _ = send_resp(
            tx,
            json!({"jsonrpc": "2.0", "id": id,
                "error": {"code": -32602, "message": format!("Unknown tool: {name}")}}),
        );
        return;
    }
    let args = params.get("arguments").cloned().unwrap_or(json!({}));
    let mut args = args;
    let budget = match call_budget(&mut args) {
        Ok(b) => b,
        Err(e) => {
            let _ = send_resp(
                tx,
                json!({"jsonrpc": "2.0", "id": id,
                    "result": with_result_type(e.envelope(), modern)}),
            );
            return;
        }
    };
    let key = id_key(&id);
    let gen = gen_ctr.fetch_add(1, Ordering::Relaxed);
    let superseded = {
        let mut map = registry.lock().await;
        let taken = match map.get_mut(&key) {
            Some(old) => {
                old.cancelled = true;
                old.handle.take().map(|h| (h, old.critical.clone()))
            }
            None => None,
        };
        if taken.is_some() {
            map.remove(&key);
        }
        taken
    };
    if let Some((h, critical)) = superseded {
        abort_after_critical(h, critical);
    }
    let permit = match sem.clone().try_acquire_owned() {
        Ok(p) => p,
        Err(_) => {
            let _ = send_resp(
                tx,
                json!({"jsonrpc": "2.0", "id": id,
                    "error": {"code": -32603, "message": "Server busy"}}),
            );
            return;
        }
    };
    let critical = Arc::new(Mutex::new(()));
    {
        let mut map = registry.lock().await;
        evict_stale_locked(&mut map);
        let taken = match map.get_mut(&key) {
            Some(old) => {
                old.cancelled = true;
                old.handle.take().map(|h| (h, old.critical.clone()))
            }
            None => None,
        };
        if let Some((h, prev_critical)) = taken {
            abort_after_critical(h, prev_critical);
        }
        map.insert(
            key.clone(),
            CallState {
                handle: None,
                gen,
                cancelled: false,
                emitted: false,
                critical: critical.clone(),
            },
        );
    }
    let browser = browser.clone();
    let exec = exec.clone();
    let tx_task = tx.clone();
    let registry_task = registry.clone();
    let lock_needed = needs_exec_lock(&name, &args);
    let section_needed = needs_critical_section(&name, &args);
    let critical_task = critical.clone();
    let key_task = key.clone();
    let tool_name = name.clone();
    let handle: JoinHandle<()> = tokio::spawn(async move {
        let _permit = permit;
        if !is_live(&registry_task, &key_task, gen).await {
            remove_if_mine(&registry_task, &key_task, gen).await;
            return;
        }
        let deadline = tokio::time::Instant::now() + budget;
        let exec_guard = if lock_needed {
            match tokio::time::timeout_at(deadline, exec.clone().lock_owned()).await {
                Ok(g) => Some(g),
                Err(_) => {
                    commit_budget(
                        &registry_task,
                        &key_task,
                        gen,
                        &id,
                        &tool_name,
                        budget,
                        modern,
                        &tx_task,
                    )
                    .await;
                    return;
                }
            }
        } else {
            None
        };
        if !is_live(&registry_task, &key_task, gen).await {
            remove_if_mine(&registry_task, &key_task, gen).await;
            return;
        }
        if lock_needed && tool_name != "close" && browser.capture_quarantined() {
            let resp = json!({"jsonrpc": "2.0", "id": id,
                "result": with_result_type(quarantine_envelope(&tool_name), modern)});
            commit_emit(&registry_task, &key_task, gen, resp, &tx_task).await;
            return;
        }
        if let Some(ms) = test_entry_ms() {
            if tokio::time::timeout_at(deadline, tokio::time::sleep(Duration::from_millis(ms)))
                .await
                .is_err()
            {
                drop(exec_guard);
                commit_budget(
                    &registry_task,
                    &key_task,
                    gen,
                    &id,
                    &tool_name,
                    budget,
                    modern,
                    &tx_task,
                )
                .await;
                return;
            }
        }
        let section = if section_needed {
            match tokio::time::timeout_at(deadline, critical_task.clone().lock_owned()).await {
                Ok(g) => Some(g),
                Err(_) => {
                    drop(exec_guard);
                    commit_budget(
                        &registry_task,
                        &key_task,
                        gen,
                        &id,
                        &tool_name,
                        budget,
                        modern,
                        &tx_task,
                    )
                    .await;
                    return;
                }
            }
        } else {
            None
        };
        if !is_live(&registry_task, &key_task, gen).await {
            remove_if_mine(&registry_task, &key_task, gen).await;
            return;
        }
        let browser_reap = browser.clone();
        let fence = if section_needed && tool_name != "close" {
            match tokio::time::timeout_at(deadline, browser.session_fence_token()).await {
                Ok(Ok(f)) => Some(f),
                Ok(Err(e)) => {
                    let resp = json!({"jsonrpc": "2.0", "id": id,
                        "result": with_result_type(crate::tools::ToolErr::from(e).envelope(), modern)});
                    commit_emit(&registry_task, &key_task, gen, resp, &tx_task).await;
                    return;
                }
                Err(_) => {
                    commit_budget(
                        &registry_task,
                        &key_task,
                        gen,
                        &id,
                        &tool_name,
                        budget,
                        modern,
                        &tx_task,
                    )
                    .await;
                    return;
                }
            }
        } else {
            None
        };
        let mut work = CallWork::spawn(async move {
            let _section = section;
            let guarded = std::panic::AssertUnwindSafe(async {
                tools::call_modern(&name, &args, &browser, modern).await
            })
            .catch_unwind();
            match fence {
                Some(f) => f.scope(guarded).await,
                None => guarded.await,
            }
        });
        let outcome = tokio::time::timeout_at(deadline, work.handle()).await;
        let resp_opt = match outcome {
            Ok(Ok(Ok(result))) => Some(json!({"jsonrpc": "2.0", "id": id,
                    "result": with_result_type(result, modern)})),
            Ok(Ok(Err(_))) | Ok(Err(_)) => Some(panic_response(&id)),
            Err(_) => {
                commit_budget(
                    &registry_task,
                    &key_task,
                    gen,
                    &id,
                    &tool_name,
                    budget,
                    modern,
                    &tx_task,
                )
                .await;
                if section_needed {
                    let grace = test_grace_ms()
                        .map(Duration::from_millis)
                        .unwrap_or(CANCEL_GRACE);
                    if tokio::time::timeout(grace, work.handle()).await.is_err() {
                        let binding = browser_reap.begin_poison_capture().await;
                        tokio::spawn(async move {
                            browser_reap.invalidate_poisoned(&binding).await;
                            let _ = work.handle().await;
                            browser_reap.clear_capture_quarantine(binding.epoch);
                        });
                    }
                } else {
                    drop(exec_guard);
                }
                return;
            }
        };
        if let Some(resp) = resp_opt {
            commit_emit(&registry_task, &key_task, gen, resp, &tx_task).await;
        } else {
            remove_if_mine(&registry_task, &key_task, gen).await;
        }
    });
    {
        let mut map = registry.lock().await;
        match map.get_mut(&key) {
            Some(st) if st.gen == gen && !st.emitted => {
                st.handle = Some(handle);
            }
            _ => {
                handle.abort();
            }
        }
    }
}

async fn handle_fast(req: &Value, _browser: &Arc<Browser>) -> Option<Value> {
    let has_id = req
        .as_object()
        .map(|o| o.contains_key("id"))
        .unwrap_or(false);
    if !has_id {
        return None;
    }
    let raw_id = req.get("id").cloned().unwrap_or(Value::Null);
    if !(raw_id.is_string() || raw_id.is_number() || raw_id.is_null()) {
        return Some(json!({"jsonrpc": "2.0", "id": null,
            "error": {"code": -32600, "message": "invalid request"}}));
    }
    let id = raw_id;
    let jsonrpc_ok = req.get("jsonrpc").and_then(|v| v.as_str()) == Some("2.0");
    let method = match req.get("method").and_then(|m| m.as_str()) {
        Some(m) if !m.is_empty() => m.to_string(),
        _ => {
            return Some(json!({"jsonrpc": "2.0", "id": id,
                "error": {"code": -32600, "message": "invalid request"}}));
        }
    };
    if !jsonrpc_ok {
        return Some(json!({"jsonrpc": "2.0", "id": id,
            "error": {"code": -32600, "message": "invalid request"}}));
    }
    let requested = requested_version(req);
    if let Some(ref v) = requested {
        if !is_supported(v) {
            return Some(json!({"jsonrpc": "2.0", "id": id,
                "error": {"code": -32022, "message": "unsupported protocol version",
                    "data": {"supported": supported_versions(), "requested": v}}}));
        }
    }
    let modern = requested.as_deref() == Some(MODERN);
    match method.as_str() {
        "initialize" => {
            let client_ver = req
                .get("params")
                .and_then(|p| p.get("protocolVersion"))
                .and_then(|v| v.as_str());
            let ver = negotiate(client_ver);
            Some(json!({"jsonrpc": "2.0", "id": id, "result": {
                "protocolVersion": ver,
                "capabilities": capabilities(),
                "serverInfo": server_info(),
                "instructions": instructions()
            }}))
        }
        "server/discover" => Some(json!({"jsonrpc": "2.0", "id": id, "result": {
            "supportedVersions": supported_versions(),
            "capabilities": capabilities(),
            "serverInfo": server_info(),
            "instructions": instructions(),
            "resultType": "complete",
            "ttlMs": 0,
            "cacheScope": "private"
        }})),
        "notifications/initialized" => None,
        "notifications/cancelled" => None,
        "ping" => {
            let mut result = json!({});
            if modern {
                result["resultType"] = json!("complete");
            }
            Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
        }
        "tools/list" => {
            let mut result = crate::tools::list();
            if modern {
                if let Some(obj) = result.as_object_mut() {
                    obj.insert("resultType".to_string(), json!("complete"));
                    obj.insert("ttlMs".to_string(), json!(0));
                    obj.insert("cacheScope".to_string(), json!("private"));
                }
            }
            Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
        }
        "tools/call" => Some(json!({"jsonrpc": "2.0", "id": id,
                "error": {"code": -32601, "message": "method not found"}})),
        _ => Some(json!({"jsonrpc": "2.0", "id": id,
                "error": {"code": -32601, "message": "method not found"}})),
    }
}

#[cfg(test)]
mod frame_read_tests {
    use super::{read_frame, FrameRead};
    use tokio::io::{AsyncBufReadExt, BufReader};

    async fn ours(bytes: &[u8]) -> (Vec<String>, usize) {
        let mut reader = BufReader::new(bytes);
        let mut frames = Vec::new();
        let mut not_utf8 = 0;
        loop {
            match read_frame(&mut reader)
                .await
                .expect("a byte slice never fails to read")
            {
                FrameRead::Eof => break,
                FrameRead::Frame(s) => frames.push(s),
                FrameRead::NotUtf8 => not_utf8 += 1,
            }
        }
        (frames, not_utf8)
    }

    async fn reference(bytes: &[u8]) -> Result<Vec<String>, std::io::Error> {
        let mut lines = BufReader::new(bytes).lines();
        let mut out = Vec::new();
        while let Some(line) = lines.next_line().await? {
            out.push(line);
        }
        Ok(out)
    }

    #[tokio::test]
    async fn terminator_shapes_match_lines() {
        assert_eq!(ours(b"x\n").await.0, vec!["x".to_string()]);
        assert_eq!(ours(b"x\r\n").await.0, vec!["x".to_string()]);
        assert_eq!(ours(b"x\r\r\n").await.0, vec!["x\r".to_string()]);
        assert_eq!(ours(b"x\r").await.0, vec!["x\r".to_string()]);
        assert_eq!(
            ours(b"a\r\r\nb\r").await.0,
            vec!["a\r".to_string(), "b\r".to_string()]
        );
    }

    #[tokio::test]
    async fn unterminated_final_frame_is_data_then_eof() {
        let mut reader = BufReader::new(&b"x\r"[..]);
        assert_eq!(
            read_frame(&mut reader).await.unwrap(),
            FrameRead::Frame("x\r".to_string()),
            "an unterminated frame is delivered as data"
        );
        assert_eq!(
            read_frame(&mut reader).await.unwrap(),
            FrameRead::Eof,
            "only the following zero-byte read is EOF"
        );
    }

    #[tokio::test]
    async fn differential_against_tokio_lines() {
        let vectors: Vec<&[u8]> = vec![
            b"",
            b"\n",
            b"\r\n",
            b"\r",
            b"\r\r\n",
            b"x\n",
            b"x\r\n",
            b"x\r\r\n",
            b"x\r",
            b"x\r\r",
            b"a\nb\nc",
            b"a\r\nb\n\r\r\nc\r",
            br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\r\n",
            b"no-terminator-then-a-newline\nand-a-tail",
        ];
        let mut total_payloads = 0;
        for bytes in vectors {
            let (mine, not_utf8) = ours(bytes).await;
            assert_eq!(not_utf8, 0, "fixture {bytes:?} is valid UTF-8");
            let theirs = reference(bytes).await.expect("fixture is valid UTF-8");
            assert_eq!(
                mine, theirs,
                "terminator handling diverged from Lines for {bytes:?}"
            );
            total_payloads += mine.len();
        }
        assert!(
            total_payloads > 10,
            "differential compared too little to mean anything: {total_payloads} payloads"
        );

        let invalid = &b"{\"jsonrpc\":\"2.0\",\"x\":\"\x80\"}\n"[..];
        assert!(reference(invalid).await.is_err(), "Lines must reject it");
        assert_eq!(ours(invalid).await.1, 1, "ours must report NotUtf8");
    }
}

#[cfg(test)]
mod concurrency_tests {
    use super::*;

    fn test_registry() -> Registry {
        Arc::new(Mutex::new(HashMap::new()))
    }

    fn live_state(gen: u64) -> CallState {
        CallState {
            handle: None,
            gen,
            cancelled: false,
            emitted: false,
            critical: Arc::new(Mutex::new(())),
        }
    }

    #[tokio::test]
    async fn commit_sends_once_for_live_call() {
        let reg = test_registry();
        let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
        reg.lock().await.insert("1".to_string(), live_state(9));
        let resp = json!({"jsonrpc": "2.0", "id": 1, "result": {}});
        assert!(commit_emit(&reg, "1", 9, resp.clone(), &tx).await);
        assert_eq!(rx.recv().await, Some(resp));
        assert!(!reg.lock().await.contains_key("1"));
    }

    #[tokio::test]
    async fn commit_silent_when_cancelled() {
        let reg = test_registry();
        let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
        reg.lock().await.insert(
            "1".to_string(),
            CallState {
                handle: None,
                gen: 9,
                cancelled: true,
                emitted: false,
                critical: Arc::new(Mutex::new(())),
            },
        );
        let resp = json!({"jsonrpc": "2.0", "id": 1, "result": {}});
        assert!(!commit_emit(&reg, "1", 9, resp, &tx).await);
        assert!(rx.try_recv().is_err(), "cancelled call sends nothing");
        assert!(
            !reg.lock().await.contains_key("1"),
            "cancelled entry cleaned up"
        );
    }

    #[tokio::test]
    async fn commit_silent_on_stale_generation() {
        let reg = test_registry();
        let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
        reg.lock().await.insert("1".to_string(), live_state(2));
        let resp = json!({"jsonrpc": "2.0", "id": 1, "result": {}});
        assert!(!commit_emit(&reg, "1", 1, resp, &tx).await);
        assert!(rx.try_recv().is_err(), "stale generation sends nothing");
        assert!(
            reg.lock().await.contains_key("1"),
            "newest entry left for its own task"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn abort_waiter_takes_the_section_gate_first() {
        let child = tokio::spawn(async {
            std::future::pending::<()>().await;
        });
        let gate = Arc::new(Mutex::new(()));
        std::env::set_var("GLADIUS_TEST_ABORT_HOLD_MS", "600");
        abort_after_critical(child, gate.clone());

        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(
            gate.try_lock().is_err(),
            "the gate is held while the abort is pending (a queued task cannot enter)"
        );

        tokio::time::sleep(Duration::from_millis(900)).await;
        assert!(
            gate.try_lock().is_ok(),
            "the gate is released only after the abort was issued"
        );
        std::env::remove_var("GLADIUS_TEST_ABORT_HOLD_MS");
    }

    #[test]
    fn panic_response_shape() {
        let r = panic_response(&json!(42));
        assert_eq!(r.get("id"), Some(&json!(42)), "id echoed: {r}");
        assert_eq!(
            r.get("error").and_then(|e| e.get("code")),
            Some(&json!(-32603)),
            "panic maps to -32603: {r}"
        );
    }

    #[test]
    fn evict_bounds_tombstones_keeps_live() {
        let mut map = HashMap::new();
        for i in 0..1100 {
            map.insert(
                format!("c{i}"),
                CallState {
                    handle: None,
                    gen: i as u64,
                    cancelled: true,
                    emitted: false,
                    critical: Arc::new(Mutex::new(())),
                },
            );
        }
        map.insert("live".to_string(), live_state(9999));
        evict_stale_locked(&mut map);
        assert!(
            map.len() <= MAX_REGISTRY_ENTRIES,
            "tombstones bounded: {}",
            map.len()
        );
        assert!(map.contains_key("live"), "live entry kept");
        evict_stale_locked(&mut map);
        assert!(map.contains_key("live"), "no-op under bound");
    }
}

#[cfg(test)]
mod exec_lock_tests {
    use super::needs_exec_lock;
    use serde_json::json;

    #[test]
    fn capture_tools_hold_the_execution_lock() {
        for (tool, args) in [
            ("screenshot", json!({"deterministic": true})),
            ("assert_layout", json!({"screenshotOnFail": true})),
        ] {
            assert!(
                super::needs_critical_section(tool, &args),
                "{tool} mutates and restores page state: it needs the section gate"
            );
            assert!(
                needs_exec_lock(tool, &args),
                "{tool} mutates page-visible state during a capture and must hold the exec lock"
            );
        }
        assert!(!needs_exec_lock("screenshot", &json!({})));
        assert!(!needs_exec_lock(
            "screenshot",
            &json!({"deterministic": false})
        ));
        assert!(!needs_exec_lock("assert_layout", &json!({})));
        assert!(!super::needs_critical_section("screenshot", &json!({})));
        for tool in ["navigate", "click", "snapshot", "layout"] {
            assert!(
                !super::needs_critical_section(tool, &json!({})),
                "{tool} restores nothing, so it must stay abortable"
            );
        }
        for tool in ["snapshot", "wait_for", "fetch_text", "console", "network"] {
            assert!(
                !needs_exec_lock(tool, &json!({})),
                "{tool} is a pure read and must stay lock-free"
            );
        }
    }
}
