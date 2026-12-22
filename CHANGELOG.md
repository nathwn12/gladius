# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/).

## [0.10.1] - 2026-12-22

### Changed

- Stderr structured-log format: daemon diagnostics on stderr now use timestamped `LEVEL target message` lines (`ERROR`/`WARN`/`INFO`/`DEBUG`, one line per event) instead of the previous `[gladius] ...` lines; stdout still carries JSON-RPC alone in serve mode. Observed in the uncommitted `swarm/gladius` working tree on 2026-12-22 (`src/main.rs` new `log` module emitting `"{stamp} {LEVEL} {target} {message}"` to stderr, and `crate::log::*` call sites in `src/mcp.rs` replacing `eprintln!`); no commit in `v0.10.0..HEAD` (`3e385f1`..`e4bed2a`, 11 commits checked) carries this yet, so confirm the commit hash and final wording when core lands before flipping this section.
- Tool input-schema tightening: `src/tools.rs` input schemas in the uncommitted `swarm/gladius` working tree add `minLength: 1` (for example `navigate.url`, `click`/`type` `element`, `screenshot.path`) and `maximum` bounds (for example screenshot `clip` `x`/`y` up to 1000000 and `width`/`height` up to 16384, `wait_for` `ms` up to 15000 and `idleMs` up to 5000, `console`/`network` `limit` up to 200/500); calls outside the new bounds may now be rejected at schema validation. Same provenance as above: working-tree evidence only, no commit in `v0.10.0..HEAD` (`3e385f1`..`e4bed2a`) carries this yet, so confirm the commit hash and the shipped bounds when core lands.
- Release pipeline: `release.yml` restored for npm trusted publishing, and npm publish split into a solo npm-release action (`e4bed2a` `ci: restore release.yml for npm trusted publishing (#96)`, `84f7b8d` `ci: split npm publish into solo npm-release action`). Release-lane only; no server behaviour change is claimed.
- Code comments purged across the tree (`05a0994` `chore(comments): purge code comments (#91)`). No behaviour change claimed.
- Dead selftest helper and a stale comment removed (`3e385f1` `chore: remove dead selftest helper and stale comment`); the selftest subcommand was already feature-gated out of the release binary (see `[0.10.0]`).

### Fixed

- Uniform `resultType` on modern results, with real modern conformance probes (`7b33763` `fix(mcp): uniform resultType on modern results and real modern conformance probes`).
- Tiny-budget layout overlap abort is now speed-independent (`1d86877` `fix(layout): make tiny-budget overlap abort speed-independent`).

### Documentation

- README gained Development and License sections (`e1c06cf` `docs(gladius): add Development and License sections to README (#90)`); security policy added (`48934bf` `docs: add security policy`, `SECURITY.md`).
- npm README tool list now names all fourteen tools instead of showing six names for a fourteen-tool count.

## [0.10.0] - 2026-12-11

### Changed - Gladius Flash stripdown (breaking changes)

- Tool surface reduced to 14 tools: navigate, snapshot, click, type, evaluate, wait_for, targets, network, console, fetch_text, layout, assert_layout, screenshot, close. Server info title is now Gladius Flash; the server name stays gladius.
- Removed the visual baseline tool; use screenshot with deterministic captures and checksums, plus assert_layout, as the substitute.
- Removed the storage tool, the legacy snapshot mode, the embedded skills endpoint and its resources/skills capabilities, and the hover, select, key, upload, history, dialog, viewport, tabs and raw cdp tools; script-level equivalents run through evaluate.
- Screenshot writes a file by default and returns path, bytes and checksum with no inline image unless inline is true; fmt, quality, max_px and scale options bound the payload.
- Modern (2026-07-28) snapshot results return structuredContent only; unsupported protocol versions answer JSON-RPC -32022 with supported and requested versions.
- The selftest subcommand is behind the selftest cargo feature and is not in the default release binary.

## [0.9.1] - 2026-12-05

### Fixed

- An unknown MCP tool name now returns JSON-RPC `-32602` (invalid params) instead of a method-level error.
- An unsupported MCP protocol version now returns JSON-RPC `-32602` with the same typed contract.
- `notifications/cancelled` is a notification: the server no longer emits a response for it, and the dead cancellation-response code path is removed.
- npm README fixes: a resolvable Windows x64 badge, explicit global-install and npm 12 script-policy wording, an authoritative `TOOL_COUNT` reference, accurate Windows 10/11 runtime and launcher requirements, and working repository/licence links.

## [0.9.0] - 2026-11-30

### Added

- Official OpenCode install: `opencode mcp add gladius -- npx -y gladius-mcp` (OpenCode v2.4.3), with the raw `mcp.servers` JSON, the config-file locations on Windows/macOS/Linux and a stranger-runnable verify step documented in both the repository and npm READMEs. The npm keywords and GitHub topics now carry `opencode`, `chrome-devtools-protocol` and `ai-agents` for discoverability.
- MCP skills (SEP-2640): the server now advertises `resources` and the `io.modelcontextprotocol/skills` extension, and implements `skills/list`, `skills/get` and `resources/read` for embedded skills; ships a seed `sessions` skill carrying the attach/ensure lifecycle and visual-vs-layout guidance.

### Fixed

- A hard-killed server's stale profile is swept even when Windows still holds a lock on a file in it: `sweep_stale_profiles` now uses the same bounded `sweep_profile_dir` retries as `close()`, so a job-reaped browser whose pid reads dead no longer leaves its profile behind for the next launch's recovery check.
- `navigate` no longer fails on CDP's `net::ERR_ABORTED` ack when the requested URL actually committed. Chromium reports that error for a superseded navigation (a fresh browser's `about:blank` load racing the first tool navigation); the tool now verifies `window.location.href` and fails loud only when the requested URL did not commit. The one-shot retry in `tests/safety.rs` is gone.

