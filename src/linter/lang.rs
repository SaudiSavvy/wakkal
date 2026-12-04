//! WKL-001 — Document language declaration.

use scraper::{ElementRef, Node};

use super::script::{MIN_LETTERS, NON_PROSE, ScriptProfile};
use super::{Context, Finding, Location, PrimaryScript, Severity};
use crate::document::element_path;
use crate::report::diagnostic_value;

pub const RULE_ID: &str = "WKL-001";

/// At most this many descendant findings; the rest are counted in the last one.
const SCOPE_FINDING_LIMIT: usize = 20;
/// A probable descendant mismatch needs at least this many whole words in the
/// contradicting script. Product names, brands and short quotations are usually
/// one to three words, so four or fewer words don't count as evidence.
const MIN_CONTRADICTING_WORDS: usize = 5;
/// ... and the contradicting script must account for at least this share (in
/// percent) of the passage's word letters. Bilingual sentences with embedded names
/// stay below it.
const CONTRADICTING_SHARE_PERCENT: usize = 75;

/// Primary language subtags conventionally written in Arabic script.
/// Curated, not exhaustive. A `-Arab` script subtag is accepted for any language.
const ARABIC_SCRIPT_LANGS: &[&str] = &[
    // Arabic macrolanguage and common varieties
    "ar", "arb", "arz", "apc", "ajp", "acm", "afb", "ary", "aeb", "ars", "acw", "ayl", "ayh", "ayn",
    "acx", "apd", "abv", "shu", "ssh", // Other Arabic-script languages
    "fa", "pes", "prs", "ur", "ps", "pbt", "ckb", "sd", "ug", "ks", "pnb", "skr", "bal", "azb",
    "glk", "mzn", "bqi", "lrc",
];

pub fn check(ctx: &Context<'_>) -> Vec<Finding> {
    let Some(root) = ctx.doc.root() else {
        return Vec::new();
    };
    let scopes = LangScopes::analyse(ctx);
    let mut findings = check_root(ctx, root, &scopes);
    findings.extend(scopes.findings());
    findings
}

fn check_root(ctx: &Context<'_>, root: ElementRef<'_>, scopes: &LangScopes<'_>) -> Vec<Finding> {
    let evidence_profile = ctx.profile_evidence();

    let Some(raw) = root.value().attr("lang") else {
        let (severity, message) = missing_severity(ctx, "has no lang attribute");
        return vec![Finding {
            rule_id: RULE_ID,
            severity,
            message,
            evidence: vec![
                "<html> element has no lang attribute".into(),
                evidence_profile,
            ],
            location: Some(Location::element("html")),
            remediation: remediation_missing(ctx),
        }];
    };

    let value = raw;
    let shown = diagnostic_value(raw);
    if value.is_empty() {
        let (severity, message) = missing_severity(
            ctx,
            "has an empty lang attribute (language explicitly unknown)",
        );
        return vec![Finding {
            rule_id: RULE_ID,
            severity,
            message,
            evidence: vec![format!("<html lang=\"{shown}\">"), evidence_profile],
            location: Some(Location::element("html")),
            remediation: remediation_missing(ctx),
        }];
    }

    let Some(tag) = LangTag::parse(value) else {
        return vec![Finding {
            rule_id: RULE_ID,
            severity: Severity::Warning,
            message: format!("Document lang \"{shown}\" is not a well-formed BCP 47 language tag"),
            evidence: vec![format!("<html lang=\"{shown}\">")],
            location: Some(Location::element("html")),
            remediation: "Use a BCP 47 tag such as \"ar\", \"ar-SA\" or \"en\" (hyphen-separated, \
                          not underscore)."
                .into(),
        }];
    };

    // The declared root language governs only text that inherits it.
    let basis = scopes.root_basis(ctx, raw);
    let mut evidence = vec![format!("<html lang=\"{shown}\">"), evidence_profile];
    evidence.extend(basis.note);
    if !ctx.assume_arabic {
        let unresolved: usize = scopes
            .scopes
            .iter()
            .filter(|s| {
                matches!(
                    s.declared,
                    Declared::Empty | Declared::UnknownScript | Declared::Malformed
                )
            })
            .map(|s| s.profile.total())
            .sum();
        if unresolved > 0 {
            evidence.push(format!(
                "{unresolved} letters in descendants with explicitly unknown language, unresolved script, \
                 or malformed metadata are counted as conservative evidence. Those scopes do not inherit the root tag."
            ));
        }
    }
    let arabic_primary = ctx.assume_arabic || basis.profile.primary() == PrimaryScript::Arabic;
    let latin_primary = !ctx.assume_arabic && basis.profile.primary() == PrimaryScript::Latin;

    if arabic_primary && tag.is_arabic_script == Some(false) {
        return vec![Finding {
            rule_id: RULE_ID,
            severity: Severity::Warning,
            message: format!(
                "Document lang \"{shown}\" does not denote an Arabic-script language, \
                 but the content appears to be Arabic-script primary"
            ),
            evidence,
            location: Some(Location::element("html")),
            remediation: "If the page is Arabic, declare lang=\"ar\" (or a regional tag such as \
                          \"ar-AE\") on <html>; mark embedded other-language passages with their own \
                          lang attribute."
                .into(),
        }];
    }

    if latin_primary && tag.is_arabic_script == Some(true) {
        return vec![Finding {
            rule_id: RULE_ID,
            severity: Severity::Warning,
            message: format!(
                "Document lang \"{shown}\" denotes an Arabic-script language, \
                 but the content appears to be Latin-script primary"
            ),
            evidence,
            location: Some(Location::element("html")),
            remediation: "Declare the language the page content is actually written in, or verify \
                          that the Arabic version of the page is being served."
                .into(),
        }];
    }

    Vec::new()
}

