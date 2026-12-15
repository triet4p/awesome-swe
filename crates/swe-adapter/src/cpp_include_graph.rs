//! Direct include-graph extraction for C++ sources.
//!
//! Extraction runs the probed compiler from each validated compile
//! context (`-E -H`) over the scope's affected translation units, so
//! the compiler — not source text — decides which header a directive
//! resolves to under that context's search paths and macros. Per
//! context, a unit run (its hierarchy shows even guard-suppressed
//! re-inclusions, the back edge of a guarded cycle) plus one
//! standalone run per reached in-boundary file (whose first-level
//! inclusions cover edges a `#pragma once` chain suppresses in the
//! unit run) form the direct-edge evidence. A failed run, a file
//! that cannot preprocess standalone, or an in-boundary edge with
//! no matching literal directive makes extraction incomplete.
//!
//! Edges keep the directive's path/span and the normalized
//! configuration key of their context. Cycle judgment delegates to
//! the shared ratchet in `swe-check`, applied per configuration:
//! mutually exclusive configurations never share a graph, so they
//! cannot synthesize a cycle. Files outside the source root are
//! outside the graph boundary.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use swe_check::import_cycles::{self, ImportCycleBinding, ImportCycleFinding, ImportEdge};

use crate::cpp_compile_db::{CompileContext, CppCompileDatabase, resolve_against, strip_verbatim};
use crate::cpp_scope::{CppScopeResolution, CppScopeStatus};

/// Completeness of one include-cycle evaluation over two sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CppIncludeStatus {
    Complete,
    Incomplete,
}

/// One direct in-boundary include edge at its directive span
/// (repo-relative POSIX paths); `config_signature` is the
/// snapshot-normalized configuration key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppIncludeEdge {
    pub from: String,
    pub to: String,
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
    pub config_signature: String,
}

/// Why direct-edge extraction could not produce complete
/// evidence. Every variant is a required-incomplete signal:
/// the caller claims no clean graph from partial evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CppIncludeError {
    /// Compiler run failed or could not spawn.
    Extraction {
        source: String,
        config: String,
        reason: String,
    },
    /// No literal directive stamps this edge (computed include).
    MissingSpan {
        path: String,
        from: String,
        to: String,
        config: String,
    },
    /// Requested TU/configuration has no compile context here.
    UnresolvedContext { source: String, config: String },
    /// A file named by the hierarchy cannot be read for spans.
    Unreadable { path: String, reason: String },
}

impl fmt::Display for CppIncludeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Extraction {
                source,
                config,
                reason,
            } => {
                write!(f, "extraction failed for '{source}' ({config}): {reason}")
            }
            Self::MissingSpan {
                path,
                from,
                to,
                config,
            } => write!(
                f,
                "no literal include in '{path}' resolves '{from}' -> '{to}' ({config})"
            ),
            Self::UnresolvedContext { source, config } => write!(
                f,
                "translation unit '{source}' has no compile context ({config})"
            ),
            Self::Unreadable { path, reason } => {
                write!(f, "cannot read '{path}' for include spans: {reason}")
            }
        }
    }
}

impl std::error::Error for CppIncludeError {}

/// One new head edge closing a cycle, with its configuration key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppIncludeFinding {
    pub config_signature: String,
    pub finding: ImportCycleFinding,
}

/// Cycle judgment outcome. On `Incomplete`, no findings are claimed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppIncludeEvaluation {
    pub status: CppIncludeStatus,
    pub findings: Vec<CppIncludeFinding>,
    pub reason: Option<String>,
}

impl CppIncludeEvaluation {
    pub fn is_complete(&self) -> bool {
        self.status == CppIncludeStatus::Complete
    }

    fn incomplete(reason: String) -> Self {
        Self {
            status: CppIncludeStatus::Incomplete,
            findings: Vec::new(),
            reason: Some(reason),
        }
    }
}

/// Extract direct include edges for the scope's affected
/// translation units from one side's validated database. A
/// requested unit/configuration without a context is an error,
/// never a silently smaller graph.
pub fn extract_include_edges(
    database: &CppCompileDatabase,
    scope: &CppScopeResolution,
) -> Result<Vec<CppIncludeEdge>, CppIncludeError> {
    let selected = select_contexts(database, scope, false, &|_, ctx, _, signature| {
        ctx.config_signature == signature
    })?;
    extract_selected(database, &selected)
}

