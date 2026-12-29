//! Bindings read from a resolved base commit.
//!
//! The effective rule bindings and the expected Ruff version come
//! from the base commit tree named by a full OID: the tracked
//! `rules/{SUP-001,CFG-002,DEP-004,SCP-001}.toml` records and
//! `tools/ruff.lock`. Neither the worktree, nor `HEAD`, nor the
//! embedded catalog or pin is consulted as a fallback: a binding
//! required by a consumer that runs for the pair is missing,
//! non-regular, inactive, mismatched, or malformed at the base is
//! an error the caller records as incomplete.

use std::fmt;
use std::path::Path;

use serde::Deserialize;
use swe_adapter::ruff::RuffRun;

use swe_context::git::{self, SnapshotBlobKind};
use swe_registry::{
    Kind, RuleRecord, Status, VERIFIER_BUDGET, VERIFIER_EDGE_POLICY, VERIFIER_PIN, VERIFIER_SCOPE,
    VERIFIER_SUPPRESSION, parse_record,
};

use crate::BindingInfo;

/// Path of the Ruff pin lock in a commit tree.
pub const RUFF_LOCK_PATH: &str = "tools/ruff.lock";

/// One expected catalog record: its tree path, rule id, and verifier.
pub(crate) struct ExpectedBinding {
    pub(crate) path: &'static str,
    pub(crate) id: &'static str,
    pub(crate) verifier: &'static str,
}

const SUPPRESSION: ExpectedBinding = ExpectedBinding {
    path: "rules/SUP-001.toml",
    id: "SUP-001",
    verifier: VERIFIER_SUPPRESSION,
};
const PIN: ExpectedBinding = ExpectedBinding {
    path: "rules/CFG-002.toml",
    id: "CFG-002",
    verifier: VERIFIER_PIN,
};
const BUDGET: ExpectedBinding = ExpectedBinding {
    path: "rules/DEP-004.toml",
    id: "DEP-004",
    verifier: VERIFIER_BUDGET,
};
const SCOPE: ExpectedBinding = ExpectedBinding {
    path: "rules/SCP-001.toml",
    id: "SCP-001",
    verifier: VERIFIER_SCOPE,
};
const EDGE_POLICY: ExpectedBinding = ExpectedBinding {
    path: "rules/DEP-002.toml",
    id: "DEP-002",
    verifier: VERIFIER_EDGE_POLICY,
};
/// The effective bindings loaded from one resolved base commit.
/// A field is `None` when no consumer for that binding runs for
/// the checked pair, so the record was not required at the base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BaseBindings {
    pub(crate) suppression: Option<BindingInfo>,
    pub(crate) pin: Option<BindingInfo>,
    pub(crate) budget: Option<BindingInfo>,
    pub(crate) scope: Option<BindingInfo>,
}

/// Why the bindings at a base commit could not be loaded. The path
/// names the tree entry that failed; no other source was consulted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BaseBindingsError {
    pub(crate) path: String,
    pub(crate) message: String,
}

impl fmt::Display for BaseBindingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

impl std::error::Error for BaseBindingsError {}

pub(crate) fn failure(path: &str, message: String) -> BaseBindingsError {
    BaseBindingsError {
        path: path.to_string(),
        message,
    }
}

/// Read `path` as UTF-8 text from the tree of the resolved base
/// commit `base_oid` in the repository containing `dir`. Only a
/// regular blob qualifies; absence and other entry kinds fail.
pub(crate) fn read_regular_text(
    dir: &Path,
    base_oid: &str,
    path: &str,
) -> Result<String, BaseBindingsError> {
    let blob = git::read_snapshot_blob_at_oid(dir, base_oid, path)
        .map_err(|err| failure(path, format!("cannot read at base {base_oid}: {err}")))?
        .ok_or_else(|| failure(path, format!("missing at base {base_oid}")))?;
    if blob.kind != SnapshotBlobKind::Regular {
        return Err(failure(
            path,
            format!(
                "not a regular file at base {base_oid} ({:?} entry)",
                blob.kind
            ),
        ));
    }
    String::from_utf8(blob.content)
        .map_err(|_| failure(path, format!("not valid UTF-8 at base {base_oid}")))
}

