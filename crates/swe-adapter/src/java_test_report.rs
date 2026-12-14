//! Strict reading of one Surefire XML report.
//!
//! Surefire writes one `TEST-<class>.xml` per executed test
//! class under the module's `target/surefire-reports`. A report
//! is evidence only when it parses completely: the suite name
//! must match the file, the suite counters must be present and
//! numeric, and the counters must agree with the `<testcase>`
//! elements and their failure/error/skipped children. Anything
//! less is malformed evidence, never a zero.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// Read the fresh `TEST-*.xml` reports from a module's default
/// reports directory, sorted by file name. A missing directory
/// is an empty set (the evaluator decides whether the console
/// payload completes without reports); unreadable or non-UTF-8
/// reports are failures.
pub(crate) fn read_reports(
    module_dir: &Path,
    module: &str,
) -> Result<Vec<(String, String, String)>, String> {
    let reports_dir = module_dir.join("target").join("surefire-reports");
    let entries = match fs::read_dir(&reports_dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => {
            return Err(format!(
                "could not list surefire reports in {}: {err}",
                reports_dir.display()
            ));
        }
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|err| {
            format!(
                "could not list surefire reports in {}: {err}",
                reports_dir.display()
            )
        })?;
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("TEST-") && name.ends_with(".xml") {
            names.push(name);
        }
    }
    names.sort();
    let prefix = if module.is_empty() {
        String::new()
    } else {
        format!("{module}/")
    };
    let mut reports = Vec::new();
    for name in names {
        let path = reports_dir.join(&name);
        let bytes = fs::read(&path)
            .map_err(|err| format!("could not read surefire report '{name}': {err}"))?;
        let content = String::from_utf8(bytes)
            .map_err(|_| format!("surefire report '{name}' is not valid UTF-8"))?;
        reports.push((
            name.clone(),
            content,
            format!("{prefix}target/surefire-reports/{name}"),
        ));
    }
    Ok(reports)
}

/// One parsed Surefire suite: the executed class and its
/// counters, taken from the suite attributes after they were
/// checked against its testcase elements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurefireClassReport {
    pub name: String,
    pub tests: usize,
    pub failures: usize,
    pub errors: usize,
    pub skipped: usize,
}

/// Parse one `TEST-<class>.xml` report. The file name stem must
/// equal the suite `name` attribute, every suite counter must
/// be present, and the counters must agree with the testcase
/// elements (count, and failure/error/skipped children).
pub fn parse_surefire_report(
    file_name: &str,
    content: &str,
) -> Result<SurefireClassReport, String> {
    let stem = file_name
        .strip_prefix("TEST-")
        .and_then(|rest| rest.strip_suffix(".xml"))
        .filter(|stem| {
            !stem.is_empty() && !stem.contains(['/', '\\']) && !stem.chars().any(char::is_control)
        })
        .ok_or_else(|| format!("surefire report file '{file_name}' is not TEST-<class>.xml"))?;
    let tag_start = content
        .find("<testsuite")
        .filter(|start| {
            content[*start + "<testsuite".len()..]
                .chars()
                .next()
                .is_some_and(|c| c.is_whitespace() || c == '>')
        })
        .ok_or_else(|| format!("surefire report '{file_name}' has no testsuite element"))?;
    let attrs = parse_attributes(file_name, &content[tag_start..])?;
    let name = required_attr(file_name, &attrs, "name")?;
    if name != stem {
        return Err(format!(
            "surefire report '{file_name}' suite name '{name}' does not match its file"
        ));
    }
    let tests = required_count(file_name, &attrs, "tests")?;
    let failures = required_count(file_name, &attrs, "failures")?;
    let errors = required_count(file_name, &attrs, "errors")?;
    let skipped = required_count(file_name, &attrs, "skipped")?;
    let (cases, case_failures, case_errors, case_skipped) = count_testcases(file_name, content)?;
    if cases != tests
        || case_failures != failures
        || case_errors != errors
        || case_skipped != skipped
    {
        return Err(format!(
            "surefire report '{file_name}' counters \
             (tests={tests}, failures={failures}, errors={errors}, skipped={skipped}) \
             disagree with its testcase elements \
             (tests={cases}, failures={case_failures}, errors={case_errors}, skipped={case_skipped})"
        ));
    }
    Ok(SurefireClassReport {
        name: name.to_string(),
        tests,
        failures,
        errors,
        skipped,
    })
}

fn required_attr<'a>(
    file_name: &str,
    attrs: &'a BTreeMap<String, String>,
    key: &str,
) -> Result<&'a str, String> {
    attrs
        .get(key)
        .map(String::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("surefire report '{file_name}' has no usable '{key}' attribute"))
}

