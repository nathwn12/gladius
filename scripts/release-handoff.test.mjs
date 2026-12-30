import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { verifyReceipt, requiredChecks, verifyArtifacts, validateBlobMap, releaseIdentity, releaseEnvironment, assembleRuntime, releasePreflight, resolveTagCommit, OfflineRefusal, versionTagName, verifyReleaseAppend, releaseNotes, verifyEngineRecords } from "./release-handoff.mjs";
import { mkdirSync, cpSync, existsSync, readdirSync } from "node:fs";

test("handoff accepts exact bytes and refuses corruption, stale identity and incomplete gates", () => {
  const dir = mkdtempSync(join(tmpdir(), "gladius-handoff-"));
  try {
    const commit = "a".repeat(40);
    const artifacts = ["runtime", "npm", "manifest", "checksum", "notes"].map((role) => {
      const name = `${role}.txt`;
      writeFileSync(join(dir, name), role);
      return { role, name, size: Buffer.byteLength(role), sha256: createHash("sha256").update(role).digest("hex") };
    });
    const receipt = {
      schemaVersion: 1, repository: "nathwn12/gladius", productTag: "gladius", commit, version: "0.8.0",
      checks: requiredChecks.map((name) => ({ name, result: "pass" })), artifacts,
    };
    const receiptPath = join(dir, "release-receipt.json");
    const save = (value) => {
      writeFileSync(receiptPath, JSON.stringify(value));
      return createHash("sha256").update(readFileSync(receiptPath)).digest("hex");
    };
    const expected = { commit, version: "0.8.0", receiptSha256: save(receipt) };
    assert.equal(verifyReceipt(dir, expected).version, "0.8.0");
    writeFileSync(join(dir, "runtime.txt"), "changed");
    assert.throws(() => verifyReceipt(dir, expected), /artifact/);
    writeFileSync(join(dir, "runtime.txt"), "runtime");
    assert.throws(() => verifyReceipt(dir, { ...expected, commit: "b".repeat(40) }), /commit/);
    assert.throws(() => verifyReceipt(dir, { ...expected, version: "0.9.0" }), /version/);
    assert.throws(() => verifyReceipt(dir, { ...expected, receiptSha256: "0".repeat(64) }), /receipt digest/);
    for (const mutate of [
      (r) => { r.checks.pop(); },
      (r) => { r.checks[0].result = "fail"; },
      (r) => { r.artifacts[0].name = "../escape"; },
      (r) => { r.artifacts.push(r.artifacts[0]); },
      (r) => { r.repository = "someone/else"; },
      (r) => { r.productTag = "other"; },
    ]) {
      const bad = structuredClone(receipt);
      mutate(bad);
      const digest = save(bad);
      assert.throws(() => verifyReceipt(dir, { ...expected, receiptSha256: digest }));
    }
    expected.receiptSha256 = save(receipt);
    writeFileSync(join(dir, "unlisted"), "extra");
    assert.throws(() => verifyReceipt(dir, expected), /unexpected/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("artifact contract rejects a mutable archive name before publication", () => {
  const r = { version: "0.8.0", artifacts: [
    { role: "runtime", name: "gladius-windows-x86_64.zip" },
    { role: "npm", name: "gladius-mcp-0.8.0.tgz" },
    { role: "manifest", name: "engine-manifest.json" },
    { role: "checksum", name: "gladius-windows-x86_64.zip.sha256" },
    { role: "notes", name: "release-notes.md" },
  ] };
  assert.throws(() => verifyArtifacts(".", r), /immutable archive name/);
});

test("local preparation refuses a different commit before producing a receipt", () => {
  const dir = mkdtempSync(join(tmpdir(), "gladius-prepare-"));
  try {
    const r = spawnSync(process.execPath, ["scripts/prepare-release.mjs", "--commit", "0".repeat(40), "--out", join(dir, "release")], { encoding: "utf8", windowsHide: true, env: { ...process.env, OC_NO_NETWORK: "1" } });
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /exact HEAD/);
    assert.throws(() => readFileSync(join(dir, "release", "release-receipt.json")));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("staging refuses unsafe blob inputs before network access", () => {
  assert.deepEqual(validateBlobMap('{"release-receipt.json":"' + "a".repeat(40) + '"}'), { "release-receipt.json": "a".repeat(40) });
  for (const value of ['{"../escape":"' + "a".repeat(40) + '"}', '{"release-receipt.json":"not-a-sha"}', "[]", "{}"]) {
    assert.throws(() => validateBlobMap(value));
  }
});

test("publishing workflow never rebuilds, deletes history or forces a shared tag", () => {
  const text = readFileSync(".github/workflows/release.yml", "utf8");
  assert.doesNotMatch(text, /cargo build|cargo test|release delete|git push|overwrite_files: true/);
  assert.match(text, /staging_run_id:/);
  assert.match(text, /receipt_sha256:/);
  assert.match(text, /scripts\/publish-release\.mjs/);
});

test("publisher refuses a local or wrong-ref invocation before network access", () => {
  const r = spawnSync(process.execPath, ["scripts/publish-release.mjs", "--prepare"], {
    encoding: "utf8", windowsHide: true,
    env: { ...process.env, OC_NO_NETWORK: "1", GITHUB_REPOSITORY: "nathwn12/gladius", GITHUB_REF: "refs/heads/not-main" },
  });
  assert.notEqual(r.status, 0);
  assert.match(r.stderr, /exact main workflow dispatch/);
});

test("backup identity ignores download counters but detects asset replacement", () => {
  const release = { id: 1, tag_name: "gladius", name: "gladius 0.8.0", body: "notes", assets: [{ id: 2, name: "runtime.zip", size: 3, digest: "sha256:abc", download_count: 1 }] };
  const downloaded = structuredClone(release);
  downloaded.assets[0].download_count++;
  assert.deepEqual(releaseIdentity(downloaded), releaseIdentity(release));
  downloaded.assets[0].digest = "sha256:changed";
  assert.notDeepEqual(releaseIdentity(downloaded), releaseIdentity(release));
});

test("local gate isolates the browser and cleanroom cannot inherit a warmed engine", () => {
  const parent = { PATH: "tools", GLADIUS_CHROMIUM: "ambient.exe", GLADIUS_CDP_URL: "ws://external", GLADIUS_ENGINE_CACHE: "warm", GLADIUS_CHROMIUM_CACHE: "shared" };
  const isolated = releaseEnvironment("owned-cache", parent);
  assert.deepEqual(isolated, { PATH: "tools", GLADIUS_CHROMIUM_CACHE: "owned-cache" });
  assert.deepEqual(releaseEnvironment(null, isolated), { PATH: "tools" });
  assert.equal(parent.GLADIUS_CHROMIUM_CACHE, "shared");
});

test("assembled ZIP provisions through the actual launcher without a browser download", { skip: process.platform !== "win32" }, () => {
  const dir = mkdtempSync(join(tmpdir(), "gladius-archive-"));
  try {
    const stage = join(dir, "runtime");
    mkdirSync(stage);
    writeFileSync(join(stage, "gladius.exe"), "fixture executable bytes");
    const zip = join(dir, "runtime.zip");
    assembleRuntime(stage, zip);
    const pkg = join(dir, "package");
    mkdirSync(pkg);
    cpSync("npm/bin", join(pkg, "bin"), { recursive: true });
    cpSync("npm/package.json", join(pkg, "package.json"));
    const manifest = JSON.parse(readFileSync("npm/engine-manifest.json"));
    const hash = (bytes) => createHash("sha256").update(bytes).digest("hex");
    manifest.runtime.archive = { name: "runtime.zip", size: readFileSync(zip).length, sha256: hash(readFileSync(zip)) };
    manifest.runtime.server.size = readFileSync(join(stage, "gladius.exe")).length;
    manifest.runtime.server.sha256 = hash(readFileSync(join(stage, "gladius.exe")));
    manifest.browser.asset.sha256 = "unpublished";
    writeFileSync(join(pkg, "engine-manifest.json"), JSON.stringify(manifest));
    const cache = join(dir, "engine");
    const result = spawnSync(process.execPath, [join(pkg, "bin/gladius-mcp.js")], {
      env: { ...releaseEnvironment(null), OC_NO_NETWORK: "1", GLADIUS_ENGINE_CACHE: cache, GLADIUS_ENGINE_BUNDLE: zip },
      input: "", encoding: "utf8", windowsHide: true, timeout: 10000,
    });
    assert.equal(result.status, 1, result.stderr);
    assert.match(result.stderr, /no pinned browser archive hash/);
    const engine = join(cache, "gladius", "engine");
    const leaf = existsSync(engine) && readdirSync(engine).find((name) => existsSync(join(engine, name, "gladius.exe")));
    assert.ok(leaf, result.stderr);
    assert.equal(readFileSync(join(engine, leaf, "gladius.exe"), "utf8"), "fixture executable bytes");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("preflight fails closed on a conflicting version tag and a landed mismatch", () => {
  const commit = "a".repeat(40);
  const other = "b".repeat(40);
  const readTagObject = () => ({ type: "commit", sha: commit });
  const tagAt = (sha) => ({ object: { type: "commit", sha } });
  assert.equal(versionTagName("0.8.1"), "v0.8.1");
  assert.deepEqual(releasePreflight({ commit, main: commit, tag: null, readTagObject }), { commit, main: commit, tag: null });
  assert.deepEqual(releasePreflight({ commit, main: commit, tag: tagAt(commit), readTagObject }), { commit, main: commit, tag: commit });
  assert.deepEqual(releasePreflight({ commit, main: commit, tag: { object: { type: "tag", sha: "c".repeat(40) } }, readTagObject }), { commit, main: commit, tag: commit });
  assert.throws(() => releasePreflight({ commit, main: commit, tag: tagAt(other), readTagObject }), /conflicting version tag/);
  assert.throws(() => releasePreflight({ commit, main: other, tag: null, readTagObject }), /landed mismatch/);
  assert.throws(() => releasePreflight({ commit: "short", main: commit, tag: null, readTagObject }), /invalid planned commit/);
  assert.throws(() => resolveTagCommit({ object: { type: "tag", sha: "c".repeat(40) } }, () => ({ type: "blob", sha: other })), /product tag is not a commit/);
});

test("staging checks live main and the version tag before any blob upload or dispatch", () => {
  const text = readFileSync("scripts/stage-release.mjs", "utf8");
  const preflight = text.indexOf("releasePreflight(");
  assert.ok(preflight > 0, "staging must call the read-only preflight");
  assert.match(text, /versionTagName\(receipt\.version\)/);
  assert.doesNotMatch(text, /git\/ref\/tags\/gladius/);
  assert.ok(preflight < text.lastIndexOf("git/blobs"), "preflight must precede blob upload");
  assert.ok(preflight < text.indexOf("dispatches"), "preflight must precede dispatch");
});

test("publisher creates no release page and writes only the version tag", () => {
  const text = readFileSync("scripts/publish-release.mjs", "utf8");
  assert.match(text, /versionTagName\(version\)/);
  assert.match(text, /tagCommit\(ref\) === env\.COMMIT/);
  assert.match(text, /conflicting version tag/);
  assert.match(text, /api\("git\/refs"/);
  assert.doesNotMatch(text, /releases\/tags|api\(\s*["']releases|release\s*["'],\s*["']upload|browser_download_url|product-backup|sharedRef|verifyReleaseAppend|refs\/tags\/gladius|--clobber/);
});

test("release-page append preserves every old asset and proves the versioned asset landed", () => {
  const old = { id: 7, tag_name: "gladius", name: "gladius 0.8.0", draft: false, prerelease: false, assets: [
    { name: "gladius-v0.8.0-windows-x86_64.zip", size: 10, digest: "sha256:old" },
    { name: "gladius-v0.8.0-windows-x86_64.zip.sha256", size: 11, digest: "sha256:oldsha" },
  ] };
  const appended = { name: "gladius-v0.8.1-windows-x86_64.zip", size: 20, digest: "sha256:new" };
  const good = { ...old, name: "gladius 0.8.1", assets: [...old.assets, appended] };
  assert.equal(verifyReleaseAppend(old, good, [appended]), good);

  const changed = { ...good, assets: [old.assets[0], { ...old.assets[1], digest: "sha256:evil" }, appended] };
  assert.throws(() => verifyReleaseAppend(old, changed, [appended]), /existing asset changed/);
  const deleted = { ...good, assets: [old.assets[0], appended] };
  assert.throws(() => verifyReleaseAppend(old, deleted, [appended]), /existing asset changed/);
  const missingNew = { ...old, name: "gladius 0.8.1" };
  assert.throws(() => verifyReleaseAppend(old, missingNew, [appended]), /versioned asset not appended/);
  const wrongBytes = { ...good, assets: [...old.assets, { ...appended, digest: "sha256:wrong" }] };
  assert.throws(() => verifyReleaseAppend(old, wrongBytes, [appended]), /versioned asset not appended/);
  const pageSwapped = { ...good, id: 99, tag_name: "other" };
  assert.throws(() => verifyReleaseAppend(old, pageSwapped, [appended]), /release page identity changed/);
});

test("release notes point at npm, not a GitHub Release page", () => {
  const notes = releaseNotes("0.8.1", "a".repeat(64));
  assert.match(notes, /npx gladius-mcp@0\.8\.1/);
  assert.match(notes, /gladius-v0\.8\.1-windows-x86_64\.zip/);
  assert.doesNotMatch(notes, /github\.com\/nathwn12\/gladius\/releases/);
});

test("OC_NO_NETWORK refusal is typed and names the guard", () => {
  const refusal = new OfflineRefusal("npm publish");
  assert.equal(refusal.name, "OfflineRefusal");
  assert.equal(refusal.code, "OC_NO_NETWORK");
  assert.match(refusal.message, /OC_NO_NETWORK guard: refused network call to npm publish/);
});

test("OC_NO_NETWORK stops the upload route before any gh call, blob write or dispatch", () => {
  const dir = mkdtempSync(join(tmpdir(), "gladius-offline-"));
  try {
    writeFileSync(join(dir, "release-receipt.json"), JSON.stringify({ commit: "a".repeat(40) }));
    const child = spawnSync(process.execPath, ["scripts/stage-release.mjs", "--upload", dir], {
      encoding: "utf8", windowsHide: true,
      env: { ...process.env, OC_NO_NETWORK: "1" },
    });
    assert.notEqual(child.status, 0);
    const lines = child.stderr.trim().split(/\r?\n/);
    assert.equal(lines.length, 1, child.stderr);
    assert.match(lines[0], /^stage-release: OC_NO_NETWORK guard: refused network call to gh api repos\/nathwn12\/gladius\/git\/ref\/heads\/main/);
    assert.doesNotMatch(child.stdout, /Staging dispatched/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("bundled zip under bin/ provisions through the launcher with no override or download", { skip: process.platform !== "win32" }, () => {
  const dir = mkdtempSync(join(tmpdir(), "gladius-bundled-"));
  try {
    const stage = join(dir, "runtime");
    mkdirSync(stage);
    writeFileSync(join(stage, "gladius.exe"), "fixture executable bytes");
    const zipName = "gladius-v0.8.2-windows-x86_64.zip";
    const pkg = join(dir, "package");
    mkdirSync(join(pkg, "bin"), { recursive: true });
    cpSync("npm/bin", join(pkg, "bin"), { recursive: true });
    cpSync("npm/package.json", join(pkg, "package.json"));
    const zip = join(pkg, "bin", zipName);
    assembleRuntime(stage, zip);
    const manifest = JSON.parse(readFileSync("npm/engine-manifest.json"));
    const hash = (bytes) => createHash("sha256").update(bytes).digest("hex");
    manifest.runtime.archive = { name: zipName, size: readFileSync(zip).length, sha256: hash(readFileSync(zip)) };
    manifest.runtime.server.size = readFileSync(join(stage, "gladius.exe")).length;
    manifest.runtime.server.sha256 = hash(readFileSync(join(stage, "gladius.exe")));
    manifest.browser.asset.sha256 = "unpublished";
    writeFileSync(join(pkg, "engine-manifest.json"), JSON.stringify(manifest));
    const cache = join(dir, "engine");
    const result = spawnSync(process.execPath, [join(pkg, "bin/gladius-mcp.js")], {
      env: { ...releaseEnvironment(null), OC_NO_NETWORK: "1", GLADIUS_ENGINE_CACHE: cache },
      input: "", encoding: "utf8", windowsHide: true, timeout: 10000,
    });
    assert.equal(result.status, 1, result.stderr);
    assert.match(result.stderr, /reading bundled runtime/);
    assert.match(result.stderr, /no pinned browser archive hash/);
    const engine = join(cache, "gladius", "engine");
    const leaf = existsSync(engine) && readdirSync(engine).find((name) => existsSync(join(engine, name, "gladius.exe")));
    assert.ok(leaf, result.stderr);
    assert.equal(readFileSync(join(engine, leaf, "gladius.exe"), "utf8"), "fixture executable bytes");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("npm pack dry-run includes the runtime zip staged under bin/", { skip: process.platform !== "win32" }, () => {
  const dir = mkdtempSync(join(tmpdir(), "gladius-pack-"));
  try {
    const pkg = join(dir, "npm");
    cpSync("npm", pkg, { recursive: true });
    const manifest = JSON.parse(readFileSync("npm/engine-manifest.json"));
    const name = manifest.runtime.archive.name;
    writeFileSync(join(pkg, "bin", name), "staged runtime zip bytes");
    const result = spawnSync("npm", ["pack", "--dry-run", "--ignore-scripts", "--json"], {
      cwd: pkg, encoding: "utf8", windowsHide: true, timeout: 60000, shell: true,
    });
    assert.equal(result.status, 0, result.error?.message ?? (result.stderr + result.stdout));
    const packed = JSON.parse(result.stdout);
    const entry = Array.isArray(packed) ? packed[0] : Object.values(packed)[0];
    const files = (entry.files ?? []).map((f) => f.path);
    assert.ok(files.includes(`bin/${name}`), `tarball missing bin/${name}: ${files.join(",")}`);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("committed manifests carry identical dual-engine pin records with exe fields", () => {
  const source = JSON.parse(readFileSync("scripts/chromium-manifest.json", "utf8"));
  const packaged = JSON.parse(readFileSync("npm/engine-manifest.json", "utf8"));
  for (const key of ["browser", "fullChromium"]) {
    assert.ok(source[key], `chromium-manifest.json missing ${key}`);
    assert.equal(typeof source[key].exe, "string", `${key}.exe missing`);
    assert.ok(source[key].fileCount > 0 && source[key].files.length === source[key].fileCount, `${key} file list incomplete`);
    assert.ok(source[key].files.some((f) => f.name === `${source[key].root}/${source[key].exe}`), `${key} exe not in files`);
    assert.deepEqual(packaged[key], source[key], `engine-manifest ${key} drift`);
  }
  const pins = verifyEngineRecords(packaged, source);
  assert.equal(pins.shell.version, source.browser.version);
  assert.equal(pins.chromium.version, source.fullChromium.version);
  assert.equal(pins.shell.exe, "chrome-headless-shell.exe");
  assert.equal(pins.chromium.exe, "chrome.exe");
  for (const key of ["browser", "fullChromium"]) {
    const drift = structuredClone(packaged);
    drift[key].asset.sha256 = "0".repeat(64);
    assert.throws(() => verifyEngineRecords(drift, source), new RegExp(`${key} pin drift`));
    const missing = structuredClone(packaged);
    delete missing[key];
    assert.throws(() => verifyEngineRecords(missing, source), new RegExp(`${key} pin missing`));
  }
});

test("release notes name both pinned engines and attach skips browser provisioning", { skip: process.platform !== "win32" }, () => {
  const notes = releaseNotes("0.8.1", "a".repeat(64));
  assert.match(notes, /chrome-headless-shell/);
  assert.match(notes, /full Chromium/);
  assert.match(notes, /headed/);
  const dir = mkdtempSync(join(tmpdir(), "gladius-attach-"));
  try {
    const stage = join(dir, "runtime");
    mkdirSync(stage);
    writeFileSync(join(stage, "gladius.exe"), "fixture executable bytes");
    const zipName = "gladius-v0.8.3-windows-x86_64.zip";
    const pkg = join(dir, "package");
    mkdirSync(join(pkg, "bin"), { recursive: true });
    cpSync("npm/bin", join(pkg, "bin"), { recursive: true });
    cpSync("npm/package.json", join(pkg, "package.json"));
    const zip = join(pkg, "bin", zipName);
    assembleRuntime(stage, zip);
    const manifest = JSON.parse(readFileSync("npm/engine-manifest.json", "utf8"));
    const hash = (bytes) => createHash("sha256").update(bytes).digest("hex");
    manifest.runtime.archive = { name: zipName, size: readFileSync(zip).length, sha256: hash(readFileSync(zip)) };
    manifest.runtime.server.size = readFileSync(join(stage, "gladius.exe")).length;
    manifest.runtime.server.sha256 = hash(readFileSync(join(stage, "gladius.exe")));
    manifest.browser.asset.sha256 = "unpublished";
    manifest.fullChromium.asset.sha256 = "unpublished";
    writeFileSync(join(pkg, "engine-manifest.json"), JSON.stringify(manifest));
    for (const extraEnv of [
      { GLADIUS_CDP_URL: "ws://127.0.0.1:9/devtools/browser/fixture" },
      { GLADIUS_CHROMIUM: join(dir, "explicit-browser.exe") },
    ]) {
      const tag = Object.keys(extraEnv)[0];
      const cache = join(dir, `engine-${tag}`);
      const browserCache = join(dir, `browser-${tag}`);
      const result = spawnSync(process.execPath, [join(pkg, "bin/gladius-mcp.js")], {
        env: {
          ...releaseEnvironment(null),
          OC_NO_NETWORK: "1",
          GLADIUS_ENGINE_CACHE: cache,
          GLADIUS_CHROMIUM_CACHE: browserCache,
          ...extraEnv,
        },
        input: "", encoding: "utf8", windowsHide: true, timeout: 10000,
      });
      assert.equal(result.status, 1, result.stderr);
      assert.match(result.stderr, /skipping browser provisioning|using explicit browser/);
      assert.match(result.stderr, /cannot start|spawn /);
      assert.doesNotMatch(result.stderr, /pinned browser archive hash|browser provisioning failed/);
      assert.equal(existsSync(join(browserCache, "156.0.8078.80-10a77466")), false, "shell browser cache must not be provisioned");
      assert.equal(existsSync(join(browserCache, "156.0.8078.80-16edb57d")), false, "full browser cache must not be provisioned");
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("launcher doctor and version report both pins; shell+headed is refused before provisioning", () => {
  const source = JSON.parse(readFileSync("scripts/chromium-manifest.json", "utf8"));
  const doctor = spawnSync(process.execPath, ["npm/bin/gladius-mcp.js", "--doctor"], {
    encoding: "utf8", windowsHide: true, timeout: 10000, env: releaseEnvironment(null),
  });
  assert.equal(doctor.status, 0, doctor.stderr);
  const report = JSON.parse(doctor.stdout);
  assert.equal(report.browsers.shell.version, source.browser.version);
  assert.equal(report.browsers.chromium.version, source.fullChromium.version);
  assert.equal(report.browsers.shell.exe, "chrome-headless-shell.exe");
  assert.equal(report.browsers.chromium.exe, "chrome.exe");
  assert.equal(report.selectedEngine, "shell");
  assert.equal(report.fullChromium.exe, "chrome.exe");

  const chromium = spawnSync(process.execPath, ["npm/bin/gladius-mcp.js", "--doctor", "--engine", "chromium"], {
    encoding: "utf8", windowsHide: true, timeout: 10000, env: releaseEnvironment(null),
  });
  assert.equal(chromium.status, 0, chromium.stderr);
  const cr = JSON.parse(chromium.stdout);
  assert.equal(cr.selectedEngine, "chromium");
  assert.match(cr.browserCacheDir, /156\.0\.8078\.80-16edb57d/);

  const pkgVersion = JSON.parse(readFileSync("npm/package.json", "utf8")).version;
  const version = spawnSync(process.execPath, ["npm/bin/gladius-mcp.js", "--version"], {
    encoding: "utf8", windowsHide: true, timeout: 10000, env: releaseEnvironment(null),
  });
  assert.equal(version.status, 0, version.stderr);
  assert.match(version.stdout, new RegExp(`^${pkgVersion.replace(/\./g, "\\.")}\\r?\\n`));
  assert.match(version.stdout, new RegExp(`shell: ${source.browser.version.replace(/\./g, "\\.")}`));
  assert.match(version.stdout, new RegExp(`chromium: ${source.fullChromium.version.replace(/\./g, "\\.")}`));

  const dir = mkdtempSync(join(tmpdir(), "gladius-headed-"));
  try {
    const result = spawnSync(process.execPath, ["npm/bin/gladius-mcp.js"], {
      env: {
        ...releaseEnvironment(null),
        OC_NO_NETWORK: "1",
        GLADIUS_CHROMIUM_CACHE: join(dir, "browser"),
        GLADIUS_ENGINE_CACHE: join(dir, "engine"),
        GLADIUS_ENGINE: "shell",
        GLADIUS_HEADED: "1",
      },
      input: "", encoding: "utf8", windowsHide: true, timeout: 10000,
    });
    assert.equal(result.status, 1, result.stderr);
    assert.match(result.stderr, /headed mode requires the full Chromium engine/);
    assert.equal(existsSync(join(dir, "browser")), false);
    assert.equal(existsSync(join(dir, "engine")), false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});