/// Judge head include edges against base include edges: extract
/// both sides over the scope, then apply the shared cycle
/// ratchet separately per compile configuration. An incomplete
/// scope, an unresolved context, or failed extraction on either
/// side is `Incomplete` with no findings claimed.
pub fn evaluate_include_graphs(
    base: &CppCompileDatabase,
    head: &CppCompileDatabase,
    scope: &CppScopeResolution,
    binding: &ImportCycleBinding<'_>,
) -> CppIncludeEvaluation {
    if scope.status == CppScopeStatus::Incomplete {
        return CppIncludeEvaluation::incomplete(format!(
            "requested scope is incomplete: {}",
            scope
                .reason
                .clone()
                .unwrap_or_else(|| "no reason recorded".to_string())
        ));
    }
    if scope.affected_tus.is_empty() {
        return CppIncludeEvaluation::incomplete(
            "requested scope names no translation units; an empty graph is not evidence"
                .to_string(),
        );
    }
    let head_selected = match select_contexts(head, scope, false, &|_, ctx, _, signature| {
        ctx.config_signature == signature
    }) {
        Ok(selected) => selected,
        Err(err) => return CppIncludeEvaluation::incomplete(format!("head side: {err}")),
    };
    // Pair head configurations with base contexts by normalized
    // key: raw signatures embed roots that differ by side.
    let mut key_by_tu: BTreeMap<(String, String), String> = BTreeMap::new();
    for selected in &head_selected {
        let source = repo_relative(head.source_root(), &selected.ctx.source_file)
            .expect("selected head context is in-boundary");
        key_by_tu.insert(
            (source, selected.ctx.config_signature.clone()),
            selected.config_key.clone(),
        );
    }
    let base_selected = match select_contexts(base, scope, true, &|db, ctx, source, signature| {
        key_by_tu
            .get(&(source.to_string(), signature.to_string()))
            .is_some_and(|key| config_key(db, ctx) == *key)
    }) {
        Ok(selected) => selected,
        Err(err) => return CppIncludeEvaluation::incomplete(format!("base side: {err}")),
    };
    let base_edges = match extract_selected(base, &base_selected) {
        Ok(edges) => edges,
        Err(err) => return CppIncludeEvaluation::incomplete(format!("base side: {err}")),
    };
    let head_edges = match extract_selected(head, &head_selected) {
        Ok(edges) => edges,
        Err(err) => return CppIncludeEvaluation::incomplete(format!("head side: {err}")),
    };
    match evaluate_edges(&base_edges, &head_edges, binding) {
        Ok(findings) => CppIncludeEvaluation {
            status: CppIncludeStatus::Complete,
            findings,
            reason: None,
        },
        Err(err) => CppIncludeEvaluation::incomplete(format!("include evaluation failed: {err}")),
    }
}

/// One selected compile context with its snapshot-normalized
/// configuration key (see [`config_key`]).
struct SelectedContext<'a> {
    ctx: &'a CompileContext,
    config_key: String,
}

/// Contexts for the scope's affected units under a caller
/// predicate over (database, context, tu source, tu raw config
/// signature), deduplicated on source, configuration, and
/// effective arguments. When `allow_absent` is set (the base
/// side), a translation unit whose file does not exist in this
/// snapshot contributes no contexts — its edges are new by
/// construction — while a unit whose file exists without a
/// matching context is unresolved.
fn select_contexts<'a>(
    database: &'a CppCompileDatabase,
    scope: &CppScopeResolution,
    allow_absent: bool,
    include: &dyn Fn(&CppCompileDatabase, &CompileContext, &str, &str) -> bool,
) -> Result<Vec<SelectedContext<'a>>, CppIncludeError> {
    let root = database.source_root();
    let mut selected: Vec<SelectedContext<'a>> = Vec::new();
    let mut seen: BTreeSet<(PathBuf, String, Vec<String>)> = BTreeSet::new();
    for tu in &scope.affected_tus {
        let matches: Vec<&CompileContext> = database
            .entries()
            .iter()
            .filter(|ctx| {
                include(database, ctx, &tu.source, &tu.config_signature)
                    && repo_relative(root, &ctx.source_file).as_deref() == Some(tu.source.as_str())
            })
            .collect();
        if matches.is_empty() {
            if allow_absent && !root.join(path_from_posix(&tu.source)).exists() {
                continue;
            }
            return Err(CppIncludeError::UnresolvedContext {
                source: tu.source.clone(),
                config: tu.config_signature.clone(),
            });
        }
        for ctx in matches {
            let key = (
                ctx.source_file.clone(),
                ctx.config_signature.clone(),
                ctx.arguments.clone(),
            );
            if seen.insert(key) {
                selected.push(SelectedContext {
                    config_key: config_key(database, ctx),
                    ctx,
                });
            }
        }
    }
    Ok(selected)
}

