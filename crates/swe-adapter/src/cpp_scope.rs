//! Declared build/project scope resolution for C++ runs.
//!
//! A trusted declaration names the build units of the project and
//! the repo-relative directories each unit owns; the caller also
//! names the requested compile configurations (the T2 config
//! signatures). Neither is read from the compilation database or
//! from candidate files: a truncated or stale database can shrink
//! what is measurable, never what was requested.
//!
//! Ownership of a translation unit is the longest-prefix declared
//! directory. A changed header is consumed by every unit that
//! declares a directory prefixing it — shared headers legitimately
//! have several consumers — and pulls that unit's translation
//! units, changed or not. Ownership that cannot be narrowed (a
//! changed path owned by no unit, a tie between units at the same
//! longest prefix, a build input, an unnormalized path) widens to
//! the whole declared project instead of guessing; a requested
//! unit or configuration with no compile context in the database
//! is `Incomplete`, never a silently smaller scope.
//!
//! Requested and covered stay distinct: `requested` always states
//! the full ask from the declaration, and [`CppScopeResolution::covered_tokens`]
//! credits only units/configurations the caller reports completed
//! inside the affected scope. Direct include edges are a later
//! concern; consumption here is declaration-based and therefore
//! conservative: it over-approximates downstream refinement, it
//! never under-approximates the declared units.

use std::collections::BTreeSet;
use std::path::{Component, Path};

use crate::cpp_compile_db::{CompileContext, CppCompileDatabase};

/// Outcome of one scope resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CppScopeStatus {
    /// The affected scope was narrowed to the units owning or
    /// consuming the changed paths, and every requested
    /// unit/configuration has a compile context.
    Completed,
    /// Ownership could not be narrowed safely; the whole
    /// declared project (under the requested configurations) is
    /// the requested scope, with the narrowing failure in
    /// `reason`.
    ProjectFallback,
    /// The declaration is invalid, no configuration was
    /// requested, or a requested unit/configuration has no
    /// compile context. When the declaration itself was readable,
    /// `requested` still states the full unit/configuration ask.
    Incomplete,
}

impl CppScopeStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::ProjectFallback => "project_fallback",
            Self::Incomplete => "incomplete",
        }
    }
}

/// One declared build unit: a stable id plus the repo-relative
/// directories (POSIX form, segment-boundary prefixes; `""` is
/// the whole project) whose translation units and headers it
/// owns. Several units may declare the same directory; a unit's
/// translation units are the compilation-database sources whose
/// longest-prefix owner set includes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppUnitDeclaration {
    pub id: String,
    pub directories: Vec<String>,
}

/// The trusted declaration scope resolution reads: the project's
/// build units. Built by the recipe/binding that owns the floor
/// declaration, never parsed from candidate files here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppScopeDeclaration {
    pub units: Vec<CppUnitDeclaration>,
}

/// One affected translation unit under one requested
/// configuration: a repo-relative source path, the unit that owns
/// it, and the config signature of its compile context.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CppAffectedTu {
    pub source: String,
    pub unit: String,
    pub config_signature: String,
}

/// One unit/configuration pairing the caller reports completed
/// (for example, a finished run over that unit's contexts under
/// that configuration).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CppCompletedScope {
    pub unit: String,
    pub config_signature: String,
}

/// Result of one scope resolution. `requested` is the token form
/// of the full ask — `unit:<id>` per affected unit plus
/// `config:<digest>` per requested configuration, where the digest
/// labels the config signature without embedding paths in it —
/// and is populated on every outcome, including failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppScopeResolution {
    pub status: CppScopeStatus,
    /// Full requested scope tokens. On a declaration-level
    /// `Incomplete` these name the changed paths and requested
    /// configurations instead, since no unit set was established.
    pub requested: Vec<String>,
    /// Affected unit ids, sorted. Empty only when the affected
    /// set could not be established.
    pub affected_units: Vec<String>,
    /// Owner/consumer units the changed paths seeded, before any
    /// widening. Empty when the fallback fired.
    pub seed_units: Vec<String>,
    /// Requested configurations, as signatures, sorted.
    pub configs: Vec<String>,
    /// Affected translation units under the requested
    /// configurations, in database facts. Empty on `Incomplete`.
    pub affected_tus: Vec<CppAffectedTu>,
    /// Why the scope fell back or is incomplete; `None` on a
    /// narrowed `Completed` resolution.
    pub reason: Option<String>,
}

