//! Chrome driver for rendered inspection (feature `rendered`, experimental).
//!
//! Security properties of one run (see `docs/rendered.md`):
//! - Only bundled fixtures are accepted. The file must match a compiled-in copy
//!   byte for byte, and Chrome loads a fresh copy of the compiled-in bytes.
//! - Chrome's own sandbox stays enabled. The run fails closed unless every
//!   renderer helper was launched with Chrome's Seatbelt handoff flag.
//! - Network access is blocked inside Chrome only ("browser-enforced"), not by
//!   the OS. See [`super::ISOLATION_STATEMENT`].
//! - A unique, exclusively created 0700 temporary directory holds the profile.
//! - An overall timeout bounds the run. Processes and files are cleaned up on
//!   every path, and the cleanup is checked.

use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chromiumoxide::Browser;
use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::fetch::{
    ContinueRequestParams, EnableParams, EventRequestPaused, FailRequestParams, RequestPattern,
    RequestStage,
};
use chromiumoxide::cdp::browser_protocol::network::ErrorReason;
use chromiumoxide::cdp::browser_protocol::page::{
    CreateIsolatedWorldParams, GetFrameTreeParams, NavigateParams, NavigateReturns,
};
use chromiumoxide::cdp::js_protocol::runtime::EvaluateParams;
use chromiumoxide::handler::HandlerConfig;
use futures_util::StreamExt;
use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, BufReader};

use super::{
    Cleanup, Direction, ElementObservation, ISOLATION_LEVEL, ISOLATION_STATEMENT,
    IsolationEvidence, Observation, RenderedReport, SCOPE_NOTE, SandboxEvidence, assess,
};
use crate::error::WakkalError;

/// Default Chrome location on macOS. Override with `WAKKAL_CHROME`.
pub const DEFAULT_CHROME: &str = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
/// Proxy target for all page traffic. Must not have a listener; checked before launch.
pub const DEAD_PROXY: &str = "127.0.0.1:9";
/// Time after `load` for page scripts and style changes to settle.
const SETTLE: Duration = Duration::from_millis(500);
const MAX_BLOCKED_SAMPLES: usize = 20;
const MAX_VALUE_CHARS: usize = 120;

/// Chrome flags that restrict page network access (browser-enforced layers).
pub const ISOLATION_ARGS: &[&str] = &[
    "--proxy-server=http://127.0.0.1:9",
    "--proxy-bypass-list=<-loopback>",
    "--host-resolver-rules=MAP * ~NOTFOUND",
    "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
    "--disable-background-networking",
];

/// Other Chrome flags. Deliberately absent: `--no-sandbox`,
/// `--ignore-certificate-errors` and similar weakening flags.
const BASE_ARGS: &[&str] = &[
    "--headless=new",
    "--no-first-run",
    "--no-default-browser-check",
    "--use-mock-keychain",
    "--password-store=basic",
    "--disable-sync",
    "--disable-extensions",
    "--disable-component-update",
    "--disable-default-apps",
    "--disable-breakpad",
    "--disable-crashpad-for-testing",
    "--remote-debugging-address=127.0.0.1",
    "--remote-debugging-port=0",
];

const LAYERS: &[&str] = &[
    "chrome --proxy-server=http://127.0.0.1:9 with --proxy-bypass-list=<-loopback>: proxied page traffic, including loopback, is sent to a closed port",
    "chrome --host-resolver-rules=\"MAP * ~NOTFOUND\": hostname resolution fails inside Chrome",
    "chrome --force-webrtc-ip-handling-policy=disable_non_proxied_udp",
    "chrome --disable-background-networking",
    "CDP Fetch interception: every request except the fixture URL is failed with BlockedByClient",
];

const SANDBOX_EVIDENCE: &str = "Every renderer helper of this browser was launched with \
    --seatbelt-client (Chrome's macOS Seatbelt sandbox handoff), and no helper has \
    --no-sandbox. This is launch-flag evidence, not a kernel query.";

/// A bundled, repository-controlled fixture that rendered mode may load.
#[derive(Debug)]
pub struct Fixture {
    name: &'static str,
    html: &'static str,
}

impl Fixture {
    /// The approved compiled-in content.
    pub fn html(&self) -> &'static str {
        self.html
    }
}

