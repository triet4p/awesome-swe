//! Shared report data model: findings, tool runs, and the verdict.
//!
//! A [`Report`] is the single result of one check. Its verdict is
//! always derived from the findings, the required runs, and any
//! recorded reason the check could not complete, so a pass cannot be
//! constructed from an empty or unfinished run: incompleteness
//! outranks blockers, which outrank a pass.

use serde::{Serialize, Serializer};
pub mod counters;
pub mod observer;
#[cfg(test)]
mod schema_docs_tests;
pub mod seam;

/// Overall outcome of a check, serialized as its numeric code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Verdict {
    /// Every required run completed and nothing blocked the change.
    Pass,
    /// Every required run completed, but findings block the change.
    Blocked,
    /// A precondition was missing or a required run did not complete.
    Incomplete,
}

impl Verdict {
    /// Process-style code for this verdict: 0, 1, or 2.
    pub fn code(self) -> u8 {
        match self {
            Self::Pass => 0,
            Self::Blocked => 1,
            Self::Incomplete => 2,
        }
    }
}

impl Serialize for Verdict {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u8(self.code())
    }
}

/// One finding, from the built-in predicate or a native tool. A
/// finding whose severity is `advisory` is reported but never blocks
/// on its own; every other severity blocks when all required runs
/// completed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub rule_id: String,
    pub severity: String,
    /// Repository-relative path with `/` separators.
    pub path: String,
    /// 1-based line in the checked (head) content.
    pub line: u32,
    /// 1-based column in the checked (head) content.
    pub column: u32,
    pub message: String,
}

/// Outcome state of one tool run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    #[default]
    /// Spawned, exited 0 or 1, and its payload was validated.
    Completed,
    /// No executable was found on `PATH`.
    MissingTool,
    /// The executable on `PATH` is below the minimum version.
    VersionMismatch,
    /// The tool was probed, but the run itself failed.
    Failed,
}

/// One execution of a native tool over the checked snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct Run {
    /// Tool name, for example `ruff`.
    pub tool: String,
    /// Whether this run must complete for the check to pass.
    pub required: bool,
    pub status: RunStatus,
    /// Native rule codes selected for the run.
    pub rules: Vec<String>,
    /// Repository-relative paths actually checked, with `/`
    /// separators. A run that did not complete checked nothing,
    /// so this stays empty even when `requested` is not.
    pub targets: Vec<String>,
    /// Repository-relative paths the run was asked to check, when
    /// that differs from what it covered. Absent from the
    /// serialized form when empty, so plain runs are unchanged.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requested: Vec<String>,
    /// Requested paths the run could not cover under its bound
    /// form or scope, when worth recording. Absent from the
    /// serialized form when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unsupported: Vec<String>,
    /// Observed tool version, when one was read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Native process exit code, when the process exited.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_exit: Option<i32>,
    /// Why the run did not complete, when it did not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl Run {
    pub fn is_completed(&self) -> bool {
        self.status == RunStatus::Completed
    }
}

/// The lock verification recorded on a check whose base commit
/// carries `aw-swe.lock`. Absent fields were inapplicable or
/// unobserved for this check and are never fabricated. `status` is
/// `matched`, `mismatch`, or `invalid`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LockSection {
    pub status: String,
    /// Catalog digest recorded in the lock at the base.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog_expected: Option<String>,
    /// Catalog digest recomputed from the committed blobs at the base.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog_actual: Option<String>,
    /// Ruff version pinned in the lock at the base.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ruff_expected: Option<String>,
    /// Ruff version observed by the check's own Ruff probe.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ruff_observed: Option<String>,
}

/// One declared gate execution recorded on a check that opted into
/// gates. `status` is `pass`, `failed`, or `incomplete`; `exit` is
/// the observed exit code when the gate process produced one;
/// `reason_code` is the stable classification token (`ok` on pass);
/// `output_sha256` digests the minimally scrubbed captured output
/// when the gate ran and is absent when it never started. Raw gate
/// output is never recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GateResult {
    pub id: String,
    pub status: String,
    pub exit: Option<i32>,
    pub reason_code: String,
    pub output_sha256: Option<String>,
    pub output_truncated: bool,
    pub duration_ms: u64,
}

