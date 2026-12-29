//! Pure preview profile and minimal local-config intent resolution.
//!
//! The resolver separates three values that must not be conflated: the
//! profile already in use as the existing default, the discovery-derived
//! suggestion together with its reason, and values declared in the minimal
//! `.swe/config.toml` shape:
//!
//! ```toml
//! profile = "balanced"
//!
//! [automation]
//! agent = true
//! git = true
//!
//! [quality]
//! architecture = "strict"
//! testing = "balanced"
//! documentation = "advisory"
//! ```
//!
//! This module reads no files and never interprets `.swe/policy.toml`;
//! floor parsers remain the only readers of policy v1. `[automation]` and
//! `[quality]` carry intent only: they never install hooks or extensions,
//! never grant execution authority, and never relax required obligations.
//! A missing file or key falls back to the suggestion with an explicit
//! reason, while a typo, duplicate key, wrong type, or malformed TOML is
//! an explicit invalid result — never a fake omission. A `.swe/config.toml`
//! proposed at H is resolved separately as a future proposal and never
//! becomes effective local intent or authority.

use std::fmt;

mod config;
#[cfg(test)]
mod tests;

use config::parse_config;

/// Preview profile level accepted by the minimal config shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Profile {
    Lightweight,
    Balanced,
    Strict,
}

impl Profile {
    /// Profile already in use before any v2 local config exists.
    pub const DEFAULT_IN_USE: Self = Self::Balanced;

    /// Conservative automation defaults: no integration is enabled by intent alone.
    pub const fn default_automation_values(self) -> AutomationValues {
        AutomationValues {
            agent: false,
            git: false,
        }
    }

    /// Profile-derived quality defaults for absent `[quality]` keys.
    pub const fn default_quality_values(self) -> QualityValues {
        match self {
            Self::Lightweight => QualityValues {
                architecture: QualityLevel::Advisory,
                testing: QualityLevel::Advisory,
                documentation: QualityLevel::Advisory,
            },
            Self::Balanced => QualityValues {
                architecture: QualityLevel::Balanced,
                testing: QualityLevel::Balanced,
                documentation: QualityLevel::Advisory,
            },
            Self::Strict => QualityValues {
                architecture: QualityLevel::Strict,
                testing: QualityLevel::Strict,
                documentation: QualityLevel::Balanced,
            },
        }
    }

    fn from_token(token: &str) -> Option<Self> {
        match token {
            "lightweight" => Some(Self::Lightweight),
            "balanced" => Some(Self::Balanced),
            "strict" => Some(Self::Strict),
            _ => None,
        }
    }
}

impl fmt::Display for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let token = match self {
            Self::Lightweight => "lightweight",
            Self::Balanced => "balanced",
            Self::Strict => "strict",
        };
        f.write_str(token)
    }
}

/// Advisory quality level for one topic; intent only, never a required floor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum QualityLevel {
    Advisory,
    Balanced,
    Strict,
}

impl QualityLevel {
    fn from_token(token: &str) -> Option<Self> {
        match token {
            "advisory" => Some(Self::Advisory),
            "balanced" => Some(Self::Balanced),
            "strict" => Some(Self::Strict),
            _ => None,
        }
    }
}

impl fmt::Display for QualityLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let token = match self {
            Self::Advisory => "advisory",
            Self::Balanced => "balanced",
            Self::Strict => "strict",
        };
        f.write_str(token)
    }
}

/// Discovery-derived profile proposal with the reason it was suggested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileSuggestion {
    pub profile: Profile,
    pub reason: String,
}

/// Distinct origins of `.swe/config.toml` text supplied to the resolver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigOrigin {
    /// Local configuration already in use; the only source of effective preview intent.
    Local,
    /// Configuration proposed at H; a future proposal, never effective for judging H.
    HeadProposal,
}

/// Repo-relative locator and origin of one config document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigSource {
    pub origin: ConfigOrigin,
    pub locator: &'static str,
}

impl ConfigSource {
    pub const LOCAL: Self = Self {
        origin: ConfigOrigin::Local,
        locator: ".swe/config.toml",
    };
    pub const HEAD_PROPOSAL: Self = Self {
        origin: ConfigOrigin::HeadProposal,
        locator: ".swe/config.toml",
    };
}

