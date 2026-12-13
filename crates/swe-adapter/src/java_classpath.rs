//! Compile-time classpath construction for the pinned Java tools
//! from the Maven local repository (`~/.m2`).
//!
//! Neither google-java-format nor Error Prone ships as a runnable
//! fat jar under its pin: both need their runtime dependency
//! closure on the classpath (Guava and friends for the formatter;
//! the checker API, dataflow, and their transitives for Error
//! Prone). This module builds that classpath itself, offline,
//! from the POMs already in the local repository of the probed
//! toolchain: it starts at the root tool's POM, walks compile and
//! runtime dependencies breadth-first (nearest version wins, the
//! same mediation Maven applies), resolves versions through POM
//! properties and `dependencyManagement` including parent POMs
//! and imported BOMs, and maps every resolved coordinate to its
//! exact local-repository jar. Test/provided/system scopes and
//! optional dependencies are excluded; nothing is downloaded and
//! no version is invented: an unresolvable version or a missing
//! jar is an error naming the coordinate, never a substitute.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

/// One coordinate in the local repository: group, artifact, and
/// the exact version the walk resolved for it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Coordinate {
    pub(crate) group: String,
    pub(crate) artifact: String,
    pub(crate) version: String,
}

impl Coordinate {
    /// `<repo>/<group path>/<artifact>/<version>/<artifact>-<version>.jar`
    /// (or `.pom` when `extension` is `"pom"`).
    fn repo_path(&self, local_repo: &Path, extension: &str) -> PathBuf {
        let mut path = local_repo.to_path_buf();
        for part in self.group.split('.') {
            path.push(part);
        }
        path.push(&self.artifact);
        path.push(&self.version);
        path.push(format!("{}-{}.{}", self.artifact, self.version, extension));
        path
    }

    fn label(&self) -> String {
        format!("{}:{}:{}", self.group, self.artifact, self.version)
    }
}

impl std::fmt::Display for Coordinate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label())
    }
}

/// One dependency declared in a POM. `version` is the raw text as
/// written (possibly a `${property}` reference); resolution
/// against the declaring POM's effective model happens later.
#[derive(Debug, Clone)]
pub(crate) struct PomDependency {
    pub(crate) group: String,
    pub(crate) artifact: String,
    pub(crate) version: Option<String>,
    pub(crate) scope: String,
    pub(crate) optional: bool,
    pub(crate) kind: String,
    pub(crate) classifier: Option<String>,
}

/// A POM's effective model: own coordinate, the merged property
/// and dependency-management views inherited from parents (own
/// entries win), and the POM's own declared dependencies.
#[derive(Debug, Clone)]
struct PomModel {
    coordinate: Coordinate,
    properties: HashMap<String, String>,
    managed: HashMap<(String, String), String>,
    dependencies: Vec<PomDependency>,
}