/// Load and validate one applied catalog record at the base commit.
pub(crate) fn load_record(
    dir: &Path,
    base_oid: &str,
    expected: &ExpectedBinding,
) -> Result<RuleRecord, BaseBindingsError> {
    let bad = |message: String| failure(expected.path, message);
    let text = read_regular_text(dir, base_oid, expected.path)?;
    let parsed = parse_record(expected.path, &text);
    if let Some(diag) = parsed.diagnostics.iter().find(|d| d.is_error()) {
        return Err(bad(format!(
            "invalid catalog record at base: {}: {}",
            diag.code, diag.message
        )));
    }
    let Some(record) = parsed.record else {
        return Err(bad(
            "invalid catalog record at base: no record parsed".into()
        ));
    };
    if record.id != expected.id {
        return Err(bad(format!(
            "catalog record at base has id {:?}, expected {:?}",
            record.id, expected.id
        )));
    }
    if record.verifier != expected.verifier {
        return Err(bad(format!(
            "catalog record at base has verifier {:?}, expected {:?}",
            record.verifier, expected.verifier
        )));
    }
    if record.status != Status::Active {
        return Err(bad(format!(
            "catalog record at base is not active (status {:?})",
            record.status.as_str()
        )));
    }
    if !record.binding.resolves() {
        return Err(bad("catalog binding at base has no gate".into()));
    }
    Ok(record)
}

pub(crate) fn to_binding_info(record: RuleRecord) -> BindingInfo {
    BindingInfo {
        rule_id: record.id,
        severity: record.binding.severity,
        version: record.version.to_string(),
    }
}

/// Load one binding only when its consumer runs for this pair;
/// an inapplicable record is never read at the base.
fn load_applicable(
    dir: &Path,
    base_oid: &str,
    expected: &ExpectedBinding,
    applicable: bool,
) -> Result<Option<BindingInfo>, BaseBindingsError> {
    if applicable {
        Ok(Some(to_binding_info(load_record(dir, base_oid, expected)?)))
    } else {
        Ok(None)
    }
}

/// Load the effective bindings from the resolved base commit
/// `base_oid`, requiring each record only when its consumer runs
/// for the pair: suppression, pin, and budget are consumed only
/// over changed Python targets, and scope only under a scope
/// request. A required record that is missing or invalid at the
/// base fails the load naming its path; nothing is taken from the
/// head tree, the worktree, or the embedded catalog.
pub(crate) fn load_bindings(
    dir: &Path,
    base_oid: &str,
    applicable: crate::applicability::BindingsApplicability,
) -> Result<BaseBindings, BaseBindingsError> {
    Ok(BaseBindings {
        suppression: load_applicable(dir, base_oid, &SUPPRESSION, applicable.suppression())?,
        pin: load_applicable(dir, base_oid, &PIN, applicable.pin())?,
        budget: load_applicable(dir, base_oid, &BUDGET, applicable.budget())?,
        scope: load_applicable(dir, base_oid, &SCOPE, applicable.scope())?,
    })
}

/// Load the expected Ruff version at the resolved base commit
/// `base_oid`: from `aw-swe.lock` alone when a lock is present
/// there, otherwise from the legacy `tools/ruff.lock`. Callers
/// that run no Ruff check need not load it. A missing,
/// non-regular, or empty pin fails naming its source path.
pub(crate) fn load_expected_ruff_version(
    dir: &Path,
    base_oid: &str,
) -> Result<String, BaseBindingsError> {
    crate::catalog_lock::expected_ruff_version_at_base(dir, base_oid)
}

#[derive(Debug, Default, Deserialize)]
struct RuffLintConfig {
    select: Option<Vec<String>>,
    #[serde(rename = "extend-select", default)]
    extend_select: Option<Vec<String>>,
}

#[derive(Debug, Default, Deserialize)]
struct RuffConfigFile {
    lint: Option<RuffLintConfig>,
    select: Option<Vec<String>>,
    #[serde(rename = "extend-select", default)]
    extend_select: Option<Vec<String>>,
}

#[derive(Debug, Default, Deserialize)]
struct PyprojectFile {
    tool: Option<PyprojectTool>,
}

#[derive(Debug, Default, Deserialize)]
struct PyprojectTool {
    ruff: Option<RuffConfigFile>,
}

fn lint_codes(config: &RuffConfigFile) -> Vec<String> {
    let mut codes: Vec<String> = Vec::new();
    let mut push = |list: &Option<Vec<String>>| {
        if let Some(list) = list {
            for token in list {
                let token = token.trim().to_uppercase();
                if !token.is_empty() && token.chars().all(|c| c.is_ascii_alphanumeric()) {
                    codes.push(token);
                }
            }
        }
    };
    push(&config.select);
    push(&config.extend_select);
    if let Some(lint) = &config.lint {
        push(&lint.select);
        push(&lint.extend_select);
    }
    codes
}

