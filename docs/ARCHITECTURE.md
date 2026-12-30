# Gladius ARCHITECTURE

> Gladius: headless, ultra-lightweight browser-use MCP server in Rust. Drives
> the owned pinned Chromium (`chrome-headless-shell`) **directly over CDP** - no
> Node.js, no Playwright in the runtime path. One static binary, MCP over stdio,
> lazy browser lifecycle. Research grounding: `docs/RESEARCH.md`.

## 1. Frozen tool contract (v2 - additive only; every v1 call is unchanged)

| name | args | returns |
| --- | --- | --- |
| `navigate` | `url: string` | text after load event (timeout -> error) |
| `snapshot` | `mode?: "ax"\|"text"` (default AX), `filter?: string`, `role?: string` (presentation only: substring/exact-role narrowing that retains the full ref table and original refs; `offset` paging slices the filtered render, reply adds `filtered`/`totalNodes`/`filteredNodes`) | Real Accessibility tree: one line per actionable node with a stable ref (`@e1`, `@e2`, ...), role/name/value, plus page text (capped 8000 chars). Hidden/ignored subtrees (display:none, aria-hidden) are excluded from the lines; an old ref to such a node is a typed `stale_ref`, never a silent click. `mode:"text"` = text-only output. Shadow-DOM nodes in open shadow roots resolve in the snapshot and refs to them are actionable by the action tools through the backend-node-id resolver; closed shadow roots and refs to hidden, ignored or removed nodes are typed `stale_ref`, never a silent action. `frame` (CDP frameId) scopes the snapshot to that iframe |
| `screenshot` | `fullPage?: bool`, `path?: string`, `inline?: bool` (default false), `deterministic?: bool` (default false), `width?: number`, `height?: number` (only with `deterministic`), `fmt?: "png"\|"jpeg"`, `quality?: number` (jpeg only, ignored for png), `max_px?: number` (longest-edge cap), `scale?: number`, `element?: string`, `clip?: {x,y,width,height}` (bounded page-coordinate CDP clip, mutually exclusive with each other and with `fullPage`; geometry resolved at capture time; every capture kind is bounded to 16384px per side / 64M pixels before capture) | Writes a PNG file by default and returns its `path`, `bytes` and FNV-1a `checksum` (a base64 `image` part only when `inline:true`) of viewport / full page; refuses under `dom-only`. `deterministic:true` fixes device metrics (current viewport or `width`/`height`, `deviceScaleFactor:1`, `mobile:false`) and restores them afterwards, sets `prefers-reduced-motion:reduce`, applies the freeze walk (a stylesheet plus WAAPI/SMIL/media holds over the main document, same-process frames and open shadow roots), waits on font STATUS plus every `img` `complete` plus two animation frames, then captures `{format:png, fromSurface:true, captureBeyondViewport:fullPage}`. The reply adds `viewport`, `deviceScaleFactor`, `url`, `bytes`, a FNV-1a `checksum`, `settled`, `settleTimeouts`, `fontsPending`, `freezeMode` and `freeze`. deterministic pins the capture so two captures of the same page in the same engine produce the same PNG bytes; the scope of the freeze is the main document, same-process frames, open shadow roots, CSS animation, WAAPI, SMIL and media (see `freeze`). Canvas, WebGL, video frames and cross-process iframes are sampled, not frozen. |
| `assert_layout` | `ref?: string\|string[]`, `selector?: string\|string[]` (one of them), `checks?: object`, `screenshotOnFail?: bool`, `screenshotPath?: string` | geometry proved without pixels. Checks: `exists`, `visible`, `stableFrames` (N animation frames, identical bbox), `box {x,y,w,h,tolerance}` (VIEWPORT css px from `DOM.getBoxModel`), `hitTarget` (`elementFromPoint` at the centre is the target or a descendant), `computed` (subset of `getComputedStyle`), `noOverflow` (`scrollWidth/Height <= clientWidth/Height + tolerance`), `inViewport`. Returns `{pass, checks:[{target,check,pass,expected,actual,delta}], targets:[...]}`; `screenshotOnFail` adds one deterministic capture's path/bytes/checksum |
| `layout` | `ref?`, `selector?`, `includeOverlaps?: bool` (default true) | every match's viewport `rect`, page-coordinate `box` (`DOM.getBoxModel`), content quad count, scroll size (`scrollWidth/Height` vs `clientWidth/Height`), computed `display`/`visibility`/`opacity`, a z-order hint (`paintIndex`, `zIndex`, `position`, `stackingContext`) and every overlapping pair with its intersection rect and area |
| `click` | `element: string` (CSS, or AX ref `@eN`), `frame?: string` (CDP frameId), `hoverFirst?: bool` (default false), `confirm?: bool` (default false; adds compact post-click `{url,title,readyState}`, no re-snapshot) | trusted pointer sequence at the exact float box centre: `mousePressed` + `mouseReleased` only, plus ONE `mouseMoved` positioning event when `hoverFirst:true` - no movement loop, no interpolation; `isTrusted:true` pointer/mouse/click events after scroll + hit-test; occluded targets are typed `not_actionable`, never a click into the overlay. `frame` scopes to that iframe (same-process CSS selectors; per-level owner hit-test up the ancestor chain; OOPIF without a mapped target is a typed error, never a main-frame click) |
| `type` | `element: string, text: string, submit?: bool, frame?: string, confirm?: bool` (default false; adds compact post-type confirmation from observed state) | focus + select-all in the (frame) realm, then trusted `Input.insertText` (`isTrusted:true` input event); the seed is replaced, not appended. File/date-like and non-editable targets are typed `not_editable`, never a silent no-op |
| `evaluate` | `expression: string, target?: string, frame?: string` | JSON-serialised JS result (`undefined` -> tool error, distinct from explicit `null`); `target` (CDP targetId) evaluates in that realm, `frame` (CDP frameId) in that iframe's isolated world |
| `wait_for` | `selector?, text?, ms?, networkIdle?: bool, idleMs?: number, expression?: string, ref?: string, condition?: "visible"\|"hidden"\|"gone"\|"enabled"\|"disabled"` (at least one field) | `{ ok: true }` when the condition holds or timeout elapses (max 15s); `expression` polls a JS predicate with backoff; targeted `ref`/`selector` + `condition` polls one element's exists/visible/disabled state (unknown/navigated refs are typed `stale_ref`, removed-node success only for `gone`/`hidden`) |
| `console` | `action?: "get"\|"drain"\|"clear", limit?: number` | buffered console messages + uncaught exceptions (ring buffer, cap 200) |
| `fetch_text` | `url: string` | fast path: plain HTTP GET with NO browser; HTML stripped to text (readability-style, no tags) |
| `close` | - | `{ ok: true }`; reaps the owned browser process tree (or detaches from an attached external engine, leaving it running) |
| `targets` | `action?: "list" \| "select", target?: string` | every CDP target with its stable id + the active page's frame tree; `select` makes a page target current |
| `network` | `action?: "get"\|"drain"\|"clear", filter?: string, limit?: number` | captured requests/responses (method/url/status/type/timing, cap 500) |