### Changed

- The npm README is now the package surface only: install, config, tools, platform and status. Repo-process material (build commands, static gate, test tiers and the release handoff) moved to a linked `CONTRIBUTING.md`; the repository README links there instead of duplicating it. Windows-only wording is one explicit platform line, not an implied cross-platform promise.
- Release version cells move together to 0.9.0: `Cargo.toml`, `Cargo.lock`, `npm/package.json` (including the global-install hint), `npm/engine-manifest.json` and this changelog. This hop is derived from history: `feat(mcp): serve skills over the SEP-2640 extension` is unreleased since v0.8.2, so a patch bump is refused by `scripts/derive-release.mjs`.

## [0.8.2] - 2026-11-26

### Changed

- npm package page: one uniform install-first README — a benefit-led pitch, `## Tools` in place of `## Capabilities`, a resolvable platform badge, `## Status` immediately before `## Links`, MIT licence last, and the retired signature-glyph footer removed.
- npm package metadata: discovery keywords and a benefit-led description aligned with the package page.

### Fixed

- The npm install pin no longer names the retired 0.8.0 build: `npx gladius-mcp@0.8.1` and the `gladius-v0.8.1-windows-x86_64.zip` runtime asset are the build actually published. That README pin note is left pointing at the published build; this cosmetic release only aligns the committed version cells.
- All four release version cells now agree at 0.8.2 — the version `scripts/derive-release.mjs` derives from history — in `Cargo.toml`, `Cargo.lock`, `npm/package.json` (including the global-install hint) and `npm/engine-manifest.json` (`serverVersion`, runtime source and archive name). No engine, source or dependency change.

## [0.8.1] - 2026-11-23

### Added

- The release version is derived from history instead of typed: `scripts/derive-release.mjs` reads the commits since the last `vX.Y.Z` tag, classifies them (breaking -> major, `feat` -> minor, `fix`/`perf` -> patch, and on 0.x a major hop moves the minor), refuses when there is nothing releasable, when a subject is not a Conventional Commit, when `## [Unreleased]` is empty, or when a committed manifest is ahead of the derivation, and prints every commit it considered and every one it ignored.
- The `release` workflow derives that version in seconds before any build, asserts it in `Cargo.toml`, `Cargo.lock`, `npm/package.json` and `npm/engine-manifest.json`, closes the `## [Unreleased]` section after the build+test gate, and creates the tag in the publish job immediately before attaching the release — so the `version` dispatch input is gone and a tag can no longer claim a version the tree does not carry.
- `derive-release.mjs --check` ships 26 fixture cases covering the major/minor/patch hops, the 0.x rule, every refusal, the forward-only write, the changelog close (twice), a rerun at a released tag and a hand-cut tag checked against the derivation.
- The GitHub Release body is now the changelog section the run closed (`dist/release-notes.md`) instead of boilerplate.
- A `v*` tag push no longer defines the version: it is checked against the derivation, so a hand-cut tag is accepted only when it names the version the history implies.
- `visual compare` answers identity and tolerance separately: `pixelsIdentical` (checksum equality) beside `passWithinTolerance`, with `pass` kept as a documented alias; `allowIgnoredAA` now defaults to `false`, so strictness is the default and tolerance is opt-in.
- Visual masks are metered instead of an unmetered hole: `maskRectsApplied`, `maskedPixels` and `maskCoverageRatio` on the reply, with warnings for dropped rects and coverage above 10 %.
- A deterministic capture says whether it settled: `settled` and `settleTimeouts` on the reply and in the sidecar, and a `baseline_unsettled` warning (typed failure under strict matching) for unsettled baselines.
- The deterministic freeze reaches frames, shadow roots and motion: same-process frames and open shadow roots are walked, WAAPI/SMIL/media timelines are pinned to their start and restored, and unreachable realms are recorded in `freeze.skipped`.
- `assert_layout {deterministic:true}` measures the frozen state the camera sees, and deterministic captures report `freezeMode`.
- Font readiness is a status, not a race: the settle waits for every `FontFace` to reach `loaded`/`error`, reports `fontsPending`, and names `fonts` in `settleTimeouts` on a give-up.
- The environment fingerprint names every axis that differs (platform, full browser version, colour/contrast, fonts, scrollbar); older sidecars report `unknownAxes` instead of silently matching.
- Every call has a budget with a typed `timeout`, and a cancel answers while the restore finishes behind it.
- A dead engine relaunches once and answers with a typed error naming the recovery.
- A pid file reaps the job-less orphan a hard kill leaves behind.
- Visual baselines live outside the caller's repo and stop growing (500-entry cap).
- A closed shadow root is a typed answer, never a misleading `not_found`.
- The release names the commit it was built from: a provenance footer on the release body, `commit` in the engine manifest, and `--doctor` reporting both sides of a skew.

### Changed

- `tokio-tungstenite` 0.26 -> 0.30, which brings `tungstenite` 0.26 -> 0.30.
  No call site changed. What each minor did that could have reached this code:
  0.27 caps reads at `read_buffer_size` (large-message throughput) and makes
  `Hash` consistent for `Utf8Bytes`; 0.28 shrinks `Error` from 136 to 32 bytes
  by boxing the `Http` / `WriteBufferFull` / `InvalidHeader` / `TlsError`
  internals, and adds `WebSocket::into_inner()`; 0.29 accepts non-visible-ASCII
  header values; 0.30 rejects server-side clients whose `Sec-WebSocket-Key` is
  malformed and moves `rand`/`sha1` forward. The `Error` boxing is invisible
  here because no variant is matched by name. The one behaviour that does
  reach this code is 0.30's stricter handshake on the `accept_async` paths.
