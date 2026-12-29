//! Strict parsing of the minimal `.swe/config.toml` shape.
//!
//! Only the keys defined by the preview config contract are accepted.
//! Misdeclared keys, duplicate keys, wrong types, unrecognized tokens, and
//! malformed TOML produce sanitized diagnostics; raw TOML text and arbitrary
//! user values never enter the diagnostic.

use super::{
    ConfigDiagnostic, ConfigErrorKind, ConfigResolution, ConfigSource, DeclaredAutomation,
    DeclaredConfig, DeclaredQuality, MissingReason, Profile, QualityLevel,
};

pub(super) fn parse_config(source: ConfigSource, text: Option<&str>) -> ConfigResolution {
    match text {
        None => ConfigResolution::Missing(MissingReason::FileMissing),
        Some(text) => parse_config_text(source, text),
    }
}

fn parse_config_text(source: ConfigSource, text: &str) -> ConfigResolution {
    let value: toml::Value = match toml::from_str(text) {
        Ok(value) => value,
        Err(err) => return ConfigResolution::Invalid(parse_error_diagnostic(source, err)),
    };
    let toml::Value::Table(root) = value else {
        return ConfigResolution::Invalid(ConfigDiagnostic {
            source,
            kind: ConfigErrorKind::MalformedToml,
            key: String::new(),
            expected: "a TOML document",
            observed: "non-document value",
            action: "fix the config syntax before preview",
        });
    };

    // Deterministic key validation order, independent of declaration order.
    let mut entries: Vec<(&str, &toml::Value)> = root
        .iter()
        .map(|(key, value)| (key.as_str(), value))
        .collect();
    entries.sort_by_key(|(key, _)| *key);

    let mut declared = DeclaredConfig::default();
    for (key, value) in entries {
        match key {
            "profile" => {
                let string = match value {
                    toml::Value::String(string) => string.as_str(),
                    other => {
                        return ConfigResolution::Invalid(diagnostic(
                            source,
                            ConfigErrorKind::WrongType,
                            key,
                            "profile: lightweight, balanced, or strict",
                            type_name(other),
                            "declare `profile` as a string",
                        ));
                    }
                };
                let Some(profile) = Profile::from_token(string) else {
                    return ConfigResolution::Invalid(diagnostic(
                        source,
                        ConfigErrorKind::UnknownValue,
                        key,
                        "profile: lightweight, balanced, or strict",
                        "unrecognized profile token",
                        "declare a supported profile token",
                    ));
                };
                declared.profile = Some(profile);
            }
            "automation" => {
                let table = match value {
                    toml::Value::Table(table) => table,
                    other => {
                        return ConfigResolution::Invalid(diagnostic(
                            source,
                            ConfigErrorKind::WrongType,
                            key,
                            "[automation] table with agent and git booleans",
                            type_name(other),
                            "declare `[automation]` as a table",
                        ));
                    }
                };
                let mut automation = DeclaredAutomation::default();
                let mut fields: Vec<(&str, &toml::Value)> =
                    table.iter().map(|(k, v)| (k.as_str(), v)).collect();
                fields.sort_by_key(|(k, _)| *k);
                for (field, field_value) in fields {
                    let dotted = format!("automation.{field}");
                    match field {
                        "agent" | "git" => {
                            let bool_value = match field_value {
                                toml::Value::Boolean(bool_value) => *bool_value,
                                other => {
                                    return ConfigResolution::Invalid(ConfigDiagnostic {
                                        source,
                                        kind: ConfigErrorKind::WrongType,
                                        key: dotted,
                                        expected: "boolean",
                                        observed: type_name(other),
                                        action: "declare the automation intent as a boolean",
                                    });
                                }
                            };
                            if field == "agent" {
                                automation.agent = Some(bool_value);
                            } else {
                                automation.git = Some(bool_value);
                            }
                        }
                        _ => {
                            return ConfigResolution::Invalid(ConfigDiagnostic {
                                source,
                                kind: ConfigErrorKind::UnknownKey,
                                key: dotted,
                                expected: "automation: agent, git",
                                observed: "unknown key",
                                action: "remove or correct the misspelled key",
                            });
                        }
                    }
                }
                declared.automation = Some(automation);
            }
            "quality" => {
                let table = match value {
                    toml::Value::Table(table) => table,
                    other => {
                        return ConfigResolution::Invalid(diagnostic(
                            source,
                            ConfigErrorKind::WrongType,
                            key,
                            "[quality] table with architecture, testing, and documentation",
                            type_name(other),
                            "declare `[quality]` as a table",
                        ));
                    }
                };
                let mut quality = DeclaredQuality::default();
                let mut fields: Vec<(&str, &toml::Value)> =
                    table.iter().map(|(k, v)| (k.as_str(), v)).collect();
                fields.sort_by_key(|(k, _)| *k);
                for (field, field_value) in fields {
                    let dotted = format!("quality.{field}");
                    match field {
                        "architecture" | "testing" | "documentation" => {
                            let string = match field_value {
                                toml::Value::String(string) => string.as_str(),
                                other => {
                                    return ConfigResolution::Invalid(ConfigDiagnostic {
                                        source,
                                        kind: ConfigErrorKind::WrongType,
                                        key: dotted,
                                        expected: "quality: advisory, balanced, or strict",
                                        observed: type_name(other),
                                        action: "declare the quality intent as a string",
                                    });
                                }
                            };
                            let Some(level) = QualityLevel::from_token(string) else {
                                return ConfigResolution::Invalid(ConfigDiagnostic {
                                    source,
                                    kind: ConfigErrorKind::UnknownValue,
                                    key: dotted,
                                    expected: "quality: advisory, balanced, or strict",
                                    observed: "unrecognized quality token",
                                    action: "declare a supported quality token",
                                });
                            };
                            match field {
                                "architecture" => quality.architecture = Some(level),
                                "testing" => quality.testing = Some(level),
                                _ => quality.documentation = Some(level),
                            }
                        }
                        _ => {
                            return ConfigResolution::Invalid(ConfigDiagnostic {
                                source,
                                kind: ConfigErrorKind::UnknownKey,
                                key: dotted,
                                expected: "quality: architecture, testing, documentation",
                                observed: "unknown key",
                                action: "remove or correct the misspelled key",
                            });
                        }
                    }
                }
                declared.quality = Some(quality);
            }
            _ => {
                return ConfigResolution::Invalid(diagnostic(
                    source,
                    ConfigErrorKind::UnknownKey,
                    key,
                    "profile, [automation], [quality]",
                    "unknown key or section",
                    "remove or correct the misspelled key or section",
                ));
            }
        }
    }
    if declared.profile.is_none() && declared.automation.is_none() && declared.quality.is_none() {
        return ConfigResolution::Missing(MissingReason::ProfileKeyMissing);
    }
    ConfigResolution::Declared(declared)
}

