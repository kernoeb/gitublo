use std::path::Path;

use crate::{Commit, Error};

/// The parts of a conventional commit subject: `type(scope)!: subject`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conventional {
    pub kind: Option<String>,
    pub scope: Option<String>,
    pub breaking: bool,
    pub subject: String,
}

/// Splits a subject line into its conventional commit parts.
///
/// A subject without a valid `type: ` prefix comes back whole, with `kind` None.
#[must_use]
pub fn parse_conventional(line: &str) -> Conventional {
    let plain = || Conventional {
        kind: None,
        scope: None,
        breaking: false,
        subject: line.trim().to_string(),
    };
    let Some(colon) = line.find(": ") else {
        return plain();
    };
    let head = &line[..colon];
    let (head, breaking) = match head.strip_suffix('!') {
        Some(h) => (h, true),
        None => (head, false),
    };
    let (kind, scope) = match head.find('(') {
        Some(open) => {
            let Some(inner) = head[open + 1..].strip_suffix(')') else {
                return plain();
            };
            if inner.is_empty() || inner.contains(['(', ')']) {
                return plain();
            }
            (&head[..open], Some(inner.trim().to_string()))
        }
        None => (head, None),
    };
    if kind.is_empty()
        || !kind
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return plain();
    }
    let subject = line[colon + 2..].trim();
    if subject.is_empty() {
        return plain();
    }
    Conventional {
        kind: Some(kind.to_ascii_lowercase()),
        scope,
        breaking,
        subject: subject.to_string(),
    }
}

/// Returns the names from `Co-Authored-By:` trailers, in order, without the email.
#[must_use]
pub fn co_authors(body: &str) -> Vec<String> {
    co_author_entries(body)
        .into_iter()
        .map(|(n, _)| n)
        .collect()
}

/// The name and email of each `Co-Authored-By:` trailer, in order. The email
/// is empty when the trailer has none.
#[must_use]
pub fn co_author_entries(body: &str) -> Vec<(String, String)> {
    body.lines()
        .filter_map(|l| {
            let l = l.trim();
            let (key, value) = l.split_once(':')?;
            if !key.trim().eq_ignore_ascii_case("co-authored-by") {
                return None;
            }
            let (name, email) = match value.find('<') {
                Some(i) => {
                    let rest = &value[i + 1..];
                    let email = rest.split('>').next().unwrap_or_default();
                    (&value[..i], email.trim())
                }
                None => (value, ""),
            };
            let name = name.trim();
            (!name.is_empty()).then(|| (name.to_string(), email.to_string()))
        })
        .collect()
}

/// Lists commits, newest first by commit time.
///
/// `branch` is any revision git accepts ("main", "origin/main", a sha). None means HEAD.
/// An empty repository gives an empty list.
///
/// # Errors
///
/// When the repository cannot be opened or `branch` names no commit.
pub fn commits(path: &Path, branch: Option<&str>, limit: usize) -> Result<Vec<Commit>, Error> {
    crate::gitx::log(path, branch, limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conventional_forms() {
        let c = parse_conventional("feat(api)!: drop v1");
        assert_eq!(c.kind.as_deref(), Some("feat"));
        assert_eq!(c.scope.as_deref(), Some("api"));
        assert!(c.breaking);
        assert_eq!(c.subject, "drop v1");

        let c = parse_conventional("fix: handle empty repo");
        assert_eq!(
            (c.kind.as_deref(), c.scope, c.breaking),
            (Some("fix"), None, false)
        );
        assert_eq!(c.subject, "handle empty repo");

        let c = parse_conventional("chore!: bump");
        assert!(c.breaking);
        assert_eq!(c.kind.as_deref(), Some("chore"));

        for plain in [
            "Merge branch 'x' into 'master'",
            "WIP",
            "fix:no space",
            "(scope): x",
            "a b: c",
            "fix(): x",
        ] {
            let c = parse_conventional(plain);
            assert_eq!(c.kind, None, "{plain}");
            assert_eq!(c.subject, plain);
        }
    }

    #[test]
    fn co_author_names_in_order() {
        let body = "Body text.\n\nCo-Authored-By: Claude Opus <noreply@anthropic.com>\nco-authored-by: Jane Doe <jane@x.org>\nSigned-off-by: Bob <b@x>\n";
        assert_eq!(co_authors(body), vec!["Claude Opus", "Jane Doe"]);
        assert_eq!(
            co_author_entries(body)[1],
            ("Jane Doe".to_string(), "jane@x.org".to_string())
        );
        assert_eq!(
            co_author_entries("Co-authored-by: No Mail"),
            vec![("No Mail".to_string(), String::new())]
        );
    }
}