- `base64` 0.22 -> 0.23. Additive for the `general_purpose::STANDARD`
  encode/decode calls used here: `STANDARD` is still the scalar
  `GeneralPurpose` engine, and the new SIMD engines are separate opt-in types
  (`Simd`/`Avx2`/`Neon`) behind the default-on `simd-unsafe` feature that this
  crate never names, so no SIMD path is taken. 0.23 also collapses the
  duplicate `base64` in the tree: `0.22.1` (direct) and `0.23.1` (via
  `hyper-util`) become one `0.23.1`. The only observable message change is that
  `DecodeError::InvalidLastSymbol` now carries the decoded value, which is
  formatted into the screenshot-decode error text.
- `reqwest` 0.12 -> 0.13. 0.13 no longer offers a bundled-roots rustls feature,
  so the feature selection changed: `reqwest` selects `rustls`, and
  `tokio-tungstenite` selects `rustls-tls-native-roots`. `webpki-roots` leaves
  the dependency graph; `rustls-native-certs` joins it. The rustls crypto
  provider moves from `ring` to `aws-lc-rs`.
- Routine lockfile refresh inside the declared semver: `cc` 1.10.0 -> 1.11.1,
  `itoa` 1.0.18 -> 1.0.19, `smallvec` 1.16.4 -> 1.16.5 and `syn` 3.0.9 ->
  3.0.10. All four are transitive (no direct dependency in `Cargo.toml`
  moved), no call site changed and no tool name, schema or behaviour is
  touched. A re-run of `cargo update` locks 0 packages, so this is the
  current resolve, and the highest `rust-version` in the graph stays 1.88:
  the declared MSRV is unchanged.

### Fixed

- A JS throw, an `undefined` result and a dead engine are distinct typed errors (`ToolCode`/`ToolReason` are closed enums, so a typo cannot compile).
- The call that finds the owned engine dead fails typed and is never replayed against the replacement; deleting a recorded profile refuses foreign paths and unknown command lines.
- An owned record's authority is one exact `--user-data-dir` argument, never a path prefix.
- `fetch_text` skips raw script/style text until the matching end tag, and drops HTML comments whole through the tokenizer's comment states instead of ending at a bare `>` (quoted-attribute `>` and CDATA stay open follow-ups).

### Tests

- Coverage for the countable claims: the visual pass bar on both sides of every boundary, byte-identical deterministic captures, schema payloads, the TLS root pin on both transports, and a bounded-claims-client shutdown.

## [0.6.2] - 2026-11-01

### Fixed

- Credential mask (P1): the AX snapshot's unreadable-enrichment fallback wrote the AX value straight into `value`, although its own comment promised the G0 mask. A text-entry node whose element cannot be read is masked (`••••`) on that path now, and the enrichment chunks are split until each sub-chunk shares one JavaScript world, so an object the engine will not hand back can no longer null its neighbours' values (and their masks with it).
- `snapshot` with `offset > 0` read the cached render without the snapshot lock an `offset:0` render holds; paging now takes the same lock and clones the cache under it. `snapshotId` is required for any `offset > 0` (typed `invalid_args`/`missing_arg` naming it) instead of being silently optional.
- `snapshot` no longer returns `nextOffset:null` together with `truncated:true` when a single line alone exceeds the 8000-char cap: that was a paging dead end, and is now a typed error naming the line length and pointing at `mode:"text"`.
- `layout`/`assert_layout` resolve a ref through `guard_ref`, so an unissued or pre-navigation ref is the same typed `stale_ref` `click` returns instead of `exists:false`.
- A plain `screenshot` (lock-free by design) reads the active target id before and after the capture and refuses with a typed `target_changed` error when the page changed mid-capture, instead of returning another page's PNG under "the active page".
- `visual compare` accepts the `allowIgnoredAA` its schema and the 0.6.0 changelog already advertised; the argument gate rejected it as unknown, so the strict mode could not be used at all.
- The AX-snapshot doc block, the `snapshot` tool description and `docs/GUIDE.md` no longer claim `data-gladius-ref` stamping or that shadow actionability is unsupported: refs resolve by backend node id, shadow refs act like light-DOM refs, and `mode:"legacy"` is the one path that stamps an attribute.

### Tests

- `tests/review_findings.rs` proves the credential mask end to end (password and `autocomplete=current-password` inputs mask, a plain input keeps its value) and covers the unreadable fallback in `tools::tests`; the fallback test is red on the pre-fix branch (`left: "PW_SECRET_123"`).
- `tests/review_findings.rs` adds an end-to-end `allowIgnoredAA:false` run with a real 2-pixel AA-cluster diff, asserting `pass:false` and the warning string; previously only the pure helpers were covered.
- `tests/refs.rs` compares the clicked page-2 label to that node's `name`; the old assertion accepted any of the 400 buttons.

## [0.6.1] - 2026-11-01

### Fixed

- `assert_layout` and `layout` resolve a ref (`@eN`) through the same node identity every action tool uses (`DOM.resolveNode` + `Runtime.callFunctionOn`) instead of the `data-gladius-ref` attribute lookup the default AX snapshot no longer stamps. `assert_layout {ref:"@eN"}` reported `exists:false` for a live ref while `assert-ref-found` passed; it now measures the element the ref names, and a removed node is the same typed `stale_ref`/`node_gone` `click` returns. The attribute lookup survives only for refs issued by `snapshot {mode:"legacy"}`, which still stamps the page.
- `tests/refs.rs` now exercises `assert_layout`/`layout` by ref (live element, and a removed one), which the unit suites did not cover while the end-to-end selftest did.

## [0.6.0] - 2026-11-01

### Added