Rules: tools are **dumb primitives** - no planner, no LLM, no judgement-retries in the server
(RESEARCH rule 7). Selector grammar is deliberately tiny; anything fancier goes through `evaluate`.

## 2. Backend: two owned pinned engines, plus explicit attach (swap the engine, keep the contract)

| Tier | Backend | When | Notes |
| --- | --- | --- | --- |
| **Tier 0 (only launch)** | owned pinned Chromium: `shell` (`chrome-headless-shell`, default) or `chromium` (full `chrome-win64\chrome.exe`, opt-in) | now | per-engine versioned cache under `%LOCALAPPDATA%\gladius\chromium\`, provisioned by `scripts/fetch-chromium.ps1 -Engine shell|chromium|all` (both pinned 156.0.8078.80, self-hashed manifest records `browser` and `fullChromium`). Shell is headless-only; full Chromium is headless by default and headed only when explicitly requested (`--headed`/`GLADIUS_HEADED=1`); shell+headed is refused with `invalid_args`. Launched with `--remote-debugging-port <free> --user-data-dir <private> --no-first-run --no-default-browser-check --disable-backgrounding-occluded-Windows --disable-renderer-backgrounding --disable-background-timer-throttling --remote-allow-origins <http://127.0.0.1>:<port> about:blank` plus `--headless` for shell and headless full Chromium (omitted only for headed full Chromium), readiness via `GET /json/version`. The three `--disable-*` flags exist so a tab that is NOT the active page still renders, still screenshots and still runs its timers (asserted by the selftest). Full pin record: `docs/CHROMIUM.md`, launch contract: `docs/ENGINE.md`. |
| **Tier 1 (rejected)** | Lightpanda no-render | — | Rejected: no Windows target; AGPL-3.0 §13-only; text-only raster. |

Only these two owned pins are launchable; there is no ambient/system browser tier
and no cross-engine fallback. Full Chromium is opt-in, never automatic, and the
shell default cannot go headed.

