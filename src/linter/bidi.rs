//! WKL-003 — Unicode bidirectional formatting characters.
//!
//! Each text node, comment and attribute value gets at most one finding.
//! Comments and attribute values are matched on their own. Text nodes are
//! matched together when they are in the same run: consecutive text in one
//! container, separated only by supported transparent inline elements (P1.3).
//! Marks and balanced isolates/embeddings are legitimate and reported as
//! `info`. Overrides (which force display order and can disguise text) and
//! unbalanced sequences are reported as `warning`.

use scraper::{ElementRef, Node};

use super::{Context, Finding, Location, NodeKind, Severity};
use crate::document::element_path;
use crate::report::{diagnostic_value, is_invisible_format};

pub const RULE_ID: &str = "WKL-003";

/// Maximum occurrences listed in evidence per unit.
const MAX_LISTED: usize = 20;
const SNIPPET_CHARS: usize = 80;
const MAX_FINDINGS: usize = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Mark,
    Embedding,
    Override,
    Isolate,
    PopFormatting,
    PopIsolate,
}

#[derive(Debug)]
struct Control {
    ch: char,
    abbr: &'static str,
    name: &'static str,
    kind: Kind,
}

const CONTROLS: &[Control] = &[
    Control {
        ch: '\u{061C}',
        abbr: "ALM",
        name: "ARABIC LETTER MARK",
        kind: Kind::Mark,
    },
    Control {
        ch: '\u{200E}',
        abbr: "LRM",
        name: "LEFT-TO-RIGHT MARK",
        kind: Kind::Mark,
    },
    Control {
        ch: '\u{200F}',
        abbr: "RLM",
        name: "RIGHT-TO-LEFT MARK",
        kind: Kind::Mark,
    },
    Control {
        ch: '\u{202A}',
        abbr: "LRE",
        name: "LEFT-TO-RIGHT EMBEDDING",
        kind: Kind::Embedding,
    },
    Control {
        ch: '\u{202B}',
        abbr: "RLE",
        name: "RIGHT-TO-LEFT EMBEDDING",
        kind: Kind::Embedding,
    },
    Control {
        ch: '\u{202C}',
        abbr: "PDF",
        name: "POP DIRECTIONAL FORMATTING",
        kind: Kind::PopFormatting,
    },
    Control {
        ch: '\u{202D}',
        abbr: "LRO",
        name: "LEFT-TO-RIGHT OVERRIDE",
        kind: Kind::Override,
    },
    Control {
        ch: '\u{202E}',
        abbr: "RLO",
        name: "RIGHT-TO-LEFT OVERRIDE",
        kind: Kind::Override,
    },
    Control {
        ch: '\u{2066}',
        abbr: "LRI",
        name: "LEFT-TO-RIGHT ISOLATE",
        kind: Kind::Isolate,
    },
    Control {
        ch: '\u{2067}',
        abbr: "RLI",
        name: "RIGHT-TO-LEFT ISOLATE",
        kind: Kind::Isolate,
    },
    Control {
        ch: '\u{2068}',
        abbr: "FSI",
        name: "FIRST STRONG ISOLATE",
        kind: Kind::Isolate,
    },
    Control {
        ch: '\u{2069}',
        abbr: "PDI",
        name: "POP DIRECTIONAL ISOLATE",
        kind: Kind::PopIsolate,
    },
];

fn lookup(c: char) -> Option<&'static Control> {
    CONTROLS.iter().find(|ctl| ctl.ch == c)
}

/// Inline elements treated as transparent for bidi matching: under the default
/// HTML user-agent stylesheet they are non-replaced inline boxes without bidi
/// isolation, overrides or generated content. Anything else ends a run.
const TRANSPARENT_INLINE: &[&str] = &[
    "a", "abbr", "b", "cite", "code", "data", "dfn", "em", "i", "kbd", "mark", "s", "samp",
    "small", "span", "strong", "sub", "sup", "time", "u", "var",
];

