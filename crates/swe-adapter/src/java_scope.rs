//! Maven module/project scope resolution for native Java runs.
//!
//! The declared project is read from the snapshot's own POMs —
//! aggregator `<modules>`, module coordinates/dependencies, and
//! declared profiles — never from directory guesses. A changed
//! repo-relative path is owned by the longest-prefix module
//! directory; affected scope is the owners plus every transitive
//! dependent in the reactor, for exactly the declared profile
//! set (profiles add modules and dependencies). Build-model
//! resolution only: nothing here reads source imports.
//!
//! Ownership that cannot be narrowed safely falls back to the
//! whole declared project with the reason named: an unowned
//! path, a path in an aggregator directory, build output, or a
//! changed aggregator POM. An unreadable model (missing or
//! malformed POM, duplicate coordinate, unresolvable reactor
//! dependency version) is `Incomplete`, never a narrowed guess.
//!
//! Requested and covered stay distinct: `requested` always
//! states the full ask, and [`JavaScopeResolution::covered_tokens`]
//! credits only units the caller reports completed, so a failed
//! unit loses its own credit without shrinking the request.
//! Module identity is the repo-relative directory (`""` for the
//! snapshot root module, displayed as `.` in tokens).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::Path;

use crate::java_classpath::{PomDependency, RawPom, parse_raw_pom};
use crate::java_test::{is_module_path, is_profile_name};

/// Outcome of one scope resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JavaScopeStatus {
    /// The affected scope was narrowed to the owner modules
    /// and their transitive dependents.
    Completed,
    /// Ownership could not be narrowed safely; the whole
    /// declared project (under the declared profiles) is the
    /// requested scope, with the narrowing failure in `reason`.
    ProjectFallback,
    /// The build model itself is unreadable or ambiguous, so
    /// no module set can be claimed. `affected_modules` is
    /// empty and `requested` states the paths/profiles asked
    /// about instead.
    Incomplete,
}

impl JavaScopeStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::ProjectFallback => "project_fallback",
            Self::Incomplete => "incomplete",
        }
    }
}

/// One reactor module: its repo-relative directory (`""` is
/// the snapshot root), its resolved coordinate, and packaging.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaModule {
    pub dir: String,
    pub group: String,
    pub artifact: String,
    pub version: String,
    pub packaging: String,
}

impl JavaModule {
    /// The resolved `groupId:artifactId:version` label.
    pub fn coordinate(&self) -> String {
        format!("{}:{}:{}", self.group, self.artifact, self.version)
    }
}

/// The declared project model read from the snapshot: every
/// reactor module (including profile-only ones, which scope
/// resolution filters by the declared profiles) with its raw
/// POM, its profile activation set, and its effective
/// properties/managed versions merged down the in-snapshot
/// parent chain.
#[derive(Debug, Clone)]
pub struct JavaProjectModel {
    /// Repo-relative project directory (`""` is the snapshot
    /// root).
    pub project: String,
    /// Every loaded module, sorted by directory.
    pub modules: Vec<JavaModule>,
    raw: BTreeMap<String, RawPom>,
    /// Aggregator directory -> (`child`, gating profile) per
    /// `<module>` entry; `None` is an unconditional base entry.
    /// Inclusion is reachability from the project root over
    /// entries whose gate is active, so a base entry inside a
    /// profile-only aggregator does not enter the reactor
    /// while that aggregator is inactive.
    children: BTreeMap<String, Vec<(String, Option<String>)>>,
    effective: BTreeMap<String, Effective>,
    declared_profiles: BTreeSet<String>,
}

#[derive(Debug, Clone)]
struct Effective {
    properties: HashMap<String, String>,
    managed: HashMap<(String, String), String>,
}

/// Result of one scope resolution. `affected_modules` holds
/// repo-relative module directories (`""` is the snapshot root
/// module); `requested` is the token form of the full ask —
/// `module:<dir>` per affected module (`.` for the root) plus
/// `profile:<name>` per declared profile — and is populated on
/// every outcome, including failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaScopeResolution {
    pub status: JavaScopeStatus,
    pub project: String,
    pub profiles: Vec<String>,
    /// Full requested scope tokens. On `Incomplete` these name
    /// the changed paths and profiles instead, since no module
    /// set was established.
    pub requested: Vec<String>,
    /// Affected module directories, sorted. Empty on
    /// `Incomplete`.
    pub affected_modules: Vec<String>,
    /// Owner modules the changed paths seeded, before the
    /// dependent closure. Empty when the fallback fired.
    pub seed_modules: Vec<String>,
    /// Why the scope fell back or is incomplete; `None` on a
    /// narrowed `Completed` resolution.
    pub reason: Option<String>,
}

