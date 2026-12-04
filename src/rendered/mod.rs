//! Rendered (browser-computed) observations — P1.0, **experimental**.
//!
//! This module holds the data model and the pure assessment logic, so both are
//! compiled and unit-tested in every build. The Chrome driver lives in
//! [`browser`] and exists only with the `rendered` Cargo feature.
//!
//! Scope: only the root language attribute and the `dir` attributes and computed
//! `direction` of `<html>` and `<body>` are collected. That is not a full RTL
//! correctness check.

#[cfg(feature = "rendered")]
pub mod browser;

use serde::Serialize;

use crate::linter::{LintResult, PrimaryScript, Severity};

/// How page network access was restricted. P1.0 only offers browser-enforced
/// isolation: it is enforced inside Chrome, not by the operating system.
pub const ISOLATION_LEVEL: &str = "browser-enforced";

pub const ISOLATION_STATEMENT: &str = "Network blocking is enforced inside Chrome (dead proxy \
    including loopback, failing host resolution, WebRTC UDP restriction, CDP request \
    interception). It is not OS-enforced. Passing the local network-channel tests does not \
    guarantee complete isolation. Only bundled, repository-controlled fixtures are accepted.";

pub const SCOPE_NOTE: &str = "Only <html> and <body> were inspected. This is not a full RTL \
    correctness check, and correct rendering does not make lang/dir metadata unnecessary.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Ltr,
    Rtl,
}

impl Direction {
    pub fn as_str(self) -> &'static str {
        match self {
            Direction::Ltr => "ltr",
            Direction::Rtl => "rtl",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "ltr" => Some(Direction::Ltr),
            "rtl" => Some(Direction::Rtl),
            _ => None,
        }
    }
}

/// Browser-collected values for one element.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ElementObservation {
    /// Element reference in the same path syntax as static findings.
    pub element: &'static str,
    /// The `dir` attribute as the browser's DOM reports it; `None` when absent.
    pub dir_attribute: Option<String>,
    /// `getComputedStyle(element).direction`.
    pub computed_direction: String,
}

/// Values read from the rendered document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Observation {
    /// Whether the observation came from the expected fixture URL.
    pub document_url_matches_fixture: bool,
    /// `<html lang>` as the DOM reports it; `None` when absent.
    pub root_lang_attribute: Option<String>,
    pub root: ElementObservation,
    pub body: Option<ElementObservation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AssessmentKind {
    /// The browser computed a direction that contradicts the expected one.
    DirectionMismatch,
    /// Computed direction matches and root metadata is present.
    DirectionCorrect,
    /// Computed direction matches, but lang/dir metadata is missing.
    MetadataMissingDirectionOk,
    /// No conclusion is possible from the collected values.
    Inconclusive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Assessment {
    pub kind: AssessmentKind,
    pub severity: Severity,
    pub message: String,
    pub evidence: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub element: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IsolationEvidence {
    pub level: &'static str,
    pub statement: &'static str,
    pub layers: Vec<&'static str>,
    /// Requests failed by CDP interception during this run.
    pub blocked_requests: usize,
    /// Up to 20 blocked URLs, truncated, in the order they were blocked.
    pub blocked_request_samples: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SandboxEvidence {
    pub renderer_processes: usize,
    pub helper_processes: usize,
    pub evidence: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Cleanup {
    pub browser_processes_exited: bool,
    pub temp_dir_removed: bool,
}

impl Cleanup {
    pub fn complete(self) -> bool {
        self.browser_processes_exited && self.temp_dir_removed
    }
}

impl std::fmt::Display for Cleanup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "browser processes exited: {}, temporary directory removed: {}",
            self.browser_processes_exited, self.temp_dir_removed
        )
    }
}

/// Everything rendered mode reports. Serialized under the top-level
/// `rendered` key of the JSON report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RenderedReport {
    pub experimental: bool,
    pub fixture: String,
    pub browser: String,
    pub isolation: IsolationEvidence,
    pub sandbox: SandboxEvidence,
    pub observation: Option<Observation>,
    pub assessment: Assessment,
    pub cleanup: Cleanup,
    pub scope_note: &'static str,
}

/// Expected base direction, from the same script profile as WKL-002: Arabic-primary
/// (detected or assumed) → rtl, Latin-primary → ltr, otherwise unknown.
pub fn expected_direction(result: &LintResult) -> Option<Direction> {
    if result.assume_arabic || result.direction_primary == PrimaryScript::Arabic {
        Some(Direction::Rtl)
    } else if result.direction_primary == PrimaryScript::Latin {
        Some(Direction::Ltr)
    } else {
        None
    }
}