/// What a descendant `lang` attribute declares about the writing system.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Declared {
    /// Well-formed tag denoting an Arabic-script language (or `-Arab`).
    Arabic,
    /// A Latin-script declaration.
    Latin,
    /// A recognized explicit script outside the Arabic and Latin classes.
    OtherScript,
    /// A known non-Arabic default with no specific script claim for this check.
    NonArabicDefault,
    /// Well-formed tag without a known script (`und`, `mul`, `zxx`, private use, grandfathered).
    UnknownScript,
    /// `lang=""`: language explicitly unknown.
    Empty,
    /// Not a well-formed BCP 47 tag (confirmed syntax error).
    Malformed,
}

/// Text of one element with a `lang` attribute below `<html>`, excluding text
/// inside nested elements that carry their own `lang`.
struct LangScope<'a> {
    element: ElementRef<'a>,
    raw: &'a str,
    declared: Declared,
    /// All prose letters.
    profile: ScriptProfile,
    prose: Prose,
    paragraph: Option<ElementRef<'a>>,
    paragraph_prose: Prose,
    contradictory_paragraph: Option<Prose>,
}

#[derive(Clone, Copy, Default)]
struct Prose {
    letters: ScriptProfile,
    contradicting_words: usize,
}

impl Prose {
    fn include(&mut self, other: Self) {
        self.letters.include(other.letters);
        self.contradicting_words += other.contradicting_words;
    }

    fn contradicts(self, declared: Declared) -> bool {
        let letters = declared.contradicting(&self.letters);
        self.contradicting_words >= MIN_CONTRADICTING_WORDS
            && letters >= MIN_LETTERS
            && 100 * letters >= CONTRADICTING_SHARE_PERCENT * self.letters.total()
    }
}

impl Declared {
    fn contradicting(self, p: &ScriptProfile) -> usize {
        match self {
            Self::Arabic => p.latin + p.other,
            Self::Latin => p.arabic + p.other,
            Self::OtherScript => p.arabic + p.latin,
            Self::NonArabicDefault => p.arabic,
            _ => 0,
        }
    }
}

impl<'a> LangScope<'a> {
    fn finish_paragraph(&mut self) {
        if self.paragraph.is_some()
            && self.contradictory_paragraph.is_none()
            && self.paragraph_prose.contradicts(self.declared)
        {
            self.contradictory_paragraph = Some(self.paragraph_prose);
        }
        self.paragraph_prose = Prose::default();
    }

    fn add_text(&mut self, text: &str, literal: bool, paragraph: Option<ElementRef<'a>>) {
        self.profile.add_text(text);
        if literal
            || !matches!(
                self.declared,
                Declared::Arabic
                    | Declared::Latin
                    | Declared::OtherScript
                    | Declared::NonArabicDefault
            )
        {
            return;
        }
        if self.paragraph != paragraph {
            self.finish_paragraph();
            self.paragraph = paragraph;
        }
        let mut prose = Prose::default();
        for token in text.split_whitespace() {
            let word = token.trim_matches(|c: char| !c.is_alphanumeric());
            if word
                .chars()
                .any(|c| c.is_numeric() || (c.is_ascii_punctuation() && c != '\''))
            {
                continue;
            }
            let p = ScriptProfile::of_text(word);
            let short_capitals =
                p.latin == p.total() && p.total() <= 5 && !word.chars().any(char::is_lowercase);
            if p.total() < 2 || short_capitals {
                continue;
            }
            if 2 * self.declared.contradicting(&p) > p.total() {
                prose.contradicting_words += 1;
            }
            prose.letters.include(p);
        }
        self.prose.include(prose);
        if paragraph.is_some() {
            self.paragraph_prose.include(prose);
        }
    }

    /// Only the Arabic and Latin classes can positively justify excluding a scope.
    fn consistent(&self) -> bool {
        let matching = match self.declared {
            Declared::Arabic => self.profile.arabic,
            Declared::Latin => self.profile.latin,
            _ => return false,
        };
        2 * matching > self.profile.total()
    }

    fn contradiction(&self) -> Option<(Prose, &'static str)> {
        if self.prose.contradicts(self.declared) {
            Some((self.prose, "this scope"))
        } else {
            self.contradictory_paragraph
                .map(|p| (p, "a paragraph in this scope"))
        }
    }