macro_rules! fixture {
    ($name:literal) => {
        Fixture {
            name: $name,
            html: include_str!(concat!("../../fixtures/rendered/", $name)),
        }
    };
}

/// The only documents rendered mode accepts.
const FIXTURES: &[Fixture] = &[
    fixture!("ar-rtl.html"),
    fixture!("ar-css-rtl-no-dir.html"),
    fixture!("ar-ltr.html"),
    fixture!("ar-body-ltr.html"),
    fixture!("ar-css-overrides-dir.html"),
    fixture!("en-ltr.html"),
    fixture!("network-probe.html"),
    fixture!("busy-loop.html"),
];

/// Accepts `path` only if its file name and full contents match a bundled fixture.
///
/// ```compile_fail
/// use wakkal::rendered::browser::Fixture;
/// let _ = Fixture { name: "ar-rtl.html", html: "<p>Not bundled</p>" };
/// ```
pub fn trusted_fixture(path: &Path) -> Result<&'static Fixture, WakkalError> {
    let untrusted = |why: String| {
        WakkalError::UntrustedRenderedInput(format!(
            "{why}; rendered mode accepts only the bundled fixtures in fixtures/rendered/"
        ))
    };
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let Some(fixture) = FIXTURES.iter().find(|f| f.name == name) else {
        return Err(untrusted(format!(
            "{} is not a bundled rendered fixture",
            path.display()
        )));
    };
    let io = |source| WakkalError::Io {
        path: path.to_path_buf(),
        source,
    };
    // Check the opened file and bound the read even if the file grows during validation.
    // Nonblocking open avoids hanging if a path resolves to a FIFO.
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map_err(|e| match e.kind() {
            ErrorKind::NotFound => WakkalError::NotFound(path.to_path_buf()),
            _ => io(e),
        })?;
    let meta = file.metadata().map_err(io)?;
    if !meta.is_file() {
        return Err(WakkalError::NotAFile(path.to_path_buf()));
    }
    if meta.len() != fixture.html.len() as u64 {
        return Err(untrusted(format!(
            "{} differs from the bundled copy",
            path.display()
        )));
    }
    let mut bytes = Vec::with_capacity(fixture.html.len() + 1);
    file.take(fixture.html.len() as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(io)?;
    if bytes != fixture.html.as_bytes() {
        return Err(untrusted(format!(
            "{} differs from the bundled copy",
            path.display()
        )));
    }
    Ok(fixture)
}

/// Runs one rendered inspection of a bundled fixture within `timeout`.
pub fn inspect(
    fixture: &'static Fixture,
    expected: Option<Direction>,
    timeout: Duration,
) -> Result<RenderedReport, WakkalError> {
    if !cfg!(target_os = "macos") {
        return Err(WakkalError::UnsupportedMode(
            "rendered inspection is only implemented and verified on macOS in P1.0".into(),
        ));
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| browser_err(format!("cannot start async runtime: {e}")))?;
    runtime.block_on(async {
        let mut run = Run::create(fixture)?;
        let outcome = tokio::time::timeout(timeout, run.inspect(timeout)).await;
        let cleanup = run.shutdown().await;
        match outcome {
            Err(_) => Err(WakkalError::RenderedTimeout {
                secs: timeout.as_secs(),
                cleanup,
            }),
            Ok(Err(e)) => Err(WakkalError::Browser(format!("{e} ({cleanup})"))),
            Ok(Ok(collected)) => {
                if !cleanup.complete() {
                    return Err(WakkalError::CleanupFailed(cleanup));
                }
                let assessment = assess(expected, collected.observation.as_ref());
                Ok(RenderedReport {
                    experimental: true,
                    fixture: fixture.name.to_string(),
                    browser: collected.browser,
                    isolation: IsolationEvidence {
                        level: ISOLATION_LEVEL,
                        statement: ISOLATION_STATEMENT,
                        layers: LAYERS.to_vec(),
                        blocked_requests: collected.blocked.0,
                        blocked_request_samples: collected.blocked.1,
                    },
                    sandbox: collected.sandbox,
                    observation: collected.observation,
                    assessment,
                    cleanup,
                    scope_note: SCOPE_NOTE,
                })
            }
        }
    })
}

fn browser_err(msg: impl Into<String>) -> WakkalError {
    WakkalError::Browser(msg.into())
}

