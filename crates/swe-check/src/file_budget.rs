//! File-size ratchet over physical line counts.
//!
//! The caller supplies the physical line counts of the base and head
//! blobs for one changed regular text file. New files (including
//! copies) fire at or over the soft cap; existing files fire when
//! they cross into that range or grow while already over it. Lines
//! over the hard cap only change the evidence label: the severity
//! stamped on findings always comes from the caller's binding, so
//! an advisory binding stays advisory at any size.

/// Soft cap: new files must stay under this many physical lines.
pub const SOFT_CAP: u64 = 800;
/// Hard cap: used only to label evidence, never to raise severity.
pub const HARD_CAP: u64 = 1500;

/// Typed rule binding supplied by the caller from the rule catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetBinding<'a> {
    pub rule_id: &'a str,
    pub severity: &'a str,
}

/// Line counts for one changed file: `previous_lines` is the count
/// at the source path in the base tree (`None` for a new file or a
/// base blob that is not countable text), `head_lines` is the count
/// at `path` in the head tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetFileInput {
    pub path: String,
    /// Rename source path, for evidence only.
    pub previous_path: Option<String>,
    pub is_new: bool,
    pub previous_lines: Option<u64>,
    pub head_lines: u64,
}

/// One file-budget finding on a changed file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetFinding {
    pub rule_id: String,
    pub severity: String,
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub message: String,
}

/// Physical line count of `content`: LF and CRLF endings both end a
/// line, a final line without a terminator still counts, and empty
/// content is zero lines.
pub fn count_lines(content: &[u8]) -> u64 {
    if content.is_empty() {
        return 0;
    }
    let terminated = content.iter().filter(|byte| **byte == b'\n').count() as u64;
    if content[content.len() - 1] == b'\n' {
        terminated
    } else {
        terminated + 1
    }
}

/// Whether `content` is countable text: valid UTF-8 without a NUL
/// byte. Anything else (binary data, undecodable bytes) is skipped
/// by the caller rather than counted.
pub fn is_text_blob(content: &[u8]) -> bool {
    !content.contains(&0) && std::str::from_utf8(content).is_ok()
}

/// Judge one changed file against the ratchet, returning a finding
/// when it worsened past the soft cap.
pub fn check_file(input: &BudgetFileInput, binding: &BudgetBinding<'_>) -> Option<BudgetFinding> {
    let head = input.head_lines;
    let (fires, shape) = match input.previous_lines {
        Some(previous) if !input.is_new => {
            let fires = head >= SOFT_CAP && (previous < SOFT_CAP || head > previous);
            let shape = if previous < SOFT_CAP {
                format!(
                    "grew from {previous} to {head} physical lines, crossing the \
                     {SOFT_CAP}-line soft cap"
                )
            } else {
                format!(
                    "grew from {previous} to {head} physical lines; it was already \
                     over the {SOFT_CAP}-line soft cap"
                )
            };
            (fires, shape)
        }
        _ => {
            let fires = head >= SOFT_CAP;
            let shape = format!(
                "new file has {head} physical lines, at or over the \
                 {SOFT_CAP}-line soft cap"
            );
            (fires, shape)
        }
    };
    if !fires {
        return None;
    }
    let renamed = match &input.previous_path {
        Some(previous_path) => format!(" (renamed from {previous_path:?})"),
        None => String::new(),
    };
    let hard_cap = if head > HARD_CAP {
        format!(" (over the {HARD_CAP}-line hard cap; severity stays advisory)")
    } else {
        String::new()
    };
    Some(BudgetFinding {
        rule_id: binding.rule_id.to_string(),
        severity: binding.severity.to_string(),
        path: input.path.clone(),
        line: 1,
        column: 1,
        message: format!(
            "file-budget: file {:?}{renamed} {shape}{hard_cap}",
            input.path
        ),
    })
}

