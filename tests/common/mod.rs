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

fn pin() -> (String, String) {
    let m = manifest();
    let browser = m
        .get("browser")
        .unwrap_or_else(|| panic!("chromium-manifest.json: no `browser` object"));
    let version = browser
        .get("version")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_else(|| panic!("chromium-manifest.json: no `browser.version`"))
        .to_owned();
    let sha256 = browser
        .get("asset")
        .and_then(|a| a.get("sha256"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_else(|| panic!("chromium-manifest.json: no `browser.asset.sha256`"))
        .to_ascii_lowercase();
    (version, sha256)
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

pub fn pinned_chromium_exe() -> PathBuf {
    let (version, sha256) = pin();
    let short8 = sha256.get(..8).unwrap_or_else(|| {
        panic!("chromium-manifest.json: browser.asset.sha256 shorter than 8 chars: {sha256}")
    });
    let pinned_dir = format!("{version}-{short8}");
    if let Ok(p) = std::env::var("GLADIUS_CHROMIUM") {
        let given = p.trim();
        if !given.is_empty() {
            let path = PathBuf::from(given);
            let from_pin = path
                .components()
                .any(|c| c.as_os_str().to_string_lossy() == pinned_dir);
            if !from_pin {
                panic!(
                    "GLADIUS_CHROMIUM='{}' is not inside the pinned browser directory `{}` \
                     (pinned version {}). Point it at the browser under \
                     $GLADIUS_CHROMIUM_CACHE\\{}\\ or unset it to use the cache.",
                    path.display(),
                    pinned_dir,
                    version,
                    pinned_dir,
                );
            }
            return path;
        }
    }
    cache_root()
        .join(&pinned_dir)
        .join("chrome-headless-shell-win64")
        .join("chrome-headless-shell.exe")
}
