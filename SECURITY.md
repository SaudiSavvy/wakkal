# Security policy

## Supported versions

Only the latest released version is supported. There is no released version yet
(0.1.0 is in preparation).

## Reporting a vulnerability

Please report suspected vulnerabilities privately through GitHub's
**private vulnerability reporting**: use "Report a vulnerability" on the
[Security tab](https://github.com/SaudiSavvy/wakkal/security) of
`SaudiSavvy/wakkal`. Do not open a public issue.

The repository is private during release preparation, and private vulnerability
reporting has not been enabled yet. It will be enabled when the repository becomes
public. Until then, the Security tab may not offer the reporting form.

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