/// Resolve the runtime classpath of the tool whose POM is at
/// `root_pom` (a path inside `local_repo`, e.g. beside the pinned
/// formatter or Error Prone jar the toolchain bound). The root
/// jar itself comes first, followed by its resolved compile and
/// runtime closure in breadth-first order. Every returned path
/// is an existing file in `local_repo`; a missing POM, an
/// unresolvable version reference, or a missing jar is an error
/// naming the coordinate involved.
pub fn resolve_runtime_classpath(
    local_repo: &Path,
    root_pom: &Path,
) -> Result<Vec<PathBuf>, String> {
    let root = shallow_coordinate(root_pom)?;
    let mut models: HashMap<Coordinate, PomModel> = HashMap::new();
    let mut resolved: Vec<Coordinate> = Vec::new();
    let mut seen_keys: HashSet<(String, String)> = HashSet::new();
    let mut queue: VecDeque<Coordinate> = VecDeque::new();
    let mut pushed: HashSet<Coordinate> = HashSet::new();
    seen_keys.insert((root.group.clone(), root.artifact.clone()));
    resolved.push(root.clone());
    queue.push_back(root.clone());
    pushed.insert(root.clone());
    // Breadth-first: the first version bound for a coordinate is
    // the nearest one, which is the version Maven would mediate
    // to; later, deeper mentions never replace it.
    while let Some(coordinate) = queue.pop_front() {
        let model = effective_model(local_repo, &coordinate, &mut models, 0)?;
        for dependency in &model.dependencies {
            if !is_runtime(dependency) {
                continue;
            }
            // Group and artifact may themselves be property
            // references (for example `${project.groupId}` in a
            // test library's POM); interpolate them against the
            // declaring model before any lookup.
            let group = interpolate(&dependency.group, &model).ok_or_else(|| {
                format!(
                    "groupId '{}' for dependency {} declared in {} references an unknown property",
                    dependency.group, dependency.artifact, model.coordinate
                )
            })?;
            let artifact = interpolate(&dependency.artifact, &model).ok_or_else(|| {
                format!(
                    "artifactId '{}' for dependency {} declared in {} references an unknown property",
                    dependency.artifact, dependency.group, model.coordinate
                )
            })?;
            let raw = dependency
                .version
                .clone()
                .or_else(|| {
                    model
                        .managed
                        .get(&(group.clone(), artifact.clone()))
                        .cloned()
                })
                .ok_or_else(|| {
                    format!(
                        "no version for dependency {group}:{artifact} declared in {}; \
                         the POM and its parents offer no managed version",
                        model.coordinate
                    )
                })?;
            let version = interpolate(&raw, &model).ok_or_else(|| {
                format!(
                    "version '{raw}' for {group}:{artifact} in {} references an unknown property",
                    model.coordinate
                )
            })?;
            if !seen_keys.insert((group.clone(), artifact.clone())) {
                continue;
            }
            let child = Coordinate {
                group,
                artifact,
                version,
            };
            resolved.push(child.clone());
            if pushed.insert(child.clone()) {
                queue.push_back(child);
            }
        }
    }
    let mut classpath = Vec::with_capacity(resolved.len());
    for coordinate in &resolved {
        let jar = coordinate.repo_path(local_repo, "jar");
        if !jar.is_file() {
            return Err(format!(
                "missing artifact jar for {coordinate} at {}; \
                 the pinned local repository is incomplete, provision it offline",
                jar.display()
            ));
        }
        classpath.push(jar);
    }
    Ok(classpath)
}

/// Whether a declared dependency belongs on a runtime classpath:
/// compile or runtime scope, not optional, plain jar type, and
/// no classifier (a classified artifact is a different file than
/// the coordinate's main jar).
fn is_runtime(dependency: &PomDependency) -> bool {
    (dependency.scope == "compile" || dependency.scope == "runtime")
        && !dependency.optional
        && dependency.kind == "jar"
        && dependency.classifier.is_none()
}

/// Read just the coordinate (plus parent coordinate) of the POM
/// at `pom_path`, without resolving inheritance.
fn shallow_coordinate(pom_path: &Path) -> Result<Coordinate, String> {
    let model = parse_pom_file(pom_path)?;
    Ok(model.coordinate)
}

