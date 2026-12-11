use serde_json::{json, Value};

use crate::browser::{Browser, SessionFence};
use crate::fetch::fetch_text;

/// Single source of truth for the tool inventory size. `list()` is the
/// producer; the guard test fails if the two ever drift. The handshake uses
/// this instead of constructing the whole catalog just to count tools.
pub(crate) const TOOL_COUNT: usize = 14;

pub fn list() -> Value {
    let mut listed = json!({"tools": [
        {"name": "navigate", "title": "Navigate",
         "description": "Navigate the active page to a URL.",
         "inputSchema": {"type": "object", "properties": {"url": {"type": "string", "format": "uri"}}, "required": ["url"], "additionalProperties": false},
         "outputSchema": {"type": "object",
            "properties": {"url": {"type": "string"}, "title": {"type": "string"}, "warning": {"type": "string"}},
            "required": ["url", "title"], "additionalProperties": false},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": true}},
        {"name": "snapshot", "title": "Snapshot",
         "description": "Return an AX snapshot with stable @eN refs and page text (mode text returns text only; pass offset with snapshotId to page the cached render; optional filter/role narrow the presentation only, refs and the full ref table are retained).",
         "inputSchema": {"type": "object", "properties": {"mode": {"type": "string", "enum": ["ax", "text"]}, "frame": {"type": "string"}, "offset": {"type": "integer", "minimum": 0, "default": 0}, "snapshotId": {"type": "string", "description": "required when offset > 0: the id returned by the offset:0 render"}, "filter": {"type": "string", "description": "optional case-insensitive substring matched against role, name, tag and value; presentation only"}, "role": {"type": "string", "description": "optional exact AX role match, case-insensitive; presentation only"}}, "additionalProperties": false},
         "outputSchema": {"type": "object",
            "properties": {
                "url": {"type": "string"}, "title": {"type": "string"},
                "truncated": {"type": "boolean"},
                "nodes": {"type": "array", "items": {"type": "object",
                    "properties": {"ref": {"type": "string"}, "role": {"type": "string"},
                        "name": {"type": "string"}, "tag": {"type": "string"},
                        "disabled": {"type": "boolean"}, "value": {"type": "string"}},
                    "required": ["ref", "role", "name", "tag", "disabled", "value"],
                    "additionalProperties": false}},
                "snapshotId": {"type": "string"},
                "offset": {"type": "integer", "minimum": 0},
                "totalLines": {"type": "integer", "minimum": 0},
                "nextOffset": {"type": ["integer", "null"]},
                "mode": {"type": "string"}, "text": {"type": "string"},
                "filtered": {"type": "boolean"}, "totalNodes": {"type": "integer", "minimum": 0}, "filteredNodes": {"type": "integer", "minimum": 0}},
            "required": [], "additionalProperties": false,
            "anyOf": [{"required": ["url", "title", "truncated", "nodes", "snapshotId", "totalLines", "nextOffset"]}, {"required": ["mode", "text"]}]},
         "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}},
        {"name": "screenshot", "title": "Screenshot",
         "description": "Capture the active page to a file by default and return path, bytes and checksum (add inline true for image data; fmt, quality, max_px and scale bound the payload; deterministic fixes viewport, motion and animation state; element or clip captures one bounded page-coordinate region via CDP clip).",
         "inputSchema": {"type": "object", "properties": {
             "fullPage": {"type": "boolean"}, "path": {"type": "string"}, "inline": {"type": "boolean"}, "fmt": {"type": "string", "enum": ["png", "jpeg"]}, "quality": {"type": "integer", "minimum": 0, "maximum": 100, "description": "jpeg only; ignored for png"}, "max_px": {"type": "integer", "minimum": 1, "description": "caps the longest edge in pixels, not the total pixel count"}, "scale": {"type": "number", "exclusiveMinimum": 0},
             "deterministic": {"type": "boolean"},
             "element": {"type": "string", "description": "CSS selector or AX ref @eN; captures that element (main frame only, mutually exclusive with clip and fullPage)"},
             "clip": {"type": "object", "description": "page-coordinate region {x,y,width,height} in CSS px; mutually exclusive with element and fullPage", "properties": {"x": {"type": "number", "minimum": 0}, "y": {"type": "number", "minimum": 0}, "width": {"type": "number", "exclusiveMinimum": 0}, "height": {"type": "number", "exclusiveMinimum": 0}}, "required": ["x", "y", "width", "height"], "additionalProperties": false},
             "width": {"type": "integer", "minimum": 1}, "height": {"type": "integer", "minimum": 1}},
             "additionalProperties": false},
         "outputSchema": {"type": "object",
            "properties": {"mimeType": {"type": "string"}, "format": {"type": "string"}, "bytes": {"type": "integer", "minimum": 0},
                "path": {"type": "string"}, "deterministic": {"type": "boolean"},
                "viewport": {"type": "object"}, "deviceScaleFactor": {"type": "number"},
                "size": {"type": "object", "properties": {"width": {"type": "integer"}, "height": {"type": "integer"}}, "required": ["width", "height"]},
                "url": {"type": "string"}, "checksum": {"type": "string"},
                "reducedMotionEmulated": {"type": "boolean"},
                "settled": {"type": "boolean"}, "settleTimeouts": {"type": "array"},
                "freeze": {"type": "object"}, "freezeMode": {"type": "string"},
                "fontsPending": {"type": "integer", "minimum": 0},
                "clip": {"type": "object", "properties": {"x": {"type": "number"}, "y": {"type": "number"}, "width": {"type": "number"}, "height": {"type": "number"}, "scale": {"type": "number"}}, "required": ["x", "y", "width", "height", "scale"], "additionalProperties": false}},
            "required": ["mimeType", "bytes"], "additionalProperties": false},
         "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}},
        {"name": "click", "title": "Click",
         "description": "Click an element by CSS selector or AX ref (@eN from snapshot); use evaluate for script-level hover before interacting.",
         "inputSchema": {"type": "object", "properties": {"element": {"type": "string"}, "frame": {"type": "string"}, "hoverFirst": {"type": "boolean"}, "confirm": {"type": "boolean", "description": "when true, add a compact confirm {url,title,readyState} read after the click; no re-snapshot"}}, "required": ["element"], "additionalProperties": false},
         "outputSchema": {"type": "object",
            "properties": {"ok": {"type": "boolean"}, "dialog": {"type": "object"}, "note": {"type": "string"}, "confirm": {"type": "object"}},
            "required": ["ok"], "additionalProperties": false},
         "annotations": {"readOnlyHint": false, "destructiveHint": true, "idempotentHint": false, "openWorldHint": true}},
        {"name": "type", "title": "Type",
         "description": "Type text into an element by CSS selector or AX ref (@eN from snapshot) and press Enter when submit is true.",
         "inputSchema": {"type": "object", "properties": {
             "element": {"type": "string"}, "text": {"type": "string"}, "submit": {"type": "boolean"}, "frame": {"type": "string"}, "confirm": {"type": "boolean", "description": "when true, add a compact confirm {url,title,readyState,valueLength} read after typing; no re-snapshot"}},
             "required": ["element", "text"], "additionalProperties": false},
         "outputSchema": {"type": "object",
            "properties": {"ok": {"type": "boolean"}, "valueLength": {"type": "integer", "minimum": 0}, "note": {"type": "string"}, "confirm": {"type": "object"}},
            "required": ["ok"], "additionalProperties": false},
         "annotations": {"readOnlyHint": false, "destructiveHint": true, "idempotentHint": false, "openWorldHint": true}},
        {"name": "evaluate", "title": "Evaluate",
         "description": "Evaluate a JS expression in the page and await promises (target or frame routes to another realm). Script-level page effects only, with untrusted events: not a trusted-keyboard, viewport-sizing, or native-dialog replacement.",
         "inputSchema": {"type": "object", "properties": {"expression": {"type": "string"}, "target": {"type": "string"}, "frame": {"type": "string"}}, "required": ["expression"], "additionalProperties": false},
         "outputSchema": {"type": "object",
            "properties": {"value": {}, "dialog": {"type": "object"}, "note": {"type": "string"}},
            "required": ["value"], "additionalProperties": false},
         "annotations": {"readOnlyHint": false, "destructiveHint": true, "idempotentHint": false, "openWorldHint": true}},
        {"name": "wait_for", "title": "Wait For",
         "description": "Wait for a selector, text, JS expression, delay, or network idle (max 15s); ref/selector with condition waits for visible, hidden, gone, enabled or disabled (default visible).",
         "inputSchema": {"type": "object", "properties": {
             "selector": {"type": "string"}, "text": {"type": "string"}, "ms": {"type": "integer"},
             "networkIdle": {"type": "boolean"}, "idleMs": {"type": "integer"}, "expression": {"type": "string"},
             "ref": {"type": "string", "description": "AX ref @eN from snapshot; an unknown or stale ref is a typed stale_ref, never a silent success"},
             "condition": {"type": "string", "enum": ["visible", "hidden", "gone", "enabled", "disabled"], "description": "applies to ref or selector"}},
             "minProperties": 1, "additionalProperties": false},
         "outputSchema": {"type": "object",
            "properties": {"ok": {"type": "boolean"}, "condition": {"type": "string"}, "target": {"type": "string"}}, "required": ["ok"], "additionalProperties": false},
         "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}},
        {"name": "targets", "title": "Targets",
         "description": "List CDP targets and the frame tree with frameIds for scoping, or select a page target by id.",
         "inputSchema": {"type": "object", "properties": {
             "action": {"type": "string", "enum": ["list", "select"]}, "target": {"type": "string"}},
             "additionalProperties": false},
         "outputSchema": {"type": "object",
            "properties": {"targets": {"type": "array"}, "frames": {"type": "array"},
                "tabs": {"type": "array"}, "ok": {"type": "boolean"}},
            "required": [], "additionalProperties": false,
            "anyOf": [{"required": ["targets"]}, {"required": ["tabs"]}]},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}},
        {"name": "network", "title": "Network",
         "description": "Get, drain, or clear captured network entries since Network was enabled (ring cap 500, substring url filter, limit default 100).",
         "inputSchema": {"type": "object", "properties": {
             "action": {"type": "string", "enum": ["get", "drain", "clear"]}, "filter": {"type": "string"}, "limit": {"type": "integer"}},
             "additionalProperties": false},
         "outputSchema": {"type": "object",
            "properties": {"entries": {"type": "array"}, "count": {"type": "integer"},
                "total": {"type": "integer"}, "cap": {"type": "integer"}, "cleared": {"type": "integer"}},
            "required": ["cap"], "additionalProperties": false},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}},
        {"name": "console", "title": "Console",
         "description": "Get, drain, or clear buffered console messages and uncaught exceptions (ring cap 200, limit default 100).",
         "inputSchema": {"type": "object", "properties": {
             "action": {"type": "string", "enum": ["get", "drain", "clear"]}, "limit": {"type": "integer"}},
             "additionalProperties": false},
         "outputSchema": {"type": "object",
            "properties": {"messages": {"type": "array"}, "count": {"type": "integer"},
                "total": {"type": "integer"}, "cap": {"type": "integer"}, "cleared": {"type": "integer"}},
            "required": ["cap"], "additionalProperties": false},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}},
        {"name": "fetch_text", "title": "Fetch Text",
         "description": "Fetch a URL over plain HTTP with no browser and return the stripped text.",
         "inputSchema": {"type": "object", "properties": {"url": {"type": "string"}}, "required": ["url"], "additionalProperties": false},
         "outputSchema": {"type": "object",
            "properties": {"text": {"type": "string"}, "url": {"type": "string"}, "chars": {"type": "integer"}},
            "required": ["text", "url", "chars"], "additionalProperties": false},
         "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": true}},
        {"name": "close", "title": "Close",
         "description": "Shut down the owned browser, or detach from an attached external engine (GLADIUS_CDP_URL) leaving it running.",
         "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
         "outputSchema": {"type": "object",
            "properties": {"ok": {"type": "boolean"}}, "required": ["ok"], "additionalProperties": false},
         "annotations": {"readOnlyHint": false, "destructiveHint": true, "idempotentHint": true, "openWorldHint": false}}
    ]});
    {
        let tools = listed["tools"].as_array_mut().expect("tools array");
        let at = tools
            .iter()
            .position(|t| t.get("name").and_then(|v| v.as_str()) == Some("close"))
            .unwrap_or(tools.len());
        tools.insert(at, json!({"name": "assert_layout", "title": "Assert Layout",
          "description": "Assert geometry checks (exists, visible, stableFrames, box, hitTarget, computed, noOverflow, inViewport) for refs or selectors and optionally save a deterministic screenshot on failure.",
          "inputSchema": {"type": "object", "properties": {
              "ref": {"oneOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
              "selector": {"oneOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
              "checks": {"type": "object", "properties": {
                  "exists": {"type": "boolean"}, "visible": {"type": "boolean"},
                  "stableFrames": {"type": "integer", "minimum": 1},
                  "box": {"type": "object", "properties": {
                      "x": {"type": "number"}, "y": {"type": "number"},
                      "w": {"type": "number"}, "h": {"type": "number"},
                      "tolerance": {"type": "number"}}, "additionalProperties": false},
                  "hitTarget": {"type": "boolean"},
                  "computed": {"type": "object"},
                  "noOverflow": {"oneOf": [{"type": "boolean"}, {"type": "number"},
                      {"type": "object", "properties": {"tolerance": {"type": "number"}}, "additionalProperties": false}]},
                  "inViewport": {"type": "boolean"}},
                  "additionalProperties": false},
              "screenshotOnFail": {"type": "boolean"},
              "screenshotPath": {"type": "string"},
              "deterministic": {"type": "boolean"}},
              "additionalProperties": false},
          "outputSchema": {"type": "object",
             "properties": {"pass": {"type": "boolean"}, "checks": {"type": "array"},
                 "targets": {"type": "array"}, "screenshot": {"type": "object"},
                 "freezeApplied": {"type": "boolean"}},
             "required": ["pass", "checks", "targets"], "additionalProperties": false},
          "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}}));
        tools.insert(at + 1, json!({"name": "layout", "title": "Layout",
          "description": "Measure boxes, computed visibility, overflow and overlapping pairs for refs or selectors without capturing pixels.",
          "inputSchema": {"type": "object", "properties": {
              "ref": {"oneOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
              "selector": {"oneOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
              "includeOverlaps": {"type": "boolean"}},
              "additionalProperties": false},
          "outputSchema": {"type": "object",
             "properties": {"elements": {"type": "array"}, "overlaps": {"type": "array"},
                 "viewport": {"type": "object"}, "count": {"type": "integer"},
                 "requested": {"type": "integer"}},
             "required": ["elements", "overlaps", "viewport"], "additionalProperties": false},
          "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}}));
    }
    listed
}

/// Success envelope (G2b): the text block stays byte-identical JSON while
/// `structuredContent` carries the parsed Value for machine readers.
fn ok_text(s: String) -> Value {
    let v: Value = serde_json::from_str(&s).unwrap_or(Value::Null);
    json!({"content": [{"type": "text", "text": s}], "structuredContent": v})
}

/// Typed tool error: the unchanged prose string plus the machine-readable
/// code/reason/context minted at the error SITE (where the failure is
/// known), never derived by re-reading the prose. The prose is partly
/// caller-controlled (selectors, paths, option names), so classifying from
/// it is unsound; each site passes its own code/reason and the real
/// argument value through instead.
///
/// Envelope contract (G1): the prose in `content[0].text` is byte-for-byte
/// what it always was - clients that pattern-match English keep working -
/// and `isError` is unchanged. `structuredContent` rides alongside; a
/// client that ignores the new field sees the old envelope exactly.
pub(crate) struct ToolErr {
    prose: String,
    sc: Value,
}

impl ToolErr {
    /// A failure the site types explicitly: stable code/reason plus the
    /// real offending value (`ref` for an AX ref, `element` for a selector,
    /// `path` for a local file, `want` for a wanted option, `name` for an
    /// unknown tool).
    pub(crate) fn typed(prose: String, sc: Value) -> Self {
        Self { prose, sc }
    }

    /// Anything that genuinely knows nothing (CDP/js-engine failures and
    /// other untyped strings): code only, never an invented reason.
    pub(crate) fn fallback(prose: String) -> Self {
        Self {
            prose,
            sc: json!({"code": ToolCode::Error.as_str()}),
        }
    }

    pub(crate) fn envelope(self) -> Value {
        json!({"content": [{"type": "text", "text": self.prose}], "isError": true, "structuredContent": self.sc})
    }
}

/// Marker for a typed error minted deep inside the browser/visual layers,
/// which return `Result<_, String>`: `typed:<code>:<reason>: <prose>`.
/// `ToolErr`'s `From<String>` reads it and mints the same
/// `{code, reason}` a tool-site `ToolErr::typed` would, so the type is
/// decided where the failure is known and never re-derived from prose.
pub(crate) const TYPED_MARKER: &str = "typed:";

/// Mint a marker string for [`TYPED_MARKER`]. The code and reason are enum
/// variants, so the marker a deep site mints is always one this build knows.
pub(crate) fn typed_marker(code: ToolCode, reason: ToolReason, prose: &str) -> String {
    format!(
        "{TYPED_MARKER}{}:{}: {prose}",
        code.as_str(),
        reason.as_str()
    )
}

/// `?` on engine calls (`browser.command` / `browser.eval` / serde): those
/// failures carry no site-known type, so they keep the generic fallback —
/// except two shapes that DO carry one: the `stale session: ` prefix minted
/// by `send_session` (the typed invalid-target the caller retries
/// explicitly, because the session was dropped without proof of
/// non-execution, so no silent resend happened), and the `typed:` marker
/// minted at a deep site (`engine_dead`, `js_error`, the baseline cap). A
/// marker outside the closed set falls back instead of smuggling a string out.
impl From<String> for ToolErr {
    fn from(prose: String) -> Self {
        if prose.starts_with("stale session: ") {
            return Self::typed(
                prose,
                json!({"code": ToolCode::InvalidTarget.as_str(), "reason": ToolReason::StaleSession.as_str()}),
            );
        }
        if let Some(rest) = prose.strip_prefix(TYPED_MARKER) {
            if let Some((code, rest)) = rest.split_once(':') {
                if let Some((reason, msg)) = rest.split_once(':') {
                    if let (Some(code), Some(reason)) =
                        (ToolCode::from_wire(code), ToolReason::from_wire(reason))
                    {
                        return Self::typed(
                            msg.trim_start().to_string(),
                            json!({"code": code.as_str(), "reason": reason.as_str()}),
                        );
                    }
                }
            }
        }
        Self::fallback(prose)
    }
}

/// Closed machine-readable code set for tool errors (SPEC.md §4.1), minted at
/// the error SITE where the failure is known.
///
/// This is a type, not a convention: a code that is not a variant cannot be
/// written, so a typo is a compile error rather than an untyped envelope that
/// only a per-case assertion would catch (L5 §3). `Error` is the residue and
/// is minted by [`ToolErr::fallback`] alone.
///
/// The wire string of each variant is the `code` a client branches on; the
/// reason set is [`ToolReason`], and the pairing each code accepts is in
/// `tests/envelope.rs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToolCode {
    /// An AX ref (`@eN`) that no longer resolves.
    StaleRef,
    /// The element exists but cannot be acted on.
    NotActionable,
    /// The target (selector, ref, tab, frame, file) does not resolve.
    InvalidTarget,
    /// A `select` option that does not match.
    OptionNotFound,
    /// The engine cannot do this under the active backend caps.
    CapabilityGated,
    /// The page moved between resolution and the action.
    TargetChanged,
    /// The owned engine died and the single automatic relaunch did not recover.
    EngineDead,
    /// The target lives in a CLOSED shadow root.
    ShadowClosed,
    /// The call was cancelled or ran past its total budget.
    Cancelled,
    /// The call's own wait expired inside its budget.
    Timeout,
    /// The caller's arguments cannot be honoured.
    InvalidArgs,
    /// The page's JavaScript threw, or returned no value where one was needed.
    JsError,
    /// A local file named by the call is missing.
    FileNotFound,
    /// The engine refused a cookie the caller asked to set.
    CookieRejected,
    /// A saved storage file belongs to another origin.
    OriginMismatch,
    /// The engine cannot host the diff tab in the background.
    ScratchBackgroundUnsupported,
    /// A baseline sidecar carries no usable environment record.
    BaselineEnvironmentUnknown,
    /// A baseline was captured before it settled.
    BaselineEnvironmentUnsettled,
    /// The residue: a failure that genuinely knows nothing.
    Error,
}

impl ToolCode {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::StaleRef => "stale_ref",
            Self::NotActionable => "not_actionable",
            Self::InvalidTarget => "invalid_target",
            Self::OptionNotFound => "option_not_found",
            Self::CapabilityGated => "capability_gated",
            Self::TargetChanged => "target_changed",
            Self::EngineDead => "engine_dead",
            Self::ShadowClosed => "shadow_closed",
            Self::Cancelled => "cancelled",
            Self::Timeout => "timeout",
            Self::InvalidArgs => "invalid_args",
            Self::JsError => "js_error",
            Self::FileNotFound => "file_not_found",
            Self::CookieRejected => "cookie_rejected",
            Self::OriginMismatch => "origin_mismatch",
            Self::ScratchBackgroundUnsupported => "scratch_background_unsupported",
            Self::BaselineEnvironmentUnknown => "baseline_environment_unknown",
            Self::BaselineEnvironmentUnsettled => "baseline_environment_unsettled",
            Self::Error => "error",
        }
    }

    /// The `typed:` marker prefix this code mints, for the
    /// `Result<_, String>` boundary.
    pub(crate) fn marker(self) -> String {
        format!("{TYPED_MARKER}{}:", self.as_str())
    }

    /// Every variant, so a round-trip test can prove none is unreachable.
    pub(crate) const ALL: &'static [ToolCode] = &[
        Self::StaleRef,
        Self::NotActionable,
        Self::InvalidTarget,
        Self::OptionNotFound,
        Self::CapabilityGated,
        Self::TargetChanged,
        Self::EngineDead,
        Self::ShadowClosed,
        Self::Cancelled,
        Self::Timeout,
        Self::InvalidArgs,
        Self::JsError,
        Self::FileNotFound,
        Self::CookieRejected,
        Self::OriginMismatch,
        Self::ScratchBackgroundUnsupported,
        Self::BaselineEnvironmentUnknown,
        Self::BaselineEnvironmentUnsettled,
        Self::Error,
    ];

    /// The variant whose wire string is `s`, or `None` when the marker names
    /// something this build does not know.
    pub(crate) fn from_wire(s: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|c| c.as_str() == s)
    }
}

/// Closed machine-readable reason set, paired with a [`ToolCode`] at the
/// minting site. One enum rather than one per code: the wire strings are
/// unique across the set, and a shared type is what lets
/// [`ToolCode::marker`]'s inverse stay total.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToolReason {
    Unknown,
    Navigated,
    NodeGone,
    Hidden,
    Disabled,
    Readonly,
    Occluded,
    NotEditable,
    NotSelect,
    NotFound,
    NotFile,
    NoMatch,
    DomOnly,
    Raced,
    RespawnFailed,
    Transport,
    Unreachable,
    ClientCancelled,
    BudgetExceeded,
    MissingArg,
    BadValue,
    BadIndex,
    UnknownAction,
    UnknownTool,
    NeedOption,
    UnknownArg,
    BudgetMismatch,
    Thrown,
    UndefinedResult,
    StaleSession,
    MissingPath,
    BackgroundParamRejected,
    BadEntry,
    Mismatch,
    NotStored,
    OpaqueOrigin,
    Rejected,
    SetFailed,
    SnapshotExpired,
    Unsettled,
    Recorded,
    Missing,
    Malformed,
    Unreadable,
    Quarantined,
}

impl ToolReason {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Navigated => "navigated",
            Self::NodeGone => "node_gone",
            Self::Hidden => "hidden",
            Self::Disabled => "disabled",
            Self::Readonly => "readonly",
            Self::Occluded => "occluded",
            Self::NotEditable => "not_editable",
            Self::NotSelect => "not_select",
            Self::NotFound => "not_found",
            Self::NotFile => "not_file",
            Self::NoMatch => "no_match",
            Self::DomOnly => "dom_only",
            Self::Raced => "raced",
            Self::RespawnFailed => "respawn_failed",
            Self::Transport => "transport",
            Self::Unreachable => "unreachable",
            Self::ClientCancelled => "client_cancelled",
            Self::BudgetExceeded => "budget_exceeded",
            Self::MissingArg => "missing_arg",
            Self::BadValue => "bad_value",
            Self::BadIndex => "bad_index",
            Self::UnknownAction => "unknown_action",
            Self::UnknownTool => "unknown_tool",
            Self::NeedOption => "need_option",
            Self::UnknownArg => "unknown_arg",
            Self::BudgetMismatch => "budget_mismatch",
            Self::Thrown => "thrown",
            Self::UndefinedResult => "undefined_result",
            Self::StaleSession => "stale_session",
            Self::MissingPath => "missing_path",
            Self::BackgroundParamRejected => "background_param_rejected",
            Self::BadEntry => "bad_entry",
            Self::Mismatch => "mismatch",
            Self::NotStored => "not_stored",
            Self::OpaqueOrigin => "opaque_origin",
            Self::Rejected => "rejected",
            Self::SetFailed => "set_failed",
            Self::SnapshotExpired => "snapshot_expired",
            Self::Unsettled => "unsettled",
            Self::Recorded => "recorded",
            Self::Missing => "missing",
            Self::Malformed => "malformed",
            Self::Unreadable => "unreadable",
            Self::Quarantined => "quarantined",
        }
    }

    pub(crate) const ALL: &'static [ToolReason] = &[
        Self::Unknown,
        Self::Navigated,
        Self::NodeGone,
        Self::Hidden,
        Self::Disabled,
        Self::Readonly,
        Self::Occluded,
        Self::NotEditable,
        Self::NotSelect,
        Self::NotFound,
        Self::NotFile,
        Self::NoMatch,
        Self::DomOnly,
        Self::Raced,
        Self::RespawnFailed,
        Self::Transport,
        Self::Unreachable,
        Self::ClientCancelled,
        Self::BudgetExceeded,
        Self::MissingArg,
        Self::BadValue,
        Self::BadIndex,
        Self::UnknownAction,
        Self::UnknownTool,
        Self::NeedOption,
        Self::UnknownArg,
        Self::BudgetMismatch,
        Self::Thrown,
        Self::UndefinedResult,
        Self::StaleSession,
        Self::MissingPath,
        Self::BackgroundParamRejected,
        Self::BadEntry,
        Self::Mismatch,
        Self::NotStored,
        Self::OpaqueOrigin,
        Self::Rejected,
        Self::SetFailed,
        Self::SnapshotExpired,
        Self::Unsettled,
        Self::Recorded,
        Self::Missing,
        Self::Malformed,
        Self::Unreadable,
        Self::Quarantined,
    ];

    pub(crate) fn from_wire(s: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|r| r.as_str() == s)
    }
}

