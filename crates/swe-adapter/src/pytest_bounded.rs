//! Bounded collection invoke and parse seams over the v1 pytest launcher.

use std::fs;
use std::io::Read;
use std::path::Path;

use super::*;

/// Bounded native collection invocation only: no payload parsing here, so
/// the planner can time invoke and parse as separate phases.
pub(crate) fn execute_collection_bounded_raw(
    interpreter: &Path,
    staging: &Staging,
    scope: &CollectionScope,
    policy: &crate::bounded::BoundedPolicy,
) -> crate::bounded::BoundedOutput {
    let _ = fs::remove_file(&staging.outfile);
    crate::bounded::run_command_bounded(
        &mut collection_command(interpreter, staging, scope),
        policy,
    )
}

/// Decode one bounded collection run and its payload under `policy`.
pub(crate) fn parse_collection_bounded(
    output: &crate::bounded::BoundedOutput,
    staging: &Staging,
    scope: &CollectionScope,
    version: String,
    policy: &crate::bounded::BoundedPolicy,
) -> PytestRun {
    let err_text = snippet(&String::from_utf8_lossy(&output.stderr));
    if output.timed_out || output.truncated || output.start_error.is_some() {
        let status = if output
            .start_error
            .as_deref()
            .is_some_and(|message| message.contains("No such file"))
        {
            RuffRunStatus::MissingTool
        } else {
            RuffRunStatus::Failed
        };
        let reason = if let Some(err) = &output.start_error {
            format!("could not start pytest collection: {err}")
        } else if output.timed_out {
            "pytest collection timed out and its process tree was killed".to_string()
        } else {
            format!(
                "pytest collection exceeded the caller output bound of {} bytes",
                policy.output_cap_bytes
            )
        };
        return failed(status, Some(version), scope, reason);
    }
    if !err_text.is_empty() {
        return failed(
            RuffRunStatus::Failed,
            Some(version),
            scope,
            format!("pytest collection wrote to stderr: {err_text}"),
        );
    }
    if output.exit_code != Some(0) {
        return failed(
            RuffRunStatus::Failed,
            Some(version),
            scope,
            format!(
                "pytest collection launcher exited {:?} without a payload; \
                 stderr: {err_text}",
                output.exit_code
            ),
        );
    }
    let mut file = match fs::File::open(&staging.outfile) {
        Ok(file) => file,
        Err(err) => {
            return failed(
                RuffRunStatus::Failed,
                Some(version),
                scope,
                format!(
                    "pytest collection produced no payload ({}): {err}",
                    staging.outfile.display()
                ),
            );
        }
    };
    let mut payload = Vec::new();
    let read_limit = (policy.output_cap_bytes as u64).saturating_add(1);
    // Read at most cap+1 bytes so an oversized payload never allocates the
    // whole file before the caller's bound is enforced.
    match file.by_ref().take(read_limit).read_to_end(&mut payload) {
        Ok(_) => {}
        Err(err) => {
            return failed(
                RuffRunStatus::Failed,
                Some(version),
                scope,
                format!("pytest collection payload could not be read: {err}"),
            );
        }
    }
    if payload.len() > policy.output_cap_bytes {
        return failed(
            RuffRunStatus::Failed,
            Some(version),
            scope,
            format!(
                "pytest collection payload exceeded the caller output bound of {} bytes",
                policy.output_cap_bytes
            ),
        );
    }
    let text = match std::str::from_utf8(&payload) {
        Ok(text) => text,
        Err(err) => {
            return failed(
                RuffRunStatus::Failed,
                Some(version),
                scope,
                format!("pytest collection payload is not valid UTF-8: {err}"),
            );
        }
    };
    match evaluate_payload(text, &version, &scope.collectible) {
        Ok((node_ids, native_exit)) => make_run(
            RuffRunStatus::Completed,
            Some(version),
            Some(native_exit),
            scope,
            node_ids,
            None,
        ),
        Err(message) => failed(
            RuffRunStatus::Failed,
            Some(version),
            scope,
            format!("invalid pytest collection payload: {message}"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn oversized_collection_payload_rejected_by_cap_without_full_read() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.tmp")
            .join(format!("aw-swe-pytest-cap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let staging = staging_paths(&root);
        fs::create_dir_all(&staging.data_dir).unwrap();
        let scope = CollectionScope {
            targets: vec!["docs/doctest.txt".into()],
            collectible: vec!["docs/doctest.txt".into()],
            unsupported: Vec::new(),
        };
        let policy = crate::bounded::BoundedPolicy {
            timeout: std::time::Duration::from_secs(5),
            output_cap_bytes: 64,
        };
        let output = crate::bounded::BoundedOutput {
            exit_code: Some(0),
            stdout: Vec::new(),
            stderr: Vec::new(),
            timed_out: false,
            start_error: None,
            truncated: false,
        };

        fs::write(&staging.outfile, vec![b'x'; 1024 * 1024]).unwrap();
        let run = parse_collection_bounded(&output, &staging, &scope, "8.4.1".into(), &policy);
        assert_eq!(run.status, RuffRunStatus::Failed);
        assert!(run.node_ids.is_empty());
        assert!(
            run.reason.as_deref().is_some_and(
                |reason| reason.contains("exceeded the caller output bound of 64 bytes")
            ),
            "{:?}",
            run.reason
        );

        // Exactly cap bytes are read completely and proceed to decoding.
        fs::write(&staging.outfile, vec![0xff; 64]).unwrap();
        let at_cap = parse_collection_bounded(&output, &staging, &scope, "8.4.1".into(), &policy);
        assert_eq!(at_cap.status, RuffRunStatus::Failed);
        assert!(
            at_cap
                .reason
                .as_deref()
                .is_some_and(|reason| reason.contains("not valid UTF-8")),
            "{:?}",
            at_cap.reason
        );
        let _ = fs::remove_dir_all(&root);
    }
}