impl fmt::Display for ConfigSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.origin {
            ConfigOrigin::Local => write!(f, "local `{}`", self.locator),
            ConfigOrigin::HeadProposal => write!(f, "proposal at H `{}`", self.locator),
        }
    }
}

/// Provenance of one resolved intent value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntentSource {
    /// Declared under the given dotted key.
    Declared(&'static str),
    /// Not declared; derived from the active suggestion, with its reason.
    Suggested(String),
}

/// One intent value paired with its provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntentValue<T> {
    pub value: T,
    pub source: IntentSource,
}

/// Default automation values derived from a profile, before provenance is attached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutomationValues {
    pub agent: bool,
    pub git: bool,
}

/// Default quality values derived from a profile, before provenance is attached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QualityValues {
    pub architecture: QualityLevel,
    pub testing: QualityLevel,
    pub documentation: QualityLevel,
}

/// `[automation]` intent; never installs hooks or grants execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationIntent {
    pub agent: IntentValue<bool>,
    pub git: IntentValue<bool>,
}

/// `[quality]` intent; never promotes advice into a required obligation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualityIntent {
    pub architecture: IntentValue<QualityLevel>,
    pub testing: IntentValue<QualityLevel>,
    pub documentation: IntentValue<QualityLevel>,
}

/// Complete preview intent resolved from one config source and the suggestion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewIntent {
    pub profile: IntentValue<Profile>,
    pub automation: AutomationIntent,
    pub quality: QualityIntent,
}

/// Why a valid but incomplete config source used the suggestion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingReason {
    FileMissing,
    ProfileKeyMissing,
    AutomationSectionMissing,
    AutomationKeyMissing(&'static str),
    QualitySectionMissing,
    QualityKeyMissing(&'static str),
}

impl fmt::Display for MissingReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FileMissing => write!(f, "`.swe/config.toml` is absent"),
            Self::ProfileKeyMissing => write!(f, "`profile` key is absent"),
            Self::AutomationSectionMissing => write!(f, "`[automation]` section is absent"),
            Self::AutomationKeyMissing(key) => write!(f, "`automation.{key}` key is absent"),
            Self::QualitySectionMissing => write!(f, "`[quality]` section is absent"),
            Self::QualityKeyMissing(key) => write!(f, "`quality.{key}` key is absent"),
        }
    }
}

/// Class of an explicit config error; never downgraded to "omitted".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigErrorKind {
    /// A key or section name outside the minimal shape (typically a typo).
    UnknownKey,
    /// The same key was declared more than once.
    DuplicateKey,
    /// A value of a type other than the one required by the minimal shape.
    WrongType,
    /// A string outside the accepted profile/quality vocabulary.
    UnknownValue,
    /// TOML syntax error; raw text is never repeated.
    MalformedToml,
}

/// Sanitized diagnostic for one misdeclared config source.
///
/// Emits only the locator, dotted key, expected shape, sanitized observed
/// type/kind, and next action. Raw TOML lines and arbitrary user values
/// are never carried into preview output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigDiagnostic {
    pub source: ConfigSource,
    pub kind: ConfigErrorKind,
    pub key: String,
    pub expected: &'static str,
    pub observed: &'static str,
    pub action: &'static str,
}

impl fmt::Display for ConfigDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let key = if self.key.is_empty() {
            String::new()
        } else {
            format!(" at `{}`", self.key)
        };
        write!(
            f,
            "invalid {}{}: {:?} (expected {}, observed {}); {}",
            self.source, key, self.kind, self.expected, self.observed, self.action
        )
    }
}

impl std::error::Error for ConfigDiagnostic {}

/// Values declared under the minimal config shape; every field is optional.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeclaredConfig {
    pub profile: Option<Profile>,
    pub automation: Option<DeclaredAutomation>,
    pub quality: Option<DeclaredQuality>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeclaredAutomation {
    pub agent: Option<bool>,
    pub git: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeclaredQuality {
    pub architecture: Option<QualityLevel>,
    pub testing: Option<QualityLevel>,
    pub documentation: Option<QualityLevel>,
}

/// Outcome of resolving one config source against the minimal shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigResolution {
    /// Minimal shape parsed successfully; absent keys use the suggestion.
    Declared(DeclaredConfig),
    /// File or key absent: suggestion applies with a reason.
    Missing(MissingReason),
    /// Misdeclared config: explicit invalid, never a fake omission.
    Invalid(ConfigDiagnostic),
}

