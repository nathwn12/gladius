//! Console-flash / headless-backend guard: every process-spawn site must
//! carry the windowless `CREATE_NO_WINDOW` flag, and engine resolution must
//! never depend on an ambient or SHARED browser. Scans source text so the
//! guarantee cannot silently regress.
//!
//! Intent (not a word ban): gladius owns exactly two pinned browsers - the
//! default `chrome-headless-shell` and the opt-in full Chromium - both
//! provisioned by `scripts/fetch-chromium.ps1` into the versioned cache and
//! resolved ONLY via `GLADIUS_CHROMIUM` (explicit path) or
//! `GLADIUS_CHROMIUM_CACHE`/`%LOCALAPPDATA%` (pinned cache root). A pinned,
//! hash-verified browser we provision ourselves satisfies the intent;
//! resolving a system install, a Playwright/Puppeteer shared cache, or a bare
//! binary off `PATH` breaks it. The owned pinned full-Chromium location
//! `chrome-win64/chrome.exe` is allowed; any other `chrome.exe` or
//! `chrome-win64` shape is not.

use std::path::PathBuf;

fn read_rel(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

fn assert_flagged(rel: &str, text: &str) {
    let lines: Vec<&str> = text.lines().collect();
    for (i, ln) in lines.iter().enumerate() {
        if ln.contains("Command::new(") {
            let window = lines
                .iter()
                .skip(i)
                .take(31)
                .any(|w| w.contains("creation_flags(0x08000000)"));
            assert!(
                window,
                "{rel}: spawn at line {} lacks CREATE_NO_WINDOW within 30 lines: {ln}",
                i + 1
            );
        }
    }
}

#[test]
fn every_src_spawn_is_windowless() {
    for name in [
        "browser.rs",
        "fetch.rs",
        "main.rs",
        "mcp.rs",
        "selftest.rs",
        "tools.rs",
    ] {
        let text = read_rel(&format!("src/{name}"));
        assert_flagged(&format!("src/{name}"), &text);
    }
}

#[test]
fn every_test_spawn_is_windowless() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut checked = 0;
    for e in std::fs::read_dir(&dir).expect("read tests dir").flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("rs") {
            continue;
        }
        if p.file_name().and_then(|x| x.to_str()) == Some("no_console_flash.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&p).expect("read test file");
        if text.contains("Command::new(") {
            checked += 1;
            assert_flagged(
                &format!("tests/{}", p.file_name().unwrap().to_string_lossy()),
                &text,
            );
        }
    }
    assert!(checked > 0, "guard test found no test spawns to check");
}

/// Forbidden ambient/shared-browser resolutions (case-insensitive
/// substrings). Each is a shape gladius must never depend on:
///
/// - `ms-playwright` / `playwright`: Playwright's shared browser cache
///   (GC-deleted, someone else's revisions).
/// - `puppeteer` / `.cache/puppeteer`: Puppeteer's shared cache ditto.
/// - `msedge`, `brave`: system browsers (headed-capable, someone else's).
/// - `program files`: system install locations.
/// - `chrome-win64`: the full CfT artifact root is allowed ONLY as the owned
///   pinned relative shape `chrome-win64/chrome.exe`, which `scan_text`
///   strips before matching; every other occurrence (a zip name, an ambient
///   install, another exe under that root) stays forbidden.
/// - `chrome.exe`: any bare full-Chrome binary off `PATH` or an install
///   dir, after stripping the owned pinned `chrome-win64/chrome.exe` shape.
///   `chrome-headless-shell.exe` never matches (after `chrome` comes
///   `-headless`, not `.exe`).
/// - `google/chrome/application`: the per-user install layout
///   (`%LOCALAPPDATA%/Google/Chrome/Application/chrome.exe`, no
///   `program files` in the path, which is why the `program files`
///   pattern alone misses it). Backslashes are normalized to `/` before
///   matching, so the Windows spelling hits the same pattern without a
///   second literal.
/// - `gladius_chrome` / `gladius_backend` (bare): the removed
///   shared-cache-era knobs (`GLADIUS_CHROME`, `GLADIUS_BACKEND`).
///   `GLADIUS_BACKEND_CAPS` is the only legitimate `GLADIUS_BACKEND*` name
///   and is exempted before matching; `GLADIUS_CHROMIUM` /
///   `GLADIUS_CHROMIUM_CACHE` / `GLADIUS_ENGINE` are the owned knobs and
///   never match these.
/// - `--remote-debugging-pipe`: the piped transport with no HTTP surface
///   (the readiness poll cannot work on it).
/// - `--no-sandbox`, `--disable-dev-shm-usage`: Windows-unsupported /
///   Linux-container flags that must never appear in our argv.
/// - `--headless=new`, `--headless=old`: wrong headless selectors (only the
///   bare `--headless` selector is allowed).
fn forbidden_patterns() -> Vec<&'static str> {
    vec![
        "ms-playwright",
        "playwright",
        "puppeteer",
        ".cache/puppeteer",
        "msedge",
        "brave",
        "program files",
        "chrome-win64",
        "chrome.exe",
        "google/chrome/application",
        "gladius_chrome",
        "gladius_backend",
        "--remote-debugging-pipe",
        "--no-sandbox",
        "--disable-dev-shm-usage",
        "--headless=new",
        "--headless=old",
    ]
}