fn diagnostic(
    source: ConfigSource,
    kind: ConfigErrorKind,
    key: &str,
    expected: &'static str,
    observed: &'static str,
    action: &'static str,
) -> ConfigDiagnostic {
    ConfigDiagnostic {
        source,
        kind,
        key: key.to_string(),
        expected,
        observed,
        action,
    }
}

/// The parse error message carries no raw TOML line; only the duplicated
/// key name is extracted, and all other syntax errors are reported generically.
fn parse_error_diagnostic(source: ConfigSource, err: toml::de::Error) -> ConfigDiagnostic {
    let message = err.message();
    if let Some(rest) = message.strip_prefix("duplicate key") {
        let key = first_backtick_token(rest).unwrap_or("unknown");
        return ConfigDiagnostic {
            source,
            kind: ConfigErrorKind::DuplicateKey,
            key: key.to_string(),
            expected: "at most one declaration of this key",
            observed: "repeated declaration",
            action: "remove or merge the duplicate key before preview",
        };
    }
    ConfigDiagnostic {
        source,
        kind: ConfigErrorKind::MalformedToml,
        key: String::new(),
        expected: "valid TOML syntax",
        observed: "malformed TOML",
        action: "fix the config syntax before preview",
    }
}

fn first_backtick_token(text: &str) -> Option<&str> {
    let start = text.find('`')? + 1;
    let rest = &text[start..];
    let end = rest.find('`')?;
    Some(&rest[..end])
}

fn type_name(value: &toml::Value) -> &'static str {
    match value {
        toml::Value::String(_) => "string",
        toml::Value::Integer(_) => "integer",
        toml::Value::Float(_) => "float",
        toml::Value::Boolean(_) => "boolean",
        toml::Value::Datetime(_) => "datetime",
        toml::Value::Array(_) => "array",
        toml::Value::Table(_) => "table",
    }
}