    fn mismatch_finding(&self) -> Finding {
        let shown = diagnostic_value(self.raw);
        let path = element_path(self.element);
        let (prose, sample) = self
            .contradiction()
            .expect("scope was selected for a mismatch");
        let w = prose.letters;
        let (declares, content) = match self.declared {
            Declared::Arabic => ("denotes an Arabic-script language", "non-Arabic-script"),
            Declared::Latin if w.arabic >= w.other => {
                ("denotes a Latin-script language", "Arabic-script")
            }
            Declared::Latin => ("denotes a Latin-script language", "non-Latin-script"),
            Declared::OtherScript => ("declares a different script", "Arabic- or Latin-script"),
            Declared::NonArabicDefault => {
                ("does not denote an Arabic-script language", "Arabic-script")
            }
            _ => unreachable!("unresolved declarations cannot have a script mismatch"),
        };
        Finding {
            rule_id: RULE_ID,
            severity: Severity::Warning,
            message: format!(
                "lang=\"{shown}\" {declares}, but {sample} contains predominantly \
                 {content} prose (probable mismatch)"
            ),
            evidence: vec![
                format!("lang=\"{shown}\" on {path}"),
                format!(
                    "word letters in {sample}: arabic-script={}, latin={}, other={}; \
                     {} words mainly in a script inconsistent with the declaration",
                    w.arabic, w.latin, w.other, prose.contradicting_words
                ),
            ],
            location: Some(Location::element(path)),
            remediation: "Declare the language this passage is written in, using an explicit script subtag if needed. Verify the language with a reader of the passage.".into(),
        }
    }

    fn malformed_finding(&self) -> Finding {
        let shown = diagnostic_value(self.raw);
        let path = element_path(self.element);
        Finding {
            rule_id: RULE_ID,
            severity: Severity::Warning,
            message: format!("lang \"{shown}\" is not a well-formed BCP 47 language tag"),
            evidence: vec![format!("lang=\"{shown}\" on {path}")],
            location: Some(Location::element(path)),
            remediation: "Use a BCP 47 tag such as \"ar\", \"ar-SA\" or \"en\" (hyphen-separated, \
                          not underscore), or lang=\"\" if the language is unknown."
                .into(),
        }
    }
}

struct LangScopes<'a> {
    /// Prose letters whose nearest `lang` is on `<html>` (or absent).
    root: ScriptProfile,
    /// In document order.
    scopes: Vec<LangScope<'a>>,
}

struct RootBasis {
    profile: ScriptProfile,
    note: Option<String>,
}

impl<'a> LangScopes<'a> {
    /// One traversal with an ancestor stack: each text node is attributed to its
    /// nearest element with a `lang` attribute, without per-node ancestor walks.
    fn analyse(ctx: &Context<'a>) -> Self {
        let tree_root = ctx.doc.html().tree.root();
        let html_id = ctx.doc.root().map(|r| r.id());
        let mut root = ScriptProfile::default();
        let mut scopes: Vec<LangScope<'a>> = Vec::new();
        // Node, language scope, code-like content, non-prose content, nearest paragraph.
        let mut stack = vec![(tree_root.id(), None::<usize>, false, false, None)];
        for node in tree_root.descendants().skip(1) {
            let parent = node.parent().expect("a descendant has a parent").id();
            while stack.last().is_some_and(|(id, ..)| *id != parent) {
                stack.pop();
            }
            let (_, mut scope, mut literal, mut hidden, mut paragraph) =
                *stack.last().expect("the tree root is an ancestor");
            if let Some(el) = ElementRef::wrap(node) {
                let name = el.value().name();
                hidden |= NON_PROSE.contains(&name);
                literal |= matches!(name, "code" | "kbd" | "pre" | "samp" | "var");
                if name == "p" && &*el.value().name.ns == "http://www.w3.org/1999/xhtml" {
                    paragraph = Some(el);
                }
                if let Some(raw) = el.value().attr("lang")
                    && !hidden
                    && Some(el.id()) != html_id
                {
                    let declared = if raw.is_empty() {
                        Declared::Empty
                    } else {
                        LangTag::parse(raw).map_or(Declared::Malformed, |tag| tag.declared)
                    };
                    scopes.push(LangScope {
                        element: el,
                        raw,
                        declared,
                        profile: ScriptProfile::default(),
                        prose: Prose::default(),
                        paragraph: None,
                        paragraph_prose: Prose::default(),
                        contradictory_paragraph: None,
                    });
                    scope = Some(scopes.len() - 1);
                }
            } else if let Node::Text(text) = node.value()
                && !hidden
            {
                match scope {
                    None => root.add_text(text),
                    Some(i) => scopes[i].add_text(text, literal, paragraph),
                }
            }
            if node.has_children() {
                stack.push((node.id(), scope, literal, hidden, paragraph));
            }
        }
        for scope in &mut scopes {
            scope.finish_paragraph();
        }
        Self { root, scopes }
    }