Selection: `GLADIUS_CDP_URL` to **attach** to an existing endpoint instead of
launching (RESEARCH rule 5) — BUILT 2026-10-11: `ws://`/`wss://` connects
directly, `http://`/`https://` resolves via `GET <base>/json/version`; the
session/target flow after the connect is shared with the launch path —
otherwise the selected owned Chromium launch (`--engine shell|chromium` / `GLADIUS_ENGINE`,
default `shell`; `GLADIUS_CHROMIUM` overrides the browser path and must match the
selected engine/mode; `GLADIUS_CHROMIUM_CACHE` overrides the cache root). A headed
request (`GLADIUS_HEADED`, `--headed`) selects full Chromium headed, or fails closed
with typed `invalid_args` when `shell` was explicitly selected. Ownership: an attached engine
is NOT ours — `close` detaches the session
gladius opened and never kills, never sweeps. `GLADIUS_BACKEND_CAPS` declares `render`
(default) or `dom-only` (no rendering pipeline: `screenshot` refuses, never fakes).

## 3. MCP stdio frame shape

- Transport: **JSON-RPC 2.0 over stdio, newline-delimited** (one message per line) -
  **hand-rolled** in `src/mcp.rs` over `tokio` stdio and `serde_json`: no `rmcp` SDK, no
  external framing crate. STDOUT carries only protocol frames; all logs go to STDERR.
- Lifecycle: `initialize` -> `tools/list` (exactly the 14 tools above) -> `tools/call` ->
  stdio EOF / `close` -> shutdown.
- Each `tools/call` response is `{ content: [{ type: "text"|"image", ... }] }` per MCP content
  convention; `screenshot` writes a file by default and returns its path, bytes and checksum, adding a base64 `image` part only when `inline:true`. Everything else is `text`.
- Server answers `initialize` with **no browser running** (lazy start, §4) - cold MCP handshake
  must never pay browser-launch cost. The response carries `serverInfo.backend`
  (`chromium` or `external-cdp`) and `serverInfo.caps` (`render` or
  `dom-only`) so a client can see which engine and which caps it is talking to.

## 4. Browser lifecycle (lazy start, kill-tree on close)

```text
tools/call (first, non-close) --► resolve owned browser binary --► create fresh
      private profile --► spawn child
      (chrome-headless-shell on a free loopback port, private --user-data-dir)
      --► CDP connect --► new target/page --► execute --► keep warm for session
tools/call close  --OR--  stdio EOF --► terminate direct child (non-waiting) --► deadline-wrapped reap (2s) --► bounded kill-tree fallback (5s, job cover when present) --► reap --► bounded profile sweep (10s retries)
```

Attach variant (same flow after the connect, §2): `GLADIUS_CDP_URL` set --► resolve ws
endpoint (http:// via `/json/version`) --► CDP connect (no spawn, engine not
owned) --► shared target/session flow --► execute --► keep warm for session.
`close`/EOF on an attached engine detaches the session gladius opened
(`Target.detachFromTarget`) and drops the connection; the external process is left
running by design - no `kill_tree`, no pid kill, nothing deleted.

- **Lazy start:** no child process exists until the first browser-touching tool call.
- **One session per agent connection:** each stdio client gets its own browser context/page;
  contexts never leak across connections (RESEARCH rule 6).
- **Kill-tree on close:** the child is spawned in a Windows **job object**; `close`/EOF kills the
  job (whole owned-engine tree), then reaps. No orphans. Every owned launch also writes
  `%TEMP%/gladius-<pid>.json` (`pid`, `enginePid`, `profileDir`, `startedAt`) before readiness
  and removes it on close: it is the fallback authority for the launch path where job
  assignment failed, where the next launch kills a provable orphan (a live `enginePid` whose
  command line carries the recorded `--user-data-dir`) and then sweeps its profile. The job
  object stays the primary reaper.
- **Crash recovery:** a transport-dead **owned** engine is relaunched once, lazily, inside the
  call that finds it dead. That call is never silently retried (a mutation is never re-sent), and
  a relaunch that fails is a typed `engine_dead`/`respawn_failed` whose prose names `close`. An
  engine attached with `GLADIUS_CDP_URL` is never relaunched - `engine_dead`/`transport` says it
  is the caller's to restart. No watchdog threads, no pre-warming.

## 5. RAM / latency budget + how it is measured

| Budget | Target | Rationale |
| --- | --- | --- |
| MCP `initialize` (no browser) | **< 100 ms** cold | proves the server itself is free; browser cost is never on this path |
| First-action latency (incl. spawn+CDP) | **< 2 s** on dev Windows | owned-engine spawn + CDP handshake dominates; asserted, not hoped |
| Steady-state action p50 | **< 200 ms** (plus site/network) | CDP round-trip over `tokio-tungstenite`; `fastwebsockets` on standby if profiles implicate framing |
| Server RSS (own process) | **< 10 MB** | no GC runtime, no Node/Python next to the browser child |
| Browser child peak RSS | **< 250 MB** single page | owned engine, single page |