/// The effective model for one coordinate, loading its POM and
/// merging parent properties and managed versions underneath its
/// own. Parsed models are cached by the caller. `depth` bounds
/// the parent/BOM walk so a cyclic POM graph fails instead of
/// recursing forever.
fn effective_model(
    local_repo: &Path,
    coordinate: &Coordinate,
    cache: &mut HashMap<Coordinate, PomModel>,
    depth: usize,
) -> Result<PomModel, String> {
    if let Some(model) = cache.get(coordinate) {
        return Ok(model.clone());
    }
    if depth > 8 {
        return Err(format!(
            "POM inheritance for {coordinate} exceeds the resolution depth; \
             the local repository POM graph is cyclic or corrupt"
        ));
    }
    let pom_path = coordinate.repo_path(local_repo, "pom");
    let own = parse_raw_pom(&pom_path)?;
    let mut model = PomModel::from_raw(own.clone());
    if let Some(parent) = &own.parent {
        let parent_model = effective_model(local_repo, parent, cache, depth + 1)?;
        merge_under(&mut model, parent_model);
    }
    // Imported BOMs contribute managed versions underneath every
    // version declared or managed locally.
    let imports: Vec<PomDependency> = own
        .managed_dependencies
        .iter()
        .filter(|dep| dep.scope == "import" && dep.kind == "pom")
        .cloned()
        .collect();
    for import in imports {
        let raw = import.version.clone().ok_or_else(|| {
            format!(
                "imported BOM {}:{} in {} declares no version",
                import.group, import.artifact, own.coordinate
            )
        })?;
        let version = interpolate(&raw, &model).ok_or_else(|| {
            format!(
                "imported BOM version '{raw}' for {}:{} in {} references an unknown property",
                import.group, import.artifact, own.coordinate
            )
        })?;
        let bom = Coordinate {
            group: import.group.clone(),
            artifact: import.artifact.clone(),
            version,
        };
        let bom_model = effective_model(local_repo, &bom, cache, depth + 1)?;
        merge_under(&mut model, bom_model);
    }
    // Managed keys may be property references too; rewrite them
    // against the fully merged model so lookups by interpolated
    // dependency coordinates find them.
    let managed: HashMap<(String, String), String> = model
        .managed
        .iter()
        .map(|((group, artifact), version)| {
            let group = interpolate(group, &model).unwrap_or_else(|| group.clone());
            let artifact = interpolate(artifact, &model).unwrap_or_else(|| artifact.clone());
            ((group, artifact), version.clone())
        })
        .collect();
    model.managed = managed;
    cache.insert(coordinate.clone(), model.clone());
    Ok(model)
}

/// Overlay `upper` entries onto `lower` inherited views: `model`'s
/// own properties and managed versions win over the inherited
/// parent/BOM model passed in.
fn merge_under(model: &mut PomModel, upper: PomModel) {
    let mut properties = upper.properties;
    properties.extend(model.properties.iter().map(|(k, v)| (k.clone(), v.clone())));
    model.properties = properties;
    let mut managed = upper.managed;
    managed.extend(model.managed.iter().map(|(k, v)| (k.clone(), v.clone())));
    model.managed = managed;
}

/// Substitute `${name}` references from the model's properties
/// plus the usual `project.*`/`pom.*` builtins. Returns `None`
/// when a referenced name is unknown, so the caller can fail
/// loudly instead of binding a literal `${...}` version.
fn interpolate(raw: &str, model: &PomModel) -> Option<String> {
    let mut current = raw.to_string();
    for _ in 0..10 {
        let Some(start) = current.find("${") else {
            return Some(current);
        };
        let end = current[start + 2..].find('}')?;
        let name = &current[start + 2..start + 2 + end];
        let value = property_value(name, model)?;
        current = format!(
            "{}{}{}",
            &current[..start],
            value,
            &current[start + 2 + end + 1..]
        );
    }
    // Referenced values kept referencing; treat as unresolvable
    // only when another reference remains.
    if current.contains("${") {
        None
    } else {
        Some(current)
    }
}

fn property_value(name: &str, model: &PomModel) -> Option<String> {
    match name {
        "project.version" | "pom.version" => Some(model.coordinate.version.clone()),
        "project.groupId" | "pom.groupId" => Some(model.coordinate.group.clone()),
        "project.artifactId" | "pom.artifactId" => Some(model.coordinate.artifact.clone()),
        _ => model.properties.get(name).cloned(),
    }
}

/// One `<profile>` as declared: its id, the modules it adds,
/// and the dependencies it adds. Profile activation conditions
/// beyond the declared id are the caller's declared-profile
/// decision, not this parse.
#[derive(Debug, Clone)]
pub(crate) struct RawProfile {
    pub(crate) id: String,
    pub(crate) modules: Vec<String>,
    pub(crate) dependencies: Vec<PomDependency>,
}

