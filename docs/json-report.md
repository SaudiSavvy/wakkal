# JSON report format

`wakkal lint FILE --format json` writes one pretty-printed JSON object to stdout, and
nothing else on a successful write. Input and analysis errors produce no JSON.
If the command exits 2, discard any stdout because an output write can fail partway.

`format_version` is **1** for v0.1.0. The **structure** (keys, types, enum values)
is the contract. Within version 1, keys may be added but not removed or retyped.
Consumers should ignore unknown keys. A change that removes or retypes a key requires
a new `format_version`.

The **content** of findings is not frozen. Messages, evidence strings, and which
findings a document produces can change between tool versions when diagnostics are
corrected. Before v0.1.0, internal milestones deliberately changed the findings for
some multilingual and bidi inputs (see `CHANGELOG.md`). Match on `rule_id`, `severity`
and `location`, not on message text.

`mode` is `"static"` unless the experimental `--rendered` option is used. Consumers
that only accept `"static"` must handle `"static+rendered"` before requesting rendered
output.

## Exit codes and partial results

| Exit | stdout | Consumer action |
|---|---|---|
| 0 | complete report | No finding at or above `--fail-on`. |
| 1 | complete report | At least one finding at or above `--fail-on`. Read `findings`. |
| 2 | none for input and analysis errors | Error message on stderr. Discard stdout. |

The CLI does not emit a truncated analysis report. If WKL-003 exceeds 1,000
findings it exits 2.
The `truncated` key can only appear when the library API is used directly.

## Top level

| Key | Type | Notes |
|---|---|---|
| `format_version` | integer | `1` |
| `tool` | string | `"wakkal"` |
| `tool_version` | string | crate version |
| `input` | string | path as given |
| `mode` | string | `"static"`, or **`"static+rendered"`** with `--rendered` (P1.0) |
| `document` | object | `primary_script`, `letters` {`arabic`,`latin`,`other`}, `assume_arabic` |
| `summary` | object | `error`, `warning`, `info` counts of **static findings only** |
| `findings` | array | static findings (see below); unchanged by rendered mode |
| `truncated` | bool | library API only, present when `true`; the CLI exits 2 instead |
| `rendered` | object | **P1.0, present only in rendered mode** |

## `findings[]`

| Key | Type | Notes |
|---|---|---|
| `rule_id` | string | `WKL-001`, `WKL-002` or `WKL-003` |
| `severity` | string | `error`, `warning` or `info` |
| `message` | string | human-readable; not stable |
| `evidence` | string[] | human-readable; not stable. WKL-003 evidence includes `at char N` offsets into the decoded node or attribute text. |
| `location` | object (optional) | `element` (path, e.g. `html > body > p:nth-of-type(2)`; long paths are shortened with `…`), `node` (`element`, `text`, `attribute` or `comment`), `attribute` (name, when `node` is `attribute`) |
| `remediation` | string | human-readable |

Findings are ordered by `rule_id`, then by document order. Page-derived values in
findings (attribute values, names, snippets) are length-bounded. Supported bidi
and format characters show as `<U+XXXX>`. WKL-003 snippets replace other terminal
controls with spaces. The top-level `input` is the
path exactly as given, and only JSON escaping applies to it. Escape all strings for
their destination, such as HTML, before display.

## `rendered` (experimental)

| Key | Type | Notes |
|---|---|---|
| `experimental` | bool | always `true` in P1.0 |
| `fixture` | string | bundled fixture name |
| `browser` | string | e.g. `"Chrome/158.0.8127.108"` |
| `isolation.level` | string | `"browser-enforced"` (never `"os-enforced"` in P1.0) |
| `isolation.statement` | string | fixed limitation statement |
| `isolation.layers` | string[] | the active blocking layers |
| `isolation.blocked_requests` | integer | requests failed by CDP interception in this run |
| `isolation.blocked_request_samples` | string[] | first ≤ 20 blocked URLs (longer than 120 characters → truncated with `…`) |
| `sandbox.renderer_processes` | integer | renderer helpers with `--seatbelt-client` |
| `sandbox.helper_processes` | integer | all direct children of the browser |
| `sandbox.evidence` | string | what was checked (launch flags, not a kernel query) |
| `observation` | object \| null | `null` if trustworthy values could not be collected, including after a document replacement |
| `observation.document_url_matches_fixture` | bool | `true` for an observation from the matched fixture; the driver discards replacement observations |
| `observation.root_lang_attribute` | string \| null | `null` = absent |
| `observation.root` / `observation.body` | object (body may be null) | `element` (`"html"` / `"html > body"`), `dir_attribute` (string or null), `computed_direction` |
| `assessment.kind` | string | `direction_mismatch`, `direction_correct`, `metadata_missing_direction_ok`, `inconclusive` |
| `assessment.severity` | string | `warning` for mismatch, otherwise `info` |
| `assessment.message`, `assessment.evidence` | string, string[] | |
| `assessment.element` | string | optional; the element the assessment refers to |
| `cleanup.browser_processes_exited`, `cleanup.temp_dir_removed` | bool | always `true` in an emitted report (otherwise exit 2) |
| `scope_note` | string | fixed: only `<html>`/`<body>` inspected |

Page-supplied strings longer than 120 characters are truncated and end with `…`. Exit code: the larger of the
static findings' maximum severity and `rendered.assessment.severity` is compared with
`--fail-on`.
