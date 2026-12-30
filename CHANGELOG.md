# Changelog

All notable changes to this project will be documented in this file.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/).

## [Unreleased]

- Dual pinned Chrome-for-Testing engines: the default stays the headless-only `shell` (`chrome-headless-shell` 156.0.8078.80); opt-in full Chromium (`chromium` 156.0.8078.80, `chrome-win64\chrome.exe`) runs headless by default or headed when explicitly requested with `--engine chromium --headed` / `GLADIUS_ENGINE=chromium` + `GLADIUS_HEADED=1`. Selecting an engine provisions only that engine; both records are pinned in `scripts/chromium-manifest.json` and mirrored in `npm/engine-manifest.json`.
- Explicit shell + headed is refused with a typed `invalid_args` error before resolution, provisioning, or spawn (CLI exits 2; launcher exits 1). Unknown engine names and explicit `GLADIUS_CHROMIUM` paths that do not match the selected engine/mode are typed `invalid_args` errors before spawn. There is no ambient/system browser resolution and no cross-engine fallback. `GLADIUS_CDP_URL` attach semantics are unchanged and skip browser provisioning; `close` only detaches.
- CI checks both manifest records, provisions both pinned engines in the advisory `env-suites` job with per-record browser caches, runs real unit and guard tests in the required `test` job, and drops redundant debug compile/cache work from `build`. `browser-update.yml` bumps both engines with `-Update -Engine all` and syncs `npm/engine-manifest.json`.
- Cargo `[profile.test]` disables incremental compilation so per-integration-test incremental directories no longer bloat `target/debug`; dev builds keep incremental compilation.
- Docs, README and npm metadata describe both engines, opt-in headed scope, attach behavior, and dual-manifest release handling.

## [0.10.1] - 2026-12-22

- Stderr structured-log format (timestamped LEVEL target message); tool input-schema tightening; uniform resultType on modern results.

## [0.10.0] - 2026-12-11

- Gladius Flash stripdown: tool surface reduced to 14 tools; visual baseline, storage, legacy snapshot and embedded skills removed.

## [0.9.1] - 2026-12-05

- An unknown MCP tool name now returns JSON-RPC `-32602` (invalid params) instead of a method-level error.

## [0.9.0] - 2026-11-30

- Official OpenCode install: `opencode mcp add gladius -- npx -y gladius-mcp` (OpenCode v2.4.3), with the raw `mcp.servers` JSON, the config-file locations on Windows/macOS/Linux…

## [0.8.2] - 2026-11-26

- npm package page: one uniform install-first README — a benefit-led pitch, `## Tools` in place of `## Capabilities`, a resolvable platform badge, `## Status` immediately before `##…

## [0.8.1] - 2026-11-23

- The release version is derived from history instead of typed: `scripts/derive-release.mjs` reads the commits since the last `vX.Y.Z` tag, classifies them (breaking -> major…

## [0.6.2] - 2026-11-01

- Credential mask (P1): the AX snapshot's unreadable-enrichment fallback wrote the AX value straight into `value`, although its own comment promised the G0 mask. A text-entry node…

## [0.6.1] - 2026-11-01

- `assert_layout` and `layout` resolve a ref (`@eN`) through the same node identity every action tool uses (`DOM.resolveNode` + `Runtime.callFunctionOn`) instead of the…

## [0.6.0] - 2026-11-01

- `snapshot` now pages: `offset` (line index), `snapshotId`, `totalLines` and `nextOffset` (null on the last page). Pages slice one cached render at the unchanged 8000-char cap, so…

## [0.5.1] - 2026-10-28

- Invalid UTF-8 stdin frames now return JSON-RPC error `-32700` with a null id instead of ending the MCP session.

## [0.5.0] - 2026-10-23

- Deterministic capture: `screenshot` gained `deterministic:true`, which pins the conditions instead of trusting the page - `Emulation.setDeviceMetricsOverride` (current viewport…

## [0.4.6] - 2026-10-23

- Launcher: engine provisioning is safe under concurrent starts. Two processes launched seconds apart into the same cache leaf both staged and renamed onto the same final path; one…

## [0.4.5] - 2026-10-23

- Release chore only: the version is bumped to 0.4.5 in `Cargo.toml`, `Cargo.lock`, `npm/package.json` and `npm/engine-manifest.json` (`serverVersion`, `runtime.source` and the…

## [0.4.4] - 2026-10-23

- Release gate: the pre-publish cleanroom installed the tarball and booted it, but the launcher fetches `runtime.archive` from the GitHub Release — an asset the `publish` job…

## [0.4.3] - 2026-10-23

- Rebuild of unchanged engine source, cut to exercise the release gate: every commit after `v0.4.2` is release-gate tooling only (`.github/workflows/release.yml`…

## [0.4.2] - 2026-10-21

- Launcher/engine version handshake (fail closed): the npm launcher sets `GLADIUS_EXPECTED_VERSION` to its own `package.json` version in the engine child env, and refuses when its…

## [0.4.1] - 2026-10-20

- Docs: one-release policy — install with `npx gladius-mcp@latest`; a pinned version is only installable while its GitHub release exists.

## [0.4.0] - 2026-10-20

- MCP protocol truth: strict JSON-RPC 2.0 framing over stdio (batch, method-less, scalar, malformed, and invalid-id frames rejected with -32700/-32600/-32601), the…

## [0.3.0] - 2026-10-18

- Browser tooling expansion to 21 tools; schemas backward-compatible (every addition optional).

## [0.2.1] - 2026-10-17

- Engine swap: Obscura is gone. Gladius drives the owned pinned Chromium (`chrome-headless-shell` `155.0.8059.84`, headless-only, no headed path) provisioned by…

## [0.1.0] - 2026-10-11

- Headless CDP browser-use MCP server: a native Rust binary driving headless Chrome directly over CDP via WebSocket — no Node.js, no Playwright in the runtime path. MCP served over…
