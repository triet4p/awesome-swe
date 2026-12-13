//! Plugin manifest (`plugin.toml`): the closed canonical field
//! set a host reads from the base snapshot before any plugin code
//! is considered. Structural problems yield no manifest; semantic
//! problems keep the typed value alongside error diagnostics so
//! callers can report them, but a manifest with errors must never
//! be acted on.

use crate::wire::{PROTOCOL_MAJOR, WireDiagnostic, valid_plugin_name, valid_relative_pattern};
use serde::{Deserialize, Serialize};

/// Plugin manifest (`plugin.toml`), the closed canonical field
/// set. `command` is resolved by the host from the base snapshot;
/// `applies` selects which changed paths the host offers the
/// plugin; `rules` lists the rule records it ships.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginManifest {
    /// Plugin name; the middle segment of every namespaced rule.
    pub name: String,
    /// Plugin release version, free-form dotted text.
    pub version: String,
    /// Protocol major; the host accepts exactly the current one.
    pub protocol: u32,
    /// Interpreter and entrypoint argv, resolved from the base.
    pub command: Vec<String>,
    /// Rule record paths shipped by the plugin, relative to the
    /// plugin directory.
    pub rules: Vec<String>,
    /// Changed-path patterns offered to this plugin.
    pub applies: Vec<String>,
    /// Per-run wall-clock budget in milliseconds; must be > 0.
    pub timeout_ms: u64,
}

/// A parsed manifest: the typed value when the document was
/// structurally readable, plus every diagnostic found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedManifest {
    pub manifest: Option<PluginManifest>,
    pub diagnostics: Vec<WireDiagnostic>,
}

impl ParsedManifest {
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(WireDiagnostic::is_error)
    }
}

const MANIFEST_KEYS: &[&str] = &[
    "name",
    "version",
    "protocol",
    "command",
    "rules",
    "applies",
    "timeout_ms",
];

/// Parse and validate one `plugin.toml` document. Never panics.
pub fn parse_manifest(text: &str) -> ParsedManifest {
    let manifest: PluginManifest = match toml::from_str(text) {
        Ok(manifest) => manifest,
        Err(err) => {
            return ParsedManifest {
                manifest: None,
                diagnostics: vec![WireDiagnostic::error(
                    "manifest-invalid",
                    None,
                    err.to_string(),
                )],
            };
        }
    };
    let mut diagnostics = Vec::new();
    if let Ok(toml::Value::Table(table)) = toml::from_str::<toml::Value>(text) {
        for key in table.keys() {
            if !MANIFEST_KEYS.contains(&key.as_str()) {
                diagnostics.push(WireDiagnostic::error(
                    "manifest-unknown-field",
                    Some(key.clone()),
                    format!("unknown manifest field `{key}`"),
                ));
            }
        }
    }
    diagnostics.extend(validate_manifest(&manifest));
    ParsedManifest {
        manifest: Some(manifest),
        diagnostics,
    }
}

/// Cross-field validation of a structurally readable manifest:
/// supported protocol, name shape, non-empty command and applies,
/// sane timeout, and well-formed relative rule/applies paths.
pub fn validate_manifest(manifest: &PluginManifest) -> Vec<WireDiagnostic> {
    let mut diagnostics = Vec::new();
    if manifest.protocol != PROTOCOL_MAJOR {
        diagnostics.push(WireDiagnostic::error(
            "plugin-protocol-unsupported",
            Some("protocol".to_string()),
            format!(
                "unsupported protocol major {}; host supports {}",
                manifest.protocol, PROTOCOL_MAJOR
            ),
        ));
    }
    if !valid_plugin_name(&manifest.name) {
        diagnostics.push(WireDiagnostic::error(
            "manifest-name-invalid",
            Some("name".to_string()),
            format!("invalid plugin name `{}`", manifest.name),
        ));
    }
    if !valid_version(&manifest.version) {
        diagnostics.push(WireDiagnostic::error(
            "manifest-version-invalid",
            Some("version".to_string()),
            format!("invalid plugin version `{}`", manifest.version),
        ));
    }
    if manifest.command.is_empty() || manifest.command.iter().any(|arg| arg.trim().is_empty()) {
        diagnostics.push(WireDiagnostic::error(
            "manifest-command-invalid",
            Some("command".to_string()),
            "command must be a non-empty argv of non-empty strings",
        ));
    }
    let mut seen_rules = Vec::new();
    for rule in &manifest.rules {
        if !valid_relative_pattern(rule) || seen_rules.contains(rule) {
            diagnostics.push(WireDiagnostic::error(
                "manifest-rules-invalid",
                Some("rules".to_string()),
                format!("invalid or duplicate rule path `{rule}`"),
            ));
        }
        seen_rules.push(rule.clone());
    }
    if manifest.applies.is_empty()
        || manifest
            .applies
            .iter()
            .any(|pattern| !valid_relative_pattern(pattern))
    {
        diagnostics.push(WireDiagnostic::error(
            "manifest-applies-invalid",
            Some("applies".to_string()),
            "applies must declare at least one relative path pattern",
        ));
    }
    if manifest.timeout_ms == 0 {
        diagnostics.push(WireDiagnostic::error(
            "manifest-timeout-invalid",
            Some("timeout_ms".to_string()),
            "timeout_ms must be greater than zero",
        ));
    }
    diagnostics
}

fn valid_version(version: &str) -> bool {
    !version.is_empty()
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
        && !version.starts_with(['.', '-', '+'])
        && !version.ends_with(['.', '-', '+'])
}