/// Cross-snapshot configuration identity: effective directory
/// and arguments with this snapshot's roots placeholdered, so
/// equal configurations pair across sides and distinct flags
/// (defines, search paths) stay distinct.
fn config_key(database: &CppCompileDatabase, ctx: &CompileContext) -> String {
    let root = database.source_root();
    let build = database.build_dir();
    let mut key = normalized_dir(root, &ctx.directory);
    key.push('\u{1f}');
    key.push_str(&ctx.arguments.join("\u{1f}"));
    if let Some(standard) = &ctx.standard {
        key.push('\u{1f}');
        key.push_str(standard);
    }
    key = replace_root(&key, root, "<src>");
    key = replace_root(&key, build, "<build>");
    if let Some(parent) = root.parent() {
        key = replace_root(&key, parent, "<snap>");
    }
    key
}

fn normalized_dir(source_root: &Path, directory: &Path) -> String {
    let posix = |path: &Path| path.display().to_string().replace('\\', "/");
    let dir = posix(directory);
    for (base, tag) in [
        (source_root, ""),
        (source_root.parent().unwrap_or(source_root), "<snap>/"),
    ] {
        let want = posix(base).trim_end_matches('/').to_string();
        if dir.eq_ignore_ascii_case(&want) {
            return tag.trim_end_matches('/').to_string();
        }
        if dir.len() > want.len()
            && dir[..want.len()].eq_ignore_ascii_case(&want)
            && dir[want.len()..].starts_with('/')
        {
            return format!("{}{}", tag, dir[want.len() + 1..].replace('\\', "/"));
        }
    }
    dir
}

fn replace_root(text: &str, root: &Path, replacement: &str) -> String {
    let mut out = text.to_string();
    for variant in [
        root.display().to_string(),
        root.display().to_string().replace('\\', "/"),
    ] {
        if variant.is_empty() {
            continue;
        }
        out = replace_ci(&out, &variant, replacement);
    }
    out
}

fn replace_ci(text: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() {
        return text.to_string();
    }
    let haystack = text.to_ascii_lowercase();
    let needle_lower = needle.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(found) = haystack[at..].find(&needle_lower) {
        let start = at + found;
        out.push_str(&text[at..start]);
        out.push_str(replacement);
        at = start + needle_lower.len();
    }
    out.push_str(&text[at..]);
    out
}

