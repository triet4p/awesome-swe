//! Read-only Ruff formatting check (`ruff format --check`).
//!
//! The formatter runs with an already-probed Ruff executable over
//! exactly the caller's targets, passed as argv paths under the
//! snapshot root (never through a shell, so whitespace paths stay
//! single arguments). `--check` guarantees no file is written.
//!
//! A completed run with native exit 1 and a valid list of
//! `Would reformat:` paths is formatting drift, not a tool failure:
//! `reformatted` then holds those paths, repository-relative. Any
//! other exit, an unparseable line, a path outside the snapshot or
//! outside the requested targets, a duplicate, or an exit/payload
//! disagreement is [`RuffRunStatus::Failed`] with a `reason`, never
//! drift. The formatter emits no rule codes, so a format run claims
//! no lint rules.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::ruff::{RuffRunStatus, absolutize, normalize_snapshot_path, snippet};

const REFORMAT_PREFIX: &str = "Would reformat: ";

/// Result of one `ruff format --check` run. `reformatted` is
/// populated only when the status is
/// [`RuffRunStatus::Completed`]; other statuses carry `reason`.
/// `version` is the probed pin on a started run and the observed
/// version on a probe mismatch when one could be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuffFormatRun {
    pub status: RuffRunStatus,
    pub version: Option<String>,
    pub native_exit: Option<i32>,
    /// Repository-relative target paths with `/` separators.
    pub targets: Vec<String>,
    /// Repository-relative paths Ruff would reformat, in the order
    /// Ruff reported them. Non-empty exactly for completed drift.
    pub reformatted: Vec<String>,
    pub reason: Option<String>,
}

impl RuffFormatRun {
    pub fn is_completed(&self) -> bool {
        self.status == RuffRunStatus::Completed
    }

    /// Completed and at least one target would be reformatted.
    pub fn needs_format(&self) -> bool {
        self.is_completed() && !self.reformatted.is_empty()
    }
}

fn make_run(
    status: RuffRunStatus,
    version: Option<String>,
    native_exit: Option<i32>,
    targets: Vec<String>,
    reformatted: Vec<String>,
    reason: Option<String>,
) -> RuffFormatRun {
    RuffFormatRun {
        status,
        version,
        native_exit,
        targets,
        reformatted,
        reason,
    }
}

/// A format run that was never attempted, e.g. after a failed probe.
pub(crate) fn failed_format_run(
    status: RuffRunStatus,
    version: Option<String>,
    targets: Vec<String>,
    reason: String,
) -> RuffFormatRun {
    make_run(status, version, None, targets, Vec::new(), Some(reason))
}

/// Run `ruff format --check` with the probed `executable` over
/// `targets` (relative to `snapshot_root`). The argv carries the
/// absolute snapshot paths directly; `--check` keeps the run
/// read-only.
/// The one trusted read-only Ruff format argv:
/// [`crate::bounded::RUFF_FORMAT_TRUSTED_ARGV_FLAGS`] followed by absolute
/// snapshot paths after `--`.
pub(crate) fn format_command(
    executable: &Path,
    snapshot_root: &Path,
    targets: &[PathBuf],
) -> Command {
    let root = absolutize(snapshot_root);
    let argv_paths: Vec<PathBuf> = targets.iter().map(|target| root.join(target)).collect();
    let mut command = Command::new(executable);
    command
        .args(crate::bounded::RUFF_FORMAT_TRUSTED_ARGV_FLAGS)
        .args(&argv_paths)
        .stdin(Stdio::null());
    command
}

pub(crate) fn execute_format_check(
    executable: &Path,
    version: String,
    snapshot_root: &Path,
    targets: &[PathBuf],
    target_strings: Vec<String>,
) -> RuffFormatRun {
    let root = absolutize(snapshot_root);
    let spawned = format_command(executable, &root, targets).output();
    match spawned {
        Ok(output) => evaluate_format_output(
            output.status.code(),
            &output.stdout,
            &output.stderr,
            &root,
            &target_strings,
            version,
        ),
        Err(err) => make_run(
            RuffRunStatus::Failed,
            Some(version),
            None,
            target_strings,
            Vec::new(),
            Some(format!("could not start Ruff format check: {err}")),
        ),
    }
}

