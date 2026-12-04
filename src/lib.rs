//! WAKKAL — Arabic-first web agentibility engineering toolkit.
//!
//! P0 scope: the static slice of Wakkal Linter. A local HTML file is loaded
//! ([`document`]), checked by deterministic rules ([`linter`]) and rendered as
//! human-readable text or JSON ([`report`]). The library has no dependency on
//! the command-line layer.

#![forbid(unsafe_code)]

pub mod document;
pub mod error;
pub mod linter;
pub mod rendered;
pub mod report;

pub use document::Document;
pub use error::WakkalError;
pub use linter::{Finding, LintOptions, LintResult, Location, NodeKind, Severity, lint};
