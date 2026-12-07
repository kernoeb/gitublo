//! GET requests to the GitLab and GitHub APIs, with the token of each host.

use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ureq::tls::{RootCerts, TlsConfig};

use crate::RemoteKind;
use crate::forge::{Api, ForgeError};
use crate::token::{Secrets, System, Tokens, is_github_com, redact};

/// Calls the APIs directly. One agent keeps the connections open between calls.
pub struct Http {
    agent: ureq::Agent,
    tokens: Tokens,
    /// Hosts whose token the server refused, until the next availability check.
    refused: Mutex<HashSet<(RemoteKind, String)>>,
    calls: AtomicUsize,
}

impl Http {
    /// Reads tokens from the keychain, the environment and the CLIs.
    #[must_use]
    pub fn new(timeout: Duration) -> Http {
        Http::with_secrets(timeout, Box::new(System::new(timeout)))
    }

    #[must_use]
    pub fn with_secrets(timeout: Duration, secrets: Box<dyn Secrets>) -> Http {
        // The system's verifier trusts what macOS or Linux trusts, such as a
        // company's own certificate authority for a self-hosted GitLab.
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let tls = TlsConfig::builder()
            .root_certs(RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(provider)
            .build();
        let agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .timeout_global(Some(timeout))
            .http_status_as_error(false)
            .https_only(true)
            .user_agent("gitublo")
            .build()
            .new_agent();
        Http {
            agent,
            tokens: Tokens::new(secrets),
            refused: Mutex::new(HashSet::new()),
            calls: AtomicUsize::new(0),
        }
    }

    fn refused(&self) -> std::sync::MutexGuard<'_, HashSet<(RemoteKind, String)>> {
        self.refused.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Api for Http {
    fn available(&self, kind: RemoteKind, host: &str) -> bool {
        self.refused().remove(&(kind, host.to_owned()));
        api_url(kind, host, "").is_some() && self.tokens.get(kind, host).is_some()
    }

    fn get(&self, kind: RemoteKind, host: &str, endpoint: &str) -> Result<Vec<u8>, ForgeError> {
        let url = api_url(kind, host, endpoint).ok_or(ForgeError::Unsupported)?;
        if self.refused().contains(&(kind, host.to_owned())) {
            return Err(ForgeError::Failed("the server refused the token".into()));
        }
        let (token, _) = self
            .tokens
            .get(kind, host)
            .ok_or_else(|| ForgeError::Failed("no token".into()))?;
        let secret = token.secret();
        let request = self
            .agent
            .get(&url)
            .header("Authorization", format!("Bearer {secret}"));
        let request = match kind {
            RemoteKind::GitHub => request
                .header("Accept", "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28"),
            _ => request.header("Accept", "application/json"),
        };
        self.calls.fetch_add(1, Ordering::Relaxed);
        let failed = |e: ureq::Error| match e {
            ureq::Error::Timeout(_) => ForgeError::Timeout,
            e => ForgeError::Failed(redact(&e.to_string(), secret)),
        };
        let mut response = request.call().map_err(failed)?;
        let status = response.status().as_u16();
        if status == 401 {
            // No retry: the next availability check looks for a token again.
            self.tokens.forget(kind, host);
            self.refused().insert((kind, host.to_owned()));
            log::info!("{host} refused the token (HTTP 401)");
            return Err(ForgeError::Failed("HTTP 401".to_owned()));
        }
        // A 403 is a rate limit or one project out of reach, not a bad token:
        // keep the token and the host, and fail this request only.
        if !(200..300).contains(&status) {
            return Err(ForgeError::Failed(format!("HTTP {status}")));
        }
        response.body_mut().read_to_vec().map_err(failed)
    }

    fn fetch(&self, url: &str) -> Result<Vec<u8>, ForgeError> {
        if !url.starts_with("https://") {
            return Err(ForgeError::Failed("not HTTPS".into()));
        }
        self.calls.fetch_add(1, Ordering::Relaxed);
        let failed = |e: ureq::Error| match e {
            ureq::Error::Timeout(_) => ForgeError::Timeout,
            e => ForgeError::Failed(e.to_string()),
        };
        let mut response = self.agent.get(url).call().map_err(failed)?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(ForgeError::Failed(format!("HTTP {status}")));
        }
        // A picture is small: anything bigger is not one.
        response
            .body_mut()
            .with_config()
            .limit(2 * 1024 * 1024)
            .read_to_vec()
            .map_err(failed)
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::Relaxed)
    }
}

/// The URL of `endpoint` on the API of `host`. None for a host name that
/// could change the URL, or a kind without an API.
#[must_use]
pub fn api_url(kind: RemoteKind, host: &str, endpoint: &str) -> Option<String> {
    let valid = !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'));
    if !valid {
        return None;
    }
    match kind {
        RemoteKind::GitLab => Some(format!("https://{host}/api/v4/{endpoint}")),
        RemoteKind::GitHub if is_github_com(host) => {
            Some(format!("https://api.github.com/{endpoint}"))
        }
        RemoteKind::GitHub => Some(format!("https://{host}/api/v3/{endpoint}")),
        RemoteKind::Other => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_for_gitlab_github_and_enterprise() {
        assert_eq!(
            api_url(
                RemoteKind::GitLab,
                "gitlab.example.com",
                "projects/acme%2Fshop/merge_requests?state=opened"
            )
            .as_deref(),
            Some(
                "https://gitlab.example.com/api/v4/projects/acme%2Fshop/merge_requests?state=opened"
            )
        );
        assert_eq!(
            api_url(RemoteKind::GitHub, "github.com", "repos/acme/api/pulls/4").as_deref(),
            Some("https://api.github.com/repos/acme/api/pulls/4")
        );
        assert_eq!(
            api_url(RemoteKind::GitHub, "GitHub.com", "repos/a/b/pulls").as_deref(),
            Some("https://api.github.com/repos/a/b/pulls")
        );
        assert_eq!(
            api_url(
                RemoteKind::GitHub,
                "github.example.com:8443",
                "repos/a/b/pulls"
            )
            .as_deref(),
            Some("https://github.example.com:8443/api/v3/repos/a/b/pulls")
        );
        assert_eq!(api_url(RemoteKind::Other, "git.example.org", "x"), None);
        for host in ["", "evil.test/x", "user@host", "a b", "host?x"] {
            assert_eq!(
                api_url(RemoteKind::GitLab, host, "projects"),
                None,
                "{host}"
            );
        }
    }

    struct NoSecrets;

    impl Secrets for NoSecrets {
        fn keychain(&self, _: &str) -> Option<String> {
            None
        }

        fn env(&self, _: &str) -> Option<String> {
            None
        }

        fn cli(&self, _: RemoteKind, _: &str) -> Option<String> {
            None
        }
    }

    #[test]
    fn no_token_no_request() {
        let http = Http::with_secrets(Duration::from_secs(1), Box::new(NoSecrets));
        assert!(!http.available(RemoteKind::GitLab, "gitlab.example.com"));
        assert_eq!(
            http.get(RemoteKind::GitLab, "gitlab.example.com", "projects"),
            Err(ForgeError::Failed("no token".into()))
        );
        assert_eq!(
            http.get(RemoteKind::Other, "git.example.org", "x"),
            Err(ForgeError::Unsupported)
        );
        assert_eq!(http.calls(), 0);
    }
}