/// The rule codes the repository itself enables in its Ruff config
/// at the base (`lint.select` plus `lint.extend-select` from
/// `ruff.toml`, else `.ruff.toml`, else `pyproject.toml`
/// `[tool.ruff]`; first present file wins, mirroring Ruff's own
/// discovery at the root). Best effort: absence, a non-regular
/// entry, or unparseable TOML yields no codes and never blocks the
/// check. The native run stays `--isolated` on the catalog floor;
/// these codes only decide which `RUF100` "non-enabled" findings
/// are false positives of that isolation (see
/// [`drop_live_noqa_diagnostics`]).
pub(crate) fn load_repo_enabled_ruff_codes(dir: &Path, base_oid: &str) -> Vec<String> {
    for (path, is_pyproject) in [
        ("ruff.toml", false),
        (".ruff.toml", false),
        ("pyproject.toml", true),
    ] {
        let Ok(Some(text)) = read_regular_text_optional(dir, base_oid, path) else {
            continue;
        };
        let config = if is_pyproject {
            toml::from_str::<PyprojectFile>(&text)
                .ok()
                .and_then(|parsed| parsed.tool.and_then(|tool| tool.ruff))
        } else {
            toml::from_str::<RuffConfigFile>(&text).ok()
        };
        return config.as_ref().map_or_else(Vec::new, lint_codes);
    }
    Vec::new()
}

/// The codes inside a `RUF100` message of the shape
/// ``Unused `noqa` directive (non-enabled: `E402`)``, or `None`
/// when the message carries no readable non-enabled list.
fn non_enabled_codes(message: &str) -> Option<Vec<String>> {
    let marker = "(non-enabled:";
    let start = message.find(marker)? + marker.len();
    let rest = &message[start..];
    let end = rest.find(')')?;
    let codes: Vec<String> = rest[..end]
        .split(|c: char| c == ',' || c.is_whitespace())
        .map(|token| token.trim().trim_matches('`').to_uppercase())
        .filter(|token| !token.is_empty())
        .collect();
    if codes.is_empty() { None } else { Some(codes) }
}

fn code_enabled_by_repo(code: &str, enabled_codes: &[String]) -> bool {
    enabled_codes
        .iter()
        .any(|token| token == "ALL" || code.starts_with(token.as_str()))
}

/// Drop `RUF100` diagnostics whose every non-enabled code is in
/// fact enabled by the repository's own Ruff config at the base:
/// under that config the `noqa` directive is live, and only the
/// isolated catalog-floor selection (`F401,RUF100`) made it look
/// unused. A directive naming any code the repo does not enable
/// stays, as do all non-`RUF100` diagnostics. Only completed runs
/// are filtered; the drop never changes the run's status or exit.
pub(crate) fn drop_live_noqa_diagnostics(run: &mut RuffRun, enabled_codes: &[String]) {
    if enabled_codes.is_empty() || !run.is_completed() {
        return;
    }
    run.diagnostics.retain(|diagnostic| {
        if diagnostic.code.as_deref() != Some("RUF100") {
            return true;
        }
        match non_enabled_codes(&diagnostic.message) {
            Some(codes) => !codes
                .iter()
                .all(|code| code_enabled_by_repo(code, enabled_codes)),
            None => true,
        }
    });
}

/// Read `path` at the base when present as a regular UTF-8 blob;
/// absence is `Ok(None)`, any other entry kind or failure is an
/// error naming the path.
pub(crate) fn read_regular_text_optional(
    dir: &Path,
    base_oid: &str,
    path: &str,
) -> Result<Option<String>, BaseBindingsError> {
    let Some(blob) = git::read_snapshot_blob_at_oid(dir, base_oid, path)
        .map_err(|err| failure(path, format!("cannot read at base {base_oid}: {err}")))?
    else {
        return Ok(None);
    };
    if blob.kind != SnapshotBlobKind::Regular {
        return Err(failure(
            path,
            format!(
                "not a regular file at base {base_oid} ({:?} entry)",
                blob.kind
            ),
        ));
    }
    String::from_utf8(blob.content)
        .map(Some)
        .map_err(|_| failure(path, format!("not valid UTF-8 at base {base_oid}")))
}

/// Load the declared Python floor from `.swe/policy.toml` at the
/// base. No regular policy blob, or no `[python_floor]` subsection
/// in it, leaves the floor disabled (`Ok(None)`); a declared but
/// malformed subsection is an error the caller records as
/// incomplete. Head and worktree policy bytes never contribute.
pub(crate) fn load_floor_declaration(
    dir: &Path,
    base_oid: &str,
) -> Result<Option<swe_policy::python_floor::PythonFloor>, BaseBindingsError> {
    let Some(text) =
        read_regular_text_optional(dir, base_oid, swe_policy::python_floor::POLICY_PATH)?
    else {
        return Ok(None);
    };
    swe_policy::python_floor::parse_policy(&text)
        .map_err(|err| failure(swe_policy::python_floor::POLICY_PATH, err.to_string()))
}