- `snapshot` now pages: `offset` (line index), `snapshotId`, `totalLines` and `nextOffset` (null on the last page). Pages slice one cached render at the unchanged 8000-char cap, so refs never move namespace and a ref from a later page acts like a first-page ref.
- `type` reports `valueLength` (the real post-insert length, never the value) and adds a `note` when a `maxlength`, `pattern` or input handler transformed the text; the call still succeeds.
- `screenshot` reports `size` - the PNG's real pixel width/height from its IHDR chunk - alongside the CSS `viewport`, so a `fullPage` capture's true pixel size is visible without decoding the image.
- `visual compare` accepts `allowIgnoredAA` (default `true`); when `false`, `pass` additionally requires `ignoredPixels == 0`.
- `visual compare` sets a `warning` whenever anti-aliased pixels were subtracted.

### Changed

- AX snapshot refs are stored as CDP backend node ids and resolved at action time with `DOM.resolveNode` + `Runtime.callFunctionOn`; the per-node `data-gladius-ref` stamp loop is gone and the page is no longer mutated by a snapshot. Refs inside open shadow roots are now actionable by `click`, `type`, `hover`, `select` and `upload`.
- `snapshot`'s backend-id resolves are pipelined instead of one sequential CDP round trip per node.
- A non-deterministic `screenshot` and an `assert_layout` without `screenshotOnFail` no longer take the global execution lock; only mutating captures do.
- `layout` reads `scrollX`/`scrollY` per element so boxes measured around a scroll stay self-consistent.
- `history.action` is now an enum (`back`/`forward`/`reload`) and `navigate.url` declares `format: "uri"`.

### Fixed

- `docs/GUIDE.md` no longer claims `wait_for` returns `ok:true` on timeout; it returns the typed `timeout` error.

## [0.5.1] - 2026-10-28

### Fixed

- Invalid UTF-8 stdin frames now return JSON-RPC error `-32700` with a null id instead of ending the MCP session.

### Changed

- Updated 25 locked dependency versions within the existing version requirements.

## [0.5.0] - 2026-10-23

- Deterministic capture: `screenshot` gained `deterministic:true`, which pins
  the conditions instead of trusting the page - `Emulation.setDeviceMetricsOverride`
  (current viewport, or the requested width/height, at deviceScaleFactor 1,
  mobile false; the prior override is replayed or cleared afterwards),
  `prefers-reduced-motion: reduce`, a temporary style element freezing
  animation/transition/caret/smooth-scroll/scrollbar, then
  `document.fonts.ready`, every `img` complete, and two rAF ticks (each raced
  against a timer, so a background tab that starves rAF still settles). The
  reply carries viewport, deviceScaleFactor, url, byte length and a checksum,
  so two captures of the same page can be proven byte-identical.
- `layout`: the where-is-it-actually primitive - every match of a selector or
  ref list with its viewport rect, page-coordinate box, quad count, scroll
  size, computed display/visibility/opacity, a z-order hint and every
  detected overlapping pair with its intersection rect and area.
- `assert_layout`: geometry proven without pixels - exists/absence,
  visible, stableFrames, box with tolerance, hitTarget (the same
  `elementFromPoint` guard `click` uses), computed subset, noOverflow and
  inViewport, returning per-check `{target, check, pass, expected, actual,
  delta}` plus an overall pass; `screenshotOnFail:true` attaches one
  deterministic capture. Values are engine measurements, never guesses.
- `visual` baselines under `GLADIUS_VISUAL_DIR` (default
  `<cwd>/.gladius/visual`): `save` / `compare` / `list` / `delete`, with a
  `<name>.meta.json` sidecar (browser major, viewport, deviceScaleFactor, url,
  checksum, createdAt). `compare` reports `environment: {match, baseline,
  current}` and warns `baseline_environment_mismatch` on browser/viewport/DSF
  drift (`requireEnvironmentMatch:true` makes it fail). Anti-aliasing is
  ignored by default under one mechanical rule: a pixel is a candidate only
  when its channel delta exceeds `threshold`, and a candidate is suppressed
  only when it sits on a >=32-level 3x3 luminance edge in BOTH images and its
  4-connected component is no larger than `minDiffCluster` (default 2). The
  threshold is never raised to buy tolerance; flat-area and 2x2 changes still
  fail.
- `click` is exactly two CDP events at the element's exact box centre
  (mousePressed, mouseReleased) - no mouseMoved, no implicit hover, no
  movement loop. `hoverFirst:true` sends one `mouseMoved` first for pages
  whose handlers read hover state; the default stays false.
- Focus without foreground: every session enables
  `Emulation.setFocusEmulationEnabled`, so `document.hasFocus()` and
  `:focus`-gated handlers behave while the tab never owns OS focus and no
  window is raised - background capture that keeps the headless-only
  contract.
- Cancellation-safe scope: `screenshot`, `assert_layout` and `visual` hold a
  critical section for the whole call, and a `notifications/cancelled` abort
  waits on that section (bounded by a 60 s grace) instead of dropping the
  future mid-restore, so a cancelled capture cannot leave a stale
  device-metrics/media override or a leaked scratch target behind.
- `visual compare` opens exactly one scratch target, always created with
  `background:true`, and closes it on success, error and cancel. There is no
  foreground fallback: an engine that refuses a background target gets a
  typed `scratch_background_unsupported` error and no target is created. On
  an external attach this is a real extra tab for a moment, created in the
  background - never one that activates.
- Test suite: new `capture`, `layout` and `visual` coverage (fixtures
  `tests/fixtures/layout.html`, `tests/fixtures/canvas.html`) plus
  cancellation and scratch-target assertions in `tests/concurrency.rs`.
- No dependency change.

## [0.4.6] - 2026-10-23

