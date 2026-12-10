//! Span precedence resolution: winners, visible advisories, conflicts.

use std::collections::{BTreeMap, BTreeSet};

use crate::record::{Diagnostic, Precedence};

/// One finding competing on a span, with its rule's precedence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanFinding {
    pub rule_id: String,
    pub span: String,
    pub precedence: Precedence,
}

/// Downgraded findings stay in `advisories` — visible, never hidden.
#[derive(Debug, Clone, Default)]
pub struct SpanResolution {
    pub winners: Vec<SpanFinding>,
    pub advisories: Vec<SpanFinding>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Resolve competing findings span by span (`floor > project >
/// default`): highest tier wins, lower tiers become visible
/// advisories, and two different rules at the top tier on one span
/// are a `precedence-conflict` error with no winner for that span.
pub fn resolve_spans(findings: &[SpanFinding]) -> SpanResolution {
    let mut by_span: BTreeMap<&str, Vec<&SpanFinding>> = BTreeMap::new();
    for f in findings {
        by_span.entry(f.span.as_str()).or_default().push(f);
    }
    let mut resolution = SpanResolution::default();
    for (span, group) in &by_span {
        let top = group.iter().map(|f| f.precedence.rank()).max().unwrap_or(0);
        let top_rules: BTreeSet<&str> = group
            .iter()
            .filter(|f| f.precedence.rank() == top)
            .map(|f| f.rule_id.as_str())
            .collect();
        let conflict = top_rules.len() > 1;
        if conflict {
            let mut ids: Vec<&str> = top_rules.iter().copied().collect();
            ids.sort_unstable();
            resolution.diagnostics.push(
                Diagnostic::error(
                    "precedence-conflict",
                    format!(
                        "span {span:?} is claimed at the top precedence tier by multiple rules: {}",
                        ids.join(", ")
                    ),
                )
                .with_path(span.to_string()),
            );
        }
        for f in group {
            if !conflict && f.precedence.rank() == top {
                resolution.winners.push((*f).clone());
            } else {
                resolution.advisories.push((*f).clone());
            }
        }
    }
    resolution
}
