//! WKL-002 — Document base direction.
//!
//! Static analysis only sees markup. CSS (`direction`, `unicode-bidi`) and
//! nested `dir` attributes can change what is actually rendered, so every
//! uncertain conclusion is reported as a warning that needs rendered inspection.

use scraper::{ElementRef, Node};

use super::script::{MIN_LETTERS, NON_PROSE, PrimaryScript, ScriptProfile};
use super::{Context, Finding, Location, Severity};
use crate::{Document, document::element_path, report::diagnostic_value};

pub const RULE_ID: &str = "WKL-002";
const SCOPE_FINDING_LIMIT: usize = 20;
const MIN_SCOPE_LETTERS: usize = 40;
const MIN_SCOPE_WORDS: usize = 4;
const SCOPE_SCRIPT_SHARE: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dir {
    Ltr,
    Rtl,
    Auto,
}

enum Attr<'a> {
    Absent,
    Valid(Dir),
    Invalid(&'a str),
}

fn read_dir(el: Option<ElementRef<'_>>) -> Attr<'_> {
    let Some(raw) = el.and_then(|e| e.value().attr("dir")) else {
        return Attr::Absent;
    };
    if raw.eq_ignore_ascii_case("ltr") {
        Attr::Valid(Dir::Ltr)
    } else if raw.eq_ignore_ascii_case("rtl") {
        Attr::Valid(Dir::Rtl)
    } else if raw.eq_ignore_ascii_case("auto") {
        Attr::Valid(Dir::Auto)
    } else {
        Attr::Invalid(raw)
    }
}

pub fn check(ctx: &Context<'_>) -> Vec<Finding> {
    let Some(root) = ctx.doc.root() else {
        return Vec::new();
    };
    let body = ctx.doc.body();
    let html_dir = read_dir(Some(root));
    let body_dir = read_dir(body);
    let mut findings = Vec::new();

    // Invalid values are reported for every document: browsers ignore them.
    for (attr, path) in [(&html_dir, "html"), (&body_dir, "html > body")] {
        if let Attr::Invalid(raw) = attr {
            let raw = diagnostic_value(raw);
            findings.push(Finding {
                rule_id: RULE_ID,
                severity: Severity::Warning,
                message: format!(
                    "Invalid dir value \"{raw}\" on <{}> is ignored by browsers",
                    path.rsplit(' ').next().unwrap_or(path)
                ),
                evidence: vec![format!("dir=\"{raw}\"; valid values are ltr, rtl, auto")],
                location: Some(Location::element(path)),
                remediation: "Use dir=\"rtl\" for Arabic-primary pages, dir=\"ltr\" for \
                              left-to-right pages, or dir=\"auto\" only for content of unknown \
                              direction."
                    .into(),
            });
        }
    }

    let basis = ctx.direction.basis;
    let arabic_primary = ctx.assume_arabic || basis.primary() == PrimaryScript::Arabic;
    let latin_primary = !ctx.assume_arabic && basis.primary() == PrimaryScript::Latin;

    let css_note = css_direction_note(ctx);
    let with_notes = |mut ev: Vec<String>| {
        ev.push(ctx.profile_evidence());
        if let Some(n) = &ctx.direction.note {
            ev.push(n.clone());
        }
        if let Some(n) = &css_note {
            ev.push(n.clone());
        }
        ev
    };

    let direction_start = findings.len();
    let html_v = valid(&html_dir);
    let body_v = valid(&body_dir);
    if arabic_primary {
        match (html_v, body_v) {
            (Some(Dir::Rtl), Some(Dir::Ltr)) => findings.push(Finding {
                rule_id: RULE_ID,
                severity: Severity::Warning,
                message:
                    "<body dir=\"ltr\"> overrides the Arabic-script-primary root's RTL direction \
                          (requires rendered inspection)"
                        .into(),
                evidence: with_notes(vec!["<html dir=\"rtl\">; <body dir=\"ltr\">".into()]),
                location: Some(Location::element("html > body")),
                remediation:
                    "Remove dir from <body> if it should inherit the root's RTL direction.".into(),
            }),
            (Some(Dir::Rtl), _) => {}
            (Some(Dir::Ltr), _) => findings.push(Finding {
                rule_id: RULE_ID,
                severity: Severity::Warning,
                message: "Arabic-primary document declares dir=\"ltr\" on <html>; rendered \
                          direction is likely incorrect (requires rendered inspection)"
                    .into(),
                evidence: with_notes(vec!["<html dir=\"ltr\">".into()]),
                location: Some(Location::element("html")),
                remediation: "Set dir=\"rtl\" on <html> for Arabic-primary pages.".into(),
            }),
            (Some(Dir::Auto), _) => findings.push(Finding {
                rule_id: RULE_ID,
                severity: Severity::Info,
                message: "Arabic-primary document uses dir=\"auto\" on <html>; the base direction \
                          depends on the first strong character (requires rendered inspection)"
                    .into(),
                evidence: with_notes(vec!["<html dir=\"auto\">".into()]),
                location: Some(Location::element("html")),
                remediation: "Prefer an explicit dir=\"rtl\" on <html> when the page language is \
                              known."
                    .into(),
            }),
            (None, Some(Dir::Rtl)) => findings.push(Finding {
                rule_id: RULE_ID,
                severity: Severity::Info,
                message: "dir=\"rtl\" is set on <body> but not on <html>".into(),
                evidence: with_notes(vec!["<html> has no valid dir; <body dir=\"rtl\">".into()]),
                location: Some(Location::element("html")),
                remediation: "Move dir=\"rtl\" to the <html> element so the root, scrollbars and \
                              any content outside <body> share the base direction."
                    .into(),
            }),
            (None, body) => {
                let body_desc = match body {
                    Some(Dir::Ltr) => "<body dir=\"ltr\">",
                    Some(Dir::Auto) => "<body dir=\"auto\">",
                    _ => "<body> has no valid dir",
                };
                findings.push(Finding {
                    rule_id: RULE_ID,
                    severity: Severity::Warning,
                    message: "Arabic-primary document has no dir=\"rtl\" on <html>; rendered \
                              direction may be left-to-right unless CSS sets it (requires \
                              rendered inspection)"
                        .into(),
                    evidence: with_notes(vec![
                        "<html> has no valid dir attribute".into(),
                        body_desc.into(),
                    ]),
                    location: Some(Location::element("html")),
                    remediation: "Add dir=\"rtl\" to the <html> element.".into(),
                });
            }
        }
    } else if latin_primary && (html_v == Some(Dir::Rtl) || body_v == Some(Dir::Rtl)) {
        let (element, path) = if html_v == Some(Dir::Rtl) {
            ("html", "html")
        } else {
            ("body", "html > body")
        };
        findings.push(Finding {
            rule_id: RULE_ID,
            severity: Severity::Warning,
            message: format!("Latin-script-primary document declares dir=\"rtl\" on <{element}> (requires rendered inspection)"),
            evidence: with_notes(vec![format!("<{element} dir=\"rtl\">")]),
            location: Some(Location::element(path)),
            remediation: "Use dir=\"ltr\" (or omit dir) for left-to-right pages; apply \
                          dir=\"rtl\" only to right-to-left passages."
                .into(),
        });
    }

    let root_warning = findings
        .get(direction_start)
        .is_some_and(|f| f.severity == Severity::Warning);
    findings.sort_by_key(|finding| {
        finding
            .location
            .as_ref()
            .is_some_and(|loc| loc.element == "html > body")
    });
    let already_reported = root_warning.then_some(if arabic_primary { Dir::Ltr } else { Dir::Rtl });
    let mut eligible = ctx
        .direction
        .mismatches
        .iter()
        .filter(|scope| Some(scope.direction) != already_reported);
    for scope in eligible.by_ref().take(SCOPE_FINDING_LIMIT) {
        findings.push(scope.finding(css_note.as_deref()));
    }
    let omitted = eligible.count();
    if omitted > 0 {
        findings
            .last_mut()
            .expect("scope findings were emitted")
            .evidence
            .push(format!(
                "{omitted} additional descendant direction warning(s) omitted"
            ));
    }
    findings
}

pub(super) struct DirectionProfile<'a> {
    pub(super) basis: ScriptProfile,
    note: Option<String>,
    mismatches: Vec<ExplicitScope<'a>>,
}