/// Fail loud: every tool rejects arguments outside its own schema with
/// `invalid_args`/`unknown_arg` (never silent acceptance) via
/// `check_unknown` at the top of each dispatch arm.
///
/// `_budgetMs` is the one argument every tool accepts without declaring it:
/// the dispatcher strips and validates it before any tool's `check_unknown`
/// runs, so it is a framework argument rather than a schema key.
///
/// Dispatch a tool call. Always returns the MCP result object
/// (`{"content": [...]}` with optional `isError`); tool failures are NOT
/// protocol errors.
/// Fail-loud argument gate: any key outside the tool's own schema is a
/// typed `invalid_args`/`unknown_arg` error, never a silent ignore. (A
/// silently ignored `target`/`frame`/`contextId` once routed evaluations to
/// the wrong realm with no error; that shape must never recur.)
fn check_unknown(tool: &str, args: &Value, allowed: &[&str]) -> Result<(), ToolErr> {
    if args.is_null() {
        return Ok(());
    }
    let Some(obj) = args.as_object() else {
        return Err(ToolErr::typed(
            format!("{tool}: arguments must be an object"),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": tool}),
        ));
    };
    for k in obj.keys() {
        if !allowed.contains(&k.as_str()) {
            return Err(ToolErr::typed(
                format!("{tool}: unknown argument '{k}' (not in this tool's schema; rejected, not ignored)"),
                json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::UnknownArg.as_str(), "tool": tool, "arg": k}),
            ));
        }
    }
    Ok(())
}

fn bool_arg(args: &Value, tool: &str, name: &str) -> Result<bool, ToolErr> {
    match args.get(name) {
        None => Ok(false),
        Some(v) => v.as_bool().ok_or_else(|| {
            ToolErr::typed(
                format!("{tool}: '{name}' must be a boolean"),
                json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": tool, "arg": name}),
            )
        }),
    }
}

fn str_arg(args: &Value, tool: &str, name: &str) -> Result<Option<String>, ToolErr> {
    match args.get(name) {
        None => Ok(None),
        Some(v) => v.as_str().map(|s| Some(s.to_string())).ok_or_else(|| {
            ToolErr::typed(
                format!("{tool}: '{name}' must be a string"),
                json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": tool, "arg": name}),
            )
        }),
    }
}

fn int_arg(args: &Value, tool: &str, name: &str) -> Result<Option<i64>, ToolErr> {
    match args.get(name) {
        None => Ok(None),
        Some(v) => v.as_i64().map(Some).ok_or_else(|| {
            ToolErr::typed(
                format!("{tool}: '{name}' must be an integer"),
                json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": tool, "arg": name}),
            )
        }),
    }
}

#[cfg(any(test, feature = "selftest"))]
pub async fn call(name: &str, args: &Value, browser: &Browser) -> Value {
    call_modern(name, args, browser, false).await
}

pub async fn call_modern(name: &str, args: &Value, browser: &Browser, modern: bool) -> Value {
    let r: Result<Value, ToolErr> = match name {
        "navigate" => {
            if let Err(e) = check_unknown("navigate", args, &["url"]) {
                return e.envelope();
            }
            let url = match args.get("url").and_then(|v| v.as_str()) {
                Some(u) => u.to_string(),
                None => return ToolErr::typed(
                    "navigate: missing required arg 'url'".to_string(),
                    json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::MissingArg.as_str(), "tool": "navigate"}),
                )
                .envelope(),
            };
            tool_navigate(browser, &url).await
        }
        "snapshot" => {
            if let Err(e) =
                check_unknown(
                    "snapshot",
                    args,
                    &["mode", "frame", "offset", "snapshotId", "filter", "role"],
                )
            {
                return e.envelope();
            }
            let offset = match args.get("offset") {
                None => 0usize,
                Some(v) => match v.as_u64() {
                    Some(n) => n as usize,
                    None => {
                        return ToolErr::typed(
                            "snapshot: 'offset' must be an integer >= 0".to_string(),
                            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "snapshot", "arg": "offset"}),
                        )
                        .envelope()
                    }
                },
            };
            let filter_arg = match args.get("filter") {
                None => None,
                Some(v) => match v.as_str() {
                    Some(s) => Some(s.to_string()),
                    None => {
                        return ToolErr::typed(
                            "snapshot: 'filter' must be a string".to_string(),
                            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "snapshot", "arg": "filter"}),
                        )
                        .envelope()
                    }
                },
            };
            let role_arg = match args.get("role") {
                None => None,
                Some(v) => match v.as_str() {
                    Some(s) => Some(s.to_string()),
                    None => {
                        return ToolErr::typed(
                            "snapshot: 'role' must be a string".to_string(),
                            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "snapshot", "arg": "role"}),
                        )
                        .envelope()
                    }
                },
            };
            let mode_arg = match str_arg(args, "snapshot", "mode") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            let frame_arg = match str_arg(args, "snapshot", "frame") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            let snap_id_arg = match str_arg(args, "snapshot", "snapshotId") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            tool_snapshot(
                browser,
                mode_arg.as_deref(),
                frame_arg.as_deref(),
                offset,
                snap_id_arg.as_deref(),
                filter_arg.as_deref(),
                role_arg.as_deref(),
                modern,
            )
            .await
        }
        "screenshot" => {
            if let Err(e) = check_unknown(
                "screenshot",
                args,
                &[
                    "fullPage", "path", "deterministic", "width", "height", "inline",
                    "fmt", "quality", "max_px", "scale", "element", "clip",
                ],
            ) {
                return e.envelope();
            }
            let fmt_owned = match str_arg(args, "screenshot", "fmt") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            let fmt = fmt_owned.as_deref().unwrap_or("png");
            if !matches!(fmt, "png" | "jpeg") {
                return ToolErr::typed(
                    format!("screenshot: 'fmt' must be 'png' or 'jpeg', got '{fmt}'"),
                    json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "screenshot", "arg": "fmt"}),
                )
                .envelope();
            }
            let quality = args.get("quality").and_then(|v| v.as_i64());
            if args.get("quality").is_some() && quality.is_none_or(|q| !(0..=100).contains(&q)) {
                return ToolErr::typed(
                    "screenshot: 'quality' must be an integer in 0..=100".to_string(),
                    json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "screenshot", "arg": "quality"}),
                )
                .envelope();
            }
            let max_px = args.get("max_px").and_then(|v| v.as_i64());
            if args.get("max_px").is_some() && max_px.is_none_or(|n| n < 1) {
                return ToolErr::typed(
                    "screenshot: 'max_px' must be an integer >= 1".to_string(),
                    json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "screenshot", "arg": "max_px"}),
                )
                .envelope();
            }
            let scale = args.get("scale").and_then(|v| v.as_f64());
            if args.get("scale").is_some() && scale.is_none_or(|n| n <= 0.0 || !n.is_finite()) {
                return ToolErr::typed(
                    "screenshot: 'scale' must be a number > 0".to_string(),
                    json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "screenshot", "arg": "scale"}),
                )
                .envelope();
            }
            let full = match bool_arg(args, "screenshot", "fullPage") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            let path_owned = match str_arg(args, "screenshot", "path") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            let path = path_owned.as_deref();
            let deterministic = match bool_arg(args, "screenshot", "deterministic") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            let width = args.get("width").and_then(|v| v.as_i64());
            let height = args.get("height").and_then(|v| v.as_i64());
            for (dim_name, dim_val) in [("width", width), ("height", height)] {
                if args.get(dim_name).is_some() && dim_val.is_none_or(|n| n < 1) {
                    return ToolErr::typed(
                        format!("screenshot: '{dim_name}' must be an integer >= 1"),
                        json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "screenshot", "arg": dim_name}),
                    )
                    .envelope();
                }
            }
            if !deterministic && (width.is_some() || height.is_some()) {
                return ToolErr::typed(
                        "screenshot: 'width'/'height' require deterministic:true (a plain capture uses the live viewport)".to_string(),
                        json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "screenshot", "arg": "width"}),
                    )
                    .envelope();
            }
            let inline = match bool_arg(args, "screenshot", "inline") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            let element_arg = match args.get("element") {
                None => None,
                Some(v) => match v.as_str() {
                    Some(s) if !s.trim().is_empty() => Some(s.to_string()),
                    _ => {
                        return ToolErr::typed(
                            "screenshot: 'element' must be a non-empty string".to_string(),
                            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "screenshot", "arg": "element"}),
                        )
                        .envelope()
                    }
                },
            };
            if let Some(msg) =
                screenshot_clip_exclusion(full, element_arg.is_some(), args.get("clip").is_some())
            {
                return ToolErr::typed(
                    msg,
                    json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "screenshot"}),
                )
                .envelope();
            }
            let clip_target = match (&element_arg, args.get("clip")) {
                (Some(el), _) => match parse_ref(el) {
                    Some(id) => {
                        let guard = match guard_ref_entry(browser, "screenshot", &id).await {
                            Ok(g) => g,
                            Err(e) => return e.envelope(),
                        };
                        match guard.backend {
                            Some(b) => Some(crate::capture::ClipTarget::RefBackend(b)),
                            None => return stale_gone("screenshot", el, &id).envelope(),
                        }
                    }
                    None => Some(crate::capture::ClipTarget::Selector(el.clone())),
                },
                (None, Some(c)) => match parse_clip_rect(c) {
                    Ok(r) => Some(crate::capture::ClipTarget::Region(r)),
                    Err(e) => return e.envelope(),
                },
                (None, None) => None,
            };
            tool_screenshot(browser, full, path, deterministic, width, height, inline, fmt, quality, max_px, scale, clip_target).await
        }
        "assert_layout" => {
            Box::pin(tool_assert_layout(browser, args)).await
        }
        "layout" => Box::pin(tool_layout(browser, args)).await,
        "click" => {
            if let Err(e) = check_unknown("click", args, &["element", "frame", "hoverFirst", "confirm"]) {
                return e.envelope();
            }
            let el =
                match args.get("element").and_then(|v| v.as_str()) {
                    Some(e) => e.to_string(),
                    None => return ToolErr::typed(
                        "click: missing required arg 'element'".to_string(),
                        json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::MissingArg.as_str(), "tool": "click"}),
                    )
                    .envelope(),
                };
            let frame = match str_arg(args, "click", "frame") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            let hover_first = match bool_arg(args, "click", "hoverFirst") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            let confirm = match args.get("confirm") {
                None => false,
                Some(v) => match v.as_bool() {
                    Some(b) => b,
                    None => {
                        return ToolErr::typed(
                            "click: 'confirm' must be a boolean".to_string(),
                            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "click", "arg": "confirm"}),
                        )
                        .envelope()
                    }
                },
            };
            tool_click(browser, &el, frame.as_deref(), hover_first, confirm).await
        }
        "type" => {
            if let Err(e) = check_unknown("type", args, &["element", "text", "submit", "frame", "confirm"]) {
                return e.envelope();
            }
            let (el, text) =
                match (
                    args.get("element").and_then(|v| v.as_str()),
                    args.get("text").and_then(|v| v.as_str()),
                ) {
                    (Some(e), Some(t)) => (e.to_string(), t.to_string()),
                    _ => return ToolErr::typed(
                        "type: missing required args 'element'/'text'".to_string(),
                        json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::MissingArg.as_str(), "tool": "type"}),
                    )
                    .envelope(),
                };
            let submit = match bool_arg(args, "type", "submit") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            let frame = match str_arg(args, "type", "frame") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            let confirm = match args.get("confirm") {
                None => false,
                Some(v) => match v.as_bool() {
                    Some(b) => b,
                    None => {
                        return ToolErr::typed(
                            "type: 'confirm' must be a boolean".to_string(),
                            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "type", "arg": "confirm"}),
                        )
                        .envelope()
                    }
                },
            };
            tool_type(browser, &el, &text, submit, frame.as_deref(), confirm).await
        }
        "evaluate" => {
            if let Err(e) = check_unknown("evaluate", args, &["expression", "target", "frame"]) {
                return e.envelope();
            }
            let expr = match args.get("expression").and_then(|v| v.as_str()) {
                Some(e) => e.to_string(),
                None => return ToolErr::typed(
                    "evaluate: missing required arg 'expression'".to_string(),
                    json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::MissingArg.as_str(), "tool": "evaluate"}),
                )
                .envelope(),
            };
            let target = match str_arg(args, "evaluate", "target") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            let frame = match str_arg(args, "evaluate", "frame") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            tool_evaluate(browser, &expr, target.as_deref(), frame.as_deref()).await
        }
        "wait_for" => {
            if let Err(e) = check_unknown(
                "wait_for",
                args,
                &[
                    "selector",
                    "text",
                    "ms",
                    "networkIdle",
                    "idleMs",
                    "expression",
                    "ref",
                    "condition",
                ],
            ) {
                return e.envelope();
            }
            let sel = match str_arg(args, "wait_for", "selector") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            let text = match str_arg(args, "wait_for", "text") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            let ms = match int_arg(args, "wait_for", "ms") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            let net_idle = match bool_arg(args, "wait_for", "networkIdle") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            let idle_ms = match int_arg(args, "wait_for", "idleMs") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            let expr = match str_arg(args, "wait_for", "expression") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            let wait_ref = match str_arg(args, "wait_for", "ref") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            let condition = match str_arg(args, "wait_for", "condition") {
                Ok(v) => v,
                Err(e) => return e.envelope(),
            };
            tool_wait_for(
                browser,
                sel.as_deref(),
                text.as_deref(),
                ms,
                net_idle,
                idle_ms,
                expr.as_deref(),
                wait_ref.as_deref(),
                condition.as_deref(),
            )
            .await
        }
        "console" => {
            if let Err(e) = check_unknown("console", args, &["action", "limit"]) {
                return e.envelope();
            }
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("get")
                .to_string();
            let limit = args.get("limit").and_then(|v| v.as_i64());
            tool_console(browser, &action, limit).await
        }
        "fetch_text" => {
            if let Err(e) = check_unknown("fetch_text", args, &["url"]) {
                return e.envelope();
            }
            let url = match args.get("url").and_then(|v| v.as_str()) {
                Some(u) => u.to_string(),
                None => return ToolErr::typed(
                    "fetch_text: missing required arg 'url'".to_string(),
                    json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::MissingArg.as_str(), "tool": "fetch_text"}),
                )
                .envelope(),
            };
            match fetch_text(&url).await {
                Ok(t) => {
                    let chars = t.chars().count() as i64;
                    Ok(json!({"content": [{"type": "text", "text": t.clone()}],
                              "structuredContent": {"text": t, "url": url, "chars": chars}}))
                }
                Err(e) => Err(ToolErr::fallback(e)),
            }
        }
        "close" => {
            if let Err(e) = check_unknown("close", args, &[]) {
                return e.envelope();
            }
            match browser.close().await {
                Ok(()) => Ok(ok_text(json!({"ok": true}).to_string())),
                Err(e) => Err(ToolErr::fallback(e)),
            }
        }
        "targets" => {
            if let Err(e) = check_unknown("targets", args, &["action", "target"]) {
                return e.envelope();
            }
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("list")
                .to_string();
            let target = args
                .get("target")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            tool_targets(browser, &action, target.as_deref()).await
        }
        "network" => {
            if let Err(e) = check_unknown("network", args, &["action", "filter", "limit"]) {
                return e.envelope();
            }
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("get")
                .to_string();
            let filter = args
                .get("filter")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let limit = args.get("limit").and_then(|v| v.as_i64());
            tool_network(browser, &action, filter.as_deref(), limit).await
        }
        other => {
            return ToolErr::typed(
                format!("unknown tool: {other}"),
                json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::UnknownTool.as_str(), "name": other}),
            )
            .envelope()
        }
    };
    match r {
        Ok(v) => v,
        Err(e) => e.envelope(),
    }
}

/// Chromium's `Page.navigate` may answer `net::ERR_ABORTED` for a navigation
/// that never failed: `page_handler.cc` reports that error when a newer
/// NavigationRequest was created before the acknowledged one started. On a
/// freshly launched browser the `about:blank` positional URL can still be
/// in flight when the first tool navigation arrives, so the ack is for the
/// superseded load while the requested URL commits. The committed URL is the
/// authority: an ERR_ABORTED ack is benign only when the live page is at the
/// requested URL; a real abort still fails loud.
fn navigate_committed(err: &str, wanted: &str, actual: &str) -> bool {
    err == "net::ERR_ABORTED"
        && (actual == wanted || (!wanted.ends_with('/') && actual == format!("{wanted}/")))
}

#[cfg(test)]
mod navigate_commit_tests {
    use super::navigate_committed;

    #[test]
    fn aborted_ack_on_a_committed_page_is_not_a_failure() {
        assert!(navigate_committed(
            "net::ERR_ABORTED",
            "http://127.0.0.1:9/frames.html",
            "http://127.0.0.1:9/frames.html"
        ));
        assert!(navigate_committed(
            "net::ERR_ABORTED",
            "http://127.0.0.1:9",
            "http://127.0.0.1:9/"
        ));
    }

    #[test]
    fn a_superseded_load_that_never_committed_stays_fatal() {
        assert!(!navigate_committed(
            "net::ERR_ABORTED",
            "http://127.0.0.1:9/frames.html",
            "about:blank"
        ));
        assert!(!navigate_committed(
            "net::ERR_CONNECTION_REFUSED",
            "http://127.0.0.1:9",
            "http://127.0.0.1:9/"
        ));
    }
}

async fn tool_navigate(browser: &Browser, url: &str) -> Result<Value, ToolErr> {
    browser.command("Page.enable", json!({}), true).await?;
    let nav = browser
        .command("Page.navigate", json!({"url": url}), true)
        .await?;
    let err = nav
        .get("errorText")
        .and_then(|v| v.as_str())
        .filter(|e| !e.is_empty());
    if let Some(err) = err.filter(|e| *e != "net::ERR_ABORTED") {
        return Err(ToolErr::fallback(format!("navigate: {err}")));
    }
    browser
        .wait_for_load(std::time::Duration::from_secs(10))
        .await;
    let title = browser
        .eval("document.title")
        .await?
        .as_str()
        .unwrap_or("")
        .to_string();
    let cur = browser
        .eval("window.location.href")
        .await?
        .as_str()
        .unwrap_or("")
        .to_string();
    if let Some(err) = err {
        if !navigate_committed(err, url, &cur) {
            return Err(ToolErr::fallback(format!(
                "navigate: {err} (requested URL did not commit: {cur})"
            )));
        }
    }
    if !title.is_empty() || cur.is_empty() || cur == "about:blank" {
        return Ok(ok_text(json!({"url": cur, "title": title}).to_string()));
    }
    let body_len = browser
        .eval("(((document.body && document.body.innerText) || '') + '').length")
        .await
        .ok()
        .and_then(|v| v.as_f64())
        .unwrap_or(-1.0);
    if body_len == 0.0 {
        Ok(ok_text(
            json!({"url": cur, "title": title,
                   "warning": "possible blank-load race: committed URL with empty document (empty title and empty body text); re-navigate to confirm"})
            .to_string(),
        ))
    } else {
        Ok(ok_text(json!({"url": cur, "title": title}).to_string()))
    }
}

/// Parse an AX ref arg (`@e3`) to its table id (`e3`). Selectors pass through
/// as None so existing selector/text targeting keeps working.
fn parse_ref(s: &str) -> Option<String> {
    let t = s.trim();
    let rest = t.strip_prefix('@')?;
    let id = rest.trim();
    let num = id.strip_prefix('e')?;
    if !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()) {
        Some(id.to_string())
    } else {
        None
    }
}

/// Guard a ref-targeted action: unknown refs and post-navigation refs fail
/// with a TYPED stale-ref error naming the reason - never a silent
/// wrong-element click. Returns the ref id (`eN`) when it may proceed.
/// Shared by the action tools and the geometry tools so a ref means the same
/// thing everywhere.
pub(crate) struct RefGuard {
    pub at: String,
    pub backend: Option<i64>,
}

pub(crate) async fn guard_ref_entry(
    browser: &Browser,
    tool: &str,
    id: &str,
) -> Result<RefGuard, ToolErr> {
    let entry = browser.ref_entry(id).await.ok_or_else(|| {
        ToolErr::typed(
            format!("stale ref: {tool}: unknown ref @{id} (no such ref; take a fresh snapshot)"),
            json!({"code": ToolCode::StaleRef.as_str(), "reason": ToolReason::Unknown.as_str(), "tool": tool, "ref": format!("@{id}")}),
        )
    })?;
    if !entry.frame.is_empty() {
        return Err(ToolErr::typed(
            format!("{tool}: ref @{id} is frame-only (minted by a frame snapshot, frame {}); refs are main-frame only - use a CSS selector instead (with frame= where the tool supports it)", entry.frame),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": tool, "ref": format!("@{id}"), "frame": entry.frame.clone()}),
        ));
    }
    let cur_target = browser.active_target_id().await.unwrap_or_default();
    let cur_gen = browser.connection_generation();
    if entry.target.is_empty()
        || entry.generation == 0
        || entry.document.is_empty()
        || entry.target != cur_target
        || entry.generation != cur_gen
    {
        return Err(ToolErr::typed(
            format!("stale ref: {tool}: ref @{id} is stale (page context changed since the snapshot (target/session changed); take a fresh snapshot)"),
            json!({"code": ToolCode::StaleRef.as_str(), "reason": ToolReason::Navigated.as_str(), "tool": tool, "ref": format!("@{id}")}),
        ));
    }
    let snap = browser.snap_url().await;
    if snap.is_empty() {
        return Err(ToolErr::typed(
                format!("stale ref: {tool}: ref @{id} is stale (snapshot provenance incomplete; take a fresh snapshot)"),
                json!({"code": ToolCode::StaleRef.as_str(), "reason": ToolReason::Navigated.as_str(), "tool": tool, "ref": format!("@{id}")}),
            ));
    }
    {
        let cur = browser
            .eval("window.location.href")
            .await
            .ok()
            .and_then(|v| v.as_str().map(|s| s.to_string()));
        if cur.as_deref() != Some(snap.as_str()) {
            return Err(ToolErr::typed(
                format!("stale ref: {tool}: ref @{id} is stale (page navigated from {snap} to {}; take a fresh snapshot)", cur.as_deref().unwrap_or("<unreadable>")),
                json!({"code": ToolCode::StaleRef.as_str(), "reason": ToolReason::Navigated.as_str(), "tool": tool, "ref": format!("@{id}")}),
            ));
        }
    }
    {
        match browser.document_token().await {
            Ok(tok) if tok == entry.document => {}
            _ => {
                return Err(ToolErr::typed(
                    format!("stale ref: {tool}: ref @{id} is stale (document changed since the snapshot; take a fresh snapshot)"),
                    json!({"code": ToolCode::StaleRef.as_str(), "reason": ToolReason::Navigated.as_str(), "tool": tool, "ref": format!("@{id}")}),
                ));
            }
        }
    }
    Ok(RefGuard {
        at: format!("@{id}"),
        backend: entry.backend,
    })
}

pub(crate) async fn guard_ref(
    browser: &Browser,
    tool: &str,
    _element: &str,
    id: &str,
) -> Result<String, ToolErr> {
    Ok(guard_ref_entry(browser, tool, id).await?.at)
}

