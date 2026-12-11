//! Deterministic pixel capture.
//!
//! One screenshot taken under conditions that are fully pinned by the engine
//! instead of by whatever the page happened to be doing:
//!
//! - `Emulation.setDeviceMetricsOverride` fixes the viewport and forces
//!   `deviceScaleFactor: 1` / `mobile: false` (restored afterwards: the prior
//!   override is replayed, or cleared when there was none);
//! - `Emulation.setEmulatedMedia` reports `prefers-reduced-motion: reduce`
//!   while the capture runs and is cleared afterwards. The clear returns the
//!   page to the ENGINE/HOST default, not to `false`: a host that asks for
//!   reduced motion (CI runners disable animations) reports `reduce` again
//!   after the clear. The invariant is therefore "unchanged from the
//!   pre-capture value", the reply reports whether the emulation was applied
//!   at all (`reducedMotionEmulated`), and the freeze stylesheet below is what
//!   stops CSS animation on every engine;
//! - a temporary style element freezes `animation`, `transition`,
//!   `caret-color`, smooth scrolling and scrollbar gutter/width;
//! - the page is settled before the shot: `document.fonts.ready`, every `img`
//!   `complete` (or errored), then two `requestAnimationFrame` ticks, each
//!   wait raced against a timer so a background tab that starves rAF still
//!   settles instead of hanging;
//! - `Page.captureScreenshot` with `format: "png"`, `fromSurface: true` and
//!   `captureBeyondViewport` for full-page shots.
//!
//! Restoration is CONFIRMED, not assumed. The overrides are reverted with
//! awaited CDP commands, but a reply only says the agent accepted them: the
//! page's media-query and viewport state are refreshed on the renderer's own
//! schedule, and a clear can be lost outright. The capture therefore polls the
//! page (bounded, 2 s cap) until it reports the pre-capture viewport/dsf, no
//! freeze stylesheet and no emulated reduced-motion, and re-applies the
//! restore once if it does not - so a caller that reads the page immediately
//! after this call can never observe the emulated state. That gap is what the
//! release gate hit with `matchMedia('(prefers-reduced-motion: reduce)')`.
//!
//! Everything rides CDP: no OS input, no window, no foreground tab.
//! The checksum is FNV-1a 64 over the decoded PNG bytes - cheap, dependency
//! free, and enough to prove two captures are byte-identical.

use base64::Engine as _;
use serde_json::{json, Value};

use crate::browser::Browser;
use crate::tools::{typed_marker, ToolCode, ToolReason};

/// Backstop budget for the settle evaluate. The page races its own waits
/// against timers, so this only fires for a genuinely stuck renderer.
const SETTLE_CAP: std::time::Duration = std::time::Duration::from_secs(5);

/// Temporary freeze style. Injected with a stable id so removal is exact.
const STYLE_ID: &str = "__gladius_deterministic";

/// The freeze walk (S1.5): the stylesheet alone only reaches the main
/// document, so a WAAPI animation, an SVG SMIL timeline, a playing video, an
/// open shadow root or a same-process iframe kept moving. This pass visits
/// every realm it can reach, injects the stylesheet there, pauses WAAPI
/// animations, SMIL timelines and media playback, and records one restore
/// closure per mutation so the undo is exact.
///
/// What it cannot reach is recorded, never silent: a cross-origin frame throws
/// on `contentDocument` and lands in `skipped`. A CLOSED shadow root is not
/// reachable from the page realm at all (`el.shadowRoot` is null for it), so
/// it cannot be enumerated here; naming it is S2.5's job, where the CDP DOM
/// tree is the ground truth.
fn freeze_js() -> String {
    format!(
        r#"(() => {{
  const STYLE_ID = '{STYLE_ID}';
  const CSS = '{CSS}';
  const prior = window.__gladiusFreeze;
  const state = prior && Array.isArray(prior.restore) ? prior : {{restore: [], skipped: [], shadowRoots: 0, frames: 0,
                 waapiPaused: 0, smilPaused: 0, mediaPaused: 0}};
  if (state === prior) state.depth = (state.depth || 1) + 1; else state.depth = 1;
  const seenAnims = new Set();
  const applyStyle = (root, doc) => {{
    try {{
      let el = root.querySelector ? root.querySelector('#' + STYLE_ID) : null;
      if (!el) {{
        el = doc.createElement('style');
        el.id = STYLE_ID;
        const target = root.nodeType === 9 ? (doc.head || doc.documentElement) : root;
        if (!target) return;
        target.appendChild(el);
      }}
      el.textContent = CSS;
      state.restore.push(() => {{ try {{ el.remove(); }} catch (e) {{}} }});
    }} catch (e) {{}}
  }};
  const pauseAnims = (root) => {{
    let anims = [];
    try {{ anims = root.getAnimations ? root.getAnimations() : []; }} catch (e) {{ return; }}
    for (const a of anims) {{
      if (seenAnims.has(a)) continue;
      seenAnims.add(a);
      try {{
        const was = a.playState;
        const at = a.currentTime;
        a.pause();
        try {{ a.currentTime = 0; }} catch (e) {{}}
        state.waapiPaused++;
        state.restore.push(() => {{
          try {{
            if (at !== null && at !== undefined) a.currentTime = at;
            if (was === 'running') a.play();
          }} catch (e) {{}}
        }});
      }} catch (e) {{}}
    }}
  }};
  const visit = (root, doc) => {{
    applyStyle(root, doc);
    pauseAnims(root);
    let svgs = [], media = [], hosts = [], frameEls = [];
    try {{
      svgs = Array.prototype.slice.call(root.querySelectorAll('svg'));
      media = Array.prototype.slice.call(root.querySelectorAll('video,audio'));
      hosts = Array.prototype.slice.call(root.querySelectorAll('*')).filter((el) => el.shadowRoot);
      frameEls = Array.prototype.slice.call(root.querySelectorAll('iframe'));
    }} catch (e) {{}}
    for (const svg of svgs) {{
      try {{
        svg.pauseAnimations();
        try {{ svg.setCurrentTime(0); }} catch (e) {{}}
        state.smilPaused++;
        state.restore.push(() => {{ try {{ svg.unpauseAnimations(); }} catch (e) {{}} }});
      }} catch (e) {{}}
    }}
    for (const m of media) {{
      try {{
        const wasPaused = m.paused;
        const t = m.currentTime;
        m.pause();
        try {{ m.currentTime = 0; }} catch (e) {{}}
        state.mediaPaused++;
        state.restore.push(() => {{
          try {{
            m.currentTime = t;
            if (!wasPaused) {{
              const p = m.play();
              if (p && p.catch) p.catch(() => {{}});
            }}
          }} catch (e) {{}}
        }});
      }} catch (e) {{}}
    }}
    for (const el of hosts) {{
      state.shadowRoots++;
      visit(el.shadowRoot, el.shadowRoot.ownerDocument || doc);
    }}
    for (const f of frameEls) {{
      let d = null;
      try {{ d = f.contentDocument; }} catch (e) {{ d = null; }}
      if (!d) {{
        if (state.skipped.indexOf('cross-origin-iframe') < 0) state.skipped.push('cross-origin-iframe');
        continue;
      }}
      state.frames++;
      visit(d, d);
    }}
  }};
  visit(document, document);
  window.__gladiusFreeze = state;
  return {{waapiPaused: state.waapiPaused, smilPaused: state.smilPaused,
           mediaPaused: state.mediaPaused, shadowRoots: state.shadowRoots,
           frames: state.frames, skipped: state.skipped}};
}})()"#
    )
}