**Measurement (Windows-local, CI-runnable):**

- Cold start: `Measure-Command { Start-Process gladius.exe ... }` to first `initialize` response;
  timestamp deltas printed by the harness, asserted `< 100 ms`.
- Child RSS: sample the job-object child's `WorkingSet64` via `Get-Process` at 100 ms cadence
  during the gauntlet run; record peak, assert `< 250 MB`.
- Action latency: gauntlet (owning worker: `gauntlet/`) stamps `tools/call` send vs response
  per tool; p50/p95 reported per run.
- No cloud, no publish, headless/quiet - all measurement is local (`local only` constraint).

## 6. Trusted input, frame scoping, storage (G4/G5)

- **Trusted input (no synthetic-event spoofing):** `click` dispatches a real
  CDP pointer sequence (`mouseMoved`/`mousePressed`/`mouseReleased`) at
  main-frame viewport px after scroll-into-view, an
  `elementFromPoint` hit-test, and a 120 ms navigation-settle watch;
  `type` focuses + select-alls in the target realm, then trusted
  `Input.insertText` (real `input` events, `isTrusted:true`). An occluding
  overlay, a hidden/disabled target, or a non-editable input is a typed
  `not_actionable`/`occluded`/`not_editable` - the pointer never moves to
  the wrong surface..
- **Frame scoping:** `click`/`type` (and `snapshot`/`evaluate`) take `frame=` (CDP frameId from `targets`). Leaf
  geometry resolves in the frame realm; coordinates map to main-frame
  viewport px through the owner rect chain (owner `left/top` + padding +
  border per ancestor, JS rect chain - never `getContentQuads`). Every
  ancestor level is hit-tested in its own realm against the true stamped
  owners, so a mid-level overlay is `occluded` too. `@eN` refs are
  main-frame only (ref+`frame` is typed `invalid_args`); cross-origin frames
  work through isolated worlds on the page session. No OOPIF landing is
  claimed: this engine exposes no separate iframe target, so unmapped
  frames are typed errors, never silent main-frame actions.
- **Storage:** no dedicated tool. Page-realm Web Storage is read or written through `evaluate` scripts the caller supplies (script-level only). Cookies have no tool; `document.cookie` through `evaluate` reaches only the script-accessible subset, never HttpOnly cookies.
- **Every tool** carries a versioned `outputSchema` + `annotations`
  (`readOnlyHint`/`destructiveHint`/`idempotentHint`/`openWorldHint`), and
  every error carries a typed `structuredContent` code/reason - see §1 and
  the envelope contract.

## 6a. Determinism, focus and the no-OS-input guarantee

The hard constraint behind every one of these tools: **zero OS cursor
movement, zero OS keyboard injection, zero focus stealing, zero visible
window or terminal for the owned engine.** Everything rides CDP against an owned pinned
exe; the default `chrome-headless-shell` cannot go headed at all, and full Chromium
opens a window only when headed was explicitly requested. The one qualification is
the explicit attach seam: an engine the user started (`GLADIUS_CDP_URL`) is theirs
and not headless by construction, so gladius opens no tab there. Apart from the
explicitly requested headed full Chromium window, gladius itself never raises,
focuses or moves a window on any path.

- **Exact input, no animation.** `click` resolves the box centre as a float
  (sub-pixel) and dispatches `mousePressed` + `mouseReleased` at that point -
  no `mouseMoved` at all unless the caller passes `hoverFirst:true`, which
  adds ONE positioning event at the same point. No interpolation, no stepped
  path, no smoothing loop (`Browser::mouse_click`); `type` is `Input.insertText`. No OS input API is referenced anywhere.
- **Focus without foreground.** `attach_to` enables
  `Emulation.setFocusEmulationEnabled` on every session, so `:focus`,
  `document.hasFocus()` and focus-gated handlers behave as if the tab owned
  the focus while the operator's real focus is untouched. No
  `Page.bringToFront` exists on any path: activating a tab requires an
  explicit `targets select` / `tabs select`.
- **Background tabs keep working.** The launch adds
  `--disable-backgrounding-occluded-windows`,
  `--disable-renderer-backgrounding` and
  `--disable-background-timer-throttling` (`chromium_argv`). The selftest
  proves it: with the fixture in a background tab, a capture taken on that
  tab's own session matches the foreground capture and its
  `setInterval` keeps firing (25 ticks in 1.2 s instead of ~0-1).
