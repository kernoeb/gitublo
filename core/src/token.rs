//! The token of each GitLab or GitHub host. Gitublo reads it from the
//! keychain, the environment or the CLIs, keeps it in memory for the run, and
//! never writes or logs it.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::RemoteKind;

/// The keychain service of Gitublo's tokens. The account is the host name.
pub const KEYCHAIN_SERVICE: &str = "gitublo";

/// Where a token was found, in the order Gitublo looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenSource {
    Keychain,
    Env,
    Cli,
}

impl std::fmt::Display for TokenSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            TokenSource::Keychain => "the keychain",
            TokenSource::Env => "the environment",
            TokenSource::Cli => "the CLI",
        })
    }
}

/// A token. Its `Debug` hides the value, so a log line cannot show it.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    #[must_use]
    pub fn secret(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(<redacted>)")
    }
}

/// What the lookup reads. Tests use a fake in place of the real system.
pub trait Secrets: Send + Sync {
    /// The keychain item of service [`KEYCHAIN_SERVICE`] and account `host`.
    fn keychain(&self, host: &str) -> Option<String>;
    fn env(&self, name: &str) -> Option<String>;
    /// The token `glab` or `gh` keeps for `host`.
    fn cli(&self, kind: RemoteKind, host: &str) -> Option<String>;
}

/// The tokens found so far, by kind and host.
pub struct Tokens {
    secrets: Box<dyn Secrets>,
    found: Mutex<HashMap<(RemoteKind, String), (Token, TokenSource)>>,
}

impl Tokens {
    #[must_use]
    pub fn new(secrets: Box<dyn Secrets>) -> Tokens {
        Tokens {
            secrets,
            found: Mutex::new(HashMap::new()),
        }
    }

    /// The token of `host`, looked up on the first call only. A host without
    /// one is looked up again on the next call: the user may have logged in.
    pub fn get(&self, kind: RemoteKind, host: &str) -> Option<(Token, TokenSource)> {
        let key = (kind, host.to_owned());
        if let Some(found) = self.lock().get(&key) {
            return Some(found.clone());
        }
        let found = self.lookup(kind, host)?;
        log::info!("token for {host} found in {}", found.1);
        self.lock().insert(key, found.clone());
        Some(found)
    }

    /// Drops the token of `host`, after the server refused it.
    pub fn forget(&self, kind: RemoteKind, host: &str) {
        self.lock().remove(&(kind, host.to_owned()));
    }

    fn lock(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<(RemoteKind, String), (Token, TokenSource)>> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lookup(&self, kind: RemoteKind, host: &str) -> Option<(Token, TokenSource)> {
        if kind == RemoteKind::Other {
            return None;
        }
        if let Some(t) = usable(self.secrets.keychain(host)) {
            return Some((t, TokenSource::Keychain));
        }
        let env = env_names(kind, host)
            .iter()
            .filter(|_| self.env_is_for(kind, host))
            .find_map(|name| usable(self.secrets.env(name)));
        if let Some(t) = env {
            return Some((t, TokenSource::Env));
        }
        usable(self.secrets.cli(kind, host)).map(|t| (t, TokenSource::Cli))
    }

    /// A variable token names no host, so it goes only to the one server it
    /// is for, as `glab` and `gh` decide it: never to every server of a kind.
    fn env_is_for(&self, kind: RemoteKind, host: &str) -> bool {
        let named = |var: &str| self.secrets.env(var).map(|v| host_of(&v));
        match kind {
            RemoteKind::GitLab => named("GITLAB_HOST")
                .unwrap_or_else(|| "gitlab.com".to_owned())
                .eq_ignore_ascii_case(host),
            RemoteKind::GitHub if is_github_com(host) => true,
            RemoteKind::GitHub => named("GH_HOST").is_some_and(|h| h.eq_ignore_ascii_case(host)),
            RemoteKind::Other => false,
        }
    }
}

/// `https://git.example.com:8443/` gives `git.example.com`.
fn host_of(value: &str) -> String {
    let value = value.trim();
    let rest = value.split_once("://").map_or(value, |(_, r)| r);
    let host = rest.split(['/', ':']).next().unwrap_or_default();
    host.to_ascii_lowercase()
}

fn usable(value: Option<String>) -> Option<Token> {
    let value = value?;
    let value = value.trim();
    // A token is one word: anything else is a message, not a token.
    (!value.is_empty() && !value.contains(char::is_whitespace)).then(|| Token(value.to_owned()))
}

/// The variables to read, as `glab` and `gh` read them. `env_is_for` decides
/// which host they belong to.
fn env_names(kind: RemoteKind, host: &str) -> &'static [&'static str] {
    match kind {
        RemoteKind::GitLab => &["GITLAB_TOKEN", "GITLAB_PRIVATE_TOKEN"],
        RemoteKind::GitHub if is_github_com(host) => &["GH_TOKEN", "GITHUB_TOKEN"],
        RemoteKind::GitHub => &["GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN"],
        RemoteKind::Other => &[],
    }
}