/// The merged result of one check: resolved commits, findings, tool
/// runs, and the derived verdict. `reason` records why the check
/// could not complete when it could not; it is absent otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    /// Resolved base commit OID, when resolution succeeded.
    #[serde(skip_serializing_if = "Option::is_none")]
    base: Option<String>,
    /// Resolved head commit OID, when resolution succeeded.
    #[serde(skip_serializing_if = "Option::is_none")]
    head: Option<String>,
    verdict: Verdict,
    findings: Vec<Finding>,
    runs: Vec<Run>,
    /// Why the check could not complete, when it could not.
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    /// Lock verification, present only when the base commit carries
    /// a lock; absent on every legacy report.
    #[serde(skip_serializing_if = "Option::is_none")]
    lock: Option<LockSection>,
    /// Declared gate outcomes, present only when the caller opted
    /// into gates for this check; absent on every other report.
    #[serde(skip_serializing_if = "Option::is_none")]
    gates: Option<Vec<GateResult>>,
}

impl Report {
    /// Build a report, deriving the verdict from the findings, the
    /// runs, and whether `reason` marks an incomplete check.
    ///
    /// Derivation, in precedence order:
    ///
    /// - [`Verdict::Incomplete`] when `reason` is present, when no
    ///   required run is present, or when any required run did not
    ///   complete. Findings and runs are still carried as recorded.
    /// - [`Verdict::Blocked`] when every required run completed and
    ///   there is a non-advisory finding, or a completed required
    ///   run reported a blocking native exit. Findings whose
    ///   severity is `advisory` never block on their own.
    /// - [`Verdict::Pass`] only when every required run completed
    ///   and nothing blocked the change; advisory findings alone
    ///   still pass.
    pub fn new(
        base: Option<String>,
        head: Option<String>,
        findings: Vec<Finding>,
        runs: Vec<Run>,
        reason: Option<String>,
    ) -> Self {
        let verdict = derive_verdict(&findings, &runs, reason.is_some(), None);
        Self {
            base,
            head,
            verdict,
            findings,
            runs,
            reason,
            lock: None,
            gates: None,
        }
    }

    /// Attach the lock verification section observed for this
    /// check. The verdict is unchanged: lock incompleteness is
    /// recorded through `reason` before this is attached.
    pub fn with_lock(mut self, lock: LockSection) -> Self {
        self.lock = Some(lock);
        self
    }

    /// The lock verification section, when the base carried a lock.
    pub fn lock(&self) -> Option<&LockSection> {
        self.lock.as_ref()
    }

    /// Attach the declared gate outcomes observed for this check,
    /// in declaration order, re-deriving the verdict over them: a
    /// failed gate blocks and an incomplete gate makes the check
    /// incomplete, while findings and runs already measured stay
    /// recorded exactly as they were.
    pub fn with_gates(mut self, gates: Vec<GateResult>) -> Self {
        self.gates = Some(gates);
        self.verdict = derive_verdict(
            &self.findings,
            &self.runs,
            self.reason.is_some(),
            self.gates.as_deref(),
        );
        self
    }

    /// The declared gate outcomes, when this check opted into gates.
    pub fn gates(&self) -> Option<&[GateResult]> {
        self.gates.as_deref()
    }

    /// Resolved base commit OID, when resolution succeeded.
    pub fn base(&self) -> Option<&str> {
        self.base.as_deref()
    }

    /// Resolved head commit OID, when resolution succeeded.
    pub fn head(&self) -> Option<&str> {
        self.head.as_deref()
    }

    pub fn verdict(&self) -> Verdict {
        self.verdict
    }

    pub fn findings(&self) -> &[Finding] {
        &self.findings
    }

    pub fn runs(&self) -> &[Run] {
        &self.runs
    }

