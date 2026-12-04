use std::path::PathBuf;

/// Execution and input errors. Every variant maps to exit code 2 in the CLI.
#[derive(Debug, thiserror::Error)]
pub enum WakkalError {
    #[error("input file not found: {0}")]
    NotFound(PathBuf),

    #[error("input is not a regular file: {0}")]
    NotAFile(PathBuf),

    #[error("cannot read {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("input file {path} is {size} bytes, above the {limit}-byte limit")]
    TooLarge {
        path: PathBuf,
        size: u64,
        limit: u64,
    },

    #[error(
        "input file {0} is not valid UTF-8 (other encodings are not supported yet; convert the file to UTF-8)"
    )]
    NotUtf8(PathBuf),

    #[error("linter diagnostic limit exceeded; analyze a smaller HTML file")]
    DiagnosticLimit,

    #[error("cannot write report: {0}")]
    Output(#[source] std::io::Error),

    #[error("unsupported input: {0}")]
    UnsupportedInput(String),

    #[error("unsupported mode: {0}")]
    UnsupportedMode(String),

    #[error("untrusted rendered input: {0}")]
    UntrustedRenderedInput(String),

    #[error("rendered inspection failed: {0}")]
    Browser(String),

    #[error("Chrome sandbox could not be verified: {0}")]
    SandboxNotVerified(String),

    #[error("rendered inspection timed out after {secs}s ({cleanup})")]
    RenderedTimeout {
        secs: u64,
        cleanup: crate::rendered::Cleanup,
    },

    #[error("rendered inspection cleanup incomplete ({0})")]
    CleanupFailed(crate::rendered::Cleanup),
}
