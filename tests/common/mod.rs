use std::path::{Path, PathBuf};

/// The manifest, addressed from the crate root, never the process cwd.
fn manifest() -> serde_json::Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("scripts")
        .join("chromium-manifest.json");
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

struct Pin {
    version: String,
    short8: String,
    root: String,
}

fn pin_for(record: &str, exe_name: &str) -> (Pin, String) {
    let m = manifest();
    let browser = m
        .get(record)
        .unwrap_or_else(|| panic!("chromium-manifest.json: no `{record}` object"));
    let version = browser
        .get("version")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_else(|| panic!("chromium-manifest.json: no `{record}.version`"))
        .to_owned();
    let sha256 = browser
        .get("asset")
        .and_then(|a| a.get("sha256"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_else(|| panic!("chromium-manifest.json: no `{record}.asset.sha256`"))
        .to_ascii_lowercase();
    let root = browser
        .get("root")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_else(|| panic!("chromium-manifest.json: no `{record}.root`"))
        .to_owned();
    let short8 = sha256
        .get(..8)
        .unwrap_or_else(|| {
            panic!("chromium-manifest.json: {record}.asset.sha256 shorter than 8 chars: {sha256}")
        })
        .to_owned();
    (
        Pin {
            version,
            short8,
            root,
        },
        exe_name.to_owned(),
    )
}

fn cache_root() -> PathBuf {
    match std::env::var("GLADIUS_CHROMIUM_CACHE") {
        Ok(v) if !v.trim().is_empty() => PathBuf::from(v.trim()),
        _ => {
            PathBuf::from(std::env::var("LOCALAPPDATA").expect("LOCALAPPDATA for pinned chromium"))
                .join("gladius")
                .join("chromium")
        }
    }
}

fn pinned_exe_under(record: &str, exe_name: &str) -> PathBuf {
    let (pin, exe_name) = pin_for(record, exe_name);
    let pinned_dir = format!("{}-{}", pin.version, pin.short8);
    if let Ok(p) = std::env::var("GLADIUS_CHROMIUM") {
        let given = p.trim();
        if !given.is_empty() {
            let path = PathBuf::from(given);
            let from_pin = path
                .components()
                .any(|c| c.as_os_str().to_string_lossy() == pinned_dir);
            if !from_pin {
                let expected = cache_root()
                    .join(&pinned_dir)
                    .join(&pin.root)
                    .join(&exe_name);
                panic!(
                    "GLADIUS_CHROMIUM='{}' is not inside the pinned {record} browser directory `{}` (pinned version {}). Point it at the browser under {} or unset it to use the cache.",
                    path.display(),
                    pinned_dir,
                    pin.version,
                    expected.display(),
                );
            }
            return path;
        }
    }
    cache_root()
        .join(&pinned_dir)
        .join(&pin.root)
        .join(&exe_name)
}

/// Pinned lightweight shell (manifest `browser` record) - the default engine.
pub fn pinned_chromium_exe() -> PathBuf {
    pinned_exe_under("browser", "chrome-headless-shell.exe")
}

/// Pinned full Chromium (manifest `fullChromium` record) - opt-in engine.
#[allow(dead_code)]
pub fn pinned_full_chromium_exe() -> PathBuf {
    pinned_exe_under("fullChromium", "chrome.exe")
}

/// Engine-aware pinned executable helper: `shell` or `chromium`.
#[allow(dead_code)]
pub fn pinned_engine_exe(engine: &str) -> PathBuf {
    match engine {
        "shell" => pinned_chromium_exe(),
        "chromium" => pinned_full_chromium_exe(),
        other => panic!("unknown engine {other:?} (want shell or chromium)"),
    }
}