    /// The profile the root declaration is compared with. Text in descendant
    /// scopes is left out when the scope's declaration is supported by a strict
    /// majority of its letters and differs from the root tag, or when the scope
    /// qualifies as a probable mismatch. Unsupported, empty, malformed and script-unknown scopes stay in.
    /// Falls back to the whole-document profile when too little text remains.
    fn root_basis(&self, ctx: &Context<'_>, root_tag: &str) -> RootBasis {
        let whole = RootBasis {
            profile: ctx.profile,
            note: None,
        };
        if ctx.assume_arabic {
            return whole;
        }
        let (mut retained, mut consistent, mut mismatched) = (self.root, 0, 0);
        for scope in &self.scopes {
            if scope.contradiction().is_some() {
                mismatched += scope.profile.total();
            } else if scope.consistent() && !scope.raw.eq_ignore_ascii_case(root_tag) {
                consistent += scope.profile.total();
            } else {
                retained.include(scope.profile);
            }
        }
        if consistent + mismatched == 0 {
            return whole;
        }
        let left_out = format!(
            "{consistent} letters in descendant lang scopes consistent with their declared \
             script and {mismatched} letters in probable-mismatch scopes (including any omitted from output)"
        );
        if retained.total() < MIN_LETTERS {
            return RootBasis {
                note: Some(format!(
                    "{left_out}, but fewer than {MIN_LETTERS} letters remain outside them; \
                     whole-document profile used"
                )),
                ..whole
            };
        }
        RootBasis {
            profile: retained,
            note: Some(format!(
                "root-language text: arabic-script={}, latin={}, other={}; primary script: {}; \
                 not counted: {left_out}",
                retained.arabic,
                retained.latin,
                retained.other,
                retained.primary().as_str()
            )),
        }
    }

    /// Malformed descendant tags (syntax) and probable mismatches, in document
    /// order, bounded.
    fn findings(&self) -> Vec<Finding> {
        // Select first, build later: element paths are only computed for emitted findings.
        let mut candidates = self
            .scopes
            .iter()
            .filter(|s| s.declared == Declared::Malformed || s.contradiction().is_some());
        let mut findings: Vec<Finding> = candidates
            .by_ref()
            .take(SCOPE_FINDING_LIMIT)
            .map(|s| {
                if s.declared == Declared::Malformed {
                    s.malformed_finding()
                } else {
                    s.mismatch_finding()
                }
            })
            .collect();
        let (syntax, mismatches) = candidates.fold((0, 0), |(syntax, mismatches), scope| {
            if scope.declared == Declared::Malformed {
                (syntax + 1, mismatches)
            } else {
                (syntax, mismatches + 1)
            }
        });
        let omitted = syntax + mismatches;
        if omitted > 0
            && let Some(last) = findings.last_mut()
        {
            last.evidence.push(format!(
                "{omitted} additional descendant language finding(s) omitted: {syntax} malformed tags and {mismatches} probable mismatches"
            ));
        }
        findings
    }
}

fn missing_severity(ctx: &Context<'_>, what: &str) -> (Severity, String) {
    if ctx.arabic_primary() {
        let kind = if ctx.assume_arabic {
            "Arabic-primary"
        } else {
            "Arabic-script-primary"
        };
        (Severity::Error, format!("{kind} document {what}"))
    } else {
        let detail = match ctx.profile.primary() {
            PrimaryScript::Mixed | PrimaryScript::Insufficient => {
                "; the primary script could not be determined from content"
            }
            _ => "",
        };
        (Severity::Warning, format!("Document {what}{detail}"))
    }
}

fn remediation_missing(ctx: &Context<'_>) -> String {
    if ctx.assume_arabic {
        "Add lang=\"ar\" (or a regional tag such as \"ar-SA\") to the <html> element.".into()
    } else {
        "Add a lang attribute to <html> declaring the page's primary language, e.g. lang=\"ar\" for Arabic or \
         lang=\"fa\" for Persian."
            .into()
    }
}

// RFC 5646 grandfathered tags precede the ordinary language-tag grammar.
const GRANDFATHERED: &[&str] = &[
    "art-lojban",
    "cel-gaulish",
    "en-gb-oed",
    "i-ami",
    "i-bnn",
    "i-default",
    "i-enochian",
    "i-hak",
    "i-klingon",
    "i-lux",
    "i-mingo",
    "i-navajo",
    "i-pwn",
    "i-tao",
    "i-tay",
    "i-tsu",
    "no-bok",
    "no-nyn",
    "sgn-be-fr",
    "sgn-be-nl",
    "sgn-ch-de",
    "zh-guoyu",
    "zh-hakka",
    "zh-min",
    "zh-min-nan",
    "zh-xiang",
];

/// BCP 47 well-formedness checking, without an IANA registry lookup.
struct LangTag {
    is_arabic_script: Option<bool>,
    declared: Declared,
}

