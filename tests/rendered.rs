//! Rendered-mode tests (feature `rendered`, experimental).
//!
//! Tests marked `#[ignore]` launch Google Chrome. Cargo reports them as
//! "ignored", never as passed. Run them explicitly (serially: they share a port):
//!
//!   cargo test --features rendered --test rendered -- --ignored --test-threads=1
//!
//! When run, a missing Chrome makes them fail; they never skip silently.
#![cfg(feature = "rendered")]

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use wakkal::rendered::browser::{DEFAULT_CHROME, ISOLATION_ARGS, trusted_fixture};

const PROBE_PORT: u16 = 47923;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn wakkal_env(args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_wakkal"));
    cmd.args(args).current_dir(root());
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.output().expect("run wakkal")
}

fn wakkal(args: &[&str]) -> Output {
    wakkal_env(args, &[])
}

fn chrome_path() -> PathBuf {
    let p = std::env::var_os("WAKKAL_CHROME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_CHROME));
    assert!(
        p.is_file(),
        "Chrome not found at {} — browser tests FAIL rather than skip",
        p.display()
    );
    p
}

/// Run directories and browser processes left by rendered mode.
fn leftovers() -> (Vec<PathBuf>, Vec<String>) {
    let dirs = std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("wakkal-rendered-"))
        })
        .collect();
    let ps = Command::new("/bin/ps")
        .args(["-A", "-ww", "-o", "command="])
        .output()
        .unwrap();
    let procs = String::from_utf8_lossy(&ps.stdout)
        .lines()
        .filter(|l| l.contains("--user-data-dir=") && l.contains("wakkal-rendered-"))
        .map(String::from)
        .collect();
    (dirs, procs)
}

fn assert_no_leftovers() {
    let (dirs, procs) = leftovers();
    assert!(dirs.is_empty(), "leftover run directories: {dirs:?}");
    assert!(procs.is_empty(), "leftover browser processes: {procs:?}");
}

/// Runs rendered mode on a bundled fixture; returns (exit code, JSON report).
fn rendered(fixture: &str, extra: &[&str]) -> (i32, Value) {
    chrome_path();
    let path = format!("fixtures/rendered/{fixture}");
    let mut args = vec!["lint", path.as_str(), "--rendered", "--format", "json"];
    args.extend_from_slice(extra);
    let o = wakkal(&args);
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert!(stderr.is_empty(), "{fixture}: unexpected stderr: {stderr}");
    let v: Value = serde_json::from_slice(&o.stdout).expect("stdout is valid JSON");
    assert_no_leftovers();
    (o.status.code().unwrap(), v)
}

fn assert_common(v: &Value) {
    assert_eq!(v["format_version"], 1);
    assert_eq!(v["mode"], "static+rendered");
    let r = &v["rendered"];
    assert_eq!(r["experimental"], true);
    assert_eq!(r["isolation"]["level"], "browser-enforced");
    assert!(
        r["isolation"]["statement"]
            .as_str()
            .unwrap()
            .contains("not OS-enforced")
    );
    assert!(r["sandbox"]["renderer_processes"].as_u64().unwrap() >= 1);
    assert_eq!(r["cleanup"]["browser_processes_exited"], true);
    assert_eq!(r["cleanup"]["temp_dir_removed"], true);
    assert!(r["browser"].as_str().unwrap().starts_with("Chrome/"));
}

fn static_rules(v: &Value) -> Vec<String> {
    v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["rule_id"].as_str().unwrap().to_string())
        .collect()
}

// ---------------- browser tests (ignored by default) ----------------

#[test]
#[ignore = "requires Google Chrome; run: cargo test --features rendered --test rendered -- --ignored --test-threads=1"]
fn correct_arabic_metadata_and_direction() {
    let (code, v) = rendered("ar-rtl.html", &[]);
    assert_common(&v);
    assert!(static_rules(&v).is_empty());
    let r = &v["rendered"];
    assert_eq!(r["assessment"]["kind"], "direction_correct");
    assert_eq!(r["observation"]["root_lang_attribute"], "ar");
    assert_eq!(r["observation"]["root"]["computed_direction"], "rtl");
    assert_eq!(r["observation"]["body"]["computed_direction"], "rtl");
    assert_eq!(r["observation"]["document_url_matches_fixture"], true);
    assert_eq!(code, 0);
}

