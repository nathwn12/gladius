#![recursion_limit = "256"]

mod browser;
mod capture;
mod fetch;
mod layout;
mod mcp;
#[cfg(feature = "selftest")]
mod selftest;
mod tools;

// stderr only; stdout must carry JSON-RPC alone in serve mode.
pub(crate) mod log {
    use std::fmt::Arguments;
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[derive(Clone, Copy)]
    pub(crate) enum Level {
        Error,
        Warn,
        Info,
        Debug,
    }

    impl Level {
        fn as_str(self) -> &'static str {
            match self {
                Level::Error => "ERROR",
                Level::Warn => "WARN",
                Level::Info => "INFO",
                Level::Debug => "DEBUG",
            }
        }
    }

    pub(crate) fn error(target: &str, args: Arguments<'_>) {
        emit(Level::Error, target, args);
    }

    pub(crate) fn warn(target: &str, args: Arguments<'_>) {
        emit(Level::Warn, target, args);
    }

    pub(crate) fn info(target: &str, args: Arguments<'_>) {
        emit(Level::Info, target, args);
    }

    pub(crate) fn debug(target: &str, args: Arguments<'_>) {
        emit(Level::Debug, target, args);
    }

    fn emit(level: Level, target: &str, args: Arguments<'_>) {
        let message = args.to_string().replace(['\n', '\r'], " ");
        let line = format!("{} {} {target} {message}\n", stamp(), level.as_str());
        let mut stderr = std::io::stderr().lock();
        let _ = stderr.write_all(line.as_bytes());
        let _ = stderr.flush();
    }

    fn stamp() -> String {
        let elapsed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let secs = elapsed.as_secs() as i64;
        let days = secs.div_euclid(86_400);
        let tod = secs.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        format!(
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
            tod / 3_600,
            (tod % 3_600) / 60,
            tod % 60,
            elapsed.subsec_millis()
        )
    }

    fn civil_from_days(days_in: i64) -> (i64, i64, i64) {
        let days = days_in + 719_468;
        let era = days.div_euclid(146_097);
        let doe = days.rem_euclid(146_097);
        let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
        let year = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        (if month <= 2 { year + 1 } else { year }, month, day)
    }
}

fn main() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("server runtime");
    let code = runtime.block_on(run());
    std::process::exit(code);
}

async fn run() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Ok(expected) = std::env::var("GLADIUS_EXPECTED_VERSION") {
        let actual = env!("CARGO_PKG_VERSION");
        if !expected.trim().is_empty() && expected.trim() != actual {
            log::error(
                "gladius::main",
                format_args!(
                    "version mismatch: launcher {expected}, engine {actual} \
                     — reinstall with `npx -y gladius-mcp@latest` (then re-run --doctor); refusing to serve"
                ),
            );
            std::process::exit(3);
        }
    }
    log::info(
        "gladius::main",
        format_args!(
            "engine gladius {} ({}{})",
            env!("CARGO_PKG_VERSION"),
            env!("GLADIUS_GIT_SHA"),
            match env!("GLADIUS_GIT_DIRTY") {
                "1" => "-dirty",
                _ => "",
            }
        ),
    );
    let first = args.first().map(|s| s.as_str());
    let serve_flags = match first {
        None => Some(parse_serve_flags(&[])),
        Some("mcp") => Some(parse_serve_flags(&args[1..])),
        Some(a)
            if a == "--headed"
                || a == "headed"
                || a == "--engine"
                || a.starts_with("--engine=") =>
        {
            Some(parse_serve_flags(&args))
        }
        _ => None,
    };
    if let Some(flags) = serve_flags {
        let flags = match flags {
            Ok(flags) => flags,
            Err(e) => {
                log::error("gladius::main", format_args!("{e}"));
                return 2;
            }
        };
        if let Some(engine) = flags.engine {
            std::env::set_var("GLADIUS_ENGINE", engine);
        }
        if flags.headed {
            std::env::set_var("GLADIUS_HEADED", "1");
        }
        return match tokio::spawn(mcp::serve()).await {
            Ok(Ok(())) => 0,
            Ok(Err(e)) => {
                log::error("gladius::main", format_args!("{e}"));
                1
            }
            Err(e) => {
                log::error("gladius::main", format_args!("serve task failed: {e}"));
                1
            }
        };
    }
    let code = match first {
        #[cfg(feature = "selftest")]
        Some("selftest") => {
            let handle = std::thread::Builder::new()
                .name("gladius-selftest".to_string())
                .stack_size(16 * 1024 * 1024)
                .spawn(|| {
                    tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .expect("selftest runtime")
                        .block_on(selftest::run())
                });
            match handle {
                Ok(h) => h.join().unwrap_or(1),
                Err(e) => {
                    log::error("gladius::main", format_args!("selftest thread: {e}"));
                    1
                }
            }
        }
        #[cfg(not(feature = "selftest"))]
        Some("selftest") => {
            log::error(
                "gladius::main",
                format_args!(
                    "selftest is not built into this binary; rebuild with --features selftest"
                ),
            );
            2
        }
        Some("--version") | Some("version") => {
            let stamp = match env!("GLADIUS_GIT_DIRTY") {
                "1" => "-dirty",
                _ => "",
            };
            println!(
                "gladius {} ({}{stamp})",
                env!("CARGO_PKG_VERSION"),
                env!("GLADIUS_GIT_SHA")
            );
            0
        }
        Some(other) => {
            log::error(
                "gladius::main",
                format_args!(
                    "usage: gladius [mcp [--engine shell|chromium] [--headed]|selftest|--version]; \
                     unknown subcommand: {other}"
                ),
            );
            2
        }
        None => 0,
    };
    code
}

#[derive(Default)]
struct ServeFlags {
    engine: Option<&'static str>,
    headed: bool,
}

fn parse_serve_flags(args: &[String]) -> Result<ServeFlags, String> {
    let mut flags = ServeFlags::default();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--headed" || arg == "headed" {
            flags.headed = true;
        } else if arg == "--engine" {
            let Some(value) = args.get(i + 1) else {
                return Err(
                    "invalid_args: --engine requires a value (allowed: shell, chromium)"
                        .to_string(),
                );
            };
            flags.engine = Some(browser::canonical_engine_flag(value)?);
            i += 1;
        } else if let Some(value) = arg.strip_prefix("--engine=") {
            flags.engine = Some(browser::canonical_engine_flag(value)?);
        } else {
            return Err(format!(
                "invalid_args: unknown flag '{arg}' for gladius mcp \
                 (usage: gladius mcp [--engine shell|chromium] [--headed])"
            ));
        }
        i += 1;
    }
    if flags.engine == Some("shell") && flags.headed {
        return Err(
            "invalid_args: --engine shell with --headed is not supported: \
             chrome-headless-shell is headless-only; use GLADIUS_ENGINE=chromium or \
             --engine chromium --headed"
                .to_string(),
        );
    }
    Ok(flags)
}
