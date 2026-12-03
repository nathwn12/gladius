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

const MODERN: &str = "2026-07-28";

/// Cap on concurrent in-flight `tools/call` tasks. Past this the server
/// answers `-32603 Server busy` instead of queueing unboundedly.
const MAX_IN_FLIGHT_CALLS: usize = 4;

/// Total budget for one `tools/call` (S2.3). A wedged renderer used to turn
/// one call into minutes while holding the execution lock; the budget is what
/// makes "no call exceeds a budget" a guarantee instead of a hope.
const DEFAULT_TOOL_BUDGET_MS: u64 = 90_000;
/// Bounds of the per-call `_budgetMs` override.
const MIN_TOOL_BUDGET_MS: u64 = 2_000;
const MAX_TOOL_BUDGET_MS: u64 = 600_000;

/// Read and strip the per-call budget.
///
/// `_budgetMs` is an explicit exception to the unknown-argument gate: it is
/// removed from the arguments before any tool sees them (so no tool's
/// `check_unknown` allow-list has to name a framework argument) and validated
/// here. Precedence: `_budgetMs`, then `GLADIUS_TOOL_BUDGET_MS` (tests), then
/// the 90 s default.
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

/// Typed `timeout`/`budget_exceeded` tool result (S2.3): the call ran past its
/// total budget and was stopped. `timeout` is the existing code; the guarantee
/// that nothing exceeds a budget is what is new.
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

/// Typed `cancelled`/`client_cancelled` tool result (S2.3): the client asked
/// the call to stop and gets its answer immediately, while the call's restore
/// keeps running in the detached waiter that already guards it.
fn cancelled_result(tool: &str) -> Value {
    crate::tools::ToolErr::typed(
        format!(
            "{tool}: cancelled by the client (notifications/cancelled); the call stopped and \
             nothing is retried"
        ),
        json!({"code": ToolCode::Cancelled.as_str(), "reason": ToolReason::ClientCancelled.as_str(), "tool": tool}),
    )
    .envelope()
}

/// Bound for lingering cancelled entries (an aborted task never runs its
/// epilogue, so its entry stays until evicted). Live entries are never
/// evicted: with a 4-slot semaphore only a handful can exist at once.
const MAX_REGISTRY_ENTRIES: usize = 1024;

fn supported_versions() -> Value {
    json!([MODERN])
}

fn is_supported(v: &str) -> bool {
    v == MODERN
}

/// Basic > General fields > _meta: protocolVersion and clientCapabilities are
/// required on every request; a declared but incomplete _meta is malformed and
/// gets -32602. An absent _meta is an earlier-protocol caller.
fn incomplete_meta(id: &Value, req: &Value) -> Option<Value> {
    let meta = req.get("params")?.get("_meta")?.as_object()?;
    let missing = if meta
        .get("io.modelcontextprotocol/protocolVersion")
        .and_then(Value::as_str)
        .is_none()
    {
        "io.modelcontextprotocol/protocolVersion"
    } else if meta
        .get("io.modelcontextprotocol/clientCapabilities")
        .and_then(Value::as_object)
        .is_none()
    {
        "io.modelcontextprotocol/clientCapabilities"
    } else {
        return None;
    };
    Some(json!({"jsonrpc": "2.0", "id": id,
        "error": {"code": -32602, "message": "invalid params",
                  "data": {"missing": missing}}}))
}

/// Changelog major 8: every result carries resultType complete.
fn mark_complete(result: &mut Value) {
    if let Some(obj) = result.as_object_mut() {
        obj.insert("resultType".to_string(), json!("complete"));
    }
}

/// server/utilities/caching: complete results of discover, tools/list,
/// resources/list and resources/read carry ttlMs and cacheScope.
fn cache_hints(result: &mut Value) {
    if let Some(obj) = result.as_object_mut() {
        obj.insert("ttlMs".to_string(), json!(0));
        obj.insert("cacheScope".to_string(), json!("private"));
    }
}

/// Build-time embedded skill files (generated by build.rs).
#[derive(Clone, Copy)]
struct EmbeddedFile {
    rel_path: &'static str,
    bytes: &'static [u8],
}
#[derive(Clone, Copy)]
struct EmbeddedSkill {
    name: &'static str,
    files: &'static [EmbeddedFile],
}

