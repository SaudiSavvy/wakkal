//! Command-line interface. Parses arguments, calls the library, maps results
//! to output and exit codes. No lint logic lives here.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};
use wakkal::{Document, LintOptions, Severity, WakkalError, lint, report};

/// Exit code: ran successfully, no finding at or above the failure threshold.
pub const EXIT_OK: u8 = 0;
/// Exit code: at least one finding at or above the failure threshold.
pub const EXIT_FINDINGS: u8 = 1;
/// Exit code: execution, configuration or input error.
pub const EXIT_ERROR: u8 = 2;

#[derive(Parser, Debug)]
#[command(
    name = "wakkal",
    version,
    about = "Wakkal Linter (وكّال) — Arabic-first linter for HTML language, direction and bidi metadata",
    long_about = "Wakkal Linter (وكّال) — Arabic-first linter for HTML language, direction and \
                  Unicode bidi metadata in trusted local files.\n\n\
                  Exit codes: 0 = success (no findings at/above --fail-on), \
                  1 = findings at/above --fail-on, 2 = execution, configuration or input error."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Lint a local HTML file with the Wakkal Linter rules (WKL-001..WKL-003).
    Lint(LintArgs),
}

#[derive(Args, Debug)]
struct LintArgs {
    /// Path to a local UTF-8 HTML file. Remote URLs are not supported yet.
    file: String,

    /// Static analysis of the HTML source (the default).
    #[arg(long = "static", conflicts_with = "rendered")]
    static_mode: bool,

    /// EXPERIMENTAL: also inspect the page in local headless Chrome (macOS, builds with
    /// `--features rendered`). Accepts only the bundled fixtures in fixtures/rendered/.
    /// Network isolation is browser-enforced, not OS-enforced.
    #[arg(long)]
    rendered: bool,

    /// Overall time limit for rendered inspection, in seconds (1-300).
    #[arg(long, value_name = "SECONDS", default_value_t = 30,
          value_parser = clap::value_parser!(u64).range(1..=300), requires = "rendered")]
    rendered_timeout: u64,

    /// Output format.
    #[arg(long, value_enum, default_value_t = Format::Human)]
    format: Format,

    /// Lowest severity that makes the command exit with code 1.
    #[arg(long, value_enum, default_value_t = FailOn::Error)]
    fail_on: FailOn,

    /// Treat the document as Arabic-primary regardless of content detection.
    #[arg(long)]
    assume_arabic: bool,
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum Format {
    Human,
    Json,
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum FailOn {
    Error,
    Warning,
    Info,
    Never,
}

impl FailOn {
    fn threshold(self) -> Option<Severity> {
        match self {
            FailOn::Error => Some(Severity::Error),
            FailOn::Warning => Some(Severity::Warning),
            FailOn::Info => Some(Severity::Info),
            FailOn::Never => None,
        }
    }
}

pub fn run() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) if error.use_stderr() => {
            eprint!(
                "{}",
                report::escape_terminal_diagnostic(&error.to_string(), true)
            );
            return ExitCode::from(EXIT_ERROR);
        }
        Err(help_or_version) => {
            let _ = help_or_version.print();
            return ExitCode::from(EXIT_OK);
        }
    };
    match cli.command {
        Command::Lint(args) => match run_lint(&args) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!(
                    "wakkal: error: {}",
                    report::escape_terminal_diagnostic(&e.to_string(), false)
                );
                ExitCode::from(EXIT_ERROR)
            }
        },
    }
}

fn run_lint(args: &LintArgs) -> Result<u8, WakkalError> {
    let lower = args.file.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Err(WakkalError::UnsupportedInput(format!(
            "remote URLs are not supported yet ({}); save the page locally and lint the file",
            args.file
        )));
    }

    let path = PathBuf::from(&args.file);
    // In rendered mode the static rules analyse the same bundled bytes Chrome loads.
    #[cfg(feature = "rendered")]
    let fixture = if args.rendered {
        Some(wakkal::rendered::browser::trusted_fixture(&path)?)
    } else {
        None
    };
    #[cfg(not(feature = "rendered"))]
    if args.rendered {
        return Err(WakkalError::UnsupportedMode(
            "--rendered is not included in this build; rebuild with `--features rendered`".into(),
        ));
    }
    #[cfg(feature = "rendered")]
    let doc = match fixture {
        Some(f) => Document::parse(f.html()),
        None => Document::from_path(&path)?,
    };
    #[cfg(not(feature = "rendered"))]
    let doc = Document::from_path(&path)?;
    let result = lint(
        &doc,
        &LintOptions {
            assume_arabic: args.assume_arabic,
        },
    );
    if result.truncated {
        return Err(WakkalError::DiagnosticLimit);
    }
    #[cfg(feature = "rendered")]
    let rendered = match fixture {
        Some(f) => Some(wakkal::rendered::browser::inspect(
            f,
            wakkal::rendered::expected_direction(&result),
            std::time::Duration::from_secs(args.rendered_timeout),
        )?),
        None => None,
    };
    #[cfg(not(feature = "rendered"))]
    let rendered: Option<wakkal::rendered::RenderedReport> = None;
    let output = match args.format {
        Format::Human => report::to_human(&args.file, &result, rendered.as_ref()),
        Format::Json => report::to_json(&args.file, &result, rendered.as_ref()),
    };
    // A closed pipe is normal when the caller only reads part of the report.
    let mut stdout = std::io::stdout().lock();
    match stdout
        .write_all(output.as_bytes())
        .and_then(|()| stdout.flush())
    {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {}
        Err(e) => return Err(WakkalError::Output(e)),
    }

    let max = result
        .max_severity()
        .max(rendered.as_ref().map(|r| r.assessment.severity));
    let failed = match (args.fail_on.threshold(), max) {
        (Some(threshold), Some(max)) => max >= threshold,
        _ => false,
    };
    Ok(if failed { EXIT_FINDINGS } else { EXIT_OK })
}
