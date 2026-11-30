<p align="center">
  <img src="assets/icon.svg" width="120" height="120" alt="gladius icon" />
</p>

<h1 align="center">gladius</h1>

<p align="center"><strong>An MCP server that gives your agent a real headless browser, driven directly over CDP by one native binary.</strong></p>

<p align="center">
  <a href="https://www.npmjs.com/package/gladius-mcp"><img src="https://img.shields.io/npm/v/gladius-mcp" alt="npm version" /></a>
  <img src="https://img.shields.io/badge/platform-Windows%20x64-blue" alt="platform" />
  <img src="https://img.shields.io/badge/tools-25-brightgreen" alt="25 tools" />
  <img src="https://img.shields.io/badge/license-MIT-green" alt="MIT" />
</p>

One stdio connection. One native binary. One pinned browser.

- **Browser**: navigate, snapshot, click, type, screenshot and assert layout over CDP.
- **Agent-ready**: every tool carries a versioned output schema and typed annotations, so a code-mode host builds a typed API.
- **Evidence, not vibes**: layout checks report measured boxes; deterministic screenshots carry a content checksum.

## Why gladius

Most browser MCPs wrap a heavyweight driver and leave the agent guessing about page state. gladius gives stable `@eN` refs, geometry checks and deterministic captures over one connection.

- **No pointer steal.** Every action rides CDP: no OS cursor, no window, no foreground tab.
- **Refs that fail typed.** `snapshot` returns stable `@eN` refs; a stale ref is a typed error, not a click on the wrong element.
- **Proof in the result.** `assert_layout` measures boxes and geometry; `visual` diffs stored baselines by threshold.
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

Verify after a restart: `opencode mcp list` shows `gladius`, and `npx -y gladius-mcp --doctor` prints the manifest and cache paths and exits 0 without downloading. npm is the release: the first tool call provisions the bundled runtime and the browser from Google, both sha256-verified. Global *npm installs* are refused by `preinstall`; `--global` above configures OpenCode. Pin an exact version only after checking that its published tarball carries `bin/gladius-v<version>-windows-x86_64.zip` — npm versions are immutable.

## Use it

Ask the agent to open a page, take a snapshot, then act on a ref. The loop is the same for every task: navigate, snapshot, then a tool that acts on an `@eN` ref.

```js
await navigate({ url: "http://localhost:3000" });
const snap = await snapshot();
await click({ element: "@e12" });
await wait_for({ selector: ".done" });
const shot = await screenshot({ deterministic: true });
```

## Tools

Twenty-five tools, each with a versioned output schema and `readOnly`/`destructive`/`idempotent`/`openWorld` annotations. Every failure returns a typed code beside the prose.

- Navigate and inspect: `navigate`, `history`, `tabs`, `targets`, `viewport`, `dialog`, `close`
- Read: `snapshot` (the accessibility tree with stable `@eN` refs, pageable past 8000 chars), `evaluate`, `console`, `network`, `fetch_text`
- Act: `click`, `type`, `hover`, `select`, `key`, `upload` (trusted CDP input, `isTrusted:true`)
- Wait and prove: `wait_for` (selector, text, expression or network idle), `assert_layout`, `layout` (boxes and geometry, no pixels)
- Pixels: `screenshot` (deterministic, with a content checksum), `visual` (stored baselines, threshold diff)
- State: `storage` (cookies and Web Storage, versioned save and load)
- Escape hatch: `cdp` (raw `method` plus `params`)

Every argument, option and typed error: [docs/GUIDE.md](docs/GUIDE.md).

## Configure it

No flag serves MCP. The launcher's other flags are `--doctor`, `--print-manifest`, `--version` and `--help`.

| Variable | Default | Effect |
| --- | --- | --- |
| `GLADIUS_CDP_URL` | unset | Attach to an engine you already run instead of launching one; `close` detaches and never kills it. |
| `GLADIUS_CHROMIUM` | unset | Absolute path to your own `chrome-headless-shell`; browser provisioning is skipped entirely. |
| `GLADIUS_VISUAL_DIR` | per-user cache, under `gladius/visual` | Root for `visual` baselines and their sidecars. |
| `GLADIUS_VISUAL_CAP` | `500` | Stored baselines, and separately the diff by-products. A save at the cap is a typed refusal. |
| `GLADIUS_TOOL_BUDGET_MS` | `90000` | Budget for one tool call; a per-call `_budgetMs` overrides it. |
| `GLADIUS_STARTUP_TIMEOUT_SECS` | `30` | Deadline for the owned-engine readiness poll. |
| `GLADIUS_BACKEND_CAPS` | `render` | `dom-only` makes `screenshot` and `visual` refuse with a typed error instead of returning a fake image. |

To attach to a browser you run yourself, add `"environment": { "GLADIUS_CDP_URL": "http://127.0.0.1:9222" }` to the `gladius` entry above.

## Requirements

- Windows 10/11 x64 only. The server runtime runs on no other platform; `GLADIUS_MCP_ALLOW_NON_WINDOWS=1` is a diagnostics-only bypass.
- Node 22.14 or newer, for the `npx` launcher.
- An MCP client that speaks stdio.
- The server runtime ships in the npm tarball and provisions offline. Only the pinned browser is fetched from Google on first run; set `GLADIUS_CHROMIUM` to an existing binary to skip that.
- Headless only: gladius never opens a visible window. To watch a real browser, start your own and attach with `GLADIUS_CDP_URL`.

## Contributing and release gates

Build commands, the static gate, the test tiers and the release lane live in [CONTRIBUTING.md](CONTRIBUTING.md), which links to the detailed [Publishing](docs/PUBLISHING.md) and [Architecture](docs/ARCHITECTURE.md) docs. They are repo process, not package surface.

## Status

**Experimental** — pre-release; interfaces may change.

## Links

- [Issues](https://github.com/nathwn12/gladius/issues)
- [Version tags](https://github.com/nathwn12/gladius/tags) (history markers only; npm is the release)
- [Guide](docs/GUIDE.md)
- [Contributing](CONTRIBUTING.md)
- [Third-party notices](THIRD-PARTY-NOTICES.md)
- [MIT](LICENSE)

<p align="center"><sub>Built by nathwn12</sub></p>
