<p align="center">
  <img src="assets/icon.svg" width="120" height="120" alt="Gladius Flash icon" />
</p>

<h1 align="center">Gladius Flash</h1>

Gladius Flash is a small stdio MCP server that gives an agent a real headless browser over CDP. It ships 14 typed tools — navigate, snapshot, click, type, evaluate, wait_for, targets, network, console, fetch_text, layout, assert_layout, screenshot, and close — backed by one pinned Chromium build. Modern clients use MCP protocol 2026-07-28, while legacy clients continue through initialize at 2025-11-25 and 2025-06-18. It runs headless on Windows x64; use GLADIUS_CDP_URL to drive a browser you already run.

<p align="center">
  <a href="https://www.npmjs.com/package/gladius-mcp"><img src="https://img.shields.io/npm/v/gladius-mcp" alt="npm version" /></a>
  <img src="https://img.shields.io/badge/platform-Windows%20x64-blue" alt="platform" />
  <img src="https://img.shields.io/badge/tools-14-brightgreen" alt="14 tools" />
  <img src="https://img.shields.io/badge/license-MIT-green" alt="MIT" />
</p>

One stdio connection. One native binary. One pinned browser. 14 tools.

- **Browser**: navigate, snapshot, click, type, screenshot and assert layout over CDP.
- **Agent-ready**: every tool carries a versioned output schema and typed annotations, so a code-mode host builds a typed API.
- **Evidence, not vibes**: layout checks report measured boxes; screenshots are written to files and carry a content checksum.

## Why Gladius Flash

Most browser MCPs wrap a heavyweight driver and leave the agent guessing about page state. Gladius Flash gives stable `@eN` refs, geometry checks and deterministic captures over one connection, with a deliberately small tool surface.

- **No pointer steal.** Every action rides CDP: no OS cursor, no window, no foreground tab.
- **Refs that fail typed.** `snapshot` returns stable `@eN` refs; a stale ref is a typed error, not a click on the wrong element.
- **Proof in the result.** `assert_layout` measures boxes and geometry; `screenshot` returns path, bytes and checksum for the capture it wrote.
- **One binary, no sidecar.** The runtime zip ships inside the npm tarball; the launcher provisions and sha256-verifies it plus the browser on first run, then reuses both.
- **Bring your own browser.** Set `GLADIUS_CDP_URL` to drive an engine you already run; `close` detaches and never kills it.

## Install

Add the server with the official OpenCode command and restart the client:

```sh
opencode mcp add gladius -- npx -y gladius-mcp
```

Everything after `--` is the server command. Add `--global` for the global config instead of the project config, or `--env key=value` (repeatable) for environment variables, e.g. `--env GLADIUS_CDP_URL=http://127.0.0.1:9222`.

Or write the raw `mcp.servers` entry yourself:

```jsonc
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "servers": {
      "gladius": {
        "type": "local",
        "command": ["npx", "-y", "gladius-mcp"]
      }
    }
  }
}
```

The config file is `%USERPROFILE%\.config\opencode\opencode.jsonc` on Windows and `~/.config/opencode/opencode.jsonc` on macOS/Linux. Config values accept `{env:USERPROFILE}` / `{env:HOME}` expansion; that is config syntax, not shell syntax.

Verify after a restart:

```sh
opencode mcp list
npx -y gladius-mcp --doctor
```

`opencode mcp list` shows `gladius`, and `--doctor` prints the manifest and cache paths and exits 0 without downloading. npm is the release: the first tool call provisions the bundled runtime and the browser from Google, both sha256-verified. Global *npm installs* are refused by `preinstall`; `--global` above configures OpenCode. Pin an exact version only after checking that its published tarball carries `bin/gladius-v<version>-windows-x86_64.zip` - npm versions are immutable.

## Use it

Ask the agent to open a page, take a snapshot, then act on a ref. The loop is the same for every task: navigate, snapshot, then a tool that acts on an `@eN` ref.

```js
await navigate({ url: "http://localhost:3000" });
const snap = await snapshot();
await click({ element: "@e12" });
await wait_for({ selector: ".done" });
const shot = await screenshot({ deterministic: true });
```

`shot` carries the written file path, byte count and checksum; image data is returned inline only when a call passes `inline: true`.

## Tools

Fourteen tools, each with a versioned output schema and `readOnly`/`destructive`/`idempotent`/`openWorld` annotations. Every failure returns a typed code beside the prose.

- `navigate` — navigate the active page to a URL
- `snapshot` — accessibility tree with stable `@eN` refs, pageable by offset, with optional filter/role presentation narrowing (refs never renumbered)
- `click` — click by CSS selector or `@eN` ref, optional compact confirm reply
- `type` — type into an element by CSS selector or `@eN` ref, optional compact confirm reply
- `evaluate` — run a JS expression in the page and await promises
- `wait_for` — wait for a selector, text, expression, delay, or network idle, or one `@eN` ref's visible/hidden/gone/enabled/disabled condition
- `targets` — list CDP targets and frame ids, or select a page target
- `network` — captured requests and responses (ring cap 500)
- `console` — buffered console messages and exceptions (ring cap 200)
- `fetch_text` — plain HTTP fetch with HTML stripped to text, no browser
- `layout` — measured boxes, visibility, overflow and overlaps, no pixels
- `assert_layout` — geometry assertions for refs or selectors
- `screenshot` — write a capture to a file; returns path, bytes and checksum; element/clip capture one bounded region
- `close` — shut down the owned browser or detach from an attached engine

Every argument, option and typed error: [docs/GUIDE.md](docs/GUIDE.md).

## Compatibility