impl CppScopeResolution {
    pub fn is_completed(&self) -> bool {
        self.status == CppScopeStatus::Completed
    }

    /// Tokens for the unit/configuration pairs the caller reports
    /// completed, intersected with the affected scope. A `unit:`
    /// token is credited only when the unit completed under every
    /// requested configuration; a `config:` token only when every
    /// affected unit completed under it, so a partial run never
    /// reads as the requested scope covered and a unit outside
    /// the affected scope never earns credit. `Incomplete`
    /// resolutions credit nothing.
    pub fn covered_tokens(&self, completed: &[CppCompletedScope]) -> Vec<String> {
        if self.status == CppScopeStatus::Incomplete {
            return Vec::new();
        }
        let done: BTreeSet<(&str, &str)> = completed
            .iter()
            .map(|entry| (entry.unit.as_str(), entry.config_signature.as_str()))
            .collect();
        let mut tokens: Vec<String> = self
            .affected_units
            .iter()
            .filter(|unit| {
                self.configs
                    .iter()
                    .all(|config| done.contains(&(unit.as_str(), config.as_str())))
            })
            .map(|unit| format!("unit:{unit}"))
            .collect();
        if !self.affected_units.is_empty() {
            tokens.extend(
                self.configs
                    .iter()
                    .filter(|config| {
                        self.affected_units
                            .iter()
                            .all(|unit| done.contains(&(unit.as_str(), config.as_str())))
                    })
                    .map(|config| config_token(config)),
            );
        }
        tokens
    }
}

impl CppScopeDeclaration {
    /// Resolve the affected scope for `changed_paths` (repo-
    /// relative, POSIX form) under exactly `requested_configs`
    /// against a validated compilation database.
    pub fn resolve(
        &self,
        database: &CppCompileDatabase,
        changed_paths: &[String],
        requested_configs: &[String],
    ) -> CppScopeResolution {
        self.resolve_with_contexts(
            database.source_root(),
            database.entries(),
            changed_paths,
            requested_configs,
        )
    }

