# Rendered mode (P1.0, EXPERIMENTAL)

`wakkal lint FILE --rendered` adds browser-computed evidence to the static findings of
WKL-001/WKL-002. It is behind the `rendered` Cargo feature and is **experimental**.

```sh
cargo build --release --features rendered
wakkal lint fixtures/rendered/ar-ltr.html --rendered [--format json] [--rendered-timeout 30]
```

## Scope (approved for P1.0)

- **Bundled fixtures only.** The input's file name and full byte content must match one
  of the fixtures compiled into the binary from `fixtures/rendered/`. Chrome then loads
  a fresh copy of the compiled-in bytes from the run's private directory. The input
  can be a regular copy or a symbolic link with the correct final file name. The
  driver checks the opened file, bounds the read, and uses only its compiled bytes
  for static and rendered analysis. A changed source path after validation has no
  effect. Modified copies, other names, non-regular files and URLs exit with code 2.
  This assumes the current macOS user, selected Chrome binary and temporary directory
  are trusted. Bundled fixtures may run their own JavaScript.
- **macOS with Google Chrome** (`/Applications/Google Chrome.app`, or `WAKKAL_CHROME`).
  On other Unix systems the feature can build but rendered mode exits with code 2.
  The rendered feature is Unix-specific.
- **Collected values:** `<html lang>`, `<html dir>`, `<body dir>`, and the computed
  `direction` of `<html>` and `<body>`. The probe runs in an isolated JavaScript
  world and checks the top-frame URL and loader before and after evaluation. An
  error page or a different loader yields no observation. The result is a snapshot
  of the live DOM after navigation and a 500 ms settle interval. Same-document
  DOM mutations can affect this snapshot, and later changes can go unobserved.

## Assessment

The expected direction comes from the same script profile as WKL-002, including
its scoped-body profile and whole-document fallback. Arabic-script-primary (or
`--assume-arabic`) means `rtl`, Latin-script-primary means `ltr`, and other profiles
leave the expectation unknown. Descendant WKL-002 warnings remain static.
The browser assessment measures only `<html>` and `<body>`.

| `kind` | Severity | Meaning |
|---|---|---|
| `direction_mismatch` | warning | The browser computed the opposite direction for `<html>` or `<body>` (`element` names which). |
| `direction_correct` | info | Both computed directions match and `lang` (and `dir="rtl"` for RTL) are present on `<html>`. |
| `metadata_missing_direction_ok` | info | No direction failure observed, but `lang` or `dir="rtl"` is missing. The static findings still apply. |
| `inconclusive` | info | Values could not be collected, the body is absent, the expected direction is unknown, an unknown direction value came back, or the document was replaced after load. |

Static findings are never changed or removed. A correct computed direction is not
treated as proof that metadata is unnecessary, and two elements are not a full RTL
check. The rendered severity takes part in `--fail-on` alongside static findings.
Rendered-mode failures (Chrome missing, sandbox not evidenced, timeout, incomplete
cleanup) exit with code 2 and print no report.

## Security model

| Requirement | P1.0 status |
|---|---|
| Chrome's native sandbox | **Launch-flag evidence.** The driver launches Chrome without `--no-sandbox`. Before the fixture loads, and again after, every renderer child of this browser must carry `--seatbelt-client` (Chrome's macOS Seatbelt handoff), at least one renderer must exist, and no helper may carry `--no-sandbox`. Otherwise the run fails closed. This is launch-flag evidence, not a kernel query. |
| Page network access blocked | **Browser-enforced only** (see below). |
| Unique, exclusive temporary profile | `$TMPDIR/wakkal-rendered-<pid>-<nanos>-<n>`, created with non-recursive `mkdir`, mode 0700 (never reuses an existing path). The profile and page copy live inside it. |
| Personal profiles and credentials | Not used: a fresh profile, `--use-mock-keychain`, `--password-store=basic`, no extensions, no sync. Not OS-enforced: Chrome runs as your user. |
| Rendered inspection timeout | `--rendered-timeout` (1–300 s, default 30) covers Chrome launch, navigation and inspection. Input validation, initial temporary-file preparation and cleanup are outside this timer. |
| Cleanup on success, failure and timeout | The driver requests browser close when possible, kills and reaps the owned Chrome process as needed, and checks recorded direct helper PIDs. Cleanup can add time after the inspection deadline. PID snapshots do not prove that every descendant or reparented process was observed. |
| DevTools endpoint | Chrome selects an ephemeral IPv4 loopback port. The driver validates the browser WebSocket address. Local access to the port is not authenticated, so other processes on the host are outside the trust boundary. |
| Certificate validation | Not weakened. chromiumoxide's default `ignore_https_errors: true` is overridden to `false`. |