impl LangTag {
    fn parse(value: &str) -> Option<Self> {
        let unknown_script = Self {
            is_arabic_script: None,
            declared: Declared::UnknownScript,
        };
        if GRANDFATHERED
            .iter()
            .any(|tag| value.eq_ignore_ascii_case(tag))
        {
            return Some(unknown_script);
        }

        let mut parts = value.split('-').peekable();
        let primary = parts.next()?;
        let alpha = |s: &str| s.bytes().all(|b| b.is_ascii_alphabetic());
        let alnum = |s: &str, min| {
            (min..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric())
        };
        if primary.eq_ignore_ascii_case("x") {
            return (parts.peek().is_some() && parts.all(|part| alnum(part, 1)))
                .then_some(unknown_script);
        }
        if !(2..=8).contains(&primary.len()) || !alpha(primary) {
            return None;
        }
        if primary.len() <= 3 {
            for _ in 0..3 {
                parts.next_if(|s| s.len() == 3 && alpha(s));
            }
        }
        let script = parts.next_if(|s| s.len() == 4 && alpha(s));
        parts.next_if(|s| {
            s.len() == 2 && alpha(s) || s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit())
        });

        let mut variants = std::collections::HashSet::new();
        while let Some(variant) = parts.next_if(|s| {
            alnum(s, 5) || s.len() == 4 && alnum(s, 4) && s.as_bytes()[0].is_ascii_digit()
        }) {
            if !variants.insert(variant.to_ascii_lowercase()) {
                return None;
            }
        }
        let mut extensions = std::collections::HashSet::new();
        while let Some(singleton) = parts.next_if(|s| s.len() == 1 && alnum(s, 1)) {
            if singleton.eq_ignore_ascii_case("x") {
                parts.next_if(|s| alnum(s, 1))?;
                if !parts.by_ref().all(|part| alnum(part, 1)) {
                    return None;
                }
                break;
            }
            if !extensions.insert(singleton.as_bytes()[0].to_ascii_lowercase()) {
                return None;
            }
            parts.next_if(|s| alnum(s, 2))?;
            while parts.next_if(|s| alnum(s, 2)).is_some() {}
        }
        // A private-use tail consumes the iterator. Any other leftover subtag is invalid.
        if parts.next().is_some() {
            return None;
        }

