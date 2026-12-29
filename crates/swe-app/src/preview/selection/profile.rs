//! Discovery-derived profile suggestion and minimal local config state.
//!
//! The suggestion is computed from read-only discovery facts at the
//! caller seam and fed to [`swe_policy::profile::resolve`] with caller-
//! supplied `.swe/config.toml` text. The suggested profile, the existing
//! default already in use, and a declared profile stay distinct; a
//! misdeclared config is an explicit invalid state with a sanitized
//! diagnostic, never a fake omission or an automation grant.

use std::fs;
use std::path::Path;

use serde::Serialize;
use swe_policy::profile::{
    ConfigDiagnostic, ConfigErrorKind, ConfigResolution, ConfigSource, Profile,
    ProfileResolutionInput, ProfileSuggestion,
};

use super::{FactGrounding, SelectionFacts};

const CONFIG_PATH: &str = ".swe/config.toml";
const READ_FAILURE_ACTION: &str =
    "replace `.swe/config.toml` with valid UTF-8 TOML matching the minimal profile shape";

/// State of the local minimal profile config.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileState {
    /// No declared profile; intent falls back to the discovery suggestion.
    Suggested,
    /// A valid `profile` value was declared in local config.
    Declared,
    /// Local config was present but misdeclared or unreadable.
    Invalid,
}

impl ProfileState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Suggested => "suggested",
            Self::Declared => "declared",
            Self::Invalid => "invalid",
        }
    }
}

/// Filtered profile surface for one preview explanation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProfileView {
    pub suggested_profile: String,
    pub suggested_profile_reason: String,
    pub default_profile_in_use: String,
    pub profile_state: ProfileState,
    pub profile_declared: Option<String>,
    pub profile_diagnostic: Option<String>,
    /// Sanitized diagnostics also surfaced in `undetermined` for recovery.
    #[serde(skip)]
    pub diagnostics: Vec<String>,
}

/// Derive a conservative profile suggestion from discovery facts only.
/// A missing catalog authority or unresolved base/head facts never
/// upgrade the suggestion; multi-package/multi-language discovery with
/// an effective catalog suggests a broader preflight profile.
pub fn suggest(facts: &SelectionFacts) -> ProfileSuggestion {
    let packages = facts.mixed_packages.len();
    let languages = facts.declared_languages.len();
    let grounded = facts.grounding == FactGrounding::RealEmpty;
    let package_phrase = if facts.mixed_inventory_unavailable {
        "detected package count unavailable".to_string()
    } else {
        format!("{packages} detected package(s)")
    };
    let (profile, reason) = if !facts.catalog_effective
        || !grounded
        || facts.mixed_inventory_unavailable
    {
        (
            Profile::Lightweight,
            format!(
                "no effective catalog authority or resolved base/head facts ({package_phrase}); lightweight profile suggested for read-only discovery"
            ),
        )
    } else if languages >= 2 || packages > 2 {
        (
            Profile::Strict,
            format!(
                "{packages} detected package(s) across {languages} declared language(s) with an effective catalog; strict profile suggested for broader preflight and early gap reporting"
            ),
        )
    } else {
        (
            Profile::Balanced,
            format!(
                "effective catalog authority with {packages} detected package(s) and {languages} declared language(s); balanced profile suggested"
            ),
        )
    };
    ProfileSuggestion { profile, reason }
}

/// Resolve the local config state against the discovery suggestion.
/// Reads only `.swe/config.toml` under `root`; head proposals stay in
/// `profile_proposals` and never become effective local intent.
pub fn resolve(root: &Path, facts: &SelectionFacts) -> ProfileView {
    let suggestion = suggest(facts);
    let (local_config, read_error) = read_local_config(root);
    let mut resolved = swe_policy::profile::resolve(ProfileResolutionInput {
        suggestion,
        local_config: local_config.as_deref(),
        head_proposal: None,
        required_obligations: Vec::new(),
    });
    if let Some(diagnostic) = read_error {
        resolved.local.resolution = ConfigResolution::Invalid(diagnostic);
        resolved.effective_intent = None;
    }

    let (profile_state, profile_declared) = match &resolved.local.resolution {
        ConfigResolution::Declared(declared) => match declared.profile {
            Some(profile) => (ProfileState::Declared, Some(profile.to_string())),
            None => (ProfileState::Suggested, None),
        },
        ConfigResolution::Missing(_) => (ProfileState::Suggested, None),
        ConfigResolution::Invalid(_) => (ProfileState::Invalid, None),
    };
    let mut suggested_profile_reason = resolved.suggestion.reason.clone();
    if let ConfigResolution::Missing(reason) = &resolved.local.resolution {
        suggested_profile_reason.push_str("; ");
        suggested_profile_reason.push_str(&reason.to_string());
    }
    let diagnostics: Vec<String> = resolved
        .local_invalid()
        .map(|diagnostic| diagnostic.to_string())
        .into_iter()
        .collect();

    ProfileView {
        suggested_profile: resolved.suggestion.profile.to_string(),
        suggested_profile_reason,
        default_profile_in_use: resolved.default_in_use.to_string(),
        profile_state,
        profile_declared,
        profile_diagnostic: diagnostics.first().cloned(),
        diagnostics,
    }
}

fn read_local_config(root: &Path) -> (Option<String>, Option<ConfigDiagnostic>) {
    let bytes = match fs::read(root.join(CONFIG_PATH)) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return (None, None),
        Err(_) => {
            return (
                None,
                Some(ConfigDiagnostic {
                    source: ConfigSource::LOCAL,
                    kind: ConfigErrorKind::MalformedToml,
                    key: String::new(),
                    expected: "UTF-8 TOML text",
                    observed: "unreadable file",
                    action: READ_FAILURE_ACTION,
                }),
            );
        }
    };
    match String::from_utf8(bytes) {
        Ok(text) => (Some(text), None),
        Err(_) => (
            None,
            Some(ConfigDiagnostic {
                source: ConfigSource::LOCAL,
                kind: ConfigErrorKind::MalformedToml,
                key: String::new(),
                expected: "UTF-8 TOML text",
                observed: "non-UTF-8 bytes",
                action: READ_FAILURE_ACTION,
            }),
        ),
    }
}