    /// [`Self::resolve`] over bare compile contexts, for callers
    /// that already hold the validated facts.
    pub(crate) fn resolve_with_contexts(
        &self,
        source_root: &Path,
        contexts: &[CompileContext],
        changed_paths: &[String],
        requested_configs: &[String],
    ) -> CppScopeResolution {
        let configs: Vec<String> = requested_configs
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if let Some(reason) = validate_declaration(&self.units) {
            return declaration_incomplete(changed_paths, &configs, reason);
        }
        if configs.is_empty() {
            return declaration_incomplete(
                changed_paths,
                &configs,
                "no requested compile configuration is declared; \
                 configurations are never inferred from database entries"
                    .to_string(),
            );
        }
        let config_set: BTreeSet<&str> = configs.iter().map(String::as_str).collect();
        let changed: BTreeSet<String> = changed_paths.iter().cloned().collect();

        let mut seeds: BTreeSet<String> = BTreeSet::new();
        let mut reasons: Vec<String> = Vec::new();
        let mut note = |reason: String| {
            if !reasons.contains(&reason) {
                reasons.push(reason);
            }
        };
        for path in &changed {
            if !is_changed_path(path) {
                note(format!(
                    "changed path '{path}' is not a normalized \
                              repo-relative path"
                ));
                continue;
            }
            if is_build_input(path) {
                note(format!(
                    "build input '{path}' changed; unit membership and \
                     compile contexts may change"
                ));
                continue;
            }
            if is_header_path(path) {
                let consumers = consuming_units(path, &self.units);
                if consumers.is_empty() {
                    note(format!(
                        "changed header '{path}' is not declared by any unit"
                    ));
                } else {
                    seeds.extend(consumers);
                }
                continue;
            }
            let owners = owner_units(path, &self.units);
            if owners.is_empty() {
                note(format!(
                    "changed path '{path}' is not owned by any declared unit"
                ));
            } else if owners.len() > 1 {
                note(format!(
                    "ownership of '{path}' is ambiguous between units {}",
                    owners.join(", ")
                ));
            } else {
                seeds.insert(owners.into_iter().next().expect("one owner"));
            }
        }

        let unit_tokens = |units: &BTreeSet<String>| -> Vec<String> {
            let mut tokens: Vec<String> = units.iter().map(|unit| format!("unit:{unit}")).collect();
            tokens.extend(configs.iter().map(|config| config_token(config)));
            tokens
        };

        if !reasons.is_empty() {
            let all: BTreeSet<String> = self.units.iter().map(|unit| unit.id.clone()).collect();
            let affected_tus = enumerate_tus(&all, source_root, contexts, &config_set, &self.units);
            return CppScopeResolution {
                status: CppScopeStatus::ProjectFallback,
                requested: unit_tokens(&all),
                affected_units: all.into_iter().collect(),
                seed_units: Vec::new(),
                configs,
                affected_tus,
                reason: Some(reasons.join("; ")),
            };
        }

        let affected_tus = enumerate_tus(&seeds, source_root, contexts, &config_set, &self.units);
        let mut gaps: Vec<String> = Vec::new();
        let context_present = |tu: &str, config: &str| {
            contexts.iter().any(|ctx| {
                ctx.config_signature == config
                    && repo_relative(source_root, &ctx.source_file).as_deref() == Some(tu)
            })
        };
        for path in &changed {
            if is_changed_path(path) && is_source_path(path) {
                for config in &configs {
                    if !context_present(path, config) {
                        gaps.push(format!(
                            "changed translation unit '{path}' has no compile \
                             context for requested configuration {}",
                            config_token(config)
                        ));
                    }
                }
            }
        }
        for unit in &seeds {
            for config in &configs {
                let covered = affected_tus
                    .iter()
                    .any(|tu| &tu.unit == unit && &tu.config_signature == config);
                if !covered {
                    gaps.push(format!(
                        "unit '{unit}' has no translation unit with a compile \
                         context for requested configuration {}",
                        config_token(config)
                    ));
                }
            }
        }
        let requested = unit_tokens(&seeds);
        let seed_units: Vec<String> = seeds.iter().cloned().collect();
        if !gaps.is_empty() {
            return CppScopeResolution {
                status: CppScopeStatus::Incomplete,
                requested,
                affected_units: seed_units.clone(),
                seed_units,
                configs,
                affected_tus: Vec::new(),
                reason: Some(gaps.join("; ")),
            };
        }
        CppScopeResolution {
            status: CppScopeStatus::Completed,
            requested,
            affected_units: seed_units.clone(),
            seed_units,
            configs,
            affected_tus,
            reason: None,
        }
    }
}

fn declaration_incomplete(
    changed_paths: &[String],
    configs: &[String],
    reason: String,
) -> CppScopeResolution {
    let mut requested: Vec<String> = changed_paths
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|path| format!("path:{path}"))
        .collect();
    requested.extend(configs.iter().map(|config| config_token(config)));
    CppScopeResolution {
        status: CppScopeStatus::Incomplete,
        requested,
        affected_units: Vec::new(),
        seed_units: Vec::new(),
        configs: configs.to_vec(),
        affected_tus: Vec::new(),
        reason: Some(reason),
    }
}

fn validate_declaration(units: &[CppUnitDeclaration]) -> Option<String> {
    if units.is_empty() {
        return Some("declaration declares no build units".to_string());
    }
    let mut ids: BTreeSet<&str> = BTreeSet::new();
    for unit in units {
        if unit.id.is_empty()
            || unit
                .id
                .chars()
                .any(|ch| ch.is_whitespace() || matches!(ch, ':' | '/' | '\\') || ch.is_control())
        {
            return Some(format!("invalid build unit id {:?}", unit.id));
        }
        if !ids.insert(unit.id.as_str()) {
            return Some(format!("duplicate build unit id {:?}", unit.id));
        }
        if unit.directories.is_empty() {
            return Some(format!("build unit {:?} declares no directories", unit.id));
        }
        for dir in &unit.directories {
            if !is_declared_dir(dir) {
                return Some(format!(
                    "build unit {:?} declares invalid directory {dir:?}",
                    unit.id
                ));
            }
        }
    }
    None
}