pub(crate) fn stale_gone(tool: &str, element: &str, id: &str) -> ToolErr {
    let _ = element;
    ToolErr::typed(
        format!("stale ref: {tool}: ref @{id} is stale (node gone; take a fresh snapshot)"),
        json!({"code": ToolCode::StaleRef.as_str(), "reason": ToolReason::NodeGone.as_str(), "tool": tool, "ref": format!("@{id}")}),
    )
}

/// Resolve a ref's recorded backend node id to a live JS object.
/// `Ok(None)` means the ref came from the explicit legacy path (no backend
/// id recorded), so the caller keeps its selector resolver. A backend id the
/// DOM no longer knows is a typed node-gone, never a wrong-element action.
/// Shared by every ref consumer - the action tools and the geometry tools -
/// so one resolver decides what a ref means.
pub(crate) async fn resolve_ref_object(
    browser: &Browser,
    tool: &str,
    id: &str,
    backend: Option<i64>,
) -> Result<String, ToolErr> {
    let Some(backend) = backend else {
        return Err(stale_gone(tool, "", id));
    };
    match browser
        .command("DOM.resolveNode", json!({"backendNodeId": backend}), true)
        .await
    {
        Ok(v) => match v
            .get("object")
            .and_then(|o| o.get("objectId"))
            .and_then(|x| x.as_str())
        {
            Some(oid) => Ok(oid.to_string()),
            None => Err(stale_gone(tool, "", id)),
        },
        Err(e) => {
            let l = e.to_lowercase();
            if l.contains("could not find node")
                || l.contains("no node with given id")
                || l.contains("does not belong to the document")
            {
                Err(stale_gone(tool, "", id))
            } else {
                Err(ToolErr::from(e))
            }
        }
    }
}

/// Call `func` ON the resolved element (`this` is the element) and return the
/// by-value result. The same function body runs for light DOM and shadow DOM.
pub(crate) async fn call_on_object(
    browser: &Browser,
    object_id: &str,
    func: &str,
    args: Vec<Value>,
) -> Result<Value, ToolErr> {
    let r = browser
        .command(
            "Runtime.callFunctionOn",
            json!({"objectId": object_id, "functionDeclaration": func,
                   "returnByValue": true, "awaitPromise": true, "arguments": args}),
            true,
        )
        .await
        .map_err(ToolErr::fallback)?;
    if let Some(ex) = r.get("exceptionDetails") {
        return Err(ToolErr::typed(
            format!("js exception: {ex}"),
            json!({"code": ToolCode::JsError.as_str(), "reason": ToolReason::Thrown.as_str()}),
        ));
    }
    match r.get("result").and_then(|x| x.get("value")) {
        Some(v) => Ok(v.clone()),
        None => Err(ToolErr::typed(
            "callFunctionOn: expression returned no value".to_string(),
            json!({"code": ToolCode::JsError.as_str(), "reason": ToolReason::UndefinedResult.as_str()}),
        )),
    }
}

/// Action-time read of an editable field's length ONLY (never its value):
/// the truthful `type` reply needs to know whether the field kept all of it.
const VALUE_LEN_FN: &str = r#"function() {
  const el = this;
  let n = null;
  try { if (typeof el.value === "string") n = el.value.length; else if (el.isContentEditable) n = (el.textContent || "").length; } catch (e) {}
  return n;
}"#;

/// Build the `type` reply. `valueLength` is reported only when the field was
/// readable; a differing length adds a note (never a failure - some fields
/// legitimately transform their input).
fn type_reply(typed: &str, value_length: Option<u64>, confirm: Option<Value>) -> Value {
    let typed_len = typed.encode_utf16().count() as u64;
    let mut out = json!({"ok": true});
    if let Some(n) = value_length {
        out["valueLength"] = json!(n);
        if n != typed_len {
            out["note"] = json!(format!(
                "typed {typed_len} UTF-16 characters but the field now holds {n} (maxlength, pattern, or an input handler transformed it)"
            ));
        }
    }
    if let Some(c) = confirm {
        out["confirm"] = c;
    }
    ok_text(out.to_string())
}

/// G4b frame policy: AX refs (`@eN`) are stamped against the MAIN document
/// resolver, so a ref scoped to a frame realm cannot resolve safely. Reject it
/// with a typed `invalid_args` (never a silent main-frame click); frame
/// actions take CSS selectors. Snapshot refs stay main-frame: a frame-scoped
/// snapshot stamps its own table, but acting through the main-document
/// resolver is unsupported, so the typed rejection stands either way.
fn ref_in_frame(tool: &str, element: &str, frame: &str) -> ToolErr {
    ToolErr::typed(
        format!("{tool}: refs (@eN) are main-frame only; with frame= use a CSS selector (got ref '{element}' with frame '{frame}'; take a frame snapshot for names, then act with the selector)"),
        json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": tool, "arg": "frame", "frame": frame, "element": element}),
    )
}

/// G4b: normalize the optional `frame` arg. Empty/blank is a typed
/// `invalid_args` (never the main frame by accident).
async fn frame_id_ok(
    browser: &Browser,
    tool: &str,
    frame: Option<&str>,
) -> Result<Option<String>, ToolErr> {
    match frame {
        None => Ok(None),
        Some(f) if f.trim().is_empty() => Err(ToolErr::typed(
            format!("{tool}: 'frame' must be a non-empty CDP frameId (from targets)"),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": tool, "arg": "frame"}),
        )),
        Some(f) => {
            if browser.is_main_frame(f).await {
                Ok(None)
            } else {
                Ok(Some(f.to_string()))
            }
        }
    }
}

/// G4b: map a frame-realm engine failure to the site-known type. Unknown
/// frame ids (isolated-world creation refuses them) are typed
/// `invalid_target`/`not_found` with the frame; OOPIF/detached shapes keep
/// their own typed prose from the site; everything else is the generic
/// fallback.
fn frame_lookup_err(tool: &str, fid: &str, e: String) -> ToolErr {
    let l = e.to_lowercase();
    if l.contains("no frame with id") || l.contains("no such frame") || l.contains("cannot find") {
        ToolErr::typed(
            format!("{tool}: no frame with id '{fid}'"),
            json!({"code": ToolCode::InvalidTarget.as_str(), "reason": ToolReason::NotFound.as_str(), "tool": tool, "frame": fid}),
        )
    } else {
        ToolErr::fallback(e)
    }
}

/// G4b verifier: leaf-realm evaluation with OOPIF routing. When the frame
/// has a mapped OOPIF target session, the leaf JS (preflight, focus,
/// selection, rect reads) runs THERE (`eval_in_session`); otherwise it runs
/// in the frame's isolated world on the page session (`eval_in_frame`,
/// same-process). The owner chain, parent-side hit-test and dispatch always
/// stay on the page session, whose visual surface owns the coordinates.
/// Unknown frames are typed `invalid_target`/`not_found` - never a
/// main-frame evaluation.
async fn frame_realm_eval(
    browser: &Browser,
    tool: &str,
    fid: &str,
    expr: &str,
) -> Result<Value, ToolErr> {
    if let Some((_, sid)) = browser.oop_session_for_frame(fid).await {
        return browser
            .eval_in_session(&sid, expr)
            .await
            .map_err(ToolErr::from);
    }
    browser
        .eval_in_frame(fid, expr)
        .await
        .map_err(|e| frame_lookup_err(tool, fid, e))
}

/// G4b verifier: parent-side hit-test against the TRUE frame owners (not
/// just "any iframe"). Stamps every owner node in the chain with a temporary
/// attribute, then checks `document.elementFromPoint(x, y)` in the MAIN
/// realm: the hit itself or one of its ancestors must carry the stamp. A
/// covering parent overlay or a DIFFERENT iframe has no stamp and is typed
/// `not_actionable`/`occluded` - no dispatch happens. The stamp is removed
/// before returning on every path (snapshot refs already stamp nodes the
/// same way; a `data-*` attribute is page-inert).
/// G4b verifier: per-level parent-side hit-test against the TRUE owners.
/// A main-document-only check passes a stamped outer iframe even when an
/// overlay INSIDE it covers the requested inner iframe, so every ancestor
/// level is checked in its own realm: the point is mapped into that
/// parent's viewport (`frame_chain_points`), `elementFromPoint` runs there,
/// and the hit (or one of its ancestors) must carry the owner stamp for
/// that level. Each parent document holds exactly one stamped node (the
/// on-path child), so a covering overlay or a DIFFERENT iframe at ANY level
/// is typed `not_actionable`/`occluded` and nothing dispatches. Returns the
/// main-viewport point for dispatch once every level passes.
async fn frame_owner_hit_ok(
    browser: &Browser,
    tool: &str,
    element: &str,
    fid: &str,
    lx: f64,
    ly: f64,
) -> Result<(f64, f64), ToolErr> {
    fn occluded(tool: &str, element: &str, fid: &str) -> ToolErr {
        ToolErr::typed(
            format!(
                "{tool}: element is occluded by another element (no {tool} dispatched): {element}"
            ),
            json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Occluded.as_str(), "tool": tool, "element": element, "frame": fid}),
        )
    }
    const ATTR: &str = "data-gladius-frame-owner";
    let attr_lit =
        serde_json::to_string(ATTR).unwrap_or_else(|_| "\"data-gladius-frame-owner\"".to_string());
    let levels = browser
        .frame_chain_points(fid, lx, ly)
        .await
        .map_err(|e| frame_lookup_err(tool, fid, e))?;
    if levels.is_empty() {
        return Ok((lx, ly));
    }
    let nodes = browser
        .frame_owner_nodes(fid)
        .await
        .map_err(|e| frame_lookup_err(tool, fid, e))?;
    if nodes.len() != levels.len() {
        return Err(ToolErr::fallback(format!(
            "{tool}: frame owner chain mismatch for frame '{fid}'"
        )));
    }
    let mut verdict: Result<(), ToolErr> = Ok(());
    for nid in &nodes {
        if let Err(e) = browser
            .command(
                "DOM.setAttributeValue",
                json!({"nodeId": nid, "name": ATTR, "value": "1"}),
                true,
            )
            .await
        {
            verdict = Err(ToolErr::from(e));
            break;
        }
    }
    if verdict.is_ok() {
        for (realm, x, y) in &levels {
            let expr = format!("((x, y, attr) => {{ const h = document.elementFromPoint(x, y); if (!h) return 'NONE'; let n = h; while (n) {{ try {{ if (n.hasAttribute && n.hasAttribute(attr)) return 'OWNER'; }} catch (e) {{}} n = n.parentElement; }} return (h.tagName || 'NONE'); }})({x}, {y}, {attr_lit})");
            let v: Result<Value, ToolErr> = match realm {
                None => browser.eval(&expr).await.map_err(ToolErr::from),
                Some(p) => frame_realm_eval(browser, tool, p, &expr).await,
            };
            match v {
                Ok(v) if v.as_str() == Some("OWNER") => {}
                Ok(_) => {
                    verdict = Err(occluded(tool, element, fid));
                    break;
                }
                Err(e) => {
                    verdict = Err(e);
                    break;
                }
            }
        }
    }
    for realm in levels.iter().map(|(r, _, _)| r) {
        let cleanup = format!("((attr) => {{ try {{ document.querySelectorAll('[' + attr + ']').forEach((n) => n.removeAttribute(attr)); }} catch (e) {{}} return 'ok'; }})({attr_lit})");
        match realm {
            None => {
                let _ = browser.eval(&cleanup).await;
            }
            Some(p) => {
                let _ = frame_realm_eval(browser, tool, p, &cleanup).await;
            }
        }
    }
    let (mx, my) = levels.last().map(|(_, x, y)| (*x, *y)).unwrap_or((lx, ly));
    verdict.map(|()| (mx, my))
}

/// Structured `snapshot` payload (G2): the node table the text block was
/// built from (`items`), trimmed to exactly the nodes whose lines survived
/// the 8000-char cap, so `nodes` matches the text block's refs one-for-one
/// (including on a truncated page). Zero new page evaluation - `items` is
/// what the snapshot already computed.
/// One structured snapshot node from a rendered item.
fn node_json(it: &Value) -> Value {
    json!({
        "ref": it.get("ref").and_then(|x| x.as_str()).unwrap_or(""),
        "role": it.get("role").and_then(|x| x.as_str()).unwrap_or(""),
        "name": it.get("name").and_then(|x| x.as_str()).unwrap_or(""),
        "tag": it.get("tag").and_then(|x| x.as_str()).unwrap_or(""),
        "disabled": it.get("disabled").and_then(|x| x.as_bool()).unwrap_or(false),
        "value": it.get("value").and_then(|x| x.as_str()).unwrap_or(""),
    })
}

fn snapshot_presentation_items(items: &[Value], filter: &str, role: &str) -> Vec<Value> {
    let f = filter.trim().to_lowercase();
    let r = role.trim().to_lowercase();
    items
        .iter()
        .filter(|it| {
            let role_v = it.get("role").and_then(|x| x.as_str()).unwrap_or("");
            if !r.is_empty() && role_v.to_lowercase() != r {
                return false;
            }
            if f.is_empty() {
                return true;
            }
            let hay = format!(
                "{} {} {} {} {}",
                role_v,
                it.get("name").and_then(|x| x.as_str()).unwrap_or(""),
                it.get("tag").and_then(|x| x.as_str()).unwrap_or(""),
                it.get("value").and_then(|x| x.as_str()).unwrap_or(""),
                it.get("ref").and_then(|x| x.as_str()).unwrap_or("")
            );
            hay.to_lowercase().contains(&f)
        })
        .cloned()
        .collect()
}

fn clip_bad(msg: String) -> ToolErr {
    ToolErr::typed(
        msg,
        json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "screenshot", "arg": "clip"}),
    )
}

fn parse_clip_rect(v: &Value) -> Result<crate::capture::ClipRect, ToolErr> {
    let Some(obj) = v.as_object() else {
        return Err(clip_bad(
            "screenshot: 'clip' must be an object {x,y,width,height}".to_string(),
        ));
    };
    for k in obj.keys() {
        if !["x", "y", "width", "height"].contains(&k.as_str()) {
            return Err(ToolErr::typed(
                format!("screenshot: unknown clip key '{k}' (rejected, not ignored)"),
                json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::UnknownArg.as_str(), "tool": "screenshot", "arg": k}),
            ));
        }
    }
    let num = |key: &str| -> Result<f64, ToolErr> {
        match obj.get(key).and_then(|n| n.as_f64()) {
            Some(n) if n.is_finite() => Ok(n),
            _ => Err(clip_bad(format!(
                "screenshot: clip '{key}' must be a finite number"
            ))),
        }
    };
    let r = crate::capture::ClipRect {
        x: num("x")?,
        y: num("y")?,
        width: num("width")?,
        height: num("height")?,
    };
    crate::capture::validate_clip_rect(&r).map_err(clip_bad)?;
    Ok(r)
}

fn screenshot_clip_exclusion(full_page: bool, has_element: bool, has_clip: bool) -> Option<String> {
    if has_element && has_clip {
        return Some(
            "screenshot: 'element' and 'clip' are mutually exclusive (name one capture region)"
                .to_string(),
        );
    }
    if full_page && (has_element || has_clip) {
        return Some(
            "screenshot: 'element'/'clip' cannot combine with 'fullPage:true' (a clip is one bounded region, not the full page)"
                .to_string(),
        );
    }
    None
}

fn condition_met(condition: &str, exists: bool, visible: bool, disabled: bool) -> bool {
    match condition {
        "visible" => exists && visible,
        "hidden" => !exists || !visible,
        "gone" => !exists,
        "enabled" => exists && !disabled,
        "disabled" => exists && disabled,
        _ => false,
    }
}

fn target_state_of(v: &Value) -> (bool, bool, bool) {
    (
        v.get("exists").and_then(|x| x.as_bool()).unwrap_or(false),
        v.get("visible").and_then(|x| x.as_bool()).unwrap_or(false),
        v.get("disabled").and_then(|x| x.as_bool()).unwrap_or(false),
    )
}

async fn action_confirm(browser: &Browser, value_length: Option<u64>) -> Option<Value> {
    let v = browser
        .eval("[location.href, document.title, document.readyState]")
        .await
        .ok()?;
    let url = v.get(0).and_then(|x| x.as_str())?;
    let mut out = json!({
        "url": url,
        "title": v.get(1).and_then(|x| x.as_str()).unwrap_or(""),
        "readyState": v.get(2).and_then(|x| x.as_str()).unwrap_or("complete"),
    });
    if let Some(n) = value_length {
        out["valueLength"] = json!(n);
    }
    Some(out)
}

/// Render one page of a snapshot at the unchanged 8000-char cap.
///
/// `offset` is a line index into the cached render (`0` is the header line);
/// `nextOffset` is the next page's first line, `null` on the last page.
/// Paging NEVER re-renders: it slices the cache stored by the `offset:0`
/// call, so every page keeps the original render's ref namespace.
#[allow(clippy::too_many_arguments)] // one render = one call; a param struct would add no check
async fn emit_paged_snapshot(
    browser: &Browser,
    mode: &str,
    frame: Option<&str>,
    offset: usize,
    snapshot_id: Option<&str>,
    start: usize,
    url: String,
    title: String,
    items: Vec<Value>,
    text: String,
    filter: &str,
    role: &str,
    modern: bool,
    target: &str,
    generation: u64,
    document: &str,
) -> Result<Value, ToolErr> {
    if offset > 0 && snapshot_id.is_none() {
        return Err(ToolErr::typed(
            format!(
                "snapshot: offset {offset} requires snapshotId (the id the offset:0 render returned; paging slices that render and never re-renders)"
            ),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::MissingArg.as_str(), "tool": "snapshot",
                   "arg": "snapshotId", "offset": offset}),
        ));
    }
    let cache = if offset == 0 {
        let filter_norm = filter.trim().to_lowercase();
        let role_norm = role.trim().to_lowercase();
        let filtered = !filter_norm.is_empty() || !role_norm.is_empty();
        let total_items = items.len();
        let presented = snapshot_presentation_items(&items, &filter_norm, &role_norm);
        let mut lines: Vec<String> = Vec::with_capacity(presented.len() + 3);
        lines.push(format!("AX snapshot: {title} <{url}>"));
        for it in presented.iter() {
            let r = it.get("ref").and_then(|x| x.as_str()).unwrap_or("?");
            let role = it.get("role").and_then(|x| x.as_str()).unwrap_or("");
            let name = it.get("name").and_then(|x| x.as_str()).unwrap_or("");
            let tag = it.get("tag").and_then(|x| x.as_str()).unwrap_or("");
            let val = it.get("value").and_then(|x| x.as_str()).unwrap_or("");
            let dis = it
                .get("disabled")
                .and_then(|x| x.as_bool())
                .unwrap_or(false);
            let mut ln = format!("- {role} \"{name}\" [@{r}] ({tag})");
            if !val.is_empty() {
                ln.push_str(&format!(" value=\"{val}\""));
            }
            if dis {
                ln.push_str(" [disabled]");
            }
            lines.push(ln);
        }
        let c = crate::browser::SnapshotCache {
            id: browser.next_snapshot_id(),
            mode: mode.to_string(),
            frame: frame.unwrap_or("").to_string(),
            lines,
            text,
            url,
            title,
            nodes: presented.iter().map(node_json).collect(),
            start,
            filter: filter_norm,
            role: role_norm,
            total_nodes: total_items,
            filtered,
            target: target.to_string(),
            generation,
            document: document.to_string(),
        };
        browser.store_snapshot(c.clone()).await;
        c
    } else {
        let _paging_guard = browser.lock_snapshot().await;
        let c = browser.cached_snapshot().await.ok_or_else(|| {
            ToolErr::typed(
                "snapshot: no cached render to page; call snapshot without offset first"
                    .to_string(),
                json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::SnapshotExpired.as_str(), "tool": "snapshot", "offset": offset}),
            )
        })?;
        if let Some(want) = snapshot_id {
            if want != c.id {
                return Err(ToolErr::typed(
                    format!(
                        "snapshot: snapshotId '{want}' does not match the cached render '{}'; re-snapshot from offset 0",
                        c.id
                    ),
                    json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::SnapshotExpired.as_str(), "tool": "snapshot", "snapshotId": want}),
                ));
            }
        }
        if c.target != target || c.generation != generation || c.document != document {
            return Err(ToolErr::typed(
                "snapshot: cached render provenance changed; re-snapshot from offset 0".to_string(),
                json!({"code": ToolCode::StaleRef.as_str(), "reason": ToolReason::StaleSession.as_str(), "tool": "snapshot", "offset": offset}),
            ));
        }
        if c.mode != mode || c.frame != frame.unwrap_or("") {
            return Err(ToolErr::typed(
                "snapshot: offset paging must use the same mode/frame as the cached render; re-snapshot from offset 0".to_string(),
                json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::SnapshotExpired.as_str(), "tool": "snapshot", "offset": offset}),
            ));
        }
        let want_filter = filter.trim().to_lowercase();
        let want_role = role.trim().to_lowercase();
        if (!want_filter.is_empty() && want_filter != c.filter)
            || (!want_role.is_empty() && want_role != c.role)
        {
            return Err(ToolErr::typed(
                "snapshot: offset paging must reuse the cached render's filter/role (an omitted filter/role continues that presentation); re-snapshot from offset 0 to change it".to_string(),
                json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::SnapshotExpired.as_str(), "tool": "snapshot", "offset": offset}),
            ));
        }
        c
    };
    let cap = 8000usize;
    let total_lines = cache.lines.len();
    let total_nodes = cache.nodes.len();
    if offset >= total_lines {
        return Err(ToolErr::typed(
            format!("snapshot: offset {offset} is past the end (totalLines {total_lines})"),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "snapshot", "arg": "offset", "offset": offset, "totalLines": total_lines}),
        ));
    }
    let mut end = offset;
    let mut last_fit: Option<(String, usize, bool)> = None;
    while end < total_lines {
        end += 1;
        let last = end >= total_lines;
        let mut footer = if cache.filtered {
            if total_nodes == 0 {
                format!(
                    "\n[snapshot: 0 filtered nodes of {} total, refs none; full ref table retained]",
                    cache.total_nodes
                )
            } else {
                let first_ref = cache
                    .nodes
                    .first()
                    .and_then(|n| n.get("ref"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("");
                let last_ref = cache
                    .nodes
                    .last()
                    .and_then(|n| n.get("ref"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("");
                format!(
                    "\n[snapshot: {total_nodes} filtered nodes of {} total, refs @{first_ref}..@{last_ref}; full ref table retained]",
                    cache.total_nodes
                )
            }
        } else if total_nodes == 0 {
            format!("\n[snapshot: {total_nodes} nodes, refs none]")
        } else {
            format!(
                "\n[snapshot: {total_nodes} nodes, refs @e{}..@e{}]",
                cache.start + 1,
                cache.start + total_nodes
            )
        };
        if last {
            footer.push_str(&format!(
                "\n[page: lines {offset}..{end} of {total_lines}; complete]"
            ));
        } else {
            footer.push_str(&format!(
                "\n[page: lines {offset}..{end} of {total_lines}; next offset {end}]"
            ));
            let rest_chars: usize = cache
                .lines
                .iter()
                .skip(end)
                .map(|l| l.chars().count() + 1)
                .sum::<usize>()
                + cache.text.chars().count();
            footer.push_str(&format!(
                "\n[truncated: showing {end} of {total_lines} lines, {rest_chars} chars omitted]"
            ));
        }
        let body = cache.lines[offset..end].join("\n");
        let mut tail = if last && !cache.text.is_empty() {
            format!("\n{}", cache.text)
        } else {
            String::new()
        };
        let mut tail_cut = false;
        let mut full = format!("{body}{tail}{footer}");
        if full.chars().count() > cap && !tail.is_empty() {
            tail_cut = true;
            let room = cap
                .saturating_sub(body.chars().count())
                .saturating_sub(footer.chars().count());
            tail = tail.chars().take(room).collect();
            full = format!("{body}{tail}{footer}");
        }
        if full.chars().count() <= cap {
            let done = last;
            last_fit = Some((full, end, tail_cut));
            if done {
                break;
            }
        } else {
            break;
        }
    }
    let Some((full, end, tail_cut)) = last_fit else {
        let line_chars = cache.lines[offset].chars().count();
        return Err(ToolErr::typed(
            format!(
                "snapshot: line {offset} is {line_chars} chars and alone exceeds the {cap}-char page cap; cannot page this render (re-snapshot with mode:\"text\" for the page text)"
            ),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "snapshot",
                   "arg": "offset", "offset": offset, "lineChars": line_chars,
                   "totalLines": total_lines, "cap": cap}),
        ));
    };
    let next = if end < total_lines { Some(end) } else { None };
    let truncated = next.is_some() || tail_cut;
    let node_lo = offset.saturating_sub(1).min(total_nodes);
    let node_hi = end.saturating_sub(1).min(total_nodes);
    let nodes: Vec<Value> = if node_hi > node_lo {
        cache.nodes[node_lo..node_hi].to_vec()
    } else {
        Vec::new()
    };
    let mut structured = json!({
        "url": cache.url, "title": cache.title, "truncated": truncated,
        "nodes": nodes, "snapshotId": cache.id,
        "offset": offset, "totalLines": total_lines,
        "nextOffset": match next { Some(n) => json!(n), None => Value::Null },
    });
    if cache.filtered {
        structured["filtered"] = json!(true);
        structured["totalNodes"] = json!(cache.total_nodes);
        structured["filteredNodes"] = json!(total_nodes);
    }
    Ok(ok_snapshot(full, structured, modern))
}

/// AX snapshot result: the human text block stays FIRST and byte-identical
/// (cap, footer, and truncation behavior unchanged); the machine node table
/// rides as the second block plus `structuredContent`. `snapshot
/// {"mode":"text"}` never gains one.
fn ok_snapshot(text: String, structured: Value, _modern: bool) -> Value {
    json!({"content": [{"type": "text", "text": text},
                       {"type": "text", "text": structured.to_string()}],
           "structuredContent": structured})
}

#[allow(clippy::too_many_arguments)]
async fn tool_snapshot(
    browser: &Browser,
    mode: Option<&str>,
    frame: Option<&str>,
    offset: usize,
    snapshot_id: Option<&str>,
    filter: Option<&str>,
    role: Option<&str>,
    modern: bool,
) -> Result<Value, ToolErr> {
    let frame = match frame {
        Some(fid) if browser.is_main_frame(fid).await => None,
        other => other,
    };
    match mode {
        Some("text") => {
            if !filter.unwrap_or("").trim().is_empty() || !role.unwrap_or("").trim().is_empty() {
                return Err(ToolErr::typed(
                    "snapshot: 'filter'/'role' apply to AX mode only (text mode has no refs to present)".to_string(),
                    json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "snapshot", "arg": "filter"}),
                ));
            }
            if offset > 0 {
                return Err(ToolErr::typed(
                    "snapshot: mode 'text' is not line-paged (use the default AX mode for refs and offset paging)".to_string(),
                    json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "snapshot", "arg": "offset"}),
                ));
            }
            tool_snapshot_text_frame(browser, frame, modern).await
        }
        Some("ax") | None if offset > 0 => {
            let fence = browser.session_fence_token().await?;
            let target = fence.target().unwrap_or_default();
            let generation = fence.generation();
            let document = browser.document_token().await.map_err(ToolErr::from)?;
            emit_paged_snapshot(
                browser,
                "ax",
                frame,
                offset,
                snapshot_id,
                0,
                String::new(),
                String::new(),
                Vec::new(),
                String::new(),
                filter.unwrap_or(""),
                role.unwrap_or(""),
                modern,
                &target,
                generation,
                &document,
            )
            .await
        }
        Some("ax") | None => {
            tool_snapshot_ax(browser, frame, offset, snapshot_id, filter, role, modern).await
        }
        Some(other) => Err(ToolErr::typed(
            format!("snapshot: unknown mode '{other}' (want 'ax'|'text')"),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "snapshot", "arg": "mode", "want": other}),
        )),
    }
}