    /// Why the check could not complete, when it could not.
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }

    /// Merge extra findings, runs, and incompleteness reasons into
    /// this report, deriving the verdict once over the union: an
    /// added reason or an uncompleted required run makes the
    /// result incomplete (2) while findings already measured stay
    /// recorded ahead of it. The resolved base/head pair and any
    /// existing reason are carried over unchanged.
    pub fn merge_parts(&self, findings: Vec<Finding>, runs: Vec<Run>, reasons: &[String]) -> Self {
        let mut merged_findings = self.findings.clone();
        merged_findings.extend(findings);
        let mut merged_runs = self.runs.clone();
        merged_runs.extend(runs);
        let mut reason_parts: Vec<String> = self.reason.clone().into_iter().collect();
        reason_parts.extend(reasons.iter().cloned());
        let mut merged = Self::new(
            self.base.clone(),
            self.head.clone(),
            merged_findings,
            merged_runs,
            (!reason_parts.is_empty()).then(|| reason_parts.join("; ")),
        );
        merged.lock = self.lock.clone();
        merged.gates = self.gates.clone();
        if merged.gates.is_some() {
            merged.verdict = derive_verdict(
                &merged.findings,
                &merged.runs,
                merged.reason.is_some(),
                merged.gates.as_deref(),
            );
        }
        merged
    }

    /// Serialize this report as one JSON object.
    pub fn to_json_string(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }
}