/// Attributes that can isolate (`dir`), restyle (`style`) or remove (`hidden`)
/// an element's content end a run even on a supported element.
fn is_transparent(el: ElementRef<'_>) -> bool {
    let v = el.value();
    &*v.name.ns == "http://www.w3.org/1999/xhtml"
        && TRANSPARENT_INLINE.contains(&v.name())
        && ["dir", "style", "hidden"]
            .iter()
            .all(|a| v.attr(a).is_none())
}

/// Result of analysing one text unit.
#[derive(Debug, Default)]
struct Analysis {
    occurrences: Vec<(usize, &'static Control)>,
    occurrence_count: usize,
    has_override: bool,
    problems: Vec<String>,
    problem_count: usize,
    /// Some control here was matched with a control in another text node.
    matched_across_nodes: bool,
}

impl Analysis {
    fn add_problem(&mut self, message: impl FnOnce() -> String) {
        self.problem_count += 1;
        if self.problems.len() < MAX_LISTED {
            self.problems.push(message());
        }
    }
}

fn describe(idx: usize, c: &Control) -> String {
    format!(
        "U+{:04X} {} ({}) at char {idx}",
        c.ch as u32, c.name, c.abbr
    )
}

/// Matching state for one run of text units. Openers remember the unit they
/// came from, so problems are reported where the control occurs.
#[derive(Default)]
struct Balancer {
    stack: Vec<(usize, usize, &'static Control)>,
    open_isolates: usize,
}

impl Balancer {
    fn feed(&mut self, units: &mut [Analysis], unit: usize, text: &str) {
        for (idx, ch) in text.chars().enumerate() {
            if ch == '\u{2029}' {
                for (u, open_idx, open) in self.stack.drain(..) {
                    units[u].add_problem(|| {
                        format!("{} reaches a paragraph separator", describe(open_idx, open))
                    });
                }
                self.open_isolates = 0;
            }
            let Some(ctl) = lookup(ch) else { continue };
            let a = &mut units[unit];
            a.occurrence_count += 1;
            if a.occurrences.len() < MAX_LISTED {
                a.occurrences.push((idx, ctl));
            }
            match ctl.kind {
                Kind::Mark => {}
                Kind::Override => {
                    a.has_override = true;
                    self.stack.push((unit, idx, ctl));
                }
                Kind::Embedding => self.stack.push((unit, idx, ctl)),
                Kind::Isolate => {
                    self.open_isolates += 1;
                    self.stack.push((unit, idx, ctl));
                }
                Kind::PopFormatting => match self.stack.last() {
                    Some(&(u, _, top)) if matches!(top.kind, Kind::Embedding | Kind::Override) => {
                        self.stack.pop();
                        Self::note_match(units, u, unit);
                    }
                    // UAX #9: PDF cannot close across an isolate boundary.
                    _ => a.add_problem(|| format!("unmatched {}", describe(idx, ctl))),
                },
                Kind::PopIsolate => {
                    if self.open_isolates == 0 {
                        a.add_problem(|| format!("unmatched {}", describe(idx, ctl)));
                    } else {
                        // UAX #9 explicitly closes intervening embeddings with the isolate.
                        self.open_isolates -= 1;
                        while let Some((u, _, open)) = self.stack.pop() {
                            if open.kind == Kind::Isolate {
                                Self::note_match(units, u, unit);
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    fn note_match(units: &mut [Analysis], opener: usize, closer: usize) {
        if opener != closer {
            units[opener].matched_across_nodes = true;
            units[closer].matched_across_nodes = true;
        }
    }

    /// End of the run: every remaining opener is unterminated.
    fn finish(&mut self, units: &mut [Analysis]) {
        for (u, idx, open) in self.stack.drain(..) {
            units[u].add_problem(|| format!("unterminated {}", describe(idx, open)));
        }
        self.open_isolates = 0;
    }
}

/// Analyses one independent unit (attribute value, comment, or test input).
fn analyse(text: &str) -> Option<Analysis> {
    let mut units = [Analysis::default()];
    let mut balancer = Balancer::default();
    balancer.feed(&mut units, 0, text);
    balancer.finish(&mut units);
    let [analysis] = units;
    (analysis.occurrence_count > 0).then_some(analysis)
}

/// Text with bidi controls replaced by visible `<U+XXXX>` tokens, truncated
/// around the first control.
fn snippet(text: &str, first: usize) -> String {
    let start = first.saturating_sub(20);
    let mut out = String::new();
    for (shown, c) in text.chars().skip(start).enumerate() {
        if shown >= SNIPPET_CHARS {
            out.push('…');
            break;
        }
        match lookup(c) {
            Some(ctl) => out.push_str(&format!("<U+{:04X}>", ctl.ch as u32)),
            None if c.is_control() => out.push(' '),
            // U+2028/U+2029 and deprecated format characters (P1.3 fix).
            None if is_invisible_format(c) => out.push_str(&format!("<U+{:04X}>", c as u32)),
            None => out.push(c),
        }
    }
    if start > 0 { format!("…{out}") } else { out }
}

fn finding(text: &str, location: Location) -> Option<Finding> {
    finding_from(analyse(text)?, text, location)
}

fn finding_from(a: Analysis, text: &str, location: Location) -> Option<Finding> {
    if a.occurrence_count == 0 {
        return None;
    }
    let mut evidence: Vec<String> = a.occurrences.iter().map(|(i, c)| describe(*i, c)).collect();
    if a.occurrence_count > MAX_LISTED {
        evidence.push(format!(
            "… and {} more control character(s)",
            a.occurrence_count - MAX_LISTED
        ));
    }
    evidence.extend(a.problems.iter().map(|p| format!("problem: {p}")));
    if a.problem_count > MAX_LISTED {
        evidence.push(format!(
            "… and {} more problem(s)",
            a.problem_count - MAX_LISTED
        ));
    }
    if a.matched_across_nodes {
        evidence.push(
            "matched with control(s) in other text of the same paragraph, across \
             transparent inline elements"
                .into(),
        );
    }
    evidence.push(format!("context: {}", snippet(text, a.occurrences[0].0)));

    let (severity, message, remediation) = if a.has_override || !a.problems.is_empty() {
        let mut parts = Vec::new();
        if a.has_override {
            parts.push(
                "directional override (LRO/RLO) forces display order and can make \
                        displayed text differ from its logical content",
            );
        }
        if !a.problems.is_empty() {
            parts.push(if a.matched_across_nodes {
                "unbalanced bidi formatting sequence in this paragraph run"
            } else {
                "unbalanced bidi formatting sequence within this node"
            });
        }
        (
            Severity::Warning,
            format!(
                "Potentially problematic bidi controls: {}",
                parts.join("; ")
            ),
            "Prefer markup (dir attribute, <bdi>) or isolates (LRI/RLI/FSI … PDI) over \
             overrides; ensure every opener has a matching PDF/PDI. Verify the text renders as \
             intended."
                .to_string(),
        )
    } else {
        (
            Severity::Info,
            format!(
                "{} well-formed bidi control character(s) present",
                a.occurrence_count
            ),
            "No action required if intentional. Where possible, prefer markup (dir, <bdi>) to \
             invisible control characters."
                .to_string(),
        )
    };
    Some(Finding {
        rule_id: RULE_ID,
        severity,
        message,
        evidence,
        location: Some(location),
        remediation,
    })
}

/// A finding in document order, possibly waiting for the end of its run.
enum Pending<'a> {
    Done(Finding),
    /// Index into the run's units, the text and its parent element.
    Text(usize, &'a str, Option<ElementRef<'a>>),
}

/// The current run: its text units and matching state.
#[derive(Default)]
struct Run<'a> {
    units: Vec<Analysis>,
    balancer: Balancer,
    pending: Vec<Pending<'a>>,
}

impl<'a> Run<'a> {
    fn add_text(&mut self, text: &'a str, parent: Option<ElementRef<'a>>, at_limit: bool) -> bool {
        let has_control = text.chars().any(|c| lookup(c).is_some());
        if has_control && at_limit {
            return false;
        }
        // A separator alone matters only while something is open.
        if !has_control && !(text.contains('\u{2029}') && !self.balancer.stack.is_empty()) {
            return true;
        }
        let unit = self.units.len();
        self.units.push(Analysis::default());
        self.balancer.feed(&mut self.units, unit, text);
        if has_control {
            self.pending.push(Pending::Text(unit, text, parent));
        }
        true
    }

    fn len(&self) -> usize {
        self.pending.len()
    }

    /// Ends the run and moves its findings, in document order, to `out`.
    fn flush(&mut self, out: &mut Vec<Finding>) {
        self.balancer.finish(&mut self.units);
        for pending in self.pending.drain(..) {
            match pending {
                Pending::Done(f) => out.push(f),
                Pending::Text(unit, text, parent) => {
                    let a = std::mem::take(&mut self.units[unit]);
                    out.extend(finding_from(a, text, text_location(parent)));
                }
            }
        }
        self.units.clear();
    }
}

fn text_location(parent: Option<ElementRef<'_>>) -> Location {
    Location {
        element: parent
            .map(element_path)
            .unwrap_or_else(|| "(document)".into()),
        node: NodeKind::Text,
        attribute: None,
    }
}

/// One traversal with an ancestor stack. Cross-node runs start only in an HTML
/// paragraph, and only transparent inline descendants can continue them.
pub fn check(ctx: &Context<'_>) -> (Vec<Finding>, bool) {
    let mut out = Vec::new();
    let mut run = Run::default();
    let tree_root = ctx.doc.html().tree.root();
    // (node, transparent inline, can participate in an HTML paragraph run)
    let mut stack = vec![(tree_root.id(), false, false)];
    let mut truncated = false;
    'walk: for node in tree_root.descendants().skip(1) {
        let parent = node.parent().expect("a descendant has a parent").id();
        while let Some(&(id, transparent, _)) = stack.last() {
            if id == parent {
                break;
            }
            stack.pop();
            if !transparent {
                run.flush(&mut out);
            }
        }
        let in_paragraph = stack.last().is_some_and(|entry| entry.2);
        match node.value() {
            Node::Element(el) => {
                let Some(er) = ElementRef::wrap(node) else {
                    continue;
                };
                let transparent = is_transparent(er);
                if !transparent {
                    run.flush(&mut out);
                }
                // Attribute iteration order is sorted by name in scraper (deterministic).
                // Each value is an independent unit.
                let mut path = None;
                for (name, value) in el.attrs() {
                    if !value.chars().any(|c| lookup(c).is_some()) {
                        continue;
                    }
                    if out.len() + run.len() == MAX_FINDINGS {
                        truncated = true;
                        break 'walk;
                    }
                    let p = path.get_or_insert_with(|| element_path(er)).clone();
                    let loc = Location {
                        element: p,
                        node: NodeKind::Attribute,
                        attribute: Some(diagnostic_value(name)),
                    };
                    run.pending.extend(finding(value, loc).map(Pending::Done));
                }
                if node.has_children() {
                    let paragraph =
                        el.name() == "p" && &*el.name.ns == "http://www.w3.org/1999/xhtml";
                    stack.push((
                        node.id(),
                        transparent,
                        paragraph || (transparent && in_paragraph),
                    ));
                } else if !transparent {
                    // An empty non-transparent element is still a boundary.
                    run.flush(&mut out);
                }
            }
            Node::Text(t) => {
                if !run.add_text(
                    t,
                    node.parent().and_then(ElementRef::wrap),
                    out.len() + run.len() == MAX_FINDINGS,
                ) {
                    truncated = true;
                    break;
                }
                if !in_paragraph {
                    run.flush(&mut out);
                }
            }
            // Comments are not rendered: analysed alone, and they don't end a run.
            Node::Comment(c) if c.chars().any(|ch| lookup(ch).is_some()) => {
                if out.len() + run.len() == MAX_FINDINGS {
                    truncated = true;
                    break;
                }
                let element = node
                    .parent()
                    .and_then(ElementRef::wrap)
                    .map(element_path)
                    .unwrap_or_else(|| "(document)".into());
                let loc = Location {
                    element,
                    node: NodeKind::Comment,
                    attribute: None,
                };
                run.pending.extend(finding(c, loc).map(Pending::Done));
            }
            _ => {}
        }
    }
    // An early stop is not a paragraph boundary. The unread suffix might
    // close an opener; only publish the pending run if it is already resolved.
    if !truncated || run.balancer.stack.is_empty() {
        run.flush(&mut out);
    }
    (out, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::linter::lint_str;

    #[test]
    fn plain_text_has_no_controls() {
        assert!(analyse("رحلة RUH ← DXB 123").is_none());
    }

    #[test]
    fn marks_and_balanced_isolates_are_well_formed() {
        let a = analyse("الرحلة \u{2066}WK 123\u{2069} \u{200F}").unwrap();
        assert!(a.problems.is_empty() && !a.has_override);
        assert_eq!(a.occurrences.len(), 3);
    }

    #[test]
    fn balanced_embedding_is_well_formed() {
        let a = analyse("\u{202B}نص\u{202C}").unwrap();
        assert!(a.problems.is_empty() && !a.has_override);
    }

    #[test]
    fn override_is_flagged_even_when_balanced() {
        let a = analyse("abc\u{202E}def\u{202C}").unwrap();
        assert!(a.has_override);
        assert!(a.problems.is_empty());
    }

    #[test]
    fn unterminated_isolate_and_stray_pops_are_problems() {
        assert_eq!(analyse("\u{2067}abc").unwrap().problems.len(), 1);
        assert_eq!(analyse("abc\u{2069}").unwrap().problems.len(), 1);
        assert_eq!(analyse("abc\u{202C}").unwrap().problems.len(), 1);
        // PDF may not close across an isolate boundary.
        let a = analyse("\u{202B}x\u{2066}y\u{202C}\u{2069}\u{202C}").unwrap();
        assert!(a.problems.iter().any(|p| p.contains("unmatched")));
        // PDI implicitly closes an embedding opened inside the isolate.
        let a = analyse("\u{2066}\u{202B}x\u{2069}").unwrap();
        assert!(a.problems.is_empty());
    }

    #[test]
    fn explicit_paragraph_separator_prevents_cross_paragraph_matching() {
        let a = analyse("\u{2067}مرحبا\u{2029}there\u{2069}").unwrap();
        assert_eq!(a.problem_count, 2);
        assert!(a.problems[0].contains("paragraph separator"));
        assert!(a.problems[1].contains("unmatched"));
    }

    #[test]
    fn evidence_is_bounded_for_pathological_input() {
        let text = "\u{2067}".repeat(10_000);
        let f = finding(&text, Location::element("p")).unwrap();
        // 20 occurrences + 1 overflow line + 20 problems + 1 overflow line + context
        assert_eq!(f.evidence.len(), 2 * MAX_LISTED + 3);
        assert!(f.evidence.iter().any(|e| e.contains("9980 more problem")));
    }

    #[test]
    fn repeated_unmatched_pop_isolates_count_without_retaining_all_evidence() {
        let text = "\u{202B}".repeat(16_000) + &"\u{2069}".repeat(16_000);
        let a = analyse(&text).unwrap();
        assert_eq!(a.occurrence_count, 32_000);
        assert_eq!(a.problem_count, 32_000);
        assert_eq!(a.occurrences.len(), MAX_LISTED);
        assert_eq!(a.problems.len(), MAX_LISTED);
    }

    #[test]
    fn offsets_are_char_indices() {
        let a = analyse("ab\u{200F}").unwrap();
        assert_eq!(a.occurrences[0].0, 2);
    }

    #[test]
    fn snippet_makes_controls_visible() {
        assert_eq!(snippet("a\u{202E}b", 1), "a<U+202E>b");
        // Separators and deprecated format characters are not printed raw either.
        assert_eq!(
            snippet("\u{2067}a\u{2029}b\u{2028}c\u{206A}", 0),
            "<U+2067>a<U+2029>b<U+2028>c<U+206A>"
        );
    }

    // ---------- P1.3: runs across transparent inline elements ----------

    /// (severity, location element, node kind, problem count) of WKL-003 findings.
    fn wkl003(body: &str) -> Vec<(Severity, String, NodeKind, usize)> {
        lint_str(&format!("<html lang=ar dir=rtl><body>{body}"), false)
            .findings
            .into_iter()
            .filter(|f| f.rule_id == RULE_ID)
            .map(|f| {
                let problems = f
                    .evidence
                    .iter()
                    .filter(|e| e.starts_with("problem"))
                    .count();
                let l = f.location.unwrap();
                (f.severity, l.element, l.node, problems)
            })
            .collect()
    }

    fn severities(body: &str) -> Vec<Severity> {
        wkl003(body).into_iter().map(|f| f.0).collect()
    }

    const RLI: char = '\u{2067}';
    const PDI: char = '\u{2069}';

    #[test]
    fn isolates_balance_across_transparent_inline_elements() {
        use Severity::Info;
        for body in [
            format!("<p>a{RLI}b{PDI}c</p>"),
            format!("<p>a{RLI}<span>WK 1</span>{PDI}c</p>"),
            format!("<p>a{RLI}<b>x</b> <i>y</i> <a href=#g>z</a>{PDI}c</p>"),
            // Nested isolates; the inner pair is split across a nested span.
            format!("<p>{RLI}a<span>\u{2066}b<em>c</em>{PDI}</span>d{PDI}</p>"),
            // Empty elements, whitespace-only text and comments.
            format!("<p>{RLI}<span></span> <span> </span><!-- x --><strong>s</strong>{PDI}</p>"),
            // HTML attributes that cannot change bidi keep the element transparent.
            format!("<p>{RLI}<span lang=en class=c id=i title=t>x</span>{PDI}</p>"),
        ] {
            assert!(severities(&body).iter().all(|s| *s == Info), "{body}");
        }
    }

    #[test]
    fn boundaries_keep_contexts_independent() {
        use Severity::Warning;
        for body in [
            format!("<p>{RLI}a</p><p>b{PDI}</p>"),
            // A paragraph separator in a separate text node of the run.
            format!("<p>{RLI}a<span>\u{2029}</span>b{PDI}</p>"),
            format!("<p>{RLI}<bdi>x</bdi>{PDI}</p>"),
            format!("<p>{RLI}<bdo dir=ltr>x</bdo>{PDI}</p>"),
            format!("<p>{RLI}<span dir=ltr>x</span>{PDI}</p>"),
            format!("<p>{RLI}<span dir=bogus>x</span>{PDI}</p>"),
            format!("<p>{RLI}<span style=\"display:block\">x</span>{PDI}</p>"),
            format!("<p>{RLI}<span hidden>x</span>{PDI}</p>"),
            format!("<p>{RLI}a<br>b{PDI}</p>"),
            format!("<p>{RLI}<img alt=x>{PDI}</p>"),
            format!("<p>{RLI}<q>x</q>{PDI}</p>"),
            format!("<p>{RLI}<script>var x;</script>{PDI}</p>"),
            format!("<p>{RLI}<svg><a>x</a></svg>{PDI}</p>"),
            format!("<div>{RLI}<p>x</p>{PDI}</div>"),
            // The parser closes the first <p>: two paragraphs.
            format!("<p>{RLI}a<p>b{PDI}"),
        ] {
            assert_eq!(severities(&body), [Warning, Warning], "{body}");
        }
    }

    #[test]
    fn cross_node_matching_needs_an_html_paragraph_and_a_transparent_path() {
        use Severity::{Info, Warning};
        for html in [
            format!("{RLI}<span>x</span>{PDI}"),
            format!("<div>{RLI}<span>x</span>{PDI}</div>"),
            format!("<p><q>{RLI}<span>x</span>{PDI}</q></p>"),
            format!("<p>{RLI}<math><mi>x</mi></math>{PDI}</p>"),
        ] {
            assert_eq!(severities(&html), [Warning, Warning], "{html}");
        }
        assert_eq!(severities(&format!("<div>{RLI}x{PDI}</div>")), [Info]);
        assert_eq!(
            severities(&format!("<p dir=rtl>{RLI}<span>x</span>{PDI}</p>")),
            [Info, Info]
        );
    }

    #[test]
    fn line_separators_and_independent_comments_preserve_the_text_run() {
        let f = wkl003(&format!(
            "<p>{RLI}<!--{PDI}--><span>\u{2028}</span>{PDI}</p>"
        ));
        assert_eq!(
            f.iter().map(|x| (x.0, x.2)).collect::<Vec<_>>(),
            [
                (Severity::Info, NodeKind::Text),
                (Severity::Warning, NodeKind::Comment),
                (Severity::Info, NodeKind::Text)
            ]
        );
    }

    #[test]
    fn paragraph_separator_within_one_node_is_one_finding() {
        let f = wkl003(&format!("<p>{RLI}a\u{2029}b{PDI}</p>"));
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].0, f[0].3), (Severity::Warning, 2));
    }

    #[test]
    fn unmatched_openers_and_closers_are_reported_where_they_occur() {
        let f = wkl003(&format!("<p>a{RLI}<span>b</span>c</p>"));
        assert_eq!(f.len(), 1);
        assert_eq!(
            (f[0].0, f[0].1.as_str(), f[0].3),
            (Severity::Warning, "html > body > p", 1)
        );
        let f = wkl003(&format!("<p>a<span>b{PDI}</span>c</p>"));
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].1, "html > body > p > span");
        // One pair matched across nodes, a second opener left open.
        let f = wkl003(&format!("<p>{RLI}<span>{PDI}{RLI}</span></p>"));
        assert_eq!(f[0].0, Severity::Info);
        assert_eq!((f[1].0, f[1].3), (Severity::Warning, 1));
    }

