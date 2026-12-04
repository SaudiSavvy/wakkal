# Security policy

## Supported versions

Only the latest released version is supported. That is currently
[v0.1.0](https://github.com/SaudiSavvy/wakkal/releases/tag/v0.1.0).

## Reporting a vulnerability

Please report suspected vulnerabilities privately through GitHub's
**private vulnerability reporting**, which is enabled for this repository:

1. Sign in to GitHub.
2. Open the [Security tab](https://github.com/SaudiSavvy/wakkal/security) and choose
   **Report a vulnerability**, or go directly to
   <https://github.com/SaudiSavvy/wakkal/security/advisories/new>.
3. Describe the issue, the affected version, and the steps or input needed to
   reproduce it. Use a minimal, fictional HTML file rather than real personal data.

The report is visible only to you and the maintainer. Please do not open a public
issue, pull request or discussion for a suspected vulnerability.

## Security model of the supported CLI

- **Trusted local input.** `wakkal lint` reads one local file and never fetches URLs,
  follows HTML hyperlinks or loads external resources. The default build contains no network,
  browser or async code.
- **Never executed.** HTML is parsed with a WHATWG-compliant parser. Scripts and CSS
  are not executed or evaluated.
- **Input limit.** Files larger than 10 MiB, non-UTF-8 files and directories are
  rejected with exit code 2.
- **No parser CPU or nesting budget.** Deeply nested or pathological HTML can take
  seconds of CPU and tens of MiB of memory well below 10 MiB. Callers processing
  untrusted files should apply their own CPU, wall-time and memory limits, e.g. with a
  container or `ulimit`.
- **Bounded output.** Evidence lists, element paths and displayed values are shortened.
  More than 1,000 WKL-003 findings ends the run with exit code 2 and no partial report.
- **Terminal sanitization.** Supported bidi controls and marks, U+2028/U+2029
  and U+206A–U+206F display as `<U+XXXX>`. Error messages escape C0/C1 controls
  in dynamic values. WKL-003 snippets replace C0/C1 controls with spaces.
  Confusables and unrelated zero-width characters such as U+200B remain as written.
  JSON findings contain this display evidence, and `input` preserves the path.
- **Not a security scanner.** WKL-003 reports bidi controls for engineering review. It
  doesn't detect confusables, homoglyphs or other Unicode spoofing, and a "well-formed"
  (`info`) result does not mean the text is safe.

## Experimental rendered mode (`--features rendered`)

Not part of the supported contract. It runs local Google Chrome on macOS with its own
sandbox enabled. It accepts only the eight bundled fixtures, compiled into the binary,
and never arbitrary HTML or URLs. Network blocking is enforced by the browser, not the
OS. Independently enforced network isolation is an unresolved requirement, and it must
be met before rendered mode can accept untrusted HTML. Details: `docs/rendered.md`.