/// Decide a format run's status from one finished process. Pure, so
/// exit/payload agreement is testable without spawning anything.
pub fn evaluate_format_output(
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
    snapshot_root: &Path,
    target_strings: &[String],
    version: String,
) -> RuffFormatRun {
    let make = |status, native_exit, reformatted, reason| {
        make_run(
            status,
            Some(version.clone()),
            native_exit,
            target_strings.to_vec(),
            reformatted,
            reason,
        )
    };
    let err_text = snippet(&String::from_utf8_lossy(stderr));
    let failed =
        |native_exit, reason| make(RuffRunStatus::Failed, native_exit, Vec::new(), Some(reason));
    match exit_code {
        Some(0) | Some(1) => match parse_reformatted(stdout, snapshot_root, target_strings) {
            Err(message) => failed(
                exit_code,
                format!(
                    "Ruff format exit {exit_code:?} with invalid payload: {message}; \
                     stderr: {err_text}"
                ),
            ),
            Ok(reformatted) if (exit_code == Some(0)) == reformatted.is_empty() => {
                make(RuffRunStatus::Completed, exit_code, reformatted, None)
            }
            Ok(reformatted) => failed(
                exit_code,
                format!(
                    "Ruff format exit {exit_code:?} inconsistent with {} file(s) \
                     reported for reformatting",
                    reformatted.len()
                ),
            ),
        },
        Some(other) => failed(
            Some(other),
            format!("Ruff format unexpected exit {other}; expected 0 or 1; stderr: {err_text}"),
        ),
        None => failed(
            None,
            format!("Ruff format gave no exit code; stderr: {err_text}"),
        ),
    }
}

/// Decode `Would reformat:` lines and the summary counts, and check
/// both against the requested targets. Paths are mapped relative to
/// the snapshot root through the same normalizer the lint parser
/// uses.
fn parse_reformatted(
    stdout: &[u8],
    snapshot_root: &Path,
    targets: &[String],
) -> Result<Vec<String>, String> {
    let text =
        std::str::from_utf8(stdout).map_err(|err| format!("stdout is not valid UTF-8: {err}"))?;
    let requested: HashSet<&str> = targets.iter().map(String::as_str).collect();
    let mut reformatted: Vec<String> = Vec::new();
    let (mut would_count, mut formatted_count) = (None, None);
    for line in text.lines() {
        if let Some(reported) = line.strip_prefix(REFORMAT_PREFIX) {
            if reported.is_empty() {
                return Err("reformat line has an empty path".to_string());
            }
            let path = normalize_snapshot_path(reported, snapshot_root).ok_or_else(|| {
                format!(
                    "reformat path '{reported}' is outside the snapshot root '{}'",
                    snapshot_root.display()
                )
            })?;
            if !requested.contains(path.as_str()) {
                return Err(format!(
                    "reformat path '{path}' is not one of the requested targets"
                ));
            }
            if reformatted.contains(&path) {
                return Err(format!("reformat path '{path}' is reported twice"));
            }
            reformatted.push(path);
        } else {
            let (would, formatted) = parse_summary_line(line)?;
            if would_count.is_some() || formatted_count.is_some() {
                return Err("format payload has more than one summary line".to_string());
            }
            would_count = would;
            formatted_count = formatted;
        }
    }
    let drifted = reformatted.len();
    match would_count {
        Some(count) if count == drifted => {}
        Some(count) => {
            return Err(format!(
                "summary reports {count} file(s) to reformat but {drifted} path(s) are listed"
            ));
        }
        None if drifted > 0 => {
            return Err("format payload lists paths but has no reformat count".to_string());
        }
        None => {}
    }
    let already = targets.len() - drifted;
    match formatted_count {
        Some(count) if count == already => {}
        Some(count) => {
            return Err(format!(
                "summary reports {count} file(s) already formatted but {already} \
                 target(s) are not listed for reformatting"
            ));
        }
        None if already > 0 => {
            return Err("format payload is missing the already-formatted count".to_string());
        }
        None => {}
    }
    Ok(reformatted)
}