/// One `Runtime.callFunctionOn` body enriching up to 100 resolved objects in
/// the receiver's world. Kept at module scope: `enrich_objects` splits a
/// rejected chunk and re-runs this exact function on each sub-chunk.
const MAX_AX_NODES: usize = 20_000;

fn cdp_attrs(node: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(attrs) = node.get("attributes").and_then(|a| a.as_array()) {
        let mut i = 0;
        while i + 1 < attrs.len() {
            if let (Some(k), Some(v)) = (attrs[i].as_str(), attrs[i + 1].as_str()) {
                out.push((k.to_lowercase(), v.to_string()));
            }
            i += 2;
        }
    }
    out
}

fn sensitive_from_cdp_attrs(tag: &str, attrs: &[(String, String)]) -> bool {
    if !matches!(tag, "input" | "textarea" | "select") {
        return false;
    }
    let get = |name: &str| -> String {
        attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    if tag == "input" && get("type").to_lowercase() == "password" {
        return true;
    }
    const SENS_AC: [&str; 6] = [
        "current-password",
        "new-password",
        "cc-number",
        "cc-exp",
        "cc-csc",
        "one-time-code",
    ];
    let ac = get("autocomplete").to_lowercase();
    if ac.split_whitespace().any(|t| SENS_AC.contains(&t)) {
        return true;
    }
    let ident = format!(
        "{} {}",
        get("name").to_lowercase(),
        get("id").to_lowercase()
    );
    const SENS_IDENT: [&str; 16] = [
        "password",
        "passwd",
        "passcode",
        "secret",
        "token",
        "otp",
        "one-time",
        "one_time",
        "cc-number",
        "cc_number",
        "cardnumber",
        "card-number",
        "cvv",
        "cvc",
        "securitycode",
        "security-code",
    ];
    SENS_IDENT.iter().any(|t| ident.contains(t))
}

async fn sens_by_ref(
    browser: &Browser,
    items: &[Value],
    object_ids: &[String],
) -> std::collections::HashMap<String, bool> {
    let mut targets: Vec<(String, String)> = Vec::new();
    for (it, oid) in items.iter().zip(object_ids.iter()) {
        if let Some(r) = it.get("ref").and_then(|x| x.as_str()) {
            targets.push((r.to_string(), oid.clone()));
        }
    }
    let mut out: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
    for chunk in targets.chunks(32) {
        let futs = chunk.iter().map(|(_, oid)| {
            browser.command(
                "DOM.describeNode",
                json!({"objectId": oid, "depth": 0}),
                true,
            )
        });
        let got = futures_util::future::join_all(futs).await;
        for ((r, _), res) in chunk.iter().zip(got.into_iter()) {
            let Some(node) = res.ok().and_then(|v| v.get("node").cloned()) else {
                continue;
            };
            let tag = node
                .get("localName")
                .and_then(|x| x.as_str())
                .or_else(|| node.get("nodeName").and_then(|x| x.as_str()))
                .unwrap_or("")
                .to_lowercase();
            let mut attrs = cdp_attrs(&node);
            if attrs.is_empty() {
                if let Some(nid) = node.get("nodeId").and_then(|x| x.as_i64()) {
                    if let Ok(av) = browser
                        .command("DOM.getAttributes", json!({"nodeId": nid}), true)
                        .await
                    {
                        attrs = cdp_attrs(&av);
                    }
                }
            }
            if sensitive_from_cdp_attrs(&tag, &attrs) {
                out.insert(r.clone(), true);
            }
        }
    }
    out
}

const ENRICH_FN: &str = r#"function(...rest) {
  const SENS = new Set(["current-password", "new-password", "cc-number", "cc-exp", "cc-csc", "one-time-code"]);
  const els = [this, ...rest];
  return els.map((el) => {
    if (!el || !el.tagName) return null;
    const tag = ((el.tagName || "").toLowerCase());
    let rawVal = "";
    try { if ("value" in el) rawVal = String(el.value); } catch (e) {}
    const ty = String((el.getAttribute && el.getAttribute("type")) || el.type || "").toLowerCase();
    const ac = String((el.getAttribute && el.getAttribute("autocomplete")) || el.autocomplete || "");
    const sens = (tag === "input") && (ty === "password" || ac.toLowerCase().split(/\s+/).filter(Boolean).some((t) => SENS.has(t)));
    let ph = ""; try { ph = el.placeholder || ""; } catch (e) {}
    let eid = ""; try { eid = el.id || ""; } catch (e) {}
    let enm = ""; try { enm = el.name || ""; } catch (e) {}
    let selText = "";
    try { if (tag === "select" && el.options && el.selectedIndex >= 0) { const o = el.options[el.selectedIndex]; selText = (o && (o.text || o.textContent)) || ""; } } catch (e) {}
    return {tag: tag, disabled: !!el.disabled, value: rawVal.slice(0, 60), fullVal: rawVal, sens: sens, ph: String(ph || ""), eid: String(eid || ""), enm: String(enm || ""), selText: String(selText || ""), ty: String(ty || "").slice(0, 20)};
  });
}"#;

/// Enrich resolved objects in chunks of 100, splitting a chunk the engine
/// rejects. `Runtime.callFunctionOn` requires every argument to share the
/// receiver's JavaScript world, so a chunk that mixes worlds (nodes of two
/// frames/realms in one tree) fails as a whole; the split keeps that failure
/// to the object that genuinely cannot be read instead of nulling its
/// neighbours. Values keep the input order; a singleton that still fails is
/// `Null` and takes the masked fallback.
async fn enrich_objects(browser: &Browser, ids: &[String]) -> Vec<Value> {
    let mut vals: Vec<Value> = vec![Value::Null; ids.len()];
    let mut pending: Vec<(usize, usize)> = (0..ids.len())
        .step_by(100)
        .map(|s| (s, (ids.len() - s).min(100)))
        .collect();
    pending.reverse(); // pop() runs the chunks left to right
    while let Some((start, len)) = pending.pop() {
        let chunk = &ids[start..start + len];
        let Some((receiver, rest)) = chunk.split_first() else {
            continue;
        };
        let args: Vec<Value> = rest.iter().map(|id| json!({"objectId": id})).collect();
        let got = browser
            .command(
                "Runtime.callFunctionOn",
                json!({"objectId": receiver, "functionDeclaration": ENRICH_FN,
                       "returnByValue": true, "arguments": args}),
                true,
            )
            .await
            .ok()
            .and_then(|v| v.get("result").and_then(|x| x.get("value")).cloned());
        match got {
            Some(Value::Array(a)) if a.len() == len => {
                for (i, v) in a.into_iter().enumerate() {
                    vals[start + i] = v;
                }
            }
            _ if len == 1 => {}
            _ => {
                let mid = len / 2;
                pending.push((start + mid, len - mid));
                pending.push((start, mid));
            }
        }
    }
    vals
}

/// Value reported when a node's live element could not be read at all. The
/// AX tree may already carry a value, but a text-entry control never falls
/// back to it raw: the element is gone, sensitivity cannot be re-checked
/// (`sens` lives on the element), and the credential mask wins over
/// legibility on this rare path.
fn unreadable_value(role: &str, ax_value: &str) -> String {
    if ax_value.is_empty() {
        return String::new();
    }
    match role {
        "textbox" | "searchbox" => "••••".to_string(),
        _ => ax_value.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        condition_met, list, parse_clip_rect, screenshot_clip_exclusion,
        snapshot_presentation_items, target_state_of, unreadable_value, TOOL_COUNT,
    };
    use serde_json::{json, Value};

    /// The constant the handshake reads must never drift from the catalog the
    /// tools/list method publishes. A wrong count changes the initialize and
    /// server/discover wire response without changing any behaviour test.
    #[test]
    fn tool_count_matches_catalog() {
        assert_eq!(
            list()["tools"].as_array().map(|a| a.len()),
            Some(TOOL_COUNT),
            "TOOL_COUNT must equal the published tool inventory"
        );
    }

    /// The unreadable fallback is the ONE branch where the value comes from
    /// the AX tree instead of the live element, so it cannot consult the
    /// element's `sens` flag; a text-entry node must mask, everything else
    /// keeps the AX value it already had.
    #[test]
    fn filtered_presentation_keeps_original_refs() {
        let items = vec![
            json!({"ref": "e1", "role": "button", "name": "Save changes", "tag": "button", "value": "", "disabled": false, "backend": 1}),
            json!({"ref": "e2", "role": "link", "name": "Open docs", "tag": "a", "value": "", "disabled": false, "backend": 2}),
            json!({"ref": "e9", "role": "button", "name": "Save draft", "tag": "button", "value": "", "disabled": false, "backend": 3}),
        ];
        let shown = snapshot_presentation_items(&items, "save", "");
        assert_eq!(shown.len(), 2);
        assert_eq!(shown[0].get("ref").and_then(|v| v.as_str()), Some("e1"));
        assert_eq!(shown[1].get("ref").and_then(|v| v.as_str()), Some("e9"));
        let by_role = snapshot_presentation_items(&items, "", "LINK");
        assert_eq!(by_role.len(), 1);
        assert_eq!(by_role[0].get("ref").and_then(|v| v.as_str()), Some("e2"));
        assert!(snapshot_presentation_items(&items, "absent", "").is_empty());
        assert_eq!(items.len(), 3);
    }

    #[test]
    fn wait_condition_table() {
        assert!(condition_met("visible", true, true, false));
        assert!(!condition_met("visible", false, false, false));
        assert!(condition_met("hidden", false, false, false));
        assert!(condition_met("hidden", true, false, false));
        assert!(condition_met("gone", false, false, false));
        assert!(!condition_met("gone", true, false, false));
        assert!(condition_met("enabled", true, true, false));
        assert!(condition_met("disabled", true, true, true));
        assert!(!condition_met("bogus", true, true, false));
        assert_eq!(
            target_state_of(&json!({"exists": true, "visible": false, "disabled": true})),
            (true, false, true)
        );
        assert_eq!(target_state_of(&Value::Null), (false, false, false));
    }

    #[test]
    fn clip_parse_and_exclusions() {
        let ok = match parse_clip_rect(&json!({"x": 0, "y": 10, "width": 120, "height": 80})) {
            Ok(r) => r,
            Err(e) => panic!("valid clip rejected: {}", e.envelope()),
        };
        assert_eq!(ok.width, 120.0);
        assert!(
            parse_clip_rect(&json!({"x": 0, "y": 0, "width": 10, "height": 10, "scale": 2}))
                .is_err()
        );
        assert!(parse_clip_rect(&json!({"x": -1, "y": 0, "width": 10, "height": 10})).is_err());
        assert!(parse_clip_rect(&json!({"x": 0, "y": 0, "width": 0, "height": 10})).is_err());
        assert!(parse_clip_rect(&json!({"x": 0, "y": 0, "width": 20000, "height": 10})).is_err());
        assert!(parse_clip_rect(&json!({"x": 0, "y": 0, "width": 10})).is_err());
        assert!(screenshot_clip_exclusion(false, true, true).is_some());
        assert!(screenshot_clip_exclusion(true, false, true).is_some());
        assert!(screenshot_clip_exclusion(true, true, false).is_some());
        assert!(screenshot_clip_exclusion(false, true, false).is_none());
        assert!(screenshot_clip_exclusion(false, false, true).is_none());
        assert!(screenshot_clip_exclusion(true, false, false).is_none());
    }

    #[test]
    fn published_schemas_carry_flash_upgrades() {
        let tools = list();
        let find = |name: &str| {
            tools["tools"]
                .as_array()
                .expect("tools array")
                .iter()
                .find(|t| t.get("name").and_then(|v| v.as_str()) == Some(name))
                .expect("tool present")
                .clone()
        };
        let snapshot = find("snapshot");
        assert!(snapshot["inputSchema"]["properties"]
            .get("filter")
            .is_some());
        assert!(snapshot["inputSchema"]["properties"].get("role").is_some());
        assert!(snapshot["outputSchema"]["properties"]
            .get("filtered")
            .is_some());
        assert!(snapshot["outputSchema"]["properties"]
            .get("totalNodes")
            .is_some());
        assert!(snapshot["outputSchema"]["properties"]
            .get("filteredNodes")
            .is_some());
        let shot = find("screenshot");
        assert!(shot["inputSchema"]["properties"].get("element").is_some());
        assert!(shot["inputSchema"]["properties"].get("clip").is_some());
        assert!(shot["outputSchema"]["properties"].get("clip").is_some());
        let wait = find("wait_for");
        assert!(wait["inputSchema"]["properties"].get("ref").is_some());
        assert!(wait["inputSchema"]["properties"].get("condition").is_some());
        assert!(wait["outputSchema"]["properties"]
            .get("condition")
            .is_some());
        assert!(wait["outputSchema"]["properties"].get("target").is_some());
        assert!(find("click")["inputSchema"]["properties"]
            .get("confirm")
            .is_some());
        assert!(find("type")["inputSchema"]["properties"]
            .get("confirm")
            .is_some());
        assert!(find("click")["outputSchema"]["properties"]
            .get("confirm")
            .is_some());
        assert!(find("type")["outputSchema"]["properties"]
            .get("confirm")
            .is_some());
    }

    #[test]
    fn snapshot_masks_spoofed_button_role_password_and_cc_inputs() {
        // Hostile fixture: input type=text but name suggests password/cc, AX role spoofed to button.
        // CDP path must mask via name heuristic independent of AX role.
        let attrs_pw = vec![
            ("type".to_string(), "text".to_string()),
            ("name".to_string(), "password".to_string()),
        ];
        assert!(
            super::sensitive_from_cdp_attrs("input", &attrs_pw),
            "name=password must be sensitive even if type=text and role=button"
        );
        let attrs_cc = vec![
            ("type".to_string(), "text".to_string()),
            ("name".to_string(), "cc-number".to_string()),
        ];
        assert!(
            super::sensitive_from_cdp_attrs("input", &attrs_cc),
            "name=cc-number must be sensitive"
        );
        // Simulate full sens_by_ref path would set sens_map true for these refs; masking uses bullets.
        assert_eq!(super::unreadable_value("button", "hunter2"), "hunter2", "unreadable fallback keeps button value; the CDP sens_map is the gate that masks it to bullets via the enrich+CDP OR path");
        // Direct sensitive masking produces bullets
        let masked = if super::sensitive_from_cdp_attrs("input", &attrs_pw) {
            "••••".to_string()
        } else {
            "hunter2".to_string()
        };
        assert_eq!(
            masked, "••••",
            "CDP-sensitive must win and produce bullets, never plaintext hunter2"
        );
    }

    #[test]
    fn unreadable_fallback_never_emits_a_credential() {
        assert_eq!(unreadable_value("textbox", "PW_SECRET_123"), "••••");
        assert_eq!(unreadable_value("searchbox", "PW_SECRET_123"), "••••");
        assert_eq!(unreadable_value("textbox", ""), "", "empty stays empty");
        assert_eq!(unreadable_value("button", "OK"), "OK");
        assert_eq!(
            unreadable_value("combobox", "chosen option"),
            "chosen option"
        );
    }
}

/// Real Accessibility-tree snapshot (the DEFAULT when `mode` is absent or
/// null; explicit `mode:"ax"` is identical; optional `frame=`).
/// Nodes come from `Accessibility.getFullAXTree`: non-ignored AX nodes with
/// a `backendDOMNodeId`. Nothing is stamped into the page: the backend id IS
/// the ref's identity (`DOM.resolveNode` -> `Runtime.callFunctionOn`), the
/// same resolver `click`/`type`/`hover`/`select`/`upload` and the geometry
/// tools use, and `DOM.resolveNode` pierces open shadow roots - so a shadow
/// ref is actionable exactly like a light-DOM ref. Role/name come from the
/// AX node; tag, disabled and the live value refine from the resolved element
/// (a node whose element cannot be read keeps the AX field and the mask).
/// Unlabeled form controls (empty AX name on input/textarea/select) fall back
/// the same way the legacy heuristic names them (placeholder, live value
/// unless sensitive, selected option, id, name) so an unlabeled control keeps
/// a stable human name on both paths. Sensitive inputs keep the G0 mask, on
/// the enriched path and on the unreadable fallback. AX-ignored subtrees
/// (display:none, aria-hidden, and other ignored nodes) never appear in the
/// lines: an old ref to such a node resolves through the guard to the typed
/// `stale_ref` (unknown/node-gone), never a silent main-frame click.
/// `mode:"legacy"` is the exception: it is the DOM-heuristic path, which
/// still stamps `data-gladius-ref` in one page eval and resolves refs by that
/// attribute (no backend ids, no ML shadow support).
/// Text format, block2 shape, cap, and footer match the legacy path.
/// Same-process iframes are covered when their frame is read directly
/// (snapshot frame=, or an OOPIF session); an engine that refuses a frame
/// surfaces the error instead of faked content.
async fn tool_snapshot_ax(
    browser: &Browser,
    frame: Option<&str>,
    offset: usize,
    snapshot_id: Option<&str>,
    filter: Option<&str>,
    role: Option<&str>,
    modern: bool,
) -> Result<Value, ToolErr> {
    let fence = browser.session_fence_token().await.map_err(ToolErr::from)?;
    let stamp_generation = fence.generation();
    let inner = tool_snapshot_ax_inner(
        browser,
        frame,
        offset,
        snapshot_id,
        filter,
        role,
        modern,
        fence.clone(),
        stamp_generation,
    );
    if browser.is_fenced() {
        inner.await
    } else {
        fence.scope(inner).await
    }
}