static SKILLS: &[EmbeddedSkill] = include!(concat!(env!("OUT_DIR"), "/skills_generated.rs"));

fn sha256_hex(bytes: &[u8]) -> String {
    use ring::digest;
    let d = digest::digest(&digest::SHA256, bytes);
    let mut out = String::with_capacity(64);
    for b in d.as_ref() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn capabilities() -> Value {
    json!({
        "tools": {"listChanged": false},
        "resources": {},
        "extensions": {"io.modelcontextprotocol/skills": {}}
    })
}

fn skill_frontmatter(skill: &EmbeddedSkill) -> (String, String) {
    let md = skill.files.iter().find(|f| f.rel_path == "SKILL.md");
    let bytes = md.map(|f| f.bytes).unwrap_or(&[]);
    let text = std::str::from_utf8(bytes).unwrap_or("");
    let mut name = skill.name.to_string();
    let mut description = String::new();
    if let Some(rest) = text.strip_prefix("---\n") {
        if let Some(end) = rest.find("\n---") {
            let yaml = &rest[..end];
            for line in yaml.lines() {
                let line = line.trim();
                if let Some(v) = line.strip_prefix("name:") {
                    name = v.trim().trim_matches('\"').to_string();
                } else if let Some(v) = line.strip_prefix("description:") {
                    description = v.trim().trim_matches('\"').to_string();
                }
            }
        }
    }
    (name, description)
}

fn skill_resources(skill: &EmbeddedSkill) -> Vec<Value> {
    let folder = skill.name;
    let mut res: Vec<Value> = skill
        .files
        .iter()
        .map(|f| {
            let uri = format!("skill://{}/{}", folder, f.rel_path);
            json!({
                "uri": uri,
                "digest": format!("sha256:{}", sha256_hex(f.bytes)),
                "size": f.bytes.len()
            })
        })
        .collect();
    res.sort_by_key(|v| {
        v.get("uri")
            .and_then(|u| u.as_str())
            .unwrap_or("")
            .to_string()
    });
    res
}

fn skill_object(skill: &EmbeddedSkill) -> Value {
    let (name, description) = skill_frontmatter(skill);
    let uri = format!("skill://{}/SKILL.md", skill.name);
    json!({
        "uri": uri,
        "name": name,
        "frontmatter": {"name": name, "description": description},
        "resources": skill_resources(skill)
    })
}

fn find_skill_by_name(name: &str) -> Option<&'static EmbeddedSkill> {
    SKILLS.iter().find(|s| s.name == name)
}

fn parse_skill_uri(uri: &str) -> Option<(String, String)> {
    let rest = uri.strip_prefix("skill://")?;
    if rest.contains('?') || rest.contains('#') {
        return None;
    }
    let mut parts = rest.splitn(2, '/');
    let folder = parts.next()?.to_string();
    let path = parts.next().unwrap_or("").to_string();
    if folder.is_empty() || path.is_empty() {
        return None;
    }
    Some((folder, path))
}

fn find_skill_file(uri: &str) -> Option<(&'static EmbeddedSkill, &'static EmbeddedFile)> {
    let (folder, path) = parse_skill_uri(uri)?;
    let skill = find_skill_by_name(&folder)?;
    let file = skill.files.iter().find(|f| f.rel_path == path)?;
    Some((skill, file))
}

fn instructions() -> &'static str {
    static INSTRUCTIONS: LazyLock<String> = LazyLock::new(|| {
        format!(
            "Gladius is headless-only (no headed mode). Always start with snapshot to get stable @eN refs, then act with @eN refs or CSS selectors. All {TOOL_COUNT} tools report typed errors (structuredContent code/reason alongside the prose); tool failures are results, never protocol errors. Everything rides CDP: no OS cursor, no OS keyboard, no focus stealing, no visible window on the owned headless engine (an engine you attached with GLADIUS_CDP_URL is yours, and visual compare opens one scratch tab there). screenshot {{deterministic:true}}, assert_layout, layout and visual prove pixels and geometry without a foreground tab. deterministic captures are frozen for CSS/WAAPI/SMIL/media in the main document and same-process frames; canvas, WebGL and cross-process iframes are sampled.",
            TOOL_COUNT = crate::tools::TOOL_COUNT
        )
    });
    &INSTRUCTIONS
}