- Launcher: engine provisioning is safe under concurrent starts. Two processes
  launched seconds apart into the same cache leaf both staged and renamed onto
  the same final path; one lost the rename to `EPERM` and its cleanup deleted
  the tree the other had just provisioned, so a live server lost its whole
  tool namespace. Provisioning is now single-writer: a `<cache>.lock`
  directory created with `mkdirSync` (the only exclusive-create primitive Node
  has on Windows), an `owner.json` pid, a heartbeat at every phase, and
  bounded polling for waiters. A lock whose owner pid is gone, or that
  outlives the heartbeat ceiling, is broken by renaming it aside — the rename
  is the race-breaker, so only one waiter can perform it. The final path is
  never deleted outside the lock, renames onto it retry the transient Windows
  codes (`EPERM`/`EACCES`/`EBUSY`) with backoff, and staging leftovers from a
  crashed run are reaped instead of piling up.
- Release path: the post-publish public-registry cleanroom gate is gone from
  the workflow. A gate that depends on npm read-replica timing must not fail a
  release that already published, because npm versions are immutable — a red
  there can never be re-run green, so it permanently strands a version. Kept
  deliberately: the build job's tarball cleanroom, which installs and boots
  the exact artifact being shipped with no registry dependency. `--registry`
  mode survives in `scripts/cleanroom-check.mjs` as a manual probe with no
  caller.
- No engine behaviour change.

## [0.4.5] - 2026-10-23

- Release chore only: the version is bumped to 0.4.5 in `Cargo.toml`,
  `Cargo.lock`, `npm/package.json` and `npm/engine-manifest.json`
  (`serverVersion`, `runtime.source` and the archive name). No source, test or
  dependency change — this ships the same engine as 0.4.4.

## [0.4.4] - 2026-10-23

- Release gate: the pre-publish cleanroom installed the tarball and booted
  it, but the launcher fetches `runtime.archive` from the GitHub Release —
  an asset the `publish` job creates *after* `needs: [build]`. Every new
  version therefore 404'd at the gate. The launcher gained
  `GLADIUS_ENGINE_BUNDLE`, a diagnostics-only override that reads a local
  zip instead of downloading, and `scripts/cleanroom-check.mjs` gained
  `--bundle` to point it at the archive built in the same run. The size and
  sha256 checks are unchanged and still run on the local bytes, and both
  the override and a stale `GLADIUS_ENGINE_CACHE` are scrubbed in
  `--registry` mode, so the gate keeps its teeth. The gate is not weakened:
  it is fed the real artifact. The boot still provisions Chromium from
  Google, so that part stays network-dependent.
- `release.yml` accepts `workflow_dispatch` with `version` and `dry_run`
  (default `true`), so the whole build + pre-publish gate can be rehearsed
  under a `v<version>` tag before one exists. A dry run skips exactly the
  irreversible steps — release creation, npm publish, outgoing-release
  deletion — and the public-registry gate that depends on them.
- `tests/safety.rs`: the `snapshot_redacts_password_and_autocomplete_values`
  navigate precondition is retried once when it fails with
  `net::ERR_ABORTED` (a CDP abort while the browser attaches, observed in
  one of three release runs). Any other error stays fatal and verbatim; the
  retry is asserted, and every redaction/leak assertion is untouched.
  SUPERSEDED in Unreleased: `navigate` now checks the committed URL, and the
  retry workaround was removed.
- Cleanroom CI: the released tarball is resolved from `npm pack --json`
  output by node instead of PowerShell, so both shapes are read —
  `ConvertFrom-Json` unrolls a single-element array into an object, which made
  the old `-is [array]` branch read `id` instead of `filename` (npm 11 emits
  the array, npm 12 the object). A missing tarball now fails the job with the
  raw npm output attached. CI-only fix.
- No engine behaviour change.

## [0.4.3] - 2026-10-23

- Rebuild of unchanged engine source, cut to exercise the release gate:
  every commit after `v0.4.2` is release-gate tooling only
  (`.github/workflows/release.yml`, `docs/PUBLISHING.md`,
  `scripts/release-check.mjs`, `scripts/cleanroom-check.mjs`), so this
  version ships the same `src/` and the same `Cargo.lock` as `0.4.2`.
- Publish verification now polls the npm registry for up to 3 minutes
  (12 x 15 s) after `npm publish` instead of checking once, and the
  workflow fails closed when the packaged manifest's `runtime.source` or
  `runtime.archive.name` does not contain the tag.
- No behaviour change and no dependency change.

## [0.4.2] - 2026-10-21

- Launcher/engine version handshake (fail closed): the npm launcher sets
  `GLADIUS_EXPECTED_VERSION` to its own `package.json` version in the engine
  child env, and refuses when its `engine-manifest.json` `serverVersion`
  disagrees with it (actionable reinstall line, never "whatever is cached").
  The engine (`src/main.rs`) exits 3 on a mismatch instead of serving a
  mixed-version pair.
- Launcher prints its own version (`--version`, no network) and derives the
  runtime cache dir from the agreed pin (`<serverVersion>-<bundleSha8>`).
- Global installs refused by design: `preinstall` guard fails
  `npm i -g` with the `npx gladius-mcp@0.4.2` line; local installs unaffected.
- Fixed stale engine pin: the manifest's `runtime.source`/`archive` pointed
  at `v0.4.0` while the package was `0.4.1`; both now derive from `0.4.2`.
- Docs: screenshot `path` writes the decoded PNG bytes to the given path
  (see README); `gladius --version` prints `gladius <crate> (<sha>[-dirty])`.

## [0.4.1] - 2026-10-20

- Docs: one-release policy — install with `npx gladius-mcp@latest`; a pinned version is only installable while its GitHub release exists.

## [0.4.0] - 2026-10-20