/// One summary line: `{n} file(s) would be reformatted` and/or
/// `{n} file(s) already formatted`, joined with `, `.
fn parse_summary_line(line: &str) -> Result<(Option<usize>, Option<usize>), String> {
    let unrecognized = || format!("unrecognized format output line '{line}'");
    let (mut would, mut formatted) = (None, None);
    for part in line.split(", ") {
        let mut tokens = part.split_whitespace();
        let count: usize = tokens
            .next()
            .ok_or_else(unrecognized)?
            .parse()
            .map_err(|_| unrecognized())?;
        let noun = tokens.next().ok_or_else(unrecognized)?;
        if (count == 1) != (noun == "file") || (noun != "file" && noun != "files") {
            return Err(unrecognized());
        }
        let phrase: Vec<&str> = tokens.collect();
        let slot = match phrase.as_slice() {
            ["would", "be", "reformatted"] => &mut would,
            ["already", "formatted"] => &mut formatted,
            _ => return Err(unrecognized()),
        };
        if slot.is_some() {
            return Err(format!("format summary repeats a count in '{line}'"));
        }
        *slot = Some(count);
    }
    Ok((would, formatted))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::python;
    use crate::ruff::{RUFF_VERSION, probe_executable, resolve_in};
    use std::env;
    use std::fs;
    use std::io;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn root() -> PathBuf {
        PathBuf::from(if cfg!(windows) {
            r"C:\snapshot"
        } else {
            "/snapshot"
        })
    }

    fn evaluate(exit: Option<i32>, stdout: &[u8], targets: &[&str]) -> RuffFormatRun {
        evaluate_format_output(
            exit,
            stdout,
            b"",
            &root(),
            &targets.iter().map(|t| t.to_string()).collect::<Vec<_>>(),
            RUFF_VERSION.to_string(),
        )
    }

    fn under(path: &str) -> String {
        format!("{}{path}", root().display().to_string().replace('\\', "/"))
    }

    // Pure payload/exit agreement: no process is spawned.

    #[test]
    fn clean_and_drift_payloads_complete_as_distinct_outcomes() {
        let clean = evaluate(Some(0), b"2 files already formatted\n", &["a.py", "b.py"]);
        assert!(clean.is_completed() && !clean.needs_format(), "{clean:?}");
        assert_eq!(clean.native_exit, Some(0));
        assert!(clean.reformatted.is_empty() && clean.reason.is_none());

        let drift_payload = format!(
            "Would reformat: {}\n\
             1 file would be reformatted, 1 file already formatted\n",
            under("/pkg/mod.py")
        );
        let drift = evaluate(
            Some(1),
            drift_payload.as_bytes(),
            &["clean.py", "pkg/mod.py"],
        );
        assert!(drift.is_completed() && drift.needs_format(), "{drift:?}");
        assert_eq!(drift.native_exit, Some(1));
        assert_eq!(drift.reformatted, vec!["pkg/mod.py".to_string()]);
        assert_eq!(
            drift.targets,
            vec!["clean.py".to_string(), "pkg/mod.py".to_string()]
        );

        // A whitespace filename rides the line verbatim and maps back
        // to the requested repository-relative target.
        let spaced_payload = format!(
            "Would reformat: {}\n1 file would be reformatted\n",
            under("/with space/a b.py")
        );
        let spaced = evaluate(Some(1), spaced_payload.as_bytes(), &["with space/a b.py"]);
        assert!(spaced.is_completed(), "{spaced:?}");
        assert_eq!(spaced.reformatted, vec!["with space/a b.py".to_string()]);
    }

    #[test]
    fn contradictory_exit_and_payload_never_complete() {
        let would_line = format!(
            "Would reformat: {}\n1 file would be reformatted\n",
            under("/sample.py")
        );
        for (exit, stdout) in [
            (Some(0), would_line.as_bytes()),
            (Some(1), &b"1 file already formatted\n"[..]),
            (Some(1), &b""[..]),
            (Some(0), &b"5 files already formatted\n"[..]),
            (
                Some(1),
                &b"Would reformat: x\n2 files would be reformatted\n"[..],
            ),
            (Some(0), &b"not ruff output\n"[..]),
        ] {
            let run = evaluate(exit, stdout, &["sample.py", "other.py"]);
            assert_eq!(run.status, RuffRunStatus::Failed, "exit {exit:?}");
            assert!(
                run.reformatted.is_empty() && run.reason.is_some(),
                "{run:?}"
            );
        }
        // The summary must account for every requested target.
        let short_summary = format!(
            "Would reformat: {}\n1 file would be reformatted\n",
            under("/sample.py")
        );
        let run = evaluate(
            Some(1),
            short_summary.as_bytes(),
            &["sample.py", "other.py"],
        );
        assert_eq!(run.status, RuffRunStatus::Failed, "{run:?}");
        assert!(
            run.reason.as_deref().unwrap().contains("already-formatted"),
            "{run:?}"
        );
    }

    #[test]
    fn tool_and_parse_errors_are_failed_not_drift() {
        // Exit 2 is how the formatter reports e.g. an unparseable
        // file; it must not be read as formatting drift.
        let crashed = evaluate_format_output(
            Some(2),
            b"",
            b"error: Failed to parse C:\\snapshot\\sample.py:1:12: Expected a parameter\n",
            &root(),
            &["sample.py".to_string()],
            RUFF_VERSION.to_string(),
        );
        assert_eq!(crashed.status, RuffRunStatus::Failed, "{crashed:?}");
        assert_eq!(crashed.native_exit, Some(2));
        assert!(crashed.reformatted.is_empty());
        assert!(
            crashed
                .reason
                .as_deref()
                .unwrap()
                .contains("Failed to parse"),
            "{crashed:?}"
        );

        let no_exit = evaluate(None, b"[]", &["sample.py"]);
        assert_eq!(no_exit.status, RuffRunStatus::Failed);

        let bad_utf8 = evaluate(Some(1), &[0xff, 0xfe], &["sample.py"]);
        assert_eq!(bad_utf8.status, RuffRunStatus::Failed, "{bad_utf8:?}");

        // Paths outside the snapshot, outside the requested targets,
        // or reported twice contradict the payload contract.
        let outside = format!(
            "Would reformat: {}\n1 file would be reformatted\n",
            if cfg!(windows) {
                r"C:\elsewhere\sample.py"
            } else {
                "/elsewhere/sample.py"
            }
        );
        let run = evaluate(Some(1), outside.as_bytes(), &["sample.py"]);
        assert_eq!(run.status, RuffRunStatus::Failed, "{run:?}");
        assert!(
            run.reason.as_deref().unwrap().contains("outside"),
            "{run:?}"
        );

        let unrequested = format!(
            "Would reformat: {}\n1 file would be reformatted\n",
            under("/unrequested.py")
        );
        let run = evaluate(Some(1), unrequested.as_bytes(), &["sample.py"]);
        assert_eq!(run.status, RuffRunStatus::Failed, "{run:?}");
        assert!(
            run.reason.as_deref().unwrap().contains("not one of"),
            "{run:?}"
        );

        let duplicated = format!(
            "Would reformat: {0}\nWould reformat: {0}\n2 files would be reformatted\n",
            under("/sample.py")
        );
        let run = evaluate(Some(1), duplicated.as_bytes(), &["sample.py", "other.py"]);
        assert_eq!(run.status, RuffRunStatus::Failed, "{run:?}");
        assert!(run.reason.as_deref().unwrap().contains("twice"), "{run:?}");
    }

    #[test]
    fn pin_mismatch_and_missing_tool_attempt_no_format() {
        let snapshot = unique_temp_dir("no-attempt");
        let targets = [PathBuf::from("sample.py")];
        let missing = python::run_with_path_entries_and_expected_version(
            &[],
            RUFF_VERSION,
            &snapshot,
            &targets,
        );
        assert_eq!(
            missing.format.status,
            RuffRunStatus::MissingTool,
            "{missing:?}"
        );
        assert_eq!(missing.format.native_exit, None);
        assert!(missing.format.reformatted.is_empty());
        assert_eq!(missing.format.targets, vec!["sample.py".to_string()]);

        let on_path = path_entries();
        if resolve_in(&on_path).is_some() {
            let contents = snapshot.join("sample.py");
            fs::write(&contents, "VALUE=2\n").unwrap();
            let mismatch = python::run_with_path_entries_and_expected_version(
                &on_path, "9.9.9", &snapshot, &targets,
            );
            assert_eq!(
                mismatch.format.status,
                RuffRunStatus::VersionMismatch,
                "{mismatch:?}"
            );
            assert_eq!(mismatch.format.version.as_deref(), Some(RUFF_VERSION));
            assert_eq!(mismatch.format.native_exit, None);
            assert!(mismatch.format.reformatted.is_empty());
            assert!(
                mismatch
                    .format
                    .reason
                    .as_deref()
                    .unwrap_or_default()
                    .contains("9.9.9"),
                "{mismatch:?}"
            );
            // No format attempt means the drifted file is untouched.
            assert_eq!(fs::read_to_string(&contents).unwrap(), "VALUE=2\n");
        }
        let _ = fs::remove_dir_all(&snapshot);
    }

    // Real invocations against the pinned Ruff on PATH.

    struct TestSnapshot {
        root: PathBuf,
    }
    impl Drop for TestSnapshot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn path_entries() -> Vec<PathBuf> {
        env::var_os("PATH")
            .map(|value| env::split_paths(&value).collect())
            .unwrap_or_default()
    }

    fn assert_pinned_ruff() {
        let probed = resolve_in(&path_entries())
            .map(|executable| probe_executable(&executable, RUFF_VERSION));
        assert!(
            matches!(probed, Some(Ok(_))),
            "pinned Ruff {RUFF_VERSION} must be on PATH for real format tests: {probed:?}"
        );
    }

    #[test]
    fn real_format_distinguishes_clean_and_drift_without_writing() {
        assert_pinned_ruff();
        let dir = unique_temp_dir("real-mixed");
        fs::write(dir.join("clean.py"), "VALUE = 2\n").unwrap();
        fs::write(dir.join("drift.py"), "VALUE=2\n").unwrap();
        let snapshot = TestSnapshot { root: dir };
        let before_clean = fs::read(snapshot.root.join("clean.py")).unwrap();
        let before_drift = fs::read(snapshot.root.join("drift.py")).unwrap();

        let targets = [PathBuf::from("clean.py"), PathBuf::from("drift.py")];
        let run = python::run_with_path_entries(&path_entries(), &snapshot.root, &targets);
        assert_eq!(run.format.status, RuffRunStatus::Completed, "{run:?}");
        assert_eq!(run.format.native_exit, Some(1), "{run:?}");
        assert_eq!(run.format.version.as_deref(), Some(RUFF_VERSION));
        assert_eq!(run.format.reformatted, vec!["drift.py".to_string()]);
        assert!(run.format.needs_format());
        assert_eq!(
            run.format.targets,
            vec!["clean.py".to_string(), "drift.py".to_string()]
        );
        // --check is read-only: neither target changes on disk.
        assert_eq!(
            fs::read(snapshot.root.join("clean.py")).unwrap(),
            before_clean
        );
        assert_eq!(
            fs::read(snapshot.root.join("drift.py")).unwrap(),
            before_drift
        );

        let targets = [PathBuf::from("clean.py")];
        let run = python::run_with_path_entries(&path_entries(), &snapshot.root, &targets);
        assert_eq!(run.format.status, RuffRunStatus::Completed, "{run:?}");
        assert_eq!(run.format.native_exit, Some(0), "{run:?}");
        assert!(!run.format.needs_format() && run.format.reformatted.is_empty());
    }

    #[test]
    fn real_whitespace_path_maps_back_and_never_writes() {
        assert_pinned_ruff();
        let dir = unique_temp_dir("real-whitespace");
        let spaced = dir.join("with space");
        fs::create_dir_all(&spaced).unwrap();
        fs::write(spaced.join("a b.py"), "VALUE=2\n").unwrap();
        let snapshot = TestSnapshot { root: dir };
        let target = PathBuf::from("with space").join("a b.py");

        let run = python::run_with_path_entries(
            &path_entries(),
            &snapshot.root,
            std::slice::from_ref(&target),
        );
        assert_eq!(
            run.format.reformatted,
            vec!["with space/a b.py".to_string()]
        );
        assert_eq!(run.format.targets, vec!["with space/a b.py".to_string()]);
        assert_eq!(
            fs::read_to_string(snapshot.root.join(&target)).unwrap(),
            "VALUE=2\n"
        );
    }

    #[test]
    fn format_command_uses_shared_trusted_argv_flags() {
        let command = format_command(
            Path::new("ruff"),
            Path::new("snapshot"),
            &[PathBuf::from("pkg/provider.py")],
        );
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(
            &args[..crate::bounded::RUFF_FORMAT_TRUSTED_ARGV_FLAGS.len()],
            crate::bounded::RUFF_FORMAT_TRUSTED_ARGV_FLAGS
        );
    }

    #[test]
    fn real_syntax_error_fails_format_but_not_lint() {
        assert_pinned_ruff();
        let dir = unique_temp_dir("real-syntax");
        fs::write(dir.join("syntax.py"), "def broken(:\n").unwrap();
        let snapshot = TestSnapshot { root: dir };

        let run = python::run_with_path_entries(
            &path_entries(),
            &snapshot.root,
            &[PathBuf::from("syntax.py")],
        );
        // The lint parser still yields the native syntax diagnostic...
        assert_eq!(run.lint.status, RuffRunStatus::Completed, "{run:?}");
        assert!(run.lint.diagnostics.iter().all(|d| d.is_syntax_error()));
        // ...while the formatter cannot parse the file: a tool/parse
        // failure, reported distinctly from formatting drift.
        assert_eq!(run.format.status, RuffRunStatus::Failed, "{run:?}");
        assert_eq!(run.format.native_exit, Some(2), "{run:?}");
        assert!(run.format.reformatted.is_empty());
        assert!(
            run.format
                .reason
                .as_deref()
                .unwrap_or_default()
                .contains("Failed to parse"),
            "{run:?}"
        );
    }

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn unique_temp_dir(label: &str) -> PathBuf {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.tmp");
        fs::create_dir_all(&base).unwrap();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|dur| dur.as_nanos())
            .unwrap_or(0);
        for _ in 0..100 {
            let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = base.join(format!(
                "aw-swe-ruff-format-test-{label}-{}-{counter}-{nanos}",
                std::process::id()
            ));
            match fs::create_dir(&dir) {
                Ok(()) => return dir,
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => panic!("could not create test dir {}: {err}", dir.display()),
            }
        }
        panic!("could not create a unique test dir for {label}");
    }
}