- **Deterministic pixels.** `screenshot {deterministic:true}` pins metrics,
  applies the freeze walk (stylesheet, WAAPI/SMIL/media holds) over the main
  document, same-process frames and open shadow roots, waits for font STATUS,
  images and frames before capturing, then restores every override **and
  confirms the restore from the page** (bounded poll of viewport/dsf, the freeze
  stylesheet and `matchMedia`, with one re-apply if the clear did not land): an
  awaited CDP reply is not proof that the page has applied it. The motion
  preference is restored to the **engine/host default**, so the guarantee is
  "unchanged from the pre-capture value" - a host that asks for reduced motion
  (CI runners disable animations) reports `reduce` again afterwards, and the
  reply says whether the emulation was applied at all
  (`reducedMotionEmulated`). Two captures of the same page in the same engine
  return the same checksum - the assertion the selftest makes - and the reply
  says whether the capture actually settled (`settled`, `settleTimeouts`).
  Canvas, WebGL, video *frames* and cross-process iframes are **sampled**: no
  scroll, no canvas readback, no claim.
- **Geometry without pixels.** `assert_layout` and `layout` answer "where is
  it / is it really there" from `DOM.getBoxModel` + `Runtime.evaluate`, so a
  layout regression is caught and reported as numbers (`{check, pass,
  expected, actual, delta}`) instead of requiring an image diff.
- **Visual regression without a PNG crate.** There is no baseline store: compare deterministic `screenshot` checksums across captures and use `assert_layout` for geometry. Screenshot files are written to disk by default; pass `inline: true` only when image data is needed in the reply.
- **Captures are serialized.** `screenshot`, `assert_layout` (its
  `screenshotOnFail` capture) hold the execution lock, and the
  capture module holds a second connection-level lock across the whole
  mutation-and-restore window. Three concurrent deterministic captures with
  different forced geometry each report their own viewport and leave the
  page's own override intact; without that lock they all report the last
  override written (measured, and asserted by the selftest).
- **Cancellation cannot skip cleanup.** Those same tools also hold a
  per-call *section gate* for the whole call. `notifications/cancelled` marks the
  call cancelled and then aborts from a detached waiter that first takes the
  section gate — so the future can never be dropped mid-restore, and the
  execution lock is released only after metrics, emulated media, freeze
  stylesheet is back to its prior state. The cancel is
  answered **immediately** with a typed `cancelled`/`client_cancelled` tool
  result; the restore keeps running behind that answer, so cleanup is never
  traded for latency and the caller never waits in silence. (A duplicate-id
  supersede still emits nothing for the superseded call: the newest generation
  answers for that id.) The gate is acquired
  BEFORE the decisive liveness recheck, so a cancel that lands in the entry
  window stops the call at the gate instead of admitting it into the section;
  the abort waiter holds the gate across `handle.abort()` for the same reason.
  A cancel that arrives before the section starts (pre-start, or waiting for
  the lock) aborts immediately, exactly as before. `GLADIUS_TEST_CRITICAL_DELAY_MS` is the
  test-only hook that widens the window so the cancellation tests can cancel
  deterministically; it is never set in production.
- **Every call has a total budget.** One `tools/call` runs inside a budget
  (90 s by default, `_budgetMs` 2000..600000 per call, `GLADIUS_TOOL_BUDGET_MS`
  for tests) that covers the lock wait, the section wait and the tool work, so a
  wedged renderer stops at the budget instead of at a 30 s CDP timeout
  multiplied by the phases. Past it the call answers `timeout` /
  `budget_exceeded` with `tool` and `budgetMs`, and the execution lock is
  released. A call that restores page state is never dropped mid-section: it
  finishes its restore after the answer, exactly like a cancelled one.
  `_budgetMs` is the one argument every tool accepts without declaring it — the
  dispatcher strips and validates it before any tool's unknown-argument gate.

## 7. Non-goals (explicit)

Multi-browser support (Chromium-family only), vision/coordinate grounding, PDF generation,
fleet/cloud operation, in-server planning or LLM calls, and any dependency on Node.js,
Python, or Playwright at runtime. Those live in other systems (see RESEARCH.md); gladius is
the fast local minimum underneath them.

**Sampled, not frozen.** Canvas, WebGL, video *frames*, cross-process iframes and
below-the-fold content that needs a scroll to exist are outside the freeze. A
deterministic capture does not scroll, so `loading="lazy"` content below the fold is
captured unloaded, and it does not touch a canvas or a WebGL surface at all. Where a
page's pixels come from one of those, the honest word is **sampled**: two captures may
differ, and nothing in gladius claims otherwise.