fn extract_selected(
    database: &CppCompileDatabase,
    selected: &[SelectedContext<'_>],
) -> Result<Vec<CppIncludeEdge>, CppIncludeError> {
    let mut edges: BTreeMap<(String, String, String, u32, u32), CppIncludeEdge> = BTreeMap::new();
    for selected in selected {
        for edge in extract_for_context(database.source_root(), selected.ctx, &selected.config_key)?
        {
            let key = (
                edge.from.clone(),
                edge.to.clone(),
                edge.config_signature.clone(),
                edge.line,
                edge.column,
            );
            edges.entry(key).or_insert(edge);
        }
    }
    Ok(edges.into_values().collect())
}

/// Direct-edge evidence for one compile context: the translation
/// unit run plus one standalone run per in-boundary file it
/// reaches (closure), each run contributing every hierarchy edge
/// whose ends both lie in the boundary.
fn extract_for_context(
    source_root: &Path,
    ctx: &CompileContext,
    config_key: &str,
) -> Result<Vec<CppIncludeEdge>, CppIncludeError> {
    let config = config_key.to_string();
    let _tu_rel = repo_relative(source_root, &ctx.source_file).ok_or_else(|| {
        CppIncludeError::Extraction {
            source: ctx.source_file.display().to_string(),
            config: config.clone(),
            reason: "translation unit lies outside the snapshot source root".to_string(),
        }
    })?;
    let mut edges: BTreeMap<(String, String, u32, u32), CppIncludeEdge> = BTreeMap::new();
    let mut directives_cache: BTreeMap<PathBuf, Vec<Directive>> = BTreeMap::new();
    let mut queued: BTreeSet<PathBuf> = BTreeSet::new();
    let mut queue: VecDeque<PathBuf> = VecDeque::new();
    queued.insert(ctx.source_file.clone());
    queue.push_back(ctx.source_file.clone());

    while let Some(main_file) = queue.pop_front() {
        let hierarchy = run_extraction(ctx, &main_file, &config)?;
        let entries = parse_hierarchy(&hierarchy);
        let mut used: BTreeMap<PathBuf, BTreeSet<usize>> = BTreeMap::new();
        let mut stack: Vec<(u32, PathBuf)> = Vec::new();
        for (depth, raw) in entries {
            let child = resolve_reported(&ctx.directory, &raw);
            if repo_relative(source_root, &child).is_some() && queued.insert(child.clone()) {
                queue.push_back(child.clone());
            }
            while stack
                .last()
                .is_some_and(|(top_depth, _)| *top_depth >= depth)
            {
                stack.pop();
            }
            let parent = if depth <= 1 {
                main_file.clone()
            } else {
                match stack.last() {
                    Some((_, path)) => path.clone(),
                    None => main_file.clone(),
                }
            };
            stack.push((depth, child.clone()));

            let (Some(from_rel), Some(to_rel)) = (
                repo_relative(source_root, &parent),
                repo_relative(source_root, &child),
            ) else {
                continue;
            };
            let directives = directives_for(&mut directives_cache, &parent, &from_rel)?;
            let used_here = used.entry(parent.clone()).or_default();
            let Some(slot) = match_directive(&directives, used_here, &parent, &child) else {
                return Err(CppIncludeError::MissingSpan {
                    path: from_rel.clone(),
                    from: from_rel,
                    to: to_rel,
                    config: config.clone(),
                });
            };
            used_here.insert(slot);
            let directive = &directives[slot];
            let edge = CppIncludeEdge {
                from: from_rel.clone(),
                to: to_rel,
                path: from_rel,
                line: directive.line,
                column: directive.column,
                end_line: directive.line,
                end_column: directive.end_column,
                config_signature: config.clone(),
            };
            let key = (edge.from.clone(), edge.to.clone(), edge.line, edge.column);
            edges.entry(key).or_insert(edge);
        }
    }
    Ok(edges.into_values().collect())
}

fn directives_for(
    cache: &mut BTreeMap<PathBuf, Vec<Directive>>,
    path: &Path,
    rel: &str,
) -> Result<Vec<Directive>, CppIncludeError> {
    if let Some(found) = cache.get(path) {
        return Ok(found.clone());
    }
    let text = fs::read_to_string(path).map_err(|err| CppIncludeError::Unreadable {
        path: rel.to_string(),
        reason: err.to_string(),
    })?;
    let parsed = directives_in(&text);
    cache.insert(path.to_path_buf(), parsed.clone());
    Ok(parsed)
}

/// Run the probed compiler for one main file under one context
/// and return its header-hierarchy (`-H`) text from stderr. The
/// source argument of the context is replaced by `main_file`;
/// standalone header runs add `-x c++-header`. A non-zero exit
/// is failed evidence, never an empty hierarchy.
fn run_extraction(
    ctx: &CompileContext,
    main_file: &Path,
    config_key: &str,
) -> Result<String, CppIncludeError> {
    let source_label = main_file.display().to_string();
    let fail = |reason: String| CppIncludeError::Extraction {
        source: source_label.clone(),
        config: config_key.to_string(),
        reason,
    };
    let mut argv: Vec<OsString> = ctx.downstream_arguments();
    argv.pop();
    argv.push(OsString::from(main_file.as_os_str()));
    if main_file != ctx.source_file {
        let source_at = argv.len() - 1;
        argv.insert(source_at, OsString::from("c++-header"));
        argv.insert(source_at, OsString::from("-x"));
    }
    argv.insert(1, OsString::from("-H"));
    argv.insert(1, OsString::from("-E"));
    let output = Command::new(&argv[0])
        .args(&argv[1..])
        .current_dir(&ctx.directory)
        .stdout(std::process::Stdio::null())
        .output()
        .map_err(|err| fail(format!("probed compiler cannot run: {err}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("no diagnostic output")
            .trim()
            .to_string();
        return Err(fail(format!("compiler exited {}: {detail}", output.status)));
    }
    Ok(String::from_utf8_lossy(&output.stderr).into_owned())
}

/// Parse `-H` lines (dot depth, space, reported path); ignore the rest.
fn parse_hierarchy(text: &str) -> Vec<(u32, PathBuf)> {
    let mut entries = Vec::new();
    for line in text.lines() {
        let dots = line.bytes().take_while(|byte| *byte == b'.').count();
        if dots == 0 {
            continue;
        }
        let Some(rest) = line[dots..].strip_prefix(' ') else {
            continue;
        };
        let reported = rest.trim();
        if reported.is_empty() {
            continue;
        }
        entries.push((dots as u32, PathBuf::from(reported)));
    }
    entries
}

/// Resolve a path as the compiler reported it: canonical when
/// it exists, else lexical against the context directory.
fn resolve_reported(directory: &Path, reported: &Path) -> PathBuf {
    let joined = if reported.is_absolute() {
        reported.to_path_buf()
    } else {
        directory.join(reported)
    };
    match fs::canonicalize(&joined) {
        Ok(canonical) => strip_verbatim(canonical),
        Err(_) => resolve_against(directory, reported),
    }
}

/// Repo-relative POSIX form of an in-boundary path.
fn repo_relative(source_root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(source_root).ok()?;
    let mut segments = Vec::new();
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

fn path_from_posix(rel: &str) -> PathBuf {
    rel.split('/').collect()
}

/// One `#include` directive line in a file: its span and its
/// literal spelling (`"..."` or `<...>`), or `None` when the
/// directive names the header through a macro.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Directive {
    line: u32,
    column: u32,
    end_column: u32,
    spelling: Option<String>,
}

fn directives_in(text: &str) -> Vec<Directive> {
    let mut directives = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if let Some(directive) = parse_directive(line, (index + 1) as u32) {
            directives.push(directive);
        }
    }
    directives
}

fn parse_directive(line: &str, line_no: u32) -> Option<Directive> {
    let chars: Vec<char> = line.chars().collect();
    let mut at = 0;
    while at < chars.len() && (chars[at] == ' ' || chars[at] == '\t') {
        at += 1;
    }
    if at >= chars.len() || chars[at] != '#' {
        return None;
    }
    let column = (at + 1) as u32;
    at += 1;
    while at < chars.len() && (chars[at] == ' ' || chars[at] == '\t') {
        at += 1;
    }
    let word_start = at;
    while at < chars.len() && (chars[at].is_ascii_alphanumeric() || chars[at] == '_') {
        at += 1;
    }
    let word: String = chars[word_start..at].iter().collect();
    if word != "include" && word != "include_next" {
        return None;
    }
    if at < chars.len()
        && chars[at] != ' '
        && chars[at] != '\t'
        && chars[at] != '"'
        && chars[at] != '<'
    {
        return None;
    }
    while at < chars.len() && (chars[at] == ' ' || chars[at] == '\t') {
        at += 1;
    }
    let spelling = if at < chars.len() && (chars[at] == '"' || chars[at] == '<') {
        let close = if chars[at] == '"' { '"' } else { '>' };
        let start = at + 1;
        let mut end = start;
        while end < chars.len() && chars[end] != close {
            end += 1;
        }
        if end >= chars.len() {
            return None;
        }
        Some(chars[start..end].iter().collect::<String>())
    } else {
        None
    };
    Some(Directive {
        line: line_no,
        column,
        end_column: (chars.len() + 1) as u32,
        spelling,
    })
}

/// Index of the next unused literal directive in `includer`
/// whose spelling resolves to `target`: either the spelling
/// resolved against the includer's directory equals the target,
/// or the spelling's segments are a suffix of the target's
/// (the search-path case, where the context's `-I` directories
/// did the resolving and the compiler already reported the
/// answer). Computed includes never match.
fn match_directive(
    directives: &[Directive],
    used: &BTreeSet<usize>,
    includer: &Path,
    target: &Path,
) -> Option<usize> {
    let target_segments = segments_of(target);
    let includer_dir = includer.parent().unwrap_or(Path::new(""));
    let mut reusable: Option<usize> = None;
    for (index, directive) in directives.iter().enumerate() {
        let Some(spelling) = &directive.spelling else {
            continue;
        };
        if !spelling_resolves(spelling, includer_dir, &target_segments) {
            continue;
        }
        if !used.contains(&index) {
            return Some(index);
        }
        reusable = reusable.or(Some(index));
    }
    // A repeated inclusion through the same directive keeps
    // that directive's span.
    reusable
}

fn spelling_resolves(spelling: &str, includer_dir: &Path, target_segments: &[String]) -> bool {
    // Suffix form: "x.h" found through a search path, or
    // "sub/x.h" relative to any ancestor of the target.
    let spelling_segments: Vec<String> = spelling
        .replace('\\', "/")
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .map(|segment| segment.to_string())
        .collect();
    if !spelling_segments.is_empty()
        && spelling_segments.len() <= target_segments.len()
        && spelling_segments
            .iter()
            .zip(target_segments[target_segments.len() - spelling_segments.len()..].iter())
            .all(|(want, got)| segment_equal(want, got))
    {
        return true;
    }
    // Resolved form: "../x.h" relative to the includer, which a
    // suffix test cannot see through.
    let resolved = resolve_against(includer_dir, Path::new(spelling));
    let resolved_segments = segments_of(&resolved);
    resolved_segments.len() == target_segments.len()
        && resolved_segments
            .iter()
            .zip(target_segments.iter())
            .all(|(left, right)| segment_equal(left, right))
}

fn segments_of(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

fn segment_equal(left: &str, right: &str) -> bool {
    if cfg!(windows) {
        left.eq_ignore_ascii_case(right)
    } else {
        left == right
    }
}

/// Apply the shared ratchet per compile configuration. Edges
/// of different configurations never share a graph: the base
/// edges consulted for a head edge are only those extracted
/// under the same configuration signature.
fn evaluate_edges(
    base_edges: &[CppIncludeEdge],
    head_edges: &[CppIncludeEdge],
    binding: &ImportCycleBinding<'_>,
) -> Result<Vec<CppIncludeFinding>, CppIncludeError> {
    let mut base_by_config: BTreeMap<&str, Vec<ImportEdge>> = BTreeMap::new();
    for edge in base_edges {
        base_by_config
            .entry(edge.config_signature.as_str())
            .or_default()
            .push(to_import_edge(edge));
    }
    let mut head_by_config: BTreeMap<&str, Vec<ImportEdge>> = BTreeMap::new();
    for edge in head_edges {
        head_by_config
            .entry(edge.config_signature.as_str())
            .or_default()
            .push(to_import_edge(edge));
    }
    let mut findings = Vec::new();
    for (config, head) in &head_by_config {
        let base: &[ImportEdge] = base_by_config.get(config).map(Vec::as_slice).unwrap_or(&[]);
        let judged = import_cycles::check(base, head, binding).map_err(|err| {
            CppIncludeError::Extraction {
                source: "include graph".to_string(),
                config: (*config).to_string(),
                reason: err.to_string(),
            }
        })?;
        findings.extend(judged.into_iter().map(|finding| CppIncludeFinding {
            config_signature: (*config).to_string(),
            finding,
        }));
    }
    findings.sort_by_key(|finding| {
        (
            finding.config_signature.clone(),
            finding.finding.path.clone(),
            finding.finding.line,
            finding.finding.column,
        )
    });
    Ok(findings)
}

fn to_import_edge(edge: &CppIncludeEdge) -> ImportEdge {
    let mut converted = ImportEdge::new(
        edge.from.clone(),
        edge.to.clone(),
        edge.path.clone(),
        edge.line,
        edge.column,
    );
    converted.end_line = edge.end_line;
    converted.end_column = edge.end_column;
    converted
}

#[cfg(test)]
#[path = "cpp_include_graph_tests.rs"]
mod tests;
