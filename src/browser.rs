use std::collections::{HashMap, HashSet, VecDeque};
use std::process::Stdio;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::process::Command;
use tokio::sync::{oneshot, Mutex as AsyncMutex};

use crate::tools::{typed_marker, ToolCode, ToolReason};
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{
        client::IntoClientRequest, handshake::client::Request as WsRequest,
        http::Uri as TungsteniteHttpUri, protocol::WebSocketConfig, Message,
    },
    MaybeTlsStream, WebSocketStream,
};

type WsStream = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;
type WsSink = futures_util::stream::SplitSink<WsStream, Message>;
type WsReader = futures_util::stream::SplitStream<WsStream>;

#[derive(Clone, Debug)]
pub struct DialogRecord {
    pub dtype: String,
    pub message: String,
    pub url: String,
    pub accepted: bool,
}

#[derive(Clone, Debug)]
pub struct ConsoleMsg {
    pub mtype: String,
    pub text: String,
    pub url: String,
    pub line: i64,
    pub ts: u64,
}

pub const CONSOLE_TEXT_CAP: usize = 16_384;

pub fn cap_console_text(text: &str) -> String {
    if text.len() <= CONSOLE_TEXT_CAP {
        return text.to_string();
    }
    let mut end = CONSOLE_TEXT_CAP;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…[truncated]", &text[..end])
}

impl ConsoleMsg {
    fn json(&self) -> Value {
        json!({"type": self.mtype, "text": cap_console_text(&self.text), "url": self.url,
               "line": self.line, "ts": self.ts})
    }
}

pub const CONSOLE_CAP: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoordMode {
    Viewport,
    Document,
}

pub fn decide_coord_mode(
    border: (f64, f64),
    content: (f64, f64),
    scroll: (f64, f64),
    tol: f64,
) -> Result<CoordMode, &'static str> {
    let viewport_candidate = (content.0 - scroll.0, content.1 - scroll.1);
    let d_viewport = (border.0 - viewport_candidate.0)
        .abs()
        .max((border.1 - viewport_candidate.1).abs());
    let d_doc = (border.0 - content.0)
        .abs()
        .max((border.1 - content.1).abs());
    let is_viewport = d_viewport <= tol;
    let is_doc = d_doc <= tol;
    match (is_viewport, is_doc) {
        (true, false) => Ok(CoordMode::Viewport),
        (false, true) => Ok(CoordMode::Document),
        (true, true) => Err("ambiguous: border matches both viewport and document within tolerance (zero scroll or coincident)"),
        (false, false) => Err("ambiguous: border matches neither viewport nor document within tolerance"),
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Clone, Debug)]
pub struct NetEntry {
    pub request_id: String,
    pub method: String,
    pub url: String,
    pub rtype: String,
    pub status: Option<i64>,
    pub mime: String,
    pub finished: bool,
    pub failed: bool,
    pub error_text: String,
    pub ts: u64,
}

impl NetEntry {
    fn json(&self) -> Value {
        json!({"requestId": self.request_id, "method": self.method,
               "url": self.url, "type": self.rtype,
               "status": self.status, "mime": self.mime,
               "finished": self.finished, "failed": self.failed,
               "errorText": self.error_text, "ts": self.ts})
    }
}

pub const NET_CAP: usize = 500;

#[derive(Clone, Debug)]
pub struct DialogPolicy {
    pub accept: bool,
    pub prompt_text: String,
}

impl Default for DialogPolicy {
    fn default() -> Self {
        DialogPolicy {
            accept: true,
            prompt_text: String::new(),
        }
    }
}

struct Shared {
    sink: AsyncMutex<WsSink>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>,
    next_id: AtomicU64,
    active: AsyncMutex<Option<(String, String)>>,
    dead: AtomicBool,
    owned: AtomicBool,
    dialog: AsyncMutex<Option<DialogRecord>>,
    load_notify: tokio::sync::Notify,
    tab_order: AsyncMutex<Vec<String>>,
    console: AsyncMutex<VecDeque<ConsoleMsg>>,
    net_inflight: AsyncMutex<HashSet<String>>,
    net_notify: tokio::sync::Notify,
    net_enabled: AsyncMutex<HashSet<String>>,
    viewport: AsyncMutex<Option<Value>>,
    net_log: AsyncMutex<VecDeque<NetEntry>>,
    dialog_policy: AsyncMutex<DialogPolicy>,
    extra_sessions: AsyncMutex<HashMap<String, String>>,
    capture: Arc<AsyncMutex<()>>,
    attach_gen: AtomicU64,
    coord_mode: AsyncMutex<Option<CoordMode>>,
}

impl Shared {
    async fn active_pair(&self) -> Option<(String, String)> {
        self.active.lock().await.clone()
    }

    async fn active_session(&self) -> Option<String> {
        self.active_pair().await.map(|(s, _)| s)
    }

    pub async fn coord_mode(&self) -> Option<CoordMode> {
        *self.coord_mode.lock().await
    }

    async fn active_target(&self) -> Option<String> {
        self.active_pair().await.map(|(_, t)| t)
    }

    async fn set_active_if_attach_gen(&self, session: String, target: String, gen: u64) -> bool {
        let mut guard = self.active.lock().await;
        if self.attach_gen.load(Ordering::SeqCst) != gen {
            return false;
        }
        *guard = Some((session, target));
        true
    }

    async fn take_active(&self) -> Option<(String, String)> {
        self.active.lock().await.take()
    }

    async fn clear_active(&self) {
        *self.active.lock().await = None;
    }

    async fn clear_active_if_session(&self, session: &str) {
        let mut guard = self.active.lock().await;
        if matches!(&*guard, Some((s, _)) if s == session) {
            *guard = None;
        }
    }

    #[cfg(feature = "selftest")]
    async fn clear_active_if_target(&self, target: &str) {
        let mut guard = self.active.lock().await;
        if matches!(&*guard, Some((_, t)) if t == target) {
            *guard = None;
        }
    }
}

enum Engine {
    Owned {
        child: Box<tokio::process::Child>,
        pid: u32,
        #[cfg(windows)]
        _job: Option<std::os::windows::io::OwnedHandle>,
        _record: Option<PidRecord>,
        _profile: ProfileDir,
    },
    Attached {
        cdp_url: String,
    },
}

