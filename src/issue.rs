//! The issue a branch works on: a key such as `SHOP-142` in the branch name,
//! the merge request's title or its description, or a `#123` of the forge.

use gitublo_core::{MergeRequest, Remote, RemoteKind};

/// An issue to open: what the button says and where it goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    pub label: String,
    pub url: String,
}

/// Upper-case words that look like keys but are standards: "UTF-8", "SHA-256".
const NOT_KEYS: [&str; 8] = ["UTF", "ISO", "SHA", "RFC", "MD", "TLS", "SSL", "HTTP"];

/// The first key `[A-Z][A-Z0-9]+-\d+` in `text`, as a whole word.
#[must_use]
pub fn key_in(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let starts_word = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if !(starts_word && bytes[i].is_ascii_uppercase()) {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < bytes.len() && (bytes[j].is_ascii_uppercase() || bytes[j].is_ascii_digit()) {
            j += 1;
        }
        let project = &text[i..j];
        if j - i >= 2 && bytes.get(j) == Some(&b'-') {
            let mut k = j + 1;
            while k < bytes.len() && bytes[k].is_ascii_digit() {
                k += 1;
            }
            let ends_word = k == bytes.len() || !bytes[k].is_ascii_alphanumeric();
            if k > j + 1 && ends_word && !NOT_KEYS.contains(&project) {
                return Some(text[i..k].to_owned());
            }
        }
        i = j;
    }
    None
}

/// A link in `text` that holds `key`: "[SHOP-142](https://…/SHOP-142)".
fn link_with(text: &str, key: &str) -> Option<String> {
    text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '<' | '>' | '[' | ']'))
        .find(|w| (w.starts_with("https://") || w.starts_with("http://")) && w.contains(key))
        .map(|w| w.trim_end_matches(['.', ',']).to_owned())
}

/// The first `#123` in `text`, as a whole word.
fn number_in(text: &str) -> Option<u64> {
    text.match_indices('#').find_map(|(at, _)| {
        let before = text[..at].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || c == '&') {
            return None;
        }
        let digits: String = text[at + 1..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        let after = text[at + 1 + digits.len()..].chars().next();
        if digits.is_empty() || after.is_some_and(char::is_alphanumeric) {
            return None;
        }
        digits.parse().ok()
    })
}

/// The issue of a branch and its merge request. `pattern` is the config's
/// `issue_url`, with `{key}` where the key goes.
#[must_use]
pub fn find(
    branch: Option<&str>,
    mr: Option<&MergeRequest>,
    remote: Option<&Remote>,
    pattern: Option<&str>,
) -> Option<Issue> {
    let texts: Vec<&str> = branch
        .into_iter()
        .chain(mr.map(|m| m.title.as_str()))
        .chain(mr.map(|m| m.description.as_str()))
        .collect();
    if let Some(key) = texts.iter().find_map(|t| key_in(t)) {
        let url = match pattern.filter(|p| p.contains("{key}")) {
            Some(p) => Some(p.replace("{key}", &key)),
            None => texts.iter().find_map(|t| link_with(t, &key)),
        };
        if let Some(url) = url {
            return Some(Issue { label: key, url });
        }
    }
    let remote = remote?;
    let number = mr.and_then(|m| number_in(&m.title).or_else(|| number_in(&m.description)))?;
    let url = match remote.kind {
        RemoteKind::GitLab => format!("{}/-/issues/{number}", remote.web_url),
        RemoteKind::GitHub => format!("{}/issues/{number}", remote.web_url),
        RemoteKind::Other => return None,
    };
    Some(Issue {
        label: format!("#{number}"),
        url,
    })
}

#[cfg(test)]
mod tests {
    use gitublo_core::{MergeStatus, parse_remote};

    use super::*;

    fn mr(title: &str, description: &str) -> MergeRequest {
        MergeRequest {
            forge: RemoteKind::GitLab,
            number: 812,
            title: title.to_owned(),
            description: description.to_owned(),
            url: String::new(),
            source_branch: "feat/x".to_owned(),
            target_branch: "main".to_owned(),
            from_fork: false,
            draft: false,
            author: String::new(),
            merge_status: MergeStatus::Unknown,
            pipeline: None,
            pipeline_id: None,
            pipeline_url: None,
            sha: None,
            updated_at: 0,
        }
    }

    #[test]
    fn keys_are_whole_words() {
        assert_eq!(key_in("feat/SHOP-142-search").as_deref(), Some("SHOP-142"));
        assert_eq!(key_in("Refs AB2-7.").as_deref(), Some("AB2-7"));
        assert_eq!(key_in("use UTF-8 and SHA-256"), None);
        assert_eq!(key_in("xSHOP-1"), None);
        assert_eq!(key_in("SHOP-12a"), None);
        assert_eq!(key_in("A-1 and SHOP-"), None);
        assert_eq!(key_in("feat/shop-142"), None);
    }

    #[test]
    fn branch_first_then_title_then_description() {
        let pattern = Some("https://acme.atlassian.net/browse/{key}");
        let m = mr("SHOP-9: title", "Closes SHOP-1");
        let found = find(Some("feat/SHOP-142-x"), Some(&m), None, pattern).unwrap();
        assert_eq!(found.label, "SHOP-142");
        assert_eq!(found.url, "https://acme.atlassian.net/browse/SHOP-142");
        let found = find(Some("feat/x"), Some(&m), None, pattern).unwrap();
        assert_eq!(found.label, "SHOP-9");
    }

    #[test]
    fn without_a_pattern_a_link_in_the_description_works() {
        let m = mr(
            "Suggest products",
            "Closes [SHOP-142](https://issues.example.com/SHOP-142).",
        );
        let found = find(Some("feat/search"), Some(&m), None, None).unwrap();
        assert_eq!(found.url, "https://issues.example.com/SHOP-142");
        let bare = mr("Suggest products", "Refs SHOP-142");
        assert_eq!(find(None, Some(&bare), None, None), None);
    }

    #[test]
    fn forge_issue_numbers() {
        let gitlab = parse_remote("git@gitlab.example.com:acme/shop.git");
        let github = parse_remote("https://github.com/acme/site.git");
        let m = mr("Fix the badge", "Closes #123, see &5 and abc#9");
        let found = find(None, Some(&m), gitlab.as_ref(), None).unwrap();
        assert_eq!(found.label, "#123");
        assert_eq!(
            found.url,
            "https://gitlab.example.com/acme/shop/-/issues/123"
        );
        let found = find(None, Some(&m), github.as_ref(), None).unwrap();
        assert_eq!(found.url, "https://github.com/acme/site/issues/123");
        assert_eq!(
            find(None, Some(&mr("x", "#12a")), gitlab.as_ref(), None),
            None
        );
        assert_eq!(find(Some("main"), None, gitlab.as_ref(), None), None);
    }
}