fn cdp(context: &str) -> impl FnOnce(chromiumoxide::error::CdpError) -> WakkalError + '_ {
    move |e| browser_err(format!("{context}: {e}"))
}

struct Collected {
    browser: String,
    sandbox: SandboxEvidence,
    observation: Option<Observation>,
    blocked: (usize, Vec<String>),
}

#[derive(Default)]
struct Interception {
    count: usize,
    samples: Vec<String>,
    failure: Option<String>,
}

/// Values returned by the in-page probe.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProbeValues {
    lang: Option<String>,
    html_dir: Option<String>,
    body_dir: Option<String>,
    html_computed: String,
    body_computed: Option<String>,
}

const PROBE_JS: &str = "JSON.stringify({\
    lang: document.documentElement.getAttribute('lang'),\
    htmlDir: document.documentElement.getAttribute('dir'),\
    bodyDir: document.body ? document.body.getAttribute('dir') : null,\
    htmlComputed: getComputedStyle(document.documentElement).direction,\
    bodyComputed: document.body ? getComputedStyle(document.body).direction : null\
})";

/// Limits page-supplied strings before they enter a report.
fn bounded(s: String) -> String {
    if s.chars().count() <= MAX_VALUE_CHARS {
        s
    } else {
        let mut t: String = s.chars().take(MAX_VALUE_CHARS).collect();
        t.push('…');
        t
    }
}

/// State of one run. `Drop` is a best-effort fallback; `shutdown` is the checked path.
struct Run {
    dir: PathBuf,
    profile: PathBuf,
    file_url: String,
    child: Option<tokio::process::Child>,
    main_pid: Option<u32>,
    helper_pids: Vec<u32>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

static RUN_COUNTER: AtomicU32 = AtomicU32::new(0);

impl Run {
    /// Creates a unique 0700 run directory with `create` (never reuses an
    /// existing path) and writes the bundled fixture bytes into it.
    fn create(fixture: &Fixture) -> Result<Self, WakkalError> {
        let base = std::env::temp_dir();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let mut dir = None;
        for _ in 0..16 {
            let n = RUN_COUNTER.fetch_add(1, Ordering::Relaxed);
            let candidate = base.join(format!(
                "wakkal-rendered-{}-{nanos}-{n}",
                std::process::id()
            ));
            match fs::DirBuilder::new().mode(0o700).create(&candidate) {
                Ok(()) => {
                    dir = Some(candidate);
                    break;
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(browser_err(format!(
                        "cannot create temporary directory: {e}"
                    )));
                }
            }
        }
        let dir = dir.ok_or_else(|| browser_err("cannot create a unique temporary directory"))?;
        let mut run = Run {
            profile: dir.join("profile"),
            file_url: String::new(),
            dir,
            child: None,
            main_pid: None,
            helper_pids: Vec::new(),
            tasks: Vec::new(),
        };
        let io = |e: std::io::Error| browser_err(format!("cannot prepare run directory: {e}"));
        let page_dir = run.dir.join("page");
        for d in [&run.profile, &page_dir] {
            fs::DirBuilder::new().mode(0o700).create(d).map_err(io)?;
        }
        let page = page_dir.join(fixture.name);
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&page)
            .and_then(|mut f| f.write_all(fixture.html.as_bytes()))
            .map_err(io)?;
        let page = page.canonicalize().map_err(io)?;
        run.file_url = file_url(&page);
        Ok(run)
    }

    async fn inspect(&mut self, timeout: Duration) -> Result<Collected, WakkalError> {
        let chrome = std::env::var_os("WAKKAL_CHROME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_CHROME));
        if !chrome.is_file() {
            return Err(browser_err(format!(
                "Chrome not found at {} (set WAKKAL_CHROME)",
                chrome.display()
            )));
        }
        ensure_dead_proxy_closed()?;

        let mut child = tokio::process::Command::new(&chrome)
            .args(BASE_ARGS)
            .args(ISOLATION_ARGS)
            .arg(format!("--user-data-dir={}", self.profile.display()))
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| browser_err(format!("cannot start {}: {e}", chrome.display())))?;
        self.main_pid = child.id();
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| browser_err("no stderr pipe"))?;
        self.child = Some(child);