struct Inner {
    engine: Engine,
    shared: Arc<Shared>,
    reader: tokio::task::JoinHandle<()>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BackendCaps {
    Render,
    DomOnly,
}

pub fn parse_backend_caps(s: &str) -> Result<BackendCaps, String> {
    match s.trim().to_ascii_lowercase().as_str() {
        "render" => Ok(BackendCaps::Render),
        "dom-only" => Ok(BackendCaps::DomOnly),
        other => Err(format!(
            "GLADIUS_BACKEND_CAPS: unknown value '{other}' (want 'render' or 'dom-only')"
        )),
    }
}

pub fn backend_caps() -> Result<BackendCaps, String> {
    match std::env::var("GLADIUS_BACKEND_CAPS") {
        Ok(v) if !v.trim().is_empty() => parse_backend_caps(&v),
        _ => Ok(BackendCaps::Render),
    }
}

pub fn cdp_url_override() -> Option<String> {
    std::env::var("GLADIUS_CDP_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn backend_name() -> String {
    if cdp_url_override().is_some() {
        "external-cdp".to_string()
    } else {
        "chromium".to_string()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EngineKind {
    Shell,
    Chromium,
}

impl EngineKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EngineKind::Shell => "shell",
            EngineKind::Chromium => "chromium",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "shell" | "headless-shell" | "headless" => Some(EngineKind::Shell),
            "chromium" | "chrome" | "full" => Some(EngineKind::Chromium),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EngineMode {
    Headless,
    Headed,
}

impl EngineMode {
    pub fn as_str(self) -> &'static str {
        match self {
            EngineMode::Headless => "headless",
            EngineMode::Headed => "headed",
        }
    }

    fn is_headed(self) -> bool {
        self == EngineMode::Headed
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct OwnedSelection {
    engine: EngineKind,
    mode: EngineMode,
}

/// Canonicalize a CLI `--engine` value (case-insensitive; aliases accepted).
pub fn canonical_engine_flag(value: &str) -> Result<&'static str, String> {
    EngineKind::parse(value)
        .map(EngineKind::as_str)
        .ok_or_else(|| {
            format!(
                "invalid_args: bad --engine value '{}': allowed values: shell, chromium",
                value.trim()
            )
        })
}

fn parse_engine_env() -> Result<Option<EngineKind>, String> {
    match std::env::var("GLADIUS_ENGINE") {
        Ok(v) if !v.trim().is_empty() => match EngineKind::parse(&v) {
            Some(kind) => Ok(Some(kind)),
            None => Err(typed_marker(
                ToolCode::InvalidArgs,
                ToolReason::BadValue,
                &format!(
                    "invalid_args: GLADIUS_ENGINE='{v}' is not supported; allowed values:                      shell (aliases: headless-shell, headless) or chromium (aliases:                      chrome, full), case-insensitive"
                ),
            )),
        },
        _ => Ok(None),
    }
}

fn resolve_selection(
    requested: Option<EngineKind>,
    headed: bool,
) -> Result<OwnedSelection, String> {
    let engine = requested.unwrap_or(if headed {
        EngineKind::Chromium
    } else {
        EngineKind::Shell
    });
    let mode = if headed {
        EngineMode::Headed
    } else {
        EngineMode::Headless
    };
    if engine == EngineKind::Shell && headed {
        return Err(typed_marker(
            ToolCode::InvalidArgs,
            ToolReason::BadValue,
            "invalid_args: GLADIUS_ENGINE=shell cannot run headed: chrome-headless-shell is              headless-only; unset GLADIUS_ENGINE or set GLADIUS_ENGINE=chromium              (gladius mcp --engine chromium --headed) for a headed full Chromium window",
        ));
    }
    Ok(OwnedSelection { engine, mode })
}

fn owned_selection() -> Result<OwnedSelection, String> {
    resolve_selection(parse_engine_env()?, headed_requested())
}

pub fn backend_info() -> Value {
    let caps = match backend_caps() {
        Ok(BackendCaps::DomOnly) => "dom-only",
        Ok(BackendCaps::Render) => "render",
        Err(_) => "invalid",
    };
    match cdp_url_override() {
        Some(url) => json!({"backend": backend_name(), "caps": caps, "cdpUrl": url}),
        None => {
            let mut info = json!({"backend": backend_name(), "caps": caps});
            if let Ok(requested) = parse_engine_env() {
                let headed = headed_requested();
                let engine = requested.unwrap_or(if headed {
                    EngineKind::Chromium
                } else {
                    EngineKind::Shell
                });
                let mode = if headed {
                    EngineMode::Headed
                } else {
                    EngineMode::Headless
                };
                info["engine"] = json!(engine.as_str());
                info["mode"] = json!(mode.as_str());
            }
            info
        }
    }
}

fn new_shared(sink: WsSink) -> Arc<Shared> {
    Arc::new(Shared {
        sink: AsyncMutex::new(sink),
        pending: Arc::new(Mutex::new(HashMap::new())),
        next_id: AtomicU64::new(1),
        active: AsyncMutex::new(None),
        dead: AtomicBool::new(false),
        owned: AtomicBool::new(false),
        dialog: AsyncMutex::new(None),
        load_notify: tokio::sync::Notify::new(),
        tab_order: AsyncMutex::new(Vec::new()),
        console: AsyncMutex::new(VecDeque::new()),
        net_inflight: AsyncMutex::new(HashSet::new()),
        net_notify: tokio::sync::Notify::new(),
        net_enabled: AsyncMutex::new(HashSet::new()),
        viewport: AsyncMutex::new(None),
        net_log: AsyncMutex::new(VecDeque::new()),
        dialog_policy: AsyncMutex::new(DialogPolicy::default()),
        extra_sessions: AsyncMutex::new(HashMap::new()),
        capture: Arc::new(AsyncMutex::new(())),
        attach_gen: AtomicU64::new(0),
        coord_mode: AsyncMutex::new(None),
    })
}

async fn resolve_ws_url(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.starts_with("ws://") || s.starts_with("wss://") {
        return Ok(s.to_string());
    }
    if s.starts_with("http://") || s.starts_with("https://") {
        let base = s.trim_end_matches('/');
        let ver_url = if base.ends_with("/json/version") {
            base.to_string()
        } else {
            format!("{base}/json/version")
        };
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| format!("cdp http client: {e}"))?;
        let resp = client
            .get(&ver_url)
            .send()
            .await
            .map_err(|e| format!("cdp GET {ver_url}: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("cdp GET {ver_url}: http {}", resp.status()));
        }
        let text = resp
            .text()
            .await
            .map_err(|e| format!("cdp GET {ver_url} body: {e}"))?;
        let v: Value =
            serde_json::from_str(&text).map_err(|e| format!("cdp {ver_url}: bad json: {e}"))?;
        let ws = v
            .get("webSocketDebuggerUrl")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        if ws.is_empty() {
            return Err(format!(
                "cdp {ver_url}: no webSocketDebuggerUrl in response"
            ));
        }
        return Ok(ws);
    }
    Err("GLADIUS_CDP_URL must be a ws://, wss://, http:// or https:// endpoint".to_string())
}

fn cdp_ws_config() -> WebSocketConfig {
    const MAX_CAPTURE_B64_LEN: usize = 341_333_392;
    const CDP_JSON_HEADROOM: usize = 1_048_576;
    const LIMIT: usize = MAX_CAPTURE_B64_LEN + CDP_JSON_HEADROOM;
    let mut cfg = WebSocketConfig::default();
    cfg.max_message_size = Some(LIMIT);
    cfg.max_frame_size = Some(LIMIT);
    cfg
}
async fn attach(raw: &str) -> Result<Inner, String> {
    let ws_url = resolve_ws_url(raw).await?;
    eprintln!("[gladius] backend: external-cdp {ws_url} (attach; engine not owned)");
    let (ws, _) = tokio::time::timeout(
        Duration::from_secs(10),
        connect_async_with_config(&ws_url, Some(cdp_ws_config()), false),
    )
    .await
    .map_err(|_| {
        typed_marker(
            ToolCode::EngineDead,
            ToolReason::Unreachable,
            &format!("ws connect {ws_url}: handshake timed out"),
        )
    })?
    .map_err(|e| format!("ws connect {ws_url}: {e}"))?;
    let (sink, stream) = ws.split();
    let shared = new_shared(sink);
    let reader = tokio::spawn(reader_loop(stream, shared.clone()));
    eprintln!("[gladius] browser ready attached external-cdp");
    Ok(Inner {
        engine: Engine::Attached { cdp_url: ws_url },
        shared,
        reader,
    })
}

#[derive(Clone)]
pub struct RefEntry {
    pub backend: Option<i64>,
    pub frame: String,
    pub target: String,
    pub generation: u64,
    pub document: String,
}

#[derive(Clone)]
pub struct SessionFence {
    generation: u64,
    shared: Arc<Shared>,
    target: Arc<std::sync::Mutex<Option<String>>>,
    session: Arc<std::sync::Mutex<Option<String>>>,
}

impl SessionFence {
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn target(&self) -> Option<String> {
        self.target.lock().unwrap().clone()
    }

    pub fn session(&self) -> Option<String> {
        self.session.lock().unwrap().clone()
    }

    fn bind_pair(&self, target: String, session: String) {
        let mut tg = self.target.lock().unwrap();
        let mut sg = self.session.lock().unwrap();
        if tg.is_none() && sg.is_none() {
            *tg = Some(target);
            *sg = Some(session);
        }
    }

    pub async fn scope<F: std::future::Future>(self, fut: F) -> F::Output {
        SESSION_FENCE.scope(self, fut).await
    }
}

tokio::task_local! {
    static SESSION_FENCE: SessionFence;
}

tokio::task_local! {
    static TEST_ATTACH_HOLD: (String, Duration);
}

fn fence_err() -> String {
    typed_marker(
        ToolCode::InvalidTarget,
        ToolReason::StaleSession,
        "stale session: worker fenced to its starting connection (generation/target changed by poison or close); refusing to migrate",
    )
}

#[derive(Clone)]
pub struct SnapshotCache {
    pub id: String,
    pub mode: String,
    pub frame: String,
    pub lines: Vec<String>,
    pub text: String,
    pub url: String,
    pub title: String,
    pub nodes: Vec<Value>,
    pub start: usize,
    pub filter: String,
    pub role: String,
    pub total_nodes: usize,
    pub filtered: bool,
    pub target: String,
    pub generation: u64,
    pub document: String,
}

pub struct PoisonBinding {
    pub epoch: u64,
    pub generation: u64,
    shared: Option<Arc<Shared>>,
}

pub struct Browser {
    state: AsyncMutex<Option<Inner>>,
    pid: Mutex<Option<u32>>,
    launch_lock: AsyncMutex<()>,
    respawn_used: AtomicBool,
    generation: AtomicU64,
    target_epoch: AtomicU64,
    quarantine_epoch_seq: AtomicU64,
    quarantine: Mutex<Option<u64>>,
    refs: AsyncMutex<HashMap<String, RefEntry>>,
    snap_url: AsyncMutex<String>,
    ref_seq: std::sync::atomic::AtomicUsize,
    snap_seq: std::sync::atomic::AtomicUsize,
    snap_cache: AsyncMutex<Option<SnapshotCache>>,
    snapshot_lock: AsyncMutex<()>,
}

impl Browser {
    pub fn new() -> Self {
        Browser {
            state: AsyncMutex::new(None),
            pid: Mutex::new(None),
            launch_lock: AsyncMutex::new(()),
            respawn_used: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            target_epoch: AtomicU64::new(0),
            quarantine_epoch_seq: AtomicU64::new(0),
            quarantine: Mutex::new(None),
            refs: AsyncMutex::new(HashMap::new()),
            snap_url: AsyncMutex::new(String::new()),
            ref_seq: AtomicUsize::new(0),
            snap_seq: std::sync::atomic::AtomicUsize::new(1),
            snap_cache: AsyncMutex::new(None),
            snapshot_lock: AsyncMutex::new(()),
        }
    }

    pub async fn store_refs(&self, url: String, refs: HashMap<String, RefEntry>) {
        *self.refs.lock().await = refs;
        *self.snap_url.lock().await = url;
    }

    pub async fn ref_entry(&self, id: &str) -> Option<RefEntry> {
        self.refs.lock().await.get(id).cloned()
    }

    pub fn connection_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub fn capture_quarantined(&self) -> bool {
        self.quarantine.lock().unwrap().is_some()
    }

    pub async fn begin_poison_capture(&self) -> PoisonBinding {
        let epoch = self.quarantine_epoch_seq.fetch_add(1, Ordering::SeqCst) + 1;
        *self.quarantine.lock().unwrap() = Some(epoch);
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let shared = {
            let guard = self.state.lock().await;
            guard.as_ref().map(|inner| inner.shared.clone())
        };
        self.refs.lock().await.clear();
        *self.snap_url.lock().await = String::new();
        *self.snap_cache.lock().await = None;
        PoisonBinding {
            epoch,
            generation,
            shared,
        }
    }

    pub async fn invalidate_poisoned(&self, binding: &PoisonBinding) {
        let Some(poisoned) = &binding.shared else {
            return;
        };
        if self.connection_generation() != binding.generation {
            return;
        }
        let inner = {
            let mut guard = self.state.lock().await;
            match guard.as_ref() {
                Some(inner) if Arc::ptr_eq(&inner.shared, poisoned) => guard.take(),
                _ => None,
            }
        };
        if let Some(inner) = inner {
            let _ = self.teardown_inner(inner).await;
        }
    }

    pub fn clear_capture_quarantine(&self, epoch: u64) {
        let mut guard = self.quarantine.lock().unwrap();
        if *guard == Some(epoch) {
            *guard = None;
        }
    }

    pub async fn get_coord_mode(&self) -> Option<CoordMode> {
        let shared = match self.shared().await {
            Ok(s) => s,
            Err(_) => return None,
        };
        shared.coord_mode().await
    }

    pub fn target_epoch(&self) -> u64 {
        self.target_epoch.load(Ordering::SeqCst)
    }

    pub fn is_fenced(&self) -> bool {
        SESSION_FENCE.try_with(|_| ()).is_ok()
    }

    pub async fn session_fence_token(&self) -> Result<SessionFence, String> {
        let shared = self.shared().await?;
        if !self.is_fenced() {
            ensure_session(&shared).await?;
        }
        let generation = self.connection_generation();
        let target = shared.active_target().await;
        let session = shared.active_session().await;
        Ok(SessionFence {
            generation,
            shared,
            target: Arc::new(std::sync::Mutex::new(target)),
            session: Arc::new(std::sync::Mutex::new(session)),
        })
    }

    pub async fn is_main_frame(&self, fid: &str) -> bool {
        match self.command("Page.getFrameTree", json!({}), true).await {
            Ok(v) => {
                v.get("frameTree")
                    .and_then(|t| t.get("frame"))
                    .and_then(|f| f.get("id"))
                    .and_then(|x| x.as_str())
                    == Some(fid)
            }
            Err(_) => false,
        }
    }

    pub async fn store_snapshot(&self, cache: SnapshotCache) {
        *self.snap_cache.lock().await = Some(cache);
    }

    pub async fn cached_snapshot(&self) -> Option<SnapshotCache> {
        self.snap_cache.lock().await.clone()
    }

    pub fn next_snapshot_id(&self) -> String {
        format!("s{}", self.snap_seq.fetch_add(1, Ordering::SeqCst))
    }

    pub async fn document_token(&self) -> Result<String, String> {
        self.command("DOM.enable", json!({}), true).await?;
        let v = self
            .command("DOM.getDocument", json!({"depth": 0}), true)
            .await?;
        let root = v
            .get("root")
            .ok_or_else(|| "document token: no root node".to_string())?;
        let backend = root
            .get("backendNodeId")
            .and_then(|n| n.as_i64())
            .or_else(|| root.get("nodeId").and_then(|n| n.as_i64()))
            .ok_or_else(|| "document token: root has no node id".to_string())?;
        let origin = self
            .eval("(() => { try { return String(performance.timeOrigin) + '|' + String(location.href); } catch { return ''; } })()")
            .await
            .ok()
            .and_then(|v| v.as_str().map(|s| s.to_string()))
            .unwrap_or_default();
        Ok(format!("{backend}|{origin}"))
    }

    pub async fn snap_url(&self) -> String {
        self.snap_url.lock().await.clone()
    }

    pub async fn active_target_id(&self) -> Option<String> {
        match self.shared().await {
            Ok(shared) => shared.active_target().await,
            Err(_) => None,
        }
    }

    pub async fn lock_snapshot(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.snapshot_lock.lock().await
    }

    pub fn ref_start(&self) -> usize {
        self.ref_seq.load(Ordering::SeqCst)
    }

    pub fn ref_advance(&self, n: usize) {
        self.ref_seq.fetch_add(n, Ordering::SeqCst);
    }

    pub async fn take_dialog(&self) -> Option<DialogRecord> {
        let guard = self.state.lock().await;
        let inner = match guard.as_ref() {
            Some(inner) => inner,
            None => return None,
        };
        let shared = inner.shared.clone();
        drop(guard);
        let v = shared.dialog.lock().await.take();
        v
    }

    pub async fn last_dialog(&self) -> Option<DialogRecord> {
        let guard = self.state.lock().await;
        let inner = match guard.as_ref() {
            Some(inner) => inner,
            None => return None,
        };
        let shared = inner.shared.clone();
        drop(guard);
        let v = shared.dialog.lock().await.clone();
        v
    }

    async fn shared(&self) -> Result<Arc<Shared>, String> {
        if let Ok((fence_gen, fence_shared, fence_target)) =
            SESSION_FENCE.try_with(|f| (f.generation, f.shared.clone(), f.target()))
        {
            let current = {
                let guard = self.state.lock().await;
                match guard.as_ref() {
                    Some(inner) if Arc::ptr_eq(&inner.shared, &fence_shared) => {
                        Some(inner.shared.clone())
                    }
                    _ => None,
                }
            };
            let Some(current) = current else {
                return Err(fence_err());
            };
            if self.connection_generation() != fence_gen {
                return Err(fence_err());
            }
            if let Some(bound) = fence_target {
                let cur_target = current.active_target().await;
                if cur_target.as_deref() != Some(bound.as_str()) {
                    return Err(fence_err());
                }
            }
            return Ok(current);
        }
        {
            let guard = self.state.lock().await;
            if let Some(inner) = guard.as_ref() {
                if !inner.shared.dead.load(Ordering::SeqCst) {
                    return Ok(inner.shared.clone());
                }
            }
        }
        let _launch = self.launch_lock.lock().await;
        {
            let guard = self.state.lock().await;
            if let Some(inner) = guard.as_ref() {
                if !inner.shared.dead.load(Ordering::SeqCst) {
                    return Ok(inner.shared.clone());
                }
            }
        }
        let corpse_owned = {
            let guard = self.state.lock().await;
            guard
                .as_ref()
                .map(|inner| matches!(&inner.engine, Engine::Owned { .. }))
        };
        match corpse_owned {
            Some(false) => {
                let _ = self.teardown().await;
                Err(typed_marker(
                    ToolCode::EngineDead,
                    ToolReason::Transport,
                    "the engine attached with GLADIUS_CDP_URL closed the connection; it is not \
                     gladius's to restart - start it again, call `close` to drop the stale \
                     connection, then retry",
                ))
            }
            Some(true) => {
                let _ = self.teardown().await;
                if self.respawn_used.swap(true, Ordering::SeqCst) {
                    return Err(typed_marker(
                        ToolCode::EngineDead,
                        ToolReason::RespawnFailed,
                        "the owned browser died again before it came back; call `close` and \
                         retry (the next call launches a fresh engine)",
                    ));
                }
                eprintln!("[gladius] recovery: relaunching the owned engine (once per death)");
                let inner = match launch().await {
                    Ok(inner) => inner,
                    Err(e) => {
                        return Err(typed_marker(
                            ToolCode::EngineDead,
                            ToolReason::RespawnFailed,
                            &format!(
                                "the owned browser did not come back ({e}); call `close` and \
                                 retry (the next call launches a fresh engine)"
                            ),
                        ));
                    }
                };
                self.respawn_used.store(false, Ordering::SeqCst);
                self.install(inner).await;
                Err(typed_marker(
                    ToolCode::EngineDead,
                    ToolReason::Transport,
                    "the owned engine died under this call; its single automatic relaunch \
                     succeeded and this call was not re-sent (a mutation is never replayed) - \
                     re-issue it against the fresh engine",
                ))
            }
            None => {
                if self.respawn_used.load(Ordering::SeqCst) {
                    return Err(typed_marker(
                        ToolCode::EngineDead,
                        ToolReason::RespawnFailed,
                        "the owned browser did not come back from its single automatic \
                         relaunch; call `close` and retry (the next call launches a fresh \
                         engine)",
                    ));
                }
                let inner = launch().await?;
                self.respawn_used.store(false, Ordering::SeqCst);
                Ok(self.install(inner).await)
            }
        }
    }

    async fn install(&self, inner: Inner) -> Arc<Shared> {
        let shared = inner.shared.clone();
        let owned_pid: Option<u32> = match &inner.engine {
            Engine::Owned { pid, .. } => Some(*pid),
            Engine::Attached { .. } => None,
        };
        *self.pid.lock().unwrap() = owned_pid;
        self.generation.fetch_add(1, Ordering::SeqCst);
        *self.state.lock().await = Some(inner);
        shared
    }

    pub async fn command(
        &self,
        method: &str,
        params: Value,
        attach: bool,
    ) -> Result<Value, String> {
        let shared = self.shared().await?;
        if attach {
            return send_session(&shared, method, params).await.map(|(_, v)| v);
        }
        send_raw(&shared, method, params, None).await
    }

    pub async fn eval(&self, expression: &str) -> Result<Value, String> {
        let r = self
            .command(
                "Runtime.evaluate",
                json!({"expression": expression, "returnByValue": true, "awaitPromise": true}),
                true,
            )
            .await?;
        if let Some(ex) = r.get("exceptionDetails") {
            return Err(js_thrown(ex));
        }
        let robj = r
            .get("result")
            .ok_or("evaluate: no result in response".to_string())?;
        match robj.get("value") {
            Some(v) => Ok(v.clone()),
            None => Err(js_no_value(robj)),
        }
    }

    pub async fn viewport_readback(&self) -> Result<(i64, i64, f64), String> {
        let v = self
            .eval("[window.innerWidth, window.innerHeight, window.devicePixelRatio]")
            .await?;
        let arr = v
            .as_array()
            .ok_or("viewport: read-back was not an array".to_string())?;
        let num = |i: usize| arr.get(i).and_then(|x| x.as_f64());
        let w = num(0).ok_or("viewport: no window.innerWidth in read-back".to_string())?;
        let h = num(1).ok_or("viewport: no window.innerHeight in read-back".to_string())?;
        let dpr = num(2).unwrap_or(1.0);
        Ok((w as i64, h as i64, dpr))
    }

    pub async fn viewport_override(&self) -> Option<Value> {
        let guard = self.state.lock().await;
        match guard.as_ref() {
            Some(inner) => inner.shared.viewport.lock().await.clone(),
            None => None,
        }
    }

    pub async fn capture_lock(&self) -> Result<tokio::sync::OwnedMutexGuard<()>, String> {
        if self.capture_quarantined() {
            return Err(typed_marker(
                ToolCode::EngineDead,
                ToolReason::Quarantined,
                "screenshot: previous capture outcome unknown (worker wedged past the restore grace and the session was invalidated); call close, then retry",
            ));
        }
        let shared = self.shared().await?;
        Ok(shared.capture.clone().lock_owned().await)
    }

    pub async fn mouse_click(&self, x: f64, y: f64, hover_first: bool) -> Result<(), String> {
        if hover_first {
            self.command(
                "Input.dispatchMouseEvent",
                json!({"type": "mouseMoved", "x": x, "y": y}),
                true,
            )
            .await?;
        }
        self.command(
            "Input.dispatchMouseEvent",
            json!({"type": "mousePressed", "x": x, "y": y,
                   "button": "left", "buttons": 1, "clickCount": 1}),
            true,
        )
        .await?;
        self.command(
            "Input.dispatchMouseEvent",
            json!({"type": "mouseReleased", "x": x, "y": y,
                   "button": "left", "buttons": 0, "clickCount": 1}),
            true,
        )
        .await
        .map(|_| ())
    }

    pub async fn insert_text(&self, text: &str) -> Result<(), String> {
        self.command("Input.insertText", json!({"text": text}), true)
            .await
            .map(|_| ())
    }

    pub async fn oop_session_for_frame(&self, frame_id: &str) -> Option<(String, String)> {
        for (tid, sid) in self.extra_pairs().await {
            if let Ok(doc) = self
                .cdp_raw("DOM.getDocument", json!({"depth": 0}), Some(sid.clone()))
                .await
            {
                if doc
                    .get("root")
                    .and_then(|r| r.get("frameId"))
                    .and_then(|v| v.as_str())
                    == Some(frame_id)
                {
                    return Some((tid, sid));
                }
            }
        }
        None
    }

    async fn extra_pairs(&self) -> Vec<(String, String)> {
        let guard = self.state.lock().await;
        match guard.as_ref() {
            Some(inner) => inner
                .shared
                .extra_sessions
                .lock()
                .await
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            None => Vec::new(),
        }
    }

    pub async fn eval_in_session(&self, session: &str, expression: &str) -> Result<Value, String> {
        let r = self
            .cdp_raw(
                "Runtime.evaluate",
                json!({"expression": expression, "returnByValue": true, "awaitPromise": true}),
                Some(session.to_string()),
            )
            .await?;
        if let Some(ex) = r.get("exceptionDetails") {
            return Err(js_thrown(ex));
        }
        let robj = r
            .get("result")
            .ok_or("evaluate: no result in response".to_string())?;
        match robj.get("value") {
            Some(v) => Ok(v.clone()),
            None => Err(js_no_value(robj)),
        }
    }

    pub async fn frame_owner_nodes(&self, frame_id: &str) -> Result<Vec<i64>, String> {
        let parents = self
            .frame_parents()
            .await
            .map_err(|e| format!("targets: no frame with id {frame_id}: {e}"))?;
        if !parents.contains_key(frame_id) {
            return Err(format!("targets: no frame with id {frame_id}"));
        }
        self.command("DOM.enable", json!({}), true).await?;
        let _ = self
            .command("DOM.getDocument", json!({"depth": 0, "pierce": true}), true)
            .await?;
        let mut out = Vec::new();
        let mut cur = frame_id.to_string();
        for _ in 0..=parents.len() {
            let parent = parents.get(&cur).cloned().unwrap_or_default();
            if parent.is_empty() {
                break;
            }
            let owner = self
                .command("DOM.getFrameOwner", json!({"frameId": cur}), true)
                .await
                .map_err(|e| format!("targets: no frame with id {cur}: {e}"))?;
            let backend = owner
                .get("backendNodeId")
                .and_then(|v| v.as_i64())
                .ok_or(format!(
                    "targets: no frame with id {cur}: getFrameOwner returned no node"
                ))?;
            if let Some(nid) = owner
                .get("nodeId")
                .and_then(|v| v.as_i64())
                .filter(|n| *n != 0)
            {
                out.push(nid);
            } else {
                let pushed = self
                    .command(
                        "DOM.pushNodesByBackendIdsToFrontend",
                        json!({"backendNodeIds": [backend]}),
                        true,
                    )
                    .await
                    .map_err(|e| format!("targets: no frame with id {cur}: {e}"))?;
                let nid = pushed
                    .get("nodeIds")
                    .and_then(|v| v.as_array())
                    .and_then(|a| a.first())
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                if nid == 0 {
                    return Err(format!(
                        "targets: no frame with id {cur}: owner has no node"
                    ));
                }
                out.push(nid);
            }
            cur = parent;
        }
        Ok(out)
    }

    async fn frame_parents(&self) -> Result<HashMap<String, String>, String> {
        let tree = self.frame_tree().await?;
        let mut out = HashMap::new();
        if let Some(frames) = tree.get("frames").and_then(|v| v.as_array()) {
            for f in frames {
                let id = f.get("frameId").and_then(|v| v.as_str()).unwrap_or("");
                let parent = f.get("parentId").and_then(|v| v.as_str()).unwrap_or("");
                if !id.is_empty() {
                    out.insert(id.to_string(), parent.to_string());
                }
            }
        }
        Ok(out)
    }

    async fn owner_object_id(&self, owner: &Value, frame_id: &str) -> Result<String, String> {
        let nid = owner.get("nodeId").and_then(|v| v.as_i64()).unwrap_or(0);
        if nid != 0 {
            let res = self
                .command("DOM.resolveNode", json!({"nodeId": nid}), true)
                .await
                .map_err(|e| format!("targets: no frame with id {frame_id}: {e}"))?;
            return res
                .get("object")
                .and_then(|o| o.get("objectId"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .ok_or(format!(
                    "targets: no frame with id {frame_id}: resolveNode returned no objectId"
                ));
        }
        let backend = owner
            .get("backendNodeId")
            .and_then(|v| v.as_i64())
            .ok_or(format!(
                "targets: no frame with id {frame_id}: getFrameOwner returned no node"
            ))?;
        let res = self
            .command("DOM.resolveNode", json!({"backendNodeId": backend}), true)
            .await
            .map_err(|e| format!("targets: no frame with id {frame_id}: {e}"))?;
        let oid = res
            .get("object")
            .and_then(|o| o.get("objectId"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .ok_or(format!(
                "targets: no frame with id {frame_id}: resolveNode returned no objectId"
            ))?;
        Ok(oid)
    }

    pub async fn frame_chain_points(
        &self,
        frame_id: &str,
        x: f64,
        y: f64,
    ) -> Result<Vec<(Option<String>, f64, f64)>, String> {
        let parents = self
            .frame_parents()
            .await
            .map_err(|e| format!("targets: no frame with id {frame_id}: {e}"))?;
        if !parents.contains_key(frame_id) {
            return Err(format!("targets: no frame with id {frame_id}"));
        }
        self.command("DOM.enable", json!({}), true).await?;
        let mut levels = Vec::new();
        let (mut ax, mut ay) = (x, y);
        let mut cur = frame_id.to_string();
        for _ in 0..=parents.len() {
            let parent = parents.get(&cur).cloned().unwrap_or_default();
            if parent.is_empty() {
                break;
            }
            let owner = self
                .command("DOM.getFrameOwner", json!({"frameId": cur}), true)
                .await
                .map_err(|e| format!("targets: no frame with id {cur}: {e}"))?;
            let oid = self.owner_object_id(&owner, &cur).await?;
            let _ = self
                .command(
                    "Runtime.callFunctionOn",
                    json!({"objectId": oid,
                           "functionDeclaration": "function(){try{this.scrollIntoView({block:'center',inline:'center'});}catch(e){}}",
                           "returnByValue": true}),
                    true,
                )
                .await;
            let m = self
                .command(
                    "Runtime.callFunctionOn",
                    json!({"objectId": oid,
                           "functionDeclaration": "function(){const r=this.getBoundingClientRect();const cs=getComputedStyle(this);const f=(k)=>{const v=parseFloat(cs[k]);return isNaN(v)?0:v;};return {left:r.left,top:r.top,pl:f('paddingLeft'),bl:f('borderLeftWidth'),pt:f('paddingTop'),bt:f('borderTopWidth')};}",
                           "returnByValue": true}),
                    true,
                )
                .await
                .map_err(|e| format!("targets: no frame with id {cur}: {e}"))?;
            let v = m.get("result").and_then(|r| r.get("value")).ok_or(format!(
                "targets: no frame with id {cur}: owner has no layout box"
            ))?;
            let num = |k: &str| v.get(k).and_then(|n| n.as_f64()).unwrap_or(0.0);
            ax += num("left") + num("pl") + num("bl");
            ay += num("top") + num("pt") + num("bt");
            let _ = self
                .command("Runtime.releaseObject", json!({"objectId": oid}), true)
                .await;
            let parent_is_main = parents.get(&parent).map(|g| g.is_empty()).unwrap_or(true);
            if parent_is_main {
                levels.push((None, ax, ay));
            } else {
                levels.push((Some(parent.clone()), ax, ay));
            }
            cur = parent;
        }
        Ok(levels)
    }

    #[cfg(feature = "selftest")]
    pub async fn tabs_new(&self, url: Option<&str>) -> Result<Value, String> {
        let shared = self.shared().await?;
        let open_url = url
            .filter(|u| !u.trim().is_empty())
            .unwrap_or("about:blank");
        let created = send_raw(
            &shared,
            "Target.createTarget",
            json!({"url": open_url}),
            None,
        )
        .await?;
        let tid = created
            .get("targetId")
            .and_then(|v| v.as_str())
            .ok_or("tabs: createTarget returned no targetId".to_string())?
            .to_string();
        let _ = send_raw(
            &shared,
            "Target.activateTarget",
            json!({"targetId": tid}),
            None,
        )
        .await;
        attach_to(&shared, &tid).await?;
        settle_new_tab(&shared, open_url != "about:blank").await;
        tabs_object(&shared).await
    }

    #[cfg(feature = "selftest")]
    pub async fn tabs_close(&self, index: usize) -> Result<Value, String> {
        let shared = self.shared().await?;
        ensure_session(&shared).await?;
        let infos = ordered_targets(&shared).await?;
        let t = infos
            .get(index)
            .ok_or(format!("tabs: no tab at index {index}"))?;
        let tid = t
            .get("targetId")
            .and_then(|v| v.as_str())
            .ok_or("tabs: target has no targetId".to_string())?
            .to_string();
        let was_active = shared.active_target().await == Some(tid.clone());
        send_raw(
            &shared,
            "Target.closeTarget",
            json!({"targetId": tid}),
            None,
        )
        .await?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match page_targets(&shared).await {
                Ok(infos)
                    if infos.iter().any(|t| {
                        t.get("targetId").and_then(|v| v.as_str()) == Some(tid.as_str())
                    }) =>
                {
                    if Instant::now() >= deadline {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                _ => break,
            }
        }
        if was_active {
            shared.clear_active_if_target(&tid).await;
            let rest = ordered_targets(&shared).await?;
            if let Some(first) = rest.first() {
                if let Some(fid) = first.get("targetId").and_then(|v| v.as_str()) {
                    let fid = fid.to_string();
                    let _ = send_raw(
                        &shared,
                        "Target.activateTarget",
                        json!({"targetId": fid}),
                        None,
                    )
                    .await;
                    let _ = attach_to(&shared, &fid).await;
                }
            }
        }
        let active = shared.active_target().await;
        let infos = ordered_targets(&shared).await?;
        let mut tabs = Vec::new();
        for (i, t) in infos.iter().enumerate() {
            let id = t.get("targetId").and_then(|v| v.as_str()).unwrap_or("");
            tabs.push(json!({
                "index": i,
                "url": t.get("url").and_then(|v| v.as_str()).unwrap_or(""),
                "title": t.get("title").and_then(|v| v.as_str()).unwrap_or(""),
                "active": Some(id.to_string()) == active,
            }));
        }
        Ok(json!({"tabs": tabs, "ok": true}))
    }

    async fn teardown(&self) -> Result<(), String> {
        let inner = self.state.lock().await.take();
        match inner {
            Some(inner) => self.teardown_inner(inner).await,
            None => {
                *self.pid.lock().unwrap() = None;
                Ok(())
            }
        }
    }

    async fn teardown_inner(&self, inner: Inner) -> Result<(), String> {
        let Inner {
            engine,
            shared,
            reader,
        } = inner;
        let expected_pid = match &engine {
            Engine::Owned { pid, .. } => Some(*pid),
            Engine::Attached { .. } => None,
        };
        {
            match engine {
                Engine::Owned {
                    _profile: profile,
                    _record,
                    #[cfg(windows)]
                        _job: job,
                    mut child,
                    pid,
                } => {
                    reader.abort();
                    let _ = child.start_kill();
                    let exited = tokio::time::timeout(Duration::from_secs(2), child.wait())
                        .await
                        .map(|r| r.is_ok())
                        .unwrap_or(false);
                    #[cfg(windows)]
                    let job_cover = job.is_some();
                    #[cfg(not(windows))]
                    let job_cover = true;
                    if !exited || !job_cover {
                        #[cfg(windows)]
                        if !job_cover {
                            eprintln!(
                                "[gladius] close: no job cover (assignment failed at launch); forcing kill_tree fallback for pid {pid}"
                            );
                        }
                        kill_tree_bounded(pid).await;
                        let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
                    }
                    #[cfg(windows)]
                    drop(job);
                    if let Err(e) = sweep_profile_dir(profile.path()).await {
                        eprintln!("[gladius] close: profile sweep failed: {e}");
                        return Err(e);
                    }
                }
                Engine::Attached { cdp_url } => {
                    let sid = shared.take_active().await.map(|(s, _)| s);
                    if let Some(sid) = sid {
                        let _ = tokio::time::timeout(
                            Duration::from_secs(2),
                            send_raw(
                                &shared,
                                "Target.detachFromTarget",
                                json!({"sessionId": sid}),
                                None,
                            ),
                        )
                        .await;
                    }
                    reader.abort();
                    eprintln!(
                        "[gladius] detach: external engine left running (not owned) {cdp_url}"
                    );
                }
            }
        }
        let mut pid_guard = self.pid.lock().unwrap();
        if *pid_guard == expected_pid {
            *pid_guard = None;
        }
        Ok(())
    }

    pub async fn close(&self) -> Result<(), String> {
        let epoch_at_start = *self.quarantine.lock().unwrap();
        let r = self.teardown().await;
        let mut guard = self.quarantine.lock().unwrap();
        if *guard == epoch_at_start {
            *guard = None;
        }
        drop(guard);
        self.respawn_used.store(false, Ordering::SeqCst);
        r
    }

    pub async fn wait_for_load(&self, cap: Duration) {
        let shared = {
            let guard = self.state.lock().await;
            match guard.as_ref() {
                Some(inner) => inner.shared.clone(),
                None => return,
            }
        };
        let deadline = Instant::now() + cap;
        tokio::pin!(let notified = shared.load_notify.notified(););
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match tokio::time::timeout(remaining, self.eval("document.readyState")).await {
                Ok(Ok(Value::String(s))) if s == "complete" => return,
                _ => {}
            }
            if Instant::now() >= deadline {
                return;
            }
            let remain = deadline.saturating_duration_since(Instant::now());
            tokio::select! {
                _ = &mut notified => {
                    notified.set(shared.load_notify.notified());
                }
                _ = tokio::time::sleep(remain.min(Duration::from_millis(10))) => {}
            }
        }
    }

    pub async fn console_get(&self, limit: usize) -> Value {
        let msgs: Vec<ConsoleMsg> = {
            let guard = self.state.lock().await;
            match guard.as_ref() {
                Some(inner) => inner.shared.console.lock().await.iter().cloned().collect(),
                None => Vec::new(),
            }
        };
        let total = msgs.len();
        let take = limit.min(total);
        let slice = &msgs[total - take..];
        json!({"messages": slice.iter().map(|m| m.json()).collect::<Vec<_>>(),
               "count": take, "total": total, "cap": CONSOLE_CAP})
    }

    pub async fn console_clear(&self) -> usize {
        let guard = self.state.lock().await;
        match guard.as_ref() {
            Some(inner) => inner.shared.console.lock().await.drain(..).count(),
            None => 0,
        }
    }

    pub async fn console_drain(&self, limit: usize) -> Value {
        let guard = self.state.lock().await;
        match guard.as_ref() {
            Some(inner) => {
                let mut q = inner.shared.console.lock().await;
                let total = q.len();
                let take = limit.min(total);
                let messages: Vec<Value> = q.iter().skip(total - take).map(|m| m.json()).collect();
                let cleared = q.drain(..).count();
                json!({"messages": messages, "count": take,
                       "total": total, "cap": CONSOLE_CAP, "cleared": cleared})
            }
            None => json!({"messages": [], "count": 0,
                           "total": 0, "cap": CONSOLE_CAP, "cleared": 0}),
        }
    }

    pub async fn ensure_network(&self) -> Result<(), String> {
        let shared = self.shared().await?;
        if let Some(s) = shared.active_session().await {
            if shared.net_enabled.lock().await.contains(&s) {
                return Ok(());
            }
        }
        let (session, _) = send_session(&shared, "Network.enable", json!({})).await?;
        shared.net_enabled.lock().await.insert(session);
        Ok(())
    }

    pub async fn wait_network_idle(
        &self,
        idle: Duration,
        budget: Duration,
        pinned: &mut Option<String>,
    ) -> Result<bool, String> {
        let shared = {
            let guard = self.state.lock().await;
            match guard.as_ref() {
                Some(inner) => inner.shared.clone(),
                None => return Ok(true),
            }
        };
        let deadline = Instant::now() + budget;
        let mut quiet_start: Option<Instant> = None;
        tokio::pin!(let notified = shared.net_notify.notified(););
        loop {
            if let Some(msg) = self.check_session_pin(pinned).await {
                return Err(msg);
            }
            if shared.net_inflight.lock().await.is_empty() {
                let qs = *quiet_start.get_or_insert_with(Instant::now);
                if qs.elapsed() >= idle {
                    if let Some(msg) = self.check_session_pin(pinned).await {
                        return Err(msg);
                    }
                    return Ok(true);
                }
            } else {
                quiet_start = None;
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            let remain = deadline.saturating_duration_since(Instant::now());
            tokio::select! {
                _ = &mut notified => {
                    notified.set(shared.net_notify.notified());
                }
                _ = tokio::time::sleep(remain.min(Duration::from_millis(50))) => {}
            }
        }
    }

    pub async fn cdp_raw(
        &self,
        method: &str,
        params: Value,
        session: Option<String>,
    ) -> Result<Value, String> {
        let shared = self.shared().await?;
        if session.is_some() {
            send_raw(&shared, method, params, session).await
        } else {
            send_raw(&shared, method, params, None).await
        }
    }

    pub async fn targets_all(&self) -> Result<Value, String> {
        let shared = self.shared().await?;
        let active = shared.active_target().await;
        let r = send_raw(&shared, "Target.getTargets", json!({}), None).await?;
        let infos = r
            .get("targetInfos")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut out = Vec::new();
        for t in infos {
            if t.get("url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .starts_with("devtools://")
            {
                continue;
            }
            let tid = t.get("targetId").and_then(|v| v.as_str()).unwrap_or("");
            out.push(json!({
                "targetId": tid,
                "type": t.get("type").and_then(|v| v.as_str()).unwrap_or(""),
                "url": t.get("url").and_then(|v| v.as_str()).unwrap_or(""),
                "title": t.get("title").and_then(|v| v.as_str()).unwrap_or(""),
                "active": Some(tid.to_string()) == active,
            }));
        }
        Ok(json!({"targets": out}))
    }

    pub async fn frame_tree(&self) -> Result<Value, String> {
        let shared = self.shared().await?;
        let (_, r) = send_session(&shared, "Page.getFrameTree", json!({})).await?;
        let mut frames = Vec::new();
        if let Some(tree) = r.get("frameTree") {
            flatten_frames(tree, &mut frames);
        }
        Ok(json!({"frames": frames}))
    }

    pub async fn ax_tree(&self, frame_id: Option<&str>) -> Result<Value, String> {
        let shared = self.shared().await?;
        let (session, _) = send_session(&shared, "Accessibility.enable", json!({})).await?;
        let mut params = json!({});
        if let Some(fid) = frame_id {
            params["frameId"] = json!(fid);
        }
        send_raw(
            &shared,
            "Accessibility.getFullAXTree",
            params,
            Some(session),
        )
        .await
    }

    pub async fn select_target(&self, target_id: &str) -> Result<Value, String> {
        let shared = self.shared().await?;
        let infos = send_raw(&shared, "Target.getTargets", json!({}), None)
            .await?
            .get("targetInfos")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let hit = infos
            .iter()
            .find(|t| t.get("targetId").and_then(|v| v.as_str()) == Some(target_id));
        let hit = hit.ok_or(format!("targets: no target with id {target_id}"))?;
        if hit.get("type").and_then(|v| v.as_str()) != Some("page") {
            let ty = hit.get("type").and_then(|v| v.as_str()).unwrap_or("");
            return Err(format!(
                "targets: target {target_id} is type '{ty}', not a page (select takes page targets; use evaluate target= for realms)"
            ));
        }
        let record_url = hit
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let _ = send_raw(
            &shared,
            "Target.activateTarget",
            json!({"targetId": target_id}),
            None,
        )
        .await?;
        attach_to(&shared, target_id).await?;
        let expect_page = !record_url.is_empty() && record_url != "about:blank";
        settle_new_tab(&shared, expect_page).await;
        self.target_epoch.fetch_add(1, Ordering::SeqCst);
        tabs_object(&shared).await
    }

    pub async fn eval_in_target(&self, target_id: &str, expression: &str) -> Result<Value, String> {
        let shared = self.shared().await?;
        let info = send_raw(
            &shared,
            "Target.getTargetInfo",
            json!({"targetId": target_id}),
            None,
        )
        .await
        .map_err(|e| format!("targets: no target with id {target_id}: {e}"))?;
        let ttype = info
            .get("targetInfo")
            .and_then(|t| t.get("type"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if ttype == "worker" || ttype == "shared_worker" {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let Some(sid) = shared.extra_sessions.lock().await.get(target_id).cloned() {
                    return eval_on_session(&shared, &sid, expression).await;
                }
                if Instant::now() >= deadline {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            return Err(format!(
                "targets: no live session for {ttype} target {target_id} (auto-attach event never landed)"
            ));
        }
        let sid = {
            let cached = shared.extra_sessions.lock().await.get(target_id).cloned();
            match cached {
                Some(s) => s,
                None => {
                    let attached = send_raw(
                        &shared,
                        "Target.attachToTarget",
                        json!({"targetId": target_id, "flatten": true}),
                        None,
                    )
                    .await
                    .map_err(|e| format!("targets: cannot attach to {target_id}: {e}"))?;
                    let s = attached
                        .get("sessionId")
                        .and_then(|v| v.as_str())
                        .ok_or("targets: attach returned no sessionId".to_string())?
                        .to_string();
                    shared
                        .extra_sessions
                        .lock()
                        .await
                        .insert(target_id.to_string(), s.clone());
                    let _ = send_raw(&shared, "Runtime.enable", json!({}), Some(s.clone())).await;
                    s
                }
            }
        };
        eval_on_session(&shared, &sid, expression).await
    }

    pub async fn eval_in_frame(&self, frame_id: &str, expression: &str) -> Result<Value, String> {
        let shared = self.shared().await?;
        let (_, world) = send_session(
            &shared,
            "Page.createIsolatedWorld",
            json!({"frameId": frame_id}),
        )
        .await
        .map_err(|e| format!("targets: no frame with id {frame_id}: {e}"))?;
        let ctx = world
            .get("executionContextId")
            .and_then(|v| v.as_u64())
            .ok_or("targets: isolated world returned no executionContextId".to_string())?;
        let (_, r) = send_session(
            &shared,
            "Runtime.evaluate",
            json!({"expression": expression, "contextId": ctx,
                   "returnByValue": true, "awaitPromise": true}),
        )
        .await?;
        if let Some(ex) = r.get("exceptionDetails") {
            return Err(js_thrown(ex));
        }
        let robj = r
            .get("result")
            .ok_or("evaluate: no result in response".to_string())?;
        match robj.get("value") {
            Some(v) => Ok(v.clone()),
            None => Err(js_no_value(robj)),
        }
    }

    pub async fn active_session(&self) -> Option<String> {
        let guard = self.state.lock().await;
        match guard.as_ref() {
            Some(inner) => inner.shared.active_session().await,
            None => None,
        }
    }

    pub async fn check_session_pin(&self, pinned: &mut Option<String>) -> Option<String> {
        let cur = self.active_session().await;
        match (pinned.clone(), cur) {
            (None, Some(c)) => {
                *pinned = Some(c);
                None
            }
            (Some(_), None) | (None, None) => Some(
                "stale session: wait_for stopped: the page session went away mid-wait; the wait is not retried; re-issue it after recovery".to_string(),
            ),
            (Some(p), Some(c)) if p != c => Some(
                "stale session: wait_for stopped: the page session changed mid-wait (re-attached elsewhere); the wait is not retried; re-issue it after recovery".to_string(),
            ),
            _ => None,
        }
    }

    pub async fn wait_for_expression(
        &self,
        expression: &str,
        budget: Duration,
    ) -> Result<bool, String> {
        let deadline = Instant::now() + budget;
        let mut wait = Duration::from_millis(50);
        let mut pinned: Option<String> = None;
        let mut first = true;
        loop {
            if !first && Instant::now() >= deadline {
                return Ok(false);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            let eval_budget = if first {
                remaining.max(Duration::from_millis(25))
            } else {
                remaining
            };
            first = false;
            match tokio::time::timeout(eval_budget, self.eval(expression)).await {
                Ok(Ok(v)) => {
                    if let Some(msg) = self.check_session_pin(&mut pinned).await {
                        return Err(msg);
                    }
                    if is_truthy(&v) {
                        return Ok(true);
                    }
                }
                Ok(Err(e)) if e.starts_with(&ToolCode::JsError.marker()) => return Err(e),
                Ok(Err(e)) if e.starts_with("stale session: ") => return Err(e),
                _ => {}
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            tokio::time::sleep(remaining.min(wait)).await;
            wait = (wait * 2).min(Duration::from_millis(500));
        }
    }

    pub async fn network_get(&self, filter: Option<&str>, limit: usize) -> Value {
        if self.ensure_network().await.is_err() {
            return json!({"entries": [], "count": 0, "total": 0, "cap": NET_CAP});
        }
        let msgs: Vec<NetEntry> = {
            let guard = self.state.lock().await;
            match guard.as_ref() {
                Some(inner) => inner.shared.net_log.lock().await.iter().cloned().collect(),
                None => Vec::new(),
            }
        };
        let sel: Vec<&NetEntry> = match filter {
            Some(f) if !f.is_empty() => msgs.iter().filter(|e| e.url.contains(f)).collect(),
            _ => msgs.iter().collect(),
        };
        let total = sel.len();
        let take = limit.min(total);
        let slice = &sel[total - take..];
        json!({"entries": slice.iter().map(|m| m.json()).collect::<Vec<_>>(),
               "count": take, "total": total, "cap": NET_CAP})
    }

    pub async fn network_drain(&self, filter: Option<&str>, limit: usize) -> Value {
        if self.ensure_network().await.is_err() {
            return json!({"entries": [], "count": 0, "total": 0, "cap": NET_CAP, "cleared": 0});
        }
        let guard = self.state.lock().await;
        match guard.as_ref() {
            Some(inner) => {
                let mut q = inner.shared.net_log.lock().await;
                let matches = |e: &NetEntry| match filter {
                    Some(f) if !f.is_empty() => e.url.contains(f),
                    _ => true,
                };
                let total = q.iter().filter(|e| matches(e)).count();
                let take = limit.min(total);
                let mut sel: Vec<usize> = q
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| matches(e))
                    .map(|(i, _)| i)
                    .collect();
                let drop_head = sel.len().saturating_sub(take);
                sel.drain(..drop_head);
                let take_set: std::collections::HashSet<usize> = sel.iter().cloned().collect();
                let messages: Vec<Value> = sel
                    .iter()
                    .filter_map(|i| q.get(*i))
                    .map(|e| e.json())
                    .collect();
                let mut kept = VecDeque::with_capacity(q.len() - take_set.len());
                for (i, e) in q.drain(..).enumerate() {
                    if !take_set.contains(&i) {
                        kept.push_back(e);
                    }
                }
                *q = kept;
                json!({"entries": messages, "count": take,
                       "total": total, "cap": NET_CAP, "cleared": take})
            }
            None => json!({"entries": [], "count": 0,
                           "total": 0, "cap": NET_CAP, "cleared": 0}),
        }
    }

    pub async fn network_clear(&self) -> usize {
        let _ = self.ensure_network().await;
        let guard = self.state.lock().await;
        match guard.as_ref() {
            Some(inner) => inner.shared.net_log.lock().await.drain(..).count(),
            None => 0,
        }
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        if let Some(pid) = self.pid.lock().unwrap().take() {
            kill_tree(pid);
        }
    }
}

async fn eval_on_session(
    shared: &Arc<Shared>,
    session: &str,
    expression: &str,
) -> Result<Value, String> {
    let r = send_raw(
        shared,
        "Runtime.evaluate",
        json!({"expression": expression, "returnByValue": true, "awaitPromise": true}),
        Some(session.to_string()),
    )
    .await?;
    if let Some(ex) = r.get("exceptionDetails") {
        return Err(js_thrown(ex));
    }
    let robj = r
        .get("result")
        .ok_or("evaluate: no result in response".to_string())?;
    match robj.get("value") {
        Some(v) => Ok(v.clone()),
        None => Err(js_no_value(robj)),
    }
}

fn flatten_frames(node: &Value, out: &mut Vec<Value>) {
    if let Some(f) = node.get("frame") {
        out.push(json!({
            "frameId": f.get("id").and_then(|v| v.as_str()).unwrap_or(""),
            "parentId": f.get("parentId").and_then(|v| v.as_str()).unwrap_or(""),
            "url": f.get("url").and_then(|v| v.as_str()).unwrap_or(""),
            "name": f.get("name").and_then(|v| v.as_str()).unwrap_or(""),
        }));
    }
    if let Some(kids) = node.get("childFrames").and_then(|v| v.as_array()) {
        for k in kids {
            flatten_frames(k, out);
        }
    }
}

pub(crate) fn is_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

struct PendingGuard {
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>,
    id: u64,
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        self.pending.lock().unwrap().remove(&self.id);
    }
}

async fn send_raw(
    shared: &Arc<Shared>,
    method: &str,
    params: Value,
    session: Option<String>,
) -> Result<Value, String> {
    send_raw_with_timeout(shared, method, params, session, Duration::from_secs(30)).await
}

fn engine_dead_transport(shared: &Arc<Shared>, what: &str) -> String {
    let next = if shared.owned.load(Ordering::SeqCst) {
        "the next call relaunches the owned engine once (and answers \
         engine_dead/respawn_failed if it does not come back)"
    } else {
        "the engine attached with GLADIUS_CDP_URL is not gladius's to restart: start it again, \
         call `close` to drop the stale connection, then retry"
    };
    typed_marker(
        ToolCode::EngineDead,
        ToolReason::Transport,
        &format!("{what}; {next}"),
    )
}

fn js_thrown(ex: &Value) -> String {
    typed_marker(
        ToolCode::JsError,
        ToolReason::Thrown,
        &format!("js exception: {ex}"),
    )
}

fn js_no_value(robj: &Value) -> String {
    let t = robj
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");
    typed_marker(
        ToolCode::JsError,
        ToolReason::UndefinedResult,
        &format!("evaluate: expression returned {t} (no value)"),
    )
}

async fn send_raw_with_timeout(
    shared: &Arc<Shared>,
    method: &str,
    params: Value,
    session: Option<String>,
    timeout: Duration,
) -> Result<Value, String> {
    let id = shared.next_id.fetch_add(1, Ordering::SeqCst);
    let mut envelope = serde_json::Map::new();
    envelope.insert("id".to_string(), json!(id));
    envelope.insert("method".to_string(), json!(method));
    envelope.insert("params".to_string(), params);
    if let Some(s) = session {
        envelope.insert("sessionId".to_string(), json!(s));
    }
    let text = Value::Object(envelope).to_string();
    let (tx, rx) = oneshot::channel();
    shared.pending.lock().unwrap().insert(id, tx);
    let _guard = PendingGuard {
        pending: shared.pending.clone(),
        id,
    };
    {
        let mut sink = shared.sink.lock().await;
        match tokio::time::timeout(timeout, sink.send(Message::Text(text.into()))).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                shared.dead.store(true, Ordering::SeqCst);
                return Err(engine_dead_transport(shared, &format!("ws send: {e}")));
            }
            Err(_) => {
                shared.dead.store(true, Ordering::SeqCst);
                return Err(engine_dead_transport(shared, "ws send: timed out"));
            }
        }
    }
    match tokio::time::timeout(timeout, rx).await {
        Ok(Ok(resp)) => {
            if let Some(err) = resp.get("error") {
                return Err(format!("cdp error: {err}"));
            }
            Ok(resp.get("result").cloned().unwrap_or(Value::Null))
        }
        Ok(Err(_)) => {
            shared.dead.store(true, Ordering::SeqCst);
            Err(engine_dead_transport(
                shared,
                "cdp: response channel closed",
            ))
        }
        Err(_) => {
            shared.dead.store(true, Ordering::SeqCst);
            Err("cdp: response timeout".to_string())
        }
    }
}

fn should_clear_active_for_detach(active: &Option<(String, String)>, detached_sid: &str) -> bool {
    active.as_ref().is_some_and(|(s, _)| s == detached_sid)
}
fn is_session_death(error: &str) -> bool {
    let l = error.to_lowercase();
    l.contains("session with given id")
        || l.contains("cannot find context")
        || l.contains("target closed")
        || l.contains("execution context was destroyed")
}

async fn invalidate_session(shared: &Arc<Shared>, session: &str) {
    shared.clear_active_if_session(session).await;
}

async fn send_session(
    shared: &Arc<Shared>,
    method: &str,
    params: Value,
) -> Result<(String, Value), String> {
    let session = if let Ok(fence) = SESSION_FENCE.try_with(|f| f.clone()) {
        if !Arc::ptr_eq(&fence.shared, shared) {
            return Err(fence_err());
        }
        if let Some(stored) = fence.session() {
            if shared.active_pair().await.is_none() {
                return Err(fence_err());
            }
            stored
        } else {
            let s = match ensure_session(shared).await {
                Ok(s) => s,
                Err(e) if is_session_death(&e) => {
                    return Err(format!(
                        "stale session: {method} may or may not have executed; not retried; the next call re-attaches and repeats only if you choose ({e})"
                    ));
                }
                Err(e) => return Err(e),
            };
            if let Some(t) = shared.active_target().await {
                fence.bind_pair(t, s.clone());
            }
            s
        }
    } else {
        match ensure_session(shared).await {
            Ok(s) => s,
            Err(e) if is_session_death(&e) => {
                return Err(format!(
                    "stale session: {method} may or may not have executed; not retried; the next call re-attaches and repeats only if you choose ({e})"
                ));
            }
            Err(e) => return Err(e),
        }
    };
    match send_raw(shared, method, params, Some(session.clone())).await {
        Ok(v) => Ok((session, v)),
        Err(e) => {
            if !is_session_death(&e) {
                return Err(e);
            }
            invalidate_session(shared, &session).await;
            Err(format!(
                "stale session: {method} may or may not have executed; not retried; the next call re-attaches and repeats only if you choose ({e})"
            ))
        }
    }
}

async fn ensure_session(shared: &Arc<Shared>) -> Result<String, String> {
    if shared.dead.load(Ordering::SeqCst) {
        return Err(engine_dead_transport(
            shared,
            "cdp: engine connection closed (reader exited)",
        ));
    }
    if let Some(s) = shared.active_session().await {
        return Ok(s);
    }
    let infos = ordered_targets(shared).await?;
    let mut last_err: Option<String> = None;
    for t in &infos {
        if let Some(tid) = t.get("targetId").and_then(|v| v.as_str()) {
            match attach_to(shared, tid).await {
                Ok(sid) => return Ok(sid),
                Err(e) => last_err = Some(e),
            }
        }
    }
    if !infos.is_empty() {
        return Err(last_err.unwrap_or_else(|| "cdp: no page target available".to_string()));
    }
    let created = send_raw(
        shared,
        "Target.createTarget",
        json!({"url": "about:blank"}),
        None,
    )
    .await?;
    let target_id: Option<String> = created
        .get("targetId")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let tid = target_id.ok_or("cdp: no page target available".to_string())?;
    let sid = attach_to(shared, &tid).await?;
    Ok(sid)
}

async fn tabs_object(shared: &Arc<Shared>) -> Result<Value, String> {
    ensure_session(shared).await?;
    let active = shared.active_target().await;
    let infos = ordered_targets(shared).await?;
    let mut tabs = Vec::new();
    for (i, t) in infos.iter().enumerate() {
        let id = t.get("targetId").and_then(|v| v.as_str()).unwrap_or("");
        let url = t.get("url").and_then(|v| v.as_str()).unwrap_or("");
        let title = t.get("title").and_then(|v| v.as_str()).unwrap_or("");
        tabs.push(json!({
            "index": i,
            "targetId": id,
            "url": url,
            "title": title,
            "active": Some(id.to_string()) == active,
        }));
    }
    Ok(json!({"tabs": tabs}))
}

async fn page_targets(shared: &Arc<Shared>) -> Result<Vec<Value>, String> {
    let targets = send_raw(shared, "Target.getTargets", json!({}), None).await?;
    let infos = targets
        .get("targetInfos")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    Ok(infos
        .into_iter()
        .filter(|t| {
            t.get("type").and_then(|v| v.as_str()) == Some("page")
                && !t
                    .get("url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .starts_with("devtools://")
        })
        .collect())
}

async fn ordered_targets(shared: &Arc<Shared>) -> Result<Vec<Value>, String> {
    let infos = page_targets(shared).await?;
    let mut order = shared.tab_order.lock().await;
    {
        let present: std::collections::HashSet<&str> = infos
            .iter()
            .filter_map(|t| t.get("targetId").and_then(|v| v.as_str()))
            .collect();
        order.retain(|id| present.contains(id.as_str()));
        for t in &infos {
            if let Some(id) = t.get("targetId").and_then(|v| v.as_str()) {
                if !order.iter().any(|x| x == id) {
                    order.push(id.to_string());
                }
            }
        }
    }
    let rank = |t: &Value| {
        let id = t.get("targetId").and_then(|v| v.as_str()).unwrap_or("");
        order.iter().position(|x| x == id).unwrap_or(usize::MAX)
    };
    let mut sorted = infos;
    sorted.sort_by_key(rank);
    Ok(sorted)
}

async fn attach_to(shared: &Arc<Shared>, target_id: &str) -> Result<String, String> {
    let gen = shared.attach_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let attached = send_raw(
        shared,
        "Target.attachToTarget",
        json!({"targetId": target_id, "flatten": true}),
        None,
    )
    .await?;
    let sid = attached
        .get("sessionId")
        .and_then(|v| v.as_str())
        .ok_or("cdp: attach returned no sessionId".to_string())?
        .to_string();
    if let Ok((want, dur)) = TEST_ATTACH_HOLD.try_with(|h| h.clone()) {
        if want == target_id {
            tokio::time::sleep(dur).await;
        }
    }
    if !shared
        .set_active_if_attach_gen(sid.clone(), target_id.to_string(), gen)
        .await
    {
        return Err("cdp: stale attach superseded by a newer attach; retry".to_string());
    }
    shared.net_inflight.lock().await.clear();
    shared.net_notify.notify_waiters();
    let _ = send_raw(shared, "Page.enable", json!({}), Some(sid.clone())).await;
    let _ = send_raw(
        shared,
        "Emulation.setFocusEmulationEnabled",
        json!({"enabled": true}),
        Some(sid.clone()),
    )
    .await;
    let _ = send_raw(shared, "Runtime.enable", json!({}), Some(sid.clone())).await;
    let _ = send_raw(shared, "Log.enable", json!({}), Some(sid.clone())).await;
    let had_network = !shared.net_enabled.lock().await.is_empty();
    if had_network
        && send_raw(shared, "Network.enable", json!({}), Some(sid.clone()))
            .await
            .is_ok()
    {
        shared.net_enabled.lock().await.insert(sid.clone());
    }
    let _ = send_raw(
        shared,
        "Target.setAutoAttach",
        json!({"autoAttach": true, "waitForDebuggerOnStart": false, "flatten": true}),
        Some(sid.clone()),
    )
    .await;
    let pending_viewport = shared.viewport.lock().await.clone();
    if let Some(params) = pending_viewport {
        let _ = send_raw(
            shared,
            "Emulation.setDeviceMetricsOverride",
            params,
            Some(sid.clone()),
        )
        .await;
    }
    let _ = calibrate_coord_mode(shared, &sid).await;
    Ok(sid)
}

async fn calibrate_coord_mode(shared: &Arc<Shared>, session: &str) -> Result<CoordMode, String> {
    let doc = send_raw(
        shared,
        "DOM.getDocument",
        json!({"depth": 0, "pierce": false}),
        Some(session.to_string()),
    )
    .await?;
    let root_id = doc
        .get("root")
        .and_then(|r| r.get("nodeId"))
        .and_then(|v| v.as_i64())
        .ok_or("calibrate: no root nodeId")?;
    let sel = send_raw(
        shared,
        "DOM.querySelector",
        json!({"nodeId": root_id, "selector": "html"}),
        Some(session.to_string()),
    )
    .await?;
    let node_id = sel.get("nodeId").and_then(|v| v.as_i64()).unwrap_or(0);
    if node_id == 0 {
        return Err("calibrate: html element not found".to_string());
    }
    let bm = send_raw(
        shared,
        "DOM.getBoxModel",
        json!({"nodeId": node_id}),
        Some(session.to_string()),
    )
    .await?;
    let border = bm
        .get("model")
        .and_then(|m| m.get("border"))
        .and_then(|q| q.as_array())
        .ok_or("calibrate: no border quad")?;
    if border.len() < 8 {
        return Err("calibrate: border quad len <8".to_string());
    }
    let bx = border[0].as_f64().ok_or("calibrate: non-numeric border")?;
    let by = border[1].as_f64().ok_or("calibrate: non-numeric border")?;
    let cq = send_raw(
        shared,
        "DOM.getContentQuads",
        json!({"nodeId": node_id}),
        Some(session.to_string()),
    )
    .await?;
    let quads = cq
        .get("quads")
        .and_then(|q| q.as_array())
        .ok_or("calibrate: no quads")?;
    let first = quads
        .first()
        .and_then(|q| q.as_array())
        .ok_or("calibrate: no first quad")?;
    if first.len() < 8 {
        return Err("calibrate: first quad len <8".to_string());
    }
    let cx = first[0].as_f64().ok_or("calibrate: non-numeric quad")?;
    let cy = first[1].as_f64().ok_or("calibrate: non-numeric quad")?;
    let lm = send_raw(
        shared,
        "Page.getLayoutMetrics",
        json!({}),
        Some(session.to_string()),
    )
    .await
    .ok();
    let (scroll_x, scroll_y) = if let Some(v) = lm {
        let vp = v.get("cssLayoutViewport");
        let sx = vp
            .and_then(|vp| vp.get("pageX"))
            .and_then(|n| n.as_f64())
            .unwrap_or(0.0);
        let sy = vp
            .and_then(|vp| vp.get("pageY"))
            .and_then(|n| n.as_f64())
            .unwrap_or(0.0);
        (sx, sy)
    } else {
        let r = send_raw(
            shared,
            "Runtime.evaluate",
            json!({"expression": "[window.scrollX, window.scrollY]", "returnByValue": true}),
            Some(session.to_string()),
        )
        .await
        .ok();
        let arr = r
            .and_then(|v| v.get("result").and_then(|o| o.get("value")).cloned())
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        let sx = arr.first().and_then(|x| x.as_f64()).unwrap_or(0.0);
        let sy = arr.get(1).and_then(|x| x.as_f64()).unwrap_or(0.0);
        (sx, sy)
    };
    let mode = decide_coord_mode((bx, by), (cx, cy), (scroll_x, scroll_y), 1.5)
        .map_err(|e| format!("calibrate: {e}"))?;
    *shared.coord_mode.lock().await = Some(mode);
    Ok(mode)
}

async fn settle_new_tab(shared: &Arc<Shared>, expect_page: bool) {
    let session = match shared.active_session().await {
        Some(s) => s,
        None => return,
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let ask = |expr: &str| {
            let shared = shared.clone();
            let session = session.clone();
            let expr = expr.to_string();
            async move {
                let r = tokio::time::timeout(
                    Duration::from_secs(5),
                    send_raw(
                        &shared,
                        "Runtime.evaluate",
                        json!({"expression": expr, "returnByValue": true}),
                        Some(session),
                    ),
                )
                .await
                .ok()?
                .ok()?;
                if r.get("exceptionDetails").is_some() {
                    return None;
                }
                r.get("result")
                    .and_then(|o| o.get("value"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            }
        };
        let href = ask("window.location.href").await.unwrap_or_default();
        if !href.is_empty() && href != "about:blank" {
            break;
        }
        if !expect_page && !href.is_empty() {
            break;
        }
        if Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn push_console(shared: &Arc<Shared>, mut msg: ConsoleMsg) {
    msg.text = cap_console_text(&msg.text);
    let mut q = shared.console.lock().await;
    if q.len() >= CONSOLE_CAP {
        q.pop_front();
    }
    q.push_back(msg);
}

fn remote_to_string(o: &Value) -> String {
    if let Some(v) = o.get("value") {
        if let Some(s) = v.as_str() {
            return s.to_string();
        }
        return v.to_string();
    }
    if let Some(s) = o.get("unserializableValue").and_then(|x| x.as_str()) {
        return s.to_string();
    }
    if let Some(s) = o.get("description").and_then(|x| x.as_str()) {
        return s.to_string();
    }
    o.get("type")
        .and_then(|x| x.as_str())
        .unwrap_or("unknown")
        .to_string()
}

fn console_message(params: &Value) -> ConsoleMsg {
    let mtype = params
        .get("type")
        .and_then(|t| t.as_str())
        .unwrap_or("log")
        .to_string();
    let args = params
        .get("args")
        .and_then(|a| a.as_array())
        .cloned()
        .unwrap_or_default();
    let text = args
        .iter()
        .map(remote_to_string)
        .collect::<Vec<_>>()
        .join(" ");
    let frame = params
        .get("stackTrace")
        .and_then(|s| s.get("callFrames"))
        .and_then(|f| f.get(0))
        .cloned()
        .unwrap_or(Value::Null);
    ConsoleMsg {
        mtype,
        text,
        url: frame
            .get("url")
            .and_then(|u| u.as_str())
            .unwrap_or("")
            .to_string(),
        line: frame
            .get("lineNumber")
            .and_then(|l| l.as_i64())
            .unwrap_or(-1),
        ts: params
            .get("timestamp")
            .and_then(|t| t.as_f64())
            .map(|t| t as u64)
            .unwrap_or_else(now_ms),
    }
}

fn exc_message(params: &Value) -> ConsoleMsg {
    let d = params
        .get("exceptionDetails")
        .cloned()
        .unwrap_or(Value::Null);
    let mut text = d
        .get("text")
        .and_then(|t| t.as_str())
        .unwrap_or("uncaught exception")
        .to_string();
    if let Some(desc) = d
        .get("exception")
        .and_then(|e| e.get("description"))
        .and_then(|x| x.as_str())
    {
        text.push_str(": ");
        text.push_str(desc);
    }
    ConsoleMsg {
        mtype: "error".to_string(),
        text,
        url: d
            .get("url")
            .and_then(|u| u.as_str())
            .unwrap_or("")
            .to_string(),
        line: d.get("lineNumber").and_then(|l| l.as_i64()).unwrap_or(-1),
        ts: now_ms(),
    }
}

fn log_message(entry: &Value) -> ConsoleMsg {
    ConsoleMsg {
        mtype: entry
            .get("level")
            .and_then(|l| l.as_str())
            .unwrap_or("error")
            .to_string(),
        text: entry
            .get("text")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .to_string(),
        url: entry
            .get("url")
            .and_then(|u| u.as_str())
            .unwrap_or("")
            .to_string(),
        line: entry
            .get("lineNumber")
            .and_then(|l| l.as_i64())
            .unwrap_or(-1),
        ts: entry
            .get("timestamp")
            .and_then(|t| t.as_f64())
            .map(|t| t as u64)
            .unwrap_or_else(now_ms),
    }
}

async fn record_request(shared: &Arc<Shared>, p: &Value) {
    let rid = match p.get("requestId").and_then(|r| r.as_str()) {
        Some(r) => r.to_string(),
        None => return,
    };
    let req = p.get("request").cloned().unwrap_or(Value::Null);
    let url = req
        .get("url")
        .and_then(|u| u.as_str())
        .unwrap_or("")
        .to_string();
    let method = req
        .get("method")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string();
    let rtype = p
        .get("type")
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string();
    let ts = p
        .get("timestamp")
        .and_then(|t| t.as_f64())
        .map(|t| (t * 1000.0) as u64)
        .unwrap_or_else(now_ms);
    let mut q = shared.net_log.lock().await;
    if let Some(e) = q.iter_mut().rev().find(|e| e.request_id == rid) {
        if !url.is_empty() && e.url != url {
            e.url = url;
        }
        return;
    }
    let entry = NetEntry {
        request_id: rid,
        method,
        url,
        rtype,
        status: None,
        mime: String::new(),
        finished: false,
        failed: false,
        error_text: String::new(),
        ts,
    };
    if q.len() >= NET_CAP {
        q.pop_front();
    }
    q.push_back(entry);
}

async fn record_response(shared: &Arc<Shared>, p: &Value) {
    let rid = match p.get("requestId").and_then(|r| r.as_str()) {
        Some(r) => r.to_string(),
        None => return,
    };
    let resp = p.get("response").cloned().unwrap_or(Value::Null);
    let status = resp.get("status").and_then(|s| s.as_i64());
    let mime = resp
        .get("mimeType")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string();
    let url = resp
        .get("url")
        .and_then(|u| u.as_str())
        .unwrap_or("")
        .to_string();
    let rtype = p
        .get("type")
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string();
    let mut q = shared.net_log.lock().await;
    if let Some(e) = q.iter_mut().rev().find(|e| e.request_id == rid) {
        if status.is_some() {
            e.status = status;
        }
        if !mime.is_empty() {
            e.mime = mime;
        }
        return;
    }
    let entry = NetEntry {
        request_id: rid,
        method: String::new(),
        url,
        rtype,
        status,
        mime,
        finished: false,
        failed: false,
        error_text: String::new(),
        ts: now_ms(),
    };
    if q.len() >= NET_CAP {
        q.pop_front();
    }
    q.push_back(entry);
}

async fn record_finish(shared: &Arc<Shared>, p: &Value) {
    let rid = match p.get("requestId").and_then(|r| r.as_str()) {
        Some(r) => r,
        None => return,
    };
    let failed = p
        .get("errorText")
        .and_then(|e| e.as_str())
        .is_some_and(|s| !s.is_empty())
        || p.get("canceled").and_then(|c| c.as_bool()).unwrap_or(false);
    let error_text = p
        .get("errorText")
        .and_then(|e| e.as_str())
        .unwrap_or("")
        .to_string();
    let mut q = shared.net_log.lock().await;
    if let Some(e) = q.iter_mut().rev().find(|e| e.request_id == rid) {
        e.finished = true;
        e.failed = failed;
        e.error_text = error_text;
    }
}

async fn reader_loop(mut stream: WsReader, shared: Arc<Shared>) {
    while let Some(msg) = stream.next().await {
        let text = match msg {
            Ok(Message::Text(t)) => t.to_string(),
            Ok(Message::Binary(b)) => String::from_utf8_lossy(&b).into_owned(),
            Ok(_) => continue,
            Err(_) => break,
        };
        let v: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if let Some(id) = v.get("id").and_then(|i| i.as_u64()) {
            if let Some(tx) = shared.pending.lock().unwrap().remove(&id) {
                let _ = tx.send(v);
            }
            continue;
        }
        if v.get("method").and_then(|m| m.as_str()) == Some("Page.loadEventFired") {
            shared.load_notify.notify_waiters();
            continue;
        }
        if v.get("method").and_then(|m| m.as_str()) == Some("Runtime.consoleAPICalled") {
            let params = v.get("params").cloned().unwrap_or(Value::Null);
            push_console(&shared, console_message(&params)).await;
            continue;
        }
        if v.get("method").and_then(|m| m.as_str()) == Some("Runtime.exceptionThrown") {
            let params = v.get("params").cloned().unwrap_or(Value::Null);
            push_console(&shared, exc_message(&params)).await;
            continue;
        }
        if v.get("method").and_then(|m| m.as_str()) == Some("Log.entryAdded") {
            let params = v
                .get("params")
                .and_then(|p| p.get("entry"))
                .cloned()
                .unwrap_or(Value::Null);
            push_console(&shared, log_message(&params)).await;
            continue;
        }
        if v.get("method").and_then(|m| m.as_str()) == Some("Network.requestWillBeSent") {
            if let Some(p) = v.get("params") {
                if let Some(rid) = p.get("requestId").and_then(|r| r.as_str()) {
                    shared.net_inflight.lock().await.insert(rid.to_string());
                }
                record_request(&shared, p).await;
            }
            continue;
        }
        if v.get("method").and_then(|m| m.as_str()) == Some("Network.responseReceived") {
            if let Some(p) = v.get("params") {
                record_response(&shared, p).await;
            }
            continue;
        }
        if v.get("method").and_then(|m| m.as_str()) == Some("Network.loadingFinished")
            || v.get("method").and_then(|m| m.as_str()) == Some("Network.loadingFailed")
        {
            if let Some(p) = v.get("params") {
                if let Some(rid) = p.get("requestId").and_then(|r| r.as_str()) {
                    shared.net_inflight.lock().await.remove(rid);
                    record_finish(&shared, p).await;
                }
            }
            shared.net_notify.notify_waiters();
            continue;
        }
        if v.get("method").and_then(|m| m.as_str()) == Some("Target.attachedToTarget") {
            if let Some(p) = v.get("params") {
                let tid = p
                    .get("targetInfo")
                    .and_then(|t| t.get("targetId"))
                    .and_then(|t| t.as_str())
                    .unwrap_or("");
                let sid = p.get("sessionId").and_then(|s| s.as_str()).unwrap_or("");
                if !tid.is_empty() && !sid.is_empty() {
                    shared
                        .extra_sessions
                        .lock()
                        .await
                        .insert(tid.to_string(), sid.to_string());
                }
            }
            continue;
        }
        if v.get("method").and_then(|m| m.as_str()) == Some("Target.detachedFromTarget") {
            if let Some(p) = v.get("params") {
                let tid = p.get("targetId").and_then(|t| t.as_str());
                let sid = p.get("sessionId").and_then(|s| s.as_str());
                if let Some(t) = tid {
                    shared.extra_sessions.lock().await.remove(t);
                } else if let Some(s) = sid {
                    let s = s.to_string();
                    shared.extra_sessions.lock().await.retain(|_, v| *v != s);
                }
                if let Some(detached_sid) = sid {
                    let mut guard = shared.active.lock().await;
                    if should_clear_active_for_detach(&guard, detached_sid) {
                        *guard = None;
                    }
                }
            }
            continue;
        }
        if v.get("method").and_then(|m| m.as_str()) == Some("Page.javascriptDialogOpening") {
            let params = v.get("params").cloned().unwrap_or(Value::Null);
            let dtype = params
                .get("type")
                .and_then(|t| t.as_str())
                .unwrap_or("alert")
                .to_string();
            let message = params
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("")
                .to_string();
            let url = params
                .get("url")
                .and_then(|u| u.as_str())
                .unwrap_or("")
                .to_string();
            let pol = shared.dialog_policy.lock().await.clone();
            *shared.dialog.lock().await = Some(DialogRecord {
                dtype: dtype.clone(),
                message: message.clone(),
                url: url.clone(),
                accepted: pol.accept,
            });
            let dialog_params = if dtype == "prompt" {
                if pol.accept {
                    json!({"accept": true, "promptText": pol.prompt_text})
                } else {
                    json!({"accept": false})
                }
            } else if pol.accept {
                json!({"accept": true})
            } else {
                json!({"accept": false})
            };
            let hid = shared.next_id.fetch_add(1, Ordering::SeqCst);
            let mut envelope = serde_json::Map::new();
            envelope.insert("id".to_string(), json!(hid));
            envelope.insert("method".to_string(), json!("Page.handleJavaScriptDialog"));
            envelope.insert("params".to_string(), dialog_params);
            if let Some(s) = v.get("sessionId").and_then(|s| s.as_str()) {
                envelope.insert("sessionId".to_string(), json!(s));
            }
            let text = Value::Object(envelope).to_string();
            let (tx, _rx) = oneshot::channel();
            shared.pending.lock().unwrap().insert(hid, tx);
            let mut sink = shared.sink.lock().await;
            match tokio::time::timeout(
                Duration::from_secs(30),
                sink.send(Message::Text(text.into())),
            )
            .await
            {
                Ok(Ok(())) => {}
                _ => {
                    shared.pending.lock().unwrap().remove(&hid);
                }
            }
        }
    }
    shared.dead.store(true, Ordering::SeqCst);
    shared.pending.lock().unwrap().clear();
    shared.clear_active().await;
    shared.extra_sessions.lock().await.clear();
}

fn startup_timeout() -> Duration {
    std::env::var("GLADIUS_STARTUP_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map(Duration::from_secs)
        .unwrap_or(Duration::from_secs(30))
}

struct ChildGuard {
    child: Option<tokio::process::Child>,
    pid: u32,
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            kill_tree(self.pid);
            let _ = c.start_kill();
        }
    }
}

fn headed_requested() -> bool {
    match std::env::var("GLADIUS_HEADED") {
        Ok(v) => {
            let t = v.trim().to_ascii_lowercase();
            !t.is_empty() && !["0", "false", "no", "off"].contains(&t.as_str())
        }
        Err(_) => false,
    }
}

async fn launch() -> Result<Inner, String> {
    backend_caps()?;
    if let Some(raw) = cdp_url_override() {
        return attach(&raw).await;
    }
    let selection = owned_selection()?;
    launch_owned_chromium(selection).await
}

const PINNED_CHROMIUM_VERSION: &str = "156.0.8078.80";
const PINNED_ZIP_SHORT8: &str = "10a77466";
const PINNED_FULL_CHROMIUM_ZIP_SHORT8: &str = "16edb57d";
const CHROMIUM_ENV: &str = "GLADIUS_CHROMIUM";
const CHROMIUM_CACHE_ENV: &str = "GLADIUS_CHROMIUM_CACHE";
const CHROMIUM_EXE_REL: &str = "chrome-headless-shell-win64/chrome-headless-shell.exe";
const FULL_CHROMIUM_EXE_REL: &str = "chrome-win64/chrome.exe";

fn engine_exe_rel(engine: EngineKind) -> &'static str {
    match engine {
        EngineKind::Shell => CHROMIUM_EXE_REL,
        EngineKind::Chromium => FULL_CHROMIUM_EXE_REL,
    }
}

fn engine_zip_short8(engine: EngineKind) -> &'static str {
    match engine {
        EngineKind::Shell => PINNED_ZIP_SHORT8,
        EngineKind::Chromium => PINNED_FULL_CHROMIUM_ZIP_SHORT8,
    }
}

fn provision_command(engine: EngineKind) -> String {
    format!("scripts/fetch-chromium.ps1 -Engine {}", engine.as_str())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ExplicitFileKind {
    Shell,
    Chromium,
    Unknown,
}

fn infer_explicit_engine_kind(path: &std::path::Path) -> ExplicitFileKind {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return ExplicitFileKind::Unknown;
    };
    let shell_name = CHROMIUM_EXE_REL
        .rsplit('/')
        .next()
        .expect("shell exe rel has a file name");
    let full_name = FULL_CHROMIUM_EXE_REL
        .rsplit('/')
        .next()
        .expect("full exe rel has a file name");
    if name.eq_ignore_ascii_case(shell_name) {
        ExplicitFileKind::Shell
    } else if name.eq_ignore_ascii_case(full_name) {
        ExplicitFileKind::Chromium
    } else {
        ExplicitFileKind::Unknown
    }
}

fn find_chromium(selection: OwnedSelection) -> Result<std::path::PathBuf, String> {
    let engine = selection.engine;
    let mode = selection.mode;
    if let Ok(p) = std::env::var(CHROMIUM_ENV) {
        if !p.trim().is_empty() {
            let cand = std::path::PathBuf::from(p.trim());
            if !cand.is_file() {
                return Err(typed_marker(
                    ToolCode::InvalidArgs,
                    ToolReason::BadValue,
                    &format!(
                        "invalid_args: chromium browser not found: GLADIUS_CHROMIUM='{}' is not                          a file; run {} to provision the pinned {} browser",
                        cand.display(),
                        provision_command(engine),
                        engine.as_str()
                    ),
                ));
            }
            match infer_explicit_engine_kind(&cand) {
                ExplicitFileKind::Shell => {
                    if mode.is_headed() {
                        return Err(typed_marker(
                            ToolCode::InvalidArgs,
                            ToolReason::BadValue,
                            &format!(
                                "invalid_args: GLADIUS_CHROMIUM='{}' is the headless-only shell                                  (chrome-headless-shell) and cannot run headed; use the pinned                                  full Chromium chrome-win64/chrome.exe or set                                  GLADIUS_ENGINE=chromium",
                                cand.display()
                            ),
                        ));
                    }
                    if engine != EngineKind::Shell {
                        return Err(typed_marker(
                            ToolCode::InvalidArgs,
                            ToolReason::BadValue,
                            &format!(
                                "invalid_args: GLADIUS_CHROMIUM='{}' is the shell engine                                  (chrome-headless-shell) but engine 'chromium' was requested;                                  point GLADIUS_CHROMIUM at the pinned full Chromium                                  chrome-win64/chrome.exe or set GLADIUS_ENGINE=shell",
                                cand.display()
                            ),
                        ));
                    }
                }
                ExplicitFileKind::Chromium => {
                    if engine != EngineKind::Chromium {
                        return Err(typed_marker(
                            ToolCode::InvalidArgs,
                            ToolReason::BadValue,
                            &format!(
                                "invalid_args: GLADIUS_CHROMIUM='{}' is the full Chromium                                  engine chrome-win64/chrome.exe but engine 'shell' was                                  requested; set GLADIUS_ENGINE=chromium or point                                  GLADIUS_CHROMIUM at chrome-headless-shell",
                                cand.display()
                            ),
                        ));
                    }
                }
                ExplicitFileKind::Unknown => {
                    if !(engine == EngineKind::Shell && mode == EngineMode::Headless) {
                        return Err(typed_marker(
                            ToolCode::InvalidArgs,
                            ToolReason::BadValue,
                            &format!(
                                "invalid_args: GLADIUS_CHROMIUM='{}' has an unrecognized file                                  name for engine '{}' mode '{}'; an explicit path must name                                  chrome-headless-shell (shell) or chrome-win64/chrome.exe                                  (full Chromium)",
                                cand.display(),
                                engine.as_str(),
                                mode.as_str()
                            ),
                        ));
                    }
                }
            }
            return Ok(cand);
        }
    }
    let root = match std::env::var(CHROMIUM_CACHE_ENV) {
        Ok(v) if !v.trim().is_empty() => std::path::PathBuf::from(v.trim()),
        _ => match std::env::var("LOCALAPPDATA") {
            Ok(local) if !local.trim().is_empty() => {
                std::path::PathBuf::from(local.trim()).join("gladius/chromium")
            }
            _ => {
                return Err(format!(
                    "chromium browser not found for engine '{}': LOCALAPPDATA is unset and                      GLADIUS_CHROMIUM_CACHE is unset; set one of them or run {} to provision                      the pinned browser",
                    engine.as_str(),
                    provision_command(engine)
                ));
            }
        },
    };
    let cand = root
        .join(format!(
            "{PINNED_CHROMIUM_VERSION}-{}",
            engine_zip_short8(engine)
        ))
        .join(engine_exe_rel(engine).replace('/', std::path::MAIN_SEPARATOR_STR));
    if cand.is_file() {
        return Ok(cand);
    }
    Err(format!(
        "chromium browser not found for engine '{}': expected {} (pinned {}); run {}          to provision the pinned browser",
        engine.as_str(),
        cand.display(),
        PINNED_CHROMIUM_VERSION,
        provision_command(engine)
    ))
}

fn chromium_argv(port: u16, profile_dir: &std::path::Path, headed: bool) -> Vec<String> {
    let mut argv = Vec::new();
    if !headed {
        argv.push("--headless".to_string());
    }
    argv.push(format!("--remote-debugging-port={port}"));
    argv.push(format!("--user-data-dir={}", profile_dir.display()));
    argv.push("--no-first-run".to_string());
    argv.push("--no-default-browser-check".to_string());
    argv.push("--disable-backgrounding-occluded-windows".to_string());
    argv.push("--disable-renderer-backgrounding".to_string());
    argv.push("--disable-background-timer-throttling".to_string());
    argv.push(format!("--remote-allow-origins=http://127.0.0.1:{port}"));
    argv.push("about:blank".to_string());
    argv
}

fn confine_owned_ws_uri(port: u16, uri: &TungsteniteHttpUri) -> Result<(), String> {
    let scheme_ok = uri
        .scheme_str()
        .is_some_and(|s| s.eq_ignore_ascii_case("ws") || s.eq_ignore_ascii_case("wss"));
    if !scheme_ok {
        return Err(format!(
            "owned ws endpoint rejected: non-ws scheme in {uri:?}"
        ));
    }
    let host = uri.host().unwrap_or("");
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    if !(bare.eq_ignore_ascii_case("127.0.0.1")
        || bare.eq_ignore_ascii_case("::1")
        || bare.eq_ignore_ascii_case("localhost"))
    {
        return Err(format!(
            "owned ws endpoint rejected: non-loopback host {host:?} in {uri:?}"
        ));
    }
    match uri.port_u16() {
        Some(got) if got == port => Ok(()),
        Some(got) => Err(format!(
            "owned ws endpoint rejected: port {got} != owned port {port} in {uri:?}"
        )),
        None => Err(format!("owned ws endpoint rejected: no port in {uri:?}")),
    }
}

fn owned_ws_request(port: u16, url: &str) -> Result<WsRequest, String> {
    let request = url
        .into_client_request()
        .map_err(|e| format!("owned ws endpoint rejected: bad ws url {url:?}: {e}"))?;
    confine_owned_ws_uri(port, request.uri())?;
    Ok(request)
}

fn startup_remaining(start: Instant, deadline: Duration) -> Option<Duration> {
    let elapsed = start.elapsed();
    if elapsed >= deadline {
        None
    } else {
        Some(deadline - elapsed)
    }
}

fn check_chromium_child(guard: &mut ChildGuard) -> Result<(), String> {
    match guard.child.as_mut().expect("guard holds child").try_wait() {
        Ok(Some(status)) => Err(format!("chromium child exited during startup: {status}")),
        Ok(None) => Ok(()),
        Err(e) => Err(format!("chromium child wait failed during startup: {e}")),
    }
}

const OWNED_LAUNCH_ATTEMPTS: usize = 3;

fn launch_startup_exit_is_retryable(err: &str) -> bool {
    err.starts_with("chromium child exited during startup:")
}

async fn retry_attempts<T, E, F, Fut>(
    max_attempts: usize,
    is_retryable: impl Fn(&E) -> bool,
    mut attempt: F,
) -> Result<T, E>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, E>>,
{
    let bound = max_attempts.max(1);
    let mut last: Option<E> = None;
    for _ in 0..bound {
        match attempt().await {
            Ok(v) => return Ok(v),
            Err(e) => {
                if !is_retryable(&e) {
                    return Err(e);
                }
                last = Some(e);
            }
        }
    }
    Err(last.expect("retry bound >= 1 runs at least one attempt"))
}

async fn launch_owned_chromium(selection: OwnedSelection) -> Result<Inner, String> {
    retry_attempts(
        OWNED_LAUNCH_ATTEMPTS,
        |e: &String| launch_startup_exit_is_retryable(e),
        || launch_owned_chromium_once(selection),
    )
    .await
}

async fn launch_owned_chromium_once(selection: OwnedSelection) -> Result<Inner, String> {
    let deadline = startup_timeout();
    sweep_stale_records().await;
    sweep_stale_profiles().await;
    let chromium = find_chromium(selection)?;
    let profile = ProfileDir::create()?;
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")
            .map_err(|e| format!("chromium free port: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("chromium free port: {e}"))?
            .port();
        drop(listener);
        port
    };
    eprintln!(
        "[gladius] backend: chromium {} engine={} mode={} (port {port})",
        chromium.display(),
        selection.engine.as_str(),
        selection.mode.as_str()
    );
    eprintln!("[gladius] profile: {}", profile.path().display());
    let mut std_cmd = std::process::Command::new(&chromium);
    std_cmd.args(chromium_argv(
        port,
        profile.path(),
        selection.mode.is_headed(),
    ));
    std_cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        std_cmd.creation_flags(0x08000000);
    }
    let spawned = Command::from(std_cmd)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("spawn chromium: {e}"))?;
    let mut guard = ChildGuard {
        pid: spawned.id().unwrap_or(u32::MAX),
        child: Some(spawned),
    };
    if guard.pid == u32::MAX {
        return Err("chromium child has no pid".to_string());
    }
    #[cfg(windows)]
    let job = if test_no_job() {
        eprintln!("[gladius] job: assignment skipped by GLADIUS_TEST_NO_JOB (test-only)");
        None
    } else {
        job::arm(guard.child.as_ref().expect("guard holds child"))
    };
    let pid = guard.pid;
    let record = PidRecord::write(pid, profile.path())?;
    let base = format!("http://127.0.0.1:{port}");
    let start = Instant::now();
    let ws_request = loop {
        check_chromium_child(&mut guard)?;
        let remaining = startup_remaining(start, deadline).ok_or_else(|| {
            format!(
                "timeout waiting for chromium /json/version on {base}: \
                 deadline passed with no ready endpoint"
            )
        })?;
        match tokio::time::timeout(remaining, resolve_ws_url(&base)).await {
            Err(_) => {
                return Err(format!(
                    "timeout waiting for chromium /json/version on {base}: \
                     deadline passed while awaiting resolve"
                ));
            }
            Ok(Ok(u)) => {
                if start.elapsed() >= deadline {
                    return Err(format!(
                        "timeout waiting for chromium /json/version on {base}: \
                         deadline passed before accepting a ready endpoint"
                    ));
                }
                check_chromium_child(&mut guard)?;
                break owned_ws_request(port, &u)?;
            }
            Ok(Err(e)) => {
                if start.elapsed() >= deadline {
                    return Err(format!(
                        "timeout waiting for chromium /json/version on {base}: last error: {e}"
                    ));
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    };

    let ws_url = ws_request.uri().to_string();
    let remaining = startup_remaining(start, deadline).ok_or_else(|| {
        format!("timeout waiting for chromium ws connect on {ws_url}: startup budget exhausted")
    })?;
    let (ws, _) = tokio::time::timeout(
        remaining,
        connect_async_with_config(ws_request, Some(cdp_ws_config()), false),
    )
    .await
    .map_err(|_| {
        format!(
            "ws connect {ws_url} timed out after {}ms of remaining startup budget",
            remaining.as_millis()
        )
    })?
    .map_err(|e| format!("ws connect {ws_url}: {e}"))?;
    check_chromium_child(&mut guard)?;
    if start.elapsed() >= deadline {
        return Err(format!(
            "timeout waiting for chromium ws connect on {ws_url}: \
             handshake completed after the startup budget expired"
        ));
    }
    let (sink, stream) = ws.split();
    let shared = new_shared(sink);
    shared.owned.store(true, Ordering::SeqCst);
    let reader = tokio::spawn(reader_loop(stream, shared.clone()));
    eprintln!(
        "[gladius] browser ready pid={pid} (chromium engine={} mode={})",
        selection.engine.as_str(),
        selection.mode.as_str()
    );
    let child = guard.child.take().expect("guard holds child");
    drop(guard);
    Ok(Inner {
        engine: Engine::Owned {
            _profile: profile,
            _record: Some(record),
            #[cfg(windows)]
            _job: job,
            child: Box::new(child),
            pid,
        },
        shared,
        reader,
    })
}

struct ProfileDir {
    path: std::path::PathBuf,
}

impl ProfileDir {
    fn path(&self) -> &std::path::Path {
        &self.path
    }

    fn create() -> Result<Self, String> {
        static CTR: AtomicU64 = AtomicU64::new(0);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        for _ in 0..100 {
            let n = CTR.fetch_add(1, Ordering::SeqCst);
            let path =
                std::env::temp_dir().join(format!("gladius-{}-{now}-{n}", std::process::id()));
            match std::fs::create_dir(&path) {
                Ok(()) => return Ok(ProfileDir { path }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("profile dir: {e}")),
            }
        }
        Err("profile dir: too many collisions".to_string())
    }
}

impl Drop for ProfileDir {
    fn drop(&mut self) {
        for attempt in 0..5 {
            if std::fs::symlink_metadata(&self.path).is_err() {
                return;
            }
            if let Err(e) = std::fs::remove_dir_all(&self.path) {
                if attempt == 4 {
                    eprintln!(
                        "[gladius] profile drop: remove {} failed: {e}",
                        self.path.display()
                    );
                }
            }
            if std::fs::symlink_metadata(&self.path).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if std::fs::symlink_metadata(&self.path).is_ok() {
            eprintln!(
                "[gladius] profile drop: {} still present after bounded retries",
                self.path.display()
            );
        }
    }
}

async fn sweep_profile_dir(path: &std::path::Path) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut last_err: String;
    loop {
        if std::fs::symlink_metadata(path).is_err() {
            return Ok(());
        }
        match std::fs::remove_dir_all(path) {
            Ok(()) => {
                if std::fs::symlink_metadata(path).is_err() {
                    return Ok(());
                }
                last_err = "remove succeeded but dir still present".to_string();
            }
            Err(e) => {
                last_err = e.to_string();
            }
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "profile sweep: {} still present after bounded retries: {last_err}",
                path.display()
            ));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

struct PidRecord {
    path: std::path::PathBuf,
}

impl PidRecord {
    fn write(engine_pid: u32, profile: &std::path::Path) -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!("gladius-{}.json", std::process::id()));
        let started_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let body = json!({
            "pid": std::process::id(),
            "enginePid": engine_pid,
            "profileDir": profile.to_string_lossy(),
            "startedAt": started_at,
        });
        std::fs::write(&path, body.to_string())
            .map_err(|e| format!("pid record {}: {e}", path.display()))?;
        Ok(PidRecord { path })
    }
}

impl Drop for PidRecord {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn test_no_job() -> bool {
    std::env::var("GLADIUS_TEST_NO_JOB")
        .map(|v| !v.trim().is_empty() && v.trim() != "0")
        .unwrap_or(false)
}

enum RecordedProfile {
    Present(std::path::PathBuf),
    Absent,
    Doubt,
}

fn recorded_profile(dir: &str) -> RecordedProfile {
    let path = std::path::Path::new(dir);
    if !path.is_absolute() {
        return RecordedProfile::Doubt;
    }
    let ours = |p: &std::path::Path| {
        p.file_name()
            .map(|n| {
                let name = n.to_string_lossy();
                let mut parts = match name.strip_prefix("gladius-") {
                    Some(rest) => rest.split('-'),
                    None => return false,
                };
                let (pid, millis, n) = match (parts.next(), parts.next(), parts.next()) {
                    (Some(a), Some(b), Some(c)) => (a, b, c),
                    _ => return false,
                };
                if parts.next().is_some() {
                    return false;
                }
                let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
                digits(pid) && digits(millis) && digits(n)
            })
            .unwrap_or(false)
    };
    let root = std::env::temp_dir();
    if std::fs::symlink_metadata(path).is_err() {
        return if path.parent() == Some(root.as_path()) && ours(path) {
            RecordedProfile::Absent
        } else {
            RecordedProfile::Doubt
        };
    }
    let canon = match std::fs::canonicalize(path) {
        Ok(c) => c,
        Err(_) => return RecordedProfile::Doubt,
    };
    let canon_root = match std::fs::canonicalize(&root) {
        Ok(r) => r,
        Err(_) => return RecordedProfile::Doubt,
    };
    if canon.parent() != Some(canon_root.as_path()) || !canon.is_dir() || !ours(&canon) {
        return RecordedProfile::Doubt;
    }
    RecordedProfile::Present(canon)
}

async fn sweep_stale_records() {
    let rd = match std::fs::read_dir(std::env::temp_dir()) {
        Ok(r) => r,
        Err(_) => return,
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let owner: u32 = match name
            .strip_prefix("gladius-")
            .and_then(|r| r.strip_suffix(".json"))
            .and_then(|p| p.parse().ok())
        {
            Some(p) => p,
            None => continue,
        };
        if owner == std::process::id() || owner_alive(owner) {
            continue;
        }
        let text = match std::fs::read_to_string(e.path()) {
            Ok(t) => t,
            Err(_) => continue,
        };
        let rec: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let engine_pid = rec
            .get("enginePid")
            .and_then(|v| v.as_u64())
            .filter(|p| *p > 0 && *p <= u32::MAX as u64)
            .map(|p| p as u32);
        let recorded = rec
            .get("profileDir")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let profile = match recorded.as_deref().map(recorded_profile) {
            Some(RecordedProfile::Present(p)) => p,
            Some(RecordedProfile::Absent) => {
                let _ = std::fs::remove_file(e.path());
                continue;
            }
            _ => continue,
        };
        let ep = match engine_pid {
            Some(ep) => ep,
            None => continue,
        };
        if !owner_alive(ep) {
            let _ = std::fs::remove_file(e.path());
            continue;
        }
        let ours = recorded
            .as_deref()
            .map(|dir| {
                process_cmdline(ep)
                    .map(|cl| cmdline_names_profile(&cl, dir))
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        if !ours {
            continue;
        }
        eprintln!(
            "[gladius] sweep: terminating job-less orphan pid {ep} recorded by dead server {owner}"
        );
        kill_tree_bounded(ep).await;
        if let Err(err) = sweep_profile_dir(&profile).await {
            eprintln!("[gladius] sweep: {err}");
            continue;
        }
        let _ = std::fs::remove_file(e.path());
    }
}

#[cfg(windows)]
fn process_cmdline(pid: u32) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        &format!("(Get-CimInstance Win32_Process -Filter \"ProcessId={pid}\").CommandLine"),
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .creation_flags(0x08000000);
    let mut child = cmd.spawn().ok()?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            _ => {
                let _ = child.kill();
                return None;
            }
        }
    }
    let mut out = String::new();
    use std::io::Read;
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    let t = out.trim().to_string();
    if t.is_empty() {
        None
    } else {
        Some(t)
    }
}

#[cfg(not(windows))]
fn process_cmdline(_pid: u32) -> Option<String> {
    None
}

fn cmdline_names_profile(cl: &str, dir: &str) -> bool {
    let want = profile_arg(dir);
    if want.is_empty() {
        return false;
    }
    let mut tokens: Vec<String> = Vec::new();
    let mut token = String::new();
    let mut quoted = false;
    for c in cl.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !token.is_empty() {
                    tokens.push(std::mem::take(&mut token));
                }
            }
            c => token.push(c),
        }
    }
    if quoted {
        return false;
    }
    if !token.is_empty() {
        tokens.push(token);
    }
    tokens
        .iter()
        .any(|t| match t.strip_prefix("--user-data-dir=") {
            Some(v) => profile_arg(v) == want,
            None => false,
        })
}

fn profile_arg(v: &str) -> String {
    let v = v.trim().trim_matches('"').replace('/', "\\");
    v.trim_end_matches(|c: char| c == '\\' || c.is_whitespace())
        .to_string()
}

async fn sweep_stale_profiles() {
    let rd = match std::fs::read_dir(std::env::temp_dir()) {
        Ok(r) => r,
        Err(_) => return,
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let pid: u32 = match name
            .strip_prefix("gladius-")
            .and_then(|r| r.split('-').next())
            .and_then(|p| p.parse().ok())
        {
            Some(p) => p,
            None => continue,
        };
        if pid == std::process::id() {
            continue;
        }
        if owner_alive(pid) {
            continue;
        }
        eprintln!(
            "[gladius] sweep: removing stale profile {}",
            e.path().display()
        );
        if let Err(err) = sweep_profile_dir(&e.path()).await {
            eprintln!("[gladius] sweep: {err}");
        }
    }
}

#[cfg(windows)]
fn owner_alive(pid: u32) -> bool {
    job::process_alive(pid)
}

#[cfg(not(windows))]
fn owner_alive(_pid: u32) -> bool {
    true
}

#[cfg(windows)]
fn kill_tree(pid: u32) {
    let mut cmd = std::process::Command::new("taskkill");
    cmd.args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[gladius] kill_tree: spawn taskkill for pid {pid} failed: {e}");
            return;
        }
    };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    eprintln!("[gladius] kill_tree: taskkill for pid {pid} exited: {status}");
                }
                return;
            }
            Ok(None) => {
                if start.elapsed() >= Duration::from_secs(5) {
                    eprintln!(
                        "[gladius] kill_tree: taskkill for pid {pid} timed out after 5s (bounded); giving up"
                    );
                    let _ = child.kill();
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                eprintln!("[gladius] kill_tree: try_wait for pid {pid} failed: {e}");
                return;
            }
        }
    }
}

#[cfg(windows)]
async fn kill_tree_bounded(pid: u32) {
    let mut cmd = tokio::process::Command::new("taskkill");
    cmd.args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x08000000);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[gladius] kill_tree: spawn taskkill for pid {pid} failed: {e}");
            return;
        }
    };
    match tokio::time::timeout(Duration::from_secs(5), child.wait()).await {
        Ok(Ok(status)) => {
            if !status.success() {
                eprintln!("[gladius] kill_tree: taskkill for pid {pid} exited: {status}");
            }
        }
        Ok(Err(e)) => {
            eprintln!("[gladius] kill_tree: wait for pid {pid} failed: {e}");
        }
        Err(_) => {
            eprintln!(
                "[gladius] kill_tree: taskkill for pid {pid} timed out after 5s (bounded); giving up"
            );
            let _ = child.start_kill();
        }
    }
}

#[cfg(not(windows))]
fn kill_tree(_pid: u32) {}

#[cfg(not(windows))]
async fn kill_tree_bounded(_pid: u32) {}

#[cfg(windows)]
mod job {
    use std::os::windows::io::{FromRawHandle, OwnedHandle, RawHandle};

    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: u32 = 9;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const ERROR_INVALID_PARAMETER: u32 = 87;

    #[repr(C)]
    #[derive(Default)]
    struct BasicLimits {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ExtendedLimits {
        basic: BasicLimits,
        io: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    extern "system" {
        fn CreateJobObjectW(attrs: *const std::ffi::c_void, name: *const u16) -> RawHandle;
        fn SetInformationJobObject(
            job: RawHandle,
            class: u32,
            info: *const std::ffi::c_void,
            len: u32,
        ) -> i32;
        fn AssignProcessToJobObject(job: RawHandle, process: RawHandle) -> i32;
        fn CloseHandle(handle: RawHandle) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> RawHandle;
        fn GetExitCodeProcess(process: RawHandle, code: *mut u32) -> i32;
        fn GetLastError() -> u32;
    }

    pub(super) fn arm(child: &tokio::process::Child) -> Option<OwnedHandle> {
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                eprintln!("[gladius] job: CreateJobObjectW failed, no hard-kill cover");
                return None;
            }
            let mut info = ExtendedLimits::default();
            info.basic.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                &info as *const _ as *const std::ffi::c_void,
                std::mem::size_of::<ExtendedLimits>() as u32,
            );
            if ok == 0 {
                CloseHandle(job);
                eprintln!("[gladius] job: SetInformationJobObject failed, no hard-kill cover");
                return None;
            }
            let proc = match child.raw_handle() {
                Some(h) => h as RawHandle,
                None => {
                    CloseHandle(job);
                    eprintln!("[gladius] job: child has no handle, no hard-kill cover");
                    return None;
                }
            };
            if AssignProcessToJobObject(job, proc) == 0 {
                CloseHandle(job);
                eprintln!("[gladius] job: AssignProcessToJobObject failed, no hard-kill cover");
                return None;
            }
            eprintln!("[gladius] job: browser armed with KILL_ON_JOB_CLOSE");
            Some(OwnedHandle::from_raw_handle(job))
        }
    }

    pub(super) fn process_alive(pid: u32) -> bool {
        const STILL_ACTIVE: u32 = 259;
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return GetLastError() != ERROR_INVALID_PARAMETER;
            }
            let mut code: u32 = 0;
            let ok = GetExitCodeProcess(h, &mut code);
            CloseHandle(h);
            if ok == 0 {
                return true;
            }
            code == STILL_ACTIVE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use tokio_tungstenite::connect_async;

    struct TestRig {
        browser: Browser,
        shared: Arc<Shared>,
        tasks: Vec<tokio::task::JoinHandle<()>>,
    }

    async fn rig() -> TestRig {
        let ln = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("loopback bind");
        let port = ln.local_addr().expect("loopback addr").port();
        let srv = tokio::spawn(async move {
            while let Ok((s, _)) = ln.accept().await {
                tokio::spawn(async move {
                    if let Ok(mut ws) = tokio_tungstenite::accept_async(s).await {
                        while ws.next().await.is_some() {}
                    }
                });
            }
        });
        let url = format!("ws://127.0.0.1:{port}/");
        let (ws, _) = connect_async(&url).await.expect("ws connect");
        let (sink, stream) = ws.split();
        let shared = new_shared(sink);
        let reader = tokio::spawn(reader_loop(stream, shared.clone()));
        let mut std_cmd = std::process::Command::new("powershell");
        std_cmd
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Start-Sleep -Seconds 120",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            std_cmd.creation_flags(0x08000000);
        }
        let child = Command::from(std_cmd).spawn().expect("spawn sleeper");
        let pid = child.id().expect("sleeper pid");
        let profile = ProfileDir::create().expect("profile");
        let inner = Inner {
            engine: Engine::Owned {
                _profile: profile,
                _record: None,
                #[cfg(windows)]
                _job: None,
                child: Box::new(child),
                pid,
            },
            shared: shared.clone(),
            reader,
        };
        let browser = Browser {
            state: AsyncMutex::new(Some(inner)),
            pid: Mutex::new(Some(pid)),
            launch_lock: AsyncMutex::new(()),
            respawn_used: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            target_epoch: AtomicU64::new(0),
            quarantine_epoch_seq: AtomicU64::new(0),
            quarantine: Mutex::new(None),
            refs: AsyncMutex::new(HashMap::new()),
            snap_url: AsyncMutex::new(String::new()),
            ref_seq: AtomicUsize::new(0),
            snap_seq: AtomicUsize::new(1),
            snap_cache: AsyncMutex::new(None),
            snapshot_lock: AsyncMutex::new(()),
        };
        TestRig {
            browser,
            shared,
            tasks: vec![srv],
        }
    }

    impl TestRig {
        async fn shutdown(self) {
            let TestRig { browser, tasks, .. } = self;
            let _ = browser.close().await;
            for t in tasks {
                t.abort();
            }
        }
    }

    struct RecordingRig {
        browser: Browser,
        sent: Arc<std::sync::Mutex<Vec<Value>>>,
        tasks: Vec<tokio::task::JoinHandle<()>>,
    }

    async fn recording_rig() -> RecordingRig {
        let ln = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("loopback bind");
        let port = ln.local_addr().expect("loopback addr").port();
        let sent: Arc<std::sync::Mutex<Vec<Value>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
        let rec = sent.clone();
        let srv = tokio::spawn(async move {
            while let Ok((s, _)) = ln.accept().await {
                let rec = rec.clone();
                tokio::spawn(async move {
                    let Ok(mut ws) = tokio_tungstenite::accept_async(s).await else {
                        return;
                    };
                    while let Some(Ok(msg)) = ws.next().await {
                        let Message::Text(txt) = msg else { continue };
                        let v: Value = serde_json::from_str(txt.as_str()).unwrap_or(Value::Null);
                        let method = v.get("method").and_then(|m| m.as_str()).unwrap_or("");
                        if method == "Input.dispatchMouseEvent" || method == "Target.createTarget" {
                            rec.lock().unwrap().push(json!({
                                "method": method,
                                "params": v.get("params").cloned().unwrap_or(Value::Null)}));
                        }
                        if method == "Target.createTarget" {
                            let reply = json!({
                                "id": v.get("id").cloned().unwrap_or(Value::Null),
                                "error": {"code": -32602, "message":
                                    "Invalid parameters: Failed to deserialize params.background - BINDINGS: boolean value expected"}});
                            if ws
                                .send(Message::Text(reply.to_string().into()))
                                .await
                                .is_err()
                            {
                                return;
                            }
                            continue;
                        }
                        let result = match method {
                            "Target.getTargets" => json!({"targetInfos": [
                                {"targetId": "T1", "type": "page", "url": "about:blank"}]}),
                            "Target.attachToTarget" => json!({"sessionId": "S1"}),
                            _ => json!({}),
                        };
                        let reply = json!({"id": v.get("id").cloned().unwrap_or(Value::Null),
                                           "result": result});
                        if ws
                            .send(Message::Text(reply.to_string().into()))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                });
            }
        });
        let url = format!("ws://127.0.0.1:{port}/");
        let (ws, _) = connect_async(&url).await.expect("ws connect");
        let (sink, stream) = ws.split();
        let shared = new_shared(sink);
        let reader = tokio::spawn(reader_loop(stream, shared.clone()));
        let mut std_cmd = std::process::Command::new("powershell");
        std_cmd
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Start-Sleep -Seconds 120",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            std_cmd.creation_flags(0x08000000);
        }
        let child = Command::from(std_cmd).spawn().expect("spawn sleeper");
        let pid = child.id().expect("sleeper pid");
        let profile = ProfileDir::create().expect("profile");
        let inner = Inner {
            engine: Engine::Owned {
                _profile: profile,
                _record: None,
                #[cfg(windows)]
                _job: None,
                child: Box::new(child),
                pid,
            },
            shared: shared.clone(),
            reader,
        };
        let browser = Browser {
            state: AsyncMutex::new(Some(inner)),
            pid: Mutex::new(Some(pid)),
            launch_lock: AsyncMutex::new(()),
            respawn_used: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            target_epoch: AtomicU64::new(0),
            quarantine_epoch_seq: AtomicU64::new(0),
            quarantine: Mutex::new(None),
            refs: AsyncMutex::new(HashMap::new()),
            snap_url: AsyncMutex::new(String::new()),
            ref_seq: AtomicUsize::new(0),
            snap_seq: AtomicUsize::new(1),
            snap_cache: AsyncMutex::new(None),
            snapshot_lock: AsyncMutex::new(()),
        };
        RecordingRig {
            browser,
            sent,
            tasks: vec![srv],
        }
    }

    impl RecordingRig {
        fn mouse_types(&self) -> Vec<String> {
            self.sent
                .lock()
                .unwrap()
                .iter()
                .filter_map(|e| {
                    e.pointer("/params/type")
                        .and_then(|t| t.as_str())
                        .map(|s| s.to_string())
                })
                .collect()
        }

        async fn shutdown(self) {
            let RecordingRig { browser, tasks, .. } = self;
            let _ = browser.close().await;
            for t in tasks {
                t.abort();
            }
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn click_sends_no_mouse_moved_unless_hover_first() {
        let rig = recording_rig().await;

        rig.browser
            .mouse_click(100.5, 200.25, false)
            .await
            .expect("default click dispatches");
        assert_eq!(
            rig.mouse_types(),
            vec!["mousePressed".to_string(), "mouseReleased".to_string()],
            "default click: press + release only, zero mouseMoved"
        );
        {
            let sent = rig.sent.lock().unwrap();
            assert_eq!(
                sent[0].pointer("/params/x").and_then(|v| v.as_f64()),
                Some(100.5)
            );
            assert_eq!(
                sent[0].pointer("/params/y").and_then(|v| v.as_f64()),
                Some(200.25)
            );
            assert_eq!(
                sent[1].pointer("/params/x").and_then(|v| v.as_f64()),
                Some(100.5)
            );
        }

        rig.sent.lock().unwrap().clear();
        rig.browser
            .mouse_click(7.0, 8.0, true)
            .await
            .expect("hover-first click dispatches");
        assert_eq!(
            rig.mouse_types(),
            vec![
                "mouseMoved".to_string(),
                "mousePressed".to_string(),
                "mouseReleased".to_string()
            ],
            "hoverFirst:true sends exactly one mouseMoved, then press + release"
        );
        {
            let sent = rig.sent.lock().unwrap();
            assert_eq!(
                sent[0].pointer("/params/type").and_then(|v| v.as_str()),
                Some("mouseMoved")
            );
            assert_eq!(
                sent[0].pointer("/params/x").and_then(|v| v.as_f64()),
                Some(7.0)
            );
            assert_eq!(
                sent[0].pointer("/params/y").and_then(|v| v.as_f64()),
                Some(8.0)
            );
        }

        rig.shutdown().await;
    }

    fn drain_count(v: &Value) -> usize {
        v.get("messages")
            .and_then(|m| m.as_array())
            .map(|a| a.len())
            .unwrap_or(0)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn send_raw_cleans_pending_on_timeout() {
        let rig = rig().await;
        let r = send_raw_with_timeout(
            &rig.shared,
            "Page.enable",
            json!({}),
            None,
            Duration::from_millis(100),
        )
        .await;
        assert!(r.is_err(), "black hole never answers: {r:?}");
        assert!(
            rig.shared.pending.lock().unwrap().is_empty(),
            "pending map leaked the timed-out call"
        );
        assert!(
            rig.shared.dead.load(Ordering::SeqCst),
            "timeout must mark connection dead so next call recovers via typed engine_dead"
        );
        rig.shutdown().await;
    }

    #[test]
    fn decide_coord_mode_viewport_document_and_ambiguous() {
        let mode = decide_coord_mode((10.0, 20.0), (110.0, 220.0), (100.0, 200.0), 1.5).unwrap();
        assert_eq!(mode, CoordMode::Viewport);
        let mode2 = decide_coord_mode((110.0, 220.0), (110.0, 220.0), (100.0, 200.0), 1.5).unwrap();
        assert_eq!(mode2, CoordMode::Document);
        assert!(decide_coord_mode((50.0, 50.0), (110.0, 220.0), (100.0, 200.0), 1.5).is_err());
        assert!(decide_coord_mode((10.0, 10.0), (10.0, 10.0), (0.0, 0.0), 1.5).is_err());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn clipped_call_leaves_no_pending_entry() {
        let rig = rig().await;
        let clipped = tokio::time::timeout(
            Duration::from_millis(50),
            send_raw_with_timeout(
                &rig.shared,
                "Page.enable",
                json!({}),
                None,
                Duration::from_secs(30),
            ),
        )
        .await;
        assert!(clipped.is_err(), "the outer clip must fire: {clipped:?}");
        assert!(
            rig.shared.pending.lock().unwrap().is_empty(),
            "a dropped call leaked its pending entry"
        );
        rig.shutdown().await;
    }

    #[test]
    fn session_death_class_covers_gone_and_ambiguous_only() {
        for e in [
            "cdp error: {\"code\":-32001,\"message\":\"Session with given id not found\"}",
            "SESSION WITH GIVEN ID NOT FOUND",
            "cdp error: {\"message\":\"No session with given id\"}",
            "cdp error: Cannot find context with specified id",
            "cdp error: {\"message\":\"Target closed.\"}",
            "cdp error: {\"message\":\"Execution context was destroyed.\"}",
        ] {
            assert!(is_session_death(e), "must invalidate on: {e}");
        }
        for e in [
            "ws send: broken pipe",
            "cdp: response timeout",
            "cdp: response channel closed",
            "targets: no target with id T9",
        ] {
            assert!(!is_session_death(e), "must not treat as session death: {e}");
        }
    }

    struct ScriptedFake {
        ws_url: String,
        methods: Arc<Mutex<Vec<String>>>,
        event_tx: Arc<Mutex<Option<tokio::sync::mpsc::UnboundedSender<Value>>>>,
        eval_script: Arc<Mutex<std::collections::VecDeque<Value>>>,
        tasks: Vec<tokio::task::JoinHandle<()>>,
    }

    async fn scripted_fake(first_error: Option<String>) -> ScriptedFake {
        let methods = Arc::new(Mutex::new(Vec::<String>::new()));
        let pending_err = Arc::new(Mutex::new(first_error));
        let eval_script: Arc<Mutex<std::collections::VecDeque<Value>>> =
            Arc::new(Mutex::new(std::collections::VecDeque::new()));
        let event_tx: Arc<Mutex<Option<tokio::sync::mpsc::UnboundedSender<Value>>>> =
            Arc::new(Mutex::new(None));
        let sid_ctr = Arc::new(AtomicU64::new(1));
        let ln = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("loopback bind");
        let port = ln.local_addr().expect("loopback addr").port();
        let m = methods.clone();
        let etx = event_tx.clone();
        let escript = eval_script.clone();
        let srv = tokio::spawn(async move {
            while let Ok((s, _)) = ln.accept().await {
                let m = m.clone();
                let pending_err = pending_err.clone();
                let sid_ctr = sid_ctr.clone();
                let etx = etx.clone();
                let escript = escript.clone();
                tokio::spawn(async move {
                    let ws = match tokio_tungstenite::accept_async(s).await {
                        Ok(w) => w,
                        Err(_) => return,
                    };
                    let (mut sink, mut stream) = ws.split();
                    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
                    *etx.lock().unwrap() = Some(tx);
                    let escript = escript.clone();
                    loop {
                        tokio::select! {
                            msg = stream.next() => {
                                let Some(msg) = msg else { break };
                                if !handle_fake_msg(msg, &mut sink, &m, &pending_err, &sid_ctr, &escript).await {
                                    break;
                                }
                            }
                            ev = rx.recv() => {
                                match ev {
                                    Some(v) => {
                                        use futures_util::SinkExt;
                                        let _ = sink.send(Message::Text(v.to_string().into())).await;
                                    }
                                    None => break,
                                }
                            }
                        }
                    }
                });
            }
        });
        ScriptedFake {
            ws_url: format!("ws://127.0.0.1:{port}/"),
            methods,
            event_tx,
            eval_script,
            tasks: vec![srv],
        }
    }

    fn script_evals(fake: &ScriptedFake, vals: Vec<bool>) {
        *fake.eval_script.lock().unwrap() = vals.into_iter().map(Value::Bool).collect();
    }

    async fn handle_fake_msg(
        msg: Result<Message, tokio_tungstenite::tungstenite::Error>,
        sink: &mut (impl futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error>
                  + Unpin),
        m: &Arc<Mutex<Vec<String>>>,
        pending_err: &Arc<Mutex<Option<String>>>,
        sid_ctr: &Arc<AtomicU64>,
        escript: &Arc<Mutex<std::collections::VecDeque<Value>>>,
    ) -> bool {
        use futures_util::SinkExt;
        let text = match msg {
            Ok(Message::Text(t)) => t.to_string(),
            Ok(Message::Binary(b)) => String::from_utf8_lossy(&b).into_owned(),
            _ => return true,
        };
        let v: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) => return true,
        };
        let id = match v.get("id").and_then(|i| i.as_u64()) {
            Some(i) => i,
            None => return true,
        };
        let method = v
            .get("method")
            .and_then(|mm| mm.as_str())
            .unwrap_or("")
            .to_string();
        let has_params = v
            .get("params")
            .is_some_and(|p| p.as_object().is_some_and(|o| !o.is_empty()));
        m.lock().unwrap().push(if has_params {
            format!("{method}+params")
        } else {
            method.clone()
        });
        if (method == "Page.enable" || method == "Runtime.evaluate") && has_params {
            let err_msg = pending_err.lock().unwrap().take();
            if let Some(msg) = err_msg {
                let _ = sink
                    .send(Message::Text(
                        json!({"id": id, "error": {"code": -32000, "message": msg}})
                            .to_string()
                            .into(),
                    ))
                    .await;
                return true;
            }
        }
        let result = match method.as_str() {
            "Target.getTargets" => json!({"targetInfos": [
                {"targetId": "T1", "type": "page",
                 "url": "about:blank", "title": "fake"}
            ]}),
            "Target.attachToTarget" => {
                let n = sid_ctr.fetch_add(1, Ordering::SeqCst);
                json!({"sessionId": format!("S{n}")})
            }
            "Runtime.evaluate" => escript
                .lock()
                .unwrap()
                .pop_front()
                .map(|v| json!({"result": {"type": "boolean", "value": v}}))
                .unwrap_or_else(|| json!({"result": {"type": "boolean", "value": false}})),
            _ => json!({}),
        };
        let _ = sink
            .send(Message::Text(
                json!({"id": id, "result": result}).to_string().into(),
            ))
            .await;
        true
    }

    fn probe_enables(fake: &ScriptedFake) -> usize {
        fake.methods
            .lock()
            .unwrap()
            .iter()
            .filter(|mm| mm.as_str() == "Page.enable+params")
            .count()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn session_death_sends_once_then_recovers() {
        for msg in [
            "Session with given id not found",
            "Cannot find context with specified id",
            "Target closed.",
        ] {
            let fake = scripted_fake(Some(msg.to_string())).await;
            let inner = attach(&fake.ws_url).await.expect("attach over ws");
            let b = wrap_attached(inner);
            let before = probe_enables(&fake);
            let r = b.command("Page.enable", json!({"probe": true}), true).await;
            let e = r.expect_err("session death must surface, never silently resend");
            assert!(
                e.starts_with("stale session: "),
                "typed stale-session error, got: {e}"
            );
            assert!(
                e.contains("may or may not have executed") && !e.contains("not sent"),
                "prose owns the ambiguity, got: {e}"
            );
            assert_eq!(
                probe_enables(&fake) - before,
                1,
                "single send on session death ({msg}): the command went out exactly once"
            );
            assert!(
                b.shared()
                    .await
                    .expect("shared")
                    .active_session()
                    .await
                    .is_none(),
                "the corpse is invalidated ({msg})"
            );
            let r2 = b.command("Page.enable", json!({"probe": true}), true).await;
            assert!(r2.is_ok(), "next call recovers on a fresh session: {r2:?}");
            b.close().await.expect("detach close");
            for t in fake.tasks {
                t.abort();
            }
        }
    }

    fn probe_evals(fake: &ScriptedFake) -> usize {
        fake.methods
            .lock()
            .unwrap()
            .iter()
            .filter(|mm| mm.as_str() == "Runtime.evaluate+params")
            .count()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn wait_for_expression_fails_fast_on_stale_session() {
        let fake = scripted_fake(Some("Session with given id not found".to_string())).await;
        let inner = attach(&fake.ws_url).await.expect("attach over ws");
        let b = wrap_attached(inner);
        let t0 = Instant::now();
        let r = b.wait_for_expression("true", Duration::from_secs(10)).await;
        let dt = t0.elapsed();
        let e = r.expect_err("stale session must surface, never poll on");
        assert!(
            e.starts_with("stale session: "),
            "typed stale-session error, got: {e}"
        );
        assert_eq!(
            probe_evals(&fake),
            1,
            "a single eval, no polling on a corpse"
        );
        assert!(
            dt < Duration::from_secs(2),
            "prompt, not budget-burn: took {dt:?}"
        );
        b.close().await.expect("detach close");
        for t in fake.tasks {
            t.abort();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn wait_for_expression_rejects_truthy_on_replacement_session() {
        let fake = scripted_fake(None).await;
        script_evals(&fake, vec![false, false, false, true]);
        let inner = attach(&fake.ws_url).await.expect("attach over ws");
        let b = wrap_attached(inner);
        let etx = fake.event_tx.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            if let Some(tx) = etx.lock().unwrap().clone() {
                let _ = tx.send(json!({"method": "Target.detachedFromTarget",
                    "params": {"sessionId": "S1", "targetId": "T1"}}));
            }
        });
        let t0 = Instant::now();
        let r = b.wait_for_expression("true", Duration::from_secs(10)).await;
        let dt = t0.elapsed();
        let e = r.expect_err("truthy on a replacement session must not satisfy the wait");
        assert!(
            e.starts_with("stale session: "),
            "typed stale-session error, got: {e}"
        );
        assert!(
            dt < Duration::from_secs(2),
            "prompt, not budget burn: took {dt:?}"
        );
        b.close().await.expect("detach close");
        for t in fake.tasks {
            t.abort();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn wait_for_expression_stops_on_mid_wait_detach() {
        let fake = scripted_fake(None).await;
        let inner = attach(&fake.ws_url).await.expect("attach over ws");
        let b = wrap_attached(inner);
        assert!(b.eval("false").await.is_ok(), "session established");
        let etx = fake.event_tx.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            if let Some(tx) = etx.lock().unwrap().clone() {
                let _ = tx.send(json!({"method": "Target.detachedFromTarget",
                    "params": {"sessionId": "S1", "targetId": "T1"}}));
            }
        });
        let t0 = Instant::now();
        let r = b
            .wait_for_expression("false", Duration::from_secs(10))
            .await;
        let dt = t0.elapsed();
        let e = r.expect_err("mid-wait detach must surface, never migrate");
        assert!(
            e.starts_with("stale session: "),
            "typed stale-session error, got: {e}"
        );
        assert!(
            dt < Duration::from_secs(2),
            "prompt, not budget burn: took {dt:?}"
        );
        b.close().await.expect("detach close");
        for t in fake.tasks {
            t.abort();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn wait_network_idle_stops_on_dead_session() {
        let fake = scripted_fake(None).await;
        let inner = attach(&fake.ws_url).await.expect("attach over ws");
        let b = wrap_attached(inner);
        assert!(b.eval("1").await.is_ok(), "session established");
        b.shared()
            .await
            .expect("shared")
            .net_inflight
            .lock()
            .await
            .insert("R1-held".to_string());
        let etx = fake.event_tx.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            if let Some(tx) = etx.lock().unwrap().clone() {
                let _ = tx.send(json!({"method": "Target.detachedFromTarget",
                    "params": {"sessionId": "S1", "targetId": "T1"}}));
            }
        });
        let t0 = Instant::now();
        let mut pinned = None;
        let r = b
            .wait_network_idle(Duration::from_secs(5), Duration::from_secs(10), &mut pinned)
            .await;
        let dt = t0.elapsed();
        let e = r.expect_err("dead session must surface, never burn budget");
        assert!(
            e.starts_with("stale session: "),
            "typed stale-session error, got: {e}"
        );
        assert!(
            dt < Duration::from_secs(2),
            "prompt, not budget burn: took {dt:?}"
        );
        b.close().await.expect("detach close");
        for t in fake.tasks {
            t.abort();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn wait_for_load_respects_cap_on_dead_peer() {
        let rig = rig().await;
        let t0 = Instant::now();
        rig.browser.wait_for_load(Duration::from_millis(100)).await;
        let dt = t0.elapsed();
        assert!(
            dt < Duration::from_secs(10),
            "soft cap bypassed by unwrapped eval: took {dt:?}"
        );
        rig.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn wait_for_network_idle_honors_budget_when_enable_is_held() {
        let fake = fake_cdp_withholding(&["Network.enable"]).await;
        let inner = attach(&fake.ws_url).await.expect("attach over ws");
        let b = wrap_attached(inner);
        assert!(
            b.eval("1+1").await.is_ok(),
            "session established before the wait"
        );
        let t0 = Instant::now();
        let r = crate::tools::call("wait_for", &json!({"networkIdle": true, "ms": 100}), &b).await;
        let dt = t0.elapsed();
        assert!(r.get("isError").is_some(), "a held enable is not idle: {r}");
        assert_eq!(
            r.get("structuredContent")
                .and_then(|s| s.get("code"))
                .and_then(|c| c.as_str()),
            Some("timeout"),
            "budget exhaustion must be the typed timeout: {r}"
        );
        assert!(
            dt >= Duration::from_millis(90),
            "budget honored, took {dt:?}"
        );
        assert!(dt < Duration::from_secs(3), "budget honored, took {dt:?}");
        assert!(
            b.shared()
                .await
                .expect("shared")
                .pending
                .lock()
                .unwrap()
                .is_empty(),
            "clipped enable left a pending entry behind"
        );
        b.close().await.expect("detach close");
        for t in fake.tasks {
            t.abort();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn network_enable_follows_session_on_attach() {
        use std::sync::Mutex as StdMutex;
        let enable_sessions = Arc::new(StdMutex::new(Vec::<String>::new()));
        let sid_ctr = Arc::new(AtomicU64::new(1));
        let ln = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("loopback bind");
        let port = ln.local_addr().expect("loopback addr").port();
        let es = enable_sessions.clone();
        let ctr = sid_ctr.clone();
        let srv = tokio::spawn(async move {
            while let Ok((s, _)) = ln.accept().await {
                let es = es.clone();
                let ctr = ctr.clone();
                tokio::spawn(async move {
                    let mut ws = match tokio_tungstenite::accept_async(s).await {
                        Ok(w) => w,
                        Err(_) => return,
                    };
                    while let Some(msg) = ws.next().await {
                        let text = match msg {
                            Ok(Message::Text(t)) => t.to_string(),
                            Ok(Message::Binary(b)) => String::from_utf8_lossy(&b).into_owned(),
                            _ => continue,
                        };
                        let v: Value = match serde_json::from_str(&text) {
                            Ok(v) => v,
                            Err(_) => continue,
                        };
                        let id = match v.get("id").and_then(|i| i.as_u64()) {
                            Some(i) => i,
                            None => continue,
                        };
                        let method = v.get("method").and_then(|m| m.as_str()).unwrap_or("");
                        let sess = v
                            .get("sessionId")
                            .and_then(|s| s.as_str())
                            .unwrap_or("")
                            .to_string();
                        if method == "Network.enable" && !sess.is_empty() {
                            es.lock().unwrap().push(sess);
                        }
                        let result = match method {
                            "Target.getTargets" => json!({"targetInfos": [
                                {"targetId": "T1", "type": "page",
                                 "url": "about:blank", "title": "fake"}
                            ]}),
                            "Target.attachToTarget" => {
                                let n = ctr.fetch_add(1, Ordering::SeqCst);
                                json!({"sessionId": format!("S{n}")})
                            }
                            "Runtime.evaluate" => {
                                json!({"result": {"type": "string", "value": "fake"}})
                            }
                            _ => json!({}),
                        };
                        let _ = ws
                            .send(Message::Text(
                                json!({"id": id, "result": result}).to_string().into(),
                            ))
                            .await;
                    }
                });
            }
        });
        let ws_url = format!("ws://127.0.0.1:{port}/");
        let inner = attach(&ws_url).await.expect("attach over ws");
        let b = wrap_attached(inner);
        b.ensure_network().await.expect("enable on S1");
        let shared = b.shared().await.expect("shared");
        let s1 = shared.active_session().await.expect("S1 tracked");
        assert_eq!(
            enable_sessions.lock().unwrap().as_slice(),
            std::slice::from_ref(&s1),
            "first enable on the first session"
        );
        shared
            .net_inflight
            .lock()
            .await
            .insert("stale-old-session-id".to_string());
        let s2 = attach_to(&shared, "T2").await.expect("attach T2");
        assert_ne!(s1, s2, "second attach gets a fresh session");
        assert!(
            enable_sessions.lock().unwrap().contains(&s2),
            "FALSE IDLE: Network.enable was not replayed on the new session {s2} (saw {:?})",
            enable_sessions.lock().unwrap()
        );
        assert!(
            shared.net_inflight.lock().await.is_empty(),
            "stale in-flight ids must be cleared on session change"
        );
        b.ensure_network().await.expect("re-ensure on S2");
        assert_eq!(
            enable_sessions.lock().unwrap().len(),
            2,
            "one enable per session, no duplicates: {:?}",
            enable_sessions.lock().unwrap()
        );
        b.close().await.expect("detach close");
        srv.abort();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn console_drain_is_atomic() {
        const N: u64 = 150;
        let rig = rig().await;
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let sh = rig.shared.clone();
        let d = done.clone();
        let pusher = tokio::spawn(async move {
            for i in 0..N {
                push_console(
                    &sh,
                    ConsoleMsg {
                        mtype: "log".to_string(),
                        text: format!("tick {i}"),
                        url: String::new(),
                        line: 0,
                        ts: i,
                    },
                )
                .await;
                tokio::task::yield_now().await;
            }
            d.store(true, Ordering::SeqCst);
        });
        let mut returned = 0usize;
        loop {
            let v = rig.browser.console_drain(200).await;
            returned += drain_count(&v);
            if done.load(Ordering::SeqCst) {
                let v = rig.browser.console_drain(200).await;
                returned += drain_count(&v);
                let rest = rig.browser.console_get(200).await;
                assert_eq!(drain_count(&rest), 0, "ring must be empty at the end");
                assert_eq!(
                    returned,
                    N as usize,
                    "atomic drain lost {} of {N} messages",
                    N as usize - returned
                );
                break;
            }
        }
        pusher.await.expect("pusher");
        rig.shutdown().await;
    }

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    struct EnvGuard {
        saved: Vec<(String, Option<String>)>,
    }

    impl EnvGuard {
        fn hold(keys: &[&str]) -> (std::sync::MutexGuard<'static, ()>, EnvGuard) {
            let guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let mut saved = Vec::new();
            for k in keys {
                saved.push((k.to_string(), std::env::var(k).ok()));
                std::env::remove_var(k);
            }
            (guard, EnvGuard { saved })
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            for (k, v) in self.saved.drain(..) {
                match v {
                    Some(val) => std::env::set_var(&k, val),
                    None => std::env::remove_var(&k),
                }
            }
        }
    }

    struct FakeCdp {
        ws_url: String,
        detach_seen: Arc<std::sync::atomic::AtomicBool>,
        tasks: Vec<tokio::task::JoinHandle<()>>,
    }

    async fn fake_cdp() -> FakeCdp {
        fake_cdp_withholding(&[]).await
    }

    async fn fake_cdp_withholding(withheld: &[&str]) -> FakeCdp {
        let withheld: Vec<String> = withheld.iter().map(|m| m.to_string()).collect();
        let detach_seen = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ln = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("loopback bind");
        let port = ln.local_addr().expect("loopback addr").port();
        let flag = detach_seen.clone();
        let srv = tokio::spawn(async move {
            while let Ok((s, _)) = ln.accept().await {
                let flag = flag.clone();
                let withheld = withheld.clone();
                tokio::spawn(async move {
                    let mut ws = match tokio_tungstenite::accept_async(s).await {
                        Ok(w) => w,
                        Err(_) => return,
                    };
                    while let Some(msg) = ws.next().await {
                        let text = match msg {
                            Ok(Message::Text(t)) => t.to_string(),
                            Ok(Message::Binary(b)) => String::from_utf8_lossy(&b).into_owned(),
                            _ => continue,
                        };
                        let v: Value = match serde_json::from_str(&text) {
                            Ok(v) => v,
                            Err(_) => continue,
                        };
                        let id = match v.get("id").and_then(|i| i.as_u64()) {
                            Some(i) => i,
                            None => continue,
                        };
                        let method = v.get("method").and_then(|m| m.as_str()).unwrap_or("");
                        if withheld.iter().any(|w| w == method) {
                            continue;
                        }
                        if method == "Target.detachFromTarget" {
                            flag.store(true, Ordering::SeqCst);
                        }
                        let result = match method {
                            "Target.getTargets" => json!({"targetInfos": [
                                {"targetId": "T1", "type": "page",
                                 "url": "about:blank", "title": "fake"}
                            ]}),
                            "Target.attachToTarget" => json!({"sessionId": "S1"}),
                            "Runtime.evaluate" => {
                                json!({"result": {"type": "string", "value": "fake"}})
                            }
                            _ => json!({}),
                        };
                        let _ = ws
                            .send(Message::Text(
                                json!({"id": id, "result": result}).to_string().into(),
                            ))
                            .await;
                    }
                });
            }
        });
        FakeCdp {
            ws_url: format!("ws://127.0.0.1:{port}/"),
            detach_seen,
            tasks: vec![srv],
        }
    }

    async fn fake_version_http(ws_url: String) -> (String, tokio::task::JoinHandle<()>) {
        let ln = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("loopback bind");
        let port = ln.local_addr().expect("loopback addr").port();
        let h = tokio::spawn(async move {
            loop {
                let (mut s, _) = match ln.accept().await {
                    Ok(x) => x,
                    Err(_) => break,
                };
                let ws_url = ws_url.clone();
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut buf = vec![0u8; 4096];
                    let mut req = Vec::new();
                    loop {
                        match s.read(&mut buf).await {
                            Ok(0) => return,
                            Ok(n) => {
                                req.extend_from_slice(&buf[..n]);
                                if req.windows(4).any(|w| w == b"\r\n\r\n") || req.len() > 8192 {
                                    break;
                                }
                            }
                            Err(_) => return,
                        }
                    }
                    let body = serde_json::json!({
                        "webSocketDebuggerUrl": ws_url,
                        "Browser": "Fake/1.0",
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\nContent-Type: application/json\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                });
            }
        });
        (format!("http://127.0.0.1:{port}"), h)
    }

    fn wrap_attached(inner: Inner) -> Browser {
        Browser {
            state: AsyncMutex::new(Some(inner)),
            pid: Mutex::new(None),
            launch_lock: AsyncMutex::new(()),
            respawn_used: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            target_epoch: AtomicU64::new(0),
            quarantine_epoch_seq: AtomicU64::new(0),
            quarantine: Mutex::new(None),
            refs: AsyncMutex::new(HashMap::new()),
            snap_url: AsyncMutex::new(String::new()),
            ref_seq: AtomicUsize::new(0),
            snap_seq: AtomicUsize::new(1),
            snap_cache: AsyncMutex::new(None),
            snapshot_lock: AsyncMutex::new(()),
        }
    }

    async fn external_sleeper() -> (u32, tokio::process::Child) {
        let mut std_cmd = std::process::Command::new("powershell");
        std_cmd
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Start-Sleep -Seconds 120",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            std_cmd.creation_flags(0x08000000);
        }
        let child = Command::from(std_cmd)
            .spawn()
            .expect("spawn external sleeper");
        let pid = child.id().expect("external sleeper pid");
        (pid, child)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn attach_over_ws_runs_shared_flow() {
        let fake = fake_cdp().await;
        let inner = attach(&fake.ws_url).await.expect("attach over ws");
        assert!(
            matches!(inner.engine, Engine::Attached { .. }),
            "ws attach must build the attached engine"
        );
        let b = wrap_attached(inner);
        let v = b.eval("1+1").await.expect("eval over attach");
        assert_eq!(v, json!("fake"), "fake engine answers: {v:?}");
        b.close().await.expect("detach close");
        for t in fake.tasks {
            t.abort();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn attach_over_http_resolves_via_json_version() {
        let fake = fake_cdp().await;
        let (base, http) = fake_version_http(fake.ws_url.clone()).await;
        let inner = attach(&base).await.expect("attach over http");
        match &inner.engine {
            Engine::Attached { cdp_url } => assert_eq!(
                cdp_url, &fake.ws_url,
                "http attach must resolve to the version endpoint url"
            ),
            Engine::Owned { .. } => panic!("http attach built the owned engine"),
        }
        let b = wrap_attached(inner);
        let v = b.eval("1+1").await.expect("eval over http attach");
        assert_eq!(v, json!("fake"), "fake engine answers: {v:?}");
        b.close().await.expect("detach close");
        http.abort();
        for t in fake.tasks {
            t.abort();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn attached_close_leaves_external_process_alive() {
        let fake = fake_cdp().await;
        let (ext_pid, mut ext_child) = external_sleeper().await;
        let canary = std::env::temp_dir().join(format!("gladius-2147483646-canary-{ext_pid}"));
        std::fs::create_dir_all(&canary).expect("plant canary");
        let inner = attach(&fake.ws_url).await.expect("attach");
        assert!(
            matches!(inner.engine, Engine::Attached { .. }),
            "attach must build the attached engine (which owns no profile by construction)"
        );
        let b = wrap_attached(inner);
        let _ = b.eval("1+1").await.expect("session up");
        b.close().await.expect("detach close");
        assert!(
            fake.detach_seen.load(Ordering::SeqCst),
            "attached close must detach the session we opened"
        );
        match ext_child.try_wait().expect("try_wait external") {
            None => {}
            Some(status) => panic!("external process died on detach: {status}"),
        }
        assert!(
            canary.is_dir(),
            "attached close must never delete anything it did not create"
        );
        std::fs::remove_dir_all(&canary).ok();
        #[cfg(windows)]
        {
            let _ = ext_child.kill().await;
            let _ = tokio::time::timeout(Duration::from_secs(5), ext_child.wait()).await;
        }
        #[cfg(not(windows))]
        {
            let _ = ext_child.kill().await;
        }
        for t in fake.tasks {
            t.abort();
        }
    }

    async fn fake_cdp_two_targets(second: Arc<std::sync::atomic::AtomicBool>) -> FakeCdp {
        let detach_seen = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ln = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("loopback bind");
        let port = ln.local_addr().expect("loopback addr").port();
        let flag = detach_seen.clone();
        let srv = tokio::spawn(async move {
            while let Ok((s, _)) = ln.accept().await {
                let flag = flag.clone();
                let second = second.clone();
                tokio::spawn(async move {
                    let mut ws = match tokio_tungstenite::accept_async(s).await {
                        Ok(w) => w,
                        Err(_) => return,
                    };
                    while let Some(msg) = ws.next().await {
                        let text = match msg {
                            Ok(Message::Text(t)) => t.to_string(),
                            Ok(Message::Binary(b)) => String::from_utf8_lossy(&b).into_owned(),
                            _ => continue,
                        };
                        let v: Value = match serde_json::from_str(&text) {
                            Ok(v) => v,
                            Err(_) => continue,
                        };
                        let id = match v.get("id").and_then(|i| i.as_u64()) {
                            Some(i) => i,
                            None => continue,
                        };
                        let method = v.get("method").and_then(|m| m.as_str()).unwrap_or("");
                        if method == "Target.detachFromTarget" {
                            flag.store(true, Ordering::SeqCst);
                        }
                        let result = match method {
                            "Target.getTargets" => {
                                let tid = if second.load(Ordering::SeqCst) {
                                    "T2"
                                } else {
                                    "T1"
                                };
                                json!({"targetInfos": [
                                    {"targetId": tid, "type": "page",
                                     "url": "about:blank", "title": "fake"}
                                ]})
                            }
                            "Target.attachToTarget" => {
                                let sid = if second.load(Ordering::SeqCst) {
                                    "S2"
                                } else {
                                    "S1"
                                };
                                json!({"sessionId": sid})
                            }
                            "Runtime.evaluate" => {
                                let sid = v
                                    .get("sessionId")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("none")
                                    .to_string();
                                json!({"result": {"type": "string", "value": sid}})
                            }
                            _ => json!({}),
                        };
                        let _ = ws
                            .send(Message::Text(
                                json!({"id": id, "result": result}).to_string().into(),
                            ))
                            .await;
                    }
                });
            }
        });
        FakeCdp {
            ws_url: format!("ws://127.0.0.1:{port}/"),
            detach_seen,
            tasks: vec![srv],
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn late_close_does_not_clear_newer_poison_epoch() {
        let fake = fake_cdp_withholding(&["Target.detachFromTarget"]).await;
        let inner = attach(&fake.ws_url).await.expect("attach");
        let b = Arc::new(wrap_attached(inner));
        let _ = b.eval("1+1").await.expect("session up");
        let bc = b.clone();
        let close_task = tokio::spawn(async move { bc.close().await });
        tokio::time::sleep(Duration::from_millis(200)).await;
        let _epoch = b.begin_poison_capture().await;
        assert!(b.capture_quarantined(), "second poison epoch is live");
        let _ = close_task.await.expect("close task done");
        assert!(
            b.capture_quarantined(),
            "newer poison epoch survives the late close"
        );
        for t in fake.tasks {
            t.abort();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn poison_reaper_must_not_invalidate_reinstalled_engine() {
        let fake = fake_cdp().await;
        let inner = attach(&fake.ws_url).await.expect("attach");
        let b = wrap_attached(inner);
        let _ = b.eval("1+1").await.expect("session up");
        let binding = b.begin_poison_capture().await;
        b.close().await.expect("close old engine");
        let inner2 = attach(&fake.ws_url).await.expect("attach replacement");
        let shared2 = inner2.shared.clone();
        b.install(inner2).await;
        b.invalidate_poisoned(&binding).await;
        let live = b
            .state
            .lock()
            .await
            .as_ref()
            .map(|inner| Arc::ptr_eq(&inner.shared, &shared2))
            .unwrap_or(false);
        assert!(live, "reinstalled engine survives the stale reaper");
        let _ = b.eval("1+1").await.expect("replacement engine answers");
        b.close().await.expect("close replacement");
        for t in fake.tasks {
            t.abort();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn fenced_send_must_not_migrate_after_detach_reattach() {
        let second = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let fake = fake_cdp_two_targets(second.clone()).await;
        let inner = attach(&fake.ws_url).await.expect("attach");
        let shared = inner.shared.clone();
        let b = wrap_attached(inner);
        let _ = b.eval("1+1").await.expect("session up on T1");
        let fence = b.session_fence_token().await.expect("fence token");
        assert_eq!(fence.target(), Some("T1".to_string()), "fence bound to T1");
        second.store(true, Ordering::SeqCst);
        invalidate_session(&shared, "S1").await;
        let r = fence
            .scope(send_session(
                &shared,
                "Runtime.evaluate",
                json!({"expression": "1+1", "returnByValue": true}),
            ))
            .await;
        assert!(
            r.is_err(),
            "fenced send must refuse the migrated target: {r:?}"
        );
        let err = r.unwrap_err();
        assert!(err.contains("fenced"), "typed fence refusal: {err}");
        b.close().await.expect("close");
        for t in fake.tasks {
            t.abort();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn attach_pair_never_torn_under_interleaved_attach() {
        let second = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let fake = fake_cdp_two_targets(second.clone()).await;
        let inner = attach(&fake.ws_url).await.expect("attach");
        let shared = inner.shared.clone();
        let b = Arc::new(wrap_attached(inner));
        let _ = b.eval("1+1").await.expect("session up on T1");
        let fence = b.session_fence_token().await.expect("fence token");
        assert_eq!(fence.target(), Some("T1".to_string()), "fence bound to T1");
        let sh = shared.clone();
        let delayed = tokio::spawn(
            TEST_ATTACH_HOLD.scope(("T1".to_string(), Duration::from_millis(700)), async move {
                attach_to(&sh, "T1").await
            }),
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
        second.store(true, Ordering::SeqCst);
        let sid2 = attach_to(&shared, "T2").await.expect("attach T2 completes");
        assert_eq!(sid2, "S2");
        let _ = delayed.await.expect("delayed attach finishes");
        let (sess, tgt) = match shared.active_pair().await {
            Some((s, t)) => (Some(s), Some(t)),
            None => (None, None),
        };
        let consistent = matches!(
            (sess.as_deref(), tgt.as_deref()),
            (Some("S1"), Some("T1")) | (Some("S2"), Some("T2"))
        );
        assert!(
            consistent,
            "session/target pair is torn: session={sess:?} target={tgt:?}"
        );
        let sh2 = shared.clone();
        let r = fence
            .scope(send_session(
                &sh2,
                "Runtime.evaluate",
                json!({"expression": "1+1", "returnByValue": true}),
            ))
            .await;
        match r {
            Ok((sid, v)) => {
                assert_eq!(sid, "S1", "fenced send stayed on the T1 session");
                assert_eq!(
                    v.pointer("/result/value").and_then(|x| x.as_str()),
                    Some("S1"),
                    "engine executed on S1: {v}"
                );
            }
            Err(e) => panic!("fenced send must run on its own session, got: {e}"),
        }
        b.close().await.expect("close");
        for t in fake.tasks {
            t.abort();
        }
    }

    #[test]
    fn backend_caps_parse_accepts_only_known_values() {
        assert_eq!(parse_backend_caps("render").unwrap(), BackendCaps::Render);
        assert_eq!(
            parse_backend_caps("dom-only").unwrap(),
            BackendCaps::DomOnly
        );
        assert_eq!(
            parse_backend_caps("  DOM-ONLY ").unwrap(),
            BackendCaps::DomOnly
        );
        assert!(parse_backend_caps("").is_err());
        assert!(parse_backend_caps("bogus").is_err());
    }

    #[test]
    fn default_path_is_chromium_render_when_no_env() {
        let (_lock, _env) = EnvGuard::hold(&[
            "GLADIUS_CDP_URL",
            "GLADIUS_BACKEND_CAPS",
            "GLADIUS_CHROMIUM",
            "GLADIUS_CHROMIUM_CACHE",
            "GLADIUS_HEADED",
            "GLADIUS_ENGINE",
        ]);
        assert_eq!(cdp_url_override(), None);
        assert_eq!(backend_caps().unwrap(), BackendCaps::Render);
        assert_eq!(backend_name(), "chromium");
        assert!(!headed_requested());
        let info = backend_info();
        assert_eq!(info.get("backend"), Some(&json!("chromium")));
        assert_eq!(info.get("caps"), Some(&json!("render")));
        assert_eq!(info.get("engine"), Some(&json!("shell")));
        assert_eq!(info.get("mode"), Some(&json!("headless")));
        assert!(info.get("cdpUrl").is_none());
        assert_eq!(
            owned_selection().unwrap(),
            OwnedSelection {
                engine: EngineKind::Shell,
                mode: EngineMode::Headless
            }
        );
    }

    #[test]
    fn backend_selection_prefers_attach_then_chromium() {
        let (_lock, _env) =
            EnvGuard::hold(&["GLADIUS_CDP_URL", "GLADIUS_HEADED", "GLADIUS_ENGINE"]);
        assert_eq!(backend_name(), "chromium");
        std::env::set_var("GLADIUS_CDP_URL", "ws://127.0.0.1:9/");
        std::env::set_var("GLADIUS_ENGINE", "bogus");
        std::env::set_var("GLADIUS_HEADED", "1");
        assert_eq!(backend_name(), "external-cdp");
        let info = backend_info();
        assert_eq!(info.get("backend"), Some(&json!("external-cdp")));
        assert_eq!(info.get("cdpUrl"), Some(&json!("ws://127.0.0.1:9/")));
        assert!(
            info.get("engine").is_none() && info.get("mode").is_none(),
            "attach leaves owned engine/mode out and is not validated: {info}"
        );
    }

    #[test]
    fn engine_env_accepts_aliases_case_insensitively_and_rejects_invalid() {
        let (_lock, _env) = EnvGuard::hold(&["GLADIUS_ENGINE"]);
        for (raw, want) in [
            ("shell", EngineKind::Shell),
            ("SHELL", EngineKind::Shell),
            ("  Headless-Shell ", EngineKind::Shell),
            ("headless", EngineKind::Shell),
            ("chromium", EngineKind::Chromium),
            ("CHROME", EngineKind::Chromium),
            (" Full ", EngineKind::Chromium),
            ("ChRoMiUm", EngineKind::Chromium),
        ] {
            std::env::set_var("GLADIUS_ENGINE", raw);
            assert_eq!(parse_engine_env().unwrap(), Some(want), "value {raw:?}");
        }
        for blank in ["", "   "] {
            std::env::set_var("GLADIUS_ENGINE", blank);
            assert_eq!(parse_engine_env().unwrap(), None, "blank {blank:?}");
        }
        std::env::set_var("GLADIUS_ENGINE", "webkit");
        let e = parse_engine_env().expect_err("invalid engine must fail");
        assert!(e.contains("GLADIUS_ENGINE"), "names env var: {e}");
        assert!(e.contains("invalid_args"), "typed invalid_args: {e}");
        assert!(
            e.contains("shell") && e.contains("chromium"),
            "names allowed values: {e}"
        );
        assert!(
            canonical_engine_flag("bogus")
                .unwrap_err()
                .contains("shell"),
            "CLI validation names allowed values"
        );
        assert_eq!(canonical_engine_flag("CHROME").unwrap(), "chromium");
        assert_eq!(canonical_engine_flag("headless-shell").unwrap(), "shell");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[allow(clippy::await_holding_lock)]
    async fn engine_mode_selection_and_shell_headed_refusal() {
        let (_lock, _env) = EnvGuard::hold(&[
            "GLADIUS_HEADED",
            "GLADIUS_CDP_URL",
            "GLADIUS_ENGINE",
            "GLADIUS_CHROMIUM",
        ]);
        assert!(!headed_requested());
        for off in ["", "   ", "0", "false", "FALSE", "no", "off"] {
            std::env::set_var("GLADIUS_HEADED", off);
            assert!(!headed_requested(), "must mean headless: {off:?}");
        }
        for on in ["1", "true", "TRUE", "yes"] {
            std::env::set_var("GLADIUS_HEADED", on);
            assert!(headed_requested(), "must request headed: {on:?}");
        }
        std::env::remove_var("GLADIUS_HEADED");
        assert_eq!(
            resolve_selection(None, false).unwrap(),
            OwnedSelection {
                engine: EngineKind::Shell,
                mode: EngineMode::Headless
            }
        );
        assert_eq!(
            resolve_selection(None, true).unwrap(),
            OwnedSelection {
                engine: EngineKind::Chromium,
                mode: EngineMode::Headed
            },
            "headed with no explicit engine selects full chromium"
        );
        assert_eq!(
            resolve_selection(Some(EngineKind::Chromium), false).unwrap(),
            OwnedSelection {
                engine: EngineKind::Chromium,
                mode: EngineMode::Headless
            }
        );
        assert_eq!(
            resolve_selection(Some(EngineKind::Chromium), true).unwrap(),
            OwnedSelection {
                engine: EngineKind::Chromium,
                mode: EngineMode::Headed
            }
        );
        assert_eq!(
            resolve_selection(Some(EngineKind::Shell), false).unwrap(),
            OwnedSelection {
                engine: EngineKind::Shell,
                mode: EngineMode::Headless
            }
        );
        let refusal = resolve_selection(Some(EngineKind::Shell), true)
            .expect_err("explicit shell + headed must refuse");
        assert!(refusal.contains("invalid_args"), "typed refusal: {refusal}");
        assert!(refusal.contains("shell"), "names shell: {refusal}");
        assert!(refusal.contains("headed"), "names headed: {refusal}");
        assert!(
            refusal.contains("GLADIUS_ENGINE=chromium"),
            "suggests GLADIUS_ENGINE=chromium: {refusal}"
        );

        std::env::set_var("GLADIUS_ENGINE", "shell");
        std::env::set_var("GLADIUS_HEADED", "1");
        let e = match launch().await {
            Ok(_) => panic!("shell headed launch must refuse"),
            Err(e) => e,
        };
        assert!(e.contains("invalid_args"), "typed launch error: {e}");
        assert!(
            e.contains("shell") && e.contains("headed"),
            "names both: {e}"
        );
        assert!(
            e.contains("GLADIUS_ENGINE=chromium"),
            "suggests chromium: {e}"
        );
    }

    #[test]
    fn chromium_argv_matches_launch_contract_once_and_no_more() {
        let dir = std::env::temp_dir().join("gladius-argv-probe");
        let argv = chromium_argv(19431, &dir, false);
        assert!(
            argv.contains(&"--headless".to_string()),
            "bare --headless: {argv:?}"
        );
        assert_eq!(
            argv.last().map(|s| s.as_str()),
            Some("about:blank"),
            "about:blank last: {argv:?}"
        );
        for flag in [
            "--headless",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-backgrounding-occluded-windows",
            "--disable-renderer-backgrounding",
            "--disable-background-timer-throttling",
        ] {
            let n = argv.iter().filter(|a| a.as_str() == flag).count();
            assert_eq!(n, 1, "flag {flag} must appear exactly once: {argv:?}");
        }
        let port_flag = "--remote-debugging-port=19431".to_string();
        assert_eq!(
            argv.iter().filter(|a| *a == &port_flag).count(),
            1,
            "explicit debug port once: {argv:?}"
        );
        let profile_flag = format!("--user-data-dir={}", dir.display());
        assert_eq!(
            argv.iter().filter(|a| *a == &profile_flag).count(),
            1,
            "private profile once: {argv:?}"
        );
        let origin_flag = "--remote-allow-origins=http://127.0.0.1:19431".to_string();
        assert_eq!(
            argv.iter().filter(|a| *a == &origin_flag).count(),
            1,
            "explicit loopback origin once: {argv:?}"
        );
        let mut flags: Vec<String> = argv
            .iter()
            .filter(|a| a.starts_with("--"))
            .cloned()
            .collect();
        flags.sort_unstable();
        let mut want = vec![
            "--headless".to_string(),
            "--no-default-browser-check".to_string(),
            "--no-first-run".to_string(),
            "--disable-backgrounding-occluded-windows".to_string(),
            "--disable-renderer-backgrounding".to_string(),
            "--disable-background-timer-throttling".to_string(),
            "--remote-allow-origins=http://127.0.0.1:19431".to_string(),
            "--remote-debugging-port=19431".to_string(),
            profile_flag,
        ];
        want.sort_unstable();
        assert_eq!(flags, want, "no extra or duplicated flags: {argv:?}");
        for a in &argv {
            if a.starts_with("--headless") {
                assert_eq!(a, "--headless", "bare headless selector only: {argv:?}");
            }
        }

        let headed = chromium_argv(19431, &dir, true);
        assert!(
            !headed.iter().any(|a| a.starts_with("--headless")),
            "headed full Chromium omits --headless: {headed:?}"
        );
        let headless_tail: Vec<String> = argv.iter().skip(1).cloned().collect();
        assert_eq!(
            headed, headless_tail,
            "headed keeps the exact common flags in the same order"
        );
    }

    fn sel(engine: EngineKind, mode: EngineMode) -> OwnedSelection {
        OwnedSelection { engine, mode }
    }

    #[test]
    fn chromium_resolution_order_and_missing_error() {
        let (_lock, _env) = EnvGuard::hold(&[
            "GLADIUS_CHROMIUM",
            "GLADIUS_CHROMIUM_CACHE",
            "LOCALAPPDATA",
            "GLADIUS_ENGINE",
            "GLADIUS_HEADED",
        ]);
        let shell_headless = sel(EngineKind::Shell, EngineMode::Headless);
        let full_headless = sel(EngineKind::Chromium, EngineMode::Headless);
        let full_headed = sel(EngineKind::Chromium, EngineMode::Headed);

        std::env::set_var(
            "GLADIUS_CHROMIUM",
            r"C:\no-such-gladius-dir-xyz\chrome-headless-shell.exe",
        );
        let e = find_chromium(shell_headless).expect_err("missing engine must fail");
        assert!(
            e.contains("scripts/fetch-chromium.ps1"),
            "names the provision script, got: {e}"
        );
        assert!(
            e.contains("GLADIUS_CHROMIUM"),
            "names the override, got: {e}"
        );
        assert!(
            e.contains("invalid_args") && e.contains("shell"),
            "typed error names engine, got: {e}"
        );

        let here = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        std::env::set_var("GLADIUS_CHROMIUM", &here);
        assert_eq!(
            find_chromium(shell_headless).expect("default shell/headless explicit file must win"),
            here
        );
        let e = find_chromium(full_headless).expect_err("unknown file for chromium must fail");
        assert!(
            e.contains("invalid_args") && e.contains("unrecognized"),
            "chromium rejects unknown explicit file name, got: {e}"
        );
        let e = find_chromium(full_headed).expect_err("unknown file for headed must fail");
        assert!(
            e.contains("invalid_args") && e.contains("headed"),
            "headed rejects unknown explicit file name, got: {e}"
        );

        let explicit_dir =
            std::env::temp_dir().join(format!("gladius-explicit-engine-{}", std::process::id()));
        std::fs::create_dir_all(&explicit_dir).expect("explicit probe dir");
        let shell_file =
            explicit_dir.join(CHROMIUM_EXE_REL.rsplit('/').next().expect("shell exe name"));
        let full_file = explicit_dir.join(
            FULL_CHROMIUM_EXE_REL
                .rsplit('/')
                .next()
                .expect("full exe name"),
        );
        let other_file = explicit_dir.join("custom-browser.bin");
        std::fs::write(&shell_file, b"probe").expect("plant shell file");
        std::fs::write(&full_file, b"probe").expect("plant full file");
        std::fs::write(&other_file, b"probe").expect("plant other file");

        std::env::set_var("GLADIUS_CHROMIUM", &shell_file);
        assert_eq!(
            find_chromium(shell_headless).expect("shell file for shell"),
            shell_file
        );
        let e = find_chromium(full_headless).expect_err("shell file cannot serve chromium");
        assert!(
            e.contains("invalid_args") && e.contains("chromium") && e.contains("shell"),
            "mismatch names both engines, got: {e}"
        );
        let e = find_chromium(sel(EngineKind::Shell, EngineMode::Headed))
            .expect_err("shell file cannot run headed");
        assert!(
            e.contains("invalid_args")
                && e.contains("headed")
                && e.contains("GLADIUS_ENGINE=chromium"),
            "headed shell path refuses and points at chromium, got: {e}"
        );
        let e = find_chromium(full_headed).expect_err("shell file cannot serve chromium headed");
        assert!(
            e.contains("invalid_args") && e.contains("headed"),
            "headed mismatch refuses, got: {e}"
        );

        std::env::set_var("GLADIUS_CHROMIUM", &full_file);
        assert_eq!(
            find_chromium(full_headless).expect("full file for chromium"),
            full_file
        );
        assert_eq!(
            find_chromium(full_headed).expect("full file for chromium headed"),
            full_file
        );
        let e = find_chromium(shell_headless).expect_err("full file cannot serve shell");
        assert!(
            e.contains("invalid_args") && e.contains("chromium") && e.contains("shell"),
            "mismatch names both engines, got: {e}"
        );

        std::env::set_var("GLADIUS_CHROMIUM", &other_file);
        assert_eq!(
            find_chromium(shell_headless).expect("unknown file ok for default shell/headless"),
            other_file
        );
        assert!(find_chromium(full_headless).is_err());

        std::env::set_var("GLADIUS_CHROMIUM", "   ");
        let empty_root = std::env::temp_dir().join("gladius-no-such-cache-root-xyz");
        std::env::set_var("GLADIUS_CHROMIUM_CACHE", &empty_root);
        let want_shell = empty_root
            .join(format!("{PINNED_CHROMIUM_VERSION}-{PINNED_ZIP_SHORT8}"))
            .join(CHROMIUM_EXE_REL.replace('/', std::path::MAIN_SEPARATOR_STR));
        let want_full = empty_root
            .join(format!(
                "{PINNED_CHROMIUM_VERSION}-{PINNED_FULL_CHROMIUM_ZIP_SHORT8}"
            ))
            .join(FULL_CHROMIUM_EXE_REL.replace('/', std::path::MAIN_SEPARATOR_STR));
        let e2 = find_chromium(shell_headless).expect_err("missing shell cache entry must fail");
        for needle in [
            "engine 'shell'".to_string(),
            want_shell.display().to_string(),
            PINNED_CHROMIUM_VERSION.to_string(),
            "scripts/fetch-chromium.ps1 -Engine shell".to_string(),
        ] {
            assert!(
                e2.contains(&needle),
                "shell cache miss must name {needle:?}, got: {e2}"
            );
        }
        let e3 = find_chromium(full_headless).expect_err("missing full cache entry must fail");
        for needle in [
            "engine 'chromium'".to_string(),
            want_full.display().to_string(),
            PINNED_CHROMIUM_VERSION.to_string(),
            "scripts/fetch-chromium.ps1 -Engine chromium".to_string(),
        ] {
            assert!(
                e3.contains(&needle),
                "chromium cache miss must name {needle:?}, got: {e3}"
            );
        }

        let scratch = std::env::temp_dir().join(format!(
            "gladius-chromium-cache-probe-{}",
            std::process::id()
        ));
        let shell_exe = scratch
            .join(format!("{PINNED_CHROMIUM_VERSION}-{PINNED_ZIP_SHORT8}"))
            .join(CHROMIUM_EXE_REL.replace('/', std::path::MAIN_SEPARATOR_STR));
        std::fs::create_dir_all(shell_exe.parent().expect("exe parent")).expect("plant cache");
        std::fs::write(&shell_exe, b"probe").expect("plant exe");
        std::env::set_var("GLADIUS_CHROMIUM_CACHE", &scratch);
        assert_eq!(
            find_chromium(shell_headless).expect("planted shell cache must win"),
            shell_exe
        );
        let scratch_full = scratch
            .join(format!(
                "{PINNED_CHROMIUM_VERSION}-{PINNED_FULL_CHROMIUM_ZIP_SHORT8}"
            ))
            .join(FULL_CHROMIUM_EXE_REL.replace('/', std::path::MAIN_SEPARATOR_STR));
        let e = find_chromium(full_headless)
            .expect_err("shell cache must never satisfy chromium (no cross-engine fallback)");
        assert!(
            e.contains(&scratch_full.display().to_string()),
            "chromium reports its own missing path, got: {e}"
        );

        let full_exe = scratch_full;
        std::fs::create_dir_all(full_exe.parent().expect("full exe parent")).expect("plant full");
        std::fs::write(&full_exe, b"probe").expect("plant full exe");
        assert_eq!(
            find_chromium(full_headless).expect("planted full cache must win"),
            full_exe
        );
        assert_eq!(
            find_chromium(full_headed).expect("planted full cache serves headed"),
            full_exe
        );
        std::fs::remove_dir_all(&scratch).ok();
        std::fs::remove_dir_all(&explicit_dir).ok();
    }

    #[test]
    fn pinned_runtime_matches_manifest() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let man_text = std::fs::read_to_string(root.join("scripts/chromium-manifest.json"))
            .expect("read chromium-manifest.json");
        let man: Value = serde_json::from_str(&man_text).expect("manifest parses");
        let browser = man.get("browser").expect("manifest browser object");
        let full = man
            .get("fullChromium")
            .expect("manifest fullChromium object");
        let ver = browser
            .get("version")
            .and_then(|v| v.as_str())
            .expect("manifest browser.version");
        let full_ver = full
            .get("version")
            .and_then(|v| v.as_str())
            .expect("manifest fullChromium.version");
        let sha = browser
            .get("asset")
            .and_then(|a| a.get("sha256"))
            .and_then(|s| s.as_str())
            .expect("manifest browser.asset.sha256");
        let full_sha = full
            .get("asset")
            .and_then(|a| a.get("sha256"))
            .and_then(|s| s.as_str())
            .expect("manifest fullChromium.asset.sha256");
        let full_asset = full
            .get("asset")
            .and_then(|a| a.get("name"))
            .and_then(|s| s.as_str())
            .expect("manifest fullChromium.asset.name");
        let short8 = &sha[..8];
        let full_short8 = &full_sha[..8];
        assert_eq!(
            PINNED_CHROMIUM_VERSION, ver,
            "runtime pin drift: src/browser.rs PINNED_CHROMIUM_VERSION != manifest browser.version"
        );
        assert_eq!(
            PINNED_CHROMIUM_VERSION, full_ver,
            "runtime pin drift: shared version != manifest fullChromium.version"
        );
        assert_eq!(
            PINNED_ZIP_SHORT8, short8,
            "runtime pin drift: PINNED_ZIP_SHORT8 != manifest browser sha256[..8]"
        );
        assert_eq!(
            PINNED_FULL_CHROMIUM_ZIP_SHORT8, full_short8,
            "runtime pin drift: PINNED_FULL_CHROMIUM_ZIP_SHORT8 != manifest fullChromium sha256[..8]"
        );
        assert_eq!(
            browser.get("root").and_then(|r| r.as_str()),
            CHROMIUM_EXE_REL.split('/').next(),
            "shell manifest root must match runtime exe rel"
        );
        assert_eq!(
            full.get("root").and_then(|r| r.as_str()),
            FULL_CHROMIUM_EXE_REL.split('/').next(),
            "fullChromium manifest root must match runtime exe rel"
        );
        for (record, exe_rel) in [
            ("browser", CHROMIUM_EXE_REL),
            ("fullChromium", FULL_CHROMIUM_EXE_REL),
        ] {
            let obj = man.get(record).expect("manifest record");
            let root_name = obj.get("root").and_then(|r| r.as_str()).expect("root");
            let file_name = exe_rel.rsplit('/').next().expect("exe name");
            assert_eq!(
                exe_rel,
                format!("{root_name}/{file_name}"),
                "{record}: runtime exe rel must sit under manifest root"
            );
            let files = obj
                .get("files")
                .and_then(|f| f.as_array())
                .expect("manifest files array");
            assert!(
                files
                    .iter()
                    .any(|f| f.get("name").and_then(|n| n.as_str()) == Some(exe_rel)),
                "{record}: manifest files must list {exe_rel}"
            );
        }
        for (label, record, ver, short8, exe_rel) in [
            (
                "shell",
                "browser",
                PINNED_CHROMIUM_VERSION,
                PINNED_ZIP_SHORT8,
                CHROMIUM_EXE_REL,
            ),
            (
                "full chromium",
                "fullChromium",
                PINNED_CHROMIUM_VERSION,
                PINNED_FULL_CHROMIUM_ZIP_SHORT8,
                FULL_CHROMIUM_EXE_REL,
            ),
        ] {
            let expected_frag = format!("{ver}-{short8}");
            let probe = std::path::PathBuf::from("/probe-cache")
                .join(format!("{ver}-{short8}"))
                .join(exe_rel.replace('/', std::path::MAIN_SEPARATOR_STR));
            assert!(
                probe.to_string_lossy().contains(&expected_frag),
                "{label}: runtime expected path {probe:?} must carry the manifest pin {expected_frag}"
            );
            assert!(
                man.get(record).is_some(),
                "{label}: manifest record {record} present"
            );
        }
        let ps1 = std::fs::read_to_string(root.join("scripts/fetch-chromium.ps1"))
            .expect("read fetch-chromium.ps1");
        assert!(
            ps1.contains(&format!("$PinnedVersion = '{ver}'")),
            "fetch-chromium.ps1 pin drift: missing $PinnedVersion = '{ver}'"
        );
        assert!(
            ps1.to_lowercase().contains(&sha.to_lowercase()),
            "fetch-chromium.ps1 pin drift: missing shell zip sha256 {sha}"
        );
        assert!(
            ps1.to_lowercase().contains(&full_sha.to_lowercase()),
            "fetch-chromium.ps1 pin drift: missing fullChromium zip sha256 {full_sha} (dual-engine provisioner must carry both pins)"
        );
        assert!(
            ps1.contains(full_asset),
            "fetch-chromium.ps1 pin drift: missing fullChromium asset name {full_asset}"
        );
        assert!(
            ps1.to_lowercase().contains("-engine") || ps1.to_lowercase().contains("$engine"),
            "fetch-chromium.ps1 pin drift: missing -Engine provisioner selector"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[allow(clippy::await_holding_lock)]
    async fn dom_only_screenshot_refuses_without_image() {
        let (_lock, _env) = EnvGuard::hold(&["GLADIUS_BACKEND_CAPS"]);
        std::env::set_var("GLADIUS_BACKEND_CAPS", "dom-only");
        let b = Browser::new();
        let r = crate::tools::call("screenshot", &json!({}), &b).await;
        assert!(
            r.get("isError").is_some(),
            "dom-only screenshot must be a tool error: {r}"
        );
        let msg = r
            .get("content")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("text"))
            .and_then(|t| t.as_str())
            .unwrap_or("");
        assert!(
            msg.contains("dom-only"),
            "refusal names the backend, got: {msg}"
        );
        assert!(
            msg.contains("no rendering pipeline"),
            "refusal names the reason, got: {msg}"
        );
        assert!(
            !msg.contains("iVBORw0KGgo"),
            "refusal must never carry image bytes"
        );
        assert!(
            b.snap_url().await.is_empty(),
            "refusal must not touch the browser"
        );
    }

    #[test]
    fn owned_ws_request_accepts_only_our_loopback_port() {
        for url in [
            "ws://127.0.0.1:5555/devtools/browser/x",
            "ws://127.0.0.1:5555/",
            "ws://localhost:5555/devtools/browser/x",
            "ws://LOCALHOST:5555/devtools/browser/x",
            "ws://[::1]:5555/devtools/browser/x",
            "wss://127.0.0.1:5555/devtools/browser/x",
        ] {
            owned_ws_request(5555, url).unwrap_or_else(|e| panic!("must accept {url:?}: {e}"));
        }
        for url in [
            "ws://127.0.0.1:5556/devtools/browser/x",
            "ws://192.168.1.10:5555/devtools/browser/x",
            "ws://192.0.2.1:9000/",
            "http://127.0.0.1:5555/devtools/browser/x",
            "https://127.0.0.1:5555/x",
            "ws://127.0.0.1.evil.com:5555/x",
            "ws://localhost.evil.com:5555/x",
            "ws://localhost.:5555/x",
            "ws://127.0.0.1.:5555/x",
            "ws://127.0.0.1/x",
            "ws://localhost/x",
        ] {
            assert!(owned_ws_request(5555, url).is_err(), "must reject {url:?}");
        }
    }

    #[test]
    fn owned_ws_request_rejects_query_fragment_host_smuggle() {
        let q = "ws://192.0.2.1:9000?@127.0.0.1:5555/";
        let q_err = owned_ws_request(5555, q).expect_err("query smuggle must be rejected");
        eprintln!("owned confinement rejects query-smuggle url {q}: {q_err}");
        let f = "ws://192.0.2.1:9000#@127.0.0.1:5555/";
        let f_err = owned_ws_request(5555, f).expect_err("fragment smuggle must be rejected");
        eprintln!("owned confinement rejects fragment-smuggle url {f}: {f_err}");
    }

    #[test]
    fn startup_remaining_enforces_the_deadline() {
        let deadline = Duration::from_millis(200);
        let got = startup_remaining(Instant::now(), deadline).expect("fresh start has budget");
        assert!(
            !got.is_zero() && got <= deadline,
            "fresh start must yield a live budget, got {got:?}"
        );
        assert!(
            startup_remaining(Instant::now() - Duration::from_secs(60), deadline).is_none(),
            "a long-past start is expired"
        );
        assert!(
            startup_remaining(Instant::now(), Duration::ZERO).is_none(),
            "a zero budget is immediately expired"
        );
        assert!(
            startup_remaining(Instant::now() - deadline, deadline).is_none(),
            "completion AT expiry is late"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn owned_resolve_confine_rejects_squatter_endpoint() {
        let (base, http) = fake_version_http("ws://192.0.2.1:9000/".to_string()).await;
        let got = resolve_ws_url(&base).await.expect("squatter resolves");
        assert_eq!(got, "ws://192.0.2.1:9000/");
        let port: u16 = base
            .rsplit(':')
            .next()
            .expect("base has a port")
            .parse()
            .expect("base port parses");
        let r = owned_ws_request(port, &got);
        assert!(r.is_err(), "squatter endpoint must be confined, got: {got}");
        http.abort();
        let owned: u16 = 5555;
        for crafted in [
            format!("ws://192.0.2.1:9000?@127.0.0.1:{owned}/"),
            format!("ws://192.0.2.1:9000#@127.0.0.1:{owned}/"),
        ] {
            let (base_c, http_c) = fake_version_http(crafted.clone()).await;
            let got_c = resolve_ws_url(&base_c)
                .await
                .expect("smuggle shape resolves");
            assert_eq!(got_c, crafted, "resolve must pass the URL through");
            let err = owned_ws_request(owned, &got_c).expect_err("smuggle shape must be confined");
            eprintln!("owned resolve+confine rejects squatter url {got_c}: {err}");
            http_c.abort();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn launch_retry_succeeds_on_third_attempt() {
        let calls = Arc::new(AtomicUsize::new(0));
        let r: Result<&str, String> = retry_attempts(
            OWNED_LAUNCH_ATTEMPTS,
            |e: &String| launch_startup_exit_is_retryable(e),
            || {
                let calls = calls.clone();
                async move {
                    let n = calls.fetch_add(1, Ordering::SeqCst) + 1;
                    if n < OWNED_LAUNCH_ATTEMPTS {
                        Err(format!(
                            "chromium child exited during startup: exit code: {n}"
                        ))
                    } else {
                        Ok("ready")
                    }
                }
            },
        )
        .await;
        assert_eq!(r, Ok("ready"));
        assert_eq!(
            calls.load(Ordering::SeqCst),
            OWNED_LAUNCH_ATTEMPTS,
            "two failures then success must run exactly 3 attempts"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn launch_retry_non_retryable_surfaces_immediately() {
        assert!(launch_startup_exit_is_retryable(
            "chromium child exited during startup: exit code: 1"
        ));
        for fatal in [
            "owned ws endpoint rejected: port 2 != owned port 1 in ws://127.0.0.1:2/",
            "chromium child wait failed during startup: unknown state",
            "timeout waiting for chromium /json/version on http://127.0.0.1:1: \
             deadline passed with no ready endpoint",
        ] {
            assert!(
                !launch_startup_exit_is_retryable(fatal),
                "must never retry: {fatal}"
            );
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let r: Result<&str, String> = retry_attempts(
            OWNED_LAUNCH_ATTEMPTS,
            |e: &String| launch_startup_exit_is_retryable(e),
            || {
                let calls = calls.clone();
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Err("owned ws endpoint rejected: port 2 != owned port 1 in \
                         ws://127.0.0.1:2/"
                        .to_string())
                }
            },
        )
        .await;
        assert!(r.is_err(), "confinement rejection must surface");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "a non-retryable error must not re-run the attempt"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn launch_retry_exhaustion_surfaces_last_error() {
        let calls = Arc::new(AtomicUsize::new(0));
        let r: Result<&str, String> = retry_attempts(
            OWNED_LAUNCH_ATTEMPTS,
            |e: &String| launch_startup_exit_is_retryable(e),
            || {
                let calls = calls.clone();
                async move {
                    let n = calls.fetch_add(1, Ordering::SeqCst) + 1;
                    Err(format!(
                        "chromium child exited during startup: exit code: {n}"
                    ))
                }
            },
        )
        .await;
        assert_eq!(
            r,
            Err(format!(
                "chromium child exited during startup: exit code: {OWNED_LAUNCH_ATTEMPTS}"
            ))
        );
        assert_eq!(
            calls.load(Ordering::SeqCst),
            OWNED_LAUNCH_ATTEMPTS,
            "an always-retryable failure must run exactly the bound"
        );
    }

    #[test]
    fn b3_detach_requires_session_id_equality_not_target_only() {
        let active = Some(("newSid".to_string(), "currentTarget".to_string()));
        assert!(
            !should_clear_active_for_detach(&active, "oldSid"),
            "detach(oldSid,currentTarget) must not clear active=(newSid,currentTarget)"
        );
        assert!(
            should_clear_active_for_detach(&active, "newSid"),
            "detach(newSid,currentTarget) must clear active=(newSid,currentTarget)"
        );
        assert!(
            !should_clear_active_for_detach(&None, "newSid"),
            "no active pair means nothing to clear"
        );
    }

    #[test]
    fn bf1_cdp_ws_config_covers_declared_capture_maxima() {
        let cfg = cdp_ws_config();
        const MAX_CAPTURE_B64_LEN: usize = 341_333_392;
        const MAX_CLIP_PIXELS_BYTES_EQUIV: usize = 64_000_000;
        let min = MAX_CAPTURE_B64_LEN + 1_048_576;
        assert_eq!(cfg.max_message_size, Some(min));
        assert_eq!(cfg.max_frame_size, Some(min));
        assert!(cfg.max_message_size.unwrap() >= MAX_CAPTURE_B64_LEN);
        assert!(cfg.max_frame_size.unwrap() >= MAX_CAPTURE_B64_LEN);
        assert!(cfg.max_message_size.unwrap() >= MAX_CLIP_PIXELS_BYTES_EQUIV);
    }
}

#[cfg(test)]
mod tear_pass1 {
    use super::*;
    use tear_pbt::prelude::*;

    #[tear_pbt::test]
    fn decide_coord_mode_within_tolerance_contract() {
        property(
            (
                gens::i64_range(-20..=20),
                gens::i64_range(-20..=20),
                gens::i64_range(-20..=20),
                gens::i64_range(-20..=20),
                gens::i64_range(-20..=20),
                gens::i64_range(-20..=20),
                gens::u64_range(0..=10),
            ),
            |_cx, (bx, by, cx2, cy, sx, sy, tol)| {
                let border = (bx as f64, by as f64);
                let content = (cx2 as f64, cy as f64);
                let scroll = (sx as f64, sy as f64);
                let tol = tol as f64;
                let dist =
                    |point: (f64, f64)| (border.0 - point.0).abs().max((border.1 - point.1).abs());
                let d_viewport = dist((content.0 - scroll.0, content.1 - scroll.1));
                let d_doc = dist(content);
                let within_viewport = d_viewport <= tol;
                let within_doc = d_doc <= tol;
                prop_assert!(
                    within_viewport != within_doc
                        || decide_coord_mode(border, content, scroll, tol).is_err(),
                    "both-or-neither within tolerance must be ambiguous"
                );
                match decide_coord_mode(border, content, scroll, tol) {
                    Ok(CoordMode::Viewport) => {
                        prop_assert!(within_viewport && !within_doc);
                    }
                    Ok(CoordMode::Document) => {
                        prop_assert!(within_doc && !within_viewport);
                    }
                    Err(_) => {
                        prop_assert!(
                            within_viewport == within_doc,
                            "exactly one candidate within tolerance must decide"
                        );
                    }
                }
            },
        )
        .check();
    }
}
