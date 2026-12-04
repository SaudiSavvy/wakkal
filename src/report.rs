//! Rendering of lint results. Pure functions: no I/O.

use serde::Serialize;

use crate::linter::{Finding, LintResult, NodeKind, PrimaryScript, ScriptProfile, Severity};
use crate::rendered::RenderedReport;

/// Version of the JSON report structure. Bump on incompatible changes.
pub const JSON_FORMAT_VERSION: u32 = 1;

#[derive(Serialize)]
struct JsonReport<'a> {
    format_version: u32,
    tool: &'static str,
    tool_version: &'static str,
    input: &'a str,
    mode: &'static str,
    document: JsonDocument,
    summary: JsonSummary,
    findings: &'a [Finding],
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    truncated: bool,
    /// Present only in rendered mode. Static `findings` and `summary` are unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    rendered: Option<&'a RenderedReport>,
}

#[derive(Serialize)]
struct JsonDocument {
    primary_script: PrimaryScript,
    letters: ScriptProfile,
    assume_arabic: bool,
}

#[derive(Serialize)]
struct JsonSummary {
    error: usize,
    warning: usize,
    info: usize,
}

/// Pretty-printed JSON report. `input` is echoed as given by the caller.
pub fn to_json(input: &str, result: &LintResult, rendered: Option<&RenderedReport>) -> String {
    let report = JsonReport {
        format_version: JSON_FORMAT_VERSION,
        tool: "wakkal",
        tool_version: env!("CARGO_PKG_VERSION"),
        input,
        mode: if rendered.is_some() {
            "static+rendered"
        } else {
            "static"
        },
        document: JsonDocument {
            primary_script: result.profile.primary(),
            letters: result.profile,
            assume_arabic: result.assume_arabic,
        },
        summary: JsonSummary {
            error: result.count(Severity::Error),
            warning: result.count(Severity::Warning),
            info: result.count(Severity::Info),
        },
        findings: &result.findings,
        truncated: result.truncated,
        rendered,
    };
    // Serialization of these plain structs cannot fail.
    serde_json::to_string_pretty(&report).expect("report serialization") + "\n"
}

/// Bidi marks and controls, line/paragraph separators and deprecated format
/// characters: shown as `<U+XXXX>` in diagnostics, never printed raw.
pub(crate) fn is_invisible_format(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200E}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{206F}')
}

/// Escape control characters in a terminal diagnostic. Multiline messages
/// preserve their line feeds so designed diagnostic layout stays readable.
pub fn escape_terminal_diagnostic(value: &str, multiline: bool) -> String {
    let mut out = String::new();
    for c in value.chars() {
        if multiline && c == '\n' {
            out.push(c);
        } else {
            push_terminal_char(&mut out, c);
        }
    }
    out
}

fn push_terminal_char(out: &mut String, c: char) {
    if c.is_control() || is_invisible_format(c) {
        use std::fmt::Write;
        let _ = write!(out, "<U+{:04X}>", c as u32);
    } else {
        out.push(c);
    }
}

/// Bound and display untrusted values without emitting terminal or bidi controls.
pub(crate) fn diagnostic_value(value: &str) -> String {
    let mut out = String::new();
    for (index, c) in value.chars().enumerate() {
        if index == 120 {
            out.push('…');
            break;
        }
        push_terminal_char(&mut out, c);
    }
    out
}

/// Human-readable plain-text report (no colour codes, stable layout).
pub fn to_human(input: &str, result: &LintResult, rendered: Option<&RenderedReport>) -> String {
    let input = diagnostic_value(input);
    let p = &result.profile;
    let mut out = format!(
        "wakkal {} static lint: {input}\ndocument: primary script {} (letters: arabic-script {}, latin {}, other {}){}\n\n",
        env!("CARGO_PKG_VERSION"),
        p.primary().as_str(),
        p.arabic,
        p.latin,
        p.other,
        if result.assume_arabic {
            "; Arabic-primary assumed"
        } else {
            ""
        },
    );
    for f in &result.findings {
        out.push_str(&format!(
            "{}[{}] {}\n",
            f.severity.as_str(),
            f.rule_id,
            f.message
        ));
        if let Some(loc) = &f.location {
            let node = match (loc.node, &loc.attribute) {
                (NodeKind::Attribute, Some(a)) => format!(" @{}", diagnostic_value(a)),
                (NodeKind::Text, _) => " (text)".into(),
                (NodeKind::Comment, _) => " (comment)".into(),
                _ => String::new(),
            };
            out.push_str(&format!("  at: {}{node}\n", loc.element));
        }
        for e in &f.evidence {
            out.push_str(&format!("  evidence: {e}\n"));
        }
        out.push_str(&format!("  fix: {}\n\n", f.remediation));
    }
    if result.truncated {
        out.push_str("diagnostic limit exceeded; report is incomplete\n");
    }
    if result.findings.is_empty() {
        out.push_str("no findings\n");
    }
    out.push_str(&format!(
        "summary: {} error(s), {} warning(s), {} info\n",
        result.count(Severity::Error),
        result.count(Severity::Warning),
        result.count(Severity::Info)
    ));
    if let Some(r) = rendered {
        out.push_str(&rendered_human(r));
    }
    out
}

/// Rendered section, kept visually separate from the static findings above.
fn rendered_human(r: &RenderedReport) -> String {
    let a = &r.assessment;
    let mut out = format!(
        "\nrendered (EXPERIMENTAL, {} network isolation; not OS-enforced): {}\n  browser: {}\n",
        r.isolation.level,
        diagnostic_value(&r.fixture),
        diagnostic_value(&r.browser)
    );
    out.push_str(&format!(
        "{}[rendered:{}] {}\n",
        a.severity.as_str(),
        serde_json::to_value(a.kind)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default(),
        a.message
    ));
    if let Some(el) = a.element {
        out.push_str(&format!("  at: {el}\n"));
    }
    for e in &a.evidence {
        out.push_str(&format!("  evidence: {}\n", diagnostic_value(e)));
    }
    out.push_str(&format!(
        "  sandbox: {} renderer(s) with Seatbelt handoff\n  network: {} request(s) blocked by CDP interception\n  cleanup: {}\n  scope: {}\n",
        r.sandbox.renderer_processes, r.isolation.blocked_requests, r.cleanup, r.scope_note
    ));
    out
}