> Note: entries below marked "Pre-0.2.1 (Obscura era)" describe the former
> engine and are superseded by `[0.2.1]` (owned pinned Chromium); the former
> record is kept for provenance in `docs/OBSCURA-COMPAT.md`. Unmarked entries
> describe the current Chromium engine. (`Cargo.toml`/`npm/package.json` stay
> at 0.3.0 until the X2 version bump; this entry collects everything shipped
> since `[0.3.0]`.)

- MCP protocol truth: strict JSON-RPC 2.0 framing over stdio (batch,
  method-less, scalar, malformed, and invalid-id frames rejected with
  -32700/-32600/-32601), the 2025-06-18/2025-11-25/2026-07-28 version matrix
  (modern `resultType: complete`, legacy without), `server/discover`, a
  `serverInfo.count` derived from the real tool list, and a per-request
  execution lock with call cancellation/supersede. No browser runs before
  the first tool call needs it.
- AX snapshot by default: the real Accessibility tree (one line per
  actionable node with a stable `@eN` ref) is the default `snapshot`;
  `mode:"legacy"` keeps the old DOM heuristic, `mode:"text"` is text-only.
  Hidden/ignored subtrees stay out (an old ref to one is a typed
  `stale_ref`, never a silent click); shadow refs resolve but acting through
  the main-document resolver is a typed error. `snapshot`/`evaluate` take
  `frame=` to scope into an iframe's realm (isolated world, works
  cross-origin); `targets` lists every target plus the frame tree.
- Trusted input: `click` dispatches a real CDP pointer sequence
  (`mouseMoved`/`mousePressed`/`mouseReleased`, `isTrusted:true`) after
  scroll-into-view, an `elementFromPoint` hit-test, and a 120 ms
  navigation-settle watch; `type` focuses + select-alls, then trusted
  `Input.insertText` (the seed is replaced, never appended). Occluded,
  hidden, disabled, or non-editable targets are typed errors - the pointer
  never lands on the wrong surface. `key` handles `Ctrl+A`-style combos
  with an Alt=1/Ctrl=2/Meta=4/Shift=8 modifier mask (`rawKeyDown`, no text
  while Ctrl/Meta/Alt is held).
- Frame-scoped actions: `click`/`type`/`hover`/`select`/`upload` accept
  `frame=` (CDP frameId). Geometry maps leaf-rect -> owner chain (padding +
  border per ancestor, JS rect chain) to main-frame viewport px; every
  ancestor level is hit-tested in its own realm against the true stamped
  owners, so a mid-level overlay is `occluded` too. `@eN` refs stay
  main-frame (ref+`frame` is typed `invalid_args`); unmapped/OOPIF frames are
  typed errors, never silent main-frame actions (this engine exposes no
  separate iframe target, so no OOPIF landing is claimed).
- New `storage` tool: cookies + `localStorage`/`sessionStorage` in one call
  (page-scoped by default, `allSites:true` widens cookie read/clear),
  plus versioned file save/load (`{gladiusStorage:1,...}`; replies carry
  counts/bytes/origin only, never values). Cookie writes are read-back
  verified (`cookie_rejected` otherwise, compared by name/domain/path
  against the whole jar); `load` enforces an origin match unless
  `force:true`; `redact:true` masks values (`••••`).
- Gates: `rust-toolchain.toml` pins the crate MSRV (1.88.0, rustfmt +
  clippy); `cargo fmt --all --check` is clean; input schemas are tightened
  (enums for modes/actions, `minProperties`/`minLength`/`minItems`,
  `oneOf` for `viewport` reset vs width+height, `additionalProperties:
  false` everywhere - output schemas frozen); CI runs fmt, clippy
  `-D warnings`, the full suite, and the release `gladius selftest`.
  Tool count 21 -> 22.

- Build provenance: `gladius --version` (also `version`) now reports the crate
  version **and** the exact commit the binary was built from, stamped at build
  time by `build.rs` (`git rev-parse HEAD`, `-dirty` when the tree held
  uncommitted changes, `unknown` with no `.git` or no `git` on PATH). A
  deployed `gladius.exe` can be compared against `git rev-parse HEAD` instead
  of being judged by its mtime. The unknown-subcommand usage line now names
  `--version`.

- New `viewport` tool: the page viewport is now settable in CSS pixels
  (`width`, `height` required; `deviceScaleFactor` default 1; `mobile`
  default false) over CDP `Emulation.setDeviceMetricsOverride`, with
  `reset:true` clearing it via `Emulation.clearDeviceMetricsOverride` and
  restoring the engine default. Every call returns the LIVE read-back of
  `window.innerWidth`/`window.innerHeight`/`window.devicePixelRatio` beside
  the requested metrics (`matched:false` when the engine did not honour the
  request), so a silently ignored override can never read as success. The
  override is session-scoped in CDP, so it is REPLAYED on every new session
  (`attach_to`): a later `navigate` or a new tab keeps it. Measured engine
  default (pre-Chromium engine v0.2.4): **1280x720** - the "fixed 800x600-ish default"
  claim in `docs/OPT-SURVEY.md` was wrong. Tool count 15 -> 16.

- Machine-readable error contract: every tool error now carries a stable
  `structuredContent` object alongside the existing prose, which is
  byte-for-byte unchanged in `content[0].text`. Each error site mints its
  own `code`/`reason` plus the real offending value (`ref` for an AX ref,
  `element` for a selector, `path` for a local file, `want` for a wanted
  option, `name` for an unknown tool) — the code is never derived by
  re-reading the prose, so caller-controlled payload (a selector, path, or
  option name containing e.g. `readonly` or `@e42`) cannot misclassify it.
  Closed code set: `stale_ref` (`unknown`/`navigated`/`node_gone`),
  `not_actionable` (`hidden`/`disabled`/`readonly`), `invalid_target`
  (`not_select`/`not_found`/`not_file`), `option_not_found` (`no_match`),
  `capability_gated` (`dom_only`, e.g. the `dom-only` `screenshot` refusal),
  `timeout` (`budget_exceeded`), `invalid_args`
  (`missing_arg`/`bad_index`/`unknown_action`/`unknown_tool`/`need_option`),
  `file_not_found` (`missing_path`), and an `error` fallback that carries a
  `code` only (CDP/js-engine failures and anything the site cannot type —
  no reason is invented for those). No tool name, argument, or message
  changed.