struct ExplicitScope<'a> {
    element: ElementRef<'a>,
    direction: Dir,
    opposite_group: Option<usize>,
    profile: ScriptProfile,
    prose: ScriptProfile,
    words: usize,
}

impl ExplicitScope<'_> {
    fn is_prose_block(&self) -> bool {
        matches!(
            self.element.value().name(),
            "article"
                | "aside"
                | "blockquote"
                | "div"
                | "footer"
                | "header"
                | "main"
                | "p"
                | "section"
        )
    }

    fn add_text(&mut self, text: &str, literal: bool) {
        self.profile.add_text(text);
        if literal || !self.is_prose_block() {
            return;
        }
        for token in text.split_whitespace() {
            let word = token.trim_matches(|c: char| !c.is_alphanumeric());
            if word
                .chars()
                .any(|c| c.is_numeric() || c.is_ascii_punctuation())
            {
                continue;
            }
            let profile = ScriptProfile::of_text(word);
            if (3..=24).contains(&profile.total()) {
                self.prose.include(profile);
                self.words += 1;
            }
        }
    }

    fn is_mismatch(&self) -> bool {
        let total = self.prose.total();
        let opposite = match self.direction {
            Dir::Ltr => self.prose.arabic,
            Dir::Rtl => self.prose.latin,
            Dir::Auto => return false,
        };
        total >= MIN_SCOPE_LETTERS
            && self.words >= MIN_SCOPE_WORDS
            && 100 * opposite >= SCOPE_SCRIPT_SHARE * total
    }

    fn finding(&self, css_note: Option<&str>) -> Finding {
        let (direction, script) = if self.direction == Dir::Ltr {
            ("ltr", "Arabic")
        } else {
            ("rtl", "Latin")
        };
        let mut evidence = vec![format!(
            "dir=\"{direction}\"; prose sample: {} words, {} Arabic-script letters, {} Latin letters, {} other letters",
            self.words, self.prose.arabic, self.prose.latin, self.prose.other
        )];
        evidence.extend(css_note.map(String::from));
        Finding {
            rule_id: RULE_ID,
            severity: Severity::Warning,
            message: format!("Explicit dir=\"{direction}\" on predominantly {script}-script prose (requires rendered inspection)"),
            evidence,
            location: Some(Location::element(element_path(self.element))),
            remediation: "Verify the intended base direction of this passage and render it alongside nearby content.".into(),
        }
    }
}