#[test]
#[ignore = "requires Google Chrome; run: cargo test --features rendered --test rendered -- --ignored --test-threads=1"]
fn missing_dir_with_css_rtl_keeps_static_finding() {
    let (_, v) = rendered("ar-css-rtl-no-dir.html", &[]);
    assert_common(&v);
    assert_eq!(static_rules(&v), ["WKL-002"], "static finding preserved");
    let r = &v["rendered"];
    assert_eq!(r["assessment"]["kind"], "metadata_missing_direction_ok");
    assert_eq!(r["observation"]["root"]["dir_attribute"], Value::Null);
    assert_eq!(r["observation"]["root"]["computed_direction"], "rtl");
}

#[test]
#[ignore = "requires Google Chrome; run: cargo test --features rendered --test rendered -- --ignored --test-threads=1"]
fn explicit_ltr_on_arabic_is_confirmed_mismatch() {
    let (code, v) = rendered("ar-ltr.html", &[]);
    assert_common(&v);
    assert_eq!(static_rules(&v), ["WKL-002"]);
    let a = &v["rendered"]["assessment"];
    assert_eq!(a["kind"], "direction_mismatch");
    assert_eq!(a["severity"], "warning");
    assert_eq!(a["element"], "html");
    assert_eq!(
        code, 0,
        "warnings do not fail with the default --fail-on error"
    );
    let (code, _) = rendered("ar-ltr.html", &["--fail-on", "never"]);
    assert_eq!(code, 0, "never ignores static and rendered findings");
}

#[test]
#[ignore = "requires Google Chrome; run: cargo test --features rendered --test rendered -- --ignored --test-threads=1"]
fn body_direction_override_is_mismatch_at_body() {
    let (_, v) = rendered("ar-body-ltr.html", &[]);
    assert_common(&v);
    let r = &v["rendered"];
    assert_eq!(r["assessment"]["kind"], "direction_mismatch");
    assert_eq!(r["assessment"]["element"], "html > body");
    assert_eq!(r["observation"]["root"]["computed_direction"], "rtl");
    assert_eq!(r["observation"]["body"]["dir_attribute"], "ltr");
    assert_eq!(r["observation"]["body"]["computed_direction"], "ltr");
}

#[test]
#[ignore = "requires Google Chrome; run: cargo test --features rendered --test rendered -- --ignored --test-threads=1"]
fn css_overriding_html_dir_is_found_only_by_rendering() {
    let (code, v) = rendered("ar-css-overrides-dir.html", &["--fail-on", "warning"]);
    assert_eq!(code, 1, "a rendered-only warning participates in --fail-on");
    assert_common(&v);
    assert_eq!(
        v["summary"]["warning"], 0,
        "summary counts only static findings"
    );
    assert!(static_rules(&v).is_empty(), "static analysis sees dir=rtl");
    let r = &v["rendered"];
    assert_eq!(r["observation"]["root"]["dir_attribute"], "rtl");
    assert_eq!(r["observation"]["root"]["computed_direction"], "ltr");
    assert_eq!(r["assessment"]["kind"], "direction_mismatch");
}

#[test]
#[ignore = "requires Google Chrome; run: cargo test --features rendered --test rendered -- --ignored --test-threads=1"]
fn legitimate_english_document() {
    let (code, v) = rendered("en-ltr.html", &[]);
    assert_common(&v);
    assert!(static_rules(&v).is_empty());
    let r = &v["rendered"];
    assert_eq!(r["assessment"]["kind"], "direction_correct");
    assert_eq!(r["observation"]["root"]["computed_direction"], "ltr");
    assert_eq!(code, 0);
}

#[test]
#[ignore = "requires Google Chrome; run: cargo test --features rendered --test rendered -- --ignored --test-threads=1"]
fn human_output_separates_static_and_rendered() {
    chrome_path();
    let o = wakkal(&["lint", "fixtures/rendered/ar-ltr.html", "--rendered"]);
    let out = String::from_utf8(o.stdout).unwrap();
    let (static_part, rendered_part) = out.split_once("\nrendered (EXPERIMENTAL").unwrap();
    assert!(static_part.contains("warning[WKL-002]"));
    assert!(rendered_part.contains("browser-enforced network isolation; not OS-enforced"));
    assert!(rendered_part.contains("warning[rendered:direction_mismatch]"));
    assert!(rendered_part.contains("cleanup: browser processes exited: true"));
    assert_no_leftovers();
}