#[must_use]
pub fn is_github_com(host: &str) -> bool {
    host.eq_ignore_ascii_case("github.com") || host.eq_ignore_ascii_case("www.github.com")
}

/// `message` with every copy of `token` hidden.
#[must_use]
pub fn redact(message: &str, token: &str) -> String {
    if token.is_empty() {
        message.to_owned()
    } else {
        message.replace(token, "<redacted>")
    }
}

/// The keychain, the environment and the CLIs of this machine.
pub struct System {
    timeout: Duration,
    glab: Option<PathBuf>,
    gh: Option<PathBuf>,
}

impl System {
    #[must_use]
    pub fn new(timeout: Duration) -> System {
        System {
            timeout,
            glab: find_program("glab"),
            gh: find_program("gh"),
        }
    }
}

impl Secrets for System {
    fn keychain(&self, host: &str) -> Option<String> {
        let read = keyring::Entry::new(KEYCHAIN_SERVICE, host).and_then(|e| e.get_password());
        match read {
            Ok(token) => Some(token),
            Err(keyring::Error::NoEntry) => None,
            // These carry only the platform's error.
            Err(keyring::Error::PlatformFailure(e) | keyring::Error::NoStorageAccess(e)) => {
                log::debug!("cannot read the keychain for {host}: {e}");
                None
            }
            // The others may quote the stored bytes: say nothing of them.
            Err(_) => {
                log::debug!("the keychain item for {host} is not a usable token");
                None
            }
        }
    }

    fn env(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn cli(&self, kind: RemoteKind, host: &str) -> Option<String> {
        match kind {
            RemoteKind::GitHub => {
                let gh = self.gh.as_deref()?;
                let out = run(gh, &["auth", "token", "--hostname", host], self.timeout)?;
                Some(String::from_utf8_lossy(&out.stdout).into_owned())
            }
            RemoteKind::GitLab => {
                let glab = self.glab.as_deref()?;
                let config = run(
                    glab,
                    &["config", "get", "token", "--host", host],
                    self.timeout,
                )
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
                .filter(|t| !t.is_empty());
                if config.is_some() {
                    return config;
                }
                // A token kept in the system keychain by glab is not in its config.
                let args = ["auth", "status", "--show-token", "--hostname", host];
                let out = run(glab, &args, self.timeout)?;
                glab_status_token(&out.stdout).or_else(|| glab_status_token(&out.stderr))
            }
            RemoteKind::Other => None,
        }
    }
}

/// The token in the output of `glab auth status --show-token`.
fn glab_status_token(output: &[u8]) -> Option<String> {
    String::from_utf8_lossy(output).lines().find_map(|line| {
        let (_, token) = line.split_once("Token found:")?;
        let token = token.trim();
        // Without --show-token, or in older versions, glab prints stars.
        (!token.is_empty() && !token.chars().all(|c| c == '*')).then(|| token.to_owned())
    })
}

struct Output {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// Runs `program` and returns its output when it succeeds in time. Nothing
/// of what it prints is logged: it may be a token.
fn run(program: &Path, args: &[&str], timeout: Duration) -> Option<Output> {
    // A neutral folder: glab reads the repository of its working folder.
    let mut child = Command::new(program)
        .args(args)
        .current_dir(std::env::temp_dir())
        .env("GLAB_NO_PROMPT", "1")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GLAB_CHECK_UPDATE", "false")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| log::debug!("cannot start {}: {e}", program.display()))
        .ok()?;
    // Read while it runs: a full pipe would block the CLI.
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut body = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut body);
            }
            body
        })
    };
    let stdout = read(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let stderr = read(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(15));
            }
            Ok(None) | Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                log::debug!("{} took too long", program.display());
                return None;
            }
        }
    };
    let output = Output {
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    };
    if status.success() {
        Some(output)
    } else {
        log::debug!(
            "{} {}: {status}",
            program.display(),
            args.first().unwrap_or(&"")
        );
        None
    }
}

