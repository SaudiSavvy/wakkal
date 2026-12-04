# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the
project intends to follow semantic versioning once released.

## [0.1.0] — unreleased

First public release candidate of Wakkal Linter. Not yet published.

### Added

- `wakkal lint FILE` for one local UTF-8 HTML file (at most 10 MiB), with human-readable
  and JSON (`format_version` 1) output, `--fail-on`, `--assume-arabic` and exit codes
  0/1/2.
- **WKL-001 document language.** Missing, empty and malformed `lang`, root `lang`
  contradicted by the writing system of the text that inherits it, probable mismatches
  and malformed tags on descendant elements. BCP 47 syntax only.
- **WKL-002 document direction.** Missing or inconsistent `dir` on Arabic-script pages,
  `<body>` overrides, invalid values, and explicit direction scopes whose prose contradicts their declared direction.
- **WKL-003 Unicode bidi controls.** Overrides, and unbalanced isolates and embeddings,
  matched within a paragraph across a fixed set of plain inline elements. Attribute
  values and comments are analysed separately.
- Terminal output escapes control, bidi and invisible format characters.
- **Experimental**, behind the `rendered` Cargo feature and outside the support contract:
  browser-computed `lang`/`direction` for the eight bundled fixtures, using local Chrome
  on macOS with browser-enforced (not OS-enforced) network isolation.

### Diagnostic corrections made before release

Internal milestones changed findings on purpose. The output of earlier internal builds
is not a compatibility baseline.

- WKL-002 no longer warns about the root direction when an English page contains a
  long, correctly marked Arabic section (`dir="rtl"`), or the reverse.
- WKL-001 no longer flags the root `lang` because of correctly tagged sections in
  another script. Substantial script evidence can produce a probable mismatch warning at the tagged descendant.
- WKL-003 no longer reports an isolate as unbalanced when its opener and terminator are
  in different text nodes of one HTML paragraph, separated only by supported inline
  elements such as `<span>`.
- Human-readable WKL-003 snippets no longer print U+2028, U+2029 or U+206A–U+206F raw.
  Usage and error messages are escaped too.

### Known limitations

See `README.md` and `docs/rules.md`. Thresholds were tested only on synthetic fixtures,
and accuracy on real websites has not been measured.
