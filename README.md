# Wakkal Linter (وكّال)

Wakkal Linter is an Arabic-first command-line linter for local HTML files. It checks
three things that often go wrong on Arabic and multilingual pages:

- **WKL-001** document language: `lang` missing, empty, malformed, or contradicted by
  the page's writing system
- **WKL-002** document direction: `dir` missing or inconsistent on Arabic-script pages
- **WKL-003** Unicode bidi controls: overrides and unbalanced control sequences

It is the first component of WAKKAL, a longer-term project about how well AI agents can
use Arabic and multilingual websites. The current product is the linter.

> **Status: v0.1.0 released** ([release notes](https://github.com/SaudiSavvy/wakkal/releases/tag/v0.1.0)).
> Source only. The supported product is the default CLI for trusted local HTML. The
> optional rendered mode is experimental (see below).

## Install

Requires Rust **1.88** or newer. The default build has no Chrome dependency.

```sh
git clone https://github.com/SaudiSavvy/wakkal.git
cd wakkal
cargo install --path . --locked
wakkal --version            # wakkal 0.1.0
```

It is not published on crates.io.

## Usage

```sh
wakkal lint page.html                     # human-readable report
wakkal lint page.html --format json       # JSON on stdout only
wakkal lint page.html --fail-on warning   # exit 1 if any warning or error
wakkal lint page.html --assume-arabic     # treat the page as Arabic-primary
```

Examples with the fictional fixtures in this repository:

```text
$ wakkal lint fixtures/ar-wrong-dir.html
wakkal 0.1.0 static lint: fixtures/ar-wrong-dir.html
document: primary script arabic (letters: arabic-script 101, latin 0, other 0)

warning[WKL-002] Arabic-primary document declares dir="ltr" on <html>; rendered direction is likely incorrect (requires rendered inspection)
  at: html
  evidence: <html dir="ltr">
  evidence: content letters: arabic-script=101, latin=0, other=0; detected primary script: arabic
  fix: Set dir="rtl" on <html> for Arabic-primary pages.

summary: 0 error(s), 1 warning(s), 0 info
$ echo $?
0
$ wakkal lint fixtures/ar-wrong-dir.html --fail-on warning > /dev/null; echo $?
1
$ wakkal lint fixtures/ar-missing-lang.html > /dev/null; echo $?
1
$ wakkal lint https://example.invalid/; echo $?
wakkal: error: unsupported input: remote URLs are not supported yet (https://example.invalid/); save the page locally and lint the file
2
```

JSON output (`wakkal lint fixtures/ar-valid.html --format json`):

```json
{
  "format_version": 1,
  "tool": "wakkal",
  "tool_version": "0.1.0",
  "input": "fixtures/ar-valid.html",
  "mode": "static",
  "document": {
    "primary_script": "arabic",
    "letters": { "arabic": 114, "latin": 0, "other": 0 },
    "assume_arabic": false
  },
  "summary": { "error": 0, "warning": 0, "info": 0 },
  "findings": []
}
```

The real output is pretty-printed with one value per line. Schema and compatibility
rules: [`docs/json-report.md`](docs/json-report.md).

### Exit codes

| Code | Meaning |
|------|---------|
| 0 | The report was produced and no finding is at or above `--fail-on` (default `error`) |
| 1 | The report was produced and at least one finding is at or above `--fail-on` |
| 2 | Input, usage or execution error on stderr. Discard stdout if present. |

Exit 2 covers:

- **Input problems:** a missing file, not UTF-8, larger than 10 MiB, or a URL.
- **Usage problems:** invalid arguments.
- **Too many findings:** more than 1,000 WKL-003 findings. No partial report is printed.
- **Rendered-mode failures:** see [`docs/rendered.md`](docs/rendered.md).

`--fail-on` accepts `error`, `warning`, `info` or `never`.

**Severities:**

- `error` is reserved for missing or empty root `lang` when WKL-001 expects Arabic,
  based on the script heuristic or `--assume-arabic`.
- `warning`: a probable problem that needs human review or rendered inspection.
- `info`: a legitimate but noteworthy construct.

In CI, `--fail-on warning` is the stricter choice. Findings are engineering signals, not
proof of an accessibility violation.

## Input contract

- **One local file per run**, UTF-8, at most 10 MiB. No URLs, no crawling, no network.
- **Trusted input.** The file is parsed by a WHATWG-compliant HTML parser and is never
  executed. The parser has no CPU or nesting budget: deeply nested HTML can take
  several seconds well below 10 MiB. Processing untrusted files is outside the supported
  contract.
- **Static analysis only.** CSS, JavaScript and external resources are not evaluated, so
  some findings say they "require rendered inspection".
- **Locations** are element paths such as `html > body > p:nth-of-type(2)`. The parser
  doesn't provide line or column numbers. WKL-003 also gives the character offset within
  the text node, comment or attribute.
- **Terminal output** escapes the supported bidi and format controls as `<U+XXXX>`.
  WKL-003 snippets replace other terminal controls with spaces. Page-derived values
  are shortened. JSON findings carry this same evidence, and `input` preserves the
  path as given.

## Writing system, not language

Wakkal detects **scripts** by counting letters, not **languages**:

- Arabic script is shared by Arabic, Persian, Urdu and others, which the linter cannot
  tell apart.
- Latin letters do not establish English.

WKL-001 checks whether a `lang` value is consistent with the writing system of the text
it covers. Language tags are checked for BCP 47 *syntax* only, without the IANA
registry.

## Known limitations

These are summarised here. Details are in [`docs/rules.md`](docs/rules.md).

- **Synthetic calibration only.** The rule thresholds were tested on fictional and
  synthetic fixtures. Accuracy on real websites has not been measured, and no
  precision or recall figures exist.
- **WKL-001** can't detect a wrong tag within the same script (e.g. `lang="fr"` on English
  text, or `lang="ar"` on Persian). Short contradicting passages (under 5 words) are not
  reported.
- **WKL-002** can't see CSS `direction`, script-driven changes or how `dir="auto"`
  resolves.
- **WKL-003** matches controls across a fixed set of plain inline elements in one
  paragraph. Pairs around `<bdi>`, `<br>`, images and similar elements are still
  reported as unbalanced. It doesn't implement the full Unicode Bidirectional Algorithm.
  It is not a Unicode security scanner: confusables and other invisible characters
  are out of scope.

## Experimental: rendered mode

Building with `--features rendered` adds `wakkal lint <fixture> --rendered`. It reads
`lang`, `dir` and the browser-computed `direction` of `<html>` and `<body>` in headless
Google Chrome on macOS.

- **Bundled fixtures only:** it accepts only the eight fixtures in `fixtures/rendered/`,
  never arbitrary HTML.
- **Sandbox:** Chrome's own sandbox stays enabled.
- **Network isolation:** browser-enforced, **not OS-enforced**.

It is not part of the supported v0.1.0 contract. See [`docs/rendered.md`](docs/rendered.md).
The default build contains no browser, async or network code.

## What it does not do

Wakkal Linter does not provide:

- AI agent evaluation or benchmarking
- website agentibility scores
- comprehensive accessibility (WCAG) testing
- general language identification
- complete Unicode bidi conformance
- comprehensive Unicode security scanning
- rendering of arbitrary websites, URL fetching or crawling

## Documentation

| Document | Contents |
|---|---|
| [`docs/rules.md`](docs/rules.md) | Rule specifications, thresholds, limitations |
| [`docs/json-report.md`](docs/json-report.md) | JSON format version 1 |
| [`docs/rendered.md`](docs/rendered.md) | Experimental rendered mode and its security model |
| [`CHANGELOG.md`](CHANGELOG.md) · [`SECURITY.md`](SECURITY.md) · [`LICENSE`](LICENSE) · [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) | |

## Development

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo clippy --all-targets --features rendered --locked -- -D warnings
cargo test --features rendered --locked     # Chrome tests are reported as "ignored"
# Chrome integration tests (macOS, Google Chrome, loopback port 47923 free):
cargo test --features rendered --locked --test rendered -- --ignored --test-threads=1
```

The tests use fictional fixtures and can run offline once Cargo has cached the locked dependencies.

## License

MIT. Copyright (c) 2026 SaudiSavvy. See [`LICENSE`](LICENSE).
Third-party licences: [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