        let mut lines = BufReader::new(stderr).lines();
        let ws_url = loop {
            match lines.next_line().await {
                Ok(Some(line)) => {
                    if let Some((_, url)) = line.split_once("DevTools listening on ") {
                        break url.trim().to_string();
                    }
                }
                Ok(None) => return Err(browser_err("Chrome exited before DevTools was ready")),
                Err(e) => return Err(browser_err(format!("cannot read Chrome output: {e}"))),
            }
        };
        // Keep draining stderr so Chrome never blocks on a full pipe.
        self.tasks.push(tokio::spawn(async move {
            while let Ok(Some(_)) = lines.next_line().await {}
        }));

        let config = HandlerConfig {
            // chromiumoxide defaults to ignoring certificate errors; never do that.
            ignore_https_errors: false,
            request_timeout: timeout,
            ..HandlerConfig::default()
        };
        if !loopback_devtools_url(&ws_url) {
            return Err(browser_err(
                "Chrome returned a non-loopback or invalid DevTools endpoint",
            ));
        }
        let (browser, mut handler) = Browser::connect_with_config(ws_url, config)
            .await
            .map_err(cdp("cannot connect to Chrome DevTools"))?;
        self.tasks.push(tokio::spawn(async move {
            while handler.next().await.is_some() {}
        }));
        let version = browser
            .version()
            .await
            .map_err(cdp("cannot read browser version"))?
            .product;

        let page = browser
            .new_page("about:blank")
            .await
            .map_err(cdp("cannot open page"))?;

        // Intercept every request before any fixture content is loaded.
        let blocked = Arc::new(Mutex::new(Interception::default()));
        let mut paused = page
            .event_listener::<EventRequestPaused>()
            .await
            .map_err(cdp("cannot listen for requests"))?;
        let (allowed, page2, record) = (self.file_url.clone(), page.clone(), blocked.clone());
        self.tasks.push(tokio::spawn(async move {
            while let Some(ev) = paused.next().await {
                let permitted = ev.request.url == allowed;
                let result = if permitted {
                    page2
                        .execute(ContinueRequestParams::new(ev.request_id.clone()))
                        .await
                        .map(|_| ())
                } else {
                    page2
                        .execute(FailRequestParams::new(
                            ev.request_id.clone(),
                            ErrorReason::BlockedByClient,
                        ))
                        .await
                        .map(|_| ())
                };
                let mut state = record.lock().expect("interception state");
                if let Err(e) = result {
                    state.failure = Some(e.to_string());
                    break;
                }
                if !permitted {
                    state.count += 1;
                    if state.samples.len() < MAX_BLOCKED_SAMPLES {
                        state.samples.push(bounded(ev.request.url.clone()));
                    }
                }
            }
        }));
        page.execute(
            EnableParams::builder()
                .pattern(
                    RequestPattern::builder()
                        .url_pattern("*")
                        .request_stage(RequestStage::Request)
                        .build(),
                )
                .build(),
        )
        .await
        .map_err(cdp("cannot enable request interception"))?;

        // Fail closed before the fixture runs if the sandbox is not evidenced.
        self.verify_sandbox().await?;

        let nav = page
            .execute(NavigateParams::new(self.file_url.as_str()))
            .await
            .map_err(cdp("cannot load fixture"))?
            .result;
        if let Some(error) = &nav.error_text {
            return Err(browser_err(format!("cannot load fixture: {error}")));
        }
        tokio::time::sleep(SETTLE).await;
        let observation = self.observe(&page, &nav).await;