impl JavaScopeResolution {
    pub fn is_completed(&self) -> bool {
        self.status == JavaScopeStatus::Completed
    }

    /// Tokens for the units the caller reports completed,
    /// intersected with the affected scope: a failed unit
    /// loses its own `module:` credit while `requested` keeps
    /// stating the full ask. Profile tokens are credited only
    /// when every affected module completed, so a partial run
    /// never reads as the declared-profile scope covered.
    /// `Incomplete` resolutions credit nothing. The root
    /// module may be named `""` or `"."`.
    pub fn covered_tokens(&self, completed_modules: &[&str]) -> Vec<String> {
        if self.status == JavaScopeStatus::Incomplete {
            return Vec::new();
        }
        let done: HashSet<&str> = completed_modules
            .iter()
            .map(|m| display_module(m))
            .collect();
        let covered: Vec<String> = self
            .affected_modules
            .iter()
            .filter(|dir| done.contains(display_module(dir)))
            .map(|dir| format!("module:{}", display_module(dir)))
            .collect();
        let mut tokens = covered.clone();
        if !self.affected_modules.is_empty() && covered.len() == self.affected_modules.len() {
            tokens.extend(
                self.profiles
                    .iter()
                    .map(|profile| format!("profile:{profile}")),
            );
        }
        tokens
    }
}

/// Load the declared project model rooted at the POM in
/// `project_dir` (repo-relative; `""` is the snapshot root).
/// Every module entry in every loaded POM — base entries and
/// profile entries alike — is followed recursively. The error
/// is a repo-relative `Incomplete` reason: an invalid project
/// path, a missing or malformed POM, a module entry that is
/// not a relative path inside the snapshot, or a cyclic
/// in-snapshot parent chain.
pub fn load_project_model(
    snapshot_root: &Path,
    project_dir: &str,
) -> Result<JavaProjectModel, String> {
    if !is_module_path(project_dir) {
        return Err(format!("invalid project path '{project_dir}'"));
    }
    let mut raw: BTreeMap<String, RawPom> = BTreeMap::new();
    let mut children: BTreeMap<String, Vec<(String, Option<String>)>> = BTreeMap::new();
    let mut declared_profiles: BTreeSet<String> = BTreeSet::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    let mut seen: BTreeSet<String> = BTreeSet::from([project_dir.to_string()]);
    queue.push_back(project_dir.to_string());
    while let Some(dir) = queue.pop_front() {
        if raw.contains_key(&dir) {
            continue;
        }
        let pom = load_raw_pom(snapshot_root, &dir)?;
        for profile in &pom.profiles {
            declared_profiles.insert(profile.id.clone());
        }
        let mut entries: Vec<(String, Option<String>)> = pom
            .modules
            .iter()
            .map(|entry| (entry.clone(), None))
            .collect();
        for profile in &pom.profiles {
            entries.extend(
                profile
                    .modules
                    .iter()
                    .map(|entry| (entry.clone(), Some(profile.id.clone()))),
            );
        }
        raw.insert(dir.clone(), pom);
        for (entry, profile_id) in entries {
            let child = join_module_dir(&dir, &entry)?;
            children
                .entry(dir.clone())
                .or_default()
                .push((child.clone(), profile_id));
            if seen.insert(child.clone()) {
                queue.push_back(child);
            }
        }
    }
    let mut effective: BTreeMap<String, Effective> = BTreeMap::new();
    let mut cache: HashMap<String, Effective> = HashMap::new();
    for (dir, pom) in &raw {
        let eff = effective_for(snapshot_root, &raw, dir, pom, &mut cache, &mut Vec::new())?;
        effective.insert(dir.clone(), eff);
    }
    let mut modules = Vec::new();
    for (dir, pom) in &raw {
        let eff = &effective[dir];
        let version = interpolate(
            &pom.coordinate.version,
            &eff.properties,
            &pom.coordinate.group,
            &pom.coordinate.artifact,
            None,
        )
        .unwrap_or_else(|| pom.coordinate.version.clone());
        modules.push(JavaModule {
            dir: dir.clone(),
            group: pom.coordinate.group.clone(),
            artifact: pom.coordinate.artifact.clone(),
            version,
            packaging: pom.packaging.clone(),
        });
    }
    Ok(JavaProjectModel {
        project: project_dir.to_string(),
        modules,
        raw,
        children,
        effective,
        declared_profiles,
    })
}