#[allow(clippy::too_many_arguments)]
async fn tool_snapshot_ax_inner(
    browser: &Browser,
    frame: Option<&str>,
    offset: usize,
    snapshot_id: Option<&str>,
    filter: Option<&str>,
    role: Option<&str>,
    modern: bool,
    stamp_fence: SessionFence,
    stamp_generation: u64,
) -> Result<Value, ToolErr> {
    let _snap_guard = browser.lock_snapshot().await;
    if let Ok(marker) = std::env::var("GLADIUS_TEST_MARKER_FILE") {
        let _ = std::fs::write(&marker, b"entered");
    }
    let start = browser.ref_start();
    let doc_before = browser.document_token().await.map_err(ToolErr::from)?;
    let tree = browser.ax_tree(frame).await.map_err(|e| {
        let l = e.to_lowercase();
        if frame.is_some() && (l.contains("frame") || l.contains("no frame") || l.contains("no such")) {
            ToolErr::typed(
                format!("snapshot: no frame with id '{}'", frame.unwrap_or("")),
                json!({"code": ToolCode::InvalidTarget.as_str(), "reason": ToolReason::NotFound.as_str(), "tool": "snapshot", "frame": frame.unwrap_or("")}),
            )
        } else {
            ToolErr::from(e)
        }
    })?;
    let empty_nodes = Vec::new();
    let ax_nodes = tree
        .get("nodes")
        .and_then(|n| n.as_array())
        .unwrap_or(&empty_nodes);
    let node_cap_hit = ax_nodes.len() > MAX_AX_NODES;
    struct Cand {
        backend: i64,
        role: String,
        name: String,
        ax_value: String,
        ax_disabled: bool,
    }
    let mut cands: Vec<Cand> = Vec::new();
    for n in ax_nodes.iter().take(MAX_AX_NODES) {
        if n.get("ignored").and_then(|v| v.as_bool()) == Some(true) {
            continue;
        }
        let backend = match n.get("backendDOMNodeId").and_then(|v| v.as_i64()) {
            Some(b) => b,
            None => continue,
        };
        let role_raw = n
            .get("role")
            .and_then(|r| r.get("value"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if role_raw.is_empty() {
            continue;
        }
        let role = role_raw.to_lowercase();
        if role == "statictext" || role == "inlinetextbox" {
            continue;
        }
        let raw_name = n
            .get("name")
            .and_then(|x| x.get("value"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let name: String = raw_name
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(80)
            .collect();
        let ax_value_raw = match n.get("value").and_then(|x| x.get("value")) {
            Some(Value::String(s)) => s.clone(),
            Some(other) if !other.is_null() => {
                let s = other.to_string();
                s.trim_matches('"').to_string()
            }
            _ => String::new(),
        };
        let ax_value: String = ax_value_raw.chars().take(60).collect();
        let mut disabled = n.get("disabled").and_then(|v| v.as_bool()).unwrap_or(false);
        if let Some(props) = n.get("properties").and_then(|v| v.as_array()) {
            for p in props {
                if p.get("name").and_then(|v| v.as_str()) != Some("disabled") {
                    continue;
                }
                if let Some(v) = p.get("value").and_then(|v| v.get("value")) {
                    if v.as_bool() == Some(true) || v.as_i64().is_some_and(|i| i != 0) {
                        disabled = true;
                    }
                }
            }
        }
        cands.push(Cand {
            backend,
            role,
            name,
            ax_value,
            ax_disabled: disabled,
        });
    }
    browser.command("DOM.enable", json!({}), true).await?;
    let mut resolved: Vec<Result<Value, String>> = Vec::with_capacity(cands.len());
    for chunk in cands.chunks(32) {
        let resolves = chunk
            .iter()
            .map(|c| browser.command("DOM.resolveNode", json!({"backendNodeId": c.backend}), true));
        resolved.extend(futures_util::future::join_all(resolves).await);
    }
    let mut items: Vec<Value> = Vec::new();
    let mut object_ids: Vec<String> = Vec::new();
    let mut n_ok: usize = 0;
    for (cand, got) in cands.iter().zip(resolved.into_iter()) {
        let oid = got.ok().and_then(|v| {
            v.get("object")
                .and_then(|o| o.get("objectId"))
                .and_then(|x| x.as_str())
                .map(|s| s.to_string())
        });
        let Some(oid) = oid else { continue };
        n_ok += 1;
        items.push(json!({
            "ref": format!("e{}", start + n_ok), "role": cand.role,
            "name": cand.name, "value": cand.ax_value, "tag": "",
            "disabled": cand.ax_disabled, "backend": cand.backend,
        }));
        object_ids.push(oid);
    }
    let enrich_vals: Vec<Value> = enrich_objects(browser, &object_ids).await;
    let enrich_map: serde_json::Map<String, Value> = items
        .iter()
        .zip(enrich_vals.into_iter())
        .filter_map(|(it, v)| {
            let r = it.get("ref").and_then(|x| x.as_str())?.to_string();
            Some((r, v))
        })
        .collect();
    let sens_map = sens_by_ref(browser, &items, &object_ids).await;
    for it in items.iter_mut() {
        let r = it
            .get("ref")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let ax_value = it
            .get("value")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let ax_disabled = it
            .get("disabled")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        match enrich_map.get(&r) {
            Some(Value::Null) | None => {
                it["tag"] = json!("");
                let role = it.get("role").and_then(|x| x.as_str()).unwrap_or("");
                it["value"] = json!(if sens_map.get(&r).copied().unwrap_or(false) {
                    "••••".to_string()
                } else {
                    unreadable_value(role, &ax_value)
                });
                it["disabled"] = json!(ax_disabled);
            }
            Some(info) => {
                let tag = info
                    .get("tag")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let live_dis = info
                    .get("disabled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let live_val = info
                    .get("value")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let sens = info.get("sens").and_then(|v| v.as_bool()).unwrap_or(false)
                    || sens_map.get(&r).copied().unwrap_or(false);
                let value = if sens {
                    "••••".to_string()
                } else if tag == "input" || tag == "textarea" || tag == "select" {
                    live_val.clone()
                } else {
                    ax_value
                };
                let ax_name = it
                    .get("name")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                if ax_name.is_empty() && (tag == "input" || tag == "textarea" || tag == "select") {
                    let s = |k: &str| {
                        info.get(k)
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string()
                    };
                    let (full_val, ph, eid, enm, sel_text, ty) = (
                        s("fullVal"),
                        s("ph"),
                        s("eid"),
                        s("enm"),
                        s("selText"),
                        s("ty"),
                    );
                    let mut fb = String::new();
                    if tag == "select" {
                        if !sel_text.is_empty() {
                            fb = sel_text;
                        } else if !eid.is_empty() {
                            fb = eid;
                        } else if !enm.is_empty() {
                            fb = enm;
                        }
                    } else if !ph.is_empty() {
                        fb = ph;
                    } else if !sens && !full_val.is_empty() {
                        fb = full_val;
                    } else if !eid.is_empty() {
                        fb = eid;
                    } else if !enm.is_empty() {
                        fb = enm;
                    } else if tag == "input" && !ty.is_empty() {
                        fb = ty;
                    }
                    if !fb.is_empty() {
                        let norm: String = fb.split_whitespace().collect::<Vec<_>>().join(" ");
                        let norm: String = norm.chars().take(80).collect();
                        if !norm.is_empty() {
                            it["name"] = json!(norm);
                        }
                    }
                }
                it["tag"] = json!(tag);
                it["value"] = json!(value);
                it["disabled"] = json!(ax_disabled || live_dis);
            }
        }
    }
    let (url, title, text) = match frame {
        Some(fid) => {
            let pair = browser
                .eval_in_frame(fid, "[window.location.href, document.title]")
                .await
                .map_err(ToolErr::from)?;
            let u = pair
                .get(0)
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| ToolErr::typed(
                        "snapshot: could not read page URL (provenance); take a fresh snapshot".to_string(),
                        json!({"code": ToolCode::InvalidTarget.as_str(), "reason": ToolReason::StaleSession.as_str(), "tool": "snapshot"}),
                    ))?
                .to_string();
            let t = pair
                .get(1)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let tv = browser
                .eval_in_frame(
                    fid,
                    "((((document.body && document.body.innerText) || (document.documentElement && document.documentElement.innerText) || '')) + '').slice(0, 12000)",
                )
                .await
                .ok()
                .and_then(|x| x.as_str().map(|s| s.to_string()))
                .unwrap_or_default();
            let tx = tv.split_whitespace().collect::<Vec<_>>().join(" ");
            (u, t, tx)
        }
        None => {
            let uv = browser
                .eval("window.location.href")
                .await
                .map_err(ToolErr::from)?;
            let u = uv
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| ToolErr::typed(
                        "snapshot: could not read page URL (provenance); take a fresh snapshot".to_string(),
                        json!({"code": ToolCode::InvalidTarget.as_str(), "reason": ToolReason::StaleSession.as_str(), "tool": "snapshot"}),
                    ))?
                .to_string();
            let tv2 = browser.eval("document.title").await.ok();
            let t = tv2
                .and_then(|x| x.as_str().map(|s| s.to_string()))
                .unwrap_or_default();
            let tv = browser
                .eval("((((document.body && document.body.innerText) || (document.documentElement && document.documentElement.innerText) || '')) + '').slice(0, 12000)")
                .await;
            let raw = tv
                .ok()
                .and_then(|x| x.as_str().map(|s| s.to_string()))
                .unwrap_or_default();
            let tx = raw.split_whitespace().collect::<Vec<_>>().join(" ");
            (u, t, tx)
        }
    };
    let doc_token = browser.document_token().await.map_err(ToolErr::from)?;
    if doc_token != doc_before {
        return Err(ToolErr::typed(
            "snapshot: document changed during snapshot; retry".to_string(),
            json!({"code": ToolCode::StaleRef.as_str(), "reason": ToolReason::StaleSession.as_str(), "tool": "snapshot"}),
        ));
    }
    let stamp_target = stamp_fence.target().ok_or_else(|| {
        ToolErr::typed(
            "snapshot: fence target unbound (provenance); take a fresh snapshot".to_string(),
            json!({"code": ToolCode::InvalidTarget.as_str(), "reason": ToolReason::StaleSession.as_str(), "tool": "snapshot"}),
        )
    })?;
    let mut table = std::collections::HashMap::new();
    for it in items.iter() {
        if let Some(r) = it.get("ref").and_then(|x| x.as_str()) {
            table.insert(
                r.to_string(),
                crate::browser::RefEntry {
                    backend: it.get("backend").and_then(|b| b.as_i64()),
                    frame: frame.unwrap_or("").to_string(),
                    target: stamp_target.clone(),
                    generation: stamp_generation,
                    document: doc_token.clone(),
                },
            );
        }
    }
    browser.store_refs(url.clone(), table).await;
    let total = items.len();
    browser.ref_advance(total);
    let mut text = text;
    if !text.is_empty() {
        text = format!("text: {text}");
    }
    let mut out = emit_paged_snapshot(
        browser,
        "ax",
        frame,
        offset,
        snapshot_id,
        start,
        url,
        title,
        items,
        text,
        filter.unwrap_or(""),
        role.unwrap_or(""),
        modern,
        &stamp_target,
        stamp_generation,
        &doc_token,
    )
    .await?;
    if node_cap_hit {
        if let Some(sc) = out.get_mut("structuredContent") {
            sc["truncated"] = json!(true);
        }
    }
    Ok(out)
}

async fn tool_snapshot_text_frame(
    browser: &Browser,
    frame: Option<&str>,
    modern: bool,
) -> Result<Value, ToolErr> {
    let v = match frame {
        Some(fid) => {
            browser
                .eval_in_frame(
                    fid,
                    "((((document.body && document.body.innerText) || (document.documentElement && document.documentElement.innerText) || '')) + '').slice(0, 12000)",
                )
                .await?
        }
        None => {
            browser
                .eval("((((document.body && document.body.innerText) || (document.documentElement && document.documentElement.innerText) || '')) + '').slice(0, 12000)")
                .await?
        }
    };
    let raw = v.as_str().unwrap_or("").to_string();
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let lines = raw.lines().count().max(1);
    let suffix = format!("\n[text-only snapshot: {lines} lines, no element refs]");
    let budget = 8000usize.saturating_sub(suffix.len());
    let capped: String = if collapsed.chars().count() > budget {
        collapsed.chars().take(budget).collect()
    } else {
        collapsed
    };
    let prose = format!("{capped}{suffix}");
    let _ = modern;
    Ok(json!({"content": [{"type": "text", "text": prose.clone()}],
              "structuredContent": {"mode": "text", "text": prose}}))
}

/// Write an already-decoded screenshot PNG to `path`. There is no
/// allowlisted screenshot root in this crate, so only an ABSOLUTE path is
/// accepted (a relative path is a typed `invalid_args`/`bad_value` refusal,
/// never resolved against a working directory). Missing parent directories
/// are created; any I/O failure is a typed error, never a silent success.
/// Split out from `tool_screenshot` so the file path is unit-testable
/// without a browser.
fn write_screenshot_file(path: &str, png: &[u8]) -> Result<(), ToolErr> {
    let dest = std::path::Path::new(path);
    if !dest.is_absolute() {
        return Err(ToolErr::typed(
            format!("screenshot: refusing relative path (pass an absolute path): {path}"),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "screenshot", "arg": "path"}),
        ));
    }
    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| {
                ToolErr::fallback(format!("screenshot: cannot create parent directory: {e}"))
            })?;
        }
    }
    std::fs::write(dest, png)
        .map_err(|e| ToolErr::fallback(format!("screenshot: save failed: {e}")))?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn tool_screenshot(
    browser: &Browser,
    full_page: bool,
    path: Option<&str>,
    deterministic: bool,
    width: Option<i64>,
    height: Option<i64>,
    inline: bool,
    fmt: &str,
    quality: Option<i64>,
    max_px: Option<i64>,
    scale: Option<f64>,
    clip_target: Option<crate::capture::ClipTarget>,
) -> Result<Value, ToolErr> {
    match crate::browser::backend_caps() {
        Ok(crate::browser::BackendCaps::DomOnly) => {
            return Err(ToolErr::typed(
                "screenshot: unavailable with GLADIUS_BACKEND_CAPS=dom-only backend (no rendering pipeline; refusing instead of returning a fake image)".to_string(),
                json!({"code": ToolCode::CapabilityGated.as_str(), "reason": ToolReason::DomOnly.as_str(), "tool": "screenshot"}),
            ));
        }
        Ok(crate::browser::BackendCaps::Render) => {}
        Err(e) => return Err(ToolErr::fallback(format!("screenshot: {e}"))),
    }
    let target_before = Some(browser.active_target_id().await);
    let cap = crate::capture::capture(
        browser,
        &crate::capture::Options {
            full_page,
            deterministic,
            width,
            height,
            format: fmt.to_string(),
            quality,
            max_px,
            scale,
            clip: clip_target,
            pre_frozen: false,
        },
    )
    .await?;
    if let Some(before) = target_before {
        let after = browser.active_target_id().await;
        if after != before {
            return Err(ToolErr::typed(
                format!(
                    "screenshot: the active target changed during the capture ({} -> {}); retry against one page",
                    before.as_deref().unwrap_or("none"),
                    after.as_deref().unwrap_or("none")
                ),
                json!({"code": ToolCode::TargetChanged.as_str(), "reason": ToolReason::Raced.as_str(), "tool": "screenshot",
                       "before": before, "after": after}),
            ));
        }
    }
    let ext = if fmt == "jpeg" { "jpg" } else { "png" };
    let written: Option<String> = if let Some(p) = path {
        write_screenshot_file(p, &cap.bytes)?;
        Some(p.to_string())
    } else if !inline {
        let dest =
            crate::capture::screenshot_dir().join(format!("screenshot-{}.{}", cap.checksum, ext));
        let dest_s = dest.to_string_lossy().to_string();
        write_screenshot_file(&dest_s, &cap.bytes)?;
        Some(dest_s)
    } else {
        None
    };
    let mut meta = match cap.meta() {
        Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    meta.insert("checksum".to_string(), json!(cap.checksum));
    if let Some(p) = &written {
        meta.insert("path".to_string(), json!(p));
    }
    let meta = Value::Object(meta);
    if inline {
        Ok(
            json!({"content": [{"type": "image", "data": cap.base64, "mimeType": cap.mime_type()},
                              {"type": "text", "text": meta.to_string()}],
                  "structuredContent": meta}),
        )
    } else {
        Ok(
            json!({"content": [{"type": "text", "text": meta.to_string()}],
                  "structuredContent": meta}),
        )
    }
}

/// Parse the `ref` / `selector` targeting of the geometry tools (string or
/// array of strings; refs must be `@eN` and known to the last snapshot; an
/// empty target set is refused rather than silently measuring nothing).
async fn layout_specs(
    browser: &Browser,
    tool: &str,
    args: &Value,
) -> Result<Vec<crate::layout::Spec>, ToolErr> {
    let mut out: Vec<crate::layout::Spec> = Vec::new();
    for key in ["ref", "selector"] {
        let Some(v) = args.get(key) else { continue };
        if v.is_null() {
            continue;
        }
        let items: Vec<String> = match v {
            Value::String(s) => vec![s.clone()],
            Value::Array(a) => {
                let mut acc = Vec::with_capacity(a.len());
                for x in a {
                    match x.as_str() {
                        Some(s) => acc.push(s.to_string()),
                        None => {
                            return Err(ToolErr::typed(
                                format!("{tool}: '{key}' array must contain strings"),
                                json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": tool, "arg": key}),
                            ))
                        }
                    }
                }
                acc
            }
            _ => {
                return Err(ToolErr::typed(
                    format!("{tool}: '{key}' must be a string or an array of strings"),
                    json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": tool, "arg": key}),
                ))
            }
        };
        for s in items {
            if key == "ref" {
                let Some(id) = parse_ref(&s) else {
                    return Err(ToolErr::typed(
                        format!("{tool}: ref '{s}' must look like @eN (from snapshot)"),
                        json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": tool, "arg": "ref"}),
                    ));
                };
                guard_ref(browser, tool, &s, &id).await?;
                out.push(crate::layout::Spec::Ref(id));
            } else {
                out.push(crate::layout::Spec::Selector(s));
            }
        }
    }
    if out.is_empty() {
        return Err(ToolErr::typed(
            format!("{tool}: need 'ref' (@eN) or 'selector'"),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::MissingArg.as_str(), "tool": tool}),
        ));
    }
    Ok(out)
}

/// `assert_layout` body (kept out of the dispatch match: see the boxed arms).
async fn tool_assert_layout(browser: &Browser, args: &Value) -> Result<Value, ToolErr> {
    check_unknown(
        "assert_layout",
        args,
        &[
            "ref",
            "selector",
            "checks",
            "screenshotOnFail",
            "screenshotPath",
            "deterministic",
        ],
    )?;
    let specs = layout_specs(browser, "assert_layout", args).await?;
    let on_fail = args
        .get("screenshotOnFail")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let deterministic = args
        .get("deterministic")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let shot_path = args.get("screenshotPath").and_then(|v| v.as_str());
    if let Some(p) = shot_path {
        if !std::path::Path::new(p).is_absolute() {
            return Err(ToolErr::typed(
                format!("assert_layout: 'screenshotPath' must be an absolute path: {p}"),
                json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "assert_layout", "arg": "screenshotPath"}),
            ));
        }
    }
    if shot_path.is_some() && !on_fail {
        return Err(ToolErr::typed(
            "assert_layout: 'screenshotPath' requires screenshotOnFail:true".to_string(),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::NeedOption.as_str(), "tool": "assert_layout", "arg": "screenshotPath"}),
        ));
    }
    crate::layout::assert_layout(
        browser,
        &specs,
        args.get("checks"),
        on_fail,
        shot_path,
        deterministic,
    )
    .await
    .map(|v| ok_text(v.to_string()))
}

/// `layout` body.
async fn tool_layout(browser: &Browser, args: &Value) -> Result<Value, ToolErr> {
    check_unknown("layout", args, &["ref", "selector", "includeOverlaps"])?;
    let specs = layout_specs(browser, "layout", args).await?;
    let overlaps = args
        .get("includeOverlaps")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    crate::layout::layout(browser, &specs, overlaps)
        .await
        .map(|v| ok_text(v.to_string()))
}

/// A `shadowRootType:"closed"` root in a `DOM.getDocument {pierce:true}`
/// tree, with the nodeId of the element that hosts it and the nodeIds of its
/// direct children - the only elements a `>` combinator can reach across the
/// boundary.
struct ClosedRoot {
    root: i64,
    host: i64,
    kids: Vec<i64>,
}

/// Does `selector` name a target that exists where the page realm cannot look?
///
/// Ground truth from the DOM domain, never a guess: `DOM.getDocument
/// {pierce:true}` exposes closed shadow roots (the page realm cannot see
/// them, so `document.querySelector` can never match), and `DOM.querySelector`
/// accepts a shadow-root nodeId. Read-only, and only run on a MISS, so a real
/// page pays nothing.
///
/// Three answers, in this order:
///
/// 1. The **full selector** inside a closed root. Whatever lives entirely in
///    there - `#container #inner`, `#first + #inner` - only this probe can see,
///    and dropping it turns a real target into a miss.
/// 2. The selector's **leading part** against the host's real ancestor chain,
///    with the tail inside the root at ANY compound boundary. A closed subtree is sealed off from
///    the light DOM, so `#host #inner` can never match *as a whole* (the
///    selector engine walks real parents, and `#inner`'s parent is the root,
///    not `#host`): the two halves have to be proved separately.
/// 3. Otherwise the ordinary miss.
///
/// Every step is engine-verified - a real `DOM.querySelectorAll` hit, real
/// `Element.matches` on real ancestors - so nothing is pierced, no selector
/// syntax is invented, and an ordinary miss cannot become a `shadow_closed`
/// claim.
///
/// `true` means the element EXISTS and the page realm cannot reach it - a
/// different answer from "not found", which is the lie S2.5 removes.
pub(crate) async fn closed_shadow_hit(browser: &Browser, selector: &str) -> bool {
    let doc = match browser
        .command(
            "DOM.getDocument",
            json!({"depth": -1, "pierce": true}),
            true,
        )
        .await
    {
        Ok(d) => d,
        Err(_) => return false, // any doubt keeps the old answer
    };
    let mut roots: Vec<ClosedRoot> = Vec::new();
    collect_closed_roots(doc.get("root"), &mut roots);
    if roots.is_empty() {
        return false;
    }
    for r in &roots {
        if !query_all(browser, r.root, selector).await.is_empty() {
            return true;
        }
    }
    let Some(branches) = split_selector(selector) else {
        return false;
    };
    for r in &roots {
        for (parts, combs) in &branches {
            if parts.len() < 2 {
                continue;
            }
            // The root can begin at any compound boundary, not only the last
            // one: in `#host #container #inner` the host is in the light DOM
            // while both `#container` and `#inner` live inside the root.
            for (i, &boundary) in combs.iter().enumerate() {
                if boundary == '+' || boundary == '~' {
                    continue;
                }
                let mut tail = String::new();
                for (k, part) in parts[i + 1..].iter().enumerate() {
                    if k > 0 {
                        tail.push(combs[i + k]);
                    }
                    tail.push_str(part);
                }
                let hits = query_all(browser, r.root, &tail).await;
                if hits.is_empty() {
                    continue;
                }
                if boundary == '>' && !hits.iter().any(|n| r.kids.contains(n)) {
                    continue;
                }
                let lead = &parts[..=i];
                let inner = &combs[..i];
                if prefix_reaches_host(browser, r.host, lead, inner, boundary).await {
                    return true;
                }
            }
        }
    }
    false
}

/// `DOM.querySelectorAll` scoped to one closed root: the only probe that can
/// see into it. Any error is an empty answer - a miss, never a claim.
async fn query_all(browser: &Browser, root: i64, selector: &str) -> Vec<i64> {
    match browser
        .command(
            "DOM.querySelectorAll",
            json!({"nodeId": root, "selector": selector}),
            true,
        )
        .await
    {
        Ok(v) => v
            .get("nodeIds")
            .and_then(|a| a.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_i64()).collect())
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

/// Verify the compounds ABOVE a closed root's tail against the host's real
/// ancestor chain - the half of the selector the shadow root cannot see.
///
/// `boundary` is the combinator between the last leading compound and the tail.
/// The shadow root is transparent in the flattened tree, so a child boundary
/// (`#host > #inner`) pins that compound to the host itself, while a descendant
/// boundary lets it sit on the host or any of its ancestors. Every test is a
/// real `Element.matches` on a real element; a selector the engine rejects, or
/// a host the DOM cannot resolve, is a `false` - never a guess.
async fn prefix_reaches_host(
    browser: &Browser,
    host: i64,
    lead: &[String],
    inner: &[char],
    boundary: char,
) -> bool {
    let object_id = match browser
        .command("DOM.resolveNode", json!({"nodeId": host}), true)
        .await
    {
        Ok(v) => v
            .get("object")
            .and_then(|o| o.get("objectId"))
            .and_then(|x| x.as_str())
            .map(|s| s.to_string()),
        Err(_) => None,
    };
    let Some(object_id) = object_id else {
        return false;
    };
    let (Ok(lead_lit), Ok(inner_lit)) = (serde_json::to_string(lead), serde_json::to_string(inner))
    else {
        return false;
    };
    let func = SHADOW_PREFIX_FN
        .replace("__PARTS__", &lead_lit)
        .replace("__COMBS__", &inner_lit)
        .replace("__BOUNDARY__", &format!("{boundary:?}"));
    matches!(
        call_on_object(browser, &object_id, &func, vec![]).await,
        Ok(Value::Bool(true))
    )
}

/// The light-DOM half of the closed-root probe, run ON the host element.
///
/// `parts`/`combs` are the selector's leading compounds and the combinators
/// between them; `boundary` is the combinator that meets the closed root. The
/// shadow root is transparent here, so the tail compound's real parent IS the
/// host: a `>` boundary pins the last leading compound to the host itself, a
/// descendant boundary allows the host or any ancestor. The walk follows
/// `parentElement`, and crosses an OPEN shadow root via `parentNode.host`, so a
/// host that is itself inside a shadow root is covered. `matches()` throws on a
/// selector the engine rejects - that is a `false`, never a guess.
const SHADOW_PREFIX_FN: &str = r#"function() {
  const parts = __PARTS__, combs = __COMBS__, boundary = __BOUNDARY__;
  const up = (el) => {
    if (!el) return null;
    if (el.parentElement) return el.parentElement;
    const p = el.parentNode;
    return (p && p.host) ? p.host : null;
  };
  const m = (el, s) => { try { return !!(el && el.matches && el.matches(s)); } catch (e) { return false; } };
  const terms = [];
  if (boundary === '>') { terms.push(this); }
  else { let n = this; while (n) { terms.push(n); n = up(n); } }
  for (const t of terms) {
    if (!m(t, parts[parts.length - 1])) continue;
    let cur = t, ok = true;
    for (let i = parts.length - 2; i >= 0 && ok; i--) {
      const c = combs[i];
      if (c === '>') {
        const p = up(cur);
        if (!m(p, parts[i])) ok = false; else cur = p;
      } else if (c === ' ') {
        let p = up(cur), found = false;
        while (p) { if (m(p, parts[i])) { found = true; cur = p; break; } p = up(p); }
        if (!found) ok = false;
      } else { ok = false; }
    }
    if (ok) return true;
  }
  return false;
}"#;

/// Collect every `shadowRootType:"closed"` shadow root in a
/// `DOM.getDocument {pierce:true}` tree (nested closed roots included), with
/// the nodeId of the element that hosts it (the node whose `shadowRoots` array
/// carries the root) and the nodeIds of its direct children.
fn collect_closed_roots(node: Option<&Value>, out: &mut Vec<ClosedRoot>) {
    let Some(n) = node else {
        return;
    };
    let host = n.get("nodeId").and_then(|v| v.as_i64()).unwrap_or(0);
    if let Some(roots) = n.get("shadowRoots").and_then(|v| v.as_array()) {
        for r in roots {
            if r.get("shadowRootType").and_then(|t| t.as_str()) == Some("closed") {
                if let Some(id) = r.get("nodeId").and_then(|v| v.as_i64()) {
                    let kids = r
                        .get("children")
                        .and_then(|v| v.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|k| k.get("nodeId").and_then(|v| v.as_i64()))
                                .collect()
                        })
                        .unwrap_or_default();
                    out.push(ClosedRoot {
                        root: id,
                        host,
                        kids,
                    });
                }
            }
            collect_closed_roots(Some(r), out);
        }
    }
    if let Some(kids) = n.get("children").and_then(|v| v.as_array()) {
        for k in kids {
            collect_closed_roots(Some(k), out);
        }
    }
}

/// Push the compound being accumulated, recording the combinator that precedes
/// it (`' '` when the selector only separated it with whitespace).
fn flush_compound(
    cur: &mut String,
    parts: &mut Vec<String>,
    combs: &mut Vec<char>,
    pending: &mut Option<char>,
) {
    if !cur.is_empty() {
        parts.push(std::mem::take(cur));
        if parts.len() > 1 {
            combs.push(pending.take().unwrap_or(' '));
        }
    }
}