/// Bare browser executable names launched directly (off `PATH`) without the
/// owned cache path. Matched on whitespace-stripped lowercase text so
/// `Command::new("chrome")` / `which("chrome")` cannot slip through.
fn bare_launch_patterns() -> Vec<&'static str> {
    vec![
        "command::new(\"chrome\"",
        "command::new(\"chrome.exe\"",
        "command::new(\"chromium\"",
        "command::new(\"chrome-headless-shell\"",
        "command::new(\"chrome-headless-shell.exe\"",
        "which(\"chrome\"",
        "which(\"chromium\"",
        "where.exechrome",
        "where.exe\"chrome\"",
        "where.exe\"chrome.exe\"",
    ]
}

/// Strip the owned pinned full-Chromium relative shape only where it is
/// genuinely the owned shape: a bare relative literal/prose token, or a path
/// under the pinned cache directory `<version>-16edb57d/`. An ambient
/// absolute path such as `C:/tools/chrome-win64/chrome.exe` is left intact
/// so the forbidden patterns still bite.
fn strip_owned_full_shape(low: &str) -> String {
    const OWNED: &str = "chrome-win64/chrome.exe";
    let mut out = String::with_capacity(low.len());
    let mut rest = low;
    while let Some(pos) = rest.find(OWNED) {
        let (before, after0) = rest.split_at(pos);
        let after = &after0[OWNED.len()..];
        let token_start = before.is_empty()
            || before.ends_with(|c: char| {
                c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '=' | '(' | ',' | '[')
            });
        let pinned_dir = before.ends_with("-16edb57d/");
        out.push_str(before);
        if !(token_start || pinned_dir) {
            out.push_str(OWNED);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

fn scan_text(name: &str, text: &str) -> Vec<String> {
    let mut hits = Vec::new();
    for (i, ln) in text.lines().enumerate() {
        let low = ln.to_lowercase().replace('\\', "/");
        let scrubbed = strip_owned_full_shape(
            &low.replace("gladius_backend_caps", "")
                .replace("gladius_chromium_cache", "")
                .replace("gladius_chromium", ""),
        );
        let mut hit = None;
        for pat in forbidden_patterns() {
            if scrubbed.contains(pat) {
                hit = Some(format!("src/{name}:{}: [{pat}] {ln}", i + 1));
                break;
            }
        }
        if hit.is_none() {
            let compact: String = scrubbed.chars().filter(|c| !c.is_whitespace()).collect();
            for pat in bare_launch_patterns() {
                if compact.contains(pat) {
                    hit = Some(format!("src/{name}:{}: [{pat}] {ln}", i + 1));
                    break;
                }
            }
        }
        if let Some(h) = hit {
            hits.push(h);
        }
    }
    hits
}

#[test]
fn self_containment_no_ambient_or_shared_browser_in_src() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut hits: Vec<String> = Vec::new();
    let mut files = 0;
    for e in std::fs::read_dir(&dir).expect("read src dir").flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("rs") {
            continue;
        }
        files += 1;
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&p).expect("read src file");
        hits.extend(scan_text(&name, &text));
    }
    assert!(files > 0, "guard scanned no src files");
    assert!(
        hits.is_empty(),
        "ambient/shared-browser resolution regressed into src/ (self-containment broken):\n{}",
        hits.join("\n")
    );
}