/// One config source paired with its resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceResolution {
    pub source: ConfigSource,
    pub resolution: ConfigResolution,
}

/// Authority impact of a preview intent choice: always none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorityEffect {
    /// Local intent is guidance only; approved required obligations are unchanged.
    NoAuthorityGranted,
}

/// Pure inputs to [`resolve`]. All text and approved obligations are supplied
/// by the caller; the resolver performs no I/O and grants no authority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileResolutionInput<'a> {
    pub suggestion: ProfileSuggestion,
    pub local_config: Option<&'a str>,
    pub head_proposal: Option<&'a str>,
    pub required_obligations: Vec<String>,
}

/// Separated local intent, H proposal, and unchanged required obligations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileResolution {
    /// Existing default profile already in use; never replaced by preview intent.
    pub default_in_use: Profile,
    pub suggestion: ProfileSuggestion,
    /// Local source; the only source of effective preview intent.
    pub local: SourceResolution,
    /// Proposal at H; reported separately and never effective or authoritative.
    pub head_proposal: SourceResolution,
    /// Effective preview intent; `None` when local config is explicitly invalid.
    pub effective_intent: Option<PreviewIntent>,
    /// Descriptive intent of the proposal at H; never effective.
    pub proposal_intent: Option<PreviewIntent>,
    /// Approved required obligations from the caller, returned unmodified.
    pub required_obligations: Vec<String>,
    pub authority: AuthorityEffect,
}

impl ProfileResolution {
    pub fn local_invalid(&self) -> Option<&ConfigDiagnostic> {
        match &self.local.resolution {
            ConfigResolution::Invalid(diagnostic) => Some(diagnostic),
            _ => None,
        }
    }

    pub fn proposal_invalid(&self) -> Option<&ConfigDiagnostic> {
        match &self.head_proposal.resolution {
            ConfigResolution::Invalid(diagnostic) => Some(diagnostic),
            _ => None,
        }
    }
}

/// Resolve preview intent for the local source and, separately, the H proposal.
pub fn resolve(input: ProfileResolutionInput<'_>) -> ProfileResolution {
    let local = SourceResolution {
        source: ConfigSource::LOCAL,
        resolution: parse_config(ConfigSource::LOCAL, input.local_config),
    };
    let head_proposal = SourceResolution {
        source: ConfigSource::HEAD_PROPOSAL,
        resolution: parse_config(ConfigSource::HEAD_PROPOSAL, input.head_proposal),
    };

    let effective_intent = match &local.resolution {
        ConfigResolution::Declared(declared) => Some(build_intent(declared, &input.suggestion)),
        ConfigResolution::Missing(reason) => Some(missing_intent(*reason, &input.suggestion)),
        ConfigResolution::Invalid(_) => None,
    };
    let proposal_intent = match &head_proposal.resolution {
        ConfigResolution::Declared(declared) => Some(build_intent(declared, &input.suggestion)),
        ConfigResolution::Missing(reason) => Some(missing_intent(*reason, &input.suggestion)),
        ConfigResolution::Invalid(_) => None,
    };

    ProfileResolution {
        default_in_use: Profile::DEFAULT_IN_USE,
        suggestion: input.suggestion,
        local,
        head_proposal,
        effective_intent,
        proposal_intent,
        required_obligations: input.required_obligations,
        authority: AuthorityEffect::NoAuthorityGranted,
    }
}

fn suggestion_reason(reason: MissingReason, suggestion: &ProfileSuggestion) -> String {
    format!(
        "{reason}; using suggested `{}` profile: {}",
        suggestion.profile, suggestion.reason
    )
}

fn suggested_value<T>(
    value: T,
    reason: MissingReason,
    suggestion: &ProfileSuggestion,
) -> IntentValue<T> {
    IntentValue {
        value,
        source: IntentSource::Suggested(suggestion_reason(reason, suggestion)),
    }
}

