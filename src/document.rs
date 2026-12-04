//! Loading and parsing of local HTML documents.

use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::Path;

use scraper::{ElementRef, Html};

use crate::error::WakkalError;
use crate::report::diagnostic_value;

/// Inputs larger than this are rejected instead of being parsed.
pub const MAX_INPUT_BYTES: u64 = 10 * 1024 * 1024;

/// A parsed HTML document.
///
/// Parsing follows the WHATWG HTML algorithm (via html5ever), so malformed
/// markup is repaired the same way a browser would repair it and never fails.
/// The parser does not expose source positions; locations are therefore
/// reported as element paths, not line numbers.
#[derive(Debug)]
pub struct Document {
    html: Html,
}

impl Document {
    /// Parses HTML source text. Never fails; a leading BOM is ignored.
    pub fn parse(source: &str) -> Self {
        let source = source.strip_prefix('\u{FEFF}').unwrap_or(source);
        Self {
            html: Html::parse_document(source),
        }
    }

    /// Reads and parses a local UTF-8 HTML file.
    pub fn from_path(path: &Path) -> Result<Self, WakkalError> {
        let meta = fs::metadata(path).map_err(|e| match e.kind() {
            ErrorKind::NotFound => WakkalError::NotFound(path.to_path_buf()),
            _ => WakkalError::Io {
                path: path.to_path_buf(),
                source: e,
            },
        })?;
        if !meta.is_file() {
            return Err(WakkalError::NotAFile(path.to_path_buf()));
        }
        if meta.len() > MAX_INPUT_BYTES {
            return Err(WakkalError::TooLarge {
                path: path.to_path_buf(),
                size: meta.len(),
                limit: MAX_INPUT_BYTES,
            });
        }
        let io_error = |source| WakkalError::Io {
            path: path.to_path_buf(),
            source,
        };
        let file = File::open(path).map_err(io_error)?;
        if !file.metadata().map_err(io_error)?.is_file() {
            return Err(WakkalError::NotAFile(path.to_path_buf()));
        }
        let mut bytes = Vec::new();
        file.take(MAX_INPUT_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(io_error)?;
        if bytes.len() as u64 > MAX_INPUT_BYTES {
            return Err(WakkalError::TooLarge {
                path: path.to_path_buf(),
                size: bytes.len() as u64,
                limit: MAX_INPUT_BYTES,
            });
        }
        let text =
            String::from_utf8(bytes).map_err(|_| WakkalError::NotUtf8(path.to_path_buf()))?;
        Ok(Self::parse(&text))
    }

    pub fn html(&self) -> &Html {
        &self.html
    }

    /// The root `<html>` element. The HTML parsing algorithm always creates
    /// one for documents; `None` is handled defensively rather than panicking.
    pub fn root(&self) -> Option<ElementRef<'_>> {
        self.html.tree.root().children().find_map(ElementRef::wrap)
    }

    /// The `<body>` element, if it is a direct child of the root.
    pub fn body(&self) -> Option<ElementRef<'_>> {
        self.root()?
            .children()
            .filter_map(ElementRef::wrap)
            .find(|e| e.value().name() == "body")
    }
}

/// A CSS-selector-like path to an element, e.g. `html > body > p:nth-of-type(2)`.
/// Long paths or sibling lists may include an ellipsis for an omitted segment.
pub fn element_path(element: ElementRef<'_>) -> String {
    const MAX_SEGMENTS: usize = 24;
    const MAX_SIBLINGS: usize = 1_024;
    let mut segments = Vec::new();
    let mut current = Some(element);
    while let Some(el) = current {
        if segments.len() == MAX_SEGMENTS {
            segments.push("…".into());
            break;
        }
        let name = el.value().name();
        let same_name = |n: &ElementRef<'_>| n.value().name() == name;
        let mut previous = el.prev_siblings();
        let before = previous
            .by_ref()
            .take(MAX_SIBLINGS)
            .filter_map(ElementRef::wrap)
            .filter(same_name)
            .count();
        let shown = diagnostic_value(name);
        if previous.next().is_some() {
            segments.push(format!("{shown}:nth-of-type(…)"));
        } else if before > 0 {
            segments.push(format!("{shown}:nth-of-type({})", before + 1));
        } else {
            let mut following = el.next_siblings();
            let after = following
                .by_ref()
                .take(MAX_SIBLINGS)
                .filter_map(ElementRef::wrap)
                .any(|n| same_name(&n));
            if after || following.next().is_some() {
                segments.push(format!("{shown}:nth-of-type(1)"));
            } else {
                segments.push(shown);
            }
        }
        current = el.parent().and_then(ElementRef::wrap);
    }
    segments.reverse();
    segments.join(" > ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use scraper::Selector;

    #[test]
    fn empty_input_still_has_root_and_body() {
        let doc = Document::parse("");
        assert_eq!(
            doc.root().map(|r| r.value().name().to_string()),
            Some("html".into())
        );
        assert!(doc.body().is_some());
    }

    #[test]
    fn element_path_uses_nth_of_type_only_when_needed() {
        let doc = Document::parse("<p>a</p><div><span>x</span></div><p>b</p>");
        let sel = Selector::parse("p").unwrap();
        let paths: Vec<_> = doc.html().select(&sel).map(element_path).collect();
        assert_eq!(
            paths,
            [
                "html > body > p:nth-of-type(1)",
                "html > body > p:nth-of-type(2)"
            ]
        );
        let span = Selector::parse("span").unwrap();
        let el = doc.html().select(&span).next().unwrap();
        assert_eq!(element_path(el), "html > body > div > span");
    }

    #[test]
    fn expensive_locations_explicitly_omit_detail() {
        let source = "<div>".repeat(30) + &"<p></p>".repeat(1_025) + "<p>target</p>";
        let doc = Document::parse(&source);
        let sel = Selector::parse("p").unwrap();
        let path = element_path(doc.html().select(&sel).next_back().unwrap());
        assert!(path.starts_with("… > "));
        assert!(path.ends_with("p:nth-of-type(…)"));
    }
}