fn server_info() -> Value {
    let info = crate::browser::backend_info();
    let mut m = serde_json::Map::new();
    m.insert("name".to_string(), json!("gladius"));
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
    m.insert("count".to_string(), json!(crate::tools::TOOL_COUNT));
    let mut gated = serde_json::Map::new();
    if info.get("caps").and_then(|c| c.as_str()) != Some("render") {
        gated.insert("screenshot".to_string(), json!("requires caps: render"));
        gated.insert(
            "visual".to_string(),
            json!("save/compare require caps: render"),
        );
    }
    m.insert("gated".to_string(), Value::Object(gated));
    Value::Object(m)
}

/// Per-request modern detection: params._meta["io.modelcontextprotocol/protocolVersion"].
fn requested_version(req: &Value) -> Option<String> {
    req.get("params")?
        .as_object()?
        .get("_meta")?
        .as_object()?
        .get("io.modelcontextprotocol/protocolVersion")?
        .as_str()
        .map(|s| s.to_string())
}

/// Canonical request-id key shared by dispatch and cancellation:
/// `serde_json::to_string` of the raw id, so `1` and `"1"` never collide.
fn id_key(id: &Value) -> String {
    serde_json::to_string(id).unwrap_or_default()
}

/// True when the named tool mutates browser/page state and must hold the
/// execution lock. Read-only tools (snapshot, wait_for, fetch_text, targets
/// list, console/network get) run lock-free so they overlap freely.
/// `dialog` locks only for the mutating `policy` action; `network`/`console`
/// lock only for `drain`/`clear`; `targets` locks only for `select`.
///
/// `screenshot` and `assert_layout` are NOT in that free list any more: their
/// deterministic path mutates page-visible state for the duration of a
/// capture (`Emulation.setDeviceMetricsOverride`, `Emulation.setEmulatedMedia`,
/// an injected freeze stylesheet - `capture.rs`), so a capture must never
/// interleave with a navigation, a `viewport` change or another capture.
/// `visual` already holds the same lock for the same reason. The capture
/// module also takes its own connection-level lock, so the two layers agree.
fn needs_exec_lock(name: &str, args: &Value) -> bool {
    match name {
        "navigate" | "click" | "type" | "select" | "upload" | "key" | "hover" | "viewport"
        | "tabs" | "history" | "cdp" | "evaluate" | "close" => true,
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
        "visual" => true,
        "targets" => {
            args.get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("list")
                != "list"
        }
        "dialog" => args.get("action").and_then(|v| v.as_str()).unwrap_or("get") != "get",
        "network" | "console" => {
            matches!(
                args.get("action").and_then(|v| v.as_str()).unwrap_or("get"),
                "drain" | "clear"
            )
        }
        "storage" => args.get("action").and_then(|v| v.as_str()).unwrap_or("get") != "get",
        _ => false,
    }
}

/// One in-flight (or recently cancelled) call. Every transition happens
/// under the single registry lock, so cancellation and response emission
/// are totally ordered: either cancel wins (no send) or the send commits
/// first (cancel becomes a no-op). The lock is never held across tool
/// execution — only for check+send sized critical sections.
struct CallState {
    handle: Option<JoinHandle<()>>,
    /// Dispatch generation: a duplicate id supersedes the older entry, and
    /// only the newest generation may emit for the id (the older task goes
    /// silent without touching the new entry).
    gen: u64,
    cancelled: bool,
    emitted: bool,
    /// The tool this call runs, so a cancel answer can name it.
    tool: String,
    /// Cancellation-safety gate for tools that mutate page-visible state and
    /// restore it (`screenshot`, `assert_layout`, `visual`). The task holds
    /// this for the WHOLE call; a cancel waits for it before aborting, so the
    /// future can never be dropped mid-restore with the overrides applied and
    /// the locks released. See `abort_after_critical`.
    critical: Arc<Mutex<()>>,
}

/// How long a cancel waits for an in-flight critical section before aborting
/// anyway. Captures are bounded (settle cap + CDP per-call timeouts), so this
/// only fires for a wedged engine - where leaving the page dirty is the lesser
/// evil compared with a cancel that never returns.
const CANCEL_GRACE: Duration = Duration::from_secs(60);

