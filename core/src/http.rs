//! GET requests to the GitLab and GitHub APIs, with the token of each host,
//! and for the app's own updates.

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
        let agent = ureq::Agent::config_builder()
            .tls_config(tls())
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

/// The system's verifier trusts what macOS or Linux trusts, such as a
/// company's own certificate authority for a self-hosted GitLab.
fn tls() -> TlsConfig {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    TlsConfig::builder()
        .root_certs(RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(provider)
        .build()
}

/// GET requests for the app's own updates: the manifest, its signature and
/// the archive. HTTPS only, except plain HTTP to this machine for local tests.
pub struct Downloads {
    agent: ureq::Agent,
    loopback: ureq::Agent,
}

impl Default for Downloads {
    fn default() -> Downloads {
        Downloads::new()
    }
}

impl Downloads {
    #[must_use]
    pub fn new() -> Downloads {
        let config = |https_only: bool| {
            ureq::Agent::config_builder()
                .tls_config(tls())
                .timeout_connect(Some(Duration::from_secs(15)))
                .timeout_recv_response(Some(Duration::from_secs(30)))
                // A stalled body fails; a slow one has a quarter of an hour.
                .timeout_per_read(Some(Duration::from_secs(60)))
                .timeout_recv_body(Some(Duration::from_mins(15)))
                .http_status_as_error(false)
                .https_only(https_only)
                .user_agent("gitublo")
        };
        Downloads {
            agent: config(true).build().new_agent(),
            // A local test server has no reason to redirect anywhere.
            loopback: config(false).max_redirects(0).build().new_agent(),
        }
    }

    /// Reads `url` whole, up to `limit` bytes.
    ///
    /// # Errors
    /// A URL that is neither HTTPS nor loopback HTTP, a network failure, a
    /// status other than 2xx, or a body over `limit`.
    pub fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>, String> {
        let mut response = self.call(url)?;
        response
            .body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(|e| e.to_string())
    }

    /// Streams `url` to `sink` piece by piece, with the size the server gives.
    ///
    /// # Errors
    /// As [`Downloads::get`], and whatever `sink` returns.
    pub fn stream(
        &self,
        url: &str,
        mut sink: impl FnMut(&[u8], Option<u64>) -> Result<(), String>,
    ) -> Result<(), String> {
        use std::io::Read as _;
        let mut response = self.call(url)?;
        let total = response.body().content_length();
        let mut reader = response.body_mut().as_reader();
        let mut buffer = vec![0; 64 * 1024];
        loop {
            let n = reader.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                return Ok(());
            }
            sink(&buffer[..n], total)?;
        }
    }

    fn call(&self, url: &str) -> Result<ureq::http::Response<ureq::Body>, String> {
        let agent = if url.starts_with("https://") {
            &self.agent
        } else if is_loopback_http(url) {
            &self.loopback
        } else {
            return Err(format!("{url} is not HTTPS"));
        };
        // Byte counts and hashes are of the file as served: no compression.
        let response = agent
            .get(url)
            .header("Accept-Encoding", "identity")
            .call()
            .map_err(|e| e.to_string())?;
        let status = response.status().as_u16();
        if (200..300).contains(&status) {
            Ok(response)
        } else {
            Err(format!("HTTP {status} for {url}"))
        }
    }
}

/// Plain HTTP to this machine: `127.0.0.1`, `localhost` or `[::1]`.
#[must_use]
pub fn is_loopback_http(url: &str) -> bool {
    ["http://127.0.0.1", "http://localhost", "http://[::1]"]
        .iter()
        .any(|prefix| {
            url.strip_prefix(prefix)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/']))
        })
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

    #[test]
    fn loopback_is_only_this_machine() {
        assert!(is_loopback_http("http://127.0.0.1:8123/latest.json"));
        assert!(is_loopback_http("http://localhost/latest.json"));
        assert!(is_loopback_http("http://[::1]:80/x"));
        assert!(!is_loopback_http("http://localhost.example.com/x"));
        assert!(!is_loopback_http("http://127.0.0.1.example.com/x"));
        assert!(!is_loopback_http("https://127.0.0.1/x"));
        assert!(!is_loopback_http("file:///etc/passwd"));
    }

    #[test]
    fn downloads_refuse_plain_http_elsewhere() {
        let downloads = Downloads::new();
        assert!(downloads.get("http://example.com/latest.json", 10).is_err());
        assert!(downloads.get("file:///etc/passwd", 10).is_err());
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