/// The raw parsed POM before inheritance merging: its own
/// coordinate, parent coordinate, properties, managed entries,
/// the managed-section dependencies as declared (for BOM
/// imports), its own direct dependencies, its packaging, the
/// module entries it aggregates, and its declared profiles.
#[derive(Debug, Clone)]
pub(crate) struct RawPom {
    pub(crate) coordinate: Coordinate,
    pub(crate) parent: Option<Coordinate>,
    pub(crate) properties: HashMap<String, String>,
    pub(crate) managed: HashMap<(String, String), String>,
    pub(crate) managed_dependencies: Vec<PomDependency>,
    pub(crate) dependencies: Vec<PomDependency>,
    pub(crate) packaging: String,
    pub(crate) modules: Vec<String>,
    pub(crate) profiles: Vec<RawProfile>,
}

// `PomModel` is the effective view callers resolve against; the
// raw parse feeds it through `parse_pom_file` below, which folds
// parent information into the model fields used for resolution
// (`parent`/`managed_dependencies` are consumed during loading).
impl PomModel {
    fn from_raw(raw: RawPom) -> Self {
        Self {
            coordinate: raw.coordinate,
            properties: raw.properties,
            managed: raw.managed,
            dependencies: raw.dependencies,
        }
    }
}

fn parse_pom_file(pom_path: &Path) -> Result<PomModel, String> {
    Ok(PomModel::from_raw(parse_raw_pom(pom_path)?))
}

pub(crate) fn parse_raw_pom(pom_path: &Path) -> Result<RawPom, String> {
    let text = std::fs::read_to_string(pom_path).map_err(|err| {
        format!(
            "cannot read POM at {}: {err}; the pinned local repository is incomplete",
            pom_path.display()
        )
    })?;
    parse_pom(&text, pom_path)
}

fn parse_pom(text: &str, pom_path: &Path) -> Result<RawPom, String> {
    let fail = |reason: String| format!("malformed POM at {}: {reason}", pom_path.display());
    let document = parse_xml(text).map_err(fail)?;
    if document.name != "project" {
        return Err(fail(format!(
            "root element is '{}', expected 'project'",
            document.name
        )));
    }
    let parent = document
        .child("parent")
        .map(|node| coordinate_of(node, None, None))
        .transpose()
        .map_err(fail)?
        .flatten();
    let parent_group = parent.as_ref().map(|c| c.group.clone());
    let parent_version = parent.as_ref().map(|c| c.version.clone());
    let coordinate = coordinate_of(
        &document,
        parent_group.as_deref(),
        parent_version.as_deref(),
    )
    .map_err(fail)?
    .ok_or_else(|| fail("missing artifactId".to_string()))?;
    // Rebuild with parent inheritance of group/version applied.
    let coordinate = Coordinate {
        group: text_of(&document, "groupId")
            .or(parent_group)
            .ok_or_else(|| fail("missing groupId".to_string()))?,
        artifact: coordinate.artifact,
        version: text_of(&document, "version")
            .or(parent_version)
            .ok_or_else(|| fail("missing version".to_string()))?,
    };
    let mut properties: HashMap<String, String> = HashMap::new();
    if let Some(node) = document.child("properties") {
        for child in &node.children {
            properties.insert(child.name.clone(), child.text.trim().to_string());
        }
    }
    let read_deps = |deps: &XmlNode| -> Result<Vec<PomDependency>, String> {
        deps.children
            .iter()
            .filter(|node| node.name == "dependency")
            .map(|node| {
                dependency_of(node)
                    .ok_or_else(|| fail("dependency without groupId/artifactId".to_string()))
            })
            .collect()
    };
    let managed_dependencies = match document
        .child("dependencyManagement")
        .and_then(|section| section.child("dependencies"))
    {
        Some(deps) => read_deps(deps)?,
        None => Vec::new(),
    };
    let mut managed: HashMap<(String, String), String> = HashMap::new();
    for dep in &managed_dependencies {
        if dep.scope == "import" {
            continue;
        }
        if let Some(version) = &dep.version {
            managed.insert((dep.group.clone(), dep.artifact.clone()), version.clone());
        }
    }
    let dependencies = match document.child("dependencies") {
        Some(deps) => read_deps(deps)?,
        None => Vec::new(),
    };
    let read_modules = |node: &XmlNode| -> Vec<String> {
        match node.child("modules") {
            Some(section) => section
                .children
                .iter()
                .filter(|child| child.name == "module")
                .map(|child| child.text.trim().to_string())
                .filter(|entry| !entry.is_empty())
                .collect(),
            None => Vec::new(),
        }
    };
    // Profile parsing stays lenient so pre-existing classpath
    // behavior is unchanged: an id-less profile is skipped, and
    // a profile whose dependencies cannot be read contributes
    // none. A malformed dependency there names no usable
    // coordinate, so skipping loses no identifiable edge.
    let mut profiles = Vec::new();
    if let Some(section) = document.child("profiles") {
        for node in section.children.iter().filter(|n| n.name == "profile") {
            let Some(id) = text_of(node, "id") else {
                continue;
            };
            let profile_dependencies = match node.child("dependencies") {
                Some(deps) => read_deps(deps).unwrap_or_default(),
                None => Vec::new(),
            };
            profiles.push(RawProfile {
                id,
                modules: read_modules(node),
                dependencies: profile_dependencies,
            });
        }
    }
    Ok(RawPom {
        coordinate,
        parent,
        properties,
        managed,
        managed_dependencies,
        dependencies,
        packaging: text_of(&document, "packaging").unwrap_or_else(|| "jar".to_string()),
        modules: read_modules(&document),
        profiles,
    })
}