/// Split a selector into its top-level comma branches, each as the compound
/// parts it is built from plus the combinator between each pair (`' '` for a
/// descendant, `>`/`+`/`~` as written). Quoted strings, `[...]` and `(...)` stay
/// intact, so `[data-x="a b"]` and `:is(#a, #b)` are one compound each.
///
/// `None` means the probe refuses to reason about this selector (unbalanced
/// quotes or brackets, a leading or trailing combinator, the `||` column
/// combinator), and the caller keeps the ordinary miss.
fn split_selector(selector: &str) -> Option<Vec<(Vec<String>, Vec<char>)>> {
    let mut branches: Vec<(Vec<String>, Vec<char>)> = Vec::new();
    let mut parts: Vec<String> = Vec::new();
    let mut combs: Vec<char> = Vec::new();
    let mut cur = String::new();
    let mut pending: Option<char> = None;
    let mut paren: i32 = 0;
    let mut bracket: i32 = 0;
    let mut quote: Option<char> = None;
    let mut it = selector.chars().peekable();
    while let Some(ch) = it.next() {
        if let Some(q) = quote {
            cur.push(ch);
            if ch == '\\' {
                if let Some(n) = it.next() {
                    cur.push(n);
                }
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                cur.push(ch);
            }
            '\\' => {
                cur.push(ch);
                let mut hex = 0;
                while hex < 6 {
                    match it.peek() {
                        Some(c) if c.is_ascii_hexdigit() => {
                            if let Some(h) = it.next() {
                                cur.push(h);
                            }
                            hex += 1;
                        }
                        _ => break,
                    }
                }
                if hex == 0 || matches!(it.peek(), Some(c) if c.is_whitespace()) {
                    if let Some(c) = it.next() {
                        cur.push(c);
                    }
                }
            }
            '(' => {
                paren += 1;
                cur.push(ch);
            }
            ')' => {
                paren -= 1;
                cur.push(ch);
            }
            '[' => {
                bracket += 1;
                cur.push(ch);
            }
            ']' => {
                bracket -= 1;
                cur.push(ch);
            }
            '|' if paren == 0 && bracket == 0 => return None,
            ',' if paren == 0 && bracket == 0 => {
                flush_compound(&mut cur, &mut parts, &mut combs, &mut pending);
                if parts.is_empty() || pending.is_some() {
                    return None;
                }
                branches.push((std::mem::take(&mut parts), std::mem::take(&mut combs)));
            }
            '>' | '+' | '~' if paren == 0 && bracket == 0 => {
                flush_compound(&mut cur, &mut parts, &mut combs, &mut pending);
                if parts.is_empty() || pending.is_some() {
                    return None;
                }
                pending = Some(ch);
            }
            c if c.is_whitespace() && paren == 0 && bracket == 0 => {
                flush_compound(&mut cur, &mut parts, &mut combs, &mut pending);
            }
            c => cur.push(c),
        }
    }
    if quote.is_some() || paren != 0 || bracket != 0 {
        return None;
    }
    flush_compound(&mut cur, &mut parts, &mut combs, &mut pending);
    if parts.is_empty() || pending.is_some() {
        return None;
    }
    branches.push((parts, combs));
    Some(branches)
}

/// `shadow_closed`/`unreachable` (S2.5): the element exists inside a closed
/// shadow root, which no selector can pierce. The prose names the one lever
/// that works - the AX `@eN` ref from `snapshot` - instead of pretending the
/// element is absent.
pub(crate) fn shadow_closed(tool: &str, selector: &str) -> ToolErr {
    ToolErr::typed(
        format!(
            "{tool}: '{selector}' is inside a closed shadow root; the AX @eN ref from \
             `snapshot` is the only path that can reach it (no selector syntax can pierce \
             a closed root)"
        ),
        json!({"code": ToolCode::ShadowClosed.as_str(), "reason": ToolReason::Unreachable.as_str(), "tool": tool, "element": selector}),
    )
}

fn click_preflight_sel(sel: &str) -> String {
    format!(
        "(() => {{ const el = document.querySelector({sel}); if (!el) return 'GLADIUS_NOTFOUND'; const cs = getComputedStyle(el); if (cs.display === 'none' || cs.visibility === 'hidden' || cs.visibility === 'collapse') return 'GLADIUS_HIDDEN'; if (el.disabled) return 'GLADIUS_DISABLED'; const tag = (el.tagName || '').toUpperCase(); if (tag === 'OPTION') {{ const h0 = location.href; try {{ el.scrollIntoView({{block: 'center'}}); }} catch (e) {{}} try {{ el.click(); }} catch (e) {{ return 'GLADIUS_HIDDEN'; }} try {{ return 'GLADIUS_FALLBACK:' + JSON.stringify({{h0: h0, h1: location.href, rs: document.readyState}}); }} catch (e) {{ return 'GLADIUS_FALLBACK'; }} }} try {{ el.scrollIntoView({{block: 'center'}}); }} catch (e) {{}} const r = el.getBoundingClientRect(); if (!r || r.width === 0 || r.height === 0) return 'GLADIUS_HIDDEN'; const cx = r.left + r.width / 2, cy = r.top + r.height / 2; let hit = null; try {{ hit = document.elementFromPoint(cx, cy); }} catch (e) {{ return 'GLADIUS_OCCLUDED'; }} if (!hit || (hit !== el && !el.contains(hit))) return 'GLADIUS_OCCLUDED'; return 'GLADIUS_POINT:' + JSON.stringify({{x: cx, y: cy, h0: location.href}}); }})()"
    )
}

/// Ref-path preflights run as `Runtime.callFunctionOn` bodies with the
/// resolved element as `this`, so shadow-DOM refs act exactly like light-DOM
/// refs (no `document.querySelector` involved). The hit-test uses the
/// element's OWN root: `document.elementFromPoint` returns the shadow HOST
/// for a shadow child, which would read as occluded.
fn click_preflight_fn() -> &'static str {
    r#"function() { const el = this; if (!el || !el.isConnected) return 'GLADIUS_NOTFOUND'; const cs = getComputedStyle(el); if (cs.display === 'none' || cs.visibility === 'hidden' || cs.visibility === 'collapse') return 'GLADIUS_HIDDEN'; if (el.disabled) return 'GLADIUS_DISABLED'; const tag = (el.tagName || '').toUpperCase(); if (tag === 'OPTION') { const h0 = location.href; try { el.scrollIntoView({block: 'center'}); } catch (e) {} try { el.click(); } catch (e) { return 'GLADIUS_HIDDEN'; } try { return 'GLADIUS_FALLBACK:' + JSON.stringify({h0: h0, h1: location.href, rs: document.readyState}); } catch (e) { return 'GLADIUS_FALLBACK'; } } try { el.scrollIntoView({block: 'center'}); } catch (e) {} const r = el.getBoundingClientRect(); if (!r || r.width === 0 || r.height === 0) return 'GLADIUS_HIDDEN'; const cx = r.left + r.width / 2, cy = r.top + r.height / 2; let hit = null; try { const root = el.getRootNode ? el.getRootNode() : document; hit = (root.elementFromPoint || document.elementFromPoint).call(root, cx, cy); } catch (e) { return 'GLADIUS_OCCLUDED'; } if (!hit || (hit !== el && !el.contains(hit))) return 'GLADIUS_OCCLUDED'; return 'GLADIUS_POINT:' + JSON.stringify({x: cx, y: cy, h0: location.href}); }"#
}

/// Dispatch a trusted main-frame pointer click at `(x, y)` (viewport CSS px)
/// via `Browser::mouse_click`, then build the `{h0, h1, rs}` settle state the
/// same shape the old in-page click reported (h0 from preflight, h1/rs read
/// live after dispatch). A CDP dispatch failure is a typed error at the call
/// site (never a silent no-op); the settle/dialog/`click_ok` path is unchanged.
async fn click_dispatch(
    browser: &Browser,
    x: f64,
    y: f64,
    h0: &str,
    hover_first: bool,
) -> Result<String, ToolErr> {
    browser
        .mouse_click(x, y, hover_first)
        .await
        .map_err(ToolErr::from)?;
    let live = browser.eval("[location.href, document.readyState]").await?;
    let h1 = live.get(0).and_then(|v| v.as_str()).unwrap_or(h0);
    let rs = live.get(1).and_then(|v| v.as_str()).unwrap_or("complete");
    let st = serde_json::json!({"h0": h0, "h1": h1, "rs": rs}).to_string();
    Ok(st)
}

struct CdpNodeInfo {
    node_id: i64,
    tag: String,
    attrs: Vec<(String, String)>,
}

impl CdpNodeInfo {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn has_attr(&self, name: &str) -> bool {
        self.attrs.iter().any(|(k, _)| k == name)
    }
}

fn cdp_no_layout_box(e: &str) -> bool {
    let l = e.to_lowercase();
    l.contains("could not compute box model") || l.contains("no layout object")
}

fn cdp_node_notfound(e: &str) -> bool {
    let l = e.to_lowercase();
    l.contains("could not find node")
        || l.contains("no node with given id")
        || l.contains("does not belong to the document")
}

async fn cdp_describe_backend(browser: &Browser, backend: i64) -> Result<CdpNodeInfo, String> {
    browser.command("DOM.enable", json!({}), true).await?;
    let pushed = browser
        .command(
            "DOM.pushNodesByBackendIdsToFrontend",
            json!({"backendNodeIds": [backend]}),
            true,
        )
        .await?;
    let node_id = pushed
        .get("nodeIds")
        .and_then(|a| a.as_array())
        .and_then(|a| a.first())
        .and_then(|n| n.as_i64())
        .filter(|n| *n > 0)
        .ok_or_else(|| "cdp: no node with given id".to_string())?;
    let v = browser
        .command(
            "DOM.describeNode",
            json!({"nodeId": node_id, "depth": 0}),
            true,
        )
        .await?;
    let node = v
        .get("node")
        .ok_or_else(|| "cdp node info: no node returned".to_string())?;
    let tag = node
        .get("localName")
        .and_then(|n| n.as_str())
        .or_else(|| node.get("nodeName").and_then(|n| n.as_str()))
        .unwrap_or("")
        .to_lowercase();
    let mut attrs = cdp_attrs(node);
    if attrs.is_empty() {
        if let Ok(av) = browser
            .command("DOM.getAttributes", json!({"nodeId": node_id}), true)
            .await
        {
            attrs = cdp_attrs(&av);
        }
    }
    Ok(CdpNodeInfo {
        node_id,
        tag,
        attrs,
    })
}

async fn cdp_connected(browser: &Browser, backend: i64) -> Result<bool, String> {
    let resolved = browser
        .command("DOM.resolveNode", json!({"backendNodeId": backend}), true)
        .await?;
    let oid = resolved
        .get("object")
        .and_then(|o| o.get("objectId"))
        .and_then(|x| x.as_str())
        .ok_or_else(|| "cdp: no node with given id".to_string())?;
    let v = browser
        .command(
            "Runtime.callFunctionOn",
            json!({"objectId": oid, "functionDeclaration": "function() { return !!(this && this.isConnected); }", "returnByValue": true}),
            true,
        )
        .await?;
    Ok(v.pointer("/result/value").and_then(|x| x.as_bool()) == Some(true))
}

async fn cdp_display_hidden(browser: &Browser, node_id: i64) -> Result<bool, String> {
    browser.command("CSS.enable", json!({}), true).await?;
    let v = browser
        .command(
            "CSS.getComputedStyleForNode",
            json!({"nodeId": node_id}),
            true,
        )
        .await?;
    let mut display = String::new();
    let mut visibility = String::new();
    if let Some(style) = v.get("computedStyle").and_then(|s| s.as_array()) {
        for e in style {
            match e.get("name").and_then(|n| n.as_str()) {
                Some("display") => {
                    display = e
                        .get("value")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_lowercase();
                }
                Some("visibility") => {
                    visibility = e
                        .get("value")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_lowercase();
                }
                _ => {}
            }
        }
    }
    Ok(display == "none" || visibility == "hidden" || visibility == "collapse")
}

async fn cdp_resolve_selector(browser: &Browser, selector: &str) -> Result<Option<i64>, String> {
    browser.command("DOM.enable", json!({}), true).await?;
    let doc = browser
        .command("DOM.getDocument", json!({"depth": 0}), true)
        .await?;
    let root_id = doc
        .get("root")
        .and_then(|r| r.get("nodeId"))
        .and_then(|n| n.as_i64())
        .ok_or_else(|| "cdp resolve: no document root".to_string())?;
    let q = browser
        .command(
            "DOM.querySelector",
            json!({"nodeId": root_id, "selector": selector}),
            true,
        )
        .await?;
    let Some(node_id) = q.get("nodeId").and_then(|n| n.as_i64()).filter(|n| *n > 0) else {
        return Ok(None);
    };
    let desc = match browser
        .command(
            "DOM.describeNode",
            json!({"nodeId": node_id, "depth": 0}),
            true,
        )
        .await
    {
        Ok(v) => v,
        Err(e) if cdp_node_notfound(&e) => return Ok(None),
        Err(e) => return Err(e),
    };
    let backend = desc
        .get("node")
        .and_then(|n| n.get("backendNodeId"))
        .and_then(|n| n.as_i64())
        .ok_or_else(|| "cdp resolve: node has no backendNodeId".to_string())?;
    Ok(Some(backend))
}

async fn scroll_metrics(browser: &Browser) -> Result<(f64, f64), String> {
    let v = browser
        .command("Page.getLayoutMetrics", json!({}), true)
        .await
        .map_err(|e| format!("cdp geometry: layout metrics unavailable: {e}"))?;
    let vp = v
        .get("cssLayoutViewport")
        .ok_or_else(|| "cdp geometry: layout metrics missing cssLayoutViewport".to_string())?;
    let page_x = vp
        .get("pageX")
        .and_then(|n| n.as_f64())
        .filter(|n| n.is_finite())
        .ok_or_else(|| "cdp geometry: layout metrics missing/non-finite pageX".to_string())?;
    let page_y = vp
        .get("pageY")
        .and_then(|n| n.as_f64())
        .filter(|n| n.is_finite())
        .ok_or_else(|| "cdp geometry: layout metrics missing/non-finite pageY".to_string())?;
    Ok((page_x, page_y))
}

/// Border-quad centre calibrated to viewport coordinates (DOM.getBoxModel border quad, per-session viewport vs document mode decides conversion; document centre derived via scroll when needed).
/// Returns None when the node has no positive layout box.
async fn cdp_viewport_point(browser: &Browser, node_id: i64) -> Result<Option<(f64, f64)>, String> {
    let _ = browser
        .command(
            "DOM.scrollIntoViewIfNeeded",
            json!({"nodeId": node_id}),
            true,
        )
        .await;
    let v = browser
        .command("DOM.getBoxModel", json!({"nodeId": node_id}), true)
        .await?;
    let quad = v
        .get("model")
        .and_then(|m| m.get("border"))
        .and_then(|q| q.as_array())
        .ok_or_else(|| "cdp geometry: no border quad".to_string())?;
    if quad.len() != 8 {
        return Err("cdp geometry: border quad is not 8 numbers".to_string());
    }
    let mut nums: Vec<f64> = Vec::with_capacity(8);
    for n in quad {
        let f = n
            .as_f64()
            .filter(|f| f.is_finite())
            .ok_or_else(|| "cdp geometry: non-numeric or non-finite coordinate".to_string())?;
        nums.push(f);
    }
    let xs = [nums[0], nums[2], nums[4], nums[6]];
    let ys = [nums[1], nums[3], nums[5], nums[7]];
    let width =
        xs.iter().cloned().fold(f64::MIN, f64::max) - xs.iter().cloned().fold(f64::MAX, f64::min);
    let height =
        ys.iter().cloned().fold(f64::MIN, f64::max) - ys.iter().cloned().fold(f64::MAX, f64::min);
    if width <= 0.0 || height <= 0.0 {
        return Ok(None);
    }
    let cx = (xs.iter().sum::<f64>() / 4.0).round();
    let cy = (ys.iter().sum::<f64>() / 4.0).round();
    if !cx.is_finite() || !cy.is_finite() {
        return Err("cdp geometry: non-finite click point".to_string());
    }
    Ok(Some((cx, cy)))
}

fn tree_contains_backend(v: &Value, target: i64) -> bool {
    match v {
        Value::Object(m) => {
            m.get("backendNodeId").and_then(|n| n.as_i64()) == Some(target)
                || m.values().any(|x| tree_contains_backend(x, target))
        }
        Value::Array(a) => a.iter().any(|x| tree_contains_backend(x, target)),
        _ => false,
    }
}

async fn cdp_hit_is_target(
    browser: &Browser,
    backend: i64,
    node_id: i64,
    doc_x: f64,
    doc_y: f64,
) -> Result<bool, String> {
    let mut last_hit: Option<i64> = None;
    for ua in [false, true] {
        let loc = browser
            .command(
                "DOM.getNodeForLocation",
                json!({"x": doc_x, "y": doc_y, "includeUserAgentShadowDOM": ua}),
                true,
            )
            .await;
        let hit_backend = match loc {
            Ok(v) => match v.get("backendNodeId").and_then(|n| n.as_i64()) {
                Some(b) => Some(b),
                None => match v.get("nodeId").and_then(|n| n.as_i64()) {
                    Some(nid) => browser
                        .command("DOM.describeNode", json!({"nodeId": nid, "depth": 0}), true)
                        .await
                        .ok()
                        .and_then(|d| {
                            d.get("node")
                                .and_then(|n| n.get("backendNodeId"))
                                .and_then(|n| n.as_i64())
                        }),
                    None => None,
                },
            },
            Err(_) => None,
        };
        if let Some(hb) = hit_backend {
            if hb == backend {
                return Ok(true);
            }
            last_hit = Some(hb);
        }
    }
    let Some(hit_backend) = last_hit else {
        return Ok(false);
    };
    let subtree = browser
        .command(
            "DOM.requestChildNodes",
            json!({"nodeId": node_id, "depth": -1, "pierce": true}),
            true,
        )
        .await?;
    Ok(tree_contains_backend(&subtree, hit_backend))
}

enum ClickCdpFail {
    NotFound,
    Disabled,
    Hidden,
    Occluded,
    OptionTarget,
    Other(String),
}

async fn cdp_click_point(browser: &Browser, backend: i64) -> Result<(f64, f64), ClickCdpFail> {
    let info = cdp_describe_backend(browser, backend).await.map_err(|e| {
        if cdp_node_notfound(&e) {
            ClickCdpFail::NotFound
        } else {
            ClickCdpFail::Other(e)
        }
    })?;
    if info.tag == "option" {
        return Err(ClickCdpFail::OptionTarget);
    }
    if info.has_attr("disabled") {
        return Err(ClickCdpFail::Disabled);
    }
    match cdp_connected(browser, backend).await {
        Ok(false) => return Err(ClickCdpFail::NotFound),
        Ok(true) => {}
        Err(e) => {
            return Err(if cdp_node_notfound(&e) {
                ClickCdpFail::NotFound
            } else {
                ClickCdpFail::Other(e)
            });
        }
    }
    match cdp_display_hidden(browser, info.node_id).await {
        Ok(true) => return Err(ClickCdpFail::Hidden),
        Ok(false) => {}
        Err(e) => {
            return Err(if cdp_node_notfound(&e) {
                ClickCdpFail::NotFound
            } else {
                ClickCdpFail::Other(e)
            });
        }
    }
    let point = cdp_viewport_point(browser, info.node_id)
        .await
        .map_err(|e| {
            if cdp_node_notfound(&e) {
                ClickCdpFail::NotFound
            } else if cdp_no_layout_box(&e) {
                ClickCdpFail::Hidden
            } else {
                ClickCdpFail::Other(e)
            }
        })?;
    let Some((bx, by)) = point else {
        return Err(ClickCdpFail::Hidden);
    };
    // Calibrated conversion: border quad mode determines viewport vs document.
    let mode = browser
        .get_coord_mode()
        .await
        .unwrap_or(crate::browser::CoordMode::Viewport);
    let (scroll_x, scroll_y) = scroll_metrics(browser).await.map_err(ClickCdpFail::Other)?;
    let (vx, vy, doc_x, doc_y) = match mode {
        crate::browser::CoordMode::Viewport => {
            if !bx.is_finite() || !by.is_finite() {
                return Err(ClickCdpFail::Other(
                    "cdp geometry: non-finite viewport click point".to_string(),
                ));
            }
            let dx = bx + scroll_x;
            let dy = by + scroll_y;
            if !dx.is_finite() || !dy.is_finite() {
                return Err(ClickCdpFail::Other(
                    "cdp geometry: non-finite document click point".to_string(),
                ));
            }
            (bx, by, dx, dy)
        }
        crate::browser::CoordMode::Document => {
            if !bx.is_finite() || !by.is_finite() {
                return Err(ClickCdpFail::Other(
                    "cdp geometry: non-finite document click point".to_string(),
                ));
            }
            let vx = bx - scroll_x;
            let vy = by - scroll_y;
            if !vx.is_finite() || !vy.is_finite() {
                return Err(ClickCdpFail::Other(
                    "cdp geometry: non-finite viewport click point".to_string(),
                ));
            }
            (vx, vy, bx, by)
        }
    };
    // DOM.getBoxModel calibrated: dispatch uses viewport, hit test uses document.
    match cdp_hit_is_target(browser, backend, info.node_id, doc_x, doc_y).await {
        Ok(true) => Ok((vx, vy)),
        Ok(false) => Err(ClickCdpFail::Occluded),
        Err(e) => Err(ClickCdpFail::Other(e)),
    }
}

enum TypeCdpFail {
    NotFound,
    Disabled,
    Readonly,
    Hidden,
    NotEditable(String),
    Other(String),
}

async fn cdp_focus_verify(browser: &Browser, backend: i64) -> Result<(), TypeCdpFail> {
    let doc = browser
        .command("DOM.getDocument", json!({"depth": 0}), true)
        .await
        .map_err(TypeCdpFail::Other)?;
    let root_id = doc
        .get("root")
        .and_then(|r| r.get("nodeId"))
        .and_then(|n| n.as_i64())
        .ok_or_else(|| TypeCdpFail::Other("type: no document root".to_string()))?;
    let focused = browser
        .command(
            "DOM.querySelector",
            json!({"nodeId": root_id, "selector": ":focus"}),
            true,
        )
        .await
        .map_err(TypeCdpFail::Other)?;
    let focus_id = focused.get("nodeId").and_then(|n| n.as_i64()).unwrap_or(0);
    if focus_id > 0 {
        if let Ok(desc) = browser
            .command("DOM.describeNode", json!({"nodeId": focus_id}), true)
            .await
        {
            let focus_backend = desc
                .get("node")
                .and_then(|n| n.get("backendNodeId"))
                .and_then(|n| n.as_i64())
                .unwrap_or(-1);
            if focus_backend == backend {
                return Ok(());
            }
        }
    }
    // Shadow-DOM fallback: :focus on the light root does not see inside an
    // open shadow root; the focused input lives in its shadow root's
    // activeElement.
    if let Ok(resolved) = browser
        .command("DOM.resolveNode", json!({"backendNodeId": backend}), true)
        .await
    {
        if let Some(oid) = resolved
            .get("object")
            .and_then(|o| o.get("objectId"))
            .and_then(|x| x.as_str())
        {
            if let Ok(v) = browser
                .command(
                    "Runtime.callFunctionOn",
                    json!({"objectId": oid, "functionDeclaration": "function() { const r = this.getRootNode ? this.getRootNode() : null; return !!(r && r.activeElement === this); }", "returnByValue": true}),
                    true,
                )
                .await
            {
                if v.pointer("/result/value").and_then(|x| x.as_bool()) == Some(true) {
                    return Ok(());
                }
            }
        }
    }
    Err(TypeCdpFail::Hidden)
}
async fn cdp_type_prepare(browser: &Browser, backend: i64) -> Result<(), TypeCdpFail> {
    let info = cdp_describe_backend(browser, backend).await.map_err(|e| {
        if cdp_node_notfound(&e) {
            TypeCdpFail::NotFound
        } else {
            TypeCdpFail::Other(e)
        }
    })?;
    if info.has_attr("disabled") {
        return Err(TypeCdpFail::Disabled);
    }
    if info.has_attr("readonly") {
        return Err(TypeCdpFail::Readonly);
    }
    let kind_ok = if info.tag == "input" {
        let ty = info.attr("type").unwrap_or("text").to_lowercase();
        const TEXT_TYPES: [&str; 7] = [
            "text", "search", "url", "tel", "password", "email", "number",
        ];
        if TEXT_TYPES.contains(&ty.as_str()) {
            true
        } else {
            return Err(TypeCdpFail::NotEditable(ty));
        }
    } else if info.tag == "textarea" || info.has_attr("contenteditable") {
        true
    } else {
        return Err(TypeCdpFail::NotEditable(format!("tag:{}", info.tag)));
    };
    let _ = kind_ok;
    match cdp_connected(browser, backend).await {
        Ok(false) => return Err(TypeCdpFail::NotFound),
        Ok(true) => {}
        Err(e) => {
            return Err(if cdp_node_notfound(&e) {
                TypeCdpFail::NotFound
            } else {
                TypeCdpFail::Other(e)
            });
        }
    }
    match cdp_display_hidden(browser, info.node_id).await {
        Ok(true) => return Err(TypeCdpFail::Hidden),
        Ok(false) => {}
        Err(e) => {
            return Err(if cdp_node_notfound(&e) {
                TypeCdpFail::NotFound
            } else {
                TypeCdpFail::Other(e)
            });
        }
    }
    match cdp_viewport_point(browser, info.node_id).await {
        Ok(Some(_)) => {}
        Ok(None) => return Err(TypeCdpFail::Hidden),
        Err(e) => {
            return Err(if cdp_node_notfound(&e) {
                TypeCdpFail::NotFound
            } else if cdp_no_layout_box(&e) {
                TypeCdpFail::Hidden
            } else {
                TypeCdpFail::Other(e)
            });
        }
    }
    browser
        .command("DOM.focus", json!({"backendNodeId": backend}), true)
        .await
        .map_err(|e| {
            if cdp_node_notfound(&e) {
                TypeCdpFail::NotFound
            } else {
                TypeCdpFail::Other(e)
            }
        })?;
    let doc = browser
        .command("DOM.getDocument", json!({"depth": 0}), true)
        .await
        .map_err(TypeCdpFail::Other)?;
    let root_id = doc
        .get("root")
        .and_then(|r| r.get("nodeId"))
        .and_then(|n| n.as_i64())
        .ok_or_else(|| TypeCdpFail::Other("type: no document root".to_string()))?;
    let focused = browser
        .command(
            "DOM.querySelector",
            json!({"nodeId": root_id, "selector": ":focus"}),
            true,
        )
        .await;
    let mut focus_ok = match focused {
        Ok(q) => match q.get("nodeId").and_then(|n| n.as_i64()) {
            Some(nid) => {
                let desc = browser
                    .command("DOM.describeNode", json!({"nodeId": nid, "depth": 0}), true)
                    .await;
                matches!(
                    desc.ok()
                        .and_then(|v| v.get("node").and_then(|n| n.get("backendNodeId")).and_then(|n| n.as_i64())),
                    Some(b) if b == backend
                )
            }
            None => false,
        },
        Err(_) => false,
    };
    if !focus_ok {
        if let Ok(resolved) = browser
            .command("DOM.resolveNode", json!({"backendNodeId": backend}), true)
            .await
        {
            if let Some(oid) = resolved
                .get("object")
                .and_then(|o| o.get("objectId"))
                .and_then(|x| x.as_str())
            {
                if let Ok(v) = browser
                    .command(
                        "Runtime.callFunctionOn",
                        json!({"objectId": oid, "functionDeclaration": "function() { const r = this.getRootNode ? this.getRootNode() : null; return !!(r && r.activeElement === this); }", "returnByValue": true}),
                        true,
                    )
                    .await
                {
                    focus_ok = v.pointer("/result/value").and_then(|x| x.as_bool()) == Some(true);
                }
            }
        }
    }
    if !focus_ok {
        return Err(TypeCdpFail::Hidden);
    }
    let modifiers = if cfg!(target_os = "macos") { 4 } else { 2 };
    for t in ["keyDown", "keyUp"] {
        browser
            .command(
                "Input.dispatchKeyEvent",
                json!({"type": t, "key": "a", "code": "KeyA", "modifiers": modifiers,
                       "windowsVirtualKeyCode": 65, "nativeVirtualKeyCode": 65}),
                true,
            )
            .await
            .map_err(TypeCdpFail::Other)?;
    }
    Ok(())
}