/// Tools whose call mutates page-visible state and restores it before
/// returning: their future must not be dropped mid-section. Every one of them
/// is also exec-locked (`needs_exec_lock`), asserted by `exec_lock_tests`.
fn needs_critical_section(name: &str, args: &Value) -> bool {
    match name {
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
        "visual" => true,
        _ => false,
    }
}

/// Abort `handle` only once its critical section has finished.
///
/// A deterministic capture applies device-metrics/media/freeze-style
/// overrides and restores them at the end of the call; `visual compare` opens
/// a scratch target and closes it at the end. `JoinHandle::abort` drops the
/// future at its next await point, which would skip that cleanup while the
/// locks are released - leaving a stale override or a leaked tab.
///
/// The waiter therefore acquires the section gate and **holds it across the
/// abort**: releasing it first would let a task that is already queued on the
/// gate slip into the mutating section in the window before the abort lands
/// (the runtime polls tasks on other workers, so that window is real). With
/// the guard held, the task either never acquires the gate (it is aborted
/// while queued) or finished the section before the guard was handed over, in
/// which case the abort is a no-op. The response is already suppressed by the
/// `cancelled` flag, so nothing is emitted either way.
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
                eprintln!(
                    "[gladius] warn: cancelled call still inside its critical section after \
                     {CANCEL_GRACE:?}; aborting anyway (the page may need a reload)"
                );
                handle.abort();
            }
        }
    });
}

/// Test-only hook (never set in production): skip the abort after taking the
/// gate, so the section's liveness recheck is the only defence left.
fn test_abort_skip() -> bool {
    std::env::var("GLADIUS_TEST_ABORT_SKIP")
        .map(|v| !v.trim().is_empty() && v.trim() != "0")
        .unwrap_or(false)
}

/// Test-only hook (never set in production): hold the section gate for this
/// many milliseconds before issuing a cancelled call's abort. It exists so the
/// entry-race test can prove that a task queued on the gate cannot enter the
/// mutating section while the abort is being issued.
fn test_abort_hold_ms() -> Option<u64> {
    std::env::var("GLADIUS_TEST_ABORT_HOLD_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|ms| *ms > 0)
}

/// Test-only hook (never set in production): pause the dispatch task after the
/// execution lock and before the section gate, so a cancel can land exactly in
/// the "liveness checked, section not yet entered" window.
fn test_entry_ms() -> Option<u64> {
    std::env::var("GLADIUS_TEST_ENTRY_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|ms| *ms > 0)
}

type Registry = Arc<Mutex<HashMap<String, CallState>>>;

/// Drop lingering cancelled entries (aborted tasks never run their
/// epilogue) once the registry grows past its bound. Live entries are
/// never touched.
fn evict_stale_locked(map: &mut HashMap<String, CallState>) {
    if map.len() <= MAX_REGISTRY_ENTRIES {
        return;
    }
    map.retain(|_, s| !(s.cancelled && s.handle.is_none()));
}

/// True when (`key`, `gen`) still owns its entry and has not been
/// cancelled. Brief registry probe; never held across tool execution.
async fn is_live(registry: &Registry, key: &str, gen: u64) -> bool {
    matches!(
        registry.lock().await.get(key),
        Some(st) if st.gen == gen && !st.cancelled
    )
}

/// Remove the entry only when it is still ours; a superseded or evicted
/// entry belongs to someone else (or nobody) and is left alone.
async fn remove_if_mine(registry: &Registry, key: &str, gen: u64) {
    let mut map = registry.lock().await;
    if matches!(map.get(key), Some(st) if st.gen == gen) {
        map.remove(key);
    }
}

/// Try to commit `resp` for (`key`, `gen`): under the single registry lock,
/// send at most once and only when live. Check, mark, and send happen in
/// one critical section (the unbounded send never blocks, so no await
/// under lock), which closes the cancel-after-check race: a cancel either
/// lands before the commit (no send) or after it (harmless no-op).
/// Always removes OUR entry; never another generation's. Returns true when
/// the response was sent.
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

/// Response for a tool task that panicked: a protocol-level `-32603` for
/// the id (emitted only when the call was not cancelled), then cleanup via
/// the normal commit path.
fn panic_response(id: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id,
        "error": {"code": -32603, "message": "internal error"}})
}

