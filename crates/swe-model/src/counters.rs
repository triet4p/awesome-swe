//! Per-rule coverage counters and the retirement reducer.
//!
//! One [`RuleCounters`] row per rule, project, and rule version.
//! Stable column meanings for renderers:
//! - `applicable`: evaluation units where the rule applies.
//! - `executed`: of those, units that completed.
//! - `fired`: findings observed before downgrade/suppression.
//! - `suppressed`, `fixed`, `false_pos`, `baseline`: only from
//!   consumer-supplied [`DispositionEvidence`]; with no evidence
//!   they are absent (`None`, omitted from JSON), never fabricated
//!   `0`. Evidenced zero is `Some(0)`.
//!
//! Not-applicable, requested-but-incomplete, and completed-clean
//! are distinct outcomes ([`EvaluationOutcome`]). No Git/CLI use.

use serde::{Deserialize, Serialize};

/// Consecutive applicable, completed, non-firing evaluations that
/// make a rule a retirement candidate. Operational default; a
/// review may change it. Not a performance target.
pub const DEFAULT_RETIREMENT_WINDOW: u64 = 10;

/// Outcome of one evaluation unit for one rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvaluationOutcome {
    /// The rule does not apply to this unit.
    NotApplicable,
    /// Applies, but did not complete (skipped, timed out, ...).
    Incomplete,
    /// Completed; `fired` findings observed pre-downgrade.
    Completed { fired: u64 },
}

/// One evaluation of one rule in one project at one rule version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evaluation {
    pub rule_id: String,
    pub project: String,
    pub rule_version: String,
    pub outcome: EvaluationOutcome,
}

impl Evaluation {
    pub fn new(
        r: impl Into<String>,
        p: impl Into<String>,
        v: impl Into<String>,
        outcome: EvaluationOutcome,
    ) -> Self {
        Self {
            rule_id: r.into(),
            project: p.into(),
            rule_version: v.into(),
            outcome,
        }
    }
    pub fn not_applicable(
        r: impl Into<String>,
        p: impl Into<String>,
        v: impl Into<String>,
    ) -> Self {
        Self::new(r, p, v, EvaluationOutcome::NotApplicable)
    }
    pub fn incomplete(r: impl Into<String>, p: impl Into<String>, v: impl Into<String>) -> Self {
        Self::new(r, p, v, EvaluationOutcome::Incomplete)
    }
    pub fn completed(
        r: impl Into<String>,
        p: impl Into<String>,
        v: impl Into<String>,
        fired: u64,
    ) -> Self {
        Self::new(r, p, v, EvaluationOutcome::Completed { fired })
    }
    fn matches(&self, rule_id: &str, project: &str, rule_version: &str) -> bool {
        self.rule_id == rule_id && self.project == project && self.rule_version == rule_version
    }
}

/// Consumer-supplied disposition evidence; the only source of the
/// four disposition counters on [`RuleCounters`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DispositionEvidence {
    pub suppressed: u64,
    pub fixed: u64,
    pub false_pos: u64,
    pub baseline: u64,
}

/// Counters for one rule/project/version. Core counters always
/// serialize; disposition counters serialize only when evidenced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleCounters {
    pub rule_id: String,
    pub project: String,
    pub rule_version: String,
    pub applicable: u64,
    pub executed: u64,
    pub fired: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suppressed: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub false_pos: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<u64>,
}

impl RuleCounters {
    pub fn new(r: impl Into<String>, p: impl Into<String>, v: impl Into<String>) -> Self {
        Self {
            rule_id: r.into(),
            project: p.into(),
            rule_version: v.into(),
            applicable: 0,
            executed: 0,
            fired: 0,
            suppressed: None,
            fixed: None,
            false_pos: None,
            baseline: None,
        }
    }

    /// Fold one evaluation in; other dimensions are ignored
    /// (`false`) so dimensions are never pooled.
    pub fn record_evaluation(&mut self, e: &Evaluation) -> bool {
        if !e.matches(&self.rule_id, &self.project, &self.rule_version) {
            return false;
        }
        match e.outcome {
            EvaluationOutcome::NotApplicable => {}
            EvaluationOutcome::Incomplete => self.applicable = self.applicable.saturating_add(1),
            EvaluationOutcome::Completed { fired } => {
                self.applicable = self.applicable.saturating_add(1);
                self.executed = self.executed.saturating_add(1);
                self.fired = self.fired.saturating_add(fired);
            }
        }
        true
    }

    /// Add evidenced dispositions; the sole way they become present.
    pub fn apply_dispositions(&mut self, e: &DispositionEvidence) {
        fn add(slot: &mut Option<u64>, n: u64) {
            *slot = Some(slot.unwrap_or(0).saturating_add(n));
        }
        add(&mut self.suppressed, e.suppressed);
        add(&mut self.fixed, e.fixed);
        add(&mut self.false_pos, e.false_pos);
        add(&mut self.baseline, e.baseline);
    }

    pub fn to_json_string(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }
}

/// Aggregate one dimension's evaluations into a row. Dispositions
/// stay absent: evaluations carry no disposition evidence.
pub fn summarize(
    evaluations: &[Evaluation],
    rule_id: &str,
    project: &str,
    rule_version: &str,
) -> RuleCounters {
    let mut c = RuleCounters::new(rule_id, project, rule_version);
    evaluations.iter().for_each(|e| {
        c.record_evaluation(e);
    });
    c
}