### Network isolation is browser-enforced, not OS-enforced

The P1.0 security gate required Chrome's sandbox **and** independently enforced network
isolation together. An unprivileged setup meeting both requirements was not demonstrated on this macOS machine:

- An outer Seatbelt policy via `sandbox-exec` (port-specific deny-egress works for
  ordinary processes) makes Chrome's own sandbox fail: helpers log
  `sandbox initialization failed: Operation not permitted` and Chrome exits with code 133.
  A control with a permit-everything outer profile fails the same way, so nesting is
  the cause.
- The only remaining combinations were `--no-sandbox` (forbidden), a VM/container, or
  root-level firewall changes (both out of scope).

The project owner authorised browser-enforced isolation for P1.0 under these
constraints. The layers are:

1. `--proxy-server=http://127.0.0.1:9` with `--proxy-bypass-list=<-loopback>`: proxied
   traffic, including loopback, goes to a closed port. The run fails closed if anything
   listens on 127.0.0.1:9.
2. `--host-resolver-rules="MAP * ~NOTFOUND"`: hostname resolution fails inside Chrome.
3. `--force-webrtc-ip-handling-policy=disable_non_proxied_udp`.
4. `--disable-background-networking`.
5. CDP `Fetch` interception, enabled before the fixture loads: every request except
   the fixture URL fails with `BlockedByClient`.

**Measured (2026-12-04, Chrome 158.0.8127.108)** with `fixtures/rendered/network-probe.html`
and a loopback logger on 127.0.0.1:47923:

| Configuration | Connections at logger |
|---|---|
| Positive control: Chrome, no isolation | 13 (all 10 channels + preconnect) |
| Chrome isolation flags only (layers 1–4, no CDP) | 0 |
| Production `wakkal --rendered` (layers 1–5) | 0, with 8 requests failed by CDP interception |

The 10 channels: stylesheet, script, image, iframe to a redirecting URL, the redirect
target, `fetch`, XHR, WebSocket, `sendBeacon`, script navigation.
**WebSocket never reached CDP `Fetch`.** It is stopped only by the flag layer, which
shows that request interception alone is not network isolation. Redirects are blocked
at the first hop, so the redirect target is only reached in the control. The probe's
navigation attempt replaces the document, so the assessment is `inconclusive`.

**Limits:** these layers live inside the Chrome process. A Chrome bug or an unlisted
channel could bypass them. Passing the ten channel tests does **not** guarantee
complete isolation. DNS via the OS resolver, mDNS and other non-HTTP protocols are not
independently blocked. **Independently enforced (OS-level) network isolation remains an
unresolved requirement** and must be solved before rendered mode accepts untrusted
active HTML.

## Tests

```sh
cargo test --features rendered                 # unit + CLI + non-browser rendered tests
cargo test --features rendered --test rendered -- --ignored --test-threads=1   # Chrome tests
```

The 9 Chrome tests are `#[ignore]`d by default: cargo reports them as *ignored*, never
as passed. When run explicitly, a missing Chrome fails them. They cover: correct Arabic,
CSS-only RTL without `dir`, explicit LTR, a `<body>` override, CSS overriding `dir`,
English, human output, timeout with cleanup, and the three-configuration network test.
The network test needs loopback port 47923 free. It binds before any Chrome process
starts and all three configurations use the same compiled fixture bytes. An ephemeral
listener would require a way to pass a port into those bytes at runtime or a dedicated
test-only driver path. The fixed port keeps the positive control and the actual CLI
run directly comparable without expanding the fixture input contract.
