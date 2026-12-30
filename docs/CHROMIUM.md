# Chromium pin record (chrome-headless-shell + full Chromium)

Gladius ships no browser binary in git. Two Chrome-for-Testing engines are acquired at
provision time by `scripts/fetch-chromium.ps1` into `%LOCALAPPDATA%\gladius\chromium\`
(overridable, see below). Only the selected engine is fetched; the default `shell`
path is unchanged. `scripts/chromium-manifest.json` records both pins (`browser` and
`fullChromium`), and the same two records are mirrored in `npm/engine-manifest.json`.

## Upstream

- Project: Chrome for Testing, Stable channel resolved to explicit versions (a
  channel name is NOT a pin)
- Resolved from: <https://googlechromelabs.github.io/chrome-for-testing/last-known-good-versions.json>

| Engine | Role | Asset | Version |
| --- | --- | --- | --- |
| `shell` (manifest `browser`) | default, headless-only | `chrome-headless-shell-win64.zip` | `156.0.8078.80` |
| `chromium` (manifest `fullChromium`) | opt-in, headless or headed | `chrome-win64.zip` | `156.0.8078.80` |

## Pins

### Shell (`browser`, default)

- Asset URL: <https://storage.googleapis.com/chrome-for-testing-public/156.0.8078.80/win64/chrome-headless-shell-win64.zip>
- Zip sha256: `10a77466005e7f64e00f1a75fd1ea81f4a38a60093c65fea6895843b26e60a9a`
- Zip size: `125772546` bytes
- Zip contents: exactly `288` files under `chrome-headless-shell-win64\`, total `295451849` bytes.
- `chrome-headless-shell.exe`: size `221050880`, sha256 `f56585149c1b55845536f963b754bf2db5a907ef8f0cc442569690e0f70c99f8`

### Full Chromium (`fullChromium`, opt-in)

- Asset URL: <https://storage.googleapis.com/chrome-for-testing-public/156.0.8078.80/win64/chrome-win64.zip>
- Zip sha256: `16edb57d6107bf1c48a7c149b8d78b155fe614410093796dd72441fd6640540f`
- Zip size: `208152768` bytes
- Zip contents: exactly `305` files under `chrome-win64\`, total `460432008` bytes.
- `chrome.exe`: size `4407296`, sha256 `a0dfad5ef821278fd97fba81bbc485f48969e376b9c82c4301dbdcd6644ba054`.
- The full Chromium zip carries no `LICENSE`/`COPYING` file; its `chrome-win64\ABOUT`
  file is carried as the attribution copy `THIRD-PARTY-LICENSES/ABOUT.chromium`.

Every file (names are zip-relative, forward slashes) is listed with sha256 + size for
both records in `scripts/chromium-manifest.json`.

## Why the manifest is ours

The upstream CfT JSON endpoints carry NO sha256 field (0 matches for sha256 across
`known-good-versions-with-downloads.json`). The zip cannot be verified against upstream,
so the manifest is our integrity root: its sha256 values were computed BY US from the
real downloaded archives (download via `Invoke-WebRequest`, hash the zip with
`Get-FileHash` SHA256, extract with `Expand-Archive`, hash every extracted file).
`scripts/fetch-chromium.ps1` verifies the zip AND every listed file (exact set, no extras)
before provisioning, and re-verifies on reuse. Keep the manifest, the script constants,
and the pinned runtime constants in `src/browser.rs` in lockstep; the script refuses on
any drift and writes nothing.

## Cache layout and re-provision

- Root: `%LOCALAPPDATA%\gladius\chromium\` (override with `GLADIUS_CHROMIUM_CACHE`).
- Each pin lives at `<version>-<zip-sha8>`:
  - shell: `156.0.8078.80-10a77466\` containing `chrome-headless-shell-win64\chrome-headless-shell.exe`
  - full Chromium: `156.0.8078.80-16edb57d\` containing `chrome-win64\chrome.exe`
- The cache root is shared, but each engine has its own versioned folder. The default
  shell run never needs or fetches the full Chromium folder.

Provision locally with:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\fetch-chromium.ps1 -Engine shell      # default
powershell -ExecutionPolicy Bypass -File scripts\fetch-chromium.ps1 -Engine chromium   # opt-in full Chromium
powershell -ExecutionPolicy Bypass -File scripts\fetch-chromium.ps1 -Engine all        # both
```

`-Engine` accepts `shell` (default, aliases `headless-shell`, `headless`), `chromium`
(aliases `chrome`, `full`), or `all`. The script is idempotent: if the selected tree(s)
already match the pin it prints `already present, verified` and changes nothing. It
accepts an optional `-SourcePath <zip>` (single-engine selection only) that skips the
download and verifies a local zip instead; the default path always downloads the pinned
asset(s). It refuses on any hash/size mismatch and writes nothing.

Force a re-provision by deleting the versioned cache dir (or re-run with `-Force`):

```powershell
Remove-Item -Recurse -Force "$env:LOCALAPPDATA\gladius\chromium\156.0.8078.80-10a77466"
powershell -ExecutionPolicy Bypass -File scripts\fetch-chromium.ps1 -Engine shell
```

This script never reads, writes, or launches an ambient or shared browser and never
touches the installed Brave/Edge/Chrome profiles.

## Update path

Check without downloading anything:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\fetch-chromium.ps1 -Check
```

prints both pinned versions, the newest Stable version resolved from
`last-known-good-versions.json`, and whether an update is available for each engine. Exit 0.

Bump when Stable moved (both engines together, so the shared manifest stays in sync):

```powershell
powershell -ExecutionPolicy Bypass -File scripts\fetch-chromium.ps1 -Update -Engine all
```

resolves the newest Stable (or an explicit `-Version <v>` override for exercising the
path), and for each engine whose pin differs: downloads it, recomputes the ENTIRE manifest
record from the real files (version, download URL, zip sha256 + size, file count, total
size, every per-file name/sha256/size), rewrites `scripts/chromium-manifest.json`,
updates the pin constants in `scripts/fetch-chromium.ps1` and the runtime pin constants in
`src/browser.rs`, places the new versioned cache dir, and prints `old -> new`, file
count, total size delta, and the zip hash. If a pin already equals Stable it is a NO-OP
for that engine (no churn, no rewrite).

Monthly PR workflow: `.github/workflows/browser-update.yml` (`schedule:` monthly plus
`workflow_dispatch`) runs `-Check` then `-Update -Engine all` on a GitHub-hosted runner,
syncs both records into `npm/engine-manifest.json`, and if the manifests/script/runtime
changed, opens or updates a pull request titled for the engine bump. It NEVER merges,
never tags, never publishes. CI re-checks that both manifest records agree.

Rule: a bump lands through the suite and the e2e before any release.

## Licence posture

DECISION (owner can override): both browsers are FETCHED from Google's endpoint at
provision time and are NEVER redistributed in our release assets or npm package.
The runtime bundle carries only the server plus licences/notices, including a
`THIRD-PARTY-LICENSES/LICENSE.headless_shell` attribution copy from the provisioned
shell cache and `THIRD-PARTY-LICENSES/ABOUT.chromium` from the provisioned full
Chromium cache - carried for attribution, never as bundled browser bytes.

- The manifest is our integrity root, not a licence.
- The shipped `LICENSE.headless_shell` (inside the CfT shell zip, recorded in the
  manifest) is carried for attribution because the bundle carries no browser bytes.
  The full Chromium zip has no LICENSE/COPYING; `ABOUT.chromium` is its recorded
  attribution copy.

Open question, stated plainly: no primary statement of CfT redistribution terms was
found, which is why we do not redistribute.
