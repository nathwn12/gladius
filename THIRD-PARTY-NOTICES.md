# Third-party notices

Gladius itself is MIT — see [LICENSE](LICENSE). No third-party browser binary
ships in the release archives: both pinned browsers are fetched from Google's
Chrome-for-Testing endpoint at provision time and never redistributed.

## Chromium via Chrome for Testing (two pinned engines, fetched at provision time)

- **What:** the owned browsers gladius drives over CDP (Chrome DevTools Protocol):
  the default headless-only `chrome-headless-shell` and the opt-in full Chromium
  (`chrome-win64\chrome.exe`, headless or headed). Each is launched from its own
  versioned cache unless `GLADIUS_CHROMIUM` points at a matching explicit binary,
  or `GLADIUS_CDP_URL` attaches to an external engine instead.
- **Upstream:** <https://developer.chrome.com/docs/automation-and-testing/chrome-for-testing>
  - shell (default): asset `chrome-headless-shell-win64.zip`, pinned `156.0.8078.80`
  - full Chromium (opt-in): asset `chrome-win64.zip`, pinned `156.0.8078.80`
- **Release provisioned:** both `156.0.8078.80`, fetched and sha256-verified by
  [`scripts/fetch-chromium.ps1`](scripts/fetch-chromium.ps1) (zip, per-file,
  and size pins live in `scripts/chromium-manifest.json` and
  `npm/engine-manifest.json`).
- **License:** Chromium BSD-style licence. The attribution copies are carried in
  every runtime bundle at `THIRD-PARTY-LICENSES/LICENSE.headless_shell` (copied
  from the provisioned, sha-verified shell cache) and
  `THIRD-PARTY-LICENSES/ABOUT.chromium` (the `ABOUT` file from the provisioned,
  sha-verified full Chromium cache; that archive has no LICENSE/COPYING file).
  The browsers themselves are never bundled.