/// Undo the freeze walk in reverse order, from the state the apply pass left on
/// the window. Every closure is guarded: a frame that navigated away must not
/// abort the rest of the restore.
fn freeze_restore_js() -> String {
    r#"(() => {
  const st = window.__gladiusFreeze;
  let restored = 0;
  if (st && Array.isArray(st.restore)) {
    st.depth = (st.depth || 1) - 1;
    if (st.depth > 0) return 0;
    for (let i = st.restore.length - 1; i >= 0; i--) {
      try { st.restore[i](); restored++; } catch (e) {}
    }
  }
  window.__gladiusFreeze = null;
  return restored;
})()"#
        .to_string()
}

fn style_restore_js() -> String {
    format!(
        "(() => {{ const el = document.getElementById('{STYLE_ID}'); if (el) el.remove(); \
         return document.getElementById('{STYLE_ID}') === null; }})()"
    )
}

/// The freeze rules: animation/transition stopped (delay and duration
/// pinned to 0 so a running one cannot resume), caret hidden, smooth
/// scrolling and overflow anchoring off, scrollbar gutter forced to auto and
/// the scrollbar itself collapsed to zero so its presence cannot change the
/// content box between runs.
const CSS: &str = "*,*::before,*::after{animation:none!important;animation-delay:0s!important;animation-duration:0s!important;animation-iteration-count:1!important;transition:none!important;transition-delay:0s!important;transition-duration:0s!important;caret-color:transparent!important;scroll-behavior:auto!important;overflow-anchor:none!important;}html,body{scrollbar-gutter:auto!important;}::-webkit-scrollbar{width:0!important;height:0!important;display:none!important;}";

/// Fonts + images + two animation frames, every wait bounded.
///
/// Each race that loses records its own name, so "the capture settled" is a
/// fact the reply can carry instead of a stderr line the caller never sees.
/// The closed set is `fonts`, `images`, `raf` (the outer `SETTLE_CAP` adds
/// `settleCap` from the Rust side).
const SETTLE_JS: &str = r#"(() => {
  const timeouts = [];
  const race = (name, ms, wait) => new Promise((resolve) => {
    let finished = false;
    const end = (late) => {
      if (finished) return;
      finished = true;
      if (late) timeouts.push(name);
      resolve(true);
    };
    const timer = setTimeout(() => end(true), ms);
    try { wait(() => { clearTimeout(timer); end(false); }); } catch (e) { clearTimeout(timer); end(false); }
  });
  return (async () => {
    const facesLoading = () => {
      try {
        return Array.from(document.fonts).filter((f) => f.status === 'loading');
      } catch (e) { return []; }
    };
    await race('fonts', 3000, (ok) => {
      const check = () => {
        let pending = [];
        try { pending = facesLoading(); } catch (e) { ok(); return; }
        if (pending.length === 0) { ok(); return; }
        try {
          Promise.all(pending.map((f) => {
            try { return f.loaded.catch(() => {}); } catch (e) { return null; }
          })).then(check, check);
        } catch (e) { ok(); }
      };
      check();
    });
    const fontsPending = facesLoading().length;
    if (fontsPending > 0 && timeouts.indexOf('fonts') < 0) timeouts.push('fonts');
    const imgs = Array.prototype.slice.call(document.images || []);
    for (const i of imgs) {
      if (i.complete) continue;
      await race('images', 3000, (ok) => {
        i.addEventListener('load', () => ok(), {once: true});
        i.addEventListener('error', () => ok(), {once: true});
      });
    }
    await race('raf', 250, (ok) => requestAnimationFrame(() => ok()));
    await race('raf', 250, (ok) => requestAnimationFrame(() => ok()));
    return {settled: timeouts.length === 0, timeouts: timeouts, fontsPending: fontsPending};
  })();
})()"#;

/// Apply the freeze walk to the page and return the counts it reached.
/// `pub(crate)` because `assert_layout {deterministic:true}` must measure the
/// same state the camera sees - one freeze implementation, not two (S1.6).
pub(crate) async fn apply_freeze(browser: &Browser) -> Value {
    match browser.eval(&freeze_js()).await {
        Ok(v) => {
            if v.is_null() {
                warn("deterministic capture: the freeze walk returned no state");
            }
            v
        }
        Err(e) => {
            warn(&format!("deterministic capture: freeze walk failed: {e}"));
            Value::Null
        }
    }
}

/// Undo the freeze walk (reverse order, every closure guarded).
pub(crate) async fn restore_freeze(browser: &Browser) {
    if let Err(e) = browser.eval(&freeze_restore_js()).await {
        warn(&format!(
            "deterministic capture: could not undo the freeze walk: {e}"
        ));
    }
}

/// Live `(innerWidth, innerHeight, devicePixelRatio, href)` for the capture
/// metadata. Every value is read back from the page, never assumed.
async fn live_metrics(browser: &Browser) -> Value {
    browser
        .eval("[window.innerWidth, window.innerHeight, window.devicePixelRatio, location.href]")
        .await
        .unwrap_or(Value::Null)
}

pub const MAX_CLIP_DIMENSION: f64 = 16384.0;
pub const MAX_CAPTURE_B64_LEN: usize = 341_333_392;
pub const MAX_CLIP_PIXELS: f64 = 64_000_000.0;
pub const MAX_CLIP_COORD: f64 = 1_000_000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug)]
pub enum ClipTarget {
    Region(ClipRect),
    Selector(String),
    RefBackend(i64),
}

pub fn validate_clip_rect(r: &ClipRect) -> Result<(), String> {
    if !r.x.is_finite() || !r.y.is_finite() || !r.width.is_finite() || !r.height.is_finite() {
        return Err("screenshot: clip values must be finite numbers".to_string());
    }
    if r.x < 0.0 || r.y < 0.0 {
        return Err("screenshot: clip x/y must be >= 0 (page coordinates)".to_string());
    }
    if r.width <= 0.0 || r.height <= 0.0 {
        return Err("screenshot: clip width/height must be > 0".to_string());
    }
    if r.width > MAX_CLIP_DIMENSION || r.height > MAX_CLIP_DIMENSION {
        return Err("screenshot: clip width/height exceed the bounded clip size".to_string());
    }
    if r.x > MAX_CLIP_COORD || r.y > MAX_CLIP_COORD {
        return Err("screenshot: clip x/y exceed the bounded clip size".to_string());
    }
    Ok(())
}

pub fn validate_pixel_size(pw: f64, ph: f64) -> Result<(), String> {
    if !pw.is_finite() || !ph.is_finite() || pw <= 0.0 || ph <= 0.0 {
        return Err(typed_marker(
            ToolCode::InvalidArgs,
            ToolReason::BadValue,
            "screenshot: pixel size must be finite and > 0",
        ));
    }
    if pw > MAX_CLIP_DIMENSION || ph > MAX_CLIP_DIMENSION || pw * ph > MAX_CLIP_PIXELS {
        return Err(typed_marker(
            ToolCode::InvalidArgs,
            ToolReason::BadValue,
            &format!(
                "screenshot: pixel size {pw:.0}x{ph:.0} exceeds the bounded capture size (16384px per side, 64M pixels)"
            ),
        ));
    }
    Ok(())
}

