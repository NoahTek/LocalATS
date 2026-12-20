use std::path::Path;

/// Sanitize an untrusted filename: strip directory components (both `/` and `\`),
/// `..` sequences, and control characters.
///
/// - When `allow_spaces_parens` is `true`, keeps Unicode alphanumerics, `.`, `-`,
///   `_`, spaces, and parentheses, collapses whitespace, and trims leading/trailing
///   `.` and whitespace.
/// - When `allow_spaces_parens` is `false`, keeps ASCII alphanumerics, `.`, `-`,
///   and `_`, replacing other non-control characters with `'_'`.
///
/// Returns `fallback` if the result is empty, `.`, or `..`.
pub fn sanitize_filename(raw: &str, fallback: &str, allow_spaces_parens: bool) -> String {
    let Some(base) = raw.rsplit(['/', '\\']).find(|s| !s.is_empty()) else {
        return fallback.to_string();
    };

    let without_traversal = base.replace("..", "");

    let result = if allow_spaces_parens {
        let filtered: String = without_traversal
            .chars()
            .filter(|c| {
                !c.is_control()
                    && (c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ' | '(' | ')'))
            })
            .collect();
        let collapsed = filtered.split_whitespace().collect::<Vec<_>>().join(" ");
        collapsed
            .trim_matches(|c: char| c == '.' || c.is_whitespace())
            .to_string()
    } else {
        without_traversal
            .chars()
            .filter(|c| !c.is_control())
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };

    if result.is_empty() || result == "." || result == ".." {
        fallback.to_string()
    } else {
        result
    }
}

/// Return `true` if both `dir` and `path` canonicalize cleanly and `path` lies inside `dir`.
/// Fails closed (returns `false`) if either path cannot be canonicalized.
pub fn is_in_dir(path: &Path, dir: &Path) -> bool {
    let Ok(canonical_dir) = dir.canonicalize() else {
        return false;
    };
    let Ok(canonical_path) = path.canonicalize() else {
        return false;
    };
    canonical_path.starts_with(&canonical_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn sanitize_filename_strict_mode() {
        assert_eq!(sanitize_filename("../../etc/passwd", "resume", false), "passwd");
        assert_eq!(
            sanitize_filename(r"C:\Users\alice\cv.pdf", "resume", false),
            "cv.pdf"
        );
        assert_eq!(
            sanitize_filename("/tmp/sub/Jane Doe (2025).pdf", "resume", false),
            "Jane_Doe__2025_.pdf"
        );
        assert_eq!(sanitize_filename("foo..bar.pdf", "resume", false), "foobar.pdf");
        assert_eq!(sanitize_filename("a\0b\nc.pdf", "resume", false), "abc.pdf");
        assert_eq!(sanitize_filename("..", "resume", false), "resume");
        assert_eq!(sanitize_filename(".", "resume", false), "resume");
        assert_eq!(sanitize_filename("", "resume", false), "resume");
        assert_eq!(sanitize_filename("/", "resume", false), "resume");
    }

    #[test]
    fn sanitize_filename_spaces_parens_mode() {
        assert_eq!(
            sanitize_filename(
                r"C:\jobs\Senior  Eng (2025)!?.pdf",
                "job_description",
                true
            ),
            "Senior Eng (2025).pdf"
        );
        assert_eq!(
            sanitize_filename("..  .JD\x07 Final. .", "job_description", true),
            "JD Final"
        );
        assert_eq!(sanitize_filename("..", "job_description", true), "job_description");
        assert_eq!(sanitize_filename("...", "job_description", true), "job_description");
        assert_eq!(sanitize_filename("", "job_description", true), "job_description");
        assert_eq!(sanitize_filename("\\", "job_description", true), "job_description");
    }

    #[test]
    fn is_in_dir_checks_canonical_containment() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let other = tempfile::tempdir().expect("create other dir");
        let nested = dir.path().join("sub");
        fs::create_dir_all(&nested).expect("create nested dir");
        let inside = nested.join("file.pdf");
        let outside = other.path().join("file.pdf");
        fs::write(&inside, b"ok").expect("write inside");
        fs::write(&outside, b"no").expect("write outside");

        assert!(is_in_dir(&inside, dir.path()));
        assert!(!is_in_dir(&outside, dir.path()));
        assert!(!is_in_dir(&dir.path().join("missing.pdf"), dir.path()));
        assert!(!is_in_dir(&inside, &dir.path().join("missing_dir")));
    }
}