#[test]
fn guard_bites_known_ambient_resolutions_and_bare_path_launches() {
    let bad_samples = [
        (
            "playwright cache",
            "resolve the newest ms-playwright chromium revision",
        ),
        ("playwright", "find the newest playwright chromium revision"),
        ("puppeteer cache", "resolve from .cache/puppeteer/chrome"),
        ("system edge", "launch msedge headless from its install dir"),
        ("system brave", "launch brave.exe from Program Files"),
        (
            "full chrome zip",
            "download chrome-win64.zip for headed use",
        ),
        ("bare chrome exe", "launch chrome.exe from PATH"),
        (
            "bare chrome exe Command::new",
            r#"std::process::Command::new("chrome.exe").arg("--headless")"#,
        ),
        (
            "bare chrome Command::new",
            r#"std::process::Command::new("chrome").arg("--headless")"#,
        ),
        (
            "bare chromium Command::new",
            r#"std::process::Command::new("chromium")"#,
        ),
        (
            "bare shell Command::new",
            r#"std::process::Command::new("chrome-headless-shell.exe")"#,
        ),
        (
            "which chrome PATH lookup",
            r#"let p = which("chrome").unwrap();"#,
        ),
        ("where chrome PATH lookup", r#"run("where.exe chrome");"#),
        (
            "per-user chrome path",
            "AppData/Local/Google/Chrome/Application/chrome.exe",
        ),
        (
            "per-user chrome path (windows spelling)",
            r"AppData\Local\Google\Chrome\Application\chrome.exe",
        ),
        ("old chrome knob", "std::env::var(\"GLADIUS_CHROME\")"),
        ("old backend knob", "std::env::var(\"GLADIUS_BACKEND\")"),
        ("debug pipe", "spawn with --remote-debugging-pipe"),
        ("no-sandbox", "push --no-sandbox for containers"),
        ("dev-shm", "push --disable-dev-shm-usage on linux"),
        ("headless=new", "args.push(\"--headless=new\")"),
        ("headless=old", "args.push(\"--headless=old\")"),
    ];
    for (what, sample) in bad_samples {
        let hits = scan_text("sample.rs", sample);
        assert!(
            !hits.is_empty(),
            "guard is vacuous: it does not bite the {what} sample: {sample:?}"
        );
    }
    let good_samples = [
        "let exe = find_chromium()?;",
        "std::env::var(\"GLADIUS_CHROMIUM\")",
        "std::env::var(\"GLADIUS_CHROMIUM_CACHE\")",
        "std::env::var(\"GLADIUS_ENGINE\")",
        "std::env::var(\"GLADIUS_BACKEND_CAPS\")",
        "155.0.8059.84-5ca590a4/chrome-headless-shell-win64/chrome-headless-shell.exe",
        "156.0.8078.80-16edb57d/chrome-win64/chrome.exe",
        r#"const FULL_CHROMIUM_EXE_REL: &str = "chrome-win64/chrome.exe";"#,
        "args.push(\"--headless\")",
    ];
    for sample in good_samples {
        let hits = scan_text("sample.rs", sample);
        assert!(
            hits.is_empty(),
            "guard false-positives on the owned shape: {sample:?}: {hits:?}"
        );
    }
    // An ambient absolute path that merely happens to end in chrome.exe is
    // still forbidden (only the owned pinned relative shape is exempt).
    for ambient in [
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Users\x\AppData\Local\Google\Chrome\Application\chrome.exe",
        r"C:\tools\chrome-win64\chrome.exe",
    ] {
        assert!(
            !scan_text("sample.rs", ambient).is_empty(),
            "ambient full-chrome path must bite: {ambient}"
        );
    }
    assert!(
        !scan_text("sample.rs", r"C:\tools\chrome-win64\other.exe").is_empty(),
        "other executable under a chrome-win64 dir must bite"
    );
}