/// Judge every changed file, keeping findings in input order.
pub fn check_files(inputs: &[BudgetFileInput], binding: &BudgetBinding<'_>) -> Vec<BudgetFinding> {
    inputs
        .iter()
        .filter_map(|input| check_file(input, binding))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding() -> BudgetBinding<'static> {
        BudgetBinding {
            rule_id: "DEP-004",
            severity: "advisory",
        }
    }

    fn input(is_new: bool, previous_lines: Option<u64>, head_lines: u64) -> BudgetFileInput {
        BudgetFileInput {
            path: "oversize.txt".to_string(),
            previous_path: None,
            is_new,
            previous_lines,
            head_lines,
        }
    }

    #[test]
    fn count_lines_is_physical_for_lf_crlf_and_unterminated() {
        assert_eq!(count_lines(b""), 0);
        assert_eq!(count_lines(b"\n"), 1);
        assert_eq!(count_lines(b"a\nb\n"), 2);
        assert_eq!(count_lines(b"a\nb"), 2);
        assert_eq!(count_lines(b"a\r\nb\r\n"), 2);
        assert_eq!(count_lines(b"a\r\nb"), 2);
        assert_eq!(count_lines(b"a\n\n"), 2);
        assert_eq!(count_lines(b"no terminator"), 1);
    }

    #[test]
    fn text_blob_rejects_nul_and_non_utf8() {
        assert!(is_text_blob(b"budget row\r\n"));
        assert!(!is_text_blob(b"a\0b\n"));
        assert!(!is_text_blob(&[0xff, b'\n']));
    }

    #[test]
    fn new_file_fires_at_soft_cap_only() {
        assert!(check_file(&input(true, None, 799), &binding()).is_none());
        let fired = check_file(&input(true, None, 800), &binding()).expect("800 fires");
        assert_eq!(fired.rule_id, "DEP-004");
        assert_eq!(fired.severity, "advisory");
        assert_eq!(fired.path, "oversize.txt");
        assert!(fired.message.contains("800"), "{}", fired.message);
        // A copy is a new file even when a source path is known.
        let mut copy = input(true, Some(3), 800);
        copy.previous_path = Some("source.txt".to_string());
        assert!(check_file(&copy, &binding()).is_some());
    }

    #[test]
    fn existing_file_fires_crossing_or_growing_over_cap() {
        // In-cap file crossing to the cap boundary.
        assert!(check_file(&input(false, Some(799), 800), &binding()).is_some());
        assert!(check_file(&input(false, Some(700), 799), &binding()).is_none());
        // Exactly at the cap, any growth fires; standing still does not.
        assert!(check_file(&input(false, Some(800), 800), &binding()).is_none());
        assert!(check_file(&input(false, Some(800), 801), &binding()).is_some());
        // Over-cap files fire only on growth.
        assert!(check_file(&input(false, Some(1501), 1501), &binding()).is_none());
        assert!(check_file(&input(false, Some(1501), 1500), &binding()).is_none());
        let fired = check_file(&input(false, Some(1501), 1502), &binding()).expect("growth fires");
        assert!(fired.message.contains("1501"), "{}", fired.message);
        assert!(fired.message.contains("1502"), "{}", fired.message);
        assert!(fired.message.contains("hard cap"), "{}", fired.message);
        assert_eq!(fired.severity, "advisory");
    }

    #[test]
    fn hard_cap_label_never_raises_severity() {
        let fired = check_file(&input(true, None, 1501), &binding()).expect("fires");
        assert!(fired.message.contains("hard cap"), "{}", fired.message);
        assert_eq!(fired.severity, "advisory");
        let under = check_file(&input(true, None, 1500), &binding()).expect("fires");
        assert!(!under.message.contains("hard cap"), "{}", under.message);
    }

    #[test]
    fn rename_evidence_names_source_path() {
        let mut renamed = input(false, Some(900), 901);
        renamed.path = "renamed.txt".to_string();
        renamed.previous_path = Some("original.txt".to_string());
        let fired = check_file(&renamed, &binding()).expect("growth fires");
        assert!(fired.message.contains("original.txt"), "{}", fired.message);
        // A pure rename without growth does not fire.
        assert!(check_file(&input(false, Some(900), 900), &binding()).is_none());
    }

    #[test]
    fn check_files_keeps_only_firing_files() {
        let inputs = vec![
            input(true, None, 10),
            input(false, Some(1501), 1502),
            input(false, Some(1501), 1501),
        ];
        let findings = check_files(&inputs, &binding());
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].severity, "advisory");
    }
}
