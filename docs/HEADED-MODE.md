# HEADED MODE - decision record (opt-in full Chromium)

Current decision (2026-12-30): **the default stays headless-only; headed mode is an
explicit opt-in on the pinned full Chromium engine.**

- Two pinned engines ship:
  - `shell` (default): `chrome-headless-shell` at `156.0.8078.80-10a77466`. It is a
    headless-only content embedder; it can never open a window.
  - `chromium` (opt-in): full `chrome-win64\chrome.exe` at
    `156.0.8078.80-16edb57d`, pinned by the `fullChromium` manifest record. It runs
    headless by default and headed only when explicitly requested.
- Selection: `--engine chromium` / `GLADIUS_ENGINE=chromium` for full Chromium;
  `--headed` / truthy `GLADIUS_HEADED` for a visible full Chromium window (headed
  implies `chromium` when no engine was named).
- Shell + headed is refused with a typed `invalid_args` error before resolution,
  provisioning, or spawn: the CLI exits 2, the launcher exits 1 before fetching.
- There is no ambient/system browser resolution and no silent fallback or
  cross-engine switch. Only the selected engine is provisioned.

## Reasoning

- Headless stays the default. No tool, no argument, and no page can make a window
  appear unless the user explicitly asked for headed mode.
- Gladius never launches, selects, or profiles anyone else's browser. No
  auto-selected system browser, no owner-profile path, ever.
- The default shell path keeps its OS-level guarantee: no visible top-level window
  exists for the instance (`tests/headless_chromium.rs`:
  `headless_browser_has_no_visible_window`). The headed path is opt-in and tested
  separately against the pinned full Chromium.

## External attach (unchanged)

`GLADIUS_CDP_URL` attaches to an engine the user started. Gladius launches nothing,
kills nothing, sweeps nothing, and skips browser provisioning in the launcher;
`close` only detaches the CDP session it opened. This is independent of the owned
engine selection and is not a headed mode of gladius.

## Validation gate

1. **No regression in default mode:** `cargo test --release`, `gladius selftest` ALL PASS.
2. **Default shell stays headless:** assert from the OS that no visible
   top-level window exists for the owned shell instance after navigate
   (`tests/headless_chromium.rs`: `headless_browser_has_no_visible_window`).
3. **Headed is opt-in and shell+headed fails closed:** `GLADIUS_ENGINE=shell`
   with `GLADIUS_HEADED=1` refuses before spawn, a headed CLI flag exits 2, and the
   live headed full Chromium e2e tests exercise the visible path.
4. **Isolation:** no launch ever resolves to a binary gladius does not own
   (the rewritten `no_console_flash` guard fails the build on any ambient or
   shared-browser resolution).
