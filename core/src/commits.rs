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
    let mut list = crate::gitx::log(path, branch, limit)?;
    unify_names(&mut list);
    if list
        .iter()
        .any(|c| c.authors.iter().any(|a| !a.trim().contains(' ')))
    {
        full_names(&mut list, &repo_names(path));
    }
    Ok(list)
}

/// The commits of `branch` (a full ref like "refs/heads/main", or HEAD's
/// branch when None) that its upstream does not have, as of the last fetch.
/// None when there is no upstream or HEAD is detached.
#[must_use]
pub fn unpushed(path: &Path, branch: Option<&str>, limit: usize) -> Option<crate::Unpushed> {
    crate::gitx::unpushed(path, branch, limit)
}

/// The tag names of each of `commits` that has a tag, by sha. Tags on other
/// commits are left out.
#[must_use]
pub fn tags(path: &Path, commits: &[Commit]) -> std::collections::HashMap<String, Vec<String>> {
    let shas: std::collections::HashSet<&str> = commits.iter().map(|c| c.sha.as_str()).collect();
    crate::gitx::tags(path, &shas)
}

/// How far back the main history is read for people's full names.
const NAME_DEPTH: usize = 2000;

/// Full names by email, from the repository's main history. A branch where
/// someone only committed from a web editor ("annlee") then still shows "Ann Lee".
/// Cached per repository and HEAD, so it is read once per new commit.
fn repo_names(path: &Path) -> std::sync::Arc<std::collections::HashMap<String, String>> {
    type Cache = std::collections::HashMap<
        std::path::PathBuf,
        (
            String,
            std::sync::Arc<std::collections::HashMap<String, String>>,
        ),
    >;
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Cache>> = std::sync::OnceLock::new();
    let head = crate::gitx::log(path, None, 1)
        .ok()
        .and_then(|l| l.into_iter().next())
        .map(|c| c.sha)
        .unwrap_or_default();
    let cache = CACHE.get_or_init(Default::default);
    if let Ok(cache) = cache.lock()
        && let Some((seen, names)) = cache.get(path)
        && *seen == head
    {
        return names.clone();
    }
    let Ok(mut history) = crate::gitx::log(path, None, NAME_DEPTH) else {
        return std::sync::Arc::default();
    };
    unify_names(&mut history);
    let mut names = std::collections::HashMap::new();
    for c in &history {
        for (name, email) in c.authors.iter().zip(&c.emails) {
            if name.trim().contains(' ') {
                names
                    .entry(email.to_lowercase())
                    .or_insert_with(|| name.clone());
            }
        }
    }
    let names = std::sync::Arc::new(names);
    if let Ok(mut cache) = cache.lock() {
        cache.insert(path.to_path_buf(), (head, names.clone()));
    }
    names
}

/// A noreply address is not one person's: every Claude model signs with
/// noreply@anthropic.com. GitHub's own ("1+ann@users.noreply.github.com") are.
fn is_shared(email: &str) -> bool {
    let local = email.split('@').next().unwrap_or_default().trim();
    local.eq_ignore_ascii_case("noreply") || local.eq_ignore_ascii_case("no-reply")
}

/// Replaces a login-style name (no space) with the full name known for its email.
pub fn full_names(list: &mut [Commit], known: &std::collections::HashMap<String, String>) {
    for c in list.iter_mut() {
        for (name, email) in c.authors.iter_mut().zip(&c.emails) {
            if !name.trim().contains(' ')
                && !is_shared(email)
                && let Some(full) = known.get(&email.to_lowercase())
            {
                name.clone_from(full);
            }
        }
    }
}

/// Gives each email one name: a person who committed as "Ann Lee" and as
/// "annlee" (from a web editor, say) shows as "Ann Lee" everywhere.
/// A full name with a space wins, then the most used one. Names behind a
/// shared noreply address stay as written.
pub fn unify_names(list: &mut [Commit]) {
    let mut seen: std::collections::HashMap<String, Vec<(String, usize)>> =
        std::collections::HashMap::new();
    for c in list.iter() {
        for (name, email) in c.authors.iter().zip(&c.emails) {
            if is_shared(email) {
                continue;
            }
            let names = seen.entry(email.to_lowercase()).or_default();
            match names.iter_mut().find(|(n, _)| n == name) {
                Some((_, count)) => *count += 1,
                None => names.push((name.clone(), 1)),
            }
        }
    }
    let best: std::collections::HashMap<String, String> = seen
        .into_iter()
        .filter(|(_, names)| names.len() > 1)
        .filter_map(|(email, names)| {
            let name = names
                .into_iter()
                .max_by_key(|(n, count)| (n.trim().contains(' '), *count))?
                .0;
            Some((email, name))
        })
        .collect();
    if best.is_empty() {
        return;
    }
    for c in list.iter_mut() {
        for (name, email) in c.authors.iter_mut().zip(&c.emails) {
            if let Some(b) = best.get(&email.to_lowercase()) {
                name.clone_from(b);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(author: &str, email: &str) -> Commit {
        Commit {
            sha: String::new(),
            short_sha: String::new(),
            kind: None,
            scope: None,
            subject: String::new(),
            authors: vec![author.to_owned()],
            emails: vec![email.to_owned()],
            time: 0,
            body: String::new(),
            is_merge: false,
        }
    }

    #[test]
    fn a_login_takes_the_full_name_known_elsewhere() {
        let mut list = vec![
            commit("annlee", "ann@example.org"),
            commit("bo", "bo@example.org"),
        ];
        let known =
            std::collections::HashMap::from([("ann@example.org".to_owned(), "Ann Lee".to_owned())]);
        full_names(&mut list, &known);
        let names: Vec<&str> = list.iter().map(|c| c.authors[0].as_str()).collect();
        assert_eq!(names, ["Ann Lee", "bo"]);
    }

    #[test]
    fn one_name_per_email() {
        let mut list = vec![
            commit("annlee", "ann@example.org"),
            commit("Ann Lee", "ann@example.org"),
            commit("annlee", "Ann@Example.org"),
            commit("bo", "bo@example.org"),
        ];
        unify_names(&mut list);
        let names: Vec<&str> = list.iter().map(|c| c.authors[0].as_str()).collect();
        assert_eq!(names, ["Ann Lee", "Ann Lee", "Ann Lee", "bo"]);
    }

    #[test]
    fn names_behind_a_noreply_address_stay_apart() {
        let mut list = vec![
            commit("Claude Opus 5.6", "noreply@anthropic.com"),
            commit("Claude Opus 4.7", "noreply@anthropic.com"),
            commit("Claude Opus 4.7", "noreply@anthropic.com"),
            commit("Claude", "noreply@anthropic.com"),
            commit("annlee", "1+annlee@users.noreply.github.com"),
            commit("Ann Lee", "1+annlee@users.noreply.github.com"),
        ];
        unify_names(&mut list);
        let known = std::collections::HashMap::from([(
            "noreply@anthropic.com".to_owned(),
            "Claude Opus 4.7".to_owned(),
        )]);
        full_names(&mut list, &known);
        let names: Vec<&str> = list.iter().map(|c| c.authors[0].as_str()).collect();
        assert_eq!(
            names,
            [
                "Claude Opus 5.6",
                "Claude Opus 4.7",
                "Claude Opus 4.7",
                "Claude",
                "Ann Lee",
                "Ann Lee"
            ]
        );
    }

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
