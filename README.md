<p align="center">
  <img src="assets/icon.svg" width="120" height="120" alt="Gladius Flash icon" />
</p>

<h1 align="center">Gladius Flash</h1>

Gladius Flash is a small stdio MCP server that gives an agent a real headless browser over CDP. It ships 14 typed tools — navigate, snapshot, click, type, evaluate, wait_for, targets, network, console, fetch_text, layout, assert_layout, screenshot, and close — backed by one pinned Chromium build. It runs headless on Windows x64; use `GLADIUS_CDP_URL` to drive a browser you already run.

## Install

Add the server with the official OpenCode command and restart the client:

```sh
opencode mcp add gladius -- npx -y gladius-mcp
```

Everything after `--` is the server command. Add `--global` for the global config, or `--env key=value` (repeatable) for environment variables.

Or write the raw `mcp.servers` entry yourself:

```jsonc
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

Verify after a restart with `opencode mcp list` and `npx -y gladius-mcp --doctor`. npm is the release: the first tool call provisions the bundled runtime and the browser, both sha256-verified.

## Use it

Ask the agent to open a page, take a snapshot, then act on a ref. The loop is the same for every task: navigate, snapshot, then a tool that acts on an `@eN` ref.

```js
await navigate({ url: "http://localhost:3000" });
const snap = await snapshot();
await click({ element: "@e12" });
const shot = await screenshot({ deterministic: true });
```

`shot` carries the written file path, byte count and checksum; image data is returned inline only when a call passes `inline: true`.

## Tools

Fourteen tools, each with a versioned output schema and typed annotations. Every failure returns a typed code beside the prose.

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

Modern clients use MCP protocol 2026-07-28; legacy clients keep working through `initialize` at 2025-11-25 and 2025-06-18. Headless only: Gladius Flash never opens a visible window. To watch a real browser, start your own and attach with `GLADIUS_CDP_URL`.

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

## Requirements

- Windows 10/11 x64 only.
- Node 22.14 or newer, for the `npx` launcher.
- An MCP client that speaks stdio.

## Development

Clone the repo on Windows with PowerShell 7, the pinned Rust toolchain from `rust-toolchain.toml`, Node 22.14 or newer and npm 11.5.1 or newer. Build, format-check, lint and test with `cargo build --locked`, `cargo fmt --all --check`, `cargo clippy --all-targets --locked -- -D warnings` and `cargo test --locked --no-run`, then run `node scripts/mcp-conformance.mjs --bin target/debug/gladius.exe` and `node scripts/docs-check.mjs --strict`. Full local setup, test tiers and release steps live in [CONTRIBUTING.md](CONTRIBUTING.md).

## Links

- [Issues](https://github.com/nathwn12/gladius/issues)
- [npm package](https://www.npmjs.com/package/gladius-mcp)
- [Guide](docs/GUIDE.md)
- [Contributing](CONTRIBUTING.md)
- [Third-party notices](THIRD-PARTY-NOTICES.md)
- [MIT](LICENSE)

## License

Released under the MIT License. See [LICENSE](LICENSE) for the full text.

Status: experimental; interfaces may change.