/// `name` in the `PATH`, then in the usual install folders: an app started
/// from the Finder gets a short `PATH` without Homebrew's.
fn find_program(name: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    dirs.extend(
        [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/home/linuxbrew/.linuxbrew/bin",
            "/snap/bin",
            "/usr/bin",
        ]
        .map(PathBuf::from),
    );
    if let Some(home) = home {
        dirs.push(home.join(".local/bin"));
        dirs.push(home.join("bin"));
    }
    dirs.into_iter()
        .map(|d| d.join(name))
        .find(|p| is_executable(p))
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// Fake values, and how often each source was asked.
    #[derive(Default)]
    struct Fake {
        keychain: HashMap<String, String>,
        env: HashMap<String, String>,
        cli: HashMap<String, String>,
        cli_calls: AtomicUsize,
    }

    impl Fake {
        fn with(keychain: &[(&str, &str)], env: &[(&str, &str)], cli: &[(&str, &str)]) -> Fake {
            let map = |v: &[(&str, &str)]| {
                v.iter()
                    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                    .collect()
            };
            Fake {
                keychain: map(keychain),
                env: map(env),
                cli: map(cli),
                cli_calls: AtomicUsize::new(0),
            }
        }
    }

    impl Secrets for &'static Fake {
        fn keychain(&self, host: &str) -> Option<String> {
            self.keychain.get(host).cloned()
        }

        fn env(&self, name: &str) -> Option<String> {
            self.env.get(name).cloned()
        }

        fn cli(&self, _: RemoteKind, host: &str) -> Option<String> {
            self.cli_calls.fetch_add(1, Ordering::Relaxed);
            self.cli.get(host).cloned()
        }
    }

    fn tokens(fake: Fake) -> (Tokens, &'static Fake) {
        let fake: &'static Fake = Box::leak(Box::new(fake));
        (Tokens::new(Box::new(fake)), fake)
    }

    fn source(tokens: &Tokens, kind: RemoteKind, host: &str) -> Option<(String, TokenSource)> {
        tokens
            .get(kind, host)
            .map(|(t, s)| (t.secret().to_owned(), s))
    }

    #[test]
    fn keychain_then_env_then_cli() {
        let (t, _) = tokens(Fake::with(
            &[("gitlab.example.com", "fake-keychain")],
            &[
                ("GITLAB_TOKEN", "fake-env"),
                ("GITLAB_HOST", "https://gitlab.other.test/"),
            ],
            &[
                ("gitlab.example.com", "fake-cli"),
                ("gitlab.other.test", "fake-cli-2"),
            ],
        ));
        let lab = RemoteKind::GitLab;
        assert_eq!(
            source(&t, lab, "gitlab.example.com"),
            Some(("fake-keychain".into(), TokenSource::Keychain))
        );
        // The GitLab variables go to the host GITLAB_HOST names, before its CLI.
        assert_eq!(
            source(&t, lab, "gitlab.other.test"),
            Some(("fake-env".into(), TokenSource::Env))
        );
        let (t, _) = tokens(Fake::with(
            &[],
            &[("GITLAB_PRIVATE_TOKEN", " fake-private \n")],
            &[],
        ));
        assert_eq!(
            source(&t, lab, "gitlab.com"),
            Some(("fake-private".into(), TokenSource::Env))
        );
        // Without GITLAB_HOST the variable is for gitlab.com only.
        assert_eq!(source(&t, lab, "gitlab.example.com"), None);
        let (t, _) = tokens(Fake::with(
            &[],
            &[("GITLAB_TOKEN", "  ")],
            &[("gitlab.example.com", "fake-cli\n")],
        ));
        assert_eq!(
            source(&t, lab, "gitlab.example.com"),
            Some(("fake-cli".into(), TokenSource::Cli))
        );
    }

    #[test]
    fn github_variables_only_for_their_host() {
        let (t, _) = tokens(Fake::with(
            &[],
            &[
                ("GITHUB_TOKEN", "fake-public"),
                ("GH_ENTERPRISE_TOKEN", "fake-ghe"),
                ("GH_HOST", "github.example.com"),
            ],
            &[],
        ));
        let hub = RemoteKind::GitHub;
        assert_eq!(
            source(&t, hub, "github.com"),
            Some(("fake-public".into(), TokenSource::Env))
        );
        assert_eq!(
            source(&t, hub, "github.example.com"),
            Some(("fake-ghe".into(), TokenSource::Env))
        );
        // An enterprise token never goes to a server GH_HOST does not name.
        assert_eq!(source(&t, hub, "github.other.test"), None);
        let (t, _) = tokens(Fake::with(&[], &[("GITHUB_TOKEN", "fake-public")], &[]));
        assert_eq!(source(&t, hub, "github.example.com"), None);
        assert_eq!(source(&t, RemoteKind::Other, "github.com"), None);
    }

    #[test]
    fn cached_once_found_and_forgotten_on_demand() {
        let (t, fake) = tokens(Fake::with(&[], &[], &[("github.com", "fake-cli")]));
        let hub = RemoteKind::GitHub;
        assert!(t.get(hub, "github.com").is_some());
        assert!(t.get(hub, "github.com").is_some());
        assert_eq!(fake.cli_calls.load(Ordering::Relaxed), 1);
        t.forget(hub, "github.com");
        assert!(t.get(hub, "github.com").is_some());
        assert_eq!(fake.cli_calls.load(Ordering::Relaxed), 2);
        // A host without a token is asked again: the user may log in.
        assert!(t.get(hub, "github.example.com").is_none());
        assert!(t.get(hub, "github.example.com").is_none());
        assert_eq!(fake.cli_calls.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn hides_the_token() {
        let (t, _) = tokens(Fake::with(&[("github.com", "fake-secret-123")], &[], &[]));
        let (token, _) = t.get(RemoteKind::GitHub, "github.com").unwrap();
        assert!(!format!("{token:?}").contains("fake-secret-123"));
        assert_eq!(
            redact(
                "GET failed with fake-secret-123 in it, fake-secret-123",
                token.secret()
            ),
            "GET failed with <redacted> in it, <redacted>"
        );
        assert_eq!(redact("no token here", ""), "no token here");
        // A message is not a token.
        assert_eq!(usable(Some("not logged in".into())), None);
    }

    #[test]
    fn reads_the_token_line_of_glab_status() {
        let status = "gitlab.example.com\n  ✓ Logged in to gitlab.example.com as someone\n  ✓ Token found: fake-glab-token\n";
        assert_eq!(
            glab_status_token(status.as_bytes()).as_deref(),
            Some("fake-glab-token")
        );
        assert_eq!(
            glab_status_token(b"  \xE2\x9C\x93 Token found: **************\n"),
            None
        );
        assert_eq!(glab_status_token(b"x Not logged in\n"), None);
    }
}