/// Load the Pyright and pytest pins from
/// `tools/python-floor.lock` at the base. A missing, non-regular,
/// or malformed lock is an error; no embedded version is consulted
/// as a fallback.
pub(crate) fn load_floor_pins(
    dir: &Path,
    base_oid: &str,
) -> Result<swe_policy::python_floor::PythonFloorPins, BaseBindingsError> {
    let text = read_regular_text(
        dir,
        base_oid,
        swe_policy::python_floor::PYTHON_FLOOR_LOCK_PATH,
    )?;
    swe_policy::python_floor::parse_pin_lock(&text).map_err(|err| {
        failure(
            swe_policy::python_floor::PYTHON_FLOOR_LOCK_PATH,
            err.to_string(),
        )
    })
}

/// Load the workflow text named by the floor declaration from the
/// base tree. Absence is `Ok(None)` (the mapping check decides
/// what a missing workflow means); a non-regular entry or an
/// unreadable blob is an error.
pub(crate) fn load_floor_workflow(
    dir: &Path,
    base_oid: &str,
    path: &str,
) -> Result<Option<String>, BaseBindingsError> {
    read_regular_text_optional(dir, base_oid, path)
}

/// Load the declared edge-policy topology from `.swe/policy.toml`
/// at the base. No regular policy blob, or no `[edge_policy]`
/// section in it, leaves edge policy disabled (`Ok(None)`); a
/// declared but malformed section is an error the caller records
/// as incomplete. Head and worktree policy bytes never contribute.
pub(crate) fn load_edge_policy_declaration(
    dir: &Path,
    base_oid: &str,
) -> Result<Option<swe_policy::edge_policy::EdgePolicy>, BaseBindingsError> {
    let Some(text) =
        read_regular_text_optional(dir, base_oid, swe_policy::python_floor::POLICY_PATH)?
    else {
        return Ok(None);
    };
    swe_policy::edge_policy::parse_policy(&text)
        .map_err(|err| failure(swe_policy::python_floor::POLICY_PATH, err.to_string()))
}

/// Load the `DEP-002` catalog binding at the base. The record must
/// be the active hard `check:dependency/edge-policy` record bound
/// to the CI gate as required with error severity; anything else
/// is an error, never a fallback to head, worktree, or embedded
/// catalog bytes.
pub(crate) fn load_edge_policy_binding(
    dir: &Path,
    base_oid: &str,
) -> Result<BindingInfo, BaseBindingsError> {
    load_strict_binding(dir, base_oid, &EDGE_POLICY)
}

