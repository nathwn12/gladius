<h1 align="center">gladius-mcp</h1>
<p align="center"><strong>Gladius Flash: an ultra-light headless-browser MCP server over CDP with 14 typed tools, two pinned Chrome-for-Testing engines (headless shell default plus opt-in full Chromium), and dual-era MCP (2026-07-28 + legacy initialize).</strong></p>

<p align="center">
  <a href="https://www.npmjs.com/package/gladius-mcp"><img src="https://img.shields.io/npm/v/gladius-mcp" alt="npm version" /></a>
  <img src="https://img.shields.io/badge/platform-Windows%20x64-blue" alt="Windows x64" />
  <img src="https://img.shields.io/badge/tools-14-brightgreen" alt="14 tools" />
  <img src="https://img.shields.io/badge/license-MIT-green" alt="MIT licence" />
</p>

## Install

Add the server with the official OpenCode command and restart the client:

```sh
opencode mcp add gladius -- npx -y gladius-mcp
```

Everything after `--` is the server command. Add `--global` to write the global config instead of the project config; add `--env key=value` for each environment variable (repeatable), for example `--env GLADIUS_CDP_URL=http://127.0.0.1:9222`. The `-y` keeps the non-interactive npx spawn from prompting.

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

Verify it:

```sh
opencode mcp list
npx -y gladius-mcp --doctor
```

`opencode mcp list` reports `gladius` after a restart. `--doctor` is an offline check: it prints the manifest and resolved cache paths and exits 0 without starting the server or downloading anything. On the first tool call the launcher provisions the runtime bundled in this tarball and only the selected pinned browser engine from Google (headless shell by default, full Chromium when `--engine chromium`/`GLADIUS_ENGINE=chromium` or headed mode selects it), verifying both by sha256 before reuse. It never falls back to an ambient or system browser, and never silently switches engines. npm is the release: there are no published GitHub Releases.

Global npm installs are not supported: `preinstall` refuses them, and on npm 12 and newer dependency install scripts are blocked by default, so `npm install -g` can still place the files - use `npx` either way. The `--global` flag above writes OpenCode's global config; it does not npm-install the package globally.

npx resolves the published latest by default. Pin an exact version only after checking that its published tarball contains `bin/gladius-v<version>-windows-x86_64.zip`: npm versions are immutable, so versions published before the runtime was bundled cannot gain it and are unsupported (their recorded manifest URL points at an empty Releases page and may 404).

## Tools

Fourteen tools over one stdio connection, counted by `TOOL_COUNT` in `src/tools.rs`: navigate, snapshot, click, type, evaluate, wait_for, targets, network, console, fetch_text, layout, assert_layout, screenshot and close. Each tool returns a versioned schema with typed error codes; layout checks report measured boxes and deterministic captures carry a content checksum. Every argument, option and typed error is in the [Guide](https://github.com/nathwn12/gladius/blob/main/docs/GUIDE.md).

## Compatibility

Dual-era MCP: MCP 2026-07-28 via stateless server/discover plus legacy initialize at 2025-11-25 and 2025-06-18. Any MCP client that speaks stdio can spawn the same `npx -y gladius-mcp` command. Set `GLADIUS_CDP_URL` to drive a browser you already run: gladius attaches without launching or killing it, skips browser provisioning, and `close` detaches only its own session. The default headless shell never opens a window. Opt-in full Chromium runs headless unless headed is explicitly requested (`--headed` or `GLADIUS_HEADED=1`); headed with the shell engine is refused with a typed error before launch.

Runtime: Windows 10/11 x64 only; other platforms are refused at startup (`GLADIUS_MCP_ALLOW_NON_WINDOWS=1` is a diagnostics-only bypass). The launcher needs Node.js >= 22.14.0 and an MCP client that speaks stdio. Fetching the selected browser engine on first run needs network; set `GLADIUS_CHROMIUM` to an existing binary of the selected kind (or `GLADIUS_CDP_URL` to attach) to skip that fetch.

## Status

**Experimental** - pre-release; interfaces may change.

## Links

- [Issues](https://github.com/nathwn12/gladius/issues)
- [Version tags](https://github.com/nathwn12/gladius/tags) (history markers only; npm is the release)
- [Repository README](https://github.com/nathwn12/gladius#readme)
- [MIT licence](https://github.com/nathwn12/gladius/blob/main/LICENSE)