        if let Some(script) = script {
            let script = script.to_ascii_lowercase();
            let declared = match script.as_str() {
                "arab" => Declared::Arabic,
                "latn" => Declared::Latin,
                "cyrl" | "deva" | "grek" | "hani" | "hans" | "hant" | "hebr" | "jpan" | "kore"
                | "hang" | "thai" => Declared::OtherScript,
                _ => Declared::UnknownScript,
            };
            return Some(Self {
                is_arabic_script: match declared {
                    Declared::Arabic => Some(true),
                    Declared::Latin | Declared::OtherScript => Some(false),
                    _ => None,
                },
                declared,
            });
        }
        if ["und", "mul", "zxx"]
            .iter()
            .any(|s| primary.eq_ignore_ascii_case(s))
        {
            return Some(unknown_script);
        }
        let arabic = ARABIC_SCRIPT_LANGS
            .iter()
            .any(|lang| primary.eq_ignore_ascii_case(lang));
        // Keep the legacy root comparison for ordinary language tags. The more
        // conservative descendant classification must have positive script evidence.
        let latin = [
            "af", "ca", "cs", "da", "de", "en", "es", "et", "fi", "fil", "fr", "ga", "hr", "hu",
            "id", "is", "it", "lt", "lv", "ms", "nb", "nl", "nn", "pl", "pt", "ro", "sk", "sl",
            "sq", "sv", "sw", "tl", "tr", "vi",
        ]
        .iter()
        .any(|lang| primary.eq_ignore_ascii_case(lang));
        let non_arabic_default = [
            "am", "be", "bg", "bn", "el", "gu", "he", "hi", "hy", "ja", "ka", "km", "kn", "ko",
            "lo", "ml", "mr", "my", "ne", "ru", "si", "ta", "te", "th", "uk", "yi", "zh",
        ]
        .iter()
        .any(|lang| primary.eq_ignore_ascii_case(lang));
        Some(Self {
            is_arabic_script: Some(arabic),
            declared: if arabic {
                Declared::Arabic
            } else if latin {
                Declared::Latin
            } else if non_arabic_default {
                Declared::NonArabicDefault
            } else {
                Declared::UnknownScript
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::linter::{Severity, lint_str};

    const AR: &str = "مرحبا بكم في موقع شركة الطيران التجريبية للحجز";
    const EN: &str = "Welcome to the fictional airline booking website";

    fn wkl001(html: &str, assume: bool) -> Vec<(Severity, String)> {
        lint_str(html, assume)
            .findings
            .into_iter()
            .filter(|f| f.rule_id == "WKL-001")
            .map(|f| (f.severity, f.message))
            .collect()
    }

    #[test]
    fn arabic_script_metadata_is_compatible() {
        assert!(wkl001(&format!("<html lang=ar dir=rtl><p>{AR}</p>"), false).is_empty());
        assert!(wkl001(&format!("<html lang=ar-SA><p>{AR}</p>"), false).is_empty());
        assert!(
            wkl001(
                "<html lang=fa><p>به وبگاه شرکت هواپیمایی خوش آمدید و سفر خوبی داشته باشید",
                false
            )
            .is_empty()
        );
        assert!(wkl001(&format!("<html lang=ms-Arab><p>{AR}</p>"), false).is_empty());
    }

    #[test]
    fn arabic_missing_lang_is_error() {
        let f = wkl001(&format!("<html><p>{AR}</p>"), false);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].0, Severity::Error);
    }

    #[test]
    fn arabic_empty_lang_is_error() {
        let f = wkl001(&format!("<html lang=\"\"><p>{AR}</p>"), false);
        assert_eq!(f[0].0, Severity::Error);
        assert!(f[0].1.contains("empty"));
    }

    #[test]
    fn arabic_with_en_lang_is_mismatch_warning() {
        let f = wkl001(&format!("<html lang=en><p>{AR}</p>"), false);
        assert_eq!(f[0].0, Severity::Warning);
        assert!(f[0].1.contains("does not denote"));
    }

    #[test]
    fn english_with_en_is_clean_and_english_missing_is_warning() {
        assert!(wkl001(&format!("<html lang=en><p>{EN}</p>"), false).is_empty());
        let f = wkl001(&format!("<html><p>{EN}</p>"), false);
        assert_eq!(f[0].0, Severity::Warning);
    }

    #[test]
    fn english_declared_ar_is_mismatch() {
        let f = wkl001(&format!("<html lang=ar><p>{EN}</p>"), false);
        assert_eq!(f[0].0, Severity::Warning);
    }

    #[test]
    fn uncertain_content_missing_lang_is_warning_not_error() {
        let f = wkl001("<html><p>مرحبا</p></html>", false);
        assert_eq!(f[0].0, Severity::Warning);
        assert!(f[0].1.contains("could not be determined"));
    }

    #[test]
    fn assume_arabic_escalates_missing_lang() {
        let f = wkl001("<html><p>مرحبا</p></html>", true);
        assert_eq!(f[0].0, Severity::Error);
    }

    #[test]
    fn malformed_tag_is_warning() {
        for bad in [
            "ar_SA",
            "a",
            "ar--SA",
            "123",
            "ar-SA-Arab",
            "en-a",
            "x",
            "i-madeup",
            "ar-a-foo-A-bar",
            "sl-rozaj-ROZAJ",
            " ar ",
        ] {
            let f = wkl001(&format!("<html lang=\"{bad}\"><p>{AR}</p>"), false);
            assert_eq!(f.len(), 1, "{bad}");
            assert!(f[0].1.contains("well-formed"), "{bad}");
        }
    }

    #[test]
    fn only_the_grammar_script_position_sets_the_script() {
        for valid in [
            "ar-a-Arab",
            "ar-x-private",
            "ar-Arab-SA",
            "i-klingon",
            "x-custom",
            "und",
        ] {
            assert!(
                wkl001(&format!("<html lang={valid}><p>{AR}"), false).is_empty(),
                "{valid}"
            );
        }
        for non_arabic in ["en-x-Arab", "en-a-Arab"] {
            let findings = wkl001(&format!("<html lang={non_arabic}><p>{AR}"), false);
            assert!(findings[0].1.contains("does not denote"), "{non_arabic}");
        }
    }

    // ---------- P1.2: descendant language scopes ----------

    fn wkl001_at(html: &str, assume: bool) -> Vec<(Severity, String, String)> {
        lint_str(html, assume)
            .findings
            .into_iter()
            .filter(|f| f.rule_id == "WKL-001")
            .map(|f| (f.severity, f.location.unwrap().element, f.message))
            .collect()
    }

    fn long(text: &str) -> String {
        [text; 3].join(" ")
    }

    const FA: &str = "هواپیمایی نمونه پروازهای روزانه میان شهرهای اصلی منطقه دارد";
    const UR: &str = "مثال ایئر خطے کے بڑے شہروں کے درمیان روزانہ پروازیں چلاتی ہے";

    #[test]
    fn consistent_descendant_scopes_do_not_distort_the_root() {
        for (root, scope, text) in [("en", "ar", AR), ("ar", "en", EN), ("en", "fa", FA)] {
            let own = if root == "en" { EN } else { AR };
            let html = format!(
                "<html lang={root}><p>{own}</p><section lang={scope}>{}</section>",
                long(text)
            );
            assert!(wkl001(&html, false).is_empty(), "{root}/{scope}");
        }
    }

    #[test]
    fn contradicted_scope_is_reported_at_the_scope_not_the_root() {
        let f = wkl001_at(
            &format!(
                "<html lang=ar><p>{AR}</p><section lang=en>{}</section>",
                long(AR)
            ),
            false,
        );
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].0, Severity::Warning);
        assert_eq!(f[0].1, "html > body > section");
        assert!(f[0].2.contains("probable mismatch"));
    }

    #[test]
    fn wrong_child_inside_correct_parent_is_reported_at_the_child() {
        let f = wkl001_at(
            &format!(
                "<html lang=en><p>{EN}</p><div lang=ar><p>{AR}</p><p lang=en>{}</p></div>",
                long(AR)
            ),
            false,
        );
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].1, "html > body > div > p:nth-of-type(2)");
    }

    #[test]
    fn missing_empty_unknown_and_malformed_descendants_are_not_trusted() {
        // Arabic text that inherits lang=en, or whose language is unknown, keeps
        // counting against the root declaration.
        for attr in [
            "",
            " lang=\"\"",
            " lang=und",
            " lang=x-custom",
            " lang=ar_SA",
        ] {
            let f = wkl001_at(
                &format!(
                    "<html lang=en><p>Travel guide</p><section{attr}>{}</section>",
                    long(AR)
                ),
                false,
            );
            assert_eq!(f[0].1, "html", "{attr:?}");
            assert!(f[0].2.contains("does not denote"), "{attr:?}");
            // Only the malformed tag is a confirmed syntax error.
            let syntax = f.iter().filter(|x| x.2.contains("well-formed")).count();
            assert_eq!(syntax, usize::from(attr.contains('_')), "{attr:?}");
        }
    }

    #[test]
    fn script_subtags_and_case_decide_the_declared_script() {
        // ar-Latn declares Latin script: a transliterated passage is consistent.
        let translit = "Marhaban bikum fi mawqi sharikat al tayaran al tajribiya lil hajz";
        let html = format!(
            "<html lang=ar><p>{AR}</p><p lang=ar-Latn>{}</p>",
            long(translit)
        );
        assert!(wkl001(&html, false).is_empty());
        // The same passage tagged plain ar is a probable mismatch at the paragraph.
        let html = format!("<html lang=ar><p>{AR}</p><p lang=ar>{}</p>", long(translit));
        assert_eq!(
            wkl001_at(&html, false)[0].1,
            "html > body > p:nth-of-type(2)"
        );
        // Matching is case-insensitive, including script subtags.
        for tag in ["AR", "Ar-sa", "EN-arab", "fa-ARAB"] {
            let html = format!(
                "<html lang=en><p>{EN}</p><section lang={tag}>{}</section>",
                long(AR)
            );
            assert!(wkl001(&html, false).is_empty(), "{tag}");
        }
    }

    #[test]
    fn arabic_script_languages_are_not_distinguished() {
        // Persian or Urdu text tagged ar (or the reverse) is not reported:
        // script evidence cannot tell these languages apart.
        for (tag, text) in [("ar", FA), ("ar", UR), ("fa", AR), ("ur", FA)] {
            let html = format!("<html lang=fa><p>{FA}</p><p lang={tag}>{}</p>", long(text));
            assert!(wkl001(&html, false).is_empty(), "{tag}");
        }
    }

    #[test]
    fn short_phrases_names_identifiers_and_mixed_prose_are_not_reported() {
        for scope in [
            // Brand name in Latin letters tagged ar: four words, not prose evidence.
            "<span lang=ar>Example Air Cargo Services</span>".to_string(),
            // Airport codes, flight numbers and code-like text.
            format!(
                "<p lang=ar>{AR} RUH DXB WK123 <code>booking reference example only value</code></p>"
            ),
            // An English sentence with an embedded Arabic name.
            "<p lang=en>Book with طيران المثال today and choose your seat online</p>".into(),
        ] {
            let html = format!("<html lang=ar><p>{AR}</p>{scope}");
            assert!(wkl001(&html, false).is_empty(), "{scope}");
        }
    }

    #[test]
    fn short_root_text_falls_back_to_the_whole_document() {
        // Nearly all text is in a consistent lang=ar scope under an en root.
        let html = format!("<html lang=en><main lang=ar>{}</main>", long(AR));
        let f = lint_str(&html, false);
        let f: Vec<_> = f
            .findings
            .iter()
            .filter(|f| f.rule_id == "WKL-001")
            .collect();
        assert_eq!(f.len(), 1);
        assert!(
            f[0].evidence
                .iter()
                .any(|e| e.contains("whole-document profile used"))
        );
    }

    #[test]
    fn root_missing_lang_and_assume_arabic_are_unchanged() {
        let html = format!("<html><p>{EN}</p><section lang=ar>{}</section>", long(AR));
        // Missing root lang keeps using the whole-document profile.
        assert_eq!(wkl001(&html, false)[0].0, Severity::Error);
        // --assume-arabic ignores the split: an en root is still a mismatch.
        let html = format!(
            "<html lang=en><p>{EN}</p><section lang=ar>{}</section>",
            long(AR)
        );
        let f = wkl001(&html, true);
        assert_eq!(f.len(), 1);
        assert!(f[0].1.contains("does not denote"));
    }

    #[test]
    fn descendant_findings_are_bounded_and_in_document_order() {
        let mut html = format!("<html lang=ar><p>{AR}</p>");
        for i in 0..25 {
            html.push_str(&format!("<p lang=bad_{i}>x</p>"));
        }
        let f = lint_str(&html, false);
        let f: Vec<_> = f
            .findings
            .iter()
            .filter(|f| f.rule_id == "WKL-001")
            .collect();
        assert_eq!(f.len(), 20);
        assert!(f[0].message.contains("bad_0"));
        assert!(f[19].message.contains("bad_19"));
        assert!(f[19].evidence.iter().any(|e| e.contains("5 additional")));
    }

    #[test]
    fn contradictory_paragraph_survives_matching_majority_and_inline_markup() {
        let html = format!(
            "<html lang=en><p>{EN}</p><section lang=en><p>{}</p><p>{AR} <em>{AR}</em></p></section>",
            long(EN),
        );
        let f = wkl001_at(&html, false);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].1, "html > body > section");
        assert!(f[0].2.contains("a paragraph in this scope"));
    }

    #[test]
    fn literal_majority_does_not_outvote_contradictory_prose() {
        let html = format!(
            "<html lang=ar><p>{AR}</p><section lang=ar><pre>{}</pre><p>{EN}</p></section>",
            long(AR),
        );
        assert_eq!(wkl001_at(&html, false)[0].1, "html > body > section");
        let html = format!("<html lang=ar><p>{AR}</p><section lang=ar><pre>{EN}</pre></section>");
        assert!(wkl001(&html, false).is_empty());
    }

    #[test]
    fn apostrophe_forms_have_the_same_script_evidence() {
        let words = "You're they'll shouldn't somebody's airplane's";
        for words in [words.to_string(), words.replace('\'', "’")] {
            let html = format!(
                "<html lang=ar><p>{}</p><section lang=ar>{words}</section>",
                long(AR)
            );
            assert_eq!(wkl001_at(&html, false)[0].1, "html > body > section");
        }
    }

    #[test]
    fn unresolved_and_nonmatching_explicit_scripts_do_not_hide_text() {
        let html = format!(
            "<html lang=ar><p>{AR}</p><section lang=xx>{}</section>",
            long(EN)
        );
        let result = lint_str(&html, false);
        let f = result
            .findings
            .iter()
            .find(|f| f.rule_id == "WKL-001")
            .unwrap();
        assert_eq!(f.location.as_ref().unwrap().element, "html");
        assert!(
            f.evidence
                .iter()
                .any(|line| line.contains("do not inherit the root tag"))
        );
        let html = format!(
            "<html lang=ar><p>{AR}</p><section lang=ru-cYrL>{}</section>",
            long(EN)
        );
        assert_eq!(wkl001_at(&html, false)[0].1, "html > body > section");
        let html = format!(
            "<html lang=en><p>{}</p><section lang=ja>{AR}</section>",
            long(EN)
        );
        assert_eq!(wkl001_at(&html, false)[0].1, "html > body > section");
        assert!(wkl001(&format!("<html lang=und-Zzzz><p>{AR}</p>"), false).is_empty());
    }

    #[test]
    fn repeated_root_tag_still_contributes_to_root_script_evidence() {
        let html = format!(
            "<html lang=en><p lang=EN>{EN}</p><section lang=ar>{}</section>",
            long(AR)
        );
        assert!(wkl001(&html, false).is_empty());
    }

    #[test]
    fn word_letter_and_share_thresholds_are_inclusive() {
        for (sample, warn) in [
            ("aaaa aaaa aaaa aaaa", false),                    // four words
            ("aaaa aaaa aaaa aaaa aaa", false),                // 19 letters
            ("aaaa aaaa aaaa aaaa aaaa", true),                // five words, 20 letters
            ("aaaaa aaaaa aaaaa aaaaa aaaa ببببببببب", false), // 24/33
            ("aaaaa aaaaa aaaaa aaaaa aaaa بببببببب", true),   // 24/32
        ] {
            let html = format!(
                "<html lang=ar><p>{}</p><section lang=ar>{sample}</section>",
                long(AR)
            );
            assert_eq!(!wkl001(&html, false).is_empty(), warn, "{sample}");
        }
    }

    #[test]
    fn omitted_mismatches_and_syntax_findings_are_counted_separately() {
        let html = format!(
            "<html lang=en><p>{EN}</p>{}<section lang=en>{AR}</section><p lang=bad_end>x</p>",
            "<p lang=bad_tag>x</p>".repeat(super::SCOPE_FINDING_LIMIT),
        );
        let result = lint_str(&html, false);
        let f: Vec<_> = result
            .findings
            .iter()
            .filter(|f| f.rule_id == "WKL-001")
            .collect();
        assert_eq!(f.len(), super::SCOPE_FINDING_LIMIT);
        assert!(f.last().unwrap().evidence.iter().any(|s| s.contains(
            "2 additional descendant language finding(s) omitted: 1 malformed tags and 1 probable mismatches"
        )));
    }

    #[test]
    fn latin_script_subtag_on_arabic_content_is_mismatch() {
        let f = wkl001(&format!("<html lang=ar-Latn><p>{AR}</p>"), false);
        assert_eq!(f[0].0, Severity::Warning);
    }
}