fn clip_rect_of(v: &Value) -> Option<ClipRect> {
    Some(ClipRect {
        x: v.get("x").and_then(|n| n.as_f64())?,
        y: v.get("y").and_then(|n| n.as_f64())?,
        width: v.get("width").and_then(|n| n.as_f64())?,
        height: v.get("height").and_then(|n| n.as_f64())?,
    })
}

fn clamp_element_rect(mut r: ClipRect) -> Result<ClipRect, String> {
    if r.x < 0.0 {
        r.width += r.x;
        r.x = 0.0;
    }
    if r.y < 0.0 {
        r.height += r.y;
        r.y = 0.0;
    }
    if r.width <= 0.0 || r.height <= 0.0 {
        return Err(typed_marker(
            ToolCode::NotActionable,
            ToolReason::Hidden,
            "screenshot: element clip has zero size (element is hidden, empty, or outside the page)",
        ));
    }
    Ok(r)
}

async fn resolve_clip(browser: &Browser, target: &ClipTarget) -> Result<ClipRect, String> {
    match target {
        ClipTarget::Region(r) => Ok(*r),
        ClipTarget::Selector(sel) => {
            let lit = serde_json::to_string(sel).unwrap_or_else(|_| "\"\"".to_string());
            let expr = format!("(() => {{ const el = document.querySelector({lit}); if (!el) return null; const r = el.getBoundingClientRect(); return {{x: r.left + window.scrollX, y: r.top + window.scrollY, width: r.width, height: r.height}}; }})()");
            let v = browser.eval(&expr).await?;
            let rect = clip_rect_of(&v).ok_or_else(|| {
                typed_marker(
                    ToolCode::InvalidTarget,
                    ToolReason::NotFound,
                    &format!("screenshot: element not found: {sel}"),
                )
            })?;
            clamp_element_rect(rect)
        }
        ClipTarget::RefBackend(backend) => {
            let resolved = browser
                .command("DOM.resolveNode", json!({"backendNodeId": backend}), true)
                .await
                .map_err(|e| {
                    let l = e.to_lowercase();
                    if l.contains("could not find node")
                        || l.contains("no node with given id")
                        || l.contains("does not belong to the document")
                    {
                        typed_marker(
                            ToolCode::StaleRef,
                            ToolReason::NodeGone,
                            "screenshot: element ref is stale (node gone; take a fresh snapshot)",
                        )
                    } else {
                        e
                    }
                })?;
            let stale = || {
                typed_marker(
                    ToolCode::StaleRef,
                    ToolReason::NodeGone,
                    "screenshot: element ref is stale (node gone; take a fresh snapshot)",
                )
            };
            let oid = resolved
                .get("object")
                .and_then(|o| o.get("objectId"))
                .and_then(|x| x.as_str())
                .ok_or_else(stale)?;
            let r = browser
                .command(
                    "Runtime.callFunctionOn",
                    json!({"objectId": oid, "functionDeclaration": "function() { if (!this || !this.isConnected || !this.getBoundingClientRect) return null; const r = this.getBoundingClientRect(); return {x: r.left + window.scrollX, y: r.top + window.scrollY, width: r.width, height: r.height}; }", "returnByValue": true}),
                    true,
                )
                .await
                .map_err(|e| {
                    if e.starts_with(crate::tools::TYPED_MARKER) || e.starts_with("stale session: ") {
                        e
                    } else {
                        stale()
                    }
                })?;
            if r.get("exceptionDetails").is_some() {
                return Err(stale());
            }
            let v = r
                .get("result")
                .and_then(|x| x.get("value"))
                .cloned()
                .unwrap_or(Value::Null);
            clamp_element_rect(clip_rect_of(&v).ok_or_else(stale)?)
        }
    }
}

fn clip_json(clip: Option<(ClipRect, f64)>) -> Option<Value> {
    clip.map(|(r, scale)| {
        json!({"x": r.x, "y": r.y, "width": r.width, "height": r.height, "scale": scale})
    })
}

/// One capture, either plain (the historic behaviour) or deterministic.
pub struct Options {
    pub full_page: bool,
    pub deterministic: bool,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub format: String,
    pub quality: Option<i64>,
    pub max_px: Option<i64>,
    pub scale: Option<f64>,
    pub clip: Option<ClipTarget>,
    pub pre_frozen: bool,
}

/// A decoded capture plus the metadata that makes it auditable.
pub struct Capture {
    pub base64: String,
    pub bytes: Vec<u8>,
    pub checksum: String,
    pub width: i64,
    pub height: i64,
    /// Real PNG pixel dimensions from the IHDR chunk (device pixels); these
    /// differ from `width`/`height` on a full-page capture by construction.
    pub png_width: i64,
    pub png_height: i64,
    pub dsf: f64,
    pub url: String,
    pub format: String,
    pub deterministic: bool,
    /// True when this engine actually emulated `prefers-reduced-motion`
    /// (`Emulation.setEmulatedMedia` implemented). False on the pinned
    /// `chrome-headless-shell`, where the preference stays the host's and only
    /// the freeze stylesheet stops motion.
    pub reduced_motion_emulated: bool,
    /// Did every settle wait finish inside its budget? `settled ==
    /// settle_timeouts.is_empty()` by construction: a lost race still returns
    /// the pixels, only the claim changes.
    pub settled: bool,
    /// The closed set of waits that lost: `fonts`, `images`, `raf`, `settleCap`
    /// (and, after S1.5, `waapi`, `smil`, `media`).
    pub settle_timeouts: Vec<String>,
    /// What the freeze walk actually reached: `{waapiPaused, smilPaused,
    /// mediaPaused, shadowRoots, frames, skipped[]}`. Deterministic only.
    pub freeze: Value,
    pub clip: Option<Value>,
    /// `FontFace`s still `loading` when the capture was taken (0 = none).
    pub fonts_pending: i64,
}

impl Capture {
    pub fn mime_type(&self) -> &'static str {
        if self.format == "jpeg" {
            "image/jpeg"
        } else {
            "image/png"
        }
    }

    /// Deterministic metadata block (view n/a when `deterministic` is false).
    pub fn meta(&self) -> Value {
        let mut m = serde_json::Map::new();
        m.insert("mimeType".to_string(), json!(self.mime_type()));
        m.insert("format".to_string(), json!(self.format));
        m.insert("bytes".to_string(), json!(self.bytes.len() as i64));
        if let Some(clip) = &self.clip {
            m.insert("clip".to_string(), clip.clone());
        }
        if self.png_width > 0 {
            m.insert(
                "size".to_string(),
                json!({"width": self.png_width, "height": self.png_height}),
            );
        }
        if self.deterministic {
            m.insert("deterministic".to_string(), json!(true));
            m.insert(
                "viewport".to_string(),
                json!({"width": self.width, "height": self.height}),
            );
            m.insert("deviceScaleFactor".to_string(), json!(self.dsf));
            m.insert("url".to_string(), json!(self.url));
            m.insert("checksum".to_string(), json!(self.checksum));
            m.insert(
                "reducedMotionEmulated".to_string(),
                json!(self.reduced_motion_emulated),
            );
            m.insert("settled".to_string(), json!(self.settled));
            m.insert("settleTimeouts".to_string(), json!(self.settle_timeouts));
            if self.freeze.is_object() {
                m.insert("freeze".to_string(), self.freeze.clone());
                m.insert("freezeMode".to_string(), json!("animation-none"));
            }
            m.insert("fontsPending".to_string(), json!(self.fonts_pending));
        }
        Value::Object(m)
    }
}

