use super::ScopeError;
use sha2::{Digest, Sha256};

/// SHA-256 (lowercase hex) of the UTF-8/LF bytes of one plan section:
/// from its heading line up to, not including, the next heading of the
/// same or higher level. `section` may be heading text (`Task scope`)
/// or a full ATX heading (`## Task scope`).
pub fn plan_section_hash(plan_text: &str, section: &str) -> Result<String, ScopeError> {
    let wanted = normalize_section(section);
    if wanted.is_empty() {
        return Err(ScopeError::invalid("empty section heading"));
    }
    let normalized = plan_text.replace("\r\n", "\n").replace('\r', "\n");
    let headings = collect_headings(&normalized);
    let mut matches = headings.iter().filter(|h| h.text == wanted);
    let Some(found) = matches.next() else {
        return Err(ScopeError::SectionNotFound(wanted));
    };
    if matches.next().is_some() {
        return Err(ScopeError::AmbiguousSection(wanted));
    }
    let end = headings
        .iter()
        .find(|h| h.start > found.start && h.level <= found.level)
        .map_or(normalized.len(), |h| h.start);
    let digest = Sha256::digest(&normalized.as_bytes()[found.start..end]);
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

struct Heading {
    level: usize,
    text: String,
    start: usize,
}

fn collect_headings(text: &str) -> Vec<Heading> {
    let mut headings = Vec::new();
    let mut fence: Option<u8> = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let marker = trimmed.as_bytes()[0];
            fence = match fence {
                None => Some(marker),
                Some(m) if m == marker => None,
                keep => keep,
            };
        } else if fence.is_none() {
            if let Some((level, text)) = parse_atx_heading(line) {
                headings.push(Heading {
                    level,
                    text,
                    start: offset,
                });
            }
        }
        offset += line.len();
    }
    headings
}

/// Parse an ATX heading line into (level, text without closing hashes).
fn parse_atx_heading(line: &str) -> Option<(usize, String)> {
    let level = line.bytes().take_while(|b| *b == b'#').count();
    if level == 0 || level > 6 {
        return None;
    }
    let rest = &line[level..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t', '\n', '\r']) {
        return None;
    }
    Some((level, heading_text(rest)))
}

fn heading_text(rest: &str) -> String {
    let trimmed = rest.trim_end_matches(['\n', '\r']).trim_end();
    // A closing run of hashes preceded by whitespace is not part of the text.
    let core = trimmed.trim_end_matches('#');
    let core = if core.len() < trimmed.len() && core.ends_with([' ', '\t']) {
        core.trim_end()
    } else {
        trimmed
    };
    core.trim().to_string()
}

fn normalize_section(section: &str) -> String {
    let trimmed = section.trim();
    if trimmed.starts_with('#') {
        parse_atx_heading(trimmed).map_or_else(
            || trimmed.trim_start_matches('#').trim().to_string(),
            |(_, t)| t,
        )
    } else {
        trimmed.to_string()
    }
}