/// `""` (the whole project) or a normalized repo-relative POSIX
/// directory prefix.
fn is_declared_dir(dir: &str) -> bool {
    dir.is_empty() || is_changed_path(dir)
}

fn is_changed_path(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('/')
        && !value.contains('\\')
        && value
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

fn extension_of(path: &str) -> Option<String> {
    let base = path.rsplit('/').next()?;
    let stem = base.rsplit_once('.')?;
    if stem.0.is_empty() {
        return None;
    }
    Some(stem.1.to_ascii_lowercase())
}

fn is_source_path(path: &str) -> bool {
    extension_of(path).is_some_and(|ext| {
        matches!(
            ext.as_str(),
            "c" | "cc" | "cpp" | "cxx" | "c++" | "i" | "ii" | "s"
        )
    })
}

fn is_header_path(path: &str) -> bool {
    extension_of(path)
        .is_some_and(|ext| matches!(ext.as_str(), "h" | "hh" | "hpp" | "hxx" | "h++" | "inl"))
}

fn is_build_input(path: &str) -> bool {
    let base = path.rsplit('/').next().unwrap_or(path);
    base == "CMakeLists.txt" || extension_of(path).as_deref() == Some("cmake")
}

fn dir_matches(dir: &str, path: &str) -> bool {
    dir.is_empty()
        || path
            .strip_prefix(dir)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Units owning `path`: those declaring a directory at the
/// maximal (longest) matching prefix length. A tie at that length
/// is ambiguous ownership, returned as several ids.
fn owner_units(path: &str, units: &[CppUnitDeclaration]) -> Vec<String> {
    let mut best_len: Option<usize> = None;
    let mut owners: BTreeSet<String> = BTreeSet::new();
    for unit in units {
        let matched = unit
            .directories
            .iter()
            .filter(|dir| dir_matches(dir, path))
            .map(|dir| dir.len())
            .max();
        let Some(len) = matched else { continue };
        match best_len {
            None => {
                best_len = Some(len);
                owners.insert(unit.id.clone());
            }
            Some(current) if len > current => {
                best_len = Some(len);
                owners.clear();
                owners.insert(unit.id.clone());
            }
            Some(current) if len == current => {
                owners.insert(unit.id.clone());
            }
            _ => {}
        }
    }
    owners.into_iter().collect()
}

/// Units consuming a changed header: every unit declaring a
/// directory prefixing it, at any prefix length.
fn consuming_units(path: &str, units: &[CppUnitDeclaration]) -> Vec<String> {
    units
        .iter()
        .filter(|unit| unit.directories.iter().any(|dir| dir_matches(dir, path)))
        .map(|unit| unit.id.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn repo_relative(source_root: &Path, source_file: &Path) -> Option<String> {
    let relative = source_file.strip_prefix(source_root).ok()?;
    let mut segments: Vec<String> = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(part) => segments.push(part.to_string_lossy().into_owned()),
            _ => return None,
        }
    }
    if segments.is_empty() {
        return None;
    }
    Some(segments.join("/"))
}

fn enumerate_tus(
    units: &BTreeSet<String>,
    source_root: &Path,
    contexts: &[CompileContext],
    config_set: &BTreeSet<&str>,
    declaration: &[CppUnitDeclaration],
) -> Vec<CppAffectedTu> {
    let mut tus: BTreeSet<CppAffectedTu> = BTreeSet::new();
    for context in contexts {
        if !config_set.contains(context.config_signature.as_str()) {
            continue;
        }
        let Some(source) = repo_relative(source_root, &context.source_file) else {
            continue;
        };
        for owner in owner_units(&source, declaration) {
            if units.contains(&owner) {
                tus.insert(CppAffectedTu {
                    source: source.clone(),
                    unit: owner,
                    config_signature: context.config_signature.clone(),
                });
            }
        }
    }
    tus.into_iter().collect()
}

/// Short stable label for a config signature: an FNV-1a digest, so
/// tokens never embed the signature's path-bearing text.
fn config_token(signature: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in signature.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("config:{hash:016x}")
}

#[cfg(test)]
#[path = "cpp_scope_tests.rs"]
mod tests;
