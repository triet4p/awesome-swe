use std::collections::BTreeMap;

use swe_context::scope_diff::ScopeStatus;

use crate::preview::authority::AuthorityResolution;
use crate::preview::selection::{PredicateSignal, SelectionFacts};

macro_rules! identity_type {
    ($name:ident) => {
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub String);

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_string())
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }
    };
}

identity_type!(RepositoryId);
identity_type!(WorktreeId);
identity_type!(ViewId);
identity_type!(RevisionId);
identity_type!(ScopeRefId);
identity_type!(WorkId);
identity_type!(AttemptId);

/// Origin claimed by the caller for one context identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextSource {
    GitMetadata,
    GitWorktree,
    PreviewAuthority,
    Caller,
}

/// A context value and its provenance are kept together rather than
/// inferring a source from the value's spelling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provenanced<T> {
    pub value: T,
    pub source: ContextSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeSetSource {
    GitTreeDiff,
    CallerVerified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeHintSource {
    DirtyWorktree,
    Observer,
    Caller,
}

/// A complete set can only be used when its base/head/view match the
/// authority and selection provenance. Hints remain explicit and never
/// become a complete changed set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangedSetEvidence {
    Missing,
    Complete {
        paths: Vec<String>,
        path_statuses: BTreeMap<String, ScopeStatus>,
        source: ChangeSetSource,
        base: RevisionId,
        head: RevisionId,
        view: Option<ViewId>,
    },
    Hint {
        paths: Vec<String>,
        source: ChangeHintSource,
        view: Option<ViewId>,
    },
}

/// Distinct identities for repository, worktree, view, base, head, and
/// scope reference. None of these fields is interchangeable with another.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitContext {
    pub repository: Option<Provenanced<RepositoryId>>,
    pub worktree: Option<Provenanced<WorktreeId>>,
    pub view: Option<Provenanced<ViewId>>,
    pub base: Option<Provenanced<RevisionId>>,
    pub head: Option<Provenanced<RevisionId>>,
    pub scope_ref: Option<Provenanced<ScopeRefId>>,
    pub changed_set: ChangedSetEvidence,
}

impl Default for ChangedSetEvidence {
    fn default() -> Self {
        Self::Missing
    }
}

/// Provenance binding the M2 selection facts to one view and commit pair.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SelectionProvenance {
    pub view: Option<ViewId>,
    pub base: Option<RevisionId>,
    pub head: Option<RevisionId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applicability {
    Applicable,
    NotApplicable,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObligationClass {
    Required,
    Advisory,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum KnowledgeDomain {
    CatalogAuthority,
    CatalogBinding(String),
    BaseRegisteredSchemas,
    ChangedPaths,
    PythonTargets,
    LanguageTargets(Vec<String>),
    PinnedTool,
    PolicyDeclaration,
    ApprovedScope,
    RepositoryWide,
    CallerSupplied(String),
    HeadProposal,
    FloorAxis {
        language: String,
        rule_id: String,
        verifier: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObligationScope {
    Targets(Vec<String>),
    Domain(KnowledgeDomain),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Consumer {
    pub gate: Option<String>,
    pub delegated_to: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Deadline {
    BeforeExecution,
    CallerDefined(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SourceKind {
    BaseAuthority,
    LocalReference,
    LocalProposal,
    HeadProposal,
    ScopeReference,
    CallerSupplied,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObligationSource {
    pub kind: SourceKind,
    pub locator: String,
    pub revision: Option<RevisionId>,
    pub scope_ref: Option<ScopeRefId>,
}

/// Distinct language axis identity for one declared floor obligation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxisIdentity {
    pub language: String,
    pub rule_id: String,
    pub verifier: String,
}

/// One obligation, before any execution. There is deliberately no run,
/// finding, verdict, or completion field in this type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Obligation {
    pub rule_id: Option<String>,
    pub version: Option<u64>,
    pub rule_kind: Option<String>,
    pub axis: Option<AxisIdentity>,
    pub source: ObligationSource,
    pub view: Option<ViewId>,
    pub candidate: Option<RevisionId>,
    pub scope: ObligationScope,
    pub applicability: Applicability,
    pub class: ObligationClass,
    pub consumer: Consumer,
    pub deadline: Deadline,
    pub explanation: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum UnresolvedReason {
    MissingContext,
    IdentityMismatch,
    StaleSelection,
    MissingChangedSet,
    HintIsNotComplete,
    SelectionMismatch,
    AuthorityGap,
    MissingBinding,
    RegisteredTargetsUnavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnresolvedPart {
    pub domain: KnowledgeDomain,
    pub source: Option<ObligationSource>,
    pub reason: UnresolvedReason,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LedgerChangedSet {
    Missing,
    Complete {
        paths: Vec<String>,
        python_targets: Vec<String>,
        path_statuses: BTreeMap<String, ScopeStatus>,
        source: ChangeSetSource,
        base: RevisionId,
        head: RevisionId,
        view: Option<ViewId>,
    },
    HintIgnored {
        paths: Vec<String>,
        source: ChangeHintSource,
        view: Option<ViewId>,
    },
    UntrustedComplete {
        paths: Vec<String>,
        python_targets: Vec<String>,
        path_statuses: BTreeMap<String, ScopeStatus>,
        source: ChangeSetSource,
        base: RevisionId,
        head: RevisionId,
        view: Option<ViewId>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerIdentity {
    pub repository: Option<Provenanced<RepositoryId>>,
    pub worktree: Option<Provenanced<WorktreeId>>,
    pub view: Option<Provenanced<ViewId>>,
    pub base: Option<Provenanced<RevisionId>>,
    pub head: Option<Provenanced<RevisionId>>,
    pub scope_ref: Option<Provenanced<ScopeRefId>>,
    pub work_id: Option<WorkId>,
    pub attempt_id: Option<AttemptId>,
}

/// Predicate signals are copied only as preview contract facts. They do
/// not represent an observed plan run or a consumer result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreviewContractFact {
    pub predicate_signal: PredicateSignal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedgerPhase {
    BeforeExecution,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObligationLedger {
    pub phase: LedgerPhase,
    pub identity: LedgerIdentity,
    pub changed_set: LedgerChangedSet,
    pub obligations: Vec<Obligation>,
    pub unresolved: Vec<UnresolvedPart>,
    pub contract_facts: Vec<PreviewContractFact>,
}

/// An obligation carried forward by the caller. Its original candidate
/// and view stay intact; `due == false` items are not part of this ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallerDueObligation {
    pub due: bool,
    pub rule_id: Option<String>,
    pub version: Option<u64>,
    pub locator: String,
    pub view: Option<ViewId>,
    pub candidate: Option<RevisionId>,
    pub scope: ObligationScope,
    pub applicability: Applicability,
    pub class: ObligationClass,
    pub consumer: Consumer,
    pub deadline: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallerIdentity {
    pub work_id: Option<WorkId>,
    pub attempt_id: Option<AttemptId>,
}

pub struct LedgerRequest<'a> {
    pub authority: &'a AuthorityResolution,
    pub selection: &'a SelectionFacts,
    pub selection_provenance: &'a SelectionProvenance,
    pub git: &'a GitContext,
    pub caller: CallerIdentity,
    pub caller_due: &'a [CallerDueObligation],
}