- Structured snapshot refs: the AX `snapshot` return gains a second content
  block `{"url","title","truncated","nodes":[{ref,role,name,tag,disabled}]}`,
  built from the node table the snapshot already computed (zero new page
  evaluation; on a truncated page `nodes` holds exactly the shown refs and
  `truncated` is true). The human text block stays `content[0]` and is
  byte-identical (8000-char cap and truncation footer unchanged);
  `snapshot {"mode":"text"}` keeps its single block.
- Caps-aware capability manifest: `initialize` `capabilities` now reports
  `{"tools":{"count":15,"gated":{...}}}` derived from the real tool list and
  `backend_info()` — on `GLADIUS_BACKEND_CAPS=dom-only` it names
  `screenshot: requires caps: render`, and an invalid/unusable caps value
  gates `screenshot` the same way (no rendering pipeline to capture from);
  on a `render` backend `gated` is empty. `serverInfo` is unchanged.
- Pre-0.2.1 (Obscura era, superseded by `[0.2.1]`): REMOVED the `chrome-headless-shell` fallback/opt-in entirely: `find_chrome`,
  `GLADIUS_BACKEND`, `GLADIUS_CHROME`, the `%LOCALAPPDATA%\ms-playwright`
  resolution, and the chrome launch/profile/sweep machinery were gone.
  Gladius was then self-contained on the owned Obscura engine in `bin\` as the only
  launchable engine, plus an explicit external attach via `GLADIUS_CDP_URL`.
  Enforced by the `self_containment_no_foreign_engine_in_src` guard test,
  which fails the build if any chrome/ms-playwright/playwright reference
  reappears in `src/`.
- Pre-0.2.1 (Obscura era, superseded by `[0.2.1]`; see `docs/OBSCURA-COMPAT.md`): Obscura was the ONLY engine: unless `GLADIUS_CDP_URL` attached, gladius
  (`obscura.exe serve --host 127.0.0.1 --port <free> --allow-private-network
  --allow-file-access` beside `gladius.exe`, `CREATE_NO_WINDOW`, readiness by
  polling `GET /json/version`). Provisioned by `scripts/fetch-engine.ps1`
  (pinned v0.2.4, sha256-verified, `bin\obscura.exe` +
  `bin\obscura-worker.exe`); a missing engine is a clear error naming that
  script, never a silent fallback. `GLADIUS_OBSCURA` overrides the engine
  path. `initialize` reports `serverInfo.backend` `obscura` on this path.
- Pre-0.2.1 capability exceptions on the Obscura path (historical, see `docs/OBSCURA-COMPAT.md`): JS dialogs were inert
  (`Page.javascriptDialogOpening` never fires, `Page.handleJavaScriptDialog`
  is unknown, `alert`/`confirm`/`prompt` silent no-ops); the `console` tool's
  `Log.entryAdded` leg is blind (`Runtime.consoleAPICalled` still flows);
  `upload` hard-requires the `--allow-file-access` gate flag (gladius always
  passes it); the engine can commit a blank page on a double-fetch race,
  surfaced as a `warning` field on `navigate` (re-navigate to confirm, no
  auto-retry).
- External-CDP attach path (`GLADIUS_CDP_URL`): when set to a `ws://`
  (`wss://`) endpoint gladius connects to it instead of launching an engine;
  an `http://` (`https://`) value resolves the ws endpoint from the
  documented readiness endpoint `GET <base>/json/version`, with no dependence
  on engine stderr wording. The session/target flow after the connect is the
  same code as the launch path, never a fork.
- Ownership rule (enforced in code): an attached engine is NOT ours. `close`
  detaches the CDP session gladius opened (`Target.detachFromTarget`) and
  never calls `kill_tree`, never kills a pid, never sweeps a profile it did
  not create. The external process stays alive; gladius launches nothing.
- Capability declaration (`GLADIUS_BACKEND_CAPS`): `render` (default) or
  `dom-only`. With `dom-only`, `screenshot` refuses with a typed error naming
  the backend and the missing rendering pipeline, never a fake or blank
  image (`upload` is DOM CDP only and keeps working — verified, not assumed).
  `initialize` reports `serverInfo.backend` and `serverInfo.caps` so a client
  can see which engine and which caps it is talking to.
- Console-flash hardening: the `taskkill` reaper now spawns with
  `CREATE_NO_WINDOW`, so closing never flashes a console window even for
  launchers that give gladius no console of its own.
- Pre-0.2.1 self-contained engine resolution (superseded by `[0.2.1]`): the owned Obscura engine only
  (`GLADIUS_OBSCURA` override, else `bin\obscura.exe` beside `gladius.exe`);
  a missing engine is a clear error naming `scripts/fetch-engine.ps1`.
- Pre-0.2.1 guard (superseded; the current guard is `self_containment_no_ambient_or_shared_browser_in_src`, which forbids ambient/shared resolutions while allowing the owned pinned Chromium): the Obscura-era `self_containment_no_foreign_engine_in_src` guard test failed the build
  if any chrome/ms-playwright/playwright reference reappears in `src/`,
  alongside the `no_console_flash` windowless-spawn guard.
