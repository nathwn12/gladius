# gladius GUIDE

The manual. `README.md` has the install and the capability list; this file has
the model, every option, every tool and every failure worth knowing.

- [1. How it works](#1-how-it-works)
- [2. Configuration](#2-configuration)
- [3. Tools](#3-tools)
- [4. Troubleshooting](#4-troubleshooting)
- [5. Limitations](#5-limitations)

---

## 1. How it works

### Two processes, one of which you install

`gladius-mcp` is a dependency-free Node launcher. `gladius` is the Rust MCP
server it runs. The launcher owns provisioning and paths; the server owns the
browser. The launcher passes `GLADIUS_EXPECTED_VERSION` to the child, and the
server refuses to serve if its own version differs, so a half-updated cache is
an error rather than a mixed-version pair.

### Provisioning (launcher, first real run only)

On the first run that is not a diagnostics flag, the launcher provisions two
artifacts, each sha256-verified before and after extraction. Any mismatch
refuses and writes nothing.

| Artifact | Source | Cache location |
| --- | --- | --- |
| Server runtime bundle | the runtime zip bundled inside this npm tarball under `bin/` (npm is the release and the only supported source; no GitHub Release page exists). Pre-bundle versions are legacy and unsupported: their manifest URL points at an empty Releases page and may 404. | `%LOCALAPPDATA%\gladius\engine\<serverVersion>-<bundleSha8>\` |
| `chrome-headless-shell` `156.0.8078.80` (default `shell`) | Google's Chrome-for-Testing endpoint (~120 MB) | `%LOCALAPPDATA%\gladius\chromium\<version>-<zipSha8>\` (`156.0.8078.80-10a77466`) |
| full Chromium `chrome-win64` `156.0.8078.80` (opt-in `chromium`, headless/headed) | Google's Chrome-for-Testing endpoint (~198 MB) | `%LOCALAPPDATA%\gladius\chromium\<version>-<zipSha8>\` (`156.0.8078.80-16edb57d`) |

Only the selected browser engine is provisioned: the default `shell` run never fetches
full Chromium; `--engine chromium` (or headed mode) fetches `fullChromium` instead.
`GLADIUS_CDP_URL` attach and an explicit `GLADIUS_CHROMIUM` skip browser provisioning
entirely. All caches are reused on later runs and re-verified each time. `--doctor` and
`--print-manifest` print both pinned engines, the selected engine and the resolved
paths, and exit 0 - they perform no network access and provision nothing.

The browser is never redistributed: our own manifest is the integrity root,
because the Chrome-for-Testing endpoints publish no hashes. Pin record:
[`CHROMIUM.md`](CHROMIUM.md).

### Launch (server, first browser-touching tool call)

The server starts no process until a tool actually needs the browser, so the
MCP `initialize` handshake never pays launch cost.

1. Resolve the engine: `GLADIUS_CDP_URL` to **attach** to an endpoint you
   started, otherwise the owned engine selected by `--engine`/`GLADIUS_ENGINE`
   (`shell` default, headless-only; `chromium` full Chromium, headless by
   default and headed only when `--headed`/`GLADIUS_HEADED` is explicitly set).
   An explicit `GLADIUS_CHROMIUM` path wins over the cache but must match the
   selected engine and mode; mismatch is a typed `invalid_args` error before
   spawn. `shell` + headed is refused with `invalid_args`.
2. Create one fresh private profile directory, then spawn the selected pinned
   exe with `--remote-debugging-port=<free> --user-data-dir=<private>
   --no-first-run --no-default-browser-check
   --disable-backgrounding-occluded-windows --disable-renderer-backgrounding
   --disable-background-timer-throttling --remote-allow-origins=<port> about:blank`,
   adding `--headless` for the shell and for headless full Chromium and omitting
   it only for explicitly headed full Chromium. Spawn uses `CREATE_NO_WINDOW`; poll
   `GET /json/version` for `webSocketDebuggerUrl` (30 s deadline,
   `GLADIUS_STARTUP_TIMEOUT_SECS` overrides it).
3. Connect over CDP, open a page, run the call, and keep the browser warm for
   the rest of the session.

The three `--disable-*` flags are the background-correctness contract: a tab
that is not the active page still renders, still screenshots and still runs its
timers.

`close` (or stdio EOF) terminates the child and reaps the whole tree through a
Windows job object, then sweeps the private profile. On an **attached** engine
(`GLADIUS_CDP_URL`) `close` only detaches the session it opened - your process
is left running and nothing of yours is deleted.

### Transport

JSON-RPC 2.0 over stdio, newline-delimited, hand-rolled in `src/mcp.rs`. STDOUT
carries only protocol frames; every log line goes to STDERR. Lifecycle:
`initialize` -> `tools/list` -> `tools/call` -> `close` or EOF.

Each `tools/call` result is `{ content: [...] }`; `screenshot` writes a file by
default and returns its `path`, `bytes` and `checksum`. It adds a base64 `image`
part only when `inline: true`. Everything else is `text`. `initialize` reports
`serverInfo.backend` (`chromium` or `external-cdp`) and `serverInfo.caps`
(`render` or `dom-only`), so a client can see which engine it is talking to.

---

## 2. Configuration

### Launcher flags

| Flag | Default | Effect |
| --- | --- | --- |
| *(none)* | - | Provision the pinned runtime plus the selected browser engine on first run, then serve MCP over stdio. |
| `--engine <name>` | `shell` | Owned engine: `shell` (default, headless-only `chrome-headless-shell`) or `chromium` (full Chromium, headless or headed). Also `--engine=<name>`. |
| `--headed` | off | Run full Chromium with a visible window. Implies `--engine chromium`; `--engine shell --headed` is refused before provisioning. |
| `--doctor` | off | Print the pinned manifest and resolved cache paths, exit 0, no network. |
| `--print-manifest` | off | Alias of `--doctor`. |
| `--version` | off | Print the launcher version, exit 0, no network. |
| `--help`, `-h` | off | Print usage, exit 0. |

Any other flag prints usage and exits 2.

### Server subcommands

`gladius [mcp [--engine shell|chromium] [--headed]|selftest|--version]`. `mcp` is
the default (no argument). The launcher always invokes `mcp` and forwards the
selected engine/headed flags; `selftest` and `--version` are local diagnosis.
`--engine` accepts `shell` or `chromium`; `--headed` selects full Chromium
headed. `shell` + headed, an unknown flag, or an unknown engine value is a typed
`invalid_args` error and exits 2 before anything resolves or spawns.

### Environment variables

| Variable | Default | Effect |
| --- | --- | --- |
| `GLADIUS_ENGINE` | `shell` (headed implies `chromium`) | Owned engine: `shell` (aliases `headless-shell`, `headless`) or `chromium` (aliases `chrome`, `full`), case-insensitive. An unknown value is a typed `invalid_args` error. |
| `GLADIUS_CHROMIUM` | unset | Absolute path to your own browser binary matching the selected engine: `chrome-headless-shell.exe` for `shell`, `chrome-win64/chrome.exe` for `chromium`. When set and non-blank it wins over the cache, and browser provisioning is skipped entirely. Must be a file; shell+headed, engine/kind mismatch, and unknown names are typed `invalid_args` errors before spawn. |
| `GLADIUS_ENGINE_CACHE` | `%LOCALAPPDATA%` | Root for the runtime cache; the versioned `<serverVersion>-<bundleSha8>` folder lives under it. |
| `GLADIUS_CHROMIUM_CACHE` | `%LOCALAPPDATA%` | Root for the browser cache; the versioned `<version>-<zipSha8>` folder lives under it. |
| `GLADIUS_ENGINE_BUNDLE` | unset | Path to a local runtime zip that overrides the zip bundled under `bin/`; verify and extract it instead. Pre-publish diagnostics only; size and sha256 are still checked. |
| `GLADIUS_MCP_ALLOW_NON_WINDOWS` | unset | Set to `1` to bypass the Windows-only gate for diagnostics. The server runtime still runs on Windows x64 only. |
| `GLADIUS_EXPECTED_VERSION` | set by launcher | The version the launcher expects. A mismatch makes the server refuse to serve rather than run a mixed pair. Do not set it by hand. |
| `GLADIUS_CDP_URL` | unset | Attach to an engine you already run instead of launching one. `ws://`/`wss://` connects directly; `http://`/`https://` resolves via `GET <base>/json/version`. That engine is yours: `close` detaches and never kills. |
| `GLADIUS_HEADED` | unset | Truthy (`1`/`true`/`yes`/`on`, or anything except empty/`0`/`false`/`no`/`off`) runs full Chromium with a visible window; implies `chromium` unless `shell` was named, which is refused with `invalid_args`. Default is headless. |
| `GLADIUS_BACKEND_CAPS` | `render` | `render` or `dom-only`. `dom-only` declares no rendering pipeline: `screenshot` refuses with `capability_gated` / `dom_only` instead of returning a fake image. Any other value is an error. |
| `GLADIUS_TOOL_BUDGET_MS` | `90000` | Total budget for one `tools/call`, in milliseconds. A per-call `_budgetMs` argument (`2000`..`600000`) overrides it. |
| `GLADIUS_STARTUP_TIMEOUT_SECS` | `30` | Deadline for the owned-engine readiness poll, in seconds. |

Test-only hooks, never set in production: `GLADIUS_TEST_CRITICAL_DELAY_MS`,
`GLADIUS_TEST_ENTRY_MS`, `GLADIUS_TEST_ABORT_HOLD_MS`,
`GLADIUS_TEST_ABORT_SKIP`, `GLADIUS_TEST_DROP_MEDIA_CLEAR`,
`GLADIUS_TEST_SCRATCH_REJECT_BACKGROUND`. They widen cancellation Windows and
force failure paths so the suite can hit them deterministically.

### Installing a version

Use `@latest`. Only a published tarball that actually carries the runtime zip
under `bin/` is supported, so verify its contents before pinning an exact
version. npm versions are immutable: versions published before bundling cannot
gain the zip and are legacy and unsupported - their manifest URL points at an
empty Releases page and may 404. Version tags (`vX.Y.Z`) are history markers
only; npm is the release. Global installs are refused by the package's
`preinstall` script.

### Fresh installs are offline for the runtime

The pinned server runtime ships inside the npm tarball, so provisioning it on
first run needs no network. The browser is still fetched from Google's
Chrome-for-Testing endpoint on first run; `GLADIUS_CHROMIUM` can supply a binary
you already hold. `GLADIUS_ENGINE_BUNDLE` overrides the bundled zip with a file
you hold (diagnostics only) - size and sha256 are checked either way.

---

## 3. Tools

14 tools, all dumb primitives: no planner, no LLM, no judgement-retries in the
server. The selector grammar is deliberately tiny; anything fancier goes through
`evaluate`. Every example below is the `arguments` object of a `tools/call`.

### Navigate and manage the session

#### `navigate`

- **Args:** `url: string`
- **Returns:** page `url` and `title` once the load event fires. A load that never settles is a typed `timeout` error.
- **Example:** `{"url": "https://example.com"}`

#### `targets`

- **Args:** `action?: "list" | "select"`, `target?: string`
- **Returns:** every CDP target with its stable id, plus the active page's frame tree. `select` makes a page target current.
- **Example:** `{"action": "list"}`

#### `close`

- **Args:** none
- **Returns:** `{ "ok": true }`. Reaps the owned browser tree; on an attached engine it detaches and leaves your process running.
- **Example:** `{}`

### Read the page

#### `snapshot`

- **Args:** `mode?: "ax" | "text"` (default `ax`), `frame?: string` (CDP frameId), `offset?: number` (line index, default `0`), `snapshotId: string` (REQUIRED when `offset > 0`: the id the `offset:0` reply returned), `filter?: string`, `role?: string`
- **Returns:** the real Accessibility tree, one line per actionable node with a stable ref (`@e1`, `@e2`, ...), role/name/value, plus page text capped at 8000 chars per page. Hidden and `aria-hidden` subtrees are excluded; `text` is text-only. `frame` scopes it to that iframe.
- **Filtered presentation:** `filter` is a case-insensitive substring matched against role, name, tag, value and ref; `role` is an exact AX-role match (case-insensitive). Filtering narrows only the presented lines and `nodes`; the full ref table is stored unchanged, refs are never renumbered, and a ref shown by a filtered page acts exactly like any other ref. A filtered reply adds `filtered: true`, `totalNodes` (all nodes) and `filteredNodes` (matches); the default reply is unchanged. `offset` then indexes the filtered lines. Reuse the same `filter`/`role` on later pages (omitting them continues the cached presentation; supplying a different filter is a typed `snapshot_expired` error - re-snapshot from `offset: 0` to change it). `filter`/`role` with `mode: "text"` is a typed `invalid_args` error.
- **Paging:** when the render exceeds 8000 chars the reply carries `snapshotId`, `totalLines` and `nextOffset`; call again with that `offset` and that `snapshotId` (same `mode`/`frame`) to read the next page. `snapshotId` is required for any `offset > 0` (paging slices one cached render and never re-renders). Pages are slices of one cached render, so refs stay valid across pages - a ref from page 2 acts exactly like a ref from page 1. `nextOffset` is `null` on the last page only; a render whose single line alone exceeds the 8000-char cap is a typed error (re-snapshot with `mode:"text"`) instead of a `nextOffset:null` dead end.
- **Refs:** refs are backend node ids, not page attributes. No `data-gladius-ref` is written into your page, and a ref inside an open shadow root is actionable by `click` and `type`. `layout`/`assert_layout` measure the same element a ref names, and a ref whose node was removed is a typed `stale_ref` on every one of them. Refs minted by a `frame` snapshot are view-only: every ref consumer (`click`, `type`, `wait_for`, `layout`/`assert_layout`, screenshot `element`) denies them with typed `invalid_args`/`bad_value` (frame= selector actions stay available where supported), because their geometry is frame-local and would act on wrong main-page coordinates.
- **Masking:** sensitive attributes are checked via CDP for every `input`/`textarea`/`select` regardless of AX role (role spoofing cannot unmask); masked values are shown as bullets.
- **Example:** `{}` then `{"offset": 120, "snapshotId": "s7"}`

#### `evaluate`

- **Args:** `expression: string`, `target?: string` (CDP targetId), `frame?: string` (CDP frameId)
- **Returns:** the JSON-serialised result. `undefined` is a tool error, which stays distinct from an explicit `null`. `evaluate` gives script-level effects only, with untrusted events (`isTrusted:false`): hover/select handlers, `history` and page storage work that way. It is not a trusted-keyboard, viewport-sizing (`resizeTo` is a no-op in headless-shell) or native-dialog replacement (a page `alert`/`confirm` override covers page calls only). There is no raw CDP tool.
- **Example:** `{"expression": "document.title"}`

#### `console`

- **Args:** `action?: "get" | "drain" | "clear"`, `limit?: number`
- **Returns:** buffered console messages and uncaught exceptions from a ring buffer capped at 200 entries.
- **Example:** `{"action": "get", "limit": 50}`

#### `network`

- **Args:** `action?: "get" | "drain" | "clear"`, `filter?: string`, `limit?: number`
- **Returns:** captured requests and responses (method, url, status, type, timing), capped at 500 entries.
- **Example:** `{"action": "get", "filter": "api"}`

#### `fetch_text`

- **Args:** `url: string`
- **Returns:** the page text with tags stripped and scripts dropped, from a plain HTTP GET with **no browser involved**.
- **Example:** `{"url": "https://example.com"}`

### Act on the page

#### `click`

- **Args:** `element: string` (CSS or AX ref `@eN`), `frame?: string`, `hoverFirst?: bool` (default `false`), `confirm?: bool` (default `false`)
- **Returns:** `{ "ok": true }` after a trusted `mousePressed` + `mouseReleased` pair at the exact float box centre (`isTrusted: true` events, after scroll and hit-test). `hoverFirst: true` adds one `mouseMoved`. An occluded target is a typed `not_actionable`, never a click into the overlay. `confirm: true` adds a compact `confirm: {url, title, readyState}` read once after the click settles (omitted if unreadable; the action never fails because the read did) - it never re-snapshots, so refs are untouched.
- **Example:** `{"element": "@e3"}`

#### `type`

- **Args:** `element: string`, `text: string`, `submit?: bool`, `frame?: string`, `confirm?: bool` (default `false`)
- **Returns:** `{ "ok": true, "valueLength": N }` after focus, select-all and a trusted `Input.insertText`; the seed is replaced, not appended. `confirm: true` additionally carries `confirm: {url, title, readyState, valueLength}` from the already-observed post-type state (omitted if unreadable; no re-snapshot). `valueLength` is the field's real length after the insert (never its value); when it differs from the typed text's UTF-16 length the reply adds a `note` (a `maxlength`, `pattern`, or an input handler transformed it) - the call still succeeds. File/date-like and non-editable targets are a typed `not_editable`.
- **Example:** `{"element": "#q", "text": "gladius", "submit": true}`

### Wait and prove layout

#### `wait_for`

- **Args:** at least one of `selector?: string`, `text?: string`, `ms?: number`, `networkIdle?: bool`, `idleMs?: number`, `expression?: string`, plus the targeted form `ref?: string` (`@eN`) with `condition?: "visible" | "hidden" | "gone" | "enabled" | "disabled"` (default `visible` when `ref` is given; `condition` also applies to `selector`)
- **Returns:** `{ "ok": true }` when the condition holds. On expiry the call is a typed `timeout` error (`structuredContent.code = "timeout"`), never a silent `ok:true` (maximum 15 s). `expression` polls a JS predicate with backoff. Targeted waits poll one element's measured state (exists/visible/disabled) and reply `{ok:true, condition, target}`. Stale handling is explicit: an unknown or navigated-away ref is a typed `stale_ref` immediately (it never counts as `gone`); an issued ref whose node is removed satisfies `gone`/`hidden` and is a typed `stale_ref` for `visible`/`enabled`/`disabled`. `condition` with `text`/`expression`, or `ref` with `selector`/`text`/`expression`, is a typed `invalid_args` error. `ms: 0` with a targeted condition performs one immediate check instead of the plain delay's no-op success.
- **Example:** `{"selector": "#results", "ms": 5000}`

#### `assert_layout`

- **Args:** `ref?: string | string[]` or `selector?: string | string[]` (exactly one of them), `checks?: object`, `screenshotOnFail?: bool`, `screenshotPath?: string`, `deterministic?: bool` (default `false`)
- **Returns:** geometry proved without pixels: `{ pass, checks: [{ target, check, pass, expected, actual, delta }], targets: [...] }`. Checks are `exists`, `visible`, `stableFrames`, `box {x,y,w,h,tolerance}`, `hitTarget`, `computed`, `noOverflow`, `inViewport`. `screenshotOnFail` adds one deterministic capture's path, bytes and checksum. `deterministic: true` measures under the same freeze a deterministic capture uses and echoes `freezeApplied: true` - the only way to compare geometry with that capture, because **a deterministic capture measures the animation-off state**: `animation: none` resets a mid-flight transform to its untransformed base box. `animation-play-state: paused` is deliberately not the default, because a paused animation keeps a wall-clock-dependent frame.
- **Selector cap (500):** selector matching over 500 returns a typed `invalid_args`/`bad_value`; there is no partial assert_layout pass/fail.
- **Example:** `{"selector": "#hero", "checks": {"visible": true, "inViewport": true}}`

#### `layout`

- **Args:** `ref?` or `selector?`, `includeOverlaps?: bool` (default `true`)
- **Returns:** every match's viewport `rect`, calibrated `box` (viewport CSS px; `documentBox` is document coords derived from the per-session calibrated `DOM.getBoxModel` mode – viewport vs document – decided at bind time against `DOM.getContentQuads` and scroll), content quad count, scroll size, computed `display`/`visibility`/`opacity`, a z-order hint (`paintIndex`, `zIndex`, `position`, `stackingContext`), and every overlapping pair with its intersection rect and area.
- **Selector cap (500):** selector matching over 500 returns a typed `invalid_args`/`bad_value`.
- **Overlap deadline:** overlap computation is chunked and yields; if it exceeds the call budget (GLADIUS_TOOL_BUDGET_MS, default 90s) it aborts with typed `timeout`/`budget_exceeded` instead of returning partial pairs.
- **Example:** `{"selector": ".card", "includeOverlaps": true}`

### Pixels

#### `screenshot`

- **Args:** `fullPage?: bool`, `path?: string` (absolute only), `inline?: bool` (default `false`), `fmt?: "png" | "jpeg"`, `quality?: number` (0-100, jpeg only - ignored for png), `max_px?: number` (caps the longest edge in pixels, not the total pixel count), `scale?: number`, `deterministic?: bool` (default `false`), `width?: number`, `height?: number` (only with `deterministic`), `element?: string` (CSS selector or AX ref `@eN`, main frame only), `clip?: {x, y, width, height}` (page coordinates, CSS px)
- **Returns:** the written file `path`, `bytes` and a FNV-1a `checksum` (image data only when `inline: true`), plus `size` (the PNG's real pixel width/height, parsed from its IHDR chunk - on `fullPage` this is taller than `viewport` by construction), `viewport`, `deviceScaleFactor`, `url`, `bytes` and a FNV-1a `checksum`. `deterministic: true` pins the capture so two captures of the same page in the same engine produce the same PNG bytes; the scope of the freeze is the main document, same-process frames, open shadow roots, CSS animation, WAAPI, SMIL and media (see `freeze`). Canvas, WebGL, video *frames* and cross-process iframes are **sampled**, not frozen. It fixes metrics, applies the freeze walk, waits for fonts (by `FontFace` status), images and animation frames, and restores everything afterwards. Byte-identity assumes gladius's own PNG encoder: an attached engine may encode differently. Note that no scrolling is performed: below-the-fold `loading="lazy"` content is captured unloaded. A deterministic reply also carries `settled` (did every settle wait finish in budget?), `settleTimeouts` (the closed set `fonts`/`images`/`raf`/`settleCap` that lost), `fontsPending` (how many `FontFace`s were still `loading` when the shot was taken), `freezeMode`/`freeze` are present only when the freeze walk succeeded (omitted when it failed - the PNG is still returned, only the claim changes). Fonts are waited by status - `document.fonts.status` plus every face `loaded` or `error` - so a `font-display:swap` page that swaps late is reported, not repaired. Refuses with `capability_gated` under `dom-only`.
- **Document pinning:** plain (non-deterministic) captures also pin the document token; if the document changes mid-capture the call aborts with typed `target_changed`/`raced` and never returns foreign-document pixels.
- **Element/region captures:** `element` (selector or `@eN` ref) and `clip` (an explicit page-coordinate region) capture one bounded region through the CDP `clip` (with `captureBeyondViewport`), and the reply echoes `clip: {x, y, width, height, scale}`. Element geometry is measured at capture time - under the deterministic freeze and viewport when `deterministic: true` - so the clip always matches the pixels. Strict exclusions: `element` + `clip`, or either with `fullPage: true`, is a typed `invalid_args` error; unknown `clip` keys are rejected, not ignored. Bounds: clip width/height must be in (0, 16384], x/y must be finite and >= 0, and the scaled pixel size is capped (16384 px per side, 64M px total). The same 16384px-per-side / 64M-pixel bound is enforced before capture for every capture kind - scaled and full-page captures and deterministic `width`/`height` included - so use `max_px` to shrink a tall full-page capture into bounds. The CDP WebSocket transport uses an explicit `max_message_size`/`max_frame_size` of 342,381,968 bytes (341,333,392-char `MAX_CAPTURE_B64_LEN` base64 payload + 1,048,576 bytes JSON/protocol headroom); this is the inbound message/frame memory bound so declared capture responses do not fail at transport. A missing element is a typed `invalid_target`; a zero-size (hidden, empty, or outside the page) element is a typed `not_actionable`/`hidden`; a clip origin outside the page bounds is a typed `invalid_args`; a removed ref is a typed `stale_ref`. `max_px`/`scale` apply within the clip. `quality` is jpeg-only and ignored for png. The path-only default file behaviour is unchanged.
- **Example:** `{"deterministic": true, "fullPage": true}` or `{"element": "#hero"}` or `{"clip": {"x": 0, "y": 0, "width": 400, "height": 300}}`

## 4. Troubleshooting

| Symptom | Cause | Fix |
| --- | --- | --- |
| `global install refused` | The package's `preinstall` refuses `npm i -g` on purpose. | Install the way the README's Install section shows: through `npx`, never globally. |
| `platform: windows-x86_64 only` at startup | You are not on Windows x64. | Nothing to install around it - the runtime is Windows x64 only. `GLADIUS_MCP_ALLOW_NON_WINDOWS=1` bypasses the gate for diagnostics only. |
| `version mismatch: launcher X, engine Y` | A stale runtime cache paired with a newer launcher. | Run `--doctor` to see the skew, then reinstall at `@latest` the way the README's Install section shows. |
| Provisioning refuses and writes nothing | The bundled (or override) zip's hash or size did not match the pinned manifest. | Delete the versioned cache folder named by `--doctor` and retry; if it repeats, the installed tarball is corrupt - reinstall `@latest`. |
| First tool call takes seconds | The browser is provisioning or spawning. | Expected once. `--doctor` shows the resolved paths without downloading. |
| `stale_ref` | The `@eN` ref came from an older `snapshot`, the node was removed, or the page navigated. | Re-run `snapshot` and use the new ref. Shadow-DOM refs are supported. |
| `not_actionable` | The target is covered by another element or never became clickable. | Close the overlay, scroll it into view, or assert with `assert_layout` first. |
| `shadow_closed` / `unreachable` | The element lives inside a **closed** shadow root: it exists, but no selector can see into a closed root, so `document.querySelector` cannot match it and `layout` cannot measure it. | Take the `@eN` ref from `snapshot` and use that: the accessibility tree does cross a closed root, and the ref resolves through a backend node id, so `click`/`type`/`assert_layout` all work with it. |
| `not_editable` | `type` hit a file/date-like or non-editable node. | Choose an editable text target. There is no `upload` tool for file inputs. Use `evaluate` script-level only for exotic editors. |
| `capability_gated` / `dom_only` on `screenshot` | `GLADIUS_BACKEND_CAPS=dom-only` is set. | Unset it to get the `render` pipeline back. |
| `headed` + `shell` refused (`invalid_args`) | `--headed`/`GLADIUS_HEADED` was combined with `--engine shell`/`GLADIUS_ENGINE=shell`. | Use `--engine chromium --headed` (or unset the engine so headed implies full Chromium). |
| `timeout` from `navigate` or `wait_for` | The load or the predicate never settled (15 s cap on `wait_for`). | Poll with `wait_for`, or read `network` and `console` to see what stalled. |
| `timeout` / `budget_exceeded` | The call ran past its total budget (90 s by default) - a wedged renderer or a page that never settles. The call is stopped and the execution lock is released, so the next call runs. | Raise `_budgetMs` (2000..600000) for a call that legitimately needs longer, or read `network`/`console` to see what stalled. |
| `cancelled` / `client_cancelled` | You sent `notifications/cancelled` for that call, so it stopped. The answer arrives immediately; the page's overrides are restored behind it. | Nothing is retried. Re-issue the call if you still want it. |
| `engine_dead` | The engine connection died: `respawn_failed` means the owned browser did not come back from its single automatic relaunch; `transport` means the socket closed (an engine you attached with `GLADIUS_CDP_URL` is never gladius's to restart). A CDP send timeout marks the connection dead (shared.dead), so subsequent calls surface typed `engine_dead`/recover rather than retrying blindly. | Call `close` and retry - the next call launches a fresh engine. For an attached engine, start yours again first. |
| `js_error` | The page's own JavaScript failed the call: `thrown` means the expression threw (the prose carries the exception), `undefined_result` means it evaluated to `undefined` where a value was required. | Fix the expression - this is your page's code, not the engine's. An explicit `null` is a value and is not an error. |
| Engine readiness never arrives | Spawn worked but `/json/version` stayed silent past the 30 s deadline. | Raise `GLADIUS_STARTUP_TIMEOUT_SECS` on a slow machine; otherwise check `GLADIUS_CHROMIUM` matches the selected engine (`chrome-headless-shell` for `shell`, `chrome-win64\chrome.exe` for `chromium`), or re-run `scripts/fetch-chromium.ps1 -Engine shell|chromium`. |
| `--help` exits 2 | An unknown flag was passed. | Only `--doctor`, `--print-manifest`, `--version`, `--help` and `-h` exist. |

Server logs go to STDERR. If a client shows nothing, check its MCP server log
rather than the chat - STDOUT belongs to the protocol.

---

## 5. Limitations

- **Windows x64 only.** No other platform runs the server runtime.
- **Chromium-family only.** No Firefox, no WebKit, no multi-browser support.
- **Default is headless-only; headed is opt-in.** The default `shell` engine is
  `chrome-headless-shell`, which cannot go headed at all. A visible owned window
  exists only when full Chromium is selected and headed is explicitly requested
  (`--engine chromium --headed` or `GLADIUS_HEADED=1`); shell + headed is refused
  before launch. External attach (`GLADIUS_CDP_URL`) is unchanged. Full decision
  record: [`HEADED-MODE.md`](HEADED-MODE.md).
- **No OS input, ever.** Everything rides CDP: no cursor, no keyboard injection,
  no focus stealing, no window to raise. This is a guarantee, not a setting.
- **No attribute-based refs.** Refs are backend node ids; no snapshot mode stamps `data-gladius-ref` into the page.
- **A closed shadow root is reachable by ref, never by selector.** The
  accessibility tree crosses a closed root, so a `snapshot` `@eN` ref resolves
  there and every action tool works with it; no selector does, so a selector
  aimed inside a closed root is a typed `shadow_closed`/`unreachable` (with the
  `@eN` lever in the prose), never a `not_found` that reads as "the element is
  not there". There is deliberately no `>>>`-style piercing syntax: it would
  promise what `querySelector` cannot do.
- **No vision or coordinate grounding.** `snapshot` and `@eN` refs are the
  contract; there is no model in the server.
- **Determinism is scoped, and the docs say so.** The freeze covers the main
  document, same-process frames, open shadow roots, CSS animation, WAAPI, SMIL
  and media playback. Canvas, WebGL, video *frames*, cross-process iframes and
  below-the-fold lazy content are **sampled**, not frozen: no scrolling is
  performed and no canvas is read back.
- **No PDF generation, no fleet or cloud operation, no in-server planning or LLM
  calls.** gladius is the fast local minimum underneath those systems.
- **The runtime is offline; the browser is not.** The server runtime ships in
  the npm tarball and provisions without network. The browser comes from
  Google on first run.
- **Only bundled tarballs are supported.** Use `@latest`, and verify a tarball
  contains `bin/gladius-v<version>-windows-x86_64.zip` before pinning it.
  Pre-bundle versions are immutable, legacy and unsupported: their manifest URL
  points at an empty Releases page and may 404.
- **One page per connection.** Each stdio client gets its own browser context and
  page; contexts never leak across connections.

Architecture, budgets and the frozen tool contract:
[`ARCHITECTURE.md`](ARCHITECTURE.md). Engine launch contract:
[`ENGINE.md`](ENGINE.md). Headed-mode decision:
[`HEADED-MODE.md`](HEADED-MODE.md).