/// Load the declared project at `project_dir` and resolve the
/// affected scope for `changed_paths` under `profiles` in one
/// call. A model that fails to load is an `Incomplete`
/// resolution carrying the load error as its reason.
pub fn resolve_project_scope(
    snapshot_root: &Path,
    project_dir: &str,
    changed_paths: &[String],
    profiles: &[String],
) -> JavaScopeResolution {
    match load_project_model(snapshot_root, project_dir) {
        Ok(model) => model.resolve(changed_paths, profiles),
        Err(reason) => incomplete_resolution(
            project_dir,
            changed_paths,
            &BTreeSet::from_iter(profiles.iter().cloned()),
            reason,
        ),
    }
}

impl JavaProjectModel {
    /// Modules included when exactly `profiles` are active,
    /// sorted by directory (`""` is the snapshot root module).
    /// Inclusion is reachability from the project root: a
    /// module is in the reactor only when an active aggregator
    /// path reaches it — a base `<module>` entry inside a
    /// profile-only aggregator stays out while that aggregator
    /// is inactive, and a module listed both as a base entry
    /// of an active aggregator and under a profile is in.
    pub fn included_modules(&self, profiles: &[&str]) -> Vec<String> {
        let wanted: HashSet<&str> = profiles.iter().copied().collect();
        let mut included: BTreeSet<String> = BTreeSet::new();
        let mut stack = vec![self.project.clone()];
        while let Some(dir) = stack.pop() {
            if !included.insert(dir.clone()) {
                continue;
            }
            if let Some(kids) = self.children.get(&dir) {
                for (child, gate) in kids {
                    let open = match gate {
                        None => true,
                        Some(id) => wanted.contains(id.as_str()),
                    };
                    if open {
                        stack.push(child.clone());
                    }
                }
            }
        }
        included.into_iter().collect()
    }

    /// The module owning `path` under `profiles`: the
    /// longest-prefix included module directory, or `None`
    /// when no included module contains the path. Repository
    /// relative paths only; an unnormalized path owns nothing.
    pub fn owner_for_path(&self, path: &str, profiles: &[&str]) -> Option<String> {
        if !is_changed_path(path) {
            return None;
        }
        owner_in(path, &self.included_modules(profiles))
    }

