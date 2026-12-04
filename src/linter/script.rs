//! Script profile of a document's human-readable text.
//!
//! This is script detection, not language identification: Arabic script is
//! also used by Persian, Urdu, Pashto, Kurdish (Sorani) and others.

use scraper::{ElementRef, Node};
use serde::Serialize;

use crate::document::Document;

/// Fewer letters than this: too little text to classify.
pub const MIN_LETTERS: usize = 20;
/// A script must account for at least this share of letters (in percent) to be primary.
pub const PRIMARY_SHARE_PERCENT: usize = 60;

/// Elements whose text content is not rendered as document prose.
pub(super) const NON_PROSE: &[&str] = &["script", "style", "template", "noscript"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PrimaryScript {
    Arabic,
    Latin,
    Other,
    /// No script reaches the primary share.
    Mixed,
    /// Too little text to decide.
    Insufficient,
}

impl PrimaryScript {
    pub fn as_str(self) -> &'static str {
        match self {
            PrimaryScript::Arabic => "arabic",
            PrimaryScript::Latin => "latin",
            PrimaryScript::Other => "other",
            PrimaryScript::Mixed => "mixed",
            PrimaryScript::Insufficient => "insufficient",
        }
    }
}

/// Letter counts by script. Digits, punctuation and symbols are not counted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ScriptProfile {
    pub arabic: usize,
    pub latin: usize,
    pub other: usize,
}

impl ScriptProfile {
    /// Counts letters in all text nodes except those inside script, style,
    /// template and noscript elements. The `<title>` is included.
    pub fn of(doc: &Document) -> Self {
        let mut profile = Self::default();
        for node in doc.html().tree.root().descendants() {
            let Node::Text(text) = node.value() else {
                continue;
            };
            let excluded = node
                .ancestors()
                .filter_map(ElementRef::wrap)
                .any(|e| NON_PROSE.contains(&e.value().name()));
            if !excluded {
                profile.add_text(text);
            }
        }
        profile
    }

    pub fn of_text(text: &str) -> Self {
        let mut p = Self::default();
        p.add_text(text);
        p
    }

    pub(super) fn add_text(&mut self, text: &str) {
        // Tatweel extends a joining stroke without contributing a letter.
        for c in text
            .chars()
            .filter(|&c| c != '\u{0640}' && c.is_alphabetic())
        {
            if is_arabic_script(c) {
                self.arabic += 1;
            } else if is_latin(c) {
                self.latin += 1;
            } else {
                self.other += 1;
            }
        }
    }

    pub(super) fn include(&mut self, other: Self) {
        self.arabic += other.arabic;
        self.latin += other.latin;
        self.other += other.other;
    }

    pub fn total(&self) -> usize {
        self.arabic + self.latin + self.other
    }

    pub fn primary(&self) -> PrimaryScript {
        let total = self.total();
        if total < MIN_LETTERS {
            return PrimaryScript::Insufficient;
        }
        let dominant = |n: usize| n * 100 >= total * PRIMARY_SHARE_PERCENT;
        if dominant(self.arabic) {
            PrimaryScript::Arabic
        } else if dominant(self.latin) {
            PrimaryScript::Latin
        } else if dominant(self.other) {
            PrimaryScript::Other
        } else {
            PrimaryScript::Mixed
        }
    }
}

/// Arabic-script blocks: Arabic, Arabic Supplement, Arabic Extended-A/B/C,
/// Presentation Forms-A/B, Rumi numerals, Arabic Mathematical Alphabetic Symbols.
pub fn is_arabic_script(c: char) -> bool {
    matches!(c as u32,
        0x0600..=0x06FF
        | 0x0750..=0x077F
        | 0x0870..=0x08FF
        | 0xFB50..=0xFDFF
        | 0xFE70..=0xFEFF
        | 0x10E60..=0x10E7F
        | 0x10EC0..=0x10EFF
        | 0x1EE00..=0x1EEFF)
}

fn is_latin(c: char) -> bool {
    matches!(c as u32,
        0x0041..=0x005A
        | 0x0061..=0x007A
        | 0x00C0..=0x024F
        | 0x1E00..=0x1EFF
        | 0xA720..=0xA7FF
        | 0xAB30..=0xAB6F
        | 0xFF21..=0xFF3A
        | 0xFF41..=0xFF5A)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_and_punctuation_are_ignored() {
        let p = ScriptProfile::of_text("١٢٣ 123 !؟ ، .");
        assert_eq!(p.total(), 0);
        assert_eq!(p.primary(), PrimaryScript::Insufficient);
    }

    #[test]
    fn decorative_tatweel_does_not_set_the_primary_script() {
        let p = ScriptProfile::of_text(&"ـ".repeat(25));
        assert_eq!(p.total(), 0);
        assert_eq!(p.primary(), PrimaryScript::Insufficient);
    }

    #[test]
    fn arabic_with_airport_codes_is_arabic_primary() {
        let p = ScriptProfile::of_text("رحلة من الرياض RUH إلى دبي DXB رقم الرحلة WK 123 يوم الأحد");
        assert_eq!(p.primary(), PrimaryScript::Arabic);
    }

    #[test]
    fn balanced_mix_is_mixed() {
        let p = ScriptProfile::of_text("مرحبا بكم في الموقع Welcome to the website");
        assert_eq!(p.primary(), PrimaryScript::Mixed);
    }

    #[test]
    fn scripts_and_styles_are_excluded() {
        let doc = Document::parse(
            "<html><head><style>body{font-family:x}</style></head><body>\
             <script>var aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa;</script><p>مرحبا</p></body></html>",
        );
        let p = ScriptProfile::of(&doc);
        assert_eq!((p.arabic, p.latin), (5, 0));
    }
}