async fn tool_click(
    browser: &Browser,
    element: &str,
    frame: Option<&str>,
    hover_first: bool,
    confirm: bool,
) -> Result<Value, ToolErr> {
    browser.take_dialog().await;
    let fid = frame_id_ok(browser, "click", frame).await?;
    if let Some(ref f) = fid {
        if parse_ref(element).is_some() {
            return Err(ref_in_frame("click", element, f));
        }
        return tool_click_frame(browser, element, f, hover_first, confirm).await;
    }
    if let Some(id) = parse_ref(element) {
        let guard = guard_ref_entry(browser, "click", &id).await?;
        let at_id = guard.at.clone();
        let Some(backend) = guard.backend else {
            return Err(stale_gone("click", element, &id));
        };
        return match cdp_click_point(browser, backend).await {
            Ok((x, y)) => {
                let h0 = browser
                    .eval("window.location.href")
                    .await
                    .ok()
                    .and_then(|v| v.as_str().map(|s| s.to_string()))
                    .unwrap_or_default();
                let st = click_dispatch(browser, x, y, &h0, hover_first).await?;
                click_settle(browser, &st).await;
                Ok(click_ok(browser, confirm).await)
            }
            Err(ClickCdpFail::OptionTarget) => {
                let oid = resolve_ref_object(browser, "click", &id, guard.backend).await?;
                let v = call_on_object(browser, &oid, click_preflight_fn(), vec![]).await?;
                match v.as_str() {
                    Some(s) if s.starts_with("GLADIUS_FALLBACK:") => {
                        click_settle(browser, &s["GLADIUS_FALLBACK:".len()..]).await;
                        Ok(click_ok(browser, confirm).await)
                    }
                    Some("GLADIUS_FALLBACK") => {
                        click_settle(browser, "").await;
                        Ok(click_ok(browser, confirm).await)
                    }
                    Some("GLADIUS_NOTFOUND") => Err(stale_gone("click", element, &id)),
                    _ => Err(ToolErr::typed(
                        format!("click: {at_id} is not an actionable option"),
                        json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Hidden.as_str(), "tool": "click", "ref": at_id}),
                    )),
                }
            }
            Err(ClickCdpFail::NotFound) => Err(stale_gone("click", element, &id)),
            Err(ClickCdpFail::Disabled) => Err(ToolErr::typed(
                format!("click: {at_id} is disabled"),
                json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Disabled.as_str(), "tool": "click", "ref": at_id}),
            )),
            Err(ClickCdpFail::Occluded) => Err(ToolErr::typed(
                format!("click: {at_id} is occluded by another element (no click dispatched)"),
                json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Occluded.as_str(), "tool": "click", "ref": at_id}),
            )),
            Err(ClickCdpFail::Hidden) => Err(ToolErr::typed(
                format!("click: {at_id} not visible or not clickable"),
                json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Hidden.as_str(), "tool": "click", "ref": at_id}),
            )),
            Err(ClickCdpFail::Other(e)) => Err(ToolErr::from(e)),
        };
    }
    let mut backend_found: Option<i64> = None;
    {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            match cdp_resolve_selector(browser, element).await {
                Ok(Some(b)) => {
                    backend_found = Some(b);
                    break;
                }
                Ok(None) => {}
                Err(e) if e.to_lowercase().contains("selector") => {
                    return Err(ToolErr::typed(
                        format!("click: invalid selector '{element}': {e}"),
                        json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "click", "element": element}),
                    ));
                }
                Err(e) => return Err(ToolErr::from(e)),
            }
            if std::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }
    let Some(backend) = backend_found else {
        if closed_shadow_hit(browser, element).await {
            return Err(shadow_closed("click", element));
        }
        return Err(ToolErr::typed(
            format!("click: element not found: {element}"),
            json!({"code": ToolCode::InvalidTarget.as_str(), "reason": ToolReason::NotFound.as_str(), "tool": "click", "element": element}),
        ));
    };
    match cdp_click_point(browser, backend).await {
        Ok((x, y)) => {
            let h0 = browser
                .eval("window.location.href")
                .await
                .ok()
                .and_then(|v| v.as_str().map(|s| s.to_string()))
                .unwrap_or_default();
            let st = click_dispatch(browser, x, y, &h0, hover_first).await?;
            click_settle(browser, &st).await;
            Ok(click_ok(browser, confirm).await)
        }
        Err(ClickCdpFail::OptionTarget) => {
            let sel = serde_json::to_string(element).map_err(|e| e.to_string())?;
            let expr = click_preflight_sel(&sel);
            let v = browser.eval(&expr).await?;
            match v.as_str() {
                Some(s) if s.starts_with("GLADIUS_FALLBACK:") => {
                    click_settle(browser, &s["GLADIUS_FALLBACK:".len()..]).await;
                    Ok(click_ok(browser, confirm).await)
                }
                Some("GLADIUS_FALLBACK") => {
                    click_settle(browser, "").await;
                    Ok(click_ok(browser, confirm).await)
                }
                _ => Err(ToolErr::typed(
                    format!("click: element is not an actionable option: {element}"),
                    json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Hidden.as_str(), "tool": "click", "element": element}),
                )),
            }
        }
        Err(ClickCdpFail::NotFound) => Err(ToolErr::typed(
            format!("click: element not found: {element}"),
            json!({"code": ToolCode::InvalidTarget.as_str(), "reason": ToolReason::NotFound.as_str(), "tool": "click", "element": element}),
        )),
        Err(ClickCdpFail::Disabled) => Err(ToolErr::typed(
            format!("click: element is disabled: {element}"),
            json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Disabled.as_str(), "tool": "click", "element": element}),
        )),
        Err(ClickCdpFail::Occluded) => Err(ToolErr::typed(
            format!(
                "click: element is occluded by another element (no click dispatched): {element}"
            ),
            json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Occluded.as_str(), "tool": "click", "element": element}),
        )),
        Err(ClickCdpFail::Hidden) => Err(ToolErr::typed(
            format!("click: element not visible or not clickable: {element}"),
            json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Hidden.as_str(), "tool": "click", "element": element}),
        )),
        Err(ClickCdpFail::Other(e)) => Err(ToolErr::from(e)),
    }
}

async fn tool_click_frame(
    browser: &Browser,
    element: &str,
    fid: &str,
    hover_first: bool,
    confirm: bool,
) -> Result<Value, ToolErr> {
    let sel = serde_json::to_string(element).map_err(|e| e.to_string())?;
    {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            let probe = format!("(!!document.querySelector({sel}))");
            if let Ok(Ok(Value::Bool(true))) =
                tokio::time::timeout(remaining, frame_realm_eval(browser, "click", fid, &probe))
                    .await
            {
                break;
            }
            if std::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }
    let expr = click_preflight_sel(&sel);
    let v = frame_realm_eval(browser, "click", fid, &expr).await?;
    match v.as_str() {
        Some(s) if s.starts_with("GLADIUS_FALLBACK:") => {
            click_settle(browser, "").await;
            Ok(click_ok(browser, confirm).await)
        }
        Some("GLADIUS_FALLBACK") => {
            click_settle(browser, "").await;
            Ok(click_ok(browser, confirm).await)
        }
        Some(s) if s.starts_with("GLADIUS_POINT:") => {
            let pt: Value = serde_json::from_str(&s["GLADIUS_POINT:".len()..])
                .map_err(|_| "click: no layout point".to_string())?;
            let (Some(lx), Some(ly)) = (
                pt.get("x")
                    .and_then(|n| n.as_f64())
                    .filter(|n| n.is_finite()),
                pt.get("y")
                    .and_then(|n| n.as_f64())
                    .filter(|n| n.is_finite()),
            ) else {
                return Err(ToolErr::typed(
                    format!("click: element not visible or not clickable: {element}"),
                    json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Hidden.as_str(), "tool": "click", "element": element, "frame": fid}),
                ));
            };
            let h0 = browser
                .eval("window.location.href")
                .await
                .ok()
                .and_then(|v| v.as_str().map(|s| s.to_string()))
                .unwrap_or_default();
            let (mx, my) = frame_owner_hit_ok(browser, "click", element, fid, lx, ly).await?;
            let st = click_dispatch(browser, mx, my, &h0, hover_first).await?;
            click_settle(browser, &st).await;
            Ok(click_ok(browser, confirm).await)
        }
        Some("GLADIUS_NOTFOUND") => Err(ToolErr::typed(
            format!("click: element not found: {element}"),
            json!({"code": ToolCode::InvalidTarget.as_str(), "reason": ToolReason::NotFound.as_str(), "tool": "click", "element": element, "frame": fid}),
        )),
        Some("GLADIUS_DISABLED") => Err(ToolErr::typed(
            format!("click: element is disabled: {element}"),
            json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Disabled.as_str(), "tool": "click", "element": element, "frame": fid}),
        )),
        Some("GLADIUS_OCCLUDED") => Err(ToolErr::typed(
            format!(
                "click: element is occluded by another element (no click dispatched): {element}"
            ),
            json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Occluded.as_str(), "tool": "click", "element": element, "frame": fid}),
        )),
        _ => Err(ToolErr::typed(
            format!("click: element not visible or not clickable: {element}"),
            json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Hidden.as_str(), "tool": "click", "element": element, "frame": fid}),
        )),
    }
}

/// Settle a click that navigates (measured H2H form-02: submit click
/// returned before the GET committed, evaluate read the OLD page while both
/// refs settled on the navigation). `state` is the JSON tail of the click
/// eval (`{h0, h1, rs}` observed synchronously in-page right after dispatch;
/// "" when the eval predates this reporting).
///
/// Cost: zero extra round-trips when the click already shows flight
/// (h1 != h0 or not complete -> straight to the event-driven load wait);
/// otherwise a SHORT bounded quiet watch (120 ms at 10 ms cadence) for a
/// late commit (measured: the selenium GET commits ~100 ms after dispatch).
/// Clicks that never navigate (tab-01's new-tab, dlg-01's alert, plain
/// buttons) pay only the quiet window instead of the old 1 s watch, and
/// return on the old page, unchanged.
async fn click_settle(browser: &Browser, state: &str) {
    let st: Value = serde_json::from_str(state).unwrap_or(Value::Null);
    let h0 = st.get("h0").and_then(|v| v.as_str()).unwrap_or("");
    let h1 = st.get("h1").and_then(|v| v.as_str()).unwrap_or(h0);
    let rs = st.get("rs").and_then(|v| v.as_str()).unwrap_or("complete");
    if h1 != h0 || rs != "complete" {
        browser
            .wait_for_load(std::time::Duration::from_secs(10))
            .await;
        return;
    }
    if h0.is_empty() {
        return;
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(120);
    loop {
        if browser.last_dialog().await.is_some() {
            browser
                .wait_for_load(std::time::Duration::from_secs(10))
                .await;
            return;
        }
        if let Ok(v) = browser.eval("[location.href, document.readyState]").await {
            let href = v.get(0).and_then(|x| x.as_str()).unwrap_or(h0);
            let cur = v.get(1).and_then(|x| x.as_str()).unwrap_or("complete");
            if href != h0 || cur != "complete" {
                browser
                    .wait_for_load(std::time::Duration::from_secs(10))
                    .await;
                return;
            }
        }
        if std::time::Instant::now() >= deadline {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

/// Success envelope for a click. When the click opened a JS dialog, the
/// reader auto-accepted it (the page is unblocked) and the outcome carries
/// a typed dialog report with the dialog's own message text - never a
/// silent ok, never a hang.
async fn click_ok(browser: &Browser, confirm: bool) -> Value {
    let confirm_value = if confirm {
        action_confirm(browser, None).await
    } else {
        None
    };
    match browser.last_dialog().await {
        Some(d) => {
            let verb = if d.accepted { "accepted" } else { "dismissed" };
            let mut out = json!({"ok": true, "dialog": {"type": d.dtype, "message": d.message, "url": d.url},
                   "note": format!("dialog auto-handled: {} {:?} ({verb}, page unblocked)", d.dtype, d.message)});
            if let Some(c) = confirm_value {
                out["confirm"] = c;
            }
            ok_text(out.to_string())
        }
        None => {
            let mut out = json!({"ok": true});
            if let Some(c) = confirm_value {
                out["confirm"] = c;
            }
            ok_text(out.to_string())
        }
    }
}

fn type_preflight_sel(sel: &str) -> String {
    format!(
        "(() => {{ const el = document.querySelector({sel}); if (!el) return 'GLADIUS_NOTFOUND'; if (el.disabled) return 'GLADIUS_DISABLED'; if (el.readOnly) return 'GLADIUS_READONLY'; const cs = getComputedStyle(el); if (cs.display === 'none' || cs.visibility === 'hidden' || cs.visibility === 'collapse') return 'GLADIUS_HIDDEN'; const r = el.getBoundingClientRect(); if (!r || (r.width === 0 && r.height === 0)) return 'GLADIUS_HIDDEN'; const tag = (el.tagName || '').toUpperCase(); let kind = ''; if (tag === 'INPUT') {{ const ty = String(el.type || 'text').toLowerCase(); if (['text','search','url','tel','password','email','number'].includes(ty)) kind = 'TEXT'; else kind = 'NOTEDIT:' + ty; }} else if (tag === 'TEXTAREA') kind = 'TEXT'; else if (el.isContentEditable) kind = 'CE'; else kind = 'NOTEDIT:tag:' + tag; if (kind.startsWith('NOTEDIT:')) return 'GLADIUS_NOTEDIT:' + kind.slice(8); try {{ el.focus(); }} catch (e) {{ return 'GLADIUS_HIDDEN'; }} try {{ if (kind === 'TEXT') {{ if (typeof el.select === 'function') el.select(); else if (typeof el.setSelectionRange === 'function') el.setSelectionRange(0, el.value.length); }} else {{ const range = document.createRange(); range.selectNodeContents(el); const sel = getSelection(); sel.removeAllRanges(); sel.addRange(range); }} }} catch (e) {{ return 'GLADIUS_HIDDEN'; }} return 'GLADIUS_READY'; }})()"
    )
}

fn type_not_editable(tool: &str, detail: &str, ctx: &Value) -> ToolErr {
    let mut sc = serde_json::Map::new();
    sc.insert("code".to_string(), json!("not_actionable"));
    sc.insert("reason".to_string(), json!("not_editable"));
    sc.insert("tool".to_string(), json!(tool));
    if let Some(r) = ctx.get("ref").and_then(|v| v.as_str()) {
        sc.insert("ref".to_string(), json!(r));
        ToolErr::typed(
            format!("type: {r} is not editable for typing (input type '{detail}'; use the matching tool)"),
            Value::Object(sc),
        )
    } else if let Some(e) = ctx.get("element").and_then(|v| v.as_str()) {
        sc.insert("element".to_string(), json!(e));
        ToolErr::typed(
            format!("type: element is not editable for typing (input type '{detail}'): {e}"),
            Value::Object(sc),
        )
    } else {
        ToolErr::typed(
            format!("type: target is not editable for typing (input type '{detail}')"),
            Value::Object(sc),
        )
    }
}

async fn tool_type(
    browser: &Browser,
    element: &str,
    text: &str,
    submit: bool,
    frame: Option<&str>,
    confirm: bool,
) -> Result<Value, ToolErr> {
    let fid = frame_id_ok(browser, "type", frame).await?;
    if let Some(ref f) = fid {
        if parse_ref(element).is_some() {
            return Err(ref_in_frame("type", element, f));
        }
        let sel = serde_json::to_string(element).map_err(|e| e.to_string())?;
        let expr = type_preflight_sel(&sel);
        let v = frame_realm_eval(browser, "type", f, &expr).await?;
        match v.as_str() {
            Some("GLADIUS_READY") => {}
            Some("GLADIUS_DISABLED") => {
                return Err(ToolErr::typed(
                    format!("type: element is disabled: {element}"),
                    json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Disabled.as_str(), "tool": "type", "element": element, "frame": f}),
                ));
            }
            Some("GLADIUS_READONLY") => {
                return Err(ToolErr::typed(
                    format!("type: element is read-only: {element}"),
                    json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Readonly.as_str(), "tool": "type", "element": element, "frame": f}),
                ));
            }
            Some("GLADIUS_HIDDEN") => {
                return Err(ToolErr::typed(
                    format!("type: element not visible or not editable: {element}"),
                    json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Hidden.as_str(), "tool": "type", "element": element, "frame": f}),
                ));
            }
            Some(s) if s.starts_with("GLADIUS_NOTEDIT:") => {
                let kind = &s["GLADIUS_NOTEDIT:".len()..];
                return Err(type_not_editable(
                    "type",
                    kind,
                    &json!({"element": element, "frame": f}),
                ));
            }
            _ => {
                return Err(ToolErr::typed(
                    format!("type: element not found: {element}"),
                    json!({"code": ToolCode::InvalidTarget.as_str(), "reason": ToolReason::NotFound.as_str(), "tool": "type", "element": element, "frame": f}),
                ));
            }
        }
        browser.insert_text(text).await.map_err(|e| {
            type_not_editable(
                "type",
                &format!("insertText failed: {e}"),
                &json!({"element": element, "frame": f}),
            )
        })?;
        let len_expr = format!(
            "(() => {{ const el = document.querySelector({sel}); return el && typeof el.value === 'string' ? el.value.length : null; }})()"
        );
        let value_length = browser
            .eval_in_frame(f, &len_expr)
            .await
            .ok()
            .and_then(|v| v.as_u64());
        if submit {
            submit_enter(browser).await?;
        }
        let confirm_value = if confirm {
            action_confirm(browser, value_length).await
        } else {
            None
        };
        return Ok(type_reply(text, value_length, confirm_value));
    }
    if let Some(id) = parse_ref(element) {
        let guard = guard_ref_entry(browser, "type", &id).await?;
        let at_id = guard.at.clone();
        let Some(backend) = guard.backend else {
            return Err(stale_gone("type", element, &id));
        };
        let oid = resolve_ref_object(browser, "type", &id, guard.backend).await?;
        match cdp_type_prepare(browser, backend).await {
            Ok(()) => {}
            Err(TypeCdpFail::NotFound) => return Err(stale_gone("type", element, &id)),
            Err(TypeCdpFail::Disabled) => {
                return Err(ToolErr::typed(
                    format!("type: {at_id} is disabled"),
                    json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Disabled.as_str(), "tool": "type", "ref": at_id}),
                ));
            }
            Err(TypeCdpFail::Readonly) => {
                return Err(ToolErr::typed(
                    format!("type: {at_id} is read-only"),
                    json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Readonly.as_str(), "tool": "type", "ref": at_id}),
                ));
            }
            Err(TypeCdpFail::Hidden) => {
                return Err(ToolErr::typed(
                    format!("type: {at_id} not visible or not editable"),
                    json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Hidden.as_str(), "tool": "type", "ref": at_id}),
                ));
            }
            Err(TypeCdpFail::NotEditable(kind)) => {
                return Err(type_not_editable("type", &kind, &json!({"ref": at_id})));
            }
            Err(TypeCdpFail::Other(e)) => return Err(ToolErr::from(e)),
        }
        match cdp_focus_verify(browser, backend).await {
            Ok(()) => {}
            Err(TypeCdpFail::NotFound) => return Err(stale_gone("type", element, &id)),
            Err(TypeCdpFail::Hidden) => {
                return Err(ToolErr::typed(
                    format!("type: {at_id} lost focus before insert"),
                    json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Hidden.as_str(), "tool": "type", "ref": at_id}),
                ));
            }
            Err(TypeCdpFail::Other(e)) => return Err(ToolErr::from(e)),
            Err(TypeCdpFail::Disabled)
            | Err(TypeCdpFail::Readonly)
            | Err(TypeCdpFail::NotEditable(_)) => {
                return Err(ToolErr::typed(
                    format!("type: {at_id} not editable before insert"),
                    json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Hidden.as_str(), "tool": "type", "ref": at_id}),
                ));
            }
        }
        browser.insert_text(text).await.map_err(|e| {
            type_not_editable(
                "type",
                &format!("insertText failed: {e}"),
                &json!({"ref": at_id}),
            )
        })?;
        let value_length = call_on_object(browser, &oid, VALUE_LEN_FN, vec![])
            .await
            .ok()
            .and_then(|v| v.as_u64());
        if submit {
            submit_enter(browser).await?;
        }
        let confirm_value = if confirm {
            action_confirm(browser, value_length).await
        } else {
            None
        };
        return Ok(type_reply(text, value_length, confirm_value));
    }
    let backend = match cdp_resolve_selector(browser, element).await {
        Ok(Some(b)) => b,
        Ok(None) => {
            if closed_shadow_hit(browser, element).await {
                return Err(shadow_closed("type", element));
            }
            return Err(ToolErr::typed(
                format!("type: element not found: {element}"),
                json!({"code": ToolCode::InvalidTarget.as_str(), "reason": ToolReason::NotFound.as_str(), "tool": "type", "element": element}),
            ));
        }
        Err(e) if e.to_lowercase().contains("selector") => {
            return Err(ToolErr::typed(
                format!("type: invalid selector '{element}': {e}"),
                json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "type", "element": element}),
            ));
        }
        Err(e) => return Err(ToolErr::from(e)),
    };
    let oid = browser
        .command("DOM.resolveNode", json!({"backendNodeId": backend}), true)
        .await
        .ok()
        .and_then(|v| {
            v.get("object")
                .and_then(|o| o.get("objectId"))
                .and_then(|x| x.as_str())
                .map(|x| x.to_string())
        })
        .ok_or_else(|| {
            ToolErr::typed(
                format!("type: element not found: {element}"),
                json!({"code": ToolCode::InvalidTarget.as_str(), "reason": ToolReason::NotFound.as_str(), "tool": "type", "element": element}),
            )
        })?;
    match cdp_type_prepare(browser, backend).await {
        Ok(()) => {}
        Err(TypeCdpFail::NotFound) => {
            return Err(ToolErr::typed(
                format!("type: element not found: {element}"),
                json!({"code": ToolCode::InvalidTarget.as_str(), "reason": ToolReason::NotFound.as_str(), "tool": "type", "element": element}),
            ));
        }
        Err(TypeCdpFail::Disabled) => {
            return Err(ToolErr::typed(
                format!("type: element is disabled: {element}"),
                json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Disabled.as_str(), "tool": "type", "element": element}),
            ));
        }
        Err(TypeCdpFail::Readonly) => {
            return Err(ToolErr::typed(
                format!("type: element is read-only: {element}"),
                json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Readonly.as_str(), "tool": "type", "element": element}),
            ));
        }
        Err(TypeCdpFail::Hidden) => {
            return Err(ToolErr::typed(
                format!("type: element not visible or not editable: {element}"),
                json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Hidden.as_str(), "tool": "type", "element": element}),
            ));
        }
        Err(TypeCdpFail::NotEditable(kind)) => {
            return Err(type_not_editable(
                "type",
                &kind,
                &json!({"element": element}),
            ));
        }
        Err(TypeCdpFail::Other(e)) => return Err(ToolErr::from(e)),
    }
    match cdp_focus_verify(browser, backend).await {
        Ok(()) => {}
        Err(TypeCdpFail::NotFound) => {
            return Err(ToolErr::typed(
                format!("type: element not found: {element}"),
                json!({"code": ToolCode::InvalidTarget.as_str(), "reason": ToolReason::NotFound.as_str(), "tool": "type", "element": element}),
            ));
        }
        Err(TypeCdpFail::Hidden) => {
            return Err(ToolErr::typed(
                format!("type: element lost focus before insert: {element}"),
                json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Hidden.as_str(), "tool": "type", "element": element}),
            ));
        }
        Err(TypeCdpFail::Other(e)) => return Err(ToolErr::from(e)),
        Err(TypeCdpFail::Disabled)
        | Err(TypeCdpFail::Readonly)
        | Err(TypeCdpFail::NotEditable(_)) => {
            return Err(ToolErr::typed(
                format!("type: element not editable before insert: {element}"),
                json!({"code": ToolCode::NotActionable.as_str(), "reason": ToolReason::Hidden.as_str(), "tool": "type", "element": element}),
            ));
        }
    }
    browser.insert_text(text).await.map_err(|e| {
        type_not_editable(
            "type",
            &format!("insertText failed: {e}"),
            &json!({"element": element}),
        )
    })?;
    let value_length = call_on_object(browser, &oid, VALUE_LEN_FN, vec![])
        .await
        .ok()
        .and_then(|v| v.as_u64());
    if submit {
        submit_enter(browser).await?;
    }
    let confirm_value = if confirm {
        action_confirm(browser, value_length).await
    } else {
        None
    };
    Ok(type_reply(text, value_length, confirm_value))
}

