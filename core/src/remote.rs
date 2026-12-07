use crate::{Remote, RemoteKind};

/// Hosts to name as GitLab or GitHub on top of the default rule, which looks
/// for "gitlab" or "github" in the host name. Use it for self-hosted servers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hosts {
    pub gitlab: Vec<String>,
    pub github: Vec<String>,
}

impl Hosts {
    /// The kind of `host`: a listed host first, then the default rule.
    #[must_use]
    pub fn kind(&self, host: &str) -> RemoteKind {
        let listed = |list: &[String]| list.iter().any(|h| h.trim().eq_ignore_ascii_case(host));
        if listed(&self.gitlab) {
            RemoteKind::GitLab
        } else if listed(&self.github) || host.contains("github") {
            RemoteKind::GitHub
        } else if host.contains("gitlab") {
            RemoteKind::GitLab
        } else {
            RemoteKind::Other
        }
    }
}

/// Parses a remote URL in its ssh, scp-like or https form.
///
/// `git@host:group/name.git`, `ssh://git@host:2222/group/name.git` and
/// `https://user@host/group/name` all give host "host" and path "group/name".
#[must_use]
pub fn parse_remote(url: &str) -> Option<Remote> {
    parse_remote_with(url, &Hosts::default())
}

/// As [`parse_remote`], with `hosts` to tell GitLab and GitHub servers apart.
#[must_use]
pub fn parse_remote_with(url: &str, hosts: &Hosts) -> Option<Remote> {
    let url = url.trim();
    let (host, path, web) = if let Some((scheme, rest)) = url.split_once("://") {
        if scheme == "file" {
            return None;
        }
        let (authority, path) = rest.split_once('/')?;
        let host_port = authority.rsplit('@').next()?;
        // Drop the port, but keep a bracketed IPv6 address whole.
        let host = match host_port.rfind(':') {
            Some(i) if !host_port[i..].contains(']') => &host_port[..i],
            _ => host_port,
        };
        // An http(s) remote serves its web pages on its own port; an ssh port is no web port.
        let web = if matches!(scheme, "http" | "https") {
            format!("{scheme}://{host_port}")
        } else {
            format!("https://{host}")
        };
        (host, path, web)
    } else {
        // scp-like: [user@]host:path. A local path has no colon before the first slash.
        let colon = url.find(':')?;
        // On Windows, "C:" starts a local path, as git reads it.
        if url[..colon].contains('/') || (cfg!(windows) && colon == 1) {
            return None;
        }
        let host = url[..colon].rsplit('@').next()?;
        (host, &url[colon + 1..], format!("https://{host}"))
    };
    let path = path.trim_matches('/');
    let path = path
        .strip_suffix(".git")
        .unwrap_or(path)
        .trim_end_matches('/');
    if host.is_empty() || path.is_empty() {
        return None;
    }
    let host = host.to_ascii_lowercase();
    let kind = hosts.kind(&host);
    Some(Remote {
        web_url: format!("{}/{path}", web.to_ascii_lowercase()),
        host,
        path: path.to_string(),
        kind,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hp(url: &str) -> (String, String, RemoteKind) {
        let r = parse_remote(url).unwrap();
        (r.host, r.path, r.kind)
    }

    #[test]
    fn forms() {
        let want = (
            "gitlab.example.com".to_string(),
            "acme/backend/shop".to_string(),
            RemoteKind::GitLab,
        );
        assert_eq!(hp("git@gitlab.example.com:acme/backend/shop.git"), want);
        assert_eq!(
            hp("ssh://git@gitlab.example.com:2222/acme/backend/shop.git"),
            want
        );
        assert_eq!(
            hp("https://oauth2:token@gitlab.example.com/acme/backend/shop.git"),
            want
        );
        assert_eq!(
            hp("https://github.com/acme/shop"),
            ("github.com".into(), "acme/shop".into(), RemoteKind::GitHub)
        );
        assert_eq!(
            parse_remote("git@github.com:a/b.git").unwrap().web_url,
            "https://github.com/a/b"
        );
        assert_eq!(hp("https://example.org/x/y/").2, RemoteKind::Other);
        assert_eq!(
            parse_remote("https://git.example.org:8443/a/b.git")
                .unwrap()
                .web_url,
            "https://git.example.org:8443/a/b"
        );
        assert_eq!(
            parse_remote("http://git.local/a/b").unwrap().web_url,
            "http://git.local/a/b"
        );
        assert!(parse_remote("/srv/git/repo.git").is_none());
        assert!(parse_remote("./other").is_none());
        assert!(parse_remote("file:///srv/repo").is_none());
    }

    #[test]
    fn listed_hosts() {
        let hosts = Hosts {
            gitlab: vec!["code.acme.test".into()],
            github: vec!["GHE.Acme.test".into()],
        };
        let kind = |url: &str| parse_remote_with(url, &hosts).unwrap().kind;
        assert_eq!(kind("git@code.acme.test:a/b.git"), RemoteKind::GitLab);
        assert_eq!(kind("https://ghe.acme.test/a/b"), RemoteKind::GitHub);
        assert_eq!(kind("https://gitlab.example.com/a/b"), RemoteKind::GitLab);
        assert_eq!(kind("https://other.acme.test/a/b"), RemoteKind::Other);
        assert_eq!(
            parse_remote("git@code.acme.test:a/b.git").unwrap().kind,
            RemoteKind::Other
        );
    }
}
