# Gladius Flash

<p align="center">
  <img src="assets/icon.svg" width="120" height="120" alt="Gladius Flash icon" />
</p>

<p align="center">Gladius Flash lets AI agents inspect pages, check layout and save screenshots through MCP on Windows x64.</p>

---

<p align="center">
  <a href="https://www.npmjs.com/package/gladius-mcp"><img src="https://img.shields.io/npm/v/gladius-mcp" alt="npm version"></a>
  <a href="https://github.com/nathwn12/gladius/actions/workflows/ci.yml"><img src="https://github.com/nathwn12/gladius/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/language-Rust-dea584?logo=rust&logoColor=white" alt="Rust"></a>
  <a href="#requirements"><img src="https://img.shields.io/badge/platform-windows%20x64-blue" alt="Windows x64"></a>
  <a href="#tools"><img src="https://img.shields.io/badge/tools-14-brightgreen" alt="14 tools"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-green" alt="MIT license"></a>
</p>

<p align="center"><a href="#quick-start">Quick Start</a> · <a href="#use-it">Use it</a> · <a href="#tools">Tools</a> · <a href="#compatibility">Compatibility</a> · <a href="#configure-it">Configure it</a> · <a href="#requirements">Requirements</a> · <a href="#development">Development</a> · <a href="#license">License</a></p>