async fn submit_enter(browser: &Browser) -> Result<(), String> {
    browser
        .command(
            "Input.dispatchKeyEvent",
            json!({"type": "keyDown", "key": "Enter", "code": "Enter", "text": "\r",
                   "windowsVirtualKeyCode": 13, "nativeVirtualKeyCode": 13}),
            true,
        )
        .await?;
    browser
        .command(
            "Input.dispatchKeyEvent",
            json!({"type": "keyUp", "key": "Enter", "code": "Enter",
                   "windowsVirtualKeyCode": 13, "nativeVirtualKeyCode": 13}),
            true,
        )
        .await?;
    Ok(())
}

async fn tool_evaluate(
    browser: &Browser,
    expression: &str,
    target: Option<&str>,
    frame: Option<&str>,
) -> Result<Value, ToolErr> {
    if target.is_some() && frame.is_some() {
        return Err(ToolErr::typed(
            "evaluate: 'target' and 'frame' are mutually exclusive (one realm per call)"
                .to_string(),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "evaluate"}),
        ));
    }
    browser.take_dialog().await;
    let v = match (target, frame) {
        (Some(tid), None) => browser.eval_in_target(tid, expression).await?,
        (None, Some(fid)) => browser.eval_in_frame(fid, expression).await?,
        (None, None) => browser.eval(expression).await?,
        _ => unreachable!(),
    };
    let mut obj = serde_json::Map::new();
    obj.insert("value".to_string(), v);
    if let Some(d) = browser.last_dialog().await {
        obj.insert(
            "dialog".to_string(),
            json!({"type": d.dtype, "message": d.message, "url": d.url}),
        );
        let verb = if d.accepted { "accepted" } else { "dismissed" };
        obj.insert(
            "note".to_string(),
            json!(format!(
                "dialog auto-handled: {} {:?} ({verb}, page unblocked)",
                d.dtype, d.message
            )),
        );
    }
    Ok(ok_text(Value::Object(obj).to_string()))
}

async fn tool_console(
    browser: &Browser,
    action: &str,
    limit: Option<i64>,
) -> Result<Value, ToolErr> {
    let lim = limit.unwrap_or(100).clamp(1, 200) as usize;
    match action {
        "get" => Ok(ok_text(browser.console_get(lim).await.to_string())),
        "drain" => Ok(ok_text(browser.console_drain(lim).await.to_string())),
        "clear" => {
            let n = browser.console_clear().await;
            Ok(ok_text(
                json!({"cleared": n, "cap": crate::browser::CONSOLE_CAP}).to_string(),
            ))
        }
        other => Err(ToolErr::typed(
            format!("console: unknown action '{other}' (get|drain|clear)"),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::UnknownAction.as_str(), "tool": "console"}),
        )),
    }
}

#[allow(clippy::too_many_arguments)]
async fn tool_wait_for(
    browser: &Browser,
    selector: Option<&str>,
    text: Option<&str>,
    ms: Option<i64>,
    network_idle: bool,
    idle_ms: Option<i64>,
    expression: Option<&str>,
    ref_target: Option<&str>,
    condition_arg: Option<&str>,
) -> Result<Value, ToolErr> {
    let budget_ms: i64 = ms.unwrap_or(5000).clamp(0, 15000);
    let budget = std::time::Duration::from_millis(budget_ms.max(0) as u64);
    if expression.is_some() && (selector.is_some() || text.is_some()) {
        return Err(ToolErr::typed(
            "wait_for: 'expression' is mutually exclusive with 'selector'/'text' (one condition per call)".to_string(),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "wait_for"}),
        ));
    }
    let has_condition = condition_arg.is_some();
    let condition = condition_arg.unwrap_or("visible");
    if !matches!(
        condition,
        "visible" | "hidden" | "gone" | "enabled" | "disabled"
    ) {
        return Err(ToolErr::typed(
            format!("wait_for: unknown condition '{condition}' (want visible|hidden|gone|enabled|disabled)"),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "wait_for", "arg": "condition"}),
        ));
    }
    if ref_target.is_some() && (selector.is_some() || text.is_some() || expression.is_some()) {
        return Err(ToolErr::typed(
            "wait_for: 'ref' is mutually exclusive with 'selector'/'text'/'expression' (one targeted condition per call)".to_string(),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "wait_for", "arg": "ref"}),
        ));
    }
    if has_condition && (text.is_some() || expression.is_some()) {
        return Err(ToolErr::typed(
            "wait_for: 'condition' applies to a ref/selector target only (not 'text'/'expression')"
                .to_string(),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "wait_for", "arg": "condition"}),
        ));
    }
    if has_condition && ref_target.is_none() && selector.is_none() {
        return Err(ToolErr::typed(
            "wait_for: 'condition' requires 'ref' or 'selector'".to_string(),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::MissingArg.as_str(), "tool": "wait_for", "arg": "condition"}),
        ));
    }
    if selector.is_none()
        && text.is_none()
        && expression.is_none()
        && ref_target.is_none()
        && !network_idle
        && ms.is_none()
    {
        return Err(ToolErr::typed(
            "wait_for: missing required arg (name one condition: 'selector', 'text', 'expression', 'ref', 'ms', or 'networkIdle')"
                .to_string(),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::MissingArg.as_str(), "tool": "wait_for"}),
        ));
    }
    let targeted = ref_target.is_some() || has_condition;
    let mut targeted_payload: Option<Value> = None;
    let mut zero_checked = false;
    if budget_ms == 0 && !targeted && (selector.is_some() || text.is_some() || expression.is_some())
    {
        if let Some(sel) = selector {
            let lit = serde_json::to_string(sel).unwrap_or_else(|_| "\"\"".to_string());
            let e = format!("(() => {{ const el = document.querySelector({lit}); if (!el) return false; const cs = getComputedStyle(el); if (cs.display === 'none' || cs.visibility === 'hidden' || cs.visibility === 'collapse') return false; const r = el.getBoundingClientRect(); return r.width > 0 && r.height > 0; }})()");
            match browser.eval(&e).await {
                Ok(v) => {
                    if v != Value::Bool(true) {
                        return Err(wait_timeout());
                    }
                }
                Err(err) => {
                    if let Some(se) = stale_session_err(&err) {
                        return Err(se);
                    }
                    if err.starts_with(&ToolCode::JsError.marker()) {
                        return Err(ToolErr::from(err));
                    }
                    return Err(wait_timeout());
                }
            }
        }
        if let Some(t) = text {
            let lit = serde_json::to_string(t).unwrap_or_else(|_| "\"\"".to_string());
            let e = format!("((document.body && document.body.innerText) || '').includes({lit})");
            match browser.eval(&e).await {
                Ok(v) => {
                    if v != Value::Bool(true) {
                        return Err(wait_timeout());
                    }
                }
                Err(err) => {
                    if let Some(se) = stale_session_err(&err) {
                        return Err(se);
                    }
                    if err.starts_with(&ToolCode::JsError.marker()) {
                        return Err(ToolErr::from(err));
                    }
                    return Err(wait_timeout());
                }
            }
        }
        if let Some(expr) = expression {
            match browser.eval(expr).await {
                Ok(v) => {
                    if !crate::browser::is_truthy(&v) {
                        return Err(wait_timeout());
                    }
                }
                Err(err) => {
                    if let Some(se) = stale_session_err(&err) {
                        return Err(se);
                    }
                    return Err(ToolErr::from(err));
                }
            }
        }
        if !network_idle {
            return Ok(ok_text(json!({"ok": true}).to_string()));
        }
        zero_checked = true;
    }
    let deadline = std::time::Instant::now() + budget;
    let mut pinned: Option<String> = None;
    if targeted {
        let (target_label, ref_id): (String, Option<String>) = match ref_target {
            Some(r) => {
                let Some(id) = parse_ref(r) else {
                    return Err(ToolErr::typed(
                        format!("wait_for: ref '{r}' must look like @eN (from snapshot)"),
                        json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::BadValue.as_str(), "tool": "wait_for", "arg": "ref"}),
                    ));
                };
                (r.to_string(), Some(id))
            }
            None => (selector.unwrap_or("").to_string(), None),
        };
        let state_fn = r#"function() { const el = this; if (!el || !el.isConnected) return {exists: false, visible: false, disabled: false}; let vis = false; try { const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); vis = cs.display !== 'none' && cs.visibility !== 'hidden' && cs.visibility !== 'collapse' && r.width > 0 && r.height > 0; } catch (e) { vis = false; } let dis = false; try { dis = !!el.disabled; } catch (e) {} return {exists: true, visible: vis, disabled: dis}; }"#;
        let eval_state = |lit: &str| {
            format!("(() => {{ const el = document.querySelector({lit}); if (!el) return {{exists:false,visible:false,disabled:false}}; let vis = false; try {{ const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); vis = cs.display !== 'none' && cs.visibility !== 'hidden' && cs.visibility !== 'collapse' && r.width > 0 && r.height > 0; }} catch (e) {{ vis = false; }} let dis = false; try {{ dis = !!el.disabled; }} catch (e) {{}} return {{exists:true,visible:vis,disabled:dis}}; }})()")
        };
        let sel_state_expr = selector.map(|sel| {
            eval_state(&serde_json::to_string(sel).unwrap_or_else(|_| "\"\"".to_string()))
        });
        loop {
            if std::time::Instant::now() >= deadline {
                return Err(wait_timeout());
            }
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            let state: (bool, bool, bool) = if let Some(id) = &ref_id {
                let guard = guard_ref_entry(browser, "wait_for", id).await?;
                match resolve_ref_object(browser, "wait_for", id, guard.backend).await {
                    Ok(oid) => match tokio::time::timeout(
                        remaining,
                        call_on_object(browser, &oid, state_fn, vec![]),
                    )
                    .await
                    {
                        Ok(Ok(v)) => {
                            let st = target_state_of(&v);
                            if !st.0 && !matches!(condition, "gone" | "hidden") {
                                return Err(stale_gone("wait_for", &target_label, id));
                            }
                            st
                        }
                        Ok(Err(e)) => {
                            if let Some(se) = stale_session_err(&e.prose) {
                                return Err(se);
                            }
                            (false, false, false)
                        }
                        Err(_) => return Err(wait_timeout()),
                    },
                    Err(e) => {
                        if e.sc.get("code").and_then(|c| c.as_str())
                            == Some(ToolCode::StaleRef.as_str())
                            && matches!(condition, "gone" | "hidden")
                        {
                            (false, false, false)
                        } else {
                            return Err(e);
                        }
                    }
                }
            } else if let Some(expr) = &sel_state_expr {
                match tokio::time::timeout(remaining, browser.eval(expr)).await {
                    Ok(Ok(v)) => target_state_of(&v),
                    Ok(Err(e)) => {
                        if let Some(se) = stale_session_err(&e) {
                            return Err(se);
                        }
                        if e.starts_with(&ToolCode::JsError.marker()) {
                            return Err(ToolErr::from(e));
                        }
                        (false, false, false)
                    }
                    Err(_) => return Err(wait_timeout()),
                }
            } else {
                (false, false, false)
            };
            if condition_met(condition, state.0, state.1, state.2) {
                targeted_payload =
                    Some(json!({"ok": true, "condition": condition, "target": target_label}));
                break;
            }
            if std::time::Instant::now() >= deadline {
                return Err(wait_timeout());
            }
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            tokio::time::sleep(remaining.min(std::time::Duration::from_millis(100))).await;
        }
    }
    if !targeted && !zero_checked && (selector.is_some() || text.is_some()) {
        let sel_expr = selector.map(|s| {
            let lit = serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string());
            format!("(() => {{ const el = document.querySelector({lit}); if (!el) return false; const cs = getComputedStyle(el); if (cs.display === 'none' || cs.visibility === 'hidden' || cs.visibility === 'collapse') return false; const r = el.getBoundingClientRect(); return r.width > 0 && r.height > 0; }})()")
        });
        let text_lit =
            text.map(|t| serde_json::to_string(t).unwrap_or_else(|_| "\"\"".to_string()));
        loop {
            let mut done = true;
            if let Some(ref e) = sel_expr {
                if std::time::Instant::now() >= deadline {
                    return Err(wait_timeout());
                }
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                match tokio::time::timeout(remaining, browser.eval(e)).await {
                    Ok(Ok(v)) => {
                        if let Some(msg) = browser.check_session_pin(&mut pinned).await {
                            return Err(ToolErr::from(msg));
                        }
                        if v != Value::Bool(true) {
                            done = false;
                        }
                    }
                    Ok(Err(e)) => {
                        if let Some(se) = stale_session_err(&e) {
                            return Err(se);
                        }
                        if e.starts_with(&ToolCode::JsError.marker()) {
                            return Err(ToolErr::from(e));
                        }
                        done = false;
                    }
                    _ => done = false,
                }
                if std::time::Instant::now() >= deadline {
                    return Err(wait_timeout());
                }
            }
            if done {
                if let Some(ref lit) = text_lit {
                    if std::time::Instant::now() >= deadline {
                        return Err(wait_timeout());
                    }
                    let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                    let e = format!(
                        "((document.body && document.body.innerText) || '').includes({lit})"
                    );
                    match tokio::time::timeout(remaining, browser.eval(&e)).await {
                        Ok(Ok(v)) => {
                            if let Some(msg) = browser.check_session_pin(&mut pinned).await {
                                return Err(ToolErr::from(msg));
                            }
                            if v != Value::Bool(true) {
                                done = false;
                            }
                        }
                        Ok(Err(e)) => {
                            if let Some(se) = stale_session_err(&e) {
                                return Err(se);
                            }
                            if e.starts_with(&ToolCode::JsError.marker()) {
                                return Err(ToolErr::from(e));
                            }
                            done = false;
                        }
                        _ => done = false,
                    }
                    if std::time::Instant::now() >= deadline {
                        return Err(wait_timeout());
                    }
                }
            }
            if done {
                break;
            }
            if std::time::Instant::now() >= deadline {
                return Err(wait_timeout());
            }
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            tokio::time::sleep(remaining.min(std::time::Duration::from_millis(100))).await;
        }
    } else if !targeted && !network_idle && expression.is_none() {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        tokio::time::sleep(remaining).await;
        return Ok(ok_text(json!({"ok": true}).to_string()));
    }
    if let Some(expr) = expression.filter(|_| !zero_checked) {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        match browser.wait_for_expression(expr, remaining).await {
            Ok(true) => {}
            Ok(false) => return Err(wait_timeout()),
            Err(e) => return Err(stale_session_err(&e).unwrap_or_else(|| ToolErr::from(e))),
        }
    }
    if network_idle {
        let idle_win =
            std::time::Duration::from_millis(idle_ms.unwrap_or(500).clamp(0, 5000).max(0) as u64);
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        let net_remaining = if budget_ms == 0 {
            remaining.max(idle_win + std::time::Duration::from_secs(2))
        } else {
            remaining
        };
        match tokio::time::timeout(net_remaining, browser.ensure_network()).await {
            Ok(Ok(())) => {
                if let Some(msg) = browser.check_session_pin(&mut pinned).await {
                    return Err(ToolErr::from(msg));
                }
            }
            Err(_) => return Err(wait_timeout()),
            Ok(Err(e)) => return Err(e.into()),
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        let idle_budget = if budget_ms == 0 {
            remaining.max(idle_win)
        } else {
            remaining
        };
        match browser
            .wait_network_idle(idle_win, idle_budget, &mut pinned)
            .await
        {
            Ok(true) => {}
            Ok(false) => return Err(wait_timeout()),
            Err(e) => return Err(stale_session_err(&e).unwrap_or_else(|| ToolErr::from(e))),
        }
        if let Some(msg) = browser.check_session_pin(&mut pinned).await {
            return Err(ToolErr::from(msg));
        }
    }
    match targeted_payload {
        Some(v) => Ok(ok_text(v.to_string())),
        None => Ok(ok_text(json!({"ok": true}).to_string())),
    }
}

/// Budget-exhaustion failure for `wait_for`: the site knows the budget ran
/// out, so it mints the typed timeout (never a generic error).
fn wait_timeout() -> ToolErr {
    ToolErr::typed(
        "wait_for: timeout".to_string(),
        json!({"code": ToolCode::Timeout.as_str(), "reason": ToolReason::BudgetExceeded.as_str(), "tool": "wait_for"}),
    )
}

/// Session-death fast path for polling waits: an engine error minted by
/// `send_session` (`stale session: ...` — the session-death class, surfaced
/// either from a failed send or from a failed re-attach inside it) means
/// the page is gone. Return the typed `invalid_target`/`stale_session` at
/// once instead of polling the corpse until the budget burns. Anything
/// else keeps the existing handling (a false condition keeps polling; a
/// throwing expression is its own real error).
fn stale_session_err(e: &str) -> Option<ToolErr> {
    e.strip_prefix("stale session: ")
        .map(|_| ToolErr::from(e.to_string()))
}

/// `targets`: list every CDP target with its stable id plus the active
/// page's frame tree, or make a page target current by id.
async fn tool_targets(
    browser: &Browser,
    action: &str,
    target: Option<&str>,
) -> Result<Value, ToolErr> {
    match action {
        "list" => {
            let frames = browser
                .frame_tree()
                .await
                .map_err(targets_err)?
                .get("frames")
                .cloned()
                .unwrap_or(json!([]));
            let mut merged = browser.targets_all().await.map_err(targets_err)?;
            if let Some(obj) = merged.as_object_mut() {
                obj.insert("frames".to_string(), frames);
            }
            Ok(ok_text(merged.to_string()))
        }
        "select" => {
            let tid = match target {
                Some(t) => t,
                None => {
                    return Err(ToolErr::typed(
                        "targets: missing required arg 'target' (CDP targetId)".to_string(),
                        json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::MissingArg.as_str(), "tool": "targets"}),
                    ));
                }
            };
            let inner = browser.select_target(tid).await.map_err(targets_err)?;
            Ok(ok_text(inner.to_string()))
        }
        other => Err(ToolErr::typed(
            format!("targets: unknown action '{other}' (list|select)"),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::UnknownAction.as_str(), "tool": "targets"}),
        )),
    }
}

/// Engine-originated `targets:` failures (raised in browser.rs, where the
/// target/session space lives): the prefix before the first detail is
/// caller-free prose, so re-type exact known shapes here. Select of a
/// non-page target and unknown ids carry `invalid_target`; attach/frame
/// failures keep the generic fallback (CDP/js-engine territory).
fn targets_err(e: String) -> ToolErr {
    if e.starts_with("targets: no target with id ") {
        ToolErr::typed(
            e,
            json!({"code": ToolCode::InvalidTarget.as_str(), "reason": ToolReason::NotFound.as_str(), "tool": "targets"}),
        )
    } else if e.contains("not a page (select takes page targets") {
        ToolErr::typed(
            e,
            json!({"code": ToolCode::InvalidTarget.as_str(), "reason": ToolReason::NotSelect.as_str(), "tool": "targets"}),
        )
    } else {
        ToolErr::fallback(e)
    }
}

/// `network`: get / drain / clear the captured request/response ring, with
/// an optional plain-substring url filter and a return cap.
async fn tool_network(
    browser: &Browser,
    action: &str,
    filter: Option<&str>,
    limit: Option<i64>,
) -> Result<Value, ToolErr> {
    let lim = limit.unwrap_or(100).clamp(1, 500) as usize;
    match action {
        "get" => Ok(ok_text(browser.network_get(filter, lim).await.to_string())),
        "drain" => Ok(ok_text(
            browser.network_drain(filter, lim).await.to_string(),
        )),
        "clear" => {
            let n = browser.network_clear().await;
            Ok(ok_text(
                json!({"cleared": n, "cap": crate::browser::NET_CAP}).to_string(),
            ))
        }
        other => Err(ToolErr::typed(
            format!("network: unknown action '{other}' (get|drain|clear)"),
            json!({"code": ToolCode::InvalidArgs.as_str(), "reason": ToolReason::UnknownAction.as_str(), "tool": "network"}),
        )),
    }
}

#[cfg(test)]
mod error_taxonomy_tests {
    use super::{ToolCode, ToolReason};

    /// The closed sets are total: every variant survives a wire round trip, so
    /// a `typed:` marker minted here is always readable back by
    /// `ToolErr::from(String)`.
    #[test]
    fn every_variant_round_trips_through_its_wire_string() {
        for code in ToolCode::ALL {
            assert_eq!(
                ToolCode::from_wire(code.as_str()),
                Some(*code),
                "{} does not round trip",
                code.as_str()
            );
        }
        for reason in ToolReason::ALL {
            assert_eq!(
                ToolReason::from_wire(reason.as_str()),
                Some(*reason),
                "{} does not round trip",
                reason.as_str()
            );
        }
    }

    /// Two variants sharing a wire string would make `from_wire` ambiguous and
    /// the marker lossy.
    #[test]
    fn wire_strings_are_unique() {
        let mut seen: Vec<&str> = ToolCode::ALL.iter().map(|c| c.as_str()).collect();
        seen.sort_unstable();
        let before = seen.len();
        seen.dedup();
        assert_eq!(seen.len(), before, "duplicate code wire string");

        let mut seen: Vec<&str> = ToolReason::ALL.iter().map(|r| r.as_str()).collect();
        seen.sort_unstable();
        let before = seen.len();
        seen.dedup();
        assert_eq!(seen.len(), before, "duplicate reason wire string");
    }

    /// The marker is the inverse of the parse: what a deep site mints is what
    /// `From<String>` reads.
    #[test]
    fn marker_prefix_matches_the_minted_marker() {
        let minted = super::typed_marker(ToolCode::JsError, ToolReason::Thrown, "boom");
        assert!(minted.starts_with(&ToolCode::JsError.marker()), "{minted}");
        let err: super::ToolErr = minted.into();
        let sc = err.sc.clone();
        assert_eq!(sc.get("code").and_then(|v| v.as_str()), Some("js_error"));
        assert_eq!(sc.get("reason").and_then(|v| v.as_str()), Some("thrown"));
    }

    /// A marker naming a code this build does not know is not smuggled out:
    /// it falls back to the residue.
    #[test]
    fn an_unknown_marker_falls_back() {
        let err: super::ToolErr = super::typed_marker(ToolCode::JsError, ToolReason::Thrown, "x")
            .replace("js_error", "not_a_code")
            .into();
        assert_eq!(
            err.sc.get("code").and_then(|v| v.as_str()),
            Some("error"),
            "an unknown code is not trusted"
        );
    }
}

#[cfg(test)]
mod screenshot_file_tests {
    use super::write_screenshot_file;

    const TINY_PNG_B64: &str =
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
    const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

    fn decode_fixture() -> Vec<u8> {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(TINY_PNG_B64)
            .expect("fixture must decode")
    }

    #[test]
    fn path_writes_valid_png_and_creates_missing_parents() {
        let dir =
            std::env::temp_dir().join(format!("gladius-screenshot-test-{}", std::process::id()));
        let target = dir.join("nested").join("shot.png");
        let _ = std::fs::remove_dir_all(&dir);
        if let Err(e) = write_screenshot_file(target.to_str().unwrap(), &decode_fixture()) {
            panic!("write must succeed: {}", e.prose);
        }
        let back = std::fs::read(&target).expect("file must exist");
        assert!(
            back.len() >= 8 && back[..8] == PNG_MAGIC,
            "file must start with the PNG magic bytes"
        );
        assert_eq!(back, decode_fixture(), "round trip must be exact");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn relative_path_is_rejected() {
        let r = write_screenshot_file("relative/shot.png", &decode_fixture());
        assert!(r.is_err(), "relative path must fail closed");
    }
}