    /// Resolve the affected scope for the changed repo-relative
    /// paths under exactly the declared `profiles`. See the
    /// module docs for the fallback and incomplete rules.
    pub fn resolve(&self, changed_paths: &[String], profiles: &[String]) -> JavaScopeResolution {
        let profile_set: BTreeSet<String> = profiles.iter().cloned().collect();
        let changed: BTreeSet<String> = changed_paths.iter().cloned().collect();
        for profile in &profile_set {
            if !is_profile_name(profile) {
                return incomplete_resolution(
                    &self.project,
                    changed_paths,
                    &profile_set,
                    format!("invalid Maven profile name '{profile}'"),
                );
            }
        }
        for path in &changed {
            if !is_changed_path(path) {
                return incomplete_resolution(
                    &self.project,
                    changed_paths,
                    &profile_set,
                    format!("invalid changed path '{path}'"),
                );
            }
        }
        for profile in &profile_set {
            if !self.declared_profiles.contains(profile) {
                return incomplete_resolution(
                    &self.project,
                    changed_paths,
                    &profile_set,
                    format!(
                        "profile '{profile}' is not declared in any POM of project '{}'",
                        display_module(&self.project)
                    ),
                );
            }
        }
        let profile_refs: Vec<&str> = profile_set.iter().map(String::as_str).collect();
        let included: BTreeSet<String> = self.included_modules(&profile_refs).into_iter().collect();
        let versions: BTreeMap<&str, &str> = self
            .modules
            .iter()
            .map(|m| (m.dir.as_str(), m.version.as_str()))
            .collect();
        let packagings: BTreeMap<&str, &str> = self
            .modules
            .iter()
            .map(|m| (m.dir.as_str(), m.packaging.as_str()))
            .collect();
        let mut by_ga: BTreeMap<(String, String), String> = BTreeMap::new();
        for dir in &included {
            let module = self.module(dir);
            let key = (module.group.clone(), module.artifact.clone());
            if let Some(other) = by_ga.insert(key.clone(), dir.clone()) {
                return incomplete_resolution(
                    &self.project,
                    changed_paths,
                    &profile_set,
                    format!(
                        "duplicate module coordinate {} for '{}' and '{}' in project '{}'",
                        module.coordinate(),
                        display_module(&other),
                        display_module(dir),
                        display_module(&self.project)
                    ),
                );
            }
        }
        // Reverse reactor edges under this profile set: a
        // dependency is a reactor edge only when its resolved
        // version equals the target module's version. An
        // unresolvable version on a reactor group/artifact
        // leaves the edge undecidable, so the model is
        // incomplete rather than narrowed.
        let mut dependents: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for dir in &included {
            let raw = &self.raw[dir];
            let eff = &self.effective[dir];
            let mut deps: Vec<&PomDependency> = raw.dependencies.iter().collect();
            for profile in &raw.profiles {
                if profile_set.contains(&profile.id) {
                    deps.extend(profile.dependencies.iter());
                }
            }
            for dep in deps {
                if dep.scope == "import" {
                    continue;
                }
                let Some(target) = by_ga.get(&(dep.group.clone(), dep.artifact.clone())) else {
                    continue;
                };
                let raw_version = dep.version.clone().or_else(|| {
                    eff.managed
                        .get(&(dep.group.clone(), dep.artifact.clone()))
                        .cloned()
                });
                let Some(raw_version) = raw_version else {
                    return incomplete_resolution(
                        &self.project,
                        changed_paths,
                        &profile_set,
                        format!(
                            "dependency {}:{} of module '{}' declares no version and no managed version resolves it",
                            dep.group,
                            dep.artifact,
                            display_module(dir)
                        ),
                    );
                };
                let Some(version) = interpolate(
                    &raw_version,
                    &eff.properties,
                    &raw.coordinate.group,
                    &raw.coordinate.artifact,
                    Some(versions[dir.as_str()]),
                ) else {
                    return incomplete_resolution(
                        &self.project,
                        changed_paths,
                        &profile_set,
                        format!(
                            "dependency {}:{} version '{raw_version}' of module '{}' references an unknown property",
                            dep.group,
                            dep.artifact,
                            display_module(dir)
                        ),
                    );
                };
                if version == versions[target.as_str()] {
                    dependents
                        .entry(target.clone())
                        .or_default()
                        .insert(dir.clone());
                }
            }
        }
        let included_vec: Vec<String> = included.iter().cloned().collect();
        let mut seeds: BTreeSet<String> = BTreeSet::new();
        let mut reasons: Vec<String> = Vec::new();
        let mut note = |reason: String| {
            if !reasons.contains(&reason) {
                reasons.push(reason);
            }
        };
        for path in &changed {
            let Some(owner) = owner_in(path, &included_vec) else {
                note(format!(
                    "changed path '{path}' is not owned by any module of project '{}'",
                    display_module(&self.project)
                ));
                continue;
            };
            if is_target_path(path, &owner) {
                note(format!(
                    "changed path '{path}' is build output under module '{}'",
                    display_module(&owner)
                ));
            } else if *path == pom_rel(&owner) {
                if packagings[owner.as_str()] == "pom" {
                    note(format!(
                        "aggregator build input '{path}' changed; the module set and edges may change"
                    ));
                } else {
                    seeds.insert(owner.clone());
                }
            } else if packagings[owner.as_str()] == "pom" {
                note(format!(
                    "changed path '{path}' lies in aggregator module '{}' outside its submodules",
                    display_module(&owner)
                ));
            } else {
                seeds.insert(owner.clone());
            }
        }
        let profile_tokens: Vec<String> =
            profile_set.iter().map(|p| format!("profile:{p}")).collect();
        if !reasons.is_empty() {
            let affected: Vec<String> = included.iter().cloned().collect();
            let mut requested = scope_tokens(&affected);
            requested.extend(profile_tokens);
            return JavaScopeResolution {
                status: JavaScopeStatus::ProjectFallback,
                project: self.project.clone(),
                profiles: profile_set.into_iter().collect(),
                requested,
                affected_modules: affected,
                seed_modules: Vec::new(),
                reason: Some(reasons.join("; ")),
            };
        }
        let mut affected_set: BTreeSet<String> = seeds.clone();
        let mut stack: Vec<String> = seeds.iter().cloned().collect();
        while let Some(dir) = stack.pop() {
            if let Some(next) = dependents.get(&dir) {
                for dependent in next {
                    if affected_set.insert(dependent.clone()) {
                        stack.push(dependent.clone());
                    }
                }
            }
        }
        let affected: Vec<String> = affected_set.into_iter().collect();
        let mut requested = scope_tokens(&affected);
        requested.extend(profile_tokens);
        JavaScopeResolution {
            status: JavaScopeStatus::Completed,
            project: self.project.clone(),
            profiles: profile_set.into_iter().collect(),
            requested,
            affected_modules: affected,
            seed_modules: seeds.into_iter().collect(),
            reason: None,
        }
    }