Dual-era MCP. Modern clients use protocol version 2026-07-28 (per-request `_meta` or `server/discover`), get `resultType` on results, deterministic `tools/list` order with `ttlMs` and `cacheScope`, and snapshot results carrying `structuredContent` alongside the text content block. Legacy clients keep working through `initialize` at 2025-11-25 and 2025-06-18. An unsupported version in modern per-request `_meta` is refused with JSON-RPC `-32022` naming the supported and requested versions. `initialize` does not refuse on version alone: an unsupported or modern `protocolVersion` negotiates down to a supported legacy version (2025-11-25). The server advertises no resources, prompts, logging, elicitation, sampling, or roots capability; diagnostics go to stderr as timestamped `LEVEL target message` lines, and tool input schemas reject empty required strings and out-of-range numbers (see `CHANGELOG.md` `[Unreleased]`).

Headless only: Gladius Flash never opens a visible window. To watch a real browser, start your own and attach with `GLADIUS_CDP_URL`.

## Breaking changes

The Gladius Flash stripdown removes tools and endpoints. `evaluate` covers script-level page effects only, with untrusted events; it does not replace trusted keyboard input, viewport sizing, or native dialog handling. This server no longer offers a raw CDP tool.

- Removed: the visual baseline tool (save, compare, list, delete). Substitute: `screenshot` with `deterministic: true`, compared by its returned checksum, plus `assert_layout` for geometry.
- Removed: the storage tool (cookies and Web Storage). Page-realm Web Storage can be read and written through `evaluate` scripts. Cookies have no tool; only the script-accessible subset is reachable that way.
- Removed: snapshot mode "legacy" (the DOM heuristic). The accessibility-tree mode and text-only mode remain.
- Removed: the embedded skills endpoint and its advertised resources/skills capabilities. `resources/list`, `resources/read`, `skills/list` and `skills/get` now answer method-not-found.
- Removed: hover, select, key, upload, history, dialog, viewport, tabs and the raw cdp tool. `evaluate` gives script-level hover/select/history effects only, with untrusted (`isTrusted:false`) events; it is not a trusted-keyboard, viewport-sizing or native-dialog replacement. Use `targets` for frame ids and page selection, and `screenshot` width/height under `deterministic: true` for capture sizing.
- Changed: `screenshot` writes a file by default and returns path, bytes and checksum with no inline image; pass `inline: true` for image data. New options: `fmt` (png or jpeg), `quality`, `max_px`, `scale`.
- Changed: an unsupported version in modern per-request `_meta` now answers JSON-RPC `-32022`, naming the supported and requested versions, instead of `-32602`. `initialize` with an unsupported version still negotiates down to a supported legacy version.

## Configure it

No flag serves MCP. The launcher's other flags are `--doctor`, `--print-manifest`, `--version` and `--help`.

| Variable | Default | Effect |
| --- | --- | --- |
| `GLADIUS_CDP_URL` | unset | Attach to an engine you already run instead of launching one; `close` detaches and never kills it. |
| `GLADIUS_CHROMIUM` | unset | Absolute path to your own `chrome-headless-shell`; browser provisioning is skipped entirely. |
| `GLADIUS_SCREENSHOT_DIR` | per-user cache, under `gladius/screenshots` | Root for default screenshot files (paths passed to `screenshot` are used as given). |
| `GLADIUS_TOOL_BUDGET_MS` | `90000` | Budget for one tool call; a per-call `_budgetMs` overrides it. |
| `GLADIUS_STARTUP_TIMEOUT_SECS` | `30` | Deadline for the owned-engine readiness poll. |
| `GLADIUS_BACKEND_CAPS` | `render` | `dom-only` makes `screenshot` refuse with a typed error instead of returning a fake image. |

To attach to a browser you run yourself, add `"environment": { "GLADIUS_CDP_URL": "http://127.0.0.1:9222" }` to the `gladius` entry above.

## Requirements

- Windows 10/11 x64 only. The server runtime runs on no other platform; `GLADIUS_MCP_ALLOW_NON_WINDOWS=1` is a diagnostics-only bypass.
- Node 22.14 or newer, for the `npx` launcher.
- An MCP client that speaks stdio.
- The server runtime ships in the npm tarball and provisions offline. Only the pinned browser is fetched from Google on first run; set `GLADIUS_CHROMIUM` to an existing binary to skip that.
- Headless only: Gladius Flash never opens a visible window. To watch a real browser, start your own and attach with `GLADIUS_CDP_URL`.

## Development

Clone the repo on Windows with PowerShell 7, the pinned Rust toolchain from `rust-toolchain.toml`, Node 22.14 or newer and npm 11.5.1 or newer. Build, format-check, lint and test with `cargo build --locked`, `cargo fmt --all --check`, `cargo clippy --all-targets --locked -- -D warnings` and `cargo test --locked --no-run`, then run `node scripts/mcp-conformance.mjs --bin target/debug/gladius.exe` and `node scripts/docs-check.mjs --strict`. Full local setup, test tiers and release steps live in [CONTRIBUTING.md](CONTRIBUTING.md).

## Contributing and release gates

Build commands, the static gate, the test tiers and the release lane live in [CONTRIBUTING.md](CONTRIBUTING.md), which links to the detailed [Publishing](docs/PUBLISHING.md) and [Architecture](docs/ARCHITECTURE.md) docs. They are repo process, not package surface.

## Status

**Experimental** - pre-release; interfaces may change.

## Links

- [Issues](https://github.com/nathwn12/gladius/issues)
- [Version tags](https://github.com/nathwn12/gladius/tags) (history markers only; npm is the release)
- [Guide](docs/GUIDE.md)
- [Contributing](CONTRIBUTING.md)
- [Third-party notices](THIRD-PARTY-NOTICES.md)
- [MIT](LICENSE)

## License

Released under the MIT License. See [LICENSE](LICENSE) for the full text.

<p align="center"><sub>Built by nathwn12</sub></p>