- `wait_for` hard deadline holds across the lazy network snapshot: the
  `Network.enable` / `Fetch.enable` enable was awaited OUTSIDE the deadline,
  so a peer holding the `Network.enable` response made a 100 ms
  `networkIdle` wait answer after `send_raw`'s 30 s per-call timeout, with a
  raw CDP error instead of the typed `timeout`/`budget_exceeded`. The enable
  now sits inside the remaining budget; a genuine CDP failure still reports
  its own message.
- No leaked CDP response slots on a dropped call: a pending-map entry is now
  owned by a guard whose drop removes it, so clipping a call (that enable, a
  caller's timeout, a cancelled task) can no longer leave one stale entry per
  call behind.
- README copy block: the destination directory is created as part of the
  example (`Copy-Item` creates the files, never the destination directory),
  and the example no longer names an absolute machine path.

## [0.3.0] - 2026-10-18

- Full-fledged browser tooling: 16 tools -> 21, schemas backward-compatible
  (every addition is optional; existing callers are unaffected).
- New `targets` tool: every CDP target with its stable id (pages, workers of
  all kinds) plus the active page's frame tree (main + nested iframes, each
  with its frameId), and `select` to make a page target current by id.
- Target-scoped `evaluate`: optional `target` (CDP targetId: page,
  dedicated/shared worker, service worker) and `frame` (CDP frameId:
  isolated-world eval, works cross-origin) route `Runtime.evaluate` to that
  realm; the tracked active page is untouched. Worker realms answer ONLY on
  their auto-attach event session (a direct attach returns a session whose
  commands hang on this engine, measured): page sessions auto-attach
  (session-scoped `Target.setAutoAttach`, no pausing) and the reader records
  `Target.attachedToTarget` targetId -> sessionId for the route.
- Fail loud: unknown arguments are rejected with typed
  `invalid_args`/`unknown_arg` on every tool (new reason in the closed code
  set), never silently ignored - the shape that once routed evaluations to
  the wrong realm with no error.
- `wait_for` gains an `expression` predicate form: polls a computed JS
  condition on the active page with backoff inside the shared hard deadline;
  expiry is the typed timeout, a throwing condition is a real error.
- New `dialog` tool: policy (`accept` + optional `promptText`, default
  accept) applied by the reader's auto-handler plus the last recorded dialog
  (`type`/`message`/`url`). Covers alert/confirm/prompt/beforeunload; a
  session can never deadlock on a dialog. beforeunload needs sticky
  activation to fire on this engine (trusted input first).
- New `history` tool: back/forward/reload on the active page, returning the
  live url+title after the load settle; a step past the boundary is a typed
  error, never a silent no-op.
- New `network` tool: observable capture (method/url/status/resource type/
  timing, cap 500) with get/drain/clear and a url-substring filter. The
  Network domain arms lazily on first `network` use (any action, including
  `clear`); drain removes only the returned entries.
- New `cdp` tool: raw `{method, params, session?}` escape hatch returning the
  raw CDP result; a CDP error reply is a tool error, never a protocol error.
- Main-thread stack: `mcp`/`selftest` now run on a runtime worker instead of
  the 1 MB PE main-thread stack the block_on polled them on (a cold launch
  overflowed main deterministically on one build and ran clean on the next;
  the depth, not the code, was at the edge).
- Version bump 0.2.1 -> 0.3.0 (`Cargo.toml` + `npm/package.json` in step).
  NOT published: the harness keeps consuming `gladius-mcp@latest` until an
  owner-named publish happens.

## [0.2.1] - 2026-10-17

- Engine swap: Obscura is gone. Gladius drives the owned pinned Chromium
  (`chrome-headless-shell` `155.0.8059.84`, headless-only, no headed path)
  provisioned by `scripts/fetch-chromium.ps1` into
  `%LOCALAPPDATA%\gladius\chromium\` (overridable via
  `GLADIUS_CHROMIUM_CACHE`, explicit binary via `GLADIUS_CHROMIUM`).
  `initialize` reports `serverInfo.backend` `chromium`. JS dialogs are real
  (auto-accepted and reported) and the `console` tool's `Log.entryAdded` leg
  is live. `scripts/fetch-engine.ps1` is deleted; the former Obscura record
  is kept for provenance in `docs/OBSCURA-COMPAT.md`.
- Shipping path matches the new engine: CI provisions the pinned browser
  (restored from cache per pin, re-verified) instead of Obscura; the release
  runtime bundle carries only the server plus licences/notices — the browser
  is fetched from Google's Chrome-for-Testing endpoint at provision time and
  never bundled; the `gladius-mcp` launcher provisions and verifies both the
  server runtime and the browser on first run and launches the server with
  `GLADIUS_CHROMIUM` pointed at the pinned browser.

## [0.1.0] - 2026-10-11

Initial release.

- Headless CDP browser-use MCP server: a native Rust binary driving headless
  Chrome directly over CDP via WebSocket — no Node.js, no Playwright in the
  runtime path. MCP served over stdio as hand-rolled newline-delimited
  JSON-RPC 2.0.
- 15-tool surface: `navigate`, `snapshot` (AX snapshot with stable `@eN`
  refs plus legacy text mode), `screenshot`, `click`, `type`, `evaluate`,
  `wait_for` (selector/text, delay, network idle), `console`, `upload`,
  `fetch_text` (browser-free fast path), `hover`, `select`, `key`, `tabs`,
  `close`.
- Measured latency work: click settle watch (~1 s per non-navigating click)
  and navigate load-poll cadence (~100 ms per navigate) identified and
  documented in `docs/OPT-SURVEY.md`, with ranked optimizations.
- Test suite: `cargo test` integration suites (`actionability`, `dialog_tabs`,
  `e2e_mcp`, `hard_kill_reap`, `new_tools`, `refs`, `review_findings`) plus
  the `gladius.exe selftest` end-to-end check.