fn derive_verdict(
    findings: &[Finding],
    runs: &[Run],
    incomplete: bool,
    gates: Option<&[GateResult]>,
) -> Verdict {
    if incomplete
        || gates
            .unwrap_or_default()
            .iter()
            .any(|gate| gate.status == "incomplete")
    {
        return Verdict::Incomplete;
    }
    let mut required_seen = false;
    for run in runs.iter().filter(|run| run.required) {
        required_seen = true;
        if !run.is_completed() {
            return Verdict::Incomplete;
        }
    }
    if !required_seen {
        return Verdict::Incomplete;
    }
    let native_blocked = runs
        .iter()
        .filter(|run| run.required && run.is_completed())
        .any(|run| run.native_exit == Some(1));
    let blocking = findings
        .iter()
        .any(|finding| finding.severity != "advisory");
    let gate_blocked = gates
        .unwrap_or_default()
        .iter()
        .any(|gate| gate.status == "failed");
    if blocking || native_blocked || gate_blocked {
        Verdict::Blocked
    } else {
        Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(severity: &str) -> Finding {
        Finding {
            rule_id: "DEP-004".to_string(),
            severity: severity.to_string(),
            path: "oversize.txt".to_string(),
            line: 1,
            column: 1,
            message: "file-budget finding".to_string(),
        }
    }

    fn required_run(status: RunStatus, native_exit: Option<i32>) -> Run {
        Run {
            tool: "ruff".to_string(),
            required: true,
            status,
            rules: vec!["F401".to_string()],
            targets: vec!["sample.py".to_string()],
            requested: Vec::new(),
            unsupported: Vec::new(),
            version: None,
            native_exit,
            reason: None,
        }
    }

    #[test]
    fn verdict_advisory_only_passes_when_required_run_completed() {
        let report = Report::new(
            None,
            None,
            vec![finding("advisory")],
            vec![required_run(RunStatus::Completed, Some(0))],
            None,
        );
        assert_eq!(report.verdict(), Verdict::Pass);
        assert_eq!(report.verdict().code(), 0);
        assert_eq!(report.findings().len(), 1);
    }

    #[test]
    fn verdict_advisory_does_not_mask_native_blocker() {
        let report = Report::new(
            None,
            None,
            vec![finding("advisory")],
            vec![required_run(RunStatus::Completed, Some(1))],
            None,
        );
        assert_eq!(report.verdict(), Verdict::Blocked);
    }

    #[test]
    fn verdict_advisory_and_blocking_finding_block() {
        let mut blocker = finding("error");
        blocker.rule_id = "F401".to_string();
        let report = Report::new(
            None,
            None,
            vec![finding("advisory"), blocker],
            vec![required_run(RunStatus::Completed, Some(1))],
            None,
        );
        assert_eq!(report.verdict(), Verdict::Blocked);
        assert_eq!(report.findings().len(), 2);
    }

    #[test]
    fn verdict_advisory_never_outranks_incomplete() {
        let failed = Report::new(
            None,
            None,
            vec![finding("advisory")],
            vec![required_run(RunStatus::VersionMismatch, None)],
            None,
        );
        assert_eq!(failed.verdict(), Verdict::Incomplete);
        let no_required = Report::new(None, None, vec![finding("advisory")], Vec::new(), None);
        assert_eq!(no_required.verdict(), Verdict::Incomplete);
        let reasoned = Report::new(
            None,
            None,
            vec![finding("advisory"), finding("error")],
            vec![required_run(RunStatus::Completed, Some(0))],
            Some("could not complete".to_string()),
        );
        assert_eq!(reasoned.verdict(), Verdict::Incomplete);
    }

    fn lock_section() -> LockSection {
        LockSection {
            status: "matched".to_string(),
            catalog_expected: Some("expected-digest".to_string()),
            catalog_actual: Some("expected-digest".to_string()),
            ruff_expected: Some("0.11.13".to_string()),
            ruff_observed: None,
        }
    }

    #[test]
    fn legacy_report_has_no_lock_section() {
        let report = Report::new(
            None,
            None,
            Vec::new(),
            vec![required_run(RunStatus::Completed, Some(0))],
            None,
        );
        assert!(report.lock().is_none());
        let json = report.to_json_string().expect("serialize");
        assert!(!json.contains("\"lock\""), "{json}");
    }

    fn gate(status: &str) -> GateResult {
        GateResult {
            id: "lint".to_string(),
            status: status.to_string(),
            exit: Some(1),
            reason_code: "exit_failed".to_string(),
            output_sha256: None,
            output_truncated: false,
            duration_ms: 3,
        }
    }

    #[test]
    fn gate_failure_blocks_and_incomplete_gate_outranks_it_without_hiding_findings() {
        let base = || {
            Report::new(
                None,
                None,
                vec![finding("error")],
                vec![required_run(RunStatus::Completed, Some(0))],
                None,
            )
        };
        let failed = base().with_gates(vec![gate("failed")]);
        assert_eq!(failed.verdict(), Verdict::Blocked);
        assert_eq!(failed.findings().len(), 1);
        let mixed = base().with_gates(vec![gate("failed"), gate("incomplete")]);
        assert_eq!(mixed.verdict(), Verdict::Incomplete);
        assert_eq!(mixed.findings().len(), 1);
        assert_eq!(mixed.gates().expect("gates present").len(), 2);
        let merged = mixed.merge_parts(Vec::new(), Vec::new(), &[]);
        assert_eq!(merged.verdict(), Verdict::Incomplete);
        assert_eq!(merged.gates().expect("gates survive merge").len(), 2);
        let legacy = base();
        assert!(legacy.gates().is_none());
        assert!(
            !legacy
                .to_json_string()
                .expect("serialize")
                .contains("\"gates\"")
        );
    }

    #[test]
    fn lock_section_serializes_and_survives_merge_parts() {
        let report = Report::new(
            None,
            None,
            Vec::new(),
            vec![required_run(RunStatus::Completed, Some(0))],
            None,
        )
        .with_lock(lock_section());
        let merged = report.merge_parts(Vec::new(), Vec::new(), &[]);
        let lock = merged.lock().expect("lock survives merge");
        assert_eq!(lock.status, "matched");
        assert_eq!(lock.catalog_expected.as_deref(), Some("expected-digest"));
        assert_eq!(lock.ruff_expected.as_deref(), Some("0.11.13"));
        assert_eq!(lock.ruff_observed, None);
        let json = merged.to_json_string().expect("serialize");
        assert!(json.contains("\"lock\""), "{json}");
        assert!(json.contains("\"catalog_expected\""), "{json}");
        assert!(json.contains("\"ruff_expected\""), "{json}");
        assert!(!json.contains("ruff_observed"), "{json}");
    }
}