/// Trailing run (chronological input) of applicable, completed,
/// non-firing evaluations for one dimension. Any other outcome for
/// that dimension ends the run; other dimensions are ignored.
pub fn consecutive_clean_evaluations(
    evaluations: &[Evaluation],
    rule_id: &str,
    project: &str,
    rule_version: &str,
) -> u64 {
    let mut streak = 0u64;
    for e in evaluations
        .iter()
        .rev()
        .filter(|e| e.matches(rule_id, project, rule_version))
    {
        match e.outcome {
            EvaluationOutcome::Completed { fired: 0 } => streak = streak.saturating_add(1),
            _ => break,
        }
    }
    streak
}

/// Retirement candidate iff the clean streak reaches `window`
/// (zero window, short window, skip, non-applicable, or any fire
/// disqualify). Candidacy invites review; it changes no state.
pub fn is_retirement_candidate(
    evaluations: &[Evaluation],
    rule_id: &str,
    project: &str,
    rule_version: &str,
    window: u64,
) -> bool {
    window > 0
        && consecutive_clean_evaluations(evaluations, rule_id, project, rule_version) >= window
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(rule: &str, project: &str, version: &str, count: u64) -> Vec<Evaluation> {
        (0..count)
            .map(|_| Evaluation::completed(rule, project, version, 0))
            .collect()
    }
    fn candidate(evals: &[Evaluation], p: &str, v: &str) -> bool {
        is_retirement_candidate(evals, "R-1", p, v, DEFAULT_RETIREMENT_WINDOW)
    }

    #[test]
    fn absent_dispositions_stay_absent_and_evidenced_zero_is_zero() {
        let mut c = RuleCounters::new("R-1", "proj", "1");
        assert!(!c.to_json_string().unwrap().contains("suppressed"));
        assert_eq!(c.suppressed, None);
        c.apply_dispositions(&DispositionEvidence {
            suppressed: 0,
            fixed: 0,
            false_pos: 0,
            baseline: 0,
        });
        let json = c.to_json_string().unwrap();
        assert!(json.contains("\"suppressed\": 0"), "{json}");
        assert_eq!(c.baseline, Some(0));
        let zero: RuleCounters = serde_json::from_str(&json).unwrap();
        assert_eq!(zero.false_pos, Some(0));
        let absent: RuleCounters =
            serde_json::from_str(&RuleCounters::new("R-1", "p", "1").to_json_string().unwrap())
                .unwrap();
        assert_eq!(absent.fixed, None);
    }

    #[test]
    fn applicable_executed_and_fired_count_distinct_outcomes() {
        let evals = vec![
            Evaluation::not_applicable("R-1", "proj", "1"),
            Evaluation::incomplete("R-1", "proj", "1"),
            Evaluation::completed("R-1", "proj", "1", 0),
            Evaluation::completed("R-1", "proj", "1", 2),
            Evaluation::completed("R-2", "proj", "1", 5),
        ];
        let c = summarize(&evals, "R-1", "proj", "1");
        assert_eq!((c.applicable, c.executed, c.fired), (3, 2, 2));
        assert_eq!(c.suppressed, None);
    }

    #[test]
    fn retirement_positive_at_default_window() {
        let mut evals = clean("R-1", "proj", "1", DEFAULT_RETIREMENT_WINDOW);
        evals.push(Evaluation::completed("R-2", "proj", "1", 3));
        evals.push(Evaluation::completed("R-1", "other", "1", 0));
        assert!(candidate(&evals, "proj", "1"));
        assert_eq!(
            consecutive_clean_evaluations(&evals, "R-1", "proj", "1"),
            DEFAULT_RETIREMENT_WINDOW
        );
    }

    #[test]
    fn retirement_negative_short_zero_skip_nonapplicable_and_fired() {
        assert!(!candidate(
            &clean("R-1", "proj", "1", DEFAULT_RETIREMENT_WINDOW - 1),
            "proj",
            "1"
        ));
        assert!(!is_retirement_candidate(
            &clean("R-1", "proj", "1", 10),
            "R-1",
            "proj",
            "1",
            0
        ));
        for breaker in [
            Evaluation::incomplete("R-1", "proj", "1"),
            Evaluation::not_applicable("R-1", "proj", "1"),
            Evaluation::completed("R-1", "proj", "1", 1),
        ] {
            let mut evals = clean("R-1", "proj", "1", DEFAULT_RETIREMENT_WINDOW);
            evals.push(breaker);
            assert!(!candidate(&evals, "proj", "1"));
        }
        let never = (0..10)
            .map(|_| Evaluation::not_applicable("R-1", "proj", "1"))
            .collect::<Vec<_>>();
        assert!(!candidate(&never, "proj", "1"));
    }

    #[test]
    fn project_and_version_dimensions_are_not_pooled() {
        let mut evals = clean("R-1", "proj", "1", 6);
        evals.extend(clean("R-1", "proj", "2", 6));
        evals.extend(clean("R-1", "other", "1", 6));
        for (p, v) in [("proj", "1"), ("proj", "2"), ("other", "1")] {
            assert!(!candidate(&evals, p, v), "{p}/{v}");
        }
        assert_eq!(summarize(&evals, "R-1", "proj", "1").applicable, 6);
    }
}