    fn module(&self, dir: &str) -> &JavaModule {
        self.modules
            .iter()
            .find(|m| m.dir == dir)
            .expect("included directories are loaded modules")
    }
}

fn incomplete_resolution(
    project: &str,
    changed_paths: &[String],
    profiles: &BTreeSet<String>,
    reason: String,
) -> JavaScopeResolution {
    let mut requested: Vec<String> = changed_paths
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|path| format!("path:{path}"))
        .collect();
    requested.extend(profiles.iter().map(|p| format!("profile:{p}")));
    JavaScopeResolution {
        status: JavaScopeStatus::Incomplete,
        project: project.to_string(),
        profiles: profiles.iter().cloned().collect(),
        requested,
        affected_modules: Vec::new(),
        seed_modules: Vec::new(),
        reason: Some(reason),
    }
}

fn scope_tokens(modules: &[String]) -> Vec<String> {
    modules
        .iter()
        .map(|dir| format!("module:{}", display_module(dir)))
        .collect()
}

fn display_module(dir: &str) -> &str {
    if dir.is_empty() { "." } else { dir }
}

fn pom_rel(dir: &str) -> String {
    if dir.is_empty() {
        "pom.xml".to_string()
    } else {
        format!("{dir}/pom.xml")
    }
}

fn is_changed_path(value: &str) -> bool {
    !value.is_empty() && is_module_path(value)
}

/// Longest-prefix owner among `dirs` (snapshot-relative module
/// directories); the empty root dir matches every path and
/// loses to any longer prefix. Segment-boundary prefixes only.
fn owner_in(path: &str, dirs: &[String]) -> Option<String> {
    let mut best: Option<&String> = None;
    for dir in dirs {
        let matches = dir.is_empty()
            || path == dir
            || path
                .strip_prefix(dir.as_str())
                .is_some_and(|rest| rest.starts_with('/'));
        if matches && best.is_none_or(|current| dir.len() > current.len()) {
            best = Some(dir);
        }
    }
    best.cloned()
}

fn is_target_path(path: &str, dir: &str) -> bool {
    let rest = if dir.is_empty() {
        path
    } else {
        match path.strip_prefix(dir) {
            Some(rest) => rest.strip_prefix('/').unwrap_or(rest),
            None => return false,
        }
    };
    rest == "target" || rest.starts_with("target/")
}

fn load_raw_pom(snapshot_root: &Path, dir: &str) -> Result<RawPom, String> {
    let rel = pom_rel(dir);
    let pom_path = snapshot_root.join(dir).join("pom.xml");
    if !pom_path.is_file() {
        return Err(format!("missing POM at {rel}"));
    }
    parse_raw_pom(&pom_path).map_err(|err| err.replacen(&pom_path.display().to_string(), &rel, 1))
}

/// Join a `<module>` entry onto its aggregator's directory,
/// normalizing `.`/`..` segments. The result must stay inside
/// the snapshot.
fn join_module_dir(parent: &str, entry: &str) -> Result<String, String> {
    if entry.is_empty()
        || entry.starts_with(['/', '\\'])
        || entry.contains(['\\', ':'])
        || entry.chars().any(char::is_control)
    {
        return Err(format!(
            "module entry '{entry}' of '{}' is not a relative POSIX path",
            display_module(parent)
        ));
    }
    let mut segments: Vec<&str> = parent.split('/').filter(|part| !part.is_empty()).collect();
    for part in entry.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if segments.pop().is_none() {
                    return Err(format!(
                        "module entry '{entry}' of '{}' escapes the snapshot",
                        display_module(parent)
                    ));
                }
            }
            other => segments.push(other),
        }
    }
    Ok(segments.join("/"))
}