#[derive(Clone, Copy)]
enum Scope {
    Root,
    ExcludedProse,
    Explicit(usize),
}

/// Attribute prose to its nearest explicit HTML direction in one body traversal.
pub(super) fn profile(
    doc: &Document,
    whole: ScriptProfile,
    assume_arabic: bool,
) -> DirectionProfile<'_> {
    let default = DirectionProfile {
        basis: whole,
        note: None,
        mismatches: Vec::new(),
    };
    if assume_arabic || whole.total() < MIN_LETTERS {
        return default;
    }
    let Some(body) = doc.body() else {
        return default;
    };
    let html_dir = valid(&read_dir(doc.root()));
    let body_dir = valid(&read_dir(Some(body)));
    let allow_exclusion = html_dir != Some(Dir::Auto) && body_dir != Some(Dir::Auto);
    let (opposite, matching_script) = match html_dir.or(body_dir) {
        Some(Dir::Rtl) => (Dir::Ltr, PrimaryScript::Latin),
        _ => (Dir::Rtl, PrimaryScript::Arabic),
    };

    let mut retained = ScriptProfile::default();
    let mut groups: Vec<ScriptProfile> = Vec::new();
    let mut scopes: Vec<ExplicitScope<'_>> = Vec::new();
    let mut ancestors = vec![(body.id(), Scope::Root, false)];
    for node in body.descendants().skip(1) {
        let parent = node.parent().expect("a body descendant has a parent");
        while ancestors
            .last()
            .is_some_and(|(id, _, _)| *id != parent.id())
        {
            ancestors.pop();
        }
        let (_, mut scope, mut literal) = *ancestors.last().expect("body is an ancestor");
        if let Some(el) = ElementRef::wrap(node) {
            let name = el.value().name();
            literal |= matches!(name, "code" | "kbd" | "pre" | "samp" | "var");
            if NON_PROSE.contains(&name) {
                scope = Scope::ExcludedProse;
            } else if !matches!(scope, Scope::ExcludedProse)
                && &*el.value().name.ns == "http://www.w3.org/1999/xhtml"
            {
                let declaration = valid(&read_dir(Some(el)));
                scope = match (name, declaration, scope) {
                    // Bidi overrides and automatic direction are kept in the root profile.
                    ("bdo", _, _) | ("bdi", None, _) | (_, Some(Dir::Auto), _) => Scope::Root,
                    (_, Some(direction), _) => {
                        let opposite_group = if allow_exclusion && direction == opposite {
                            match scope {
                                Scope::Explicit(i) if scopes[i].opposite_group.is_some() => {
                                    scopes[i].opposite_group
                                }
                                _ => {
                                    groups.push(ScriptProfile::default());
                                    Some(groups.len() - 1)
                                }
                            }
                        } else {
                            None
                        };
                        scopes.push(ExplicitScope {
                            element: el,
                            direction,
                            opposite_group,
                            profile: ScriptProfile::default(),
                            prose: ScriptProfile::default(),
                            words: 0,
                        });
                        Scope::Explicit(scopes.len() - 1)
                    }
                    _ => scope,
                };
            }
        } else if let Node::Text(text) = node.value() {
            match scope {
                Scope::Root => retained.add_text(text),
                Scope::Explicit(i) => scopes[i].add_text(text, literal),
                Scope::ExcludedProse => {}
            }
        }
        if node.has_children() {
            ancestors.push((node.id(), scope, literal));
        }
    }

    for scope in &scopes {
        if let Some(i) = scope.opposite_group {
            groups[i].include(scope.profile);
        } else {
            retained.include(scope.profile);
        }
    }
    scopes.retain(ExplicitScope::is_mismatch);
    let mut excluded = 0;
    for candidate in groups {
        if candidate.primary() == matching_script {
            excluded += candidate.total();
        } else {
            retained.include(candidate);
        }
    }
    if excluded == 0 {
        return DirectionProfile {
            mismatches: scopes,
            ..default
        };
    }
    if retained.total() < MIN_LETTERS {
        return DirectionProfile {
            basis: whole,
            note: Some(format!(
                "{excluded} letters are in script-consistent opposite-direction scopes, but fewer than \
                 {MIN_LETTERS} body letters remain; whole-document profile used"
            )),
            mismatches: scopes,
        };
    }
    DirectionProfile {
        basis: retained,
        note: Some(format!(
            "root-direction text in <body>: arabic-script={}, latin={}, other={}; primary script: {}; \
             {excluded} letters in script-consistent opposite-direction scopes not counted",
            retained.arabic,
            retained.latin,
            retained.other,
            retained.primary().as_str(),
        )),
        mismatches: scopes,
    }
}

