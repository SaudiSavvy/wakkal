//! Integration tests: run the real `wakkal` binary against fixtures.

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

fn wakkal(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_wakkal"))
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("failed to run wakkal")
}

fn code(o: &Output) -> i32 {
    o.status.code().expect("terminated by signal")
}

fn stdout(o: &Output) -> String {
    String::from_utf8(o.stdout.clone()).expect("stdout is UTF-8")
}

fn stderr(o: &Output) -> String {
    String::from_utf8(o.stderr.clone()).expect("stderr is UTF-8")
}

/// Runs `lint --static --format json` and returns (exit code, parsed JSON).
fn lint_json(fixture: &str, extra: &[&str]) -> (i32, Value) {
    let path = format!("fixtures/{fixture}");
    let mut args = vec!["lint", path.as_str(), "--static", "--format", "json"];
    args.extend_from_slice(extra);
    let o = wakkal(&args);
    assert!(stderr(&o).is_empty(), "unexpected stderr: {}", stderr(&o));
    let v: Value = serde_json::from_str(&stdout(&o)).expect("stdout must be valid JSON only");
    (code(&o), v)
}

/// (rule_id, severity) pairs in output order.
fn rules(v: &Value) -> Vec<(String, String)> {
    v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["rule_id"].as_str().unwrap().to_string(),
                f["severity"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

// ---------- basic commands ----------

#[test]
fn help_and_version() {
    let o = wakkal(&["--help"]);
    assert_eq!(code(&o), 0);
    assert!(stdout(&o).contains("lint"));
    assert!(stdout(&o).contains("Exit codes"));

    let o = wakkal(&["--version"]);
    assert_eq!(code(&o), 0);
    assert_eq!(
        stdout(&o).trim(),
        format!("wakkal {}", env!("CARGO_PKG_VERSION"))
    );

    let o = wakkal(&["lint", "--help"]);
    assert_eq!(code(&o), 0);
    for flag in ["--static", "--format", "--fail-on", "--assume-arabic"] {
        assert!(stdout(&o).contains(flag), "lint --help lacks {flag}");
    }
}

// ---------- fixtures: rule outcomes and exit codes ----------

#[test]
fn clean_documents_have_no_findings() {
    for f in ["ar-valid.html", "en-valid.html", "mixed-ar-en.html"] {
        let (c, v) = lint_json(f, &[]);
        assert_eq!(c, 0, "{f}");
        assert!(rules(&v).is_empty(), "{f}: {:?}", rules(&v));
    }
}

#[test]
fn document_profiles() {
    let (_, v) = lint_json("mixed-ar-en.html", &[]);
    assert_eq!(v["document"]["primary_script"], "arabic");
    assert!(v["document"]["letters"]["latin"].as_u64().unwrap() > 0);
    let (_, v) = lint_json("en-valid.html", &[]);
    assert_eq!(v["document"]["primary_script"], "latin");
}

#[test]
fn missing_lang_is_error_and_fails() {
    let (c, v) = lint_json("ar-missing-lang.html", &[]);
    assert_eq!(rules(&v), pairs(&[("WKL-001", "error")]));
    assert_eq!(c, 1);
}

#[test]
fn wrong_dir_is_warning() {
    let (c, v) = lint_json("ar-wrong-dir.html", &[]);
    assert_eq!(rules(&v), pairs(&[("WKL-002", "warning")]));
    assert_eq!(
        c, 0,
        "warnings do not fail with the default --fail-on error"
    );
}

/// P1.1: WKL-002 assesses the root direction against text that inherits it.
/// Text in explicit ltr/rtl descendant scopes is excluded.
/// P1.2 (intentional spec change): WKL-001 now also excludes text in descendant
/// `lang` scopes that are consistent with their declared script, so the WKL-001
/// root warnings that P1.1 still expected on `en-with-ar-section`,
/// `ar-with-en-section` and `nested-dir-scopes` are gone. WKL-002 expectations
/// are unchanged.
#[test]
fn explicit_descendant_direction_scopes() {
    let cases: &[(&str, &[(&str, &str)])] = &[
        // Was WKL-001 + WKL-002 warnings; both false positives removed (P1.1, P1.2).
        ("en-with-ar-section.html", &[]),
        // The Arabic section has no dir, so it inherits LTR: still a direction warning.
        // It is correctly tagged lang="ar", so WKL-001 no longer warns (P1.2).
        ("en-with-ar-section-no-dir.html", &[("WKL-002", "warning")]),
        // Was a Latin-primary dir="rtl" WKL-002 warning; removed. WKL-001 removed (P1.2).
        ("ar-with-en-section.html", &[]),
        // dir="right" is not a valid annotation: unchanged WKL-002 warning.
        // lang="ar" is valid and consistent, so WKL-001 no longer warns (P1.2).
        ("en-with-ar-section-bad-dir.html", &[("WKL-002", "warning")]),
        // Nested ltr/rtl/invalid/auto scopes; root text is Latin under dir="ltr".
        ("nested-dir-scopes.html", &[]),
        // Genuine Arabic root mismatch still warns.
        ("ar-ltr-with-en-section.html", &[("WKL-002", "warning")]),
    ];
    for (fixture, expected) in cases {
        let (c, v) = lint_json(fixture, &[]);
        assert_eq!(rules(&v), pairs(expected), "{fixture}");
        assert_eq!(c, 0, "{fixture}");
    }
    // The whole-document profile is still what the report shows.
    let (_, v) = lint_json("en-with-ar-section.html", &[]);
    assert_eq!(v["document"]["primary_script"], "arabic");
    // --assume-arabic keeps treating the root as Arabic.
    let (_, v) = lint_json("en-with-ar-section.html", &["--assume-arabic"]);
    assert!(rules(&v).contains(&("WKL-002".to_string(), "warning".to_string())));
}

/// P1.2: WKL-001 compares the root `lang` with text that inherits it, and
/// reports substantial contradicting prose at the descendant scope.
/// (rule id, severity, location element)
type Located = (&'static str, &'static str, &'static str);

#[test]
fn descendant_language_scopes() {
    let root = ("WKL-001", "warning", "html");
    let section = ("WKL-001", "warning", "html > body > section");
    let cases: &[(&str, &[Located])] = &[
        ("en-with-ar-section.html", &[]),
        ("ar-with-en-section.html", &[]),
        ("nested-dir-scopes.html", &[]),
        ("lang-nested-correct.html", &[]),
        ("lang-mixed-identifiers.html", &[]),
        ("lang-persian-urdu.html", &[]),
        ("lang-arabic-tagged-en.html", &[section]),
        ("lang-latin-tagged-ar.html", &[section]),
        (
            "lang-wrong-child.html",
            &[(
                "WKL-001",
                "warning",
                "html > body > section > p:nth-of-type(2)",
            )],
        ),
        ("lang-untagged-arabic.html", &[root]),
        ("lang-empty-descendant.html", &[root]),
        ("lang-malformed-descendant.html", &[root, section]),
    ];
    for (fixture, expected) in cases {
        let (c, v) = lint_json(fixture, &[]);
        let got: Vec<_> = v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["rule_id"] == "WKL-001")
            .map(|f| {
                (
                    f["rule_id"].as_str().unwrap().to_string(),
                    f["severity"].as_str().unwrap().to_string(),
                    f["location"]["element"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        let want: Vec<_> = expected
            .iter()
            .map(|(a, b, e)| (a.to_string(), b.to_string(), e.to_string()))
            .collect();
        assert_eq!(got, want, "{fixture}");
        assert_eq!(c, 0, "{fixture}");
    }
}

/// P1.3: WKL-003 matches bidi controls across supported transparent inline
/// elements within one container, and nowhere else.
#[test]
fn bidi_runs_across_transparent_inline_elements() {
    let bidi = |v: &Value| -> Vec<(String, String, String)> {
        v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["rule_id"] == "WKL-003")
            .map(|f| {
                (
                    f["severity"].as_str().unwrap().to_string(),
                    f["location"]["element"].as_str().unwrap().to_string(),
                    f["location"]["node"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    // Before P1.3: 8 warnings. Now: 10 info findings, no warnings.
    let (c, v) = lint_json("bidi-cross-inline.html", &["--fail-on", "warning"]);
    let f = bidi(&v);
    assert_eq!(f.len(), 10);
    assert!(f.iter().all(|x| x.0 == "info"), "{f:?}");
    assert_eq!(c, 0);
    // Paragraphs, U+2029, <bdi>, <bdo>, dir, <br> and block boundaries stay independent.
    let (_, v) = lint_json("bidi-cross-boundaries.html", &[]);
    let f = bidi(&v);
    assert_eq!(f.len(), 11);
    assert!(f.iter().all(|x| x.0 == "warning"), "{f:?}");
    // Attribute values are independent of each other and of text.
    let (_, v) = lint_json("bidi-attr-independent.html", &[]);
    let nodes: Vec<_> = bidi(&v).into_iter().map(|x| (x.0, x.2)).collect();
    let w = |n: &str| ("warning".to_string(), n.to_string());
    assert_eq!(
        nodes,
        [w("attribute"), w("attribute"), w("attribute"), w("text")]
    );
    // Terminal output never contains raw bidi controls.
    for fixture in [
        "bidi-cross-inline.html",
        "bidi-cross-boundaries.html",
        "bidi-attr-independent.html",
    ] {
        let o = wakkal(&["lint", &format!("fixtures/{fixture}"), "--static"]);
        let out = stdout(&o);
        assert!(
            !out.chars().any(
                |c| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{2029}')
            ),
            "{fixture}"
        );
    }
}

#[test]
fn runtime_and_argument_errors_escape_terminal_controls() {
    let missing = "fixtures/missing-\u{202E}\u{2028}\u{206F}\u{001B}[31m\n.html";
    let o = wakkal(&["lint", missing, "--format", "json"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(o.stdout.is_empty());
    let stderr = String::from_utf8(o.stderr).unwrap();
    for code in ["<U+202E>", "<U+2028>", "<U+206F>", "<U+001B>", "<U+000A>"] {
        assert!(stderr.contains(code), "{stderr}");
    }
    assert_eq!(stderr.lines().count(), 1);
    let o = wakkal(&["lint", "fixtures/en-valid.html", "--format", "bad\u{202E}"]);
    assert_eq!(o.status.code(), Some(2));
    let stderr = String::from_utf8(o.stderr).unwrap();
    assert!(stderr.contains("bad<U+202E>"), "{stderr}");
    assert!(!stderr.contains('\u{202E}'));
}

#[test]
fn legitimate_isolation_is_info_only() {
    let (c, v) = lint_json("bidi-isolation.html", &[]);
    assert_eq!(rules(&v), pairs(&[("WKL-003", "info")]));
    assert_eq!(c, 0);
    let ev = v["findings"][0]["evidence"].to_string();
    assert!(ev.contains("U+2066") && ev.contains("U+2069") && ev.contains("U+200F"));
}

#[test]
fn override_and_malformed_isolation_are_warnings_with_locations() {
    let (_, v) = lint_json("bidi-override.html", &[]);
    assert_eq!(
        rules(&v),
        pairs(&[
            ("WKL-003", "warning"),
            ("WKL-003", "warning"),
            ("WKL-003", "warning")
        ])
    );
    let f = &v["findings"];
    assert_eq!(
        f[0]["location"]["element"],
        "html > body > p:nth-of-type(1)"
    );
    assert_eq!(f[0]["location"]["node"], "text");
    assert!(f[0]["evidence"].to_string().contains("U+202E"));
    assert_eq!(
        f[1]["location"]["element"],
        "html > body > p:nth-of-type(2) > a"
    );
    assert_eq!(f[1]["location"]["attribute"], "title");
    assert!(f[1]["evidence"].to_string().contains("unterminated"));
    assert!(f[2]["evidence"].to_string().contains("unmatched"));
}

#[test]
fn literal_bidi_characters_are_detected() {
    let (_, v) = lint_json("bidi-literal-override.html", &[]);
    assert_eq!(rules(&v), pairs(&[("WKL-003", "warning")]));
}

#[test]
fn findings_are_ordered_by_rule_then_document_order() {
    let (c, v) = lint_json("multi-rule.html", &[]);
    assert_eq!(
        rules(&v),
        pairs(&[
            ("WKL-001", "error"),
            ("WKL-002", "warning"),
            ("WKL-003", "warning"),
            ("WKL-003", "warning"),
        ])
    );
    assert_eq!(
        v["findings"][2]["location"]["element"],
        "html > body > p:nth-of-type(1)"
    );
    assert_eq!(
        v["findings"][3]["location"]["element"],
        "html > body > p:nth-of-type(3)"
    );
    assert_eq!(c, 1);
    assert_eq!(v["summary"]["error"], 1);
    assert_eq!(v["summary"]["warning"], 3);
    assert_eq!(v["summary"]["info"], 0);
}

#[test]
fn json_output_is_byte_identical_across_runs() {
    let args = [
        "lint",
        "fixtures/multi-rule.html",
        "--static",
        "--format",
        "json",
    ];
    let a = wakkal(&args);
    let b = wakkal(&args);
    assert_eq!(a.stdout, b.stdout);
    let h1 = wakkal(&["lint", "fixtures/bidi-override.html"]);
    let h2 = wakkal(&["lint", "fixtures/bidi-override.html"]);
    assert_eq!(h1.stdout, h2.stdout);
}

#[test]
fn json_report_has_expected_shape() {
    let (_, v) = lint_json("ar-missing-lang.html", &[]);
    assert_eq!(v["format_version"], 1);
    assert_eq!(v["tool"], "wakkal");
    assert_eq!(v["mode"], "static");
    assert_eq!(v["input"], "fixtures/ar-missing-lang.html");
    let f = &v["findings"][0];
    for key in [
        "rule_id",
        "severity",
        "message",
        "evidence",
        "location",
        "remediation",
    ] {
        assert!(!f[key].is_null(), "finding lacks {key}");
    }
}

// ---------- failure threshold ----------

#[test]
fn fail_on_threshold() {
    assert_eq!(
        lint_json("ar-wrong-dir.html", &["--fail-on", "warning"]).0,
        1
    );
    assert_eq!(
        lint_json("bidi-isolation.html", &["--fail-on", "warning"]).0,
        0
    );
    assert_eq!(
        lint_json("bidi-isolation.html", &["--fail-on", "info"]).0,
        1
    );
    assert_eq!(
        lint_json("ar-missing-lang.html", &["--fail-on", "never"]).0,
        0
    );
    assert_eq!(lint_json("ar-valid.html", &["--fail-on", "info"]).0, 0);
}

#[test]
fn assume_arabic_escalates_uncertain_documents() {
    let (c, v) = lint_json("empty.html", &[]);
    assert_eq!(rules(&v), pairs(&[("WKL-001", "warning")]));
    assert_eq!(c, 0);
    let (c, v) = lint_json("empty.html", &["--assume-arabic"]);
    assert_eq!(rules(&v)[0], ("WKL-001".to_string(), "error".to_string()));
    assert_eq!(c, 1);
}

// ---------- invalid input and unsupported modes ----------

fn assert_input_error(args: &[&str], needle: &str) {
    let o = wakkal(args);
    assert_eq!(code(&o), 2, "args {args:?}");
    assert!(stdout(&o).is_empty(), "no stdout on error for {args:?}");
    let err = stderr(&o);
    assert!(err.contains(needle), "stderr {err:?} lacks {needle:?}");
    assert!(!err.contains("panicked"));
}

#[test]
fn missing_file_is_input_error() {
    assert!(!Path::new("fixtures/does-not-exist.html").exists());
    assert_input_error(
        &["lint", "fixtures/does-not-exist.html", "--static"],
        "not found",
    );
    assert_input_error(
        &["lint", "fixtures/does-not-exist.html", "--format", "json"],
        "not found",
    );
}

#[test]
fn directory_non_utf8_url_and_rendered_are_errors() {
    assert_input_error(&["lint", "fixtures", "--static"], "not a regular file");
    assert_input_error(&["lint", "fixtures/not-utf8.html"], "not valid UTF-8");
    assert_input_error(
        &["lint", "https://example.invalid/", "--static"],
        "remote URLs are not supported",
    );
    // P1.0: without the `rendered` feature the mode is absent from the build;
    // with it, only bundled fixtures from fixtures/rendered/ are accepted.
    let rendered_error = if cfg!(feature = "rendered") {
        "untrusted rendered input"
    } else {
        "not included in this build"
    };
    assert_input_error(
        &["lint", "fixtures/ar-valid.html", "--rendered"],
        rendered_error,
    );
    // --rendered-timeout is meaningless without --rendered.
    assert_eq!(
        code(&wakkal(&[
            "lint",
            "fixtures/ar-valid.html",
            "--rendered-timeout",
            "5"
        ])),
        2
    );
}

#[test]
fn usage_errors_exit_2() {
    for args in [
        vec!["lint"],
        vec!["lint", "fixtures/ar-valid.html", "--static", "--rendered"],
        vec!["lint", "fixtures/ar-valid.html", "--format", "xml"],
        vec!["frobnicate"],
    ] {
        assert_eq!(code(&wakkal(&args)), 2, "{args:?}");
    }
}

#[test]
fn oversized_input_and_excessive_diagnostics_are_execution_errors() {
    let path = std::env::temp_dir().join(format!("wakkal-cli-limits-{}.html", std::process::id()));
    let mut file = File::create_new(&path).unwrap();
    let file_arg = path.to_str().unwrap();

    file.set_len(wakkal::document::MAX_INPUT_BYTES + 1).unwrap();
    let oversized = wakkal(&["lint", file_arg, "--format", "json"]);
    file.set_len(0).unwrap();
    file.write_all(("<html lang=en>".to_owned() + &"<i>&#x200E;</i>".repeat(1_001)).as_bytes())
        .unwrap();
    drop(file);

    let excessive = wakkal(&["lint", file_arg, "--format", "json", "--fail-on", "never"]);
    std::fs::remove_file(&path).unwrap();

    for (output, error) in [(oversized, "byte limit"), (excessive, "diagnostic limit")] {
        assert_eq!(code(&output), 2);
        assert!(stdout(&output).is_empty());
        assert!(stderr(&output).contains(error));
    }
}

#[test]
fn human_diagnostics_escape_controls_in_metadata() {
    let o = wakkal(&["lint", "fixtures/metadata-controls.html"]);
    let report = stdout(&o);
    assert_eq!(code(&o), 0);
    assert!(report.contains("<U+001B>[31m<U+202E>"));
    assert!(!report.contains(['\u{001B}', '\u{202E}']));
}

#[test]
fn empty_and_malformed_html_do_not_panic() {
    for f in ["empty.html", "malformed.html"] {
        let o = wakkal(&["lint", &format!("fixtures/{f}"), "--static"]);
        assert!(matches!(code(&o), 0 | 1), "{f}");
        assert!(stderr(&o).is_empty(), "{f}: {}", stderr(&o));
        assert!(stdout(&o).contains("summary:"));
    }
    let (_, v) = lint_json("malformed.html", &[]);
    assert_eq!(v["document"]["primary_script"], "arabic");
}

#[test]
fn human_output_lists_rule_location_and_fix() {
    let o = wakkal(&["lint", "fixtures/ar-missing-lang.html", "--static"]);
    let out = stdout(&o);
    assert!(out.contains("error[WKL-001]"));
    assert!(out.contains("  at: html"));
    assert!(out.contains("  fix: "));
    assert!(out.contains("summary: 1 error(s), 0 warning(s), 0 info"));
}