/// Read a `groupId`/`artifactId`/`version` triple from a POM (or
/// `<parent>`) element, inheriting group and version from the
/// parent coordinate when the element omits them.
fn coordinate_of(
    node: &XmlNode,
    inherit_group: Option<&str>,
    inherit_version: Option<&str>,
) -> Result<Option<Coordinate>, String> {
    let Some(artifact) = text_of(node, "artifactId") else {
        return Ok(None);
    };
    let group = text_of(node, "groupId")
        .or_else(|| inherit_group.map(ToString::to_string))
        .ok_or("missing groupId")?;
    let version = text_of(node, "version")
        .or_else(|| inherit_version.map(ToString::to_string))
        .ok_or("missing version")?;
    Ok(Some(Coordinate {
        group,
        artifact,
        version,
    }))
}

fn text_of(node: &XmlNode, name: &str) -> Option<String> {
    node.child(name)
        .map(|child| child.text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn dependency_of(node: &XmlNode) -> Option<PomDependency> {
    Some(PomDependency {
        group: text_of(node, "groupId")?,
        artifact: text_of(node, "artifactId")?,
        version: text_of(node, "version"),
        scope: text_of(node, "scope").unwrap_or_else(|| "compile".to_string()),
        optional: text_of(node, "optional").as_deref() == Some("true"),
        kind: text_of(node, "type").unwrap_or_else(|| "jar".to_string()),
        classifier: text_of(node, "classifier"),
    })
}

// ---------------------------------------------------------------------
// Minimal XML reader: just enough DOM for POM structure. Element
// text is preserved; attributes, comments, processing
// instructions, and CDATA are handled but their content is not
// exposed beyond text.
// ---------------------------------------------------------------------

#[derive(Debug, Clone)]
struct XmlNode {
    name: String,
    text: String,
    children: Vec<XmlNode>,
}

impl XmlNode {
    fn child(&self, name: &str) -> Option<&XmlNode> {
        self.children.iter().find(|child| child.name == name)
    }
}

fn parse_xml(text: &str) -> Result<XmlNode, String> {
    let bytes = text.as_bytes();
    let mut stack: Vec<XmlNode> = vec![XmlNode {
        name: String::new(),
        text: String::new(),
        children: Vec::new(),
    }];
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'<' {
            if text[index..].starts_with("<!--") {
                let end = find_subslice(bytes, index + 4, b"-->").ok_or("unterminated comment")?;
                index = end + 3;
            } else if text[index..].starts_with("<![CDATA[") {
                let end =
                    find_subslice(bytes, index + 9, b"]]>").ok_or("unterminated CDATA section")?;
                let content = &text[index + 9..end];
                stack.last_mut().expect("root").text.push_str(content);
                index = end + 3;
            } else if text[index..].starts_with("<?") {
                let end = find_subslice(bytes, index + 2, b"?>")
                    .ok_or("unterminated processing instruction")?;
                index = end + 2;
            } else if text[index..].starts_with("<!") {
                let end = find_byte(bytes, index, b'>').ok_or("unterminated declaration")?;
                index = end + 1;
            } else if text[index..].starts_with("</") {
                let end = find_byte(bytes, index, b'>').ok_or("unterminated end tag")?;
                let name = text[index + 2..end].trim().to_string();
                let node = stack.pop().ok_or("end tag without start tag")?;
                if node.name != name {
                    return Err(format!(
                        "end tag </{name}> closes <{}>",
                        if node.name.is_empty() {
                            "(root)"
                        } else {
                            &node.name
                        }
                    ));
                }
                stack.last_mut().expect("root element").children.push(node);
                index = end + 1;
            } else {
                let end = tag_end(bytes, index).ok_or("unterminated start tag")?;
                let inside = &text[index + 1..end];
                let self_closing = inside.trim_end().ends_with('/');
                let name = inside
                    .trim_end_matches('/')
                    .split_whitespace()
                    .next()
                    .ok_or("start tag without a name")?
                    .to_string();
                let node = XmlNode {
                    name,
                    text: String::new(),
                    children: Vec::new(),
                };
                if self_closing {
                    stack.last_mut().expect("root").children.push(node);
                } else {
                    stack.push(node);
                }
                index = end + 1;
            }
        } else {
            let end = find_byte(bytes, index, b'<').unwrap_or(bytes.len());
            let raw = &text[index..end];
            stack
                .last_mut()
                .expect("root element")
                .text
                .push_str(&unescape(raw));
            index = end;
        }
    }
    if stack.len() != 1 {
        return Err(format!(
            "unclosed element <{}>",
            stack.last().map(|node| node.name.as_str()).unwrap_or("?")
        ));
    }
    let mut root = stack.pop().expect("root");
    if root.children.len() != 1 {
        return Err("document has no single root element".to_string());
    }
    Ok(root.children.remove(0))
}

fn find_subslice(bytes: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    bytes[from..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|at| at + from)
}

fn find_byte(bytes: &[u8], from: usize, byte: u8) -> Option<usize> {
    bytes[from..]
        .iter()
        .position(|&candidate| candidate == byte)
        .map(|at| at + from)
}

/// The `>` closing the tag that starts at `start`, skipping over
/// quoted attribute values.
fn tag_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    let mut index = start + 1;
    while index < bytes.len() {
        let byte = bytes[index];
        match quote {
            Some(active) => {
                if byte == active {
                    quote = None;
                }
            }
            None if byte == b'"' || byte == b'\'' => quote = Some(byte),
            None if byte == b'>' => return Some(index),
            None => {}
        }
        index += 1;
    }
    None
}

fn unescape(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let tail = &rest[start + 1..];
        let Some(end) = tail.find(';') else {
            out.push('&');
            rest = tail;
            break;
        };
        let entity = &tail[..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| {
                    entity
                        .strip_prefix('#')
                        .and_then(|dec| dec.parse::<u32>().ok())
                })
                .and_then(char::from_u32),
        };
        match decoded {
            Some(ch) => out.push(ch),
            None => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
#[path = "java_classpath_tests.rs"]
mod tests;