fn valid(a: &Attr<'_>) -> Option<Dir> {
    match a {
        Attr::Valid(d) => Some(*d),
        _ => None,
    }
}

/// Notes whether the document contains CSS that may set `direction`.
/// Textual check only: external stylesheets are not loaded.
fn css_direction_note(ctx: &Context<'_>) -> Option<String> {
    let mut found = false;
    for node in ctx.doc.html().tree.root().descendants() {
        match node.value() {
            Node::Element(e) => {
                if e.attr("style").is_some_and(mentions_direction) {
                    found = true;
                }
            }
            Node::Text(t) => {
                let in_style = node
                    .parent()
                    .and_then(ElementRef::wrap)
                    .is_some_and(|p| p.value().name() == "style");
                if in_style && mentions_direction(t) {
                    found = true;
                }
            }
            _ => {}
        }
        if found {
            break;
        }
    }
    found.then(|| {
        "inline CSS mentions 'direction'; rendered direction may differ from markup".to_string()
    })
}

fn mentions_direction(css: &str) -> bool {
    css.to_ascii_lowercase().contains("direction")
}

#[cfg(test)]
mod tests {
    use crate::linter::{Finding, Severity, lint_str};

    const AR: &str = "مرحبا بكم في موقع شركة الطيران التجريبية للحجز";
    const EN: &str = "Welcome to the fictional airline booking website";

    fn wkl002(html: &str) -> Vec<Finding> {
        lint_str(html, false)
            .findings
            .into_iter()
            .filter(|f| f.rule_id == "WKL-002")
            .collect()
    }

    #[test]
    fn arabic_rtl_is_clean() {
        assert!(wkl002(&format!("<html lang=ar dir=rtl><p>{AR}</p>")).is_empty());
        assert!(wkl002(&format!("<html lang=ar dir=RTL><p>{AR}</p>")).is_empty());
    }