/// Answer a call whose total budget ran out (S2.3): the typed
/// `timeout`/`budget_exceeded` result, committed so it is the only response
/// for the id. The caller drops the execution lock and lets the task end
/// (which releases the permit) immediately afterwards.
async fn commit_budget(
    registry: &Registry,
    key: &str,
    gen: u64,
    id: &Value,
    tool: &str,
    budget: Duration,
    tx: &mpsc::UnboundedSender<Value>,
) {
    let resp = json!({"jsonrpc": "2.0", "id": id,
        "result": budget_timeout(tool, budget)});
    commit_emit(registry, key, gen, resp, tx).await;
}

/// Output of one work task: the tool result, or the payload of a panic.
type WorkOutput = Result<Value, Box<dyn std::any::Any + Send>>;

/// The tool work of one call, in a task of its own.
///
/// The work runs separately from the dispatch task so a budget timeout can
/// release the execution lock (owned by the dispatch task) while a
/// section-holding call - a deterministic capture, a compare - is still
/// finishing its restore: the dispatch task returns, the lock guard drops, and
/// the work task keeps the section gate until the call is done. The section,
/// not the execution lock, is what forbids a second mutation overlapping a
/// still-running one.
///
/// Dropping this handle ABORTS the work, which is what the old in-task future
/// did when the dispatch task died (cancel, supersede, shutdown). The budget
/// path calls `detach` instead, so the restore is never dropped mid-section.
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

    /// Let the work finish on its own (the budget was already answered and the
    /// restore must still complete) instead of aborting it on drop.
    fn detach(mut self) {
        self.0 = None;
    }
}

impl Drop for CallWork {
    fn drop(&mut self) {
        if let Some(h) = self.0.take() {
            h.abort();
        }
    }
}

/// One stdin frame, read as bytes so a non-UTF-8 byte is a recoverable
/// protocol error instead of a fatal reader failure.
#[derive(Debug, PartialEq, Eq)]
enum FrameRead {
    Frame(String),
    NotUtf8,
    Eof,
}

/// Read one frame from stdin: bytes up to and including the next `\n`, or every
/// remaining byte when the stream ends without one.
///
/// The terminator is stripped exactly as `BufRead::lines` strips it (tokio
/// `io/util/lines.rs`): drop ONE trailing `\n`, then at most ONE `\r`. So `x\n`
/// and `x\r\n` are both `x`, `x\r\r\n` is `x\r` (the inner `\r` is payload), and
/// a `\r` with no `\n` after it is payload too. Nothing else is touched, so the
/// frame reaching `serde_json` is the rest of the bytes the client sent.
///
/// `Eof` means a read that consumed zero bytes, nothing more: a final frame
/// arriving WITHOUT a trailing `\n` is delivered first as `Frame`/`NotUtf8`
/// data, and only the following call returns `Eof`. A frame that is not valid
/// UTF-8 is `NotUtf8`, never an `io::Error`: JSON text is UTF-8 by definition,
/// so the caller answers `-32700` and keeps serving.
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