/// Load one catalog binding at the base, requiring the active
/// hard CI-required error record; anything else is an error,
/// never a fallback to head, worktree, or embedded bytes.
pub(crate) fn load_strict_binding(
    dir: &Path,
    base_oid: &str,
    expected: &ExpectedBinding,
) -> Result<BindingInfo, BaseBindingsError> {
    let record = load_record(dir, base_oid, expected)?;
    if record.kind != Kind::Hard {
        return Err(failure(
            expected.path,
            format!(
                "catalog record at base is not hard (kind {:?})",
                record.kind.as_str()
            ),
        ));
    }
    if record.binding.gate.as_deref() != Some("CI") {
        return Err(failure(
            expected.path,
            format!(
                "catalog binding at base names gate {:?}, expected \"CI\"",
                record.binding.gate
            ),
        ));
    }
    if !record.binding.required {
        return Err(failure(
            expected.path,
            "catalog binding at base is not required".to_string(),
        ));
    }
    if record.binding.severity != "error" {
        return Err(failure(
            expected.path,
            format!(
                "catalog binding at base has severity {:?}, expected \"error\"",
                record.binding.severity
            ),
        ));
    }
    Ok(to_binding_info(record))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write as IoWrite;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::applicability::BindingsApplicability;
    use swe_adapter::ruff::{RUFF_VERSION, RuffRun, RuffRunStatus};
    use swe_registry::VERIFIER_SUPPRESSION;
    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TestRepo {
        root: PathBuf,
    }

    impl TestRepo {
        fn new() -> Self {
            let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|dur| dur.as_nanos())
                .unwrap_or(0);
            let root = std::env::temp_dir().join(format!(
                "aw-swe-base-bindings-test-{}-{counter}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&root).expect("create test repo dir");
            let repo = TestRepo { root };
            repo.git(&["init", "-q", "--initial-branch=main", "."]);
            repo.git(&["config", "user.email", "test@example.com"]);
            repo.git(&["config", "user.name", "Test"]);
            repo.git(&["config", "commit.gpgsign", "false"]);
            repo.git(&["config", "core.autocrlf", "false"]);
            repo
        }

        fn git(&self, args: &[&str]) -> Vec<u8> {
            self.git_with_stdin(args, None)
        }

        fn git_with_stdin(&self, args: &[&str], stdin: Option<&[u8]>) -> Vec<u8> {
            let mut cmd = Command::new("git");
            cmd.arg("-C").arg(&self.root);
            for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
                cmd.env_remove(name);
            }
            cmd.env("GIT_TERMINAL_PROMPT", "0");
            cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
            cmd.args(args);
            if stdin.is_some() {
                cmd.stdin(Stdio::piped());
            }
            let mut child = cmd.spawn().expect("spawn git");
            if let Some(input) = stdin {
                child
                    .stdin
                    .as_mut()
                    .expect("git stdin")
                    .write_all(input)
                    .expect("write git stdin");
            }
            let output = child.wait_with_output().expect("run git");
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            output.stdout
        }

        fn write(&self, relative: &str, content: &str) {
            self.write_bytes(relative, content.as_bytes());
        }

        fn write_bytes(&self, relative: &str, content: &[u8]) {
            let dest = self.root.join(relative);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).expect("create parent dir");
            }
            fs::write(dest, content).expect("write test file");
        }

        fn commit(&self, message: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
            let out = self.git(&["rev-parse", "HEAD"]);
            String::from_utf8_lossy(&out).trim().to_string()
        }
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn rule_text(id: &str, version: u64, verifier: &str, severity: &str, status: &str) -> String {
        let (kind, required, precedence) = if id == "DEP-004" {
            ("advisory", false, "default")
        } else {
            ("hard", true, "floor")
        };
        format!(
            "id = \"{id}\"\n\
             version = {version}\n\
             kind = \"{kind}\"\n\
             claim = \"{id} claim\"\n\
             trigger = [\"git\"]\n\
             applies = {{ include = [\"**\"], exclude = [] }}\n\
             verifier = \"{verifier}\"\n\
             predicate = \"{id} predicate\"\n\
             binding = {{ gate = \"gate\", required = {required}, severity = \"{severity}\" }}\n\
             precedence = \"{precedence}\"\n\
             verdict = \"code\"\n\
             bypass = []\n\
             fixtures = {{ red = \"fixtures/{id}/red\", green = \"fixtures/{id}/green\" }}\n\
             evidence = []\n\
             status = \"{status}\"\n\
             owner = \"aw-swe\"\n"
        )
    }

    fn sup_text(version: u64, severity: &str) -> String {
        rule_text("SUP-001", version, VERIFIER_SUPPRESSION, severity, "active")
    }

    fn full_files(severity: &str, version: u64, pin: &str) -> Vec<(&'static str, String)> {
        vec![
            ("sample.py", "VALUE = 1\n".to_string()),
            (
                "rules/SUP-001.toml",
                rule_text("SUP-001", version, VERIFIER_SUPPRESSION, severity, "active"),
            ),
            (
                "rules/CFG-002.toml",
                rule_text(
                    "CFG-002",
                    version,
                    swe_registry::VERIFIER_PIN,
                    severity,
                    "active",
                ),
            ),
            (
                "rules/DEP-004.toml",
                rule_text(
                    "DEP-004",
                    version,
                    swe_registry::VERIFIER_BUDGET,
                    "advisory",
                    "active",
                ),
            ),
            (
                "rules/SCP-001.toml",
                rule_text(
                    "SCP-001",
                    version,
                    swe_registry::VERIFIER_SCOPE,
                    severity,
                    "active",
                ),
            ),
            ("tools/ruff.lock", format!("ruff = \"{pin}\"\n")),
        ]
    }

    /// Two-commit repo: `base_files` at the base, `head_files` at the head.
    fn repo_with(
        base_files: &[(&str, &str)],
        head_files: &[(&str, &str)],
    ) -> (TestRepo, String, String) {
        let repo = TestRepo::new();
        for (path, content) in base_files {
            repo.write(path, content);
        }
        let base = repo.commit("base");
        for (path, content) in head_files {
            repo.write(path, content);
        }
        let head = repo.commit("head");
        (repo, base, head)
    }

    fn owned<'a>(files: &'a [(&'static str, String)]) -> Vec<(&'a str, &'a str)> {
        files.iter().map(|(p, c)| (*p, c.as_str())).collect()
    }

    #[test]
    fn base_bindings_and_pin_win_over_head_worktree_and_embedded() {
        let base_files = full_files("warning", 7, "9.9.9");
        let head_files = full_files("error", 1, "8.8.8");
        let (repo, base, _head) = repo_with(&owned(&base_files), &owned(&head_files));
        // Dirty worktree agrees with head, not with the base: ignored.
        repo.write("rules/SUP-001.toml", &sup_text(1, "error"));
        repo.write("tools/ruff.lock", "ruff = \"7.7.7\"\n");

        let loaded = load_bindings(&repo.root, &base, BindingsApplicability::new(true, true))
            .expect("base bindings load");
        let suppression = loaded.suppression.as_ref().expect("suppression binding");
        assert_eq!(suppression.rule_id, "SUP-001");
        assert_eq!(suppression.severity, "warning");
        assert_eq!(suppression.version, "7");
        let pin = loaded.pin.as_ref().expect("pin binding");
        assert_eq!(pin.rule_id, "CFG-002");
        assert_eq!(pin.severity, "warning");
        assert_eq!(pin.version, "7");
        let budget = loaded.budget.as_ref().expect("budget binding");
        assert_eq!(budget.rule_id, "DEP-004");
        assert_eq!(budget.version, "7");
        let scope = loaded.scope.as_ref().expect("scope binding");
        assert_eq!(scope.rule_id, "SCP-001");
        assert_eq!(scope.version, "7");
        let embedded = crate::embedded_binding(VERIFIER_SUPPRESSION).expect("embedded SUP");
        assert_ne!(suppression, &embedded);
        assert_eq!(
            load_expected_ruff_version(&repo.root, &base).expect("base pin loads"),
            "9.9.9"
        );
    }

    #[test]
    fn missing_at_base_never_falls_back_to_head() {
        let head_files = full_files("error", 1, "8.8.8");
        let mut base_files: Vec<(&str, &str)> = head_files
            .iter()
            .filter(|(path, _)| *path != "rules/SUP-001.toml" && *path != "tools/ruff.lock")
            .map(|(p, c)| (*p, c.as_str()))
            .collect();
        base_files.push(("sample.py", "VALUE = 0\n"));
        let (repo, base, _head) = repo_with(&base_files, &owned(&head_files));

        let err = load_bindings(&repo.root, &base, BindingsApplicability::new(true, true))
            .expect_err("missing SUP at base must fail");
        assert_eq!(err.path, "rules/SUP-001.toml");
        assert!(err.message.contains("missing"), "{err}");
        let err = load_expected_ruff_version(&repo.root, &base)
            .expect_err("missing pin at base must fail");
        assert_eq!(err.path, RUFF_LOCK_PATH);
        assert!(err.message.contains("missing"), "{err}");
    }

    #[test]
    fn non_regular_rule_at_base_never_falls_back_to_head() {
        let head_files = full_files("error", 1, "8.8.8");
        let repo = TestRepo::new();
        for (path, content) in owned(&head_files) {
            if path != "rules/SUP-001.toml" {
                repo.write(path, content);
            }
        }
        let blob = repo.git_with_stdin(&["hash-object", "-w", "--stdin"], Some(b"elsewhere\n"));
        let blob_oid = String::from_utf8_lossy(&blob).trim().to_string();
        repo.git(&["add", "-A"]);
        repo.git(&[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("120000,{blob_oid},rules/SUP-001.toml"),
        ]);
        repo.git(&["commit", "-q", "-m", "base with symlink rule"]);
        let base = String::from_utf8_lossy(&repo.git(&["rev-parse", "HEAD"]))
            .trim()
            .to_string();
        repo.write("rules/SUP-001.toml", &sup_text(1, "error"));
        let _head = repo.commit("head with regular rule");

        let err = load_bindings(&repo.root, &base, BindingsApplicability::new(true, true))
            .expect_err("symlink rule at base must fail");
        assert_eq!(err.path, "rules/SUP-001.toml");
        assert!(err.message.contains("not a regular file"), "{err}");
    }

    #[test]
    fn inactive_mismatched_or_broken_record_at_base_is_incomplete() {
        let good_head_sup = sup_text(1, "error");
        let cases: Vec<(String, &str)> = vec![
            (
                rule_text("SUP-001", 1, VERIFIER_SUPPRESSION, "error", "draft"),
                "not active",
            ),
            (
                rule_text("SUP-999", 1, VERIFIER_SUPPRESSION, "error", "active"),
                "SUP-999",
            ),
            (
                rule_text("SUP-001", 1, swe_registry::VERIFIER_PIN, "error", "active"),
                "verifier",
            ),
            (sup_text(1, "blocker"), "blocker"),
            (
                sup_text(1, "error").replace("gate = \"gate\"", "gate = \"\""),
                "no gate",
            ),
        ];
        for (sup, needle) in cases {
            let (repo, base, _head) = repo_with(
                &[
                    ("sample.py", "VALUE = 1\n"),
                    ("rules/SUP-001.toml", sup.as_str()),
                ],
                &[
                    ("sample.py", "VALUE = 1\n"),
                    ("rules/SUP-001.toml", good_head_sup.as_str()),
                ],
            );
            let err = load_bindings(&repo.root, &base, BindingsApplicability::new(true, true))
                .expect_err("broken suppression record at base must fail");
            assert_eq!(err.path, "rules/SUP-001.toml");
            assert!(err.to_string().contains(needle), "{err} lacks {needle:?}");
        }
    }

    #[test]
    fn empty_pin_at_base_is_incomplete() {
        let (repo, base, _head) = repo_with(
            &[
                ("sample.py", "VALUE = 1\n"),
                ("tools/ruff.lock", "ruff = \"\"\n"),
            ],
            &[
                ("sample.py", "VALUE = 1\n"),
                ("tools/ruff.lock", "ruff = \"8.8.8\"\n"),
            ],
        );
        let err =
            load_expected_ruff_version(&repo.root, &base).expect_err("empty pin at base must fail");
        assert_eq!(err.path, RUFF_LOCK_PATH);
        assert!(err.message.contains("no quoted"), "{err}");
    }

    #[test]
    fn ref_instead_of_full_oid_never_reads_head_tree() {
        let base_files = full_files("warning", 7, "9.9.9");
        let head_files = full_files("error", 1, "8.8.8");
        let (repo, base, _head) = repo_with(&owned(&base_files), &owned(&head_files));
        for not_oid in ["HEAD", &base[..7]] {
            let err = load_bindings(&repo.root, not_oid, BindingsApplicability::new(true, true))
                .expect_err("non-OID base must not resolve HEAD");
            assert!(err.to_string().contains("full commit OID"), "{err}");
            let err = load_expected_ruff_version(&repo.root, not_oid)
                .expect_err("non-OID base must not resolve HEAD");
            assert!(err.to_string().contains("full commit OID"), "{err}");
        }
        let unknown = "0".repeat(40);
        let err = load_bindings(&repo.root, &unknown, BindingsApplicability::new(true, true))
            .expect_err("unknown OID must fail");
        assert!(err.to_string().contains("cannot resolve"), "{err}");
    }

    #[test]
    fn pin_mapping_follows_the_base_expected_version() {
        let pin_binding = Some(BindingInfo {
            rule_id: "CFG-002".to_string(),
            severity: "warning".to_string(),
            version: "3".to_string(),
        });
        let mismatch = |observed: &str| RuffRun {
            status: RuffRunStatus::VersionMismatch,
            version: Some(observed.to_string()),
            native_exit: None,
            targets: vec!["sample.py".to_string()],
            diagnostics: Vec::new(),
            reason: Some("probe failed".to_string()),
        };
        // Observed is the embedded pin but the base expects another
        // version: the finding and counter follow the base pin.
        let (run, findings) = crate::map_ruff_run(&mismatch(RUFF_VERSION), &pin_binding, "9.9.9");
        assert_eq!(run.status, swe_model::RunStatus::VersionMismatch);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule_id, "CFG-002");
        assert_eq!(findings[0].severity, "warning");
        assert!(
            findings[0].message.contains("9.9.9"),
            "{}",
            findings[0].message
        );
        assert!(findings[0].message.contains(RUFF_VERSION));
        assert_eq!(
            crate::pin_evaluation(&mismatch(RUFF_VERSION), "9.9.9"),
            (1, 1)
        );
        // Against the embedded expectation, the same observed run is
        // not a mismatch at all.
        let (_run, findings) =
            crate::map_ruff_run(&mismatch(RUFF_VERSION), &pin_binding, RUFF_VERSION);
        assert!(findings.is_empty());
        assert_eq!(
            crate::pin_evaluation(&mismatch(RUFF_VERSION), RUFF_VERSION),
            (0, 0)
        );
        // Observed equal to the base expectation never fires either.
        let (_run, findings) = crate::map_ruff_run(&mismatch("9.9.9"), &pin_binding, "9.9.9");
        assert!(findings.is_empty());
    }

    #[test]
    fn repo_enabled_codes_come_from_the_base_ruff_config() {
        use swe_adapter::ruff::RuffDiagnostic;

        let repo = TestRepo::new();
        repo.write(
            "pyproject.toml",
            "[tool.ruff.lint]\nselect = [\"E4\", \"F\"]\nextend-select = [\"E402\"]\n",
        );
        let base = repo.commit("base");
        // A later commit must not contribute: codes read at the
        // base, never from the head tree.
        repo.write("pyproject.toml", "[tool.ruff.lint]\nselect = [\"ALL\"]\n");
        let _head = repo.commit("head");
        assert_eq!(
            load_repo_enabled_ruff_codes(&repo.root, &base),
            vec!["E4".to_string(), "F".to_string(), "E402".to_string()]
        );

        // A dedicated ruff.toml at the base wins over pyproject.
        let repo = TestRepo::new();
        repo.write("ruff.toml", "[lint]\nselect = [\"PL\"]\n");
        repo.write("pyproject.toml", "[tool.ruff.lint]\nselect = [\"E4\"]\n");
        let base = repo.commit("base");
        assert_eq!(
            load_repo_enabled_ruff_codes(&repo.root, &base),
            vec!["PL".to_string()]
        );

        // No repo config at the base: no codes, never an error.
        let repo = TestRepo::new();
        repo.write("sample.py", "VALUE = 1\n");
        let base = repo.commit("base");
        assert!(load_repo_enabled_ruff_codes(&repo.root, &base).is_empty());

        // The filter drops only the false-positive RUF100 shape:
        // every non-enabled code repo-enabled (exact, prefix, or
        // ALL), keeping mixed directives and other diagnostics.
        let diag = |code: &str, message: &str| RuffDiagnostic {
            code: Some(code.to_string()),
            path: "sample.py".to_string(),
            line: 1,
            column: 1,
            message: message.to_string(),
        };
        let mut run = RuffRun {
            status: RuffRunStatus::Completed,
            version: Some(RUFF_VERSION.to_string()),
            native_exit: Some(1),
            targets: vec!["sample.py".to_string()],
            diagnostics: vec![
                diag("RUF100", "Unused `noqa` directive (non-enabled: `E402`)"),
                diag(
                    "RUF100",
                    "Unused `noqa` directive (non-enabled: `E402`, `TRY003`)",
                ),
                diag("F401", "`os` imported but unused"),
            ],
            reason: None,
        };
        drop_live_noqa_diagnostics(&mut run, &["E4".to_string()]);
        let kept: Vec<&str> = run
            .diagnostics
            .iter()
            .map(|d| d.code.as_deref().unwrap_or(""))
            .collect();
        // E402 is live under the repo `E4` prefix; TRY003 is not,
        // so the mixed directive and the F401 survive.
        assert_eq!(kept, ["RUF100", "F401"], "{:?}", run.diagnostics);
        assert_eq!(run.native_exit, Some(1));
        assert!(run.is_completed());
        drop_live_noqa_diagnostics(&mut run, &["ALL".to_string()]);
        assert_eq!(run.diagnostics.len(), 1);
        assert_eq!(run.diagnostics[0].code.as_deref(), Some("F401"));
    }

    #[test]
    fn collect_resolved_uses_explicit_oids_not_head_or_worktree() {
        let repo = TestRepo::new();
        repo.write("sample.py", "VALUE = 1\n");
        let base = repo.commit("base");
        repo.write("sample.py", "VALUE = 2\n");
        let explicit_head = repo.commit("explicit head");
        repo.write("sample.py", "VALUE = 3\n");
        let _later_head = repo.commit("later head");
        repo.write("sample.py", "VALUE = 4\n");

        let changeset = git::collect_resolved(&repo.root, &base, &explicit_head)
            .expect("collect from resolved OIDs");
        assert_eq!(changeset.base_oid, base);
        assert_eq!(changeset.head_oid, explicit_head);
        assert_eq!(changeset.files[0].content, "VALUE = 2\n");

        let blob = git::read_snapshot_blob_at_oid(&repo.root, &base, "sample.py")
            .expect("read blob at OID")
            .expect("blob present");
        assert_eq!(blob.content, b"VALUE = 1\n");
        assert!(git::collect_resolved(&repo.root, "HEAD", &explicit_head).is_err());
        assert!(git::read_snapshot_blob_at_oid(&repo.root, "HEAD", "sample.py").is_err());
    }
}