    #[test]
    fn arabic_missing_dir_is_warning_never_error() {
        let f = wkl002(&format!("<html lang=ar><p>{AR}</p>"));
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].severity, Severity::Warning);
        assert!(f[0].message.contains("requires rendered inspection"));
    }

    #[test]
    fn arabic_ltr_is_warning() {
        let f = wkl002(&format!("<html lang=ar dir=ltr><p>{AR}</p>"));
        assert_eq!(f[0].severity, Severity::Warning);
        assert!(f[0].message.contains("dir=\"ltr\""));
    }

    #[test]
    fn arabic_auto_and_body_rtl_are_info() {
        let f = wkl002(&format!("<html lang=ar dir=auto><p>{AR}</p>"));
        assert_eq!(f[0].severity, Severity::Info);
        let f = wkl002(&format!("<html lang=ar><body dir=rtl><p>{AR}</p>"));
        assert_eq!(f[0].severity, Severity::Info);
    }

    #[test]
    fn css_direction_is_noted_as_evidence() {
        let f = wkl002(&format!(
            "<html lang=ar><style>html {{ direction: rtl }}</style><p>{AR}</p>"
        ));
        assert!(f[0].evidence.iter().any(|e| e.contains("CSS")));
    }

    #[test]
    fn invalid_dir_is_reported_for_any_document() {
        let f = wkl002(&format!("<html lang=en dir=right><p>{EN}</p>"));
        assert_eq!(f.len(), 1);
        assert!(f[0].message.contains("Invalid dir"));
    }

    #[test]
    fn english_without_dir_is_clean_but_rtl_is_warning() {
        assert!(wkl002(&format!("<html lang=en><p>{EN}</p>")).is_empty());
        let f = wkl002(&format!("<html lang=en dir=rtl><p>{EN}</p>"));
        assert_eq!(f[0].severity, Severity::Warning);
    }

    #[test]
    fn html_keyword_matching_does_not_trim() {
        let f = wkl002(&format!("<html lang=ar dir=\" rtl \"><p>{AR}"));
        assert!(f[0].message.contains("Invalid dir"));
    }

    #[test]
    fn explicit_body_direction_can_conflict() {
        for html in [
            format!("<html lang=ar dir=rtl><body dir=ltr><p>{AR}"),
            format!("<html lang=en dir=ltr><body dir=rtl><p>{EN}"),
        ] {
            let f = wkl002(&html);
            assert_eq!(f.len(), 1);
            assert_eq!(f[0].location.as_ref().unwrap().element, "html > body");
            assert_eq!(f[0].severity, Severity::Warning);
        }
    }

    #[test]
    fn root_direction_findings_precede_body_findings() {
        let f = wkl002(&format!("<html lang=ar dir=ltr><body dir=bad><p>{AR}"));
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].location.as_ref().unwrap().element, "html");
        assert_eq!(f[1].location.as_ref().unwrap().element, "html > body");
    }

    // P1.1: explicit descendant direction scopes in root-direction assessment.

    fn long(text: &str) -> String {
        [text; 4].join(" ")
    }

    fn evidence_mentions(f: &Finding, needle: &str) -> bool {
        f.evidence.iter().any(|e| e.contains(needle))
    }

    #[test]
    fn english_root_with_explicit_rtl_arabic_section_is_clean() {
        let html = format!(
            "<html lang=en dir=ltr><p>{EN}</p><section lang=ar dir=rtl><p>{}</p></section>",
            long(AR)
        );
        assert!(wkl002(&html).is_empty());
    }

    #[test]
    fn unannotated_arabic_section_in_ltr_root_still_warns() {
        let html = format!(
            "<html lang=en dir=ltr><p>{EN}</p><section lang=ar><p>{}</p></section>",
            long(AR)
        );
        let f = wkl002(&html);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].severity, Severity::Warning);
        assert!(f[0].message.contains("dir=\"ltr\""));
    }

    #[test]
    fn arabic_root_with_explicit_ltr_english_section_is_clean() {
        let html = format!(
            "<html lang=ar dir=rtl><p>{AR}</p><section lang=en dir=ltr><p>{}</p></section>",
            long(EN)
        );
        assert!(wkl002(&html).is_empty());
    }

    #[test]
    fn malformed_descendant_dir_is_not_a_scope() {
        for bad in ["right", " rtl ", ""] {
            let html = format!(
                "<html lang=en dir=ltr><p>{EN}</p><section dir=\"{bad}\"><p>{}</p></section>",
                long(AR)
            );
            let f = wkl002(&html);
            assert_eq!(f.len(), 1, "dir={bad:?}");
            assert!(!evidence_mentions(&f[0], "descendant scopes"));
        }
    }

    #[test]
    fn nearest_valid_dir_decides_in_nested_scopes() {
        // Invalid inner dir inherits the section's rtl; nested ltr stays scoped.
        let html = format!(
            "<html lang=en dir=ltr><p>{EN}</p><section dir=rtl><p dir=right>{}</p>\
             <blockquote dir=ltr>{}</blockquote></section>",
            long(AR),
            long(EN)
        );
        assert!(wkl002(&html).is_empty());
        // dir=auto is not assumed to resolve to rtl: its text stays with the root.
        let html = format!(
            "<html lang=en dir=ltr><p>{EN}</p><section dir=rtl><p dir=auto>{}</p></section>",
            long(AR)
        );
        let f = wkl002(&html);
        assert_eq!(f.len(), 1);
        assert!(f[0].message.contains("dir=\"ltr\""));
    }

    #[test]
    fn genuine_arabic_root_mismatch_still_warns() {
        let html = format!("<html lang=ar dir=ltr><p>{AR}</p><p lang=en dir=ltr>Baggage 23 kg</p>");
        let f = wkl002(&html);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].severity, Severity::Warning);
        assert!(!evidence_mentions(&f[0], "not counted"));
    }

    #[test]
    fn too_little_root_text_falls_back_to_whole_document() {
        let html = format!(
            "<html lang=ar dir=ltr><body><div dir=rtl><p>{}</p></div>",
            long(AR)
        );
        let f = wkl002(&html);
        assert_eq!(f.len(), 1);
        assert!(evidence_mentions(&f[0], "whole-document profile used"));
    }

    #[test]
    fn body_override_is_still_detected_with_descendant_scopes() {
        let html = format!("<html lang=ar dir=rtl><body dir=ltr><p>{AR}</p><p dir=ltr>{EN}</p>");
        let f = wkl002(&html);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].location.as_ref().unwrap().element, "html > body");
    }

    #[test]
    fn assume_arabic_is_unaffected_by_descendant_scopes() {
        let html = format!(
            "<html lang=en dir=ltr><p>{EN}</p><section dir=rtl><p>{}</p></section>",
            long(AR)
        );
        let f: Vec<_> = lint_str(&html, true)
            .findings
            .into_iter()
            .filter(|f| f.rule_id == "WKL-002")
            .collect();
        assert_eq!(f.len(), 1);
        assert!(f[0].message.contains("dir=\"ltr\""));
    }

    #[test]
    fn wrong_descendant_directions_do_not_hide_root_warnings() {
        for html in [
            format!(
                "<html lang=en dir=ltr><p>{EN}</p><section dir=ltr>{}</section>",
                long(AR)
            ),
            format!(
                "<html lang=ar dir=rtl><p>{AR}</p><section dir=rtl>{}</section>",
                long(EN)
            ),
            format!(
                "<html lang=en dir=ltr><p>{EN}</p><section dir=rtl><div dir=right><p dir=ltr>{}</p></div></section>",
                long(AR)
            ),
        ] {
            let f = wkl002(&html);
            assert_eq!(f.len(), 1, "{html}");
            assert_eq!(f[0].severity, Severity::Warning);
            assert_eq!(f[0].location.as_ref().unwrap().element, "html");
        }
    }

    #[test]
    fn repeated_root_direction_counts_and_does_not_force_fallback() {
        for html in [
            format!(
                "<html lang=en dir=ltr><section dir=ltr>{EN}</section><section dir=rtl>{}</section>",
                long(AR)
            ),
            format!(
                "<html lang=ar dir=rtl><section dir=rtl>{AR}</section><section dir=ltr>{}</section>",
                long(EN)
            ),
        ] {
            assert!(wkl002(&html).is_empty(), "{html}");
        }
    }

    #[test]
    fn conflicting_scope_is_retained_even_when_its_direction_differs_from_root() {
        // Excluding the large, wrongly RTL Latin scope would leave a 20+ letter
        // mixed root profile and suppress the existing Latin-in-RTL warning.
        let html = format!(
            "<html lang=en dir=ltr><body dir=rtl><p>{AR}{EN}</p><section dir=rtl><div dir=ltr><p dir=rtl>{}</p></div></section>",
            long(EN),
        );
        let f = wkl002(&html);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].location.as_ref().unwrap().element, "html > body");
    }

    #[test]
    fn only_body_prose_can_satisfy_the_scope_threshold() {
        let scope = format!("<section dir=rtl>{}</section>", long(AR));
        let html = format!("<html lang=ar dir=ltr><title>{EN}</title><body>{scope}");
        let f = wkl002(&html);
        assert_eq!(f.len(), 1);
        assert!(evidence_mentions(&f[0], "whole-document profile used"));

        for n in [19, 20] {
            let html = format!("<html lang=en dir=ltr><p>{}</p>{scope}", "a".repeat(n));
            assert_eq!(wkl002(&html).len(), usize::from(n == 19));
        }
    }

    #[test]
    fn bidi_override_is_not_taken_as_independent_direction_evidence() {
        let html = format!(
            "<html lang=ar dir=rtl><p>{AR}</p><p><bdo dir=ltr>{}</bdo></p>",
            long(EN)
        );
        assert_eq!(wkl002(&html).len(), 1);
    }

    #[test]
    fn substantial_mismatches_in_otherwise_correct_documents_have_local_warnings() {
        for (dir, root_text, foreign) in [("ltr", EN, AR), ("rtl", AR, EN)] {
            let html = format!(
                "<html dir={dir}><p>{}</p><section dir={dir}>{}</section>",
                long(root_text),
                [foreign; 2].join(" "),
            );
            let f = wkl002(&html);
            assert_eq!(f.len(), 1, "{html}");
            assert_eq!(
                f[0].location.as_ref().unwrap().element,
                "html > body > section"
            );
            assert_eq!(f[0].severity, Severity::Warning);
            assert!(f[0].message.contains("requires rendered inspection"));
        }
    }

    #[test]
    fn repeated_direction_in_nested_scope_is_assessed_independently() {
        let html = format!(
            "<html dir=ltr><p>{}</p><section dir=rtl>{}<div dir=right><p dir=rtl>{}</p></div></section>",
            long(EN),
            long(AR),
            [EN; 2].join(" "),
        );
        let f = wkl002(&html);
        assert_eq!(f.len(), 1);
        assert_eq!(
            f[0].location.as_ref().unwrap().element,
            "html > body > section > div > p"
        );
    }

    #[test]
    fn ambiguous_and_literal_text_do_not_produce_local_warnings() {
        for text in [
            format!("{AR} {EN}"),
            "123 2026 PNR12345 SKU12345678 RTX1234567 ABCDEF12345 WAKKAL-WAKKAL-WAKKAL Premium Economy Apple iPhone".to_string(),
            format!("<pre>{}</pre>", long(EN)),
            format!("<bdi>{}</bdi><bdo dir=rtl>{}</bdo><p dir=auto>{}</p>", EN, EN, EN),
        ] {
            let html = format!("<html dir=rtl><p>{}</p><section dir=rtl>{text}</section>", [AR; 12].join(" "));
            assert!(wkl002(&html).is_empty(), "{text}");
        }
    }

    #[test]
    fn local_warnings_are_ordered_bounded_and_do_not_duplicate_root_warnings() {
        let sections = format!("<section dir=ltr>{}</section>", [AR; 2].join(" "))
            .repeat(super::SCOPE_FINDING_LIMIT + 2);
        let html = format!("<html dir=ltr><p>{}</p>{sections}", [EN; 120].join(" "));
        let findings = wkl002(&html);
        assert_eq!(findings.len(), super::SCOPE_FINDING_LIMIT);
        for (index, finding) in findings.iter().enumerate() {
            assert_eq!(
                finding.location.as_ref().unwrap().element,
                format!("html > body > section:nth-of-type({})", index + 1)
            );
        }
        assert!(evidence_mentions(findings.last().unwrap(), "2 additional"));
        let f = wkl002(&format!("<html dir=ltr>{sections}"));
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].location.as_ref().unwrap().element, "html");
    }

    #[test]
    fn mixed_or_short_content_without_dir_is_not_reported() {
        assert!(wkl002("<html><p>مرحبا Hello</p>").is_empty());
    }
}