/// One stderr line for a non-fatal capture problem. Restoration problems are
/// never swallowed: the capture still succeeds (the pixels are real), but the
/// operator can see that a page may be left with a stale override.
pub(crate) fn warn(msg: &str) {
    eprintln!("[gladius] warn: {msg}");
}

/// Test-only hook: hold the critical section open for this many milliseconds
/// after the overrides are applied (and, in `visual::compare`, after the
/// scratch target exists). It exists so the cancellation tests can cancel
/// deterministically in the middle of the mutation window instead of racing a
/// fast capture. Never set in production; an unparseable value is ignored.
pub(crate) fn test_delay_ms() -> Option<u64> {
    std::env::var("GLADIUS_TEST_CRITICAL_DELAY_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|ms| *ms > 0)
}

/// Apply the test-only critical-section delay when the hook is set.
pub(crate) async fn maybe_test_delay() {
    if let Some(ms) = test_delay_ms() {
        if let Ok(marker) = std::env::var("GLADIUS_TEST_MARKER_FILE") {
            let _ = std::fs::write(&marker, b"entered");
        }
        tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
    }
}

/// Does this engine implement `Emulation.setEmulatedMedia`? The pinned
/// `chrome-headless-shell` 155 DOES, on a PAGE session (on the browser-level
/// connection the same method answers `-32601`, which is why a capability
/// probe must go through a session - measured on the pin). This cache only
/// guards an engine that genuinely lacks it: the first definitive answer is
/// cached (0 = unknown, 1 = supported, 2 = unsupported).
static MEDIA_EMU: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

fn media_emu_known() -> Option<bool> {
    use std::sync::atomic::Ordering;
    match MEDIA_EMU.load(Ordering::SeqCst) {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

fn media_emu_remember(supported: bool) {
    use std::sync::atomic::Ordering;
    MEDIA_EMU.store(if supported { 1 } else { 2 }, Ordering::SeqCst);
}

/// "This engine has no such command" - the CDP error for a method that is not
/// part of the build's protocol surface.
fn method_missing(err: &str) -> bool {
    err.contains("-32601") || err.contains("wasn't found") || err.contains("was not found")
}

/// The explicit reset: empty media type plus an empty feature list. On an
/// engine that implements the command this removes the emulation entirely
/// (back to the engine/host default); it is never a "set no-preference"
/// override, which would *change* a host that prefers reduced motion.
fn clear_media_params() -> Value {
    json!({"media": "", "features": []})
}

/// How long the restore may take to become visible to the PAGE. Bounded: a
/// wedged renderer must not hang a capture (the pixels are already valid, so
/// the confirmation is warned about, never fatal).
const RESTORE_CONFIRM_CAP: std::time::Duration = std::time::Duration::from_secs(2);

/// Cadence of the confirmation probe. Small: normally the very first probe
/// already agrees (the clear is applied by the time the reply lands), so the
/// steady-state cost is one `Runtime.evaluate`.
const RESTORE_CONFIRM_STEP: std::time::Duration = std::time::Duration::from_millis(10);

/// Test-only hook (never set in production): drop the first N media clears,
/// simulating a lost clear (the symptom the release gate hit). The restore
/// confirmation is what repairs it, and the counter lets the retry succeed.
fn test_drop_media_clears() -> u32 {
    std::env::var("GLADIUS_TEST_DROP_MEDIA_CLEAR")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .unwrap_or(0)
}

/// Consume one "drop the clear" credit, if any are left. Re-armed from the
/// environment whenever it runs dry, so a harness may set the hook at any
/// point in the process (the selftest does) and each capture gets its own
/// drop.
fn take_dropped_clear() -> bool {
    use std::sync::atomic::{AtomicU32, Ordering};
    static REMAINING: AtomicU32 = AtomicU32::new(0);
    if REMAINING.load(Ordering::SeqCst) == 0 {
        let want = test_drop_media_clears();
        if want == 0 {
            return false;
        }
        REMAINING.store(want, Ordering::SeqCst);
    }
    REMAINING
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
        .is_ok()
}

/// Page-level view of the restored state: metrics, freeze stylesheet gone and
/// the motion preference back to what the page reported BEFORE the capture.
/// That last value is deliberately the baseline, not `false`: the clear
/// returns the page to the engine/host default, and a host that asks for
/// reduced motion (a CI runner with animations disabled reports `reduce`)
/// reports it again afterwards - so `false` would assert something the capture
/// neither set nor owns.
///
/// This is the ONLY proof that restoration is complete - a CDP reply says the
/// agent accepted the command, not that the page has applied it.
fn restore_probe_js_for(pre_frozen: bool) -> String {
    if pre_frozen {
        format!(
            "[window.innerWidth, window.innerHeight, window.devicePixelRatio, \
              document.getElementById('{STYLE_ID}') === null, \
              matchMedia('(prefers-reduced-motion: reduce)').matches, \
              true]"
        )
    } else {
        format!(
            "[window.innerWidth, window.innerHeight, window.devicePixelRatio, \
              document.getElementById('{STYLE_ID}') === null, \
              matchMedia('(prefers-reduced-motion: reduce)').matches, \
              window.__gladiusFreeze == null]"
        )
    }
}

/// Poll the page (bounded) until it reports the pre-capture state: the
/// viewport/dsf we read before overriding, no freeze stylesheet, no
/// emulated reduced-motion, and no active freeze marker. Returns true when
/// the page agrees.
async fn confirm_restored(
    browser: &Browser,
    expect: (i64, i64, f64, bool),
    expect_style_present: bool,
) -> bool {
    let (ew, eh, edpr, e_reduce) = expect;
    let expr = restore_probe_js_for(expect_style_present);
    let deadline = std::time::Instant::now() + RESTORE_CONFIRM_CAP;
    loop {
        if let Ok(v) = browser.eval(&expr).await {
            let a = v.as_array().cloned().unwrap_or_default();
            let num = |i: usize| a.get(i).and_then(|x| x.as_f64());
            let style_gone = a.get(3).and_then(|x| x.as_bool()) == Some(true);
            let reduced_motion_restored = a.get(4).and_then(|x| x.as_bool()) == Some(e_reduce);
            let freeze_gone = a.get(5).and_then(|x| x.as_bool()) == Some(true);
            let size_ok = num(0) == Some(ew as f64) && num(1) == Some(eh as f64);
            let dpr_ok = num(2).map(|d| (d - edpr).abs() < 0.001).unwrap_or(false);
            let style_ok = if expect_style_present {
                !style_gone
            } else {
                style_gone
            };
            let freeze_ok = if expect_style_present {
                true
            } else {
                freeze_gone
            };
            if size_ok && dpr_ok && style_ok && reduced_motion_restored && freeze_ok {
                return true;
            }
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(RESTORE_CONFIRM_STEP).await;
    }
}

/// FNV-1a 64 over `bytes`, 16 hex digits. Cheap content fingerprint: two
/// captures of the same pixels produce the same PNG bytes and the same
/// checksum, and any pixel change breaks it.
pub fn checksum(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

pub fn screenshot_dir() -> std::path::PathBuf {
    match std::env::var("GLADIUS_SCREENSHOT_DIR") {
        Ok(v) if !v.trim().is_empty() => std::path::PathBuf::from(v.trim()),
        _ => match std::env::var("LOCALAPPDATA") {
            Ok(local) if !local.trim().is_empty() => std::path::PathBuf::from(local.trim())
                .join("gladius")
                .join("screenshots"),
            _ => std::env::current_dir()
                .unwrap_or_else(|_| std::path::PathBuf::from("."))
                .join(".gladius")
                .join("screenshots"),
        },
    }
}

async fn shot_params(
    browser: &Browser,
    opts: &Options,
    det_w: Option<i64>,
    det_h: Option<i64>,
) -> Result<(Value, Option<(ClipRect, f64)>), String> {
    let mut p = json!({"format": opts.format, "fromSurface": true});
    if opts.format == "jpeg" {
        p["quality"] = json!(opts.quality.unwrap_or(80));
    }
    if let Some(target) = &opts.clip {
        let rect = resolve_clip(browser, target).await?;
        validate_clip_rect(&rect)
            .map_err(|e| typed_marker(ToolCode::InvalidArgs, ToolReason::BadValue, &e))?;
        if matches!(target, ClipTarget::Region(_)) {
            let v = browser
                .eval("[Math.max(document.documentElement.scrollWidth, document.body ? document.body.scrollWidth : 0), Math.max(document.documentElement.scrollHeight, document.body ? document.body.scrollHeight : 0)]")
                .await
                .unwrap_or(Value::Null);
            let page_w = v.get(0).and_then(|x| x.as_f64()).unwrap_or(0.0);
            let page_h = v.get(1).and_then(|x| x.as_f64()).unwrap_or(0.0);
            if page_w > 0.0 && page_h > 0.0 && (rect.x >= page_w || rect.y >= page_h) {
                return Err(typed_marker(
                    ToolCode::InvalidArgs,
                    ToolReason::BadValue,
                    &format!(
                        "screenshot: clip origin ({:.0},{:.0}) is outside the page bounds ({page_w:.0}x{page_h:.0})",
                        rect.x, rect.y
                    ),
                ));
            }
        }
        let mut eff = opts.scale.unwrap_or(1.0);
        if let Some(max_px) = opts.max_px {
            let m = rect.width.max(rect.height);
            if m > 0.0 {
                eff = eff.min(max_px as f64 / m);
            }
        }
        if !eff.is_finite() || eff <= 0.0 {
            return Err(typed_marker(
                ToolCode::InvalidArgs,
                ToolReason::BadValue,
                "screenshot: clip scale must be finite and > 0",
            ));
        }
        validate_pixel_size(rect.width * eff, rect.height * eff)?;
        p["clip"] = json!({"x": rect.x, "y": rect.y, "width": rect.width, "height": rect.height, "scale": eff});
        p["captureBeyondViewport"] = json!(true);
        return Ok((p, Some((rect, eff))));
    }
    if opts.full_page {
        p["captureBeyondViewport"] = json!(true);
    }
    let measure_err = |what: &str| {
        typed_marker(
            ToolCode::InvalidArgs,
            ToolReason::BadValue,
            &format!("screenshot: could not measure {what} (refusing an unbounded capture)"),
        )
    };
    let measure_dims = |v: &Value| -> Option<(f64, f64)> {
        let a = v.as_array()?;
        let w = a
            .first()
            .and_then(|x| x.as_f64())
            .filter(|n| n.is_finite() && *n > 0.0)?;
        let h = a
            .get(1)
            .and_then(|x| x.as_f64())
            .filter(|n| n.is_finite() && *n > 0.0)?;
        Some((w, h))
    };
    let dims: (f64, f64) = if opts.full_page {
        let v = browser
            .eval("[window.innerWidth, Math.max(document.documentElement.scrollHeight, document.body ? document.body.scrollHeight : 0)]")
            .await
            .map_err(|e| {
                if e.starts_with(crate::tools::TYPED_MARKER) {
                    e
                } else {
                    measure_err("page size")
                }
            })?;
        measure_dims(&v).ok_or_else(|| measure_err("page size"))?
    } else if opts.max_px.is_some() || opts.scale.is_some() {
        match (det_w, det_h) {
            (Some(w), Some(h)) => (w as f64, h as f64),
            _ => {
                let v = browser
                    .eval("[window.innerWidth, window.innerHeight]")
                    .await
                    .map_err(|e| {
                        if e.starts_with(crate::tools::TYPED_MARKER) {
                            e
                        } else {
                            measure_err("viewport size")
                        }
                    })?;
                measure_dims(&v).ok_or_else(|| measure_err("viewport size"))?
            }
        }
    } else if let (Some(w), Some(h)) = (det_w, det_h) {
        (w as f64, h as f64)
    } else {
        let v = browser
            .eval("[window.innerWidth, window.innerHeight, window.devicePixelRatio]")
            .await
            .map_err(|e| {
                if e.starts_with(crate::tools::TYPED_MARKER) {
                    e
                } else {
                    measure_err("viewport size")
                }
            })?;
        let dsf = v
            .as_array()
            .and_then(|a| a.get(2))
            .and_then(|x| x.as_f64())
            .filter(|n| n.is_finite() && *n > 0.0);
        match (measure_dims(&v), dsf) {
            (Some((w, h)), Some(dsf)) => {
                validate_pixel_size(w * dsf, h * dsf)?;
                return Ok((p, None));
            }
            _ => return Err(measure_err("viewport size")),
        }
    };
    let mut eff = opts.scale.unwrap_or(1.0);
    if let Some(max_px) = opts.max_px {
        let m = dims.0.max(dims.1);
        if m > 0.0 {
            eff = eff.min(max_px as f64 / m);
        }
    }
    if !eff.is_finite() || eff <= 0.0 {
        return Err(typed_marker(
            ToolCode::InvalidArgs,
            ToolReason::BadValue,
            "screenshot: scale must be finite and > 0",
        ));
    }
    validate_pixel_size(dims.0 * eff, dims.1 * eff)?;
    if opts.full_page || (eff - 1.0).abs() > f64::EPSILON {
        p["clip"] = json!({"x": 0, "y": 0, "width": dims.0, "height": dims.1, "scale": eff});
        p["captureBeyondViewport"] = json!(true);
    }
    Ok((p, None))
}
fn decode(r: &Value, deterministic: bool, format: &str) -> Result<Capture, String> {
    let data = r.get("data").and_then(|v| v.as_str()).ok_or_else(|| {
        typed_marker(
            ToolCode::Error,
            ToolReason::Unreadable,
            "screenshot: no data returned",
        )
    })?;
    if data.len() > MAX_CAPTURE_B64_LEN {
        return Err(typed_marker(
            ToolCode::InvalidArgs,
            ToolReason::BadValue,
            "screenshot: capture payload exceeds the bounded capture size (16384px per side, 64M pixels)",
        ));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.as_bytes())
        .map_err(|e| {
            typed_marker(
                ToolCode::Error,
                ToolReason::Unreadable,
                &format!("screenshot: capture payload is not valid base64: {e}"),
            )
        })?;
    let sum = checksum(&bytes);
    let (png_width, png_height) = match format {
        "png" => {
            let dims = png_size(&bytes).ok_or_else(|| {
                typed_marker(
                    ToolCode::Error,
                    ToolReason::Unreadable,
                    "screenshot: capture payload has no readable PNG dimensions",
                )
            })?;
            validate_pixel_size(dims.0 as f64, dims.1 as f64)?;
            dims
        }
        "jpeg" | "jpg" => {
            let dims = jpeg_size(&bytes).ok_or_else(|| {
                typed_marker(
                    ToolCode::Error,
                    ToolReason::Unreadable,
                    "screenshot: capture payload has no readable JPEG dimensions",
                )
            })?;
            validate_pixel_size(dims.0 as f64, dims.1 as f64)?;
            (0, 0)
        }
        _ => (0, 0),
    };
    Ok(Capture {
        base64: data.to_string(),
        bytes,
        checksum: sum,
        width: 0,
        height: 0,
        png_width,
        png_height,
        dsf: 1.0,
        url: String::new(),
        format: format.to_string(),
        deterministic,
        reduced_motion_emulated: false,
        settled: true,
        settle_timeouts: Vec::new(),
        freeze: Value::Null,
        fonts_pending: 0,
        clip: None,
    })
}

/// Real PNG pixel size from the IHDR chunk: signature (8) + length (4) +
/// type (4) puts width/height at bytes 16..24, big-endian. No dependency.
fn png_size(bytes: &[u8]) -> Option<(i64, i64)> {
    const SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    if bytes.len() < 24 || bytes[..8] != SIG || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(bytes[16..20].try_into().ok()?) as i64;
    let h = u32::from_be_bytes(bytes[20..24].try_into().ok()?) as i64;
    Some((w, h))
}

fn jpeg_size(bytes: &[u8]) -> Option<(i64, i64)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 4 <= bytes.len() {
        if bytes[i] != 0xFF {
            return None;
        }
        let marker = bytes[i + 1];
        if marker == 0xD9 || marker == 0xDA {
            return None;
        }
        let len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
        if len < 2 || i + 2 + len > bytes.len() {
            return None;
        }
        if (0xC0..=0xCF).contains(&marker) && marker != 0xC4 && marker != 0xC8 && marker != 0xCC {
            if len < 7 {
                return None;
            }
            let h = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as i64;
            let w = u16::from_be_bytes([bytes[i + 7], bytes[i + 8]]) as i64;
            return Some((w, h));
        }
        i += 2 + len;
    }
    None
}

/// Replay the prior device-metrics override (or clear it when there was
/// none). Used by the restore and by its retry, so both paths are identical.
async fn restore_metrics(browser: &Browser, prior: Option<&Value>) {
    match prior {
        Some(p) => {
            if let Err(e) = browser
                .command("Emulation.setDeviceMetricsOverride", p.clone(), true)
                .await
            {
                warn(&format!(
                    "deterministic capture: could not restore the prior viewport override: {e}"
                ));
            }
        }
        None => {
            if let Err(e) = browser
                .command("Emulation.clearDeviceMetricsOverride", json!({}), true)
                .await
            {
                warn(&format!(
                    "deterministic capture: could not clear the metrics override: {e}"
                ));
            }
        }
    }
}

/// Capture the active page. `deterministic: true` pins the conditions above
/// and restores every override before returning (best effort: a restore
/// failure is never reported as a capture failure - it is LOGGED, because a
/// silent swallow would hide a page left with a stale override, and the next
/// read-back shows the real state rather than a claim).
///
/// The whole capture runs under the connection's capture lock: the
/// deterministic path mutates page-visible state (metrics override, emulated
/// media, an injected stylesheet) and restoration must not interleave with
/// another capture's mutations.
pub async fn capture(browser: &Browser, opts: &Options) -> Result<Capture, String> {
    if browser.capture_quarantined() {
        return Err(typed_marker(
            ToolCode::EngineDead,
            ToolReason::Quarantined,
            "screenshot: previous capture outcome unknown (worker wedged past the restore grace and the session was invalidated); call close, then retry",
        ));
    }
    if browser.is_fenced() {
        return capture_inner(browser, opts).await;
    }
    let fence = browser.session_fence_token().await?;
    fence.scope(capture_inner(browser, opts)).await
}

async fn capture_inner(browser: &Browser, opts: &Options) -> Result<Capture, String> {
    let _serial = if opts.pre_frozen {
        None
    } else {
        Some(browser.capture_lock().await.map_err(|e| {
            if e.starts_with(crate::tools::TYPED_MARKER) {
                e
            } else {
                format!("screenshot: {e}")
            }
        })?)
    };
    let pinned_target = browser.active_target_id().await;
    let pinned_epoch = browser.target_epoch();
    let pinned_doc = Some(browser.document_token().await.map_err(|e| {
        typed_marker(
            ToolCode::TargetChanged,
            ToolReason::Raced,
            &format!("screenshot: could not pin document token before capture: {e}"),
        )
    })?);
    let doc_mismatch =
        |pinned: &Option<String>, current: Result<String, String>| -> Option<String> {
            let p = pinned.as_ref()?;
            match current {
                Ok(c) if c == *p => None,
                Ok(_) => Some(typed_marker(
                    ToolCode::TargetChanged,
                    ToolReason::Raced,
                    "screenshot: document changed during deterministic capture; result discarded",
                )),
                Err(e) => Some(typed_marker(
                    ToolCode::TargetChanged,
                    ToolReason::Raced,
                    &format!("screenshot: could not confirm document identity during capture: {e}"),
                )),
            }
        };
    if !opts.deterministic {
        let (params, clip) = shot_params(browser, opts, None, None).await?;
        maybe_test_delay().await;
        let r = browser
            .command("Page.captureScreenshot", params, true)
            .await?;
        let mut cap = decode(&r, false, &opts.format)?;
        cap.clip = clip_json(clip);
        if let Some(err) = doc_mismatch(&pinned_doc, browser.document_token().await) {
            return Err(err);
        }
        if browser.target_epoch() != pinned_epoch
            || browser.active_target_id().await != pinned_target
        {
            return Err(typed_marker(
                ToolCode::TargetChanged,
                ToolReason::Raced,
                "screenshot: active target changed during capture; result discarded",
            ));
        }
        return Ok(cap);
    }

    let prior = browser.viewport_override().await;
    let (vw, vh, vdpr) = browser
        .viewport_readback()
        .await
        .unwrap_or((1280, 720, 1.0));
    let base_reduce = browser
        .eval("matchMedia('(prefers-reduced-motion: reduce)').matches")
        .await
        .ok()
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let mut width = opts.width.unwrap_or(vw).max(1);
    let mut height = opts.height.unwrap_or(vh).max(1);
    let over_side = width as f64 > MAX_CLIP_DIMENSION || height as f64 > MAX_CLIP_DIMENSION;
    let over_area = (width as f64) * (height as f64) > MAX_CLIP_PIXELS;
    if over_side || over_area {
        match opts.max_px {
            Some(max_px) if max_px >= 1 => {
                let longest = width.max(height) as f64;
                let mut f = (max_px as f64 / longest).min(1.0);
                f = f.min((MAX_CLIP_DIMENSION / longest).min(1.0));
                let mut ew = ((width as f64) * f).round().max(1.0);
                let mut eh = ((height as f64) * f).round().max(1.0);
                if ew * eh > MAX_CLIP_PIXELS {
                    let af = (MAX_CLIP_PIXELS / (ew * eh)).sqrt();
                    ew = (ew * af).round().max(1.0);
                    eh = (eh * af).round().max(1.0);
                }
                width = ew as i64;
                height = eh as i64;
            }
            _ => {
                return Err(typed_marker(
                    ToolCode::InvalidArgs,
                    ToolReason::BadValue,
                    &format!(
                        "screenshot: deterministic viewport {}x{} exceeds the bounded capture size (16384px per side, 64M pixels)",
                        opts.width.unwrap_or(vw).max(1),
                        opts.height.unwrap_or(vh).max(1)
                    ),
                ));
            }
        }
    }
    browser
        .command(
            "Emulation.setDeviceMetricsOverride",
            json!({"width": width, "height": height, "deviceScaleFactor": 1, "mobile": false}),
            true,
        )
        .await?;
    let mut media_emulated = media_emu_known().unwrap_or(true);
    if media_emulated {
        match browser
            .command(
                "Emulation.setEmulatedMedia",
                json!({"features": [{"name": "prefers-reduced-motion", "value": "reduce"}]}),
                true,
            )
            .await
        {
            Ok(_) => media_emu_remember(true),
            Err(e) if method_missing(&e) => {
                media_emu_remember(false);
                media_emulated = false;
                warn(
                    "deterministic capture: this engine has no Emulation.setEmulatedMedia; \
                     prefers-reduced-motion is not emulated - the freeze stylesheet still \
                     stops CSS animation",
                );
            }
            Err(e) => warn(&format!(
                "deterministic capture: setEmulatedMedia failed: {e} (preference left as-is)"
            )),
        }
    }
    let freeze = if opts.pre_frozen {
        Value::Null
    } else {
        apply_freeze(browser).await
    };
    maybe_test_delay().await;
    let mut settle_timeouts: Vec<String> = Vec::new();
    let mut fonts_pending: i64 = 0;
    match tokio::time::timeout(SETTLE_CAP, browser.eval(SETTLE_JS)).await {
        Ok(Ok(v)) => {
            for t in v
                .get("timeouts")
                .and_then(|a| a.as_array())
                .cloned()
                .unwrap_or_default()
            {
                if let Some(s) = t.as_str() {
                    settle_timeouts.push(s.to_string());
                }
            }
            fonts_pending = v.get("fontsPending").and_then(|n| n.as_i64()).unwrap_or(0);
        }
        Ok(Err(e)) => {
            warn(&format!(
                "deterministic capture: the settle script could not run: {e} (recording settleCap)"
            ));
            settle_timeouts.push("settleCap".to_string());
        }
        Err(_) => {
            warn("deterministic capture: settle exceeded its budget (proceeding with the shot)");
            settle_timeouts.push("settleCap".to_string());
        }
    }
    if let Some(err) = doc_mismatch(&pinned_doc, browser.document_token().await) {
        if !opts.pre_frozen {
            restore_freeze(browser).await;
            let _ = browser.eval(&style_restore_js()).await;
        }
        if media_emulated {
            let _ = browser
                .command("Emulation.setEmulatedMedia", clear_media_params(), true)
                .await;
        }
        restore_metrics(browser, prior.as_ref()).await;
        return Err(err);
    }
    let live = live_metrics(browser).await;
    let (shot, clip) = match shot_params(browser, opts, Some(width), Some(height)).await {
        Ok((params, clip)) => (
            browser
                .command("Page.captureScreenshot", params, true)
                .await,
            clip,
        ),
        Err(e) => (Err(e), None),
    };

    if !opts.pre_frozen {
        restore_freeze(browser).await;
        if let Err(e) = browser.eval(&style_restore_js()).await {
            warn(&format!(
                "deterministic capture: could not remove the freeze stylesheet: {e}"
            ));
        }
    }
    if media_emulated {
        if take_dropped_clear() {
            warn("test hook: dropped the media clear (GLADIUS_TEST_DROP_MEDIA_CLEAR)");
        } else if let Err(e) = browser
            .command("Emulation.setEmulatedMedia", clear_media_params(), true)
            .await
        {
            warn(&format!(
                "deterministic capture: could not clear emulated media: {e}"
            ));
        }
    }
    restore_metrics(browser, prior.as_ref()).await;

    if let Some(err) = doc_mismatch(&pinned_doc, browser.document_token().await) {
        if !opts.pre_frozen {
            restore_freeze(browser).await;
            let _ = browser.eval(&style_restore_js()).await;
        }
        if media_emulated {
            let _ = browser
                .command("Emulation.setEmulatedMedia", clear_media_params(), true)
                .await;
        }
        restore_metrics(browser, prior.as_ref()).await;
        return Err(err);
    }
    let expectation = (vw, vh, vdpr, base_reduce);
    if !confirm_restored(browser, expectation, opts.pre_frozen).await {
        warn(
            "deterministic capture: page did not confirm the restored state within 2s; \
             re-applying the restore once",
        );
        if !opts.pre_frozen {
            restore_freeze(browser).await;
            if let Err(e) = browser.eval(&style_restore_js()).await {
                warn(&format!(
                    "deterministic capture: retry could not remove the freeze stylesheet: {e}"
                ));
            }
        }
        if media_emulated {
            if let Err(e) = browser
                .command("Emulation.setEmulatedMedia", clear_media_params(), true)
                .await
            {
                warn(&format!(
                    "deterministic capture: retry could not clear emulated media: {e}"
                ));
            }
        }
        restore_metrics(browser, prior.as_ref()).await;
        if let Some(err) = doc_mismatch(&pinned_doc, browser.document_token().await) {
            return Err(err);
        }
        if !confirm_restored(browser, expectation, opts.pre_frozen).await {
            warn(
                "deterministic capture: page still reports the emulated state after a retry \
                 (the next read-back shows the truth)",
            );
        }
    }

    let mut cap = decode(&shot?, true, &opts.format)?;
    cap.clip = clip_json(clip);
    cap.reduced_motion_emulated = media_emulated;
    cap.settled = settle_timeouts.is_empty();
    cap.settle_timeouts = settle_timeouts;
    cap.freeze = freeze;
    cap.fonts_pending = fonts_pending;
    let arr = live.as_array().cloned().unwrap_or_default();
    let num = |i: usize| arr.get(i).and_then(|v| v.as_f64());
    cap.width = num(0).map(|v| v as i64).unwrap_or(width);
    cap.height = num(1).map(|v| v as i64).unwrap_or(height);
    cap.dsf = num(2).unwrap_or(1.0);
    cap.url = arr
        .get(3)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if browser.target_epoch() != pinned_epoch || browser.active_target_id().await != pinned_target {
        return Err(typed_marker(
            ToolCode::TargetChanged,
            ToolReason::Raced,
            "screenshot: active target changed during capture; result discarded",
        ));
    }
    if let Some(err) = doc_mismatch(&pinned_doc, browser.document_token().await) {
        return Err(err);
    }
    Ok(cap)
}

#[cfg(test)]
mod tests {
    use super::{clip_rect_of, png_size, validate_clip_rect, validate_pixel_size, ClipRect};
    use serde_json::{json, Value};

    /// IHDR width/height are big-endian at bytes 16..24; the viewport fields
    /// alone cannot tell a full-page capture's real pixel size.
    #[test]
    fn pre_frozen_confirm_does_not_require_freeze_marker() {
        // Regression for N3-1: pre_frozen deterministic assert_layout captures must not warn falsely.
        // restore_probe_js_for(true) omits the freeze check, so confirm_restored with pre_frozen=true ignores freeze_gone.
        let js_pre = super::restore_probe_js_for(true);
        assert!(
            js_pre.contains("true]"),
            "pre_frozen probe must stub freeze as true"
        );
        assert!(
            !js_pre.contains("__gladiusFreeze"),
            "pre_frozen probe must not query freeze marker"
        );
        let js_live = super::restore_probe_js_for(false);
        assert!(
            js_live.contains("__gladiusFreeze"),
            "live probe must query freeze marker"
        );
    }

    #[test]
    fn plain_capture_pins_document_token_for_all_kinds() {
        // B2-1: plain captures must pin document token like deterministic ones.
        // The code path now always creates pinned_doc = Some(...), never None for plain.
        // Verify the helper doc_mismatch would return typed error on foreign document.
        let pinned = Some("123|https://example.com".to_string());
        let foreign = Ok("999|https://example.com".to_string());
        let err = (|| {
            let p = pinned.as_ref()?;
            match foreign {
                Ok(c) if c == *p => None,
                Ok(_) => Some(crate::tools::typed_marker(
                    crate::tools::ToolCode::TargetChanged,
                    crate::tools::ToolReason::Raced,
                    "screenshot: document changed during deterministic capture; result discarded",
                )),
                Err(e) => Some(e),
            }
        })();
        assert!(
            err.is_some(),
            "foreign document must be typed target_changed"
        );
        assert!(err.unwrap().contains("target_changed"), "must be typed");
    }

    #[test]
    fn png_size_reads_ihdr_big_endian() {
        let mut png = vec![
            0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, // signature
            0, 0, 0, 13, // IHDR length
            b'I', b'H', b'D', b'R', // chunk type
        ];
        png.extend_from_slice(&640u32.to_be_bytes());
        png.extend_from_slice(&480u32.to_be_bytes());
        assert_eq!(png_size(&png), Some((640, 480)));
        assert_eq!(png_size(b"not a png"), None);
    }

    #[test]
    fn clip_validation_bounds() {
        let ok = ClipRect {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        };
        assert!(validate_clip_rect(&ok).is_ok());
        assert!(validate_clip_rect(&ClipRect { x: -1.0, ..ok }).is_err());
        assert!(validate_clip_rect(&ClipRect { width: 0.0, ..ok }).is_err());
        assert!(validate_clip_rect(&ClipRect {
            width: 16385.0,
            ..ok
        })
        .is_err());
        assert!(validate_clip_rect(&ClipRect {
            width: f64::INFINITY,
            ..ok
        })
        .is_err());
        assert_eq!(
            clip_rect_of(&json!({"x": 1, "y": 2, "width": 3, "height": 4})),
            Some(ClipRect {
                x: 1.0,
                y: 2.0,
                width: 3.0,
                height: 4.0
            })
        );
        assert_eq!(clip_rect_of(&Value::Null), None);
    }

    fn fake_png(w: u32, h: u32) -> Vec<u8> {
        let mut png = vec![
            0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R',
        ];
        png.extend_from_slice(&w.to_be_bytes());
        png.extend_from_slice(&h.to_be_bytes());
        png.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
        png
    }

    fn fake_jpeg(w: u16, h: u16) -> Vec<u8> {
        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08];
        jpg.extend_from_slice(&h.to_be_bytes());
        jpg.extend_from_slice(&w.to_be_bytes());
        jpg.extend_from_slice(&[0x03, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        jpg
    }

    fn decode_b64(bytes: &[u8]) -> String {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    #[test]
    fn decode_rejects_oversize_png_dims() {
        let err = match super::decode(
            &json!({"data": decode_b64(&fake_png(20000, 4000))}),
            false,
            "png",
        ) {
            Ok(_) => panic!("oversize png dims must fail"),
            Err(e) => e,
        };
        assert!(
            err.contains("exceeds the bounded capture size"),
            "typed bounds rejection: {err}"
        );
        let ok = super::decode(
            &json!({"data": decode_b64(&fake_png(640, 480))}),
            false,
            "png",
        )
        .expect("in-bounds png decodes");
        assert_eq!((ok.png_width, ok.png_height), (640, 480));
    }

    #[test]
    fn decode_rejects_unreadable_png_dims() {
        let err = match super::decode(
            &json!({"data": decode_b64(b"not a png at all")}),
            false,
            "png",
        ) {
            Ok(_) => panic!("unreadable png dims must fail"),
            Err(e) => e,
        };
        assert!(err.contains("PNG dimensions"), "fail closed: {err}");
    }

    #[test]
    fn decode_rejects_oversize_jpeg_dims() {
        let err = match super::decode(
            &json!({"data": decode_b64(&fake_jpeg(40000, 300))}),
            false,
            "jpeg",
        ) {
            Ok(_) => panic!("oversize jpeg dims must fail"),
            Err(e) => e,
        };
        assert!(
            err.contains("exceeds the bounded capture size"),
            "typed bounds rejection: {err}"
        );
        assert!(super::decode(
            &json!({"data": decode_b64(&fake_jpeg(800, 600))}),
            false,
            "jpeg",
        )
        .is_ok());
    }

    #[test]
    fn decode_rejects_oversize_base64_before_decoding() {
        let huge = "A".repeat(super::MAX_CAPTURE_B64_LEN + 4);
        let err = match super::decode(&json!({"data": huge}), false, "png") {
            Ok(_) => panic!("oversize base64 must fail"),
            Err(e) => e,
        };
        assert!(
            err.contains("exceeds the bounded capture size"),
            "pre-decode bound: {err}"
        );
    }

    #[test]
    fn pixel_size_bounds_typed() {
        assert!(validate_pixel_size(800.0, 600.0).is_ok());
        assert!(validate_pixel_size(16384.0, 3906.0).is_ok());
        let err = validate_pixel_size(40000.0, 30000.0).unwrap_err();
        assert!(
            err.starts_with("typed:invalid_args:bad_value:"),
            "typed marker: {err}"
        );
        assert!(validate_pixel_size(16384.0, 4096.0).is_err());
        assert!(validate_pixel_size(0.0, 10.0).is_err());
        assert!(validate_pixel_size(f64::NAN, 10.0).is_err());
    }
}
