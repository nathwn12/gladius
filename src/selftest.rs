use crate::browser::Browser;

/// Internal end-to-end check: drives a temp fixture page through the real
/// browser path (navigate -> snapshot -> evaluate -> click -> close).
/// Prints PASS/FAIL lines; returns the process exit code.
pub async fn run() -> i32 {
    let mut failures = 0;
    let mut check = |name: &str, ok: bool, detail: &str| {
        if ok {
            println!("SELFTEST {name}: PASS {detail}");
        } else {
            println!("SELFTEST {name}: FAIL {detail}");
            failures += 1;
        }
    };

    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => {
            println!("SELFTEST setup: FAIL tempdir: {e}");
            return 1;
        }
    };
    let page = dir.path().join("selftest.html");
    if let Err(e) = std::fs::write(&page, FIXTURE_HTML) {
        println!("SELFTEST setup: FAIL write fixture: {e}");
        return 1;
    }
    let url = format!("file:///{}", page.to_string_lossy().replace('\\', "/"));

    let b = Browser::new();

    let v = crate::tools::call("navigate", &serde_json::json!({"url": url}), &b).await;
    let nav_text = v
        .get("content")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("text"))
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string();
    check("navigate", nav_text.contains("Gladius Fixture"), &nav_text);

    let snap = content_text(&crate::tools::call("snapshot", &serde_json::json!({}), &b).await);
    check(
        "snapshot",
        snap.contains("GLADIUS_MARKER_hello-12345"),
        &truncate(&snap, 120),
    );

    let ev = content_text(
        &crate::tools::call(
            "evaluate",
            &serde_json::json!({"expression": "window.__gladiusValue"}),
            &b,
        )
        .await,
    );
    check("evaluate", ev.contains("42"), &ev);

    let clk = crate::tools::call("click", &serde_json::json!({"element": "#toggle"}), &b).await;
    let clk_ok = clk.get("isError").is_none();
    check("click", clk_ok, &clk.to_string());
    let toggled = content_text(
        &crate::tools::call(
            "evaluate",
            &serde_json::json!({"expression": "document.getElementById('toggle').textContent"}),
            &b,
        )
        .await,
    );
    check("click-toggle", toggled.contains("TOGGLED_OK"), &toggled);

    let _ = crate::tools::call(
        "evaluate",
        &serde_json::json!({"expression": "window.__gladiusMM = 0; window.__gladiusDown = 0; \
            document.addEventListener('mousemove', function () { window.__gladiusMM++; }, true); \
            document.addEventListener('mousedown', function () { window.__gladiusDown++; }, true); 'armed'"}),
        &b,
    )
    .await;
    let _ = crate::tools::call("click", &serde_json::json!({"element": "#toggle"}), &b).await;
    let after_default = crate::tools::call(
        "evaluate",
        &serde_json::json!({"expression": "[window.__gladiusMM, window.__gladiusDown]"}),
        &b,
    )
    .await;
    let d = sc_of(&after_default)
        .get("value")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let dn = |i: usize| d.get(i).and_then(|v| v.as_i64()).unwrap_or(-1);
    check(
        "click-no-hover-by-default",
        dn(0) == 0 && dn(1) == 1,
        &format!("mousemove={} mousedown={}", dn(0), dn(1)),
    );
    let _ = crate::tools::call(
        "click",
        &serde_json::json!({"element": "#toggle", "hoverFirst": true}),
        &b,
    )
    .await;
    let after_hover = crate::tools::call(
        "evaluate",
        &serde_json::json!({"expression": "[window.__gladiusMM, window.__gladiusDown]"}),
        &b,
    )
    .await;
    let h = sc_of(&after_hover)
        .get("value")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let hn = |i: usize| h.get(i).and_then(|v| v.as_i64()).unwrap_or(-1);
    check(
        "click-hover-first-sends-one-move",
        hn(0) == 1 && hn(1) == 2,
        &format!("mousemove={} mousedown={}", hn(0), hn(1)),
    );

    let le = content_text(
        &crate::tools::call(
            "evaluate",
            &serde_json::json!({"expression": "console.log('GLADIUS_CONSOLE_PROBE_7f3a'); 'logged'"}),
            &b,
        )
        .await,
    );
    check("console-log-eval", le.contains("logged"), &le);
    let cg = content_text(&crate::tools::call("console", &serde_json::json!({}), &b).await);
    check(
        "console",
        cg.contains("GLADIUS_CONSOLE_PROBE_7f3a") && cg.contains("\"type\""),
        &truncate(&cg, 200),
    );

    let _ = crate::tools::call(
        "evaluate",
        &serde_json::json!({"expression": "setTimeout(function(){ throw new Error('GLADIUS_EXC_PROBE_9c1e'); }, 0); 'armed'"}),
        &b,
    )
    .await;
    let mut exc_seen = false;
    let mut exc_text = String::new();
    for _ in 0..10 {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        exc_text = content_text(&crate::tools::call("console", &serde_json::json!({}), &b).await);
        if exc_text.contains("GLADIUS_EXC_PROBE_9c1e") {
            exc_seen = true;
            break;
        }
    }
    check("console-exc", exc_seen, &truncate(&exc_text, 200));

    let clr = content_text(
        &crate::tools::call("console", &serde_json::json!({"action": "clear"}), &b).await,
    );
    check("console-clear", clr.contains("cleared"), &clr);
    let empty = content_text(&crate::tools::call("console", &serde_json::json!({}), &b).await);
    check("console-empty", empty.contains("\"total\":0"), &empty);

    let _ = crate::tools::call(
        "evaluate",
        &serde_json::json!({"expression": "console.warn('GLADIUS_DRAIN_PROBE_4b2d'); 'warned'"}),
        &b,
    )
    .await;
    let dr = content_text(
        &crate::tools::call("console", &serde_json::json!({"action": "drain"}), &b).await,
    );
    check(
        "console-drain",
        dr.contains("GLADIUS_DRAIN_PROBE_4b2d") && dr.contains("cleared"),
        &truncate(&dr, 200),
    );
    let empty2 = content_text(&crate::tools::call("console", &serde_json::json!({}), &b).await);
    check("console-drained", empty2.contains("\"total\":0"), &empty2);

    let loadflag = content_text(
        &crate::tools::call(
            "evaluate",
            &serde_json::json!({"expression": "window.__gladiusNetLoad"}),
            &b,
        )
        .await,
    );
    check(
        "netload-settled",
        loadflag.contains("resolved") || loadflag.contains("rejected"),
        &loadflag,
    );

    let (port, srv) = loopback_server().await;
    let t0 = std::time::Instant::now();
    let fired = content_text(
        &crate::tools::call(
            "evaluate",
            &serde_json::json!({"expression": format!("window.__gladiusNet='no'; fetch('http://127.0.0.1:{port}/fast',{{cache:'no-store'}}).then(()=>{{window.__gladiusNet='done';}}).catch(()=>{{window.__gladiusNet='done';}}); 'fired'")}),
            &b,
        )
        .await,
    );
    check("netidle-fired", fired.contains("fired"), &fired);
    let w = crate::tools::call(
        "wait_for",
        &serde_json::json!({"networkIdle": true, "idleMs": 300, "ms": 8000}),
        &b,
    )
    .await;
    let dt = t0.elapsed();
    check(
        "network-idle",
        w.get("isError").is_none() && dt >= std::time::Duration::from_millis(250),
        &format!("{} elapsed={dt:?}", truncate(&w.to_string(), 120)),
    );
    let nflag = content_text(
        &crate::tools::call(
            "evaluate",
            &serde_json::json!({"expression": "window.__gladiusNet"}),
            &b,
        )
        .await,
    );
    check("network-idle-fetch", nflag.contains("done"), &nflag);

    let _ = crate::tools::call(
        "evaluate",
        &serde_json::json!({"expression": format!("fetch('http://127.0.0.1:{port}/hang',{{cache:'no-store'}}).catch(()=>{{}}); 'held'")}),
        &b,
    )
    .await;
    let t1 = std::time::Instant::now();
    let w2 = crate::tools::call(
        "wait_for",
        &serde_json::json!({"networkIdle": true, "idleMs": 300, "ms": 800}),
        &b,
    )
    .await;
    let dt2 = t1.elapsed();
    let w2t = w2.to_string();
    check(
        "network-idle-timeout",
        w2.get("isError").is_some()
            && w2t.contains("timeout")
            && dt2 >= std::time::Duration::from_millis(600)
            && dt2 < std::time::Duration::from_secs(8),
        &format!("{} elapsed={dt2:?}", truncate(&w2t, 120)),
    );
    srv.abort();

    let fixture = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/layout.html"
    ));
    if !fixture.is_file() {
        println!(
            "SELFTEST setup: FAIL layout fixture missing: {}",
            fixture.display()
        );
        return 1;
    }
    let lurl = format!("file:///{}", fixture.to_string_lossy().replace('\\', "/"));
    let nav2 = crate::tools::call("navigate", &serde_json::json!({"url": lurl}), &b).await;
    check(
        "layout-navigate",
        nav2.get("isError").is_none(),
        &truncate(&nav2.to_string(), 120),
    );

    let d1 = crate::tools::call(
        "screenshot",
        &serde_json::json!({"deterministic": true}),
        &b,
    )
    .await;
    let d2 = crate::tools::call(
        "screenshot",
        &serde_json::json!({"deterministic": true}),
        &b,
    )
    .await;
    let m1 = sc_of(&d1);
    let m2 = sc_of(&d2);
    let c1 = m1.get("checksum").and_then(|v| v.as_str()).unwrap_or("");
    let c2 = m2.get("checksum").and_then(|v| v.as_str()).unwrap_or("");
    check(
        "deterministic-checksum",
        c1.len() == 16 && c1 == c2,
        &format!("{c1} vs {c2}"),
    );
    let b1 = m1.get("bytes").and_then(|v| v.as_i64()).unwrap_or(0);
    let b2 = m2.get("bytes").and_then(|v| v.as_i64()).unwrap_or(0);
    check(
        "deterministic-bytes",
        b1 > 1000 && b1 == b2,
        &format!("{b1} vs {b2}"),
    );
    let vw = m1
        .pointer("/viewport/width")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let dsf = m1
        .get("deviceScaleFactor")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let durl = m1.get("url").and_then(|v| v.as_str()).unwrap_or("");
    check(
        "deterministic-meta",
        vw > 100 && dsf == 1.0 && durl.contains("layout.html"),
        &format!("viewport={vw} dsf={dsf} url={durl}"),
    );

    let pre = crate::tools::call(
        "evaluate",
        &serde_json::json!({"expression": "[window.innerWidth, window.innerHeight, \
            matchMedia('(prefers-reduced-motion: reduce)').matches]"}),
        &b,
    )
    .await;
    let pv = sc_of(&pre)
        .get("value")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let pre_w = pv.get(0).and_then(|v| v.as_i64()).unwrap_or(-1);
    let pre_h = pv.get(1).and_then(|v| v.as_i64()).unwrap_or(-1);
    let pre_reduce = pv.get(2).and_then(|v| v.as_bool());
    let cap_a = serde_json::json!({"deterministic": true, "width": 640, "height": 480});
    let cap_b = serde_json::json!({"deterministic": true, "width": 720, "height": 540});
    let cap_c = serde_json::json!({"deterministic": true, "width": 900, "height": 700});
    let (q1, q2, q3) = tokio::join!(
        crate::tools::call("screenshot", &cap_a, &b),
        crate::tools::call("screenshot", &cap_b, &b),
        crate::tools::call("screenshot", &cap_c, &b),
    );
    let mut conc_ok = true;
    let mut conc_detail = String::new();
    for (r, want) in [(&q1, (640, 480)), (&q2, (720, 540)), (&q3, (900, 700))] {
        let sc = sc_of(r);
        let w = sc.pointer("/viewport/width").and_then(|v| v.as_i64());
        let h = sc.pointer("/viewport/height").and_then(|v| v.as_i64());
        conc_ok &= r.get("isError").is_none() && w == Some(want.0) && h == Some(want.1);
        conc_detail.push_str(&format!("{w:?}x{h:?} "));
    }
    let restored = crate::tools::call(
        "evaluate",
        &serde_json::json!({"expression": "[window.innerWidth, window.innerHeight, \
            document.getElementById('__gladius_deterministic') === null, \
            matchMedia('(prefers-reduced-motion: reduce)').matches]"}),
        &b,
    )
    .await;
    let rv = sc_of(&restored)
        .get("value")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let rn = |i: usize| rv.get(i).cloned().unwrap_or(serde_json::Value::Null);
    let state_ok = rn(0).as_i64() == Some(pre_w)
        && rn(1).as_i64() == Some(pre_h)
        && rn(2).as_bool() == Some(true)
        && rn(3).as_bool() == pre_reduce;
    check(
        "concurrent-captures-serialized",
        conc_ok && state_ok,
        &format!("each={conc_detail} restored={rv} (pre-capture baseline reduce={pre_reduce:?})"),
    );

    let probe = serde_json::json!({
        "selector": "#probe",
        "checks": {
            "box": {"x": 40, "y": 40, "w": 140, "h": 60, "tolerance": 0.5},
            "stableFrames": 2, "hitTarget": true, "inViewport": true, "noOverflow": true,
            "computed": {"display": "block", "position": "absolute"}
        }
    });
    let a1 = crate::tools::call("assert_layout", &probe, &b).await;
    let a1sc = sc_of(&a1);
    check(
        "assert-layout-pass",
        a1.get("isError").is_none() && a1sc.get("pass").and_then(|v| v.as_bool()) == Some(true),
        &truncate(&a1.to_string(), 200),
    );
    let rect = content_text(
        &crate::tools::call(
            "evaluate",
            &serde_json::json!({"expression": "(() => { const r = document.querySelector('#probe').getBoundingClientRect(); return [r.x, r.y, r.width, r.height]; })()"}),
            &b,
        )
        .await,
    );
    let rv: serde_json::Value = serde_json::from_str(&rect)
        .ok()
        .and_then(|v: serde_json::Value| v.get("value").cloned())
        .unwrap_or(serde_json::Value::Null);
    let rn = |i: usize| rv.get(i).and_then(|v| v.as_f64()).unwrap_or(-1.0);
    let measured = a1sc
        .pointer("/targets/0/box")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let mn = |k: &str| measured.get(k).and_then(|v| v.as_f64()).unwrap_or(-9999.0);
    check(
        "layout-box-convention",
        (mn("x") - rn(0)).abs() < 0.01
            && (mn("y") - rn(1)).abs() < 0.01
            && (mn("w") - rn(2)).abs() < 0.01
            && (mn("h") - rn(3)).abs() < 0.01,
        &format!(
            "boxmodel={measured} js=({},{},{},{})",
            rn(0),
            rn(1),
            rn(2),
            rn(3)
        ),
    );

    let snap_l = content_text(&crate::tools::call("snapshot", &serde_json::json!({}), &b).await);
    let probe_ref = snap_l
        .lines()
        .find(|l| l.contains("ACT_MARKER") && l.contains("[@"))
        .and_then(|l| {
            let i = l.find("[@")? + 1;
            let j = l[i..].find(']')?;
            Some(l[i..i + j].to_string())
        })
        .unwrap_or_default();
    check("assert-ref-found", probe_ref.starts_with("@e"), &probe_ref);
    if !probe_ref.is_empty() {
        let ar = crate::tools::call(
            "assert_layout",
            &serde_json::json!({"ref": probe_ref,
                "checks": {"box": {"x": 300, "y": 280, "w": 80, "h": 30, "tolerance": 0.5}}}),
            &b,
        )
        .await;
        check(
            "assert-layout-by-ref",
            sc_of(&ar).get("pass").and_then(|v| v.as_bool()) == Some(true),
            &truncate(&ar.to_string(), 200),
        );
    }

    let _ = crate::tools::call(
        "evaluate",
        &serde_json::json!({"expression": "document.getElementById('probe').style.left = '43px'; 'shifted'"}),
        &b,
    )
    .await;
    let a2 = crate::tools::call("assert_layout", &probe, &b).await;
    let a2sc = sc_of(&a2);
    let box_check = find_check(&a2sc, "box");
    let delta = box_check
        .and_then(|c| c.get("delta"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    check(
        "assert-layout-3px-fail",
        a2sc.get("pass").and_then(|v| v.as_bool()) == Some(false) && (delta - 3.0).abs() < 0.001,
        &format!("delta={delta} {}", truncate(&a2.to_string(), 160)),
    );
    let _ = crate::tools::call(
        "evaluate",
        &serde_json::json!({"expression": "document.getElementById('probe').style.left = '40px'; 'restored'"}),
        &b,
    )
    .await;
    let a3 = crate::tools::call("assert_layout", &probe, &b).await;
    check(
        "assert-layout-restored",
        sc_of(&a3).get("pass").and_then(|v| v.as_bool()) == Some(true),
        &truncate(&a3.to_string(), 160),
    );

    let of = crate::tools::call(
        "assert_layout",
        &serde_json::json!({"selector": "#scroll", "checks": {"noOverflow": true}}),
        &b,
    )
    .await;
    let ofsc = sc_of(&of);
    let ofdelta = find_check(&ofsc, "noOverflow")
        .and_then(|c| c.get("delta"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    check(
        "assert-nooverflow-fail",
        ofsc.get("pass").and_then(|v| v.as_bool()) == Some(false)
            && (ofdelta - 280.0).abs() < 0.001,
        &format!("delta={ofdelta} {}", truncate(&of.to_string(), 160)),
    );

    let hit = crate::tools::call(
        "assert_layout",
        &serde_json::json!({"selector": "#under", "checks": {"hitTarget": true}}),
        &b,
    )
    .await;
    check(
        "assert-hit-occluded",
        sc_of(&hit).get("pass").and_then(|v| v.as_bool()) == Some(false),
        &truncate(&hit.to_string(), 160),
    );

    let shot_path = dir.path().join("assert-fail.png");
    let miss = crate::tools::call(
        "assert_layout",
        &serde_json::json!({"selector": "#no-such-element", "screenshotOnFail": true,
                            "screenshotPath": shot_path.to_string_lossy()}),
        &b,
    )
    .await;
    let miss_sc = sc_of(&miss);
    let shot_bytes = std::fs::metadata(&shot_path).map(|m| m.len()).unwrap_or(0);
    check(
        "assert-missing-fails",
        miss.get("isError").is_none()
            && miss_sc.get("pass").and_then(|v| v.as_bool()) == Some(false)
            && miss_sc.pointer("/checks/0/check").and_then(|v| v.as_str()) == Some("exists")
            && shot_bytes > 1000,
        &format!("file={shot_bytes} {}", truncate(&miss.to_string(), 140)),
    );

    let lay = crate::tools::call(
        "layout",
        &serde_json::json!({"selector": ["#under", "#over", "#probe"]}),
        &b,
    )
    .await;
    let lsc = sc_of(&lay);
    let nel = lsc
        .get("elements")
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    let nov = lsc
        .get("overlaps")
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    let has_z = lsc.pointer("/elements/0/zOrder/zIndex").is_some();
    check(
        "layout-overlaps",
        nel == 3 && nov >= 1 && has_z,
        &format!("elements={nel} overlaps={nov} zHint={has_z}"),
    );

    let curl = format!(
        "file:///{}",
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/layout.html")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let race = match McpChild::spawn(&[
        ("GLADIUS_TEST_ENTRY_MS", "300"),
        ("GLADIUS_TEST_ABORT_HOLD_MS", "1500"),
        ("GLADIUS_TEST_ABORT_SKIP", "1"),
        ("GLADIUS_TEST_CRITICAL_DELAY_MS", "3000"),
    ]) {
        Ok(mut srv) => {
            let mut run = || -> Result<String, String> {
                srv.request(
                    "initialize",
                    serde_json::json!({"protocolVersion": "2025-06-18"}),
                )?;
                srv.call("navigate", serde_json::json!({"url": curl.clone()}))?;
                srv.call(
                    "evaluate",
                    serde_json::json!({"expression": "window.devicePixelRatio"}),
                )?;
                srv.send_tool(
                    10,
                    "screenshot",
                    serde_json::json!({"deterministic": true, "width": 900, "height": 700}),
                )?;
                std::thread::sleep(std::time::Duration::from_millis(100));
                srv.notify(
                    "notifications/cancelled",
                    serde_json::json!({"requestId": 10}),
                )?;
                let mut unexpected = Vec::new();
                let end = std::time::Instant::now() + std::time::Duration::from_millis(500);
                while std::time::Instant::now() < end {
                    match srv
                        .rx
                        .recv_timeout(end.saturating_duration_since(std::time::Instant::now()))
                    {
                        Ok(line) => unexpected.push(line),
                        Err(_) => break,
                    }
                }
                if !unexpected.is_empty() {
                    return Err(format!(
                        "cancel notification produced a response: {unexpected:?}"
                    ));
                }
                std::thread::sleep(std::time::Duration::from_millis(2000));
                srv.send_tool(
                    20,
                    "wait_for",
                    serde_json::json!({"expression": "document.getElementById('__gladius_deterministic') === null && window.innerWidth === 800", "ms": 1500}),
                )?;
                let w = srv.wait_id(20)?;
                if w.pointer("/result/isError").is_some() {
                    return Err(format!("cancelled capture entered the section: {w}"));
                }
                Ok("entry-window cancel was silent and never mutated".to_string())
            };
            run()
        }
        Err(e) => Err(e),
    };
    match race {
        Ok(detail) => check("cancel-entry-window", true, &detail),
        Err(detail) => check("cancel-entry-window", false, &detail),
    }

    let motion_probe = crate::tools::call(
        "evaluate",
        &serde_json::json!({"expression": "matchMedia('(prefers-reduced-motion: reduce)').matches"}),
        &b,
    )
    .await;
    let reduce_baseline = sc_of(&motion_probe)
        .get("value")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    std::env::set_var("GLADIUS_TEST_DROP_MEDIA_CLEAR", "1");
    let dropped_clear = crate::tools::call(
        "screenshot",
        &serde_json::json!({"deterministic": true}),
        &b,
    )
    .await;
    std::env::remove_var("GLADIUS_TEST_DROP_MEDIA_CLEAR");
    let after_drop = crate::tools::call(
        "evaluate",
        &serde_json::json!({"expression": "[window.innerWidth, document.getElementById('__gladius_deterministic') === null, matchMedia('(prefers-reduced-motion: reduce)').matches]"}),
        &b,
    )
    .await;
    let ad = sc_of(&after_drop)
        .get("value")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let emulated = sc_of(&dropped_clear)
        .get("reducedMotionEmulated")
        .and_then(|v| v.as_bool());
    check(
        "restore-confirmed-from-page",
        dropped_clear.get("isError").is_none()
            && ad.get(1).and_then(|v| v.as_bool()) == Some(true)
            && ad.get(2).and_then(|v| v.as_bool()) == Some(reduce_baseline)
            && emulated.is_some(),
        &format!(
            "state after a dropped clear: {ad} (baseline reduce={reduce_baseline}, \
             reducedMotionEmulated={emulated:?})"
        ),
    );

    let back = crate::tools::call("navigate", &serde_json::json!({"url": url}), &b).await;
    check(
        "background-navigate",
        back.get("isError").is_none(),
        &truncate(&back.to_string(), 120),
    );
    let _ = crate::tools::call(
        "evaluate",
        &serde_json::json!({"expression": "window.__gladiusTicks = 0; setInterval(function () { window.__gladiusTicks++; }, 50); 'armed'"}),
        &b,
    )
    .await;
    let fg = crate::tools::call("screenshot", &serde_json::json!({"inline": true}), &b).await;
    let fg_meta = sc_of(&fg);
    let fg_b64 = content_image(&fg);
    let _ = b.tabs_new(Some("about:blank")).await;
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    let bg_sid = background_session(&b, "selftest.html").await;
    let mut bg_same = false;
    let mut bg_detail = String::from("no background session");
    if let Some(sid) = &bg_sid {
        let tick_n = b
            .eval_in_session(sid, "window.__gladiusTicks")
            .await
            .ok()
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let shot = b
            .cdp_raw(
                "Page.captureScreenshot",
                serde_json::json!({"format": "png", "fromSurface": true}),
                Some(sid.clone()),
            )
            .await;
        use base64::Engine as _;
        let bg_b64 = shot
            .ok()
            .and_then(|v| {
                v.get("data")
                    .and_then(|d| d.as_str())
                    .map(|d| d.to_string())
            })
            .unwrap_or_default();
        let bg_bytes = base64::engine::general_purpose::STANDARD
            .decode(bg_b64.as_bytes())
            .unwrap_or_default();
        let fg_bytes = base64::engine::general_purpose::STANDARD
            .decode(fg_b64.as_bytes())
            .unwrap_or_default();
        let bg_dims = png_dims(&bg_bytes);
        let fg_dims = png_dims(&fg_bytes);
        bg_same = !bg_bytes.is_empty() && bg_bytes == fg_bytes;
        bg_detail = format!(
            "ticks={tick_n} bgBytes={} fgBytes={} bgDims={bg_dims:?} fgDims={fg_dims:?}",
            bg_bytes.len(),
            fg_bytes.len()
        );
        check(
            "background-timers",
            tick_n >= 10,
            &format!("ticks in 1.2s = {tick_n} (throttled would be ~0-1)"),
        );
        check(
            "background-renders",
            bg_dims.is_some() && bg_dims == fg_dims && bg_bytes.len() > 1000,
            &bg_detail,
        );
        check(
            "background-identical-pixels",
            bg_same,
            &format!(
                "foreground {} bytes vs background, dims={fg_dims:?}",
                fg_meta.get("bytes").and_then(|v| v.as_i64()).unwrap_or(0)
            ),
        );
    } else {
        check("background-renders", false, &bg_detail);
        check("background-identical-pixels", bg_same, &bg_detail);
    }
    let _ = b.tabs_close(1).await;

    {
        let sp = dir.path().join("shadow-closed.html");
        match std::fs::write(&sp, SHADOW_CLOSED_HTML) {
            Ok(()) => {
                let surl = format!("file:///{}", sp.to_string_lossy().replace('\\', "/"));
                let nav =
                    crate::tools::call("navigate", &serde_json::json!({"url": surl}), &b).await;
                let sel =
                    crate::tools::call("click", &serde_json::json!({"element": "#inner"}), &b)
                        .await;
                let sel_code = sel
                    .get("structuredContent")
                    .and_then(|s| s.get("code"))
                    .and_then(|c| c.as_str())
                    .unwrap_or("");
                check(
                    "shadow-closed-typed",
                    nav.get("isError").is_none() && sel_code == "shadow_closed",
                    &format!("selector answer code={sel_code:?}"),
                );
                let snap =
                    content_text(&crate::tools::call("snapshot", &serde_json::json!({}), &b).await);
                let reference = snap
                    .lines()
                    .find(|l| l.contains("CLOSED_INNER_OK"))
                    .and_then(|line| line.find('@').map(|i| (line, i)))
                    .map(|(line, i)| {
                        let rest = &line[i + 1..];
                        let end = rest
                            .find(|c: char| !c.is_ascii_alphanumeric())
                            .unwrap_or(rest.len());
                        rest[..end].to_string()
                    });
                match reference {
                    Some(r) => {
                        let by_ref = crate::tools::call(
                            "click",
                            &serde_json::json!({"element": format!("@{r}")}),
                            &b,
                        )
                        .await;
                        if by_ref.get("isError").is_none() {
                            let n = crate::tools::call(
                                "evaluate",
                                &serde_json::json!({"expression": "window.__closedClicks"}),
                                &b,
                            )
                            .await;
                            let clicked = content_text(&n).contains('1');
                            check(
                                "shadow-closed-ref",
                                clicked,
                                &format!("@{r} CLICKS the closed-root button (clicks={clicked})"),
                            );
                        } else {
                            let code = by_ref
                                .get("structuredContent")
                                .and_then(|s| s.get("code"))
                                .and_then(|c| c.as_str())
                                .unwrap_or("");
                            check(
                                "shadow-closed-ref",
                                code == "shadow_closed",
                                &format!("@{r} is typed {code:?} (engine proves it unreachable)"),
                            );
                        }
                    }
                    None => check(
                        "shadow-closed-ref",
                        false,
                        "the AX tree carries no CLOSED_INNER_OK node",
                    ),
                }
            }
            Err(e) => {
                check("shadow-closed-typed", false, &format!("write fixture: {e}"));
                check("shadow-closed-ref", false, &format!("write fixture: {e}"));
            }
        }
    }

    let closed = crate::tools::call("close", &serde_json::json!({}), &b).await;
    check(
        "close",
        closed.get("isError").is_none(),
        &closed.to_string(),
    );

    if failures == 0 {
        println!("SELFTEST: ALL PASS");
        0
    } else {
        println!("SELFTEST: {failures} FAILURES");
        1
    }
}

fn content_text(v: &serde_json::Value) -> String {
    v.get("content")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("text"))
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string()
}

/// The PNG base64 of the first `image` content block (screenshot replies).
fn content_image(v: &serde_json::Value) -> String {
    v.get("content")
        .and_then(|c| c.as_array())
        .and_then(|a| a.first())
        .and_then(|b| b.get("data"))
        .and_then(|d| d.as_str())
        .unwrap_or("")
        .to_string()
}

/// Minimal MCP server child used by the selftest checks that need the real
/// dispatch path (registry, cancellation, exec lock). Synchronous on purpose:
/// the selftest runtime is current-thread and nothing else is in flight.
struct McpChild {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    rx: std::sync::mpsc::Receiver<String>,
    next_id: i64,
}

impl McpChild {
    fn spawn(env_extra: &[(&str, &str)]) -> Result<Self, String> {
        use std::process::{Command, Stdio};
        let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
        let mut cmd = Command::new(exe);
        cmd.arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (k, v) in env_extra {
            cmd.env(k, v);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("spawn selftest child: {e}"))?;
        let stdin = child.stdin.take().ok_or("child stdin")?;
        let stdout = child.stdout.take().ok_or("child stdout")?;
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            let mut r = std::io::BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                match std::io::BufRead::read_line(&mut r, &mut line) {
                    Ok(0) => break,
                    Ok(_) => {
                        if tx.send(line.trim_end().to_string()).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(McpChild {
            child,
            stdin,
            rx,
            next_id: 1,
        })
    }

    fn send(&mut self, v: &serde_json::Value) -> Result<(), String> {
        use std::io::Write as _;
        writeln!(self.stdin, "{v}").map_err(|e| format!("write child stdin: {e}"))?;
        self.stdin
            .flush()
            .map_err(|e| format!("flush child stdin: {e}"))
    }

    fn notify(&mut self, method: &str, params: serde_json::Value) -> Result<(), String> {
        self.send(&serde_json::json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    fn send_tool(&mut self, id: i64, name: &str, args: serde_json::Value) -> Result<(), String> {
        self.send(
            &serde_json::json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": name, "arguments": args}}),
        )
    }

    fn wait_id(&mut self, id: i64) -> Result<serde_json::Value, String> {
        let line = self
            .rx
            .recv_timeout(std::time::Duration::from_secs(120))
            .map_err(|e| format!("child reply for {id}: {e}"))?;
        let v: serde_json::Value =
            serde_json::from_str(&line).map_err(|e| format!("child json: {e}"))?;
        if v.get("id").and_then(|i| i.as_i64()) == Some(id) {
            return Ok(v);
        }
        Err(format!(
            "unexpected child frame while waiting for {id}: {v}"
        ))
    }

    fn request(
        &mut self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(
            &serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        )?;
        self.wait_id(id)
    }

    fn call(&mut self, name: &str, args: serde_json::Value) -> Result<serde_json::Value, String> {
        self.request(
            "tools/call",
            serde_json::json!({"name": name, "arguments": args}),
        )
    }
}

impl Drop for McpChild {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Page targets currently open (the scratch diff tab would be one more).
async fn page_targets(b: &Browser) -> i64 {
    b.cdp_raw("Target.getTargets", serde_json::json!({}), None)
        .await
        .ok()
        .and_then(|v| {
            v.get("targetInfos").and_then(|t| t.as_array()).map(|a| {
                a.iter()
                    .filter(|t| t.get("type").and_then(|x| x.as_str()) == Some("page"))
                    .count() as i64
            })
        })
        .unwrap_or(-1)
}

fn sc_of(v: &serde_json::Value) -> serde_json::Value {
    v.get("structuredContent")
        .cloned()
        .unwrap_or(serde_json::Value::Null)
}

/// First per-check record with this check name.
fn find_check<'a>(sc: &'a serde_json::Value, name: &str) -> Option<&'a serde_json::Value> {
    sc.get("checks")?
        .as_array()?
        .iter()
        .find(|c| c.get("check").and_then(|v| v.as_str()) == Some(name))
}

/// PNG IHDR dimensions (bytes 16..24). Dependency free: the signature and
/// the header are all this needs, and it proves a capture is a real frame of
/// the expected size rather than an empty payload.
fn png_dims(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if bytes.len() < 24 || bytes[0..8] != SIG || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some((w, h))
}

/// Attach to the page target whose URL contains `needle` and return its
/// session id (used to drive a NON-active, backgrounded page directly).
async fn background_session(b: &Browser, needle: &str) -> Option<String> {
    let targets = b
        .cdp_raw("Target.getTargets", serde_json::json!({}), None)
        .await
        .ok()?;
    let infos = targets.get("targetInfos")?.as_array()?;
    let tid = infos
        .iter()
        .find(|t| {
            t.get("type").and_then(|v| v.as_str()) == Some("page")
                && t.get("url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .contains(needle)
        })?
        .get("targetId")?
        .as_str()?
        .to_string();
    let attached = b
        .cdp_raw(
            "Target.attachToTarget",
            serde_json::json!({"targetId": tid, "flatten": true}),
            None,
        )
        .await
        .ok()?;
    Some(attached.get("sessionId")?.as_str()?.to_string())
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        s.chars().take(n).collect()
    } else {
        s.to_string()
    }
}

/// Loopback HTTP traffic source for the network-idle selftest (local only).
/// `/fast` answers at once; `/hang` holds the response open past every
/// test budget so the wait must take its timeout path. Returns the port
/// and the accept-loop handle (aborted by the caller when done).
async fn loopback_server() -> (u16, tokio::task::JoinHandle<()>) {
    let ln = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback bind");
    let port = ln.local_addr().expect("loopback addr").port();
    let h = tokio::spawn(async move {
        loop {
            let (mut s, _) = match ln.accept().await {
                Ok(x) => x,
                Err(_) => break,
            };
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let mut buf = vec![0u8; 4096];
                let mut req = Vec::new();
                loop {
                    match s.read(&mut buf).await {
                        Ok(0) => return,
                        Ok(n) => {
                            req.extend_from_slice(&buf[..n]);
                            if req.windows(4).any(|w| w == b"\r\n\r\n") || req.len() > 8192 {
                                break;
                            }
                        }
                        Err(_) => return,
                    }
                }
                let hang = String::from_utf8_lossy(&req).contains("/hang");
                if hang {
                    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                }
                let body = "ok";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\nContent-Type: text/plain\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = s.write_all(resp.as_bytes()).await;
            });
        }
    });
    (port, h)
}

/// Closed-shadow-root fixture for the S2.5 selftest checks: a `mode:"closed"`
/// root, which no selector can pierce, holding one button whose click count
/// the page exposes. The answer (typed, or reachable by `@eN`) is whatever the
/// pinned engine does and is reported by the check, never assumed.
pub const SHADOW_CLOSED_HTML: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>closed shadow</title></head>
<body style="margin:8px;font:16px monospace">
<p>GLADIUS_CLOSED_SHADOW_FIXTURE</p>
<div id="host"></div>
<script>
  var host = document.getElementById('host');
  var root = host.attachShadow({ mode: 'closed' });
  root.innerHTML = '<button id="inner" style="width:120px;height:40px">CLOSED_INNER_OK</button>';
  root.getElementById('inner').addEventListener('click', function () {
    window.__closedClicks = (window.__closedClicks || 0) + 1;
  });
</script>
</body></html>
"#;

pub const FIXTURE_HTML: &str = r#"<!doctype html>
<html>
<head><title>Gladius Fixture</title></head>
<body>
<h1 id="marker">GLADIUS_MARKER_hello-12345</h1>
<button id="toggle" onclick="this.textContent='TOGGLED_OK'">CLICK_ME</button>
<input type="file" id="file" multiple>
<script>
window.__gladiusValue = 42;
window.__gladiusNetLoad = 'pending';
fetch(window.location.href, {cache: 'no-store'})
  .then(function() { window.__gladiusNetLoad = 'resolved'; })
  .catch(function() { window.__gladiusNetLoad = 'rejected'; });
</script>
</body>
</html>
"#;