    #[test]
    fn attribute_values_are_independent_of_each_other_and_of_text() {
        let f = wkl003(&format!(
            "<p><a title=\"{RLI}\" aria-label=\"{PDI}\">x</a></p>"
        ));
        assert_eq!(f.len(), 2);
        assert!(
            f.iter()
                .all(|x| x.0 == Severity::Warning && x.2 == NodeKind::Attribute)
        );
        // An attribute opener does not balance text inside the element, and an
        // attribute on a transparent span does not interrupt a text run.
        let f = wkl003(&format!("<p title=\"{RLI}\">a{PDI}</p>"));
        assert_eq!(
            f.iter().map(|x| x.0).collect::<Vec<_>>(),
            [Severity::Warning; 2]
        );
        let f = wkl003(&format!("<p>{RLI}<span title=\"{PDI}\">x</span>{PDI}</p>"));
        assert_eq!(
            f.iter().map(|x| (x.0, x.2)).collect::<Vec<_>>(),
            [
                (Severity::Info, NodeKind::Text),
                (Severity::Warning, NodeKind::Attribute),
                (Severity::Info, NodeKind::Text),
            ],
            "document order is kept"
        );
    }

    #[test]
    fn balanced_overrides_across_nodes_still_warn() {
        let f = wkl003("<p>a\u{202E}<span>b</span>\u{202C}c</p>");
        assert_eq!(f.len(), 2);
        // The override is a warning where it occurs; its terminator alone is not.
        assert_eq!((f[0].0, f[0].3), (Severity::Warning, 0));
        assert_eq!(f[1].0, Severity::Info);
    }