fn required_count(
    file_name: &str,
    attrs: &BTreeMap<String, String>,
    key: &str,
) -> Result<usize, String> {
    let raw = required_attr(file_name, attrs, key)?;
    raw.parse::<usize>().map_err(|_| {
        format!("surefire report '{file_name}' attribute '{key}' is not a count: '{raw}'")
    })
}

/// Parse the attributes of the opening tag at the start of
/// `text` (which begins with `<testsuite`). Only `key="value"`
/// pairs are accepted; duplicates and unterminated values are
/// malformed.
fn parse_attributes(file_name: &str, text: &str) -> Result<BTreeMap<String, String>, String> {
    let bytes = text.as_bytes();
    let mut index = "<testsuite".len();
    let mut attrs = BTreeMap::new();
    loop {
        while index < bytes.len() && (bytes[index] as char).is_whitespace() {
            index += 1;
        }
        let Some(&byte) = bytes.get(index) else {
            return Err(format!(
                "surefire report '{file_name}' testsuite tag is unterminated"
            ));
        };
        if byte == b'>' {
            return Ok(attrs);
        }
        if byte == b'/' && bytes.get(index + 1) == Some(&b'>') {
            return Ok(attrs);
        }
        let key_start = index;
        while index < bytes.len()
            && ((bytes[index] as char).is_ascii_alphanumeric()
                || matches!(bytes[index], b'-' | b'_' | b':' | b'.'))
        {
            index += 1;
        }
        if index == key_start {
            return Err(format!(
                "surefire report '{file_name}' has a malformed testsuite attribute"
            ));
        }
        let key = &text[key_start..index];
        while index < bytes.len() && (bytes[index] as char).is_whitespace() {
            index += 1;
        }
        if bytes.get(index) != Some(&b'=') {
            return Err(format!(
                "surefire report '{file_name}' attribute '{key}' has no value"
            ));
        }
        index += 1;
        while index < bytes.len() && (bytes[index] as char).is_whitespace() {
            index += 1;
        }
        let quote = bytes.get(index).copied();
        if !matches!(quote, Some(b'"' | b'\'')) {
            return Err(format!(
                "surefire report '{file_name}' attribute '{key}' value is not quoted"
            ));
        }
        let quote = quote.expect("checked above");
        let value_start = index + 1;
        let value_end = text[value_start..]
            .find(quote as char)
            .map(|offset| value_start + offset)
            .ok_or_else(|| {
                format!("surefire report '{file_name}' attribute '{key}' value is unterminated")
            })?;
        let value = &text[value_start..value_end];
        if attrs.insert(key.to_string(), value.to_string()).is_some() {
            return Err(format!(
                "surefire report '{file_name}' repeats attribute '{key}'"
            ));
        }
        index = value_end + 1;
    }
}

/// Count `testcase` elements and their failure/error/skipped
/// children. A non-self-closing testcase must close; nested
/// child tags are counted inside its segment only.
fn count_testcases(file_name: &str, content: &str) -> Result<(usize, usize, usize, usize), String> {
    let (mut cases, mut failures, mut errors, mut skipped) = (0, 0, 0, 0);
    let mut rest = content;
    while let Some(start) = find_tag(rest, "testcase") {
        cases += 1;
        let after = &rest[start..];
        let Some(close) = after.find('>') else {
            return Err(format!(
                "surefire report '{file_name}' has an unterminated testcase element"
            ));
        };
        let self_closing = after[..close].ends_with('/');
        let segment = if self_closing {
            ""
        } else {
            let body_start = close + 1;
            let Some(end) = after[body_start..]
                .find("</testcase>")
                .map(|offset| body_start + offset)
            else {
                return Err(format!(
                    "surefire report '{file_name}' has an unclosed testcase element"
                ));
            };
            &after[body_start..end]
        };
        failures += count_tag(segment, "failure");
        errors += count_tag(segment, "error");
        skipped += count_tag(segment, "skipped");
        rest = &after[close + 1..];
    }
    Ok((cases, failures, errors, skipped))
}

fn find_tag(text: &str, tag: &str) -> Option<usize> {
    let needle = format!("<{tag}");
    let mut offset = 0;
    while let Some(found) = text[offset..].find(&needle) {
        let start = offset + found;
        let next = text[start + needle.len()..].chars().next();
        if next.is_some_and(|c| c.is_whitespace() || c == '>' || c == '/') {
            return Some(start);
        }
        offset = start + needle.len();
        if offset >= text.len() {
            return None;
        }
    }
    None
}

fn count_tag(text: &str, tag: &str) -> usize {
    let mut count = 0;
    let mut rest = text;
    while let Some(start) = find_tag(rest, tag) {
        count += 1;
        rest = &rest[start + 1..];
    }
    count
}