fn missing_intent(reason: MissingReason, suggestion: &ProfileSuggestion) -> PreviewIntent {
    let profile = suggestion.profile;
    let automation = profile.default_automation_values();
    let quality = profile.default_quality_values();
    PreviewIntent {
        profile: suggested_value(profile, reason, suggestion),
        automation: AutomationIntent {
            agent: suggested_value(automation.agent, reason, suggestion),
            git: suggested_value(automation.git, reason, suggestion),
        },
        quality: QualityIntent {
            architecture: suggested_value(quality.architecture, reason, suggestion),
            testing: suggested_value(quality.testing, reason, suggestion),
            documentation: suggested_value(quality.documentation, reason, suggestion),
        },
    }
}

fn build_intent(declared: &DeclaredConfig, suggestion: &ProfileSuggestion) -> PreviewIntent {
    let profile = match declared.profile {
        Some(profile) => IntentValue {
            value: profile,
            source: IntentSource::Declared("profile"),
        },
        None => suggested_value(
            suggestion.profile,
            MissingReason::ProfileKeyMissing,
            suggestion,
        ),
    };
    let active_profile = profile.value;
    let base_automation = active_profile.default_automation_values();
    let base_quality = active_profile.default_quality_values();

    let automation_reason = |reason: MissingReason| {
        format!(
            "{}; derived from profile `{}`",
            suggestion_reason(reason, suggestion),
            active_profile
        )
    };
    let quality_reason = |reason: MissingReason| {
        format!(
            "{}; derived from profile `{}`",
            suggestion_reason(reason, suggestion),
            active_profile
        )
    };

    let agent = declared
        .automation
        .as_ref()
        .and_then(|automation| automation.agent)
        .map(|value| IntentValue {
            value,
            source: IntentSource::Declared("automation.agent"),
        })
        .unwrap_or_else(|| {
            let reason = if declared.automation.is_none() {
                MissingReason::AutomationSectionMissing
            } else {
                MissingReason::AutomationKeyMissing("agent")
            };
            IntentValue {
                value: base_automation.agent,
                source: IntentSource::Suggested(automation_reason(reason)),
            }
        });
    let git = declared
        .automation
        .as_ref()
        .and_then(|automation| automation.git)
        .map(|value| IntentValue {
            value,
            source: IntentSource::Declared("automation.git"),
        })
        .unwrap_or_else(|| {
            let reason = if declared.automation.is_none() {
                MissingReason::AutomationSectionMissing
            } else {
                MissingReason::AutomationKeyMissing("git")
            };
            IntentValue {
                value: base_automation.git,
                source: IntentSource::Suggested(automation_reason(reason)),
            }
        });

    let quality_field = |value: Option<QualityLevel>,
                         declared_section: bool,
                         key: &'static str,
                         fallback: QualityLevel,
                         reason_fn: &dyn Fn(MissingReason) -> String| {
        value
            .map(|value| IntentValue {
                value,
                source: IntentSource::Declared(key),
            })
            .unwrap_or_else(|| {
                let reason = if declared_section {
                    MissingReason::QualityKeyMissing(key.strip_prefix("quality.").unwrap_or(key))
                } else {
                    MissingReason::QualitySectionMissing
                };
                IntentValue {
                    value: fallback,
                    source: IntentSource::Suggested(reason_fn(reason)),
                }
            })
    };
    let declared_quality = declared.quality.as_ref();
    let quality_section = declared_quality.is_some();

    PreviewIntent {
        profile,
        automation: AutomationIntent { agent, git },
        quality: QualityIntent {
            architecture: quality_field(
                declared_quality.and_then(|q| q.architecture),
                quality_section,
                "quality.architecture",
                base_quality.architecture,
                &quality_reason,
            ),
            testing: quality_field(
                declared_quality.and_then(|q| q.testing),
                quality_section,
                "quality.testing",
                base_quality.testing,
                &quality_reason,
            ),
            documentation: quality_field(
                declared_quality.and_then(|q| q.documentation),
                quality_section,
                "quality.documentation",
                base_quality.documentation,
                &quality_reason,
            ),
        },
    }
}
