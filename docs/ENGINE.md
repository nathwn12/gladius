# Engine pin record (Chromium: default shell + opt-in full Chromium)

Gladius ships no browser binary in git. Both engines are acquired at provision time by
`scripts/fetch-chromium.ps1` into `%LOCALAPPDATA%\gladius\chromium\` (overridable,
see below). The full pins (upstream, version, hashes, cache layout, update path)
live in `docs/CHROMIUM.md`; this document records how gladius runs them.

## Selection

The launcher (`npm/bin/gladius-mcp.js`) and the server (`src/browser.rs`) agree on
one selection rule:

- Default: engine `shell`, headless. The owned pinned `chrome-headless-shell`
  (a headless-only //content wrapper) is used. This default is unchanged.
- `--engine chromium` / `--engine=chromium` or `GLADIUS_ENGINE=chromium` (aliases
  `chrome`, `full`, case-insensitive) selects the owned pinned full Chromium
  (`chrome-win64\chrome.exe`), headless by default.
- `--headed` or truthy `GLADIUS_HEADED` (anything except empty/`0`/`false`/`no`/`off`)
  selects the full Chromium in headed mode, and implies engine `chromium` when no
  engine was named explicitly.
- `shell` (or alias `headless-shell`, `headless`) combined with headed is refused
  with a typed `invalid_args` error before anything is resolved or spawned: CLI
  `gladius mcp --engine shell --headed` exits 2, and the launcher refuses the same
  combination before provisioning.
- An unknown engine value is a typed `invalid_args` error; there is no ambient
  engine detection and no cross-engine fallback.

## Resolution

`find_chromium(selection)` in `src/browser.rs`:

1. `GLADIUS_CDP_URL` set and non-blank: attach to that endpoint instead of
   launching anything. Attach semantics are unchanged and skip browser
   provisioning in the launcher.
2. `GLADIUS_CHROMIUM` set and non-blank: that explicit path (must be a file) must
   match the selected engine and mode. A `chrome-headless-shell` file cannot run
   headed or serve engine `chromium`; a `chrome-win64\chrome.exe` file cannot
   serve engine `shell`; an unknown file name is refused. All are typed
   `invalid_args` errors before spawn.
3. Otherwise the pinned build under the owned cache root:
   `GLADIUS_CHROMIUM_CACHE` when set and non-blank, otherwise
   `%LOCALAPPDATA%\gladius\chromium\`:
   - shell: `156.0.8078.80-10a77466\chrome-headless-shell-win64\chrome-headless-shell.exe`
   - full Chromium: `156.0.8078.80-16edb57d\chrome-win64\chrome.exe`
4. Otherwise a typed error naming `scripts/fetch-chromium.ps1 -Engine shell|chromium`
   for the selected engine.

There is no ambient, shared, or system-browser step. Only the selected engine is
required: the shell default never needs the full Chromium cache, and selecting
`chromium` fails cleanly if only the shell cache is present.

## How gladius runs it (launch contract)

Owned launches use the exact flag list below with `CREATE_NO_WINDOW`, one fresh
private profile directory per instance, and readiness discovered by polling
`GET http://127.0.0.1:<port>/json/version` for `webSocketDebuggerUrl`.

- Shell (default, headless only):

```text
chrome-headless-shell.exe --headless --remote-debugging-port=<free> --user-data-dir=<private> --no-first-run --no-default-browser-check --disable-backgrounding-occluded-windows --disable-renderer-backgrounding --disable-background-timer-throttling --remote-allow-origins=http://127.0.0.1:<port> about:blank
```

- Full Chromium, headless (engine `chromium`, headed not requested): the same flags
  with `chrome.exe --headless`.
- Full Chromium, headed (`--headed` / `GLADIUS_HEADED=1`): the same flags without
  `--headless`; this is the only path that opens a visible window, and it exists
  only for the owned full Chromium pinned by `fullChromium`. It is never automatic.

Each flag appears exactly once. Backend selection is `GLADIUS_CDP_URL` (attach,
never owned) first, otherwise the selected owned engine.

The three `--disable-*` flags are the background-correctness contract: a tab
that is not the active page must still render, still screenshot and still run
its timers, and none of the three touch the OS (no cursor, no keyboard, no
window, no focus). The `selftest` asserts it on the real engine - a capture
taken on a backgrounded tab's own session matches the foreground capture and
its `setInterval` keeps firing (25 ticks in 1.2 s).

The profile is functional, not hygiene: since Chrome 136 the
remote-debugging switches are ignored on the default data directory, so a
launch without a private profile binds no port. One fresh private profile
directory per owned instance, created before launch and swept after the tree
is reaped. Never passed: `--no-sandbox`, `--disable-dev-shm-usage`,
keychain/password-store flags, `--remote-debugging-pipe`.

Every owned launch also writes `%TEMP%/gladius-<gladius pid>.json`
(`pid`, `enginePid`, `profileDir`, `startedAt`) before readiness is declared, and
removes it when the engine is dropped. The Windows job object is the primary
hard-kill cover; this record is the fallback authority for the launch path where
job assignment failed. At the next launch, a record whose owner pid is provably
dead, whose `enginePid` is alive and whose command line carries the recorded
`--user-data-dir`, is killed (bounded) and then swept; any doubt leaves both
alone.

Full capability and pin record: `docs/CHROMIUM.md`. Mode decisions:
`docs/HEADED-MODE.md`.

## Historical note

Before the Chromium swap, gladius drove an owned Obscura engine
(`bin\obscura.exe` + `bin\obscura-worker.exe`, provisioned by
`scripts/fetch-engine.ps1`, pinned v0.2.4). That record is retained for
provenance in `docs/OBSCURA-COMPAT.md` and no longer describes current
behavior: JS dialogs were inert on Obscura (never emitted
`Page.javascriptDialogOpening`) and the `Log.entryAdded` leg was blind.
Both are live on Chromium.
