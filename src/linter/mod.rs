//! Deterministic lint rules and the finding model.

mod bidi;
mod dir;
mod lang;
pub mod script;

use serde::Serialize;

use crate::document::Document;
pub use script::{PrimaryScript, ScriptProfile};

/// Finding severity, ordered `Info < Warning < Error`.
///
/// Severity expresses engineering confidence and impact, not a confirmed
/// accessibility (e.g. WCAG) violation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Info => "info",
            Severity::Warning => "warning",
            Severity::Error => "error",
        }
    }
}

/// Which kind of DOM node a finding refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeKind {
    Element,
    Text,
    Attribute,
    Comment,
}

/// Where a finding was observed. Source line/column positions are not
/// available from the parser and are deliberately not reported.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Location {
    /// CSS-selector-like path to the element (or the parent element of a text
    /// or comment node).
    pub element: String,
    pub node: NodeKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attribute: Option<String>,
}

impl Location {
    pub fn element(path: impl Into<String>) -> Self {
        Self {
            element: path.into(),
            node: NodeKind::Element,
            attribute: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub rule_id: &'static str,
    pub severity: Severity,
    pub message: String,
    pub evidence: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<Location>,
    pub remediation: String,
}

#[derive(Debug, Clone, Default)]
pub struct LintOptions {
    /// Treat the document as Arabic-primary regardless of content detection.
    pub assume_arabic: bool,
}

#[derive(Debug, Clone)]
pub struct LintResult {
    pub profile: ScriptProfile,
    /// Primary script used for the document's direction assessment.
    pub direction_primary: PrimaryScript,
    pub assume_arabic: bool,
    /// Ordered by rule id, then by document order within each rule.
    pub findings: Vec<Finding>,
    /// Whether the diagnostic limit was reached before analysis was complete.
    pub truncated: bool,
}

impl LintResult {
    pub fn count(&self, severity: Severity) -> usize {
        self.findings
            .iter()
            .filter(|f| f.severity == severity)
            .count()
    }

    pub fn max_severity(&self) -> Option<Severity> {
        self.findings.iter().map(|f| f.severity).max()
    }
}

/// Context shared by the rules.
pub(crate) struct Context<'a> {
    pub doc: &'a Document,
    pub profile: ScriptProfile,
    direction: dir::DirectionProfile<'a>,
    pub assume_arabic: bool,
}

impl Context<'_> {
    /// Arabic-primary either by configuration or by content detection.
    pub fn arabic_primary(&self) -> bool {
        self.assume_arabic || self.profile.primary() == PrimaryScript::Arabic
    }

    pub fn profile_evidence(&self) -> String {
        let p = &self.profile;
        let basis = if self.assume_arabic {
            " (Arabic-primary assumed by --assume-arabic)"
        } else {
            ""
        };
        format!(
            "content letters: arabic-script={}, latin={}, other={}; detected primary script: {}{}",
            p.arabic,
            p.latin,
            p.other,
            p.primary().as_str(),
            basis
        )
    }
}

/// Runs all rules against a parsed document.
pub fn lint(doc: &Document, options: &LintOptions) -> LintResult {
    let profile = ScriptProfile::of(doc);
    let ctx = Context {
        doc,
        profile,
        direction: dir::profile(doc, profile, options.assume_arabic),
        assume_arabic: options.assume_arabic,
    };
    let mut findings = Vec::new();
    findings.extend(lang::check(&ctx));
    findings.extend(dir::check(&ctx));
    let (bidi_findings, truncated) = bidi::check(&ctx);
    findings.extend(bidi_findings);
    // Stable sort: rule order is fixed, document order is preserved within a rule.
    findings.sort_by_key(|f| f.rule_id);
    LintResult {
        profile: ctx.profile,
        direction_primary: ctx.direction.basis.primary(),
        assume_arabic: ctx.assume_arabic,
        findings,
        truncated,
    }
}

#[cfg(test)]
pub(crate) fn lint_str(html: &str, assume_arabic: bool) -> LintResult {
    lint(&Document::parse(html), &LintOptions { assume_arabic })
}