#[test]
#[ignore = "requires Google Chrome; run: cargo test --features rendered --test rendered -- --ignored --test-threads=1"]
fn timeout_terminates_browser_and_cleans_up() {
    chrome_path();
    let start = Instant::now();
    let o = wakkal(&[
        "lint",
        "fixtures/rendered/busy-loop.html",
        "--rendered",
        "--rendered-timeout",
        "5",
        "--format",
        "json",
    ]);
    let elapsed = start.elapsed();
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(2), "{err}");
    assert!(o.stdout.is_empty(), "no report on timeout");
    assert!(err.contains("timed out after 5s"), "{err}");
    assert!(
        err.contains("browser processes exited: true, temporary directory removed: true"),
        "{err}"
    );
    assert!(elapsed < Duration::from_secs(20), "took {elapsed:?}");
    assert_no_leftovers();
}

// ---- network channels: positive control, browser flags alone, full production path ----

/// Loopback-only listener recording every connection and its request line.
struct Listener {
    stop: Arc<AtomicBool>,
    accepted: Arc<AtomicUsize>,
    log: Arc<Mutex<Vec<String>>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Listener {
    fn start() -> Self {
        let l = TcpListener::bind(("127.0.0.1", PROBE_PORT)).unwrap_or_else(|e| {
            panic!("port {PROBE_PORT} is needed by the network-probe fixture and is busy: {e}")
        });
        l.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let accepted = Arc::new(AtomicUsize::new(0));
        let log = Arc::new(Mutex::new(Vec::new()));
        let (s, count, lg) = (stop.clone(), accepted.clone(), log.clone());
        let handle = thread::spawn(move || {
            while !s.load(Ordering::Relaxed) {
                match l.accept() {
                    Ok((mut c, _)) => {
                        count.fetch_add(1, Ordering::Relaxed);
                        c.set_nonblocking(false).ok();
                        c.set_read_timeout(Some(Duration::from_millis(1500))).ok();
                        let mut buf = [0u8; 4096];
                        let n = c.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let line = req.lines().next().unwrap_or("").to_string();
                        lg.lock().unwrap().push(if line.is_empty() {
                            "<connection without request>".into()
                        } else {
                            line.clone()
                        });
                        let resp: &[u8] = if line.contains(" /redirect-frame ") {
                            b"HTTP/1.1 302 Found\r\nLocation: /after-redirect\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        } else {
                            b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                        };
                        let _ = c.write_all(resp);
                    }
                    Err(_) => thread::sleep(Duration::from_millis(20)),
                }
            }
        });
        Listener {
            stop,
            accepted,
            log,
            handle: Some(handle),
        }
    }

    fn take(&self) -> (usize, Vec<String>) {
        let count = self.accepted.swap(0, Ordering::Relaxed);
        (count, std::mem::take(&mut *self.log.lock().unwrap()))
    }

    fn paths(lines: &[String]) -> BTreeSet<String> {
        lines
            .iter()
            .filter_map(|line| {
                line.split_whitespace()
                    .nth(1)
                    .filter(|path| path.starts_with('/'))
                    .map(String::from)
            })
            .collect()
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// Chrome without CDP, sandbox on, own temporary profile; dumps the DOM.
fn chrome_dump_dom(extra: &[&str]) -> Output {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let profile = std::env::temp_dir().join(format!(
        "wakkal-test-profile-{}-{nanos}",
        std::process::id()
    ));
    let fixture = trusted_fixture(&root().join("fixtures/rendered/network-probe.html")).unwrap();
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&profile)
        .unwrap();
    let page = profile.join("network-probe.html");
    std::fs::write(&page, fixture.html()).unwrap();
    let o = Command::new(chrome_path())
        .args([
            "--headless=new",
            "--no-first-run",
            "--use-mock-keychain",
            "--password-store=basic",
            "--disable-background-networking",
            "--disable-crashpad-for-testing",
            "--disable-sync",
            "--disable-extensions",
            "--disable-component-update",
            "--virtual-time-budget=3000",
        ])
        .arg(format!("--user-data-dir={}", profile.display()))
        .args(extra)
        .arg("--dump-dom")
        .arg(format!("file://{}", page.display()))
        .output()
        .unwrap();
    thread::sleep(Duration::from_millis(500));
    std::fs::remove_dir_all(&profile).unwrap();
    o
}

/// The ten page-initiated channels in fixtures/rendered/network-probe.html.
const CHANNELS: &[&str] = &[
    "/css",
    "/script",
    "/img",
    "/redirect-frame",
    "/after-redirect",
    "/fetch",
    "/xhr",
    "/ws",
    "/beacon",
    "/navigate",
];

#[test]
#[ignore = "requires Google Chrome; run: cargo test --features rendered --test rendered -- --ignored --test-threads=1"]
fn network_channels_are_blocked() {
    let listener = Listener::start();

    // 1. Positive control: without isolation every channel reaches the listener,
    //    proving the listener detects leaks.
    let o = chrome_dump_dom(&[]);
    assert!(o.status.success(), "control Chrome run failed");
    thread::sleep(Duration::from_millis(500));
    let (control_count, control_lines) = listener.take();
    let control = Listener::paths(&control_lines);
    for ch in CHANNELS {
        assert!(
            control.contains(*ch),
            "control did not observe {ch}: {control:?}"
        );
    }

    // 2. Chrome isolation flags alone (no CDP interception): no connection at all.
    let o = chrome_dump_dom(ISOLATION_ARGS);
    assert!(o.status.success(), "flag-layer Chrome run failed");
    thread::sleep(Duration::from_millis(500));
    let (flag_count, flags_only) = listener.take();
    assert_eq!(flag_count, 0, "flags layer leaked: {flags_only:?}");

    // 3. Production path: flags + CDP interception + sandbox check.
    let (_, v) = rendered("network-probe.html", &[]);
    thread::sleep(Duration::from_millis(500));
    let (production_count, production) = listener.take();
    assert_eq!(
        production_count, 0,
        "production path leaked: {production:?}"
    );
    assert_common(&v);
    let iso = &v["rendered"]["isolation"];
    assert!(iso["blocked_requests"].as_u64().unwrap() >= 1);
    let samples = iso["blocked_request_samples"].to_string();
    assert!(samples.contains("127.0.0.1:47923"), "{samples}");
    // The page's own navigation attempt replaces the document, so the values
    // cannot describe the fixture.
    assert_eq!(v["rendered"]["assessment"]["kind"], "inconclusive");
    assert!(
        v["rendered"]["observation"].is_null(),
        "do not report observations from the replacement document"
    );
    eprintln!(
        "loopback connections — control: {} on {:?}; flags: {}; production: {}; CDP blocked: {}; samples: {}",
        control_count,
        control,
        flag_count,
        production_count,
        iso["blocked_requests"],
        iso["blocked_request_samples"]
    );
}

// ---------------- tests that do not need Chrome ----------------

#[test]
fn untrusted_inputs_are_rejected_before_launch() {
    for (args, needle) in [
        (
            vec!["lint", "fixtures/ar-valid.html", "--rendered"],
            "not a bundled rendered fixture",
        ),
        (
            vec!["lint", "fixtures/rendered/missing.html", "--rendered"],
            "not a bundled rendered fixture",
        ),
        (
            vec!["lint", "fixtures/rendered", "--rendered"],
            "not a bundled rendered fixture",
        ),
        (
            vec!["lint", "https://example.invalid/ar-rtl.html", "--rendered"],
            "remote URLs are not supported",
        ),
    ] {
        let o = wakkal(&args);
        assert_eq!(o.status.code(), Some(2), "{args:?}");
        assert!(o.stdout.is_empty());
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.contains(needle), "{args:?}: {err}");
    }
}

#[test]
fn modified_copy_of_a_bundled_fixture_is_rejected() {
    let dir = std::env::temp_dir().join(format!("wakkal-test-copy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let copy = dir.join("ar-rtl.html");
    let original = std::fs::read_to_string(root().join("fixtures/rendered/ar-rtl.html")).unwrap();
    std::fs::write(&copy, original.replace("<p>", "<p>x")).unwrap();
    let o = wakkal(&["lint", copy.to_str().unwrap(), "--rendered"]);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("differs from the bundled copy"));
}

#[test]
fn timeout_argument_is_validated() {
    for t in ["0", "301", "x"] {
        let o = wakkal(&[
            "lint",
            "fixtures/rendered/ar-rtl.html",
            "--rendered",
            "--rendered-timeout",
            t,
        ]);
        assert_eq!(o.status.code(), Some(2), "timeout {t}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn launch_failure_is_an_error_and_cleans_up() {
    // A "browser" that exits at once: the failure path must still clean up.
    let o = wakkal_env(
        &["lint", "fixtures/rendered/ar-rtl.html", "--rendered"],
        &[("WAKKAL_CHROME", "/usr/bin/false")],
    );
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(2), "{err}");
    assert!(o.stdout.is_empty());
    assert!(
        err.contains("Chrome exited before DevTools was ready"),
        "{err}"
    );
    assert!(
        err.contains("browser processes exited: true, temporary directory removed: true"),
        "{err}"
    );
    assert_no_leftovers();
}