Gladius Flash is one Rust binary over stdio — no Node or Playwright in the server runtime (Node only launches it via `npx`). It gives an agent a real headless browser over CDP; the full tool list is under [Tools](#tools) and the engine choices are under [Compatibility](#compatibility).

## Quick Start

### Requirements

- Windows 10/11 x64 only.
- Node 22.14 or newer, for the `npx` launcher (`engines.node` is `>=22.14.0` in `npm/package.json`).
- An MCP client that speaks stdio.

Add the server with the official OpenCode command and restart the client:

```sh
opencode mcp add gladius -- npx -y gladius-mcp
```

Everything after `--` is the server command. Add `--global` for the global config, or `--env key=value` (repeatable) for environment variables.

Or write the raw `mcp.servers` entry yourself:

```json
{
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

**Registration check** — after a restart:

```sh
opencode mcp list
```

**Offline diagnostic** — prints the pinned manifest and resolved cache paths only; it starts no server and downloads nothing:

```sh
npx -y gladius-mcp --doctor
```

On the first normal launcher run, the launcher verifies the bundled runtime and provisions the selected browser engine unless that step is bypassed (`GLADIUS_CDP_URL` attach or an explicit `GLADIUS_CHROMIUM` path; see [Configure it](#configure-it)). The owned browser starts later, on the first browser-dependent tool call.

## Use it

Ask the agent to open a page, take a snapshot, then act on a ref. The loop is the same for every task: navigate, snapshot, then a tool that acts on an `@eN` ref from that snapshot. Layout checks (`layout` / `assert_layout`) prove measured geometry — boxes, overflow and overlaps — with no pixels at all, and screenshots are deterministic captures you can trust and reproduce.

Pick `element` from the most recent `snapshot` reply: refs change with every snapshot, and a stale ref fails with a typed `stale_ref` error.

**DEMO — illustrative MCP calls** — illustrative only, not runnable code

```js
await navigate({ url: "http://localhost:3000" });
const snap = await snapshot();
await click({ element: "@eN" });
const shot = await screenshot({ deterministic: true });
```

`shot` carries the written file's `path`, `bytes` and `checksum`. Image data comes back inline only when a call passes `inline: true` — that inline image is an explicit opt-in, never the default.

## Tools

Fourteen tools, each with a versioned output schema and typed annotations. Every failure returns a typed code beside the prose.

- `navigate` — Navigate the active page to a URL
- `snapshot` — Accessibility tree with stable `@eN` refs, pageable by offset, with optional filter/role presentation narrowing (refs never renumbered)
- `click` — Click by CSS selector or `@eN` ref, optional compact confirm reply
- `type` — Type into an element by CSS selector or `@eN` ref, optional compact confirm reply
- `evaluate` — Run a JS expression in the page and await promises
- `wait_for` — Wait for a selector, text, expression, delay, or network idle, or one `@eN` ref's visible/hidden/gone/enabled/disabled condition
- `targets` — List CDP targets and frame ids, or select a page target
- `network` — Captured requests and responses (ring cap 500)
- `console` — Buffered console messages and exceptions (ring cap 200)
- `fetch_text` — Plain HTTP fetch with HTML stripped to text, no browser
- `layout` — Measured boxes, visibility, overflow and overlaps, no pixels
- `assert_layout` — Geometry assertions for refs or selectors
- `screenshot` — Write a capture to a file; returns path, bytes and checksum; element/clip capture one bounded region
- `close` — Shut down the owned browser or detach from an attached engine

Every argument, option and typed error: [docs/GUIDE.md](docs/GUIDE.md).

## Compatibility

Modern clients use MCP protocol 2026-07-28; legacy clients keep working through `initialize` at 2025-11-25 and 2025-06-18. The default `shell` engine is headless-only and opens no window. Full Chromium (`--engine chromium`, or `GLADIUS_ENGINE=chromium`) is headless by default and headed only when explicitly requested with `--headed` or `GLADIUS_HEADED=1`; requesting headed with the shell engine is refused with a typed `invalid_args` error before any browser is resolved or spawned. Attach with `GLADIUS_CDP_URL` is unchanged: gladius launches nothing and `close` only detaches.

## Configure it

No flag serves MCP. The launcher's other flags are `--doctor`, `--print-manifest`, `--version` and `--help`.

| Variable | Default | Effect |
| --- | --- | --- |
| `GLADIUS_CDP_URL` | unset | Attach to an engine you already run instead of launching one; browser provisioning is skipped, `close` detaches and never kills it. |
| `GLADIUS_ENGINE` | `shell` (or `chromium` when headed) | Owned engine: `shell` (headless-only `chrome-headless-shell`) or `chromium` (full Chromium, headless or headed). CLI `--engine` does the same. |
| `GLADIUS_HEADED` | unset | Truthy runs full Chromium with a visible window; implies `chromium` unless `shell` was explicitly requested, which is refused. CLI `--headed` does the same. |
| `GLADIUS_CHROMIUM` | unset | Absolute path to your own browser binary matching the selected engine (`chrome-headless-shell.exe` for `shell`, `chrome-win64/chrome.exe` for `chromium`); browser provisioning is skipped entirely. |
| `GLADIUS_SCREENSHOT_DIR` | per-user cache, under `gladius/screenshots` | Root for default screenshot files (paths passed to `screenshot` are used as given). |
| `GLADIUS_TOOL_BUDGET_MS` | `90000` | Budget for one tool call; a per-call `_budgetMs` overrides it. |
| `GLADIUS_STARTUP_TIMEOUT_SECS` | `30` | Deadline for the owned-engine readiness poll. |
| `GLADIUS_BACKEND_CAPS` | `render` | `dom-only` makes `screenshot` refuse with a typed error instead of returning a fake image. |

## Development

Clone the repo on Windows with PowerShell 7, the pinned Rust toolchain from `rust-toolchain.toml`, Node 22.14 or newer and npm 11.5.1 or newer. Build, format-check, lint and test with `cargo build --locked`, `cargo fmt --all --check`, `cargo clippy --all-targets --locked -- -D warnings` and `cargo test --locked --bin gladius --test no_console_flash --test claims`, then run `node scripts/mcp-conformance.mjs --bin target/debug/gladius.exe` and `node scripts/docs-check.mjs --strict`. Full local setup, test tiers and release steps live in [CONTRIBUTING.md](CONTRIBUTING.md).

## Status

**Experimental** — pre-release; interfaces may change.

## License

MIT. See [LICENSE](LICENSE). Third-party notices are in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

## Links

- [Issues](https://github.com/nathwn12/gladius/issues)
- [npm package](https://www.npmjs.com/package/gladius-mcp)
- [Guide](docs/GUIDE.md)
- [Contributing](CONTRIBUTING.md)
- [Third-party notices](THIRD-PARTY-NOTICES.md)
- [MIT](LICENSE)