    #[test]
    fn terminator_types_are_not_interchangeable_across_nodes() {
        use Severity::{Info, Warning};
        // PDF cannot close an isolate; PDI cannot close an embedding alone.
        assert_eq!(
            severities(&format!("<p>{RLI}<span>x</span>\u{202C}</p>")),
            [Warning, Warning]
        );
        assert_eq!(
            severities(&format!("<p>\u{202B}<span>x</span>{PDI}</p>")),
            [Warning, Warning]
        );
        // PDF cannot close an embedding across an open isolate: only the first
        // PDF is unmatched; PDI then closes RLI and the last PDF closes RLE.
        assert_eq!(
            severities(&format!(
                "<p>\u{202B}{RLI}<b>x</b>\u{202C}{PDI}\u{202C}</p>"
            )),
            [Info, Warning]
        );
        // Embedding inside an isolate: PDI closes both (UAX #9).
        assert_eq!(
            severities(&format!("<p>{RLI}<b>\u{202B}x</b>{PDI}</p>")),
            [Info, Info, Info]
        );
        // Isolate inside an embedding, balanced.
        assert_eq!(
            severities(&format!("<p>\u{202B}<b>{RLI}x{PDI}</b>\u{202C}</p>")),
            [Info, Info, Info]
        );
    }