fn inconclusive(reason: &str, evidence: Vec<String>) -> Assessment {
    Assessment {
        kind: AssessmentKind::Inconclusive,
        severity: Severity::Info,
        message: format!("Rendered inspection inconclusive: {reason}"),
        evidence,
        element: None,
    }
}

fn describe(e: &ElementObservation) -> String {
    format!(
        "<{}> dir attribute: {}; computed direction: {}",
        e.element.rsplit(' ').next().unwrap_or(e.element),
        e.dir_attribute
            .as_deref()
            .map_or("absent".to_string(), |d| format!("\"{d}\"")),
        e.computed_direction
    )
}

/// Classifies rendered values against the expected direction.
pub fn assess(expected: Option<Direction>, observation: Option<&Observation>) -> Assessment {
    let Some(o) = observation else {
        return inconclusive("rendered values could not be collected", Vec::new());
    };
    let mut evidence = vec![describe(&o.root)];
    if let Some(b) = &o.body {
        evidence.push(describe(b));
    }
    evidence.push(format!(
        "<html> lang attribute: {}",
        o.root_lang_attribute
            .as_deref()
            .map_or("absent".to_string(), |l| format!("\"{l}\""))
    ));
    if !o.document_url_matches_fixture {
        return inconclusive(
            "the document was replaced after load (for example by a blocked navigation), so \
             the values do not describe the fixture",
            evidence,
        );
    }
    let Some(expected) = expected else {
        return inconclusive(
            "no expected base direction (primary script is mixed, other or insufficient)",
            evidence,
        );
    };
    evidence.push(format!("expected direction: {}", expected.as_str()));

    let Some(body) = &o.body else {
        return inconclusive("no <body> observation", evidence);
    };
    let mut mismatched = None;
    for e in [&o.root, body] {
        match Direction::parse(&e.computed_direction) {
            None => {
                return inconclusive("the browser returned an unrecognised direction", evidence);
            }
            Some(d) if d != expected && mismatched.is_none() => mismatched = Some((e, d)),
            Some(_) => {}
        }
    }
    if let Some((e, actual)) = mismatched {
        return Assessment {
            kind: AssessmentKind::DirectionMismatch,
            severity: Severity::Warning,
            message: format!(
                "Browser computed {} on <{}>. Expected {} from the static profile or --assume-arabic",
                actual.as_str(),
                e.element.rsplit(' ').next().unwrap_or(e.element),
                expected.as_str()
            ),
            evidence,
            element: Some(e.element),
        };
    }

    let lang_missing = o
        .root_lang_attribute
        .as_deref()
        .is_none_or(|l| l.trim().is_empty());
    let dir_missing = expected == Direction::Rtl
        && !o
            .root
            .dir_attribute
            .as_deref()
            .is_some_and(|d| d.eq_ignore_ascii_case("rtl"));
    if lang_missing || dir_missing {
        let mut gaps = Vec::new();
        if lang_missing {
            gaps.push("lang");
        }
        if dir_missing {
            gaps.push("dir=\"rtl\"");
        }
        return Assessment {
            kind: AssessmentKind::MetadataMissingDirectionOk,
            severity: Severity::Info,
            message: format!(
                "No direction failure observed (computed {} on the inspected elements), but <html> \
                 lacks {}; the static findings still apply",
                expected.as_str(),
                gaps.join(" and ")
            ),
            evidence,
            element: Some("html"),
        };
    }

    Assessment {
        kind: AssessmentKind::DirectionCorrect,
        severity: Severity::Info,
        message: format!(
            "Computed direction of <html> and <body> is {} as expected (other elements were not \
             inspected)",
            expected.as_str()
        ),
        evidence,
        element: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(element: &'static str, dir: Option<&str>, computed: &str) -> ElementObservation {
        ElementObservation {
            element,
            dir_attribute: dir.map(String::from),
            computed_direction: computed.into(),
        }
    }

    fn obs(lang: Option<&str>, root: ElementObservation, body: ElementObservation) -> Observation {
        Observation {
            document_url_matches_fixture: true,
            root_lang_attribute: lang.map(String::from),
            root,
            body: Some(body),
        }
    }

    const R: Option<Direction> = Some(Direction::Rtl);

    #[test]
    fn rendered_expectation_uses_the_same_body_scope_as_wkl002() {
        use crate::linter::{PrimaryScript, lint_str};
        let html = "<html lang=en dir=ltr><p>Welcome to the fictional airline booking website</p>                    <section dir=rtl>مرحبا بكم في موقع شركة الطيران التجريبية للحجز                     مرحبا بكم في موقع شركة الطيران التجريبية للحجز                     مرحبا بكم في موقع شركة الطيران التجريبية للحجز</section>";
        let result = lint_str(html, false);
        assert_eq!(result.profile.primary(), PrimaryScript::Arabic);
        assert!(!result.findings.iter().any(|f| f.rule_id == "WKL-002"));
        assert_eq!(expected_direction(&result), Some(Direction::Ltr));
        assert_eq!(
            expected_direction(&lint_str(html, true)),
            Some(Direction::Rtl)
        );
    }

    #[test]
    fn incomplete_evidence_and_padded_direction_keyword() {
        let mut o = obs(
            Some("ar"),
            el("html", Some(" rtl "), "rtl"),
            el("html > body", None, "rtl"),
        );
        assert_eq!(
            assess(Some(Direction::Rtl), Some(&o)).kind,
            AssessmentKind::MetadataMissingDirectionOk
        );
        o.body = None;
        assert_eq!(
            assess(Some(Direction::Rtl), Some(&o)).kind,
            AssessmentKind::Inconclusive
        );
    }

    #[test]
    fn correct_arabic_metadata_and_direction() {
        let o = obs(
            Some("ar"),
            el("html", Some("rtl"), "rtl"),
            el("html > body", None, "rtl"),
        );
        let a = assess(R, Some(&o));
        assert_eq!(a.kind, AssessmentKind::DirectionCorrect);
        assert!(a.message.contains("other elements were not inspected"));
    }

    #[test]
    fn css_rtl_without_dir_is_metadata_missing_not_correct() {
        let o = obs(
            Some("ar"),
            el("html", None, "rtl"),
            el("html > body", None, "rtl"),
        );
        let a = assess(R, Some(&o));
        assert_eq!(a.kind, AssessmentKind::MetadataMissingDirectionOk);
        assert_eq!(a.severity, Severity::Info);
        assert!(a.message.contains("static findings still apply"));
    }

    #[test]
    fn missing_lang_with_correct_direction_is_metadata_missing() {
        let o = obs(
            Some(" "),
            el("html", Some("rtl"), "rtl"),
            el("html > body", None, "rtl"),
        );
        assert_eq!(
            assess(R, Some(&o)).kind,
            AssessmentKind::MetadataMissingDirectionOk
        );
    }

    #[test]
    fn explicit_ltr_root_is_confirmed_mismatch_at_html() {
        let o = obs(
            Some("ar"),
            el("html", Some("ltr"), "ltr"),
            el("html > body", None, "ltr"),
        );
        let a = assess(R, Some(&o));
        assert_eq!(a.kind, AssessmentKind::DirectionMismatch);
        assert_eq!(a.severity, Severity::Warning);
        assert_eq!(a.element, Some("html"));
    }

    #[test]
    fn body_override_is_mismatch_at_body() {
        let o = obs(
            Some("ar"),
            el("html", Some("rtl"), "rtl"),
            el("html > body", Some("ltr"), "ltr"),
        );
        let a = assess(R, Some(&o));
        assert_eq!(a.kind, AssessmentKind::DirectionMismatch);
        assert_eq!(a.element, Some("html > body"));
    }

    #[test]
    fn english_ltr_is_correct_without_dir() {
        let o = obs(
            Some("en"),
            el("html", None, "ltr"),
            el("html > body", None, "ltr"),
        );
        assert_eq!(
            assess(Some(Direction::Ltr), Some(&o)).kind,
            AssessmentKind::DirectionCorrect
        );
    }

    #[test]
    fn replaced_document_unknown_expectation_and_missing_values_are_inconclusive() {
        let mut o = obs(
            Some("ar"),
            el("html", Some("rtl"), "rtl"),
            el("html > body", None, "rtl"),
        );
        assert_eq!(assess(None, Some(&o)).kind, AssessmentKind::Inconclusive);
        assert_eq!(assess(R, None).kind, AssessmentKind::Inconclusive);
        o.document_url_matches_fixture = false;
        let a = assess(R, Some(&o));
        assert_eq!(a.kind, AssessmentKind::Inconclusive);
        assert!(a.message.contains("replaced"));
        o.document_url_matches_fixture = true;
        o.root.computed_direction = "sideways".into();
        assert_eq!(assess(R, Some(&o)).kind, AssessmentKind::Inconclusive);
    }
}