fn parent_dir(dir: &str) -> Option<String> {
    if dir.is_empty() {
        return None;
    }
    match dir.rsplit_once('/') {
        Some((parent, _)) => Some(parent.to_string()),
        None => Some(String::new()),
    }
}

/// Effective properties and managed versions for one POM: its
/// own entries over the in-snapshot parent chain (the default
/// `../pom.xml` relative path, or a reactor module matching
/// the `<parent>` coordinate). An external parent not present
/// in the snapshot ends the chain.
fn effective_for(
    snapshot_root: &Path,
    raws: &BTreeMap<String, RawPom>,
    dir: &str,
    raw: &RawPom,
    cache: &mut HashMap<String, Effective>,
    stack: &mut Vec<String>,
) -> Result<Effective, String> {
    if let Some(cached) = cache.get(dir) {
        return Ok(cached.clone());
    }
    if stack.contains(&dir.to_string()) {
        return Err(format!("cyclic parent chain at POM '{}'", pom_rel(dir)));
    }
    stack.push(dir.to_string());
    let mut properties = raw.properties.clone();
    let mut managed = raw.managed.clone();
    if let Some(parent) = &raw.parent {
        let upper = parent_pom(snapshot_root, raws, dir, parent)?
            .map(|(parent_dir, parent_raw)| {
                effective_for(snapshot_root, raws, &parent_dir, &parent_raw, cache, stack)
            })
            .transpose()?;
        if let Some(upper) = upper {
            for (key, value) in upper.properties {
                properties.entry(key).or_insert(value);
            }
            for (key, value) in upper.managed {
                managed.entry(key).or_insert(value);
            }
        }
    }
    stack.pop();
    let eff = Effective {
        properties,
        managed,
    };
    cache.insert(dir.to_string(), eff.clone());
    Ok(eff)
}

fn parent_pom(
    snapshot_root: &Path,
    raws: &BTreeMap<String, RawPom>,
    dir: &str,
    parent: &crate::java_classpath::Coordinate,
) -> Result<Option<(String, RawPom)>, String> {
    if let Some(candidate) = parent_dir(dir) {
        let matches = |raw: &RawPom| {
            raw.coordinate.group == parent.group && raw.coordinate.artifact == parent.artifact
        };
        if let Some(raw) = raws.get(&candidate).filter(|raw| matches(raw)) {
            return Ok(Some((candidate, raw.clone())));
        }
        if snapshot_root.join(&candidate).join("pom.xml").is_file() {
            let raw = load_raw_pom(snapshot_root, &candidate)?;
            if matches(&raw) {
                return Ok(Some((candidate, raw)));
            }
        }
    }
    for (other_dir, other) in raws {
        if other.coordinate.group == parent.group && other.coordinate.artifact == parent.artifact {
            return Ok(Some((other_dir.clone(), other.clone())));
        }
    }
    Ok(None)
}

/// Substitute `${name}` references from `properties` plus the
/// `project.*`/`pom.*` builtins for the given coordinate;
/// `self_version` is `None` while resolving a version itself,
/// so `project.version` never self-references. Returns `None`
/// on an unknown property.
fn interpolate(
    raw: &str,
    properties: &HashMap<String, String>,
    group: &str,
    artifact: &str,
    self_version: Option<&str>,
) -> Option<String> {
    let mut current = raw.to_string();
    for _ in 0..10 {
        let Some(start) = current.find("${") else {
            return Some(current);
        };
        let end = current[start + 2..].find('}')?;
        let name = &current[start + 2..start + 2 + end];
        let value = match name {
            "project.version" | "pom.version" => self_version?.to_string(),
            "project.groupId" | "pom.groupId" => group.to_string(),
            "project.artifactId" | "pom.artifactId" => artifact.to_string(),
            _ => properties.get(name)?.clone(),
        };
        current = format!(
            "{}{}{}",
            &current[..start],
            value,
            &current[start + 2 + end + 1..]
        );
    }
    if current.contains("${") {
        None
    } else {
        Some(current)
    }
}

#[cfg(test)]
#[path = "java_scope_tests.rs"]
mod tests;