/// Serve MCP over stdio: newline-delimited JSON-RPC 2.0.
/// STDOUT carries only protocol frames; ALL logs go to STDERR.
///
/// Concurrency shape (G2a):
/// - fast methods (initialize, server/discover, tools/list, ping,
///   notifications) run inline on the read loop: they never block behind
///   a running tool.
/// - `tools/call` runs on a spawned task per request, capped by a
///   semaphore (4): past the cap the call is refused `-32603 Server busy`.
/// - one writer task owns stdout; every response travels through an
///   unbounded mpsc channel, so frames are whole lines, never interleaved.
///   A oneshot signals writer exit; the writer `JoinHandle` is awaited
///   exactly once on the shutdown path, so a dead stdout can never panic
///   the server.
/// - `notifications/cancelled` aborts the matching in-flight call task;
///   the aborted call emits no response (single-lock commit).
///
/// Shutdown (EOF or dead stdout) always closes the browser and exits 0.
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
                break;
            }
            if out.flush().await.is_err() {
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
            FrameRead::Eof => break, // EOF: cleanup below.
            FrameRead::NotUtf8 => {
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
    let _ = browser.close().await;
    Ok(())
}

/// Best-effort send through the writer channel: `Err` when the writer is
/// gone, in which case the read loop must stop.
fn send_resp(tx: &mpsc::UnboundedSender<Value>, v: Value) -> Result<(), ()> {
    tx.send(v).map_err(|_| ())
}

/// `notifications/cancelled`: under the single registry lock, answer the
/// cancelling client immediately with a typed `cancelled` (S2.3) and abort the
/// in-flight call from a detached waiter, so a capture still finishes its
/// restore. Unknown, completed, evicted, and already-emitted ids are no-ops:
/// there is nothing left to answer.
async fn handle_cancel(req: &Value, registry: &Registry, tx: &mpsc::UnboundedSender<Value>) {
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
    let tool = st.tool.clone();
    let _ = tx.send(json!({"jsonrpc": "2.0", "id": rid.clone(),
        "result": cancelled_result(&tool)}));
    let taken = st.handle.take().map(|h| (h, st.critical.clone()));
    map.remove(&key);
    evict_stale_locked(&mut map);
    drop(map);
    if let Some((h, critical)) = taken {
        abort_after_critical(h, critical);
    }
}

/// Route one `tools/call` request: inline validation errors go straight to
/// the writer; a duplicate in-flight id supersedes the older generation
/// first (idempotent with the read-loop supersede); then valid calls spawn
/// a task (or are refused `-32603` past the semaphore cap — the superseded
/// old call stays silent, so the busy error is the single in-flight
/// response for the id; completed ids remain free for sequential reuse).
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
    if let Some(err) = incomplete_meta(&id, &req) {
        let _ = send_resp(tx, err);
        return;
    }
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
    let args = params.get("arguments").cloned().unwrap_or(json!({}));
    let mut args = args;
    let budget = match call_budget(&mut args) {
        Ok(b) => b,
        Err(e) => {
            let _ = send_resp(
                tx,
                json!({"jsonrpc": "2.0", "id": id, "result": e.envelope()}),
            );
            return;
        }
    };
    let key = id_key(&id);
    let gen = gen_ctr.fetch_add(1, Ordering::Relaxed);
    {
        let mut map = registry.lock().await;
        if let Some(old) = map.get_mut(&key) {
            old.cancelled = true;
            if let Some(h) = old.handle.take() {
                h.abort();
            }
            map.remove(&key);
        }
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
                tool: name.clone(),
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
        let mut work = CallWork::spawn(async move {
            let _section = section;
            std::panic::AssertUnwindSafe(async { tools::call(&name, &args, &browser).await })
                .catch_unwind()
                .await
        });
        let outcome = tokio::time::timeout_at(deadline, work.handle()).await;
        let resp_opt = match outcome {
            Ok(Ok(Ok(mut result))) => {
                mark_complete(&mut result);
                Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
            }
            Ok(Ok(Err(_))) | Ok(Err(_)) => Some(panic_response(&id)),
            Err(_) => {
                drop(exec_guard);
                commit_budget(
                    &registry_task,
                    &key_task,
                    gen,
                    &id,
                    &tool_name,
                    budget,
                    &tx_task,
                )
                .await;
                if section_needed {
                    work.detach();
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
    if let Some(err) = incomplete_meta(&id, req) {
        return Some(err);
    }
    match method.as_str() {
        "server/discover" => Some(json!({"jsonrpc": "2.0", "id": id, "result": {
            "supportedVersions": supported_versions(),
            "capabilities": capabilities(),
            "serverInfo": server_info(),
            "instructions": instructions(),
            "resultType": "complete",
            "ttlMs": 0,
            "cacheScope": "private"
        }})),
        "notifications/cancelled" => None, // handled in the read loop; never a reply
        "tools/list" => {
            let mut result = crate::tools::list();
            mark_complete(&mut result);
            cache_hints(&mut result);
            Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
        }
        // The capability is advertised, so the method must answer (an empty
        // set is valid); -32601 here kills clients that honour capabilities.
        // Skill resources are enumerated by skills/list and read by resources/read.
        "resources/list" => {
            let mut result = json!({"resources": []});
            mark_complete(&mut result);
            cache_hints(&mut result);
            Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
        }
        "skills/list" => {
            let mut skills: Vec<Value> = SKILLS.iter().map(skill_object).collect();
            skills.sort_by_key(|v| {
                v.get("uri")
                    .and_then(|u| u.as_str())
                    .unwrap_or("")
                    .to_string()
            });
            Some(json!({"jsonrpc": "2.0", "id": id, "result": {
                "resultType": "complete",
                "skills": skills,
                "ttlMs": 0,
                "cacheScope": "private"
            }}))
        }
        "skills/get" => {
            let uri = req
                .get("params")
                .and_then(|p| p.get("uri"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            match SKILLS
                .iter()
                .find(|s| format!("skill://{}/SKILL.md", s.name) == uri)
            {
                Some(skill) => Some(json!({"jsonrpc": "2.0", "id": id, "result": {
                    "resultType": "complete",
                    "skill": skill_object(skill),
                    "ttlMs": 0,
                    "cacheScope": "private"
                }})),
                None => Some(json!({"jsonrpc": "2.0", "id": id,
                    "error": {"code": -32602, "message": "invalid params"}})),
            }
        }
        "resources/read" => {
            let uri = req
                .get("params")
                .and_then(|p| p.get("uri"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            match find_skill_file(uri) {
                Some((_skill, file)) => {
                    let mime = if file.rel_path.ends_with(".md") {
                        "text/markdown"
                    } else {
                        "text/plain"
                    };
                    let mut result = if let Ok(text) = std::str::from_utf8(file.bytes) {
                        json!({"contents": [{"uri": uri, "mimeType": mime, "text": text}]})
                    } else {
                        use base64::Engine;
                        let b64 = base64::engine::general_purpose::STANDARD.encode(file.bytes);
                        json!({"contents": [{"uri": uri, "mimeType": "application/octet-stream", "blob": b64}]})
                    };
                    mark_complete(&mut result);
                    cache_hints(&mut result);
                    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
                }
                None => Some(json!({"jsonrpc": "2.0", "id": id,
                    "error": {"code": -32602, "message": "invalid params"}})),
            }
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

    /// Every payload our reader produces from `bytes`, plus the count of
    /// non-UTF-8 frames it reported.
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

    /// The reference implementation: tokio's own `Lines` over the same bytes.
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

    /// Differential: our reader and tokio's `Lines` run the same bytes through
    /// two independent implementations and the resulting sequences must be
    /// equal value-for-value. Any future change to the stripping logic that
    /// diverges from `Lines` fails here even if the five named shapes above
    /// still pass, because the vector list covers mixed, repeated, bare and
    /// missing terminators (and the fixture set is asserted non-trivial and
    /// non-empty, so a reader that produced nothing cannot agree by accident).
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
            tool: "wait_for".to_string(),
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
                tool: "screenshot".to_string(),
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

    /// The abort waiter TAKES the section gate before aborting (the code holds
    /// that guard across `handle.abort()`, with no await between the two).
    /// Measured here: while the abort is pending the gate is unavailable to
    /// everyone else - which is what stops a task queued on the gate from being
    /// admitted around the abort. Without the acquisition (the pre-fix
    /// `handle.abort()`-only waiter) the gate stays free and this fails. The
    /// complementary defence - a cancelled call bailing on the liveness recheck
    /// under that gate - is proven end-to-end in
    /// `tests/concurrency.rs::cancel_while_queued_never_enters_the_section`.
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
                    tool: "wait_for".to_string(),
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

/// Blocking fix 2, mechanism level: the dispatcher serializes exactly the
/// tools `needs_exec_lock` names. A deterministic capture mutates page-visible
/// state (metrics override, emulated media, freeze stylesheet) and restores it,
/// so `screenshot`, `assert_layout` (its `screenshotOnFail` capture) and
/// `visual` must be in that set. This is the assertion that goes red if the
/// lock classification regresses - the integration tests then prove the
/// behaviour it buys.
#[cfg(test)]
mod exec_lock_tests {
    use super::needs_exec_lock;
    use serde_json::json;

    #[test]
    fn capture_tools_hold_the_execution_lock() {
        for (tool, args) in [
            ("screenshot", json!({"deterministic": true})),
            ("assert_layout", json!({"screenshotOnFail": true})),
            ("visual", json!({})),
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