    #[test]
    fn findings_and_evidence_stay_bounded_across_runs() {
        // The cap keeps the first 1,000 finalized findings.
        let body = format!("<p><span>{RLI}x{PDI}</span></p>").repeat(2_000);
        let (findings, truncated) = {
            let doc = crate::Document::parse(&body);
            let r = crate::linter::lint(&doc, &Default::default());
            let bidi = r.findings.iter().filter(|f| f.rule_id == RULE_ID).count();
            (bidi, r.truncated)
        };
        assert!(truncated);
        assert_eq!(findings, MAX_FINDINGS);
        // Many problems in one node of a run: listed up to the limit, the rest counted.
        let f = wkl003(&format!(
            "<p>{}<span>x</span></p>",
            RLI.to_string().repeat(500)
        ));
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].3, MAX_LISTED);
    }

    #[test]
    fn truncation_does_not_turn_unread_pairs_into_unmatched_openers() {
        let body = format!(
            "<p>{RLI}x{PDI}</p><p>{}{}</p>",
            format!("<span>{RLI}</span>").repeat(MAX_FINDINGS - 1),
            format!("<span>{PDI}</span>").repeat(MAX_FINDINGS - 1),
        );
        let result = lint_str(&body, false);
        let bidi: Vec<_> = result
            .findings
            .iter()
            .filter(|f| f.rule_id == RULE_ID)
            .collect();
        assert!(result.truncated);
        assert_eq!(bidi.len(), 1);
        assert_eq!(bidi[0].severity, Severity::Info);
    }