        // Check again: the fixture may run in a renderer created after the first check.
        let sandbox = self.verify_sandbox().await?;
        let blocked = {
            let state = blocked.lock().expect("interception state");
            if let Some(error) = &state.failure {
                return Err(browser_err(format!("CDP interception failed: {error}")));
            }
            (state.count, state.samples.clone())
        };
        let _ = page.close().await;
        let mut browser = browser;
        let _ = browser.close().await;
        Ok(Collected {
            browser: bounded(version),
            sandbox,
            observation,
            blocked,
        })
    }

    async fn fixture_is_current(&self, page: &Page, nav: &NavigateReturns) -> Option<()> {
        let frame = page
            .execute(GetFrameTreeParams::default())
            .await
            .ok()?
            .result
            .frame_tree
            .frame;
        (frame.url == self.file_url
            && frame.id == nav.frame_id
            && nav.loader_id.as_ref() == Some(&frame.loader_id)
            && frame.unreachable_url.is_none())
        .then_some(())
    }

    async fn observe(&self, page: &Page, nav: &NavigateReturns) -> Option<Observation> {
        self.fixture_is_current(page, nav).await?;
        let context = page
            .execute(CreateIsolatedWorldParams::new(nav.frame_id.clone()))
            .await
            .ok()?
            .result
            .execution_context_id;
        let probe = EvaluateParams::builder()
            .expression(PROBE_JS)
            .context_id(context)
            .return_by_value(true)
            .build()
            .ok()?;
        let json = page
            .evaluate(probe)
            .await
            .ok()?
            .into_value::<String>()
            .ok()?;
        let values = serde_json::from_str::<ProbeValues>(&json).ok()?;
        self.fixture_is_current(page, nav).await?;
        Some(Self::observation(values))
    }

    fn observation(v: ProbeValues) -> Observation {
        Observation {
            document_url_matches_fixture: true,
            root_lang_attribute: v.lang.map(bounded),
            root: ElementObservation {
                element: "html",
                dir_attribute: v.html_dir.map(bounded),
                computed_direction: bounded(v.html_computed),
            },
            body: v.body_computed.map(|computed| ElementObservation {
                element: "html > body",
                dir_attribute: v.body_dir.map(bounded),
                computed_direction: bounded(computed),
            }),
        }
    }

    /// Lists this browser's direct child processes as (pid, command line).
    async fn children(&self) -> Result<Vec<(u32, String)>, WakkalError> {
        let Some(main) = self.main_pid else {
            return Ok(Vec::new());
        };
        let list_error = |e| browser_err(format!("cannot list processes: {e}"));
        let ids = tokio::process::Command::new("/bin/ps")
            .args(["-A", "-o", "pid=,ppid="])
            .kill_on_drop(true)
            .output()
            .await
            .map_err(list_error)?;
        if !ids.status.success() {
            return Err(browser_err(format!("ps exited with {}", ids.status)));
        }
        let pids = String::from_utf8_lossy(&ids.stdout)
            .lines()
            .filter_map(|line| {
                let mut fields = line.split_whitespace();
                let pid = fields.next()?.parse::<u32>().ok()?;
                let parent = fields.next()?.parse::<u32>().ok()?;
                (parent == main).then(|| pid.to_string())
            })
            .collect::<Vec<_>>()
            .join(",");
        if pids.is_empty() {
            return Ok(Vec::new());
        }
        let out = tokio::process::Command::new("/bin/ps")
            .args(["-p", &pids, "-ww", "-o", "pid=,ppid=,command="])
            .kill_on_drop(true)
            .output()
            .await
            .map_err(list_error)?;
        // ps can find no matches when the selected children have since exited.
        if !out.status.success() && !(out.status.code() == Some(1) && out.stderr.is_empty()) {
            return Err(browser_err(format!("ps exited with {}", out.status)));
        }
        let text = String::from_utf8_lossy(&out.stdout);
        Ok(text
            .lines()
            .filter_map(|l| {
                let mut it = l.split_whitespace();
                let pid = it.next()?.parse::<u32>().ok()?;
                let ppid = it.next()?.parse::<u32>().ok()?;
                (ppid == main).then(|| (pid, it.collect::<Vec<_>>().join(" ")))
            })
            .collect())
    }

    fn remember_helpers(&mut self, children: &[(u32, String)]) {
        for (pid, _) in children {
            if !self.helper_pids.contains(pid) {
                self.helper_pids.push(*pid);
            }
        }
    }

    /// Requires launch-flag evidence that Chrome's sandbox is active.
    async fn verify_sandbox(&mut self) -> Result<SandboxEvidence, WakkalError> {
        let children = self.children().await?;
        self.remember_helpers(&children);
        check_sandbox(&children)
    }

    /// Terminates Chrome, then checks that its processes are gone and the
    /// run directory is removed.
    async fn shutdown(&mut self) -> Cleanup {
        for task in self.tasks.drain(..) {
            task.abort();
        }
        let mut exited = true;
        if let Some(mut child) = self.child.take() {
            // Helpers are re-parented once the main process dies; record them first.
            match child.try_wait() {
                Ok(Some(_)) => {}
                Ok(None) => {
                    match tokio::time::timeout(Duration::from_secs(2), self.children()).await {
                        Ok(Ok(children)) => self.remember_helpers(&children),
                        _ => exited = false,
                    }
                }
                Err(_) => exited = false,
            }
            let _ = child.start_kill();
            exited &= matches!(
                tokio::time::timeout(Duration::from_secs(5), child.wait()).await,
                Ok(Ok(_))
            );
        }
        let helpers_exited = tokio::time::timeout(Duration::from_secs(5), async {
            for pid in &self.helper_pids {
                while pid_alive(*pid).await? {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
            Ok::<_, std::io::Error>(())
        })
        .await;
        exited &= matches!(helpers_exited, Ok(Ok(())));
        // Chrome may still be flushing profile files briefly after exit.
        for _ in 0..30 {
            if fs::remove_dir_all(&self.dir).is_ok() || !self.dir.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Cleanup {
            browser_processes_exited: exited,
            temp_dir_removed: !self.dir.exists(),
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        // Fallback for panics; the normal path has already emptied these.
        for task in &self.tasks {
            task.abort();
        }
        if let Some(child) = self.child.as_mut() {
            let _ = child.start_kill();
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Sandbox decision over a browser's child processes (pid, command line).
fn check_sandbox(children: &[(u32, String)]) -> Result<SandboxEvidence, WakkalError> {
    let fail =
        |why: &str| WakkalError::SandboxNotVerified(format!("{why}; refusing to load the fixture"));
    if children.iter().any(|(_, c)| {
        c.split_whitespace()
            .any(|arg| arg == "--no-sandbox" || arg.starts_with("--no-sandbox="))
    }) {
        return Err(fail("a Chrome helper runs with --no-sandbox"));
    }
    let renderers: Vec<_> = children
        .iter()
        .filter(|(_, c)| c.split_whitespace().any(|arg| arg == "--type=renderer"))
        .collect();
    if renderers.is_empty() {
        return Err(fail("no Chrome renderer process was found"));
    }
    if renderers.iter().any(|(_, c)| {
        !c.split_whitespace().any(|arg| {
            arg.strip_prefix("--seatbelt-client=")
                .is_some_and(|value| !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()))
        })
    }) {
        return Err(fail(
            "a Chrome renderer was launched without --seatbelt-client",
        ));
    }
    Ok(SandboxEvidence {
        renderer_processes: renderers.len(),
        helper_processes: children.len(),
        evidence: SANDBOX_EVIDENCE,
    })
}

async fn pid_alive(pid: u32) -> std::io::Result<bool> {
    tokio::process::Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .status()
        .await
        .map(|status| status.success())
}

/// Chrome reports a browser WebSocket on the ephemeral IPv4 loopback port.
fn loopback_devtools_url(url: &str) -> bool {
    let Some((port, token)) = url
        .strip_prefix("ws://127.0.0.1:")
        .and_then(|entry| entry.split_once("/devtools/browser/"))
    else {
        return false;
    };
    port.parse::<u16>().is_ok_and(|n| n != 0)
        && !token.is_empty()
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Fails closed if anything listens on the dead-proxy port: it would receive
/// all page traffic.
fn ensure_dead_proxy_closed() -> Result<(), WakkalError> {
    let addr: SocketAddr = DEAD_PROXY.parse().expect("valid address");
    if TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok() {
        return Err(browser_err(format!(
            "a service is listening on {DEAD_PROXY}, the closed port used as a dead proxy; \
             refusing to run"
        )));
    }
    Ok(())
}

/// `file://` URL for an absolute path, percent-encoding everything except
/// unreserved characters and `/`.
fn file_url(path: &Path) -> String {
    let mut url = String::from("file://");
    for b in path.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            url.push(b as char);
        } else {
            url.push_str(&format!("%{b:02X}"));
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devtools_endpoint_is_ipv4_loopback() {
        assert!(loopback_devtools_url(
            "ws://127.0.0.1:49152/devtools/browser/local-id"
        ));
        for url in [
            "ws://192.0.2.1:49152/devtools/browser/id",
            "http://127.0.0.1:49152/devtools/browser/id",
            "ws://127.0.0.1:0/devtools/browser/id",
            "ws://127.0.0.1:49152/devtools/page/id",
        ] {
            assert!(!loopback_devtools_url(url), "{url}");
        }
    }

    #[test]
    fn file_url_encodes_unsafe_bytes() {
        assert_eq!(
            file_url(Path::new("/tmp/a b/ك.html")),
            "file:///tmp/a%20b/%D9%83.html"
        );
    }

    #[test]
    fn isolation_args_never_weaken_security() {
        for arg in BASE_ARGS.iter().chain(ISOLATION_ARGS) {
            for bad in ["no-sandbox", "ignore-certificate", "disable-web-security"] {
                assert!(!arg.contains(bad), "{arg}");
            }
        }
    }

    #[test]
    fn sandbox_check_fails_closed() {
        let p = |c: &str| (1u32, c.to_string());
        let ok = [
            p("Helper --type=gpu-process --seatbelt-client=31"),
            p("Helper (Renderer) --type=renderer --seatbelt-client=69"),
        ];
        let ev = check_sandbox(&ok).unwrap();
        assert_eq!((ev.renderer_processes, ev.helper_processes), (1, 2));

        for bad in [
            vec![],
            vec![p("Helper --type=gpu-process --seatbelt-client=31")],
            vec![p("Helper (Renderer) --type=renderer")],
            vec![
                p("Helper (Renderer) --type=renderer --seatbelt-client=69"),
                p("Helper (Renderer) --type=renderer --no-sandbox --seatbelt-client=70"),
            ],
        ] {
            assert!(
                matches!(check_sandbox(&bad), Err(WakkalError::SandboxNotVerified(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn bounded_truncates_long_values() {
        assert_eq!(
            bounded("x".repeat(130)).chars().count(),
            MAX_VALUE_CHARS + 1
        );
        assert_eq!(bounded("rtl".into()), "rtl");
    }

    #[test]
    fn run_directory_is_exclusive_private_and_removed() {
        let a = Run::create(&FIXTURES[0]).unwrap();
        let b = Run::create(&FIXTURES[0]).unwrap();
        assert_ne!(a.dir, b.dir);
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&a.dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        let page = a.dir.join("page").join(FIXTURES[0].name);
        assert_eq!(fs::read_to_string(page).unwrap(), FIXTURES[0].html);
        assert!(a.file_url.starts_with("file:///"));
        let (da, db) = (a.dir.clone(), b.dir.clone());
        drop(a);
        drop(b);
        assert!(!da.exists() && !db.exists());
    }

    #[test]
    fn valid_symlink_copy_and_substitution_use_compiled_bytes() {
        let fixture = &FIXTURES[0];
        let run = Run::create(fixture).unwrap();
        let target = run.dir.join("source.html");
        let alias = run.dir.join(fixture.name);
        fs::write(&target, fixture.html).unwrap();
        std::os::unix::fs::symlink(&target, &alias).unwrap();
        let approved = trusted_fixture(&alias).unwrap();
        fs::write(&target, "Substituted caller file").unwrap();
        let second = Run::create(approved).unwrap();
        assert_eq!(
            fs::read(second.dir.join("page").join(fixture.name)).unwrap(),
            fixture.html.as_bytes()
        );
        assert!(trusted_fixture(&alias).is_err());
    }

    #[test]
    fn fifo_named_like_a_fixture_is_rejected() {
        let run = Run::create(&FIXTURES[0]).unwrap();
        let path = run.dir.join(FIXTURES[0].name);
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        assert!(matches!(
            trusted_fixture(&path),
            Err(WakkalError::NotAFile(_))
        ));
    }

    #[test]
    fn trusted_fixture_accepts_bundled_and_rejects_others() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        for f in FIXTURES {
            let p = root.join("fixtures/rendered").join(f.name);
            assert_eq!(trusted_fixture(&p).unwrap().name, f.name);
        }
        let err = trusted_fixture(&root.join("fixtures/ar-valid.html"))
            .err()
            .unwrap();
        assert!(matches!(err, WakkalError::UntrustedRenderedInput(_)));

        // Same name as a bundled fixture, different bytes.
        let dir = Run::create(&FIXTURES[0]).unwrap();
        let p = dir.dir.join("ar-rtl.html");
        fs::write(&p, FIXTURES[0].html.replace("rtl", "ltr")).unwrap();
        let err = trusted_fixture(&p).unwrap_err();
        assert!(err.to_string().contains("differs from the bundled copy"));
    }
}