    #[test]
    fn finding_cap_is_applied_within_one_elements_attributes() {
        let attrs: String = (0..MAX_FINDINGS + 5)
            .map(|i| format!(" data-{i:04}=\"{RLI}x{PDI}\""))
            .collect();
        let result = lint_str(&format!("<p{attrs}>x</p>"), false);
        let bidi: Vec<_> = result
            .findings
            .iter()
            .filter(|f| f.rule_id == RULE_ID)
            .collect();
        assert!(result.truncated);
        assert_eq!(bidi.len(), MAX_FINDINGS);
        assert_eq!(
            bidi.last()
                .unwrap()
                .location
                .as_ref()
                .unwrap()
                .attribute
                .as_deref(),
            Some("data-0999")
        );
    }

    #[test]
    fn check_reports_attributes_text_and_entities_with_locations() {
        let r = lint_str(
            "<html lang=en><body><p title=\"x&#x202E;y\">ok</p><div><span>a&#x2067;b</span></div>",
            false,
        );
        let f: Vec<_> = r.findings.iter().filter(|f| f.rule_id == RULE_ID).collect();
        assert_eq!(f.len(), 2);
        let l0 = f[0].location.as_ref().unwrap();
        assert_eq!(l0.element, "html > body > p");
        assert_eq!(l0.attribute.as_deref(), Some("title"));
        assert_eq!(f[0].severity, Severity::Warning);
        let l1 = f[1].location.as_ref().unwrap();
        assert_eq!(l1.element, "html > body > div > span");
        assert_eq!(l1.node, NodeKind::Text);
    }
}
