//! Open merge requests (GitLab) and pull requests (GitHub), read with the
//! official CLIs, `glab` and `gh`. Gitublo never sees a token: the CLIs keep
//! and send it. Every request is a GET.

use std::fmt::Write as _;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::{MergeRequest, MergeStatus, PipelineStatus, Remote, RemoteKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForgeError {
    /// No CLI for this kind of remote.
    Unsupported,
    Timeout,
    /// The CLI failed: no such project, no network, not logged in…
    Failed(String),
    /// The answer is not the JSON expected.
    Parse(String),
}

impl std::fmt::Display for ForgeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ForgeError::Unsupported => f.write_str("no CLI for this remote"),
            ForgeError::Timeout => f.write_str("the CLI took too long"),
            ForgeError::Failed(e) => write!(f, "the CLI failed: {e}"),
            ForgeError::Parse(e) => write!(f, "unexpected answer: {e}"),
        }
    }
}

impl std::error::Error for ForgeError {}

/// Where the JSON comes from: the CLIs, or files for tests and screenshots.
pub trait Api: Sync {
    /// Whether requests to `host` can work: the CLI is there and logged in.
    fn available(&self, kind: RemoteKind, host: &str) -> bool;

    /// The body of a GET on `endpoint`, an API path with its query.
    ///
    /// # Errors
    ///
    /// When the request fails, times out, or there is no CLI for `kind`.
    fn get(&self, kind: RemoteKind, host: &str, endpoint: &str) -> Result<Vec<u8>, ForgeError>;

    /// Requests made so far, to measure a refresh.
    fn calls(&self) -> usize {
        0
    }
}

/// Runs `glab api` and `gh api`.
pub struct Cli {
    timeout: Duration,
    glab: Option<PathBuf>,
    gh: Option<PathBuf>,
    calls: AtomicUsize,
}

impl Cli {
    #[must_use]
    pub fn new(timeout: Duration) -> Cli {
        Cli {
            timeout,
            glab: find_program("glab"),
            gh: find_program("gh"),
            calls: AtomicUsize::new(0),
        }
    }

    fn program(&self, kind: RemoteKind) -> Option<&Path> {
        match kind {
            RemoteKind::GitLab => self.glab.as_deref(),
            RemoteKind::GitHub => self.gh.as_deref(),
            RemoteKind::Other => None,
        }
    }

    fn run(&self, program: &Path, args: &[&str]) -> Result<Vec<u8>, ForgeError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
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
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| ForgeError::Failed(e.to_string()))?;
        // Read while it runs: a full pipe would block the CLI.
        let mut out = child.stdout.take();
        let reader = std::thread::spawn(move || {
            let mut body = Vec::new();
            if let Some(out) = out.as_mut() {
                let _ = out.read_to_end(&mut body);
            }
            body
        });
        let deadline = Instant::now() + self.timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(15));
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(ForgeError::Timeout);
                }
                Err(e) => return Err(ForgeError::Failed(e.to_string())),
            }
        };
        let body = reader.join().unwrap_or_default();
        if status.success() {
            Ok(body)
        } else {
            Err(ForgeError::Failed(status.to_string()))
        }
    }
}

impl Api for Cli {
    fn available(&self, kind: RemoteKind, host: &str) -> bool {
        let Some(program) = self.program(kind) else {
            return false;
        };
        self.run(program, &["auth", "status", "--hostname", host])
            .is_ok()
    }

    fn get(&self, kind: RemoteKind, host: &str, endpoint: &str) -> Result<Vec<u8>, ForgeError> {
        let program = self.program(kind).ok_or(ForgeError::Unsupported)?;
        self.run(
            program,
            &["api", "--hostname", host, "--method", "GET", endpoint],
        )
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::Relaxed)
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

/// Reads JSON files in place of the CLIs: `<dir>/<host>/<endpoint>.json`,
/// the endpoint without its query and with `%2F` as `/`. A host is available
/// when its folder exists.
pub struct Fixture {
    dir: PathBuf,
}

impl Fixture {
    #[must_use]
    pub fn new(dir: PathBuf) -> Fixture {
        Fixture { dir }
    }
}

impl Api for Fixture {
    fn available(&self, _kind: RemoteKind, host: &str) -> bool {
        self.dir.join(host).is_dir()
    }

    fn get(&self, _kind: RemoteKind, host: &str, endpoint: &str) -> Result<Vec<u8>, ForgeError> {
        let path = endpoint.split('?').next().unwrap_or_default();
        let relative = PathBuf::from(format!("{}.json", path.replace("%2F", "/")));
        if relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(ForgeError::Failed(format!("bad endpoint {endpoint}")));
        }
        std::fs::read(self.dir.join(host).join(relative))
            .map_err(|e| ForgeError::Failed(e.to_string()))
    }
}

/// The open merge requests of `remote`, newest first. Those of a branch in
/// `local` also get their pipeline and an exact merge status: one more call
/// each (two on GitHub).
///
/// # Errors
///
/// When the list cannot be read. A failed detail call only leaves that
/// merge request without its pipeline.
pub fn merge_requests(
    api: &dyn Api,
    remote: &Remote,
    local: &[String],
) -> Result<Vec<MergeRequest>, ForgeError> {
    let mut list = match remote.kind {
        RemoteKind::GitLab => gitlab(api, remote, local)?,
        RemoteKind::GitHub => github(api, remote, local)?,
        RemoteKind::Other => return Err(ForgeError::Unsupported),
    };
    list.sort_by_key(|m| std::cmp::Reverse(m.updated_at));
    Ok(list)
}

fn is_local(m: &MergeRequest, local: &[String]) -> bool {
    local.iter().any(|b| m.is_for(b))
}

fn json<'a, T: Deserialize<'a>>(body: &'a [u8]) -> Result<T, ForgeError> {
    serde_json::from_slice(json_start(body)).map_err(|e| ForgeError::Parse(e.to_string()))
}

/// The body from its first line that opens JSON: a CLI may print a notice
/// before it, as glab does for a deprecated variable.
fn json_start(body: &[u8]) -> &[u8] {
    let mut at = 0;
    for line in body.split_inclusive(|b| *b == b'\n') {
        if matches!(line.trim_ascii_start().first(), Some(b'[' | b'{')) {
            return &body[at..];
        }
        at += line.len();
    }
    body
}

fn gitlab(
    api: &dyn Api,
    remote: &Remote,
    local: &[String],
) -> Result<Vec<MergeRequest>, ForgeError> {
    let project = format!("projects/{}", encode(&remote.path));
    let body = api.get(
        RemoteKind::GitLab,
        &remote.host,
        &format!("{project}/merge_requests?state=opened&per_page=100"),
    )?;
    let list: Vec<GlMergeRequest> = json(&body)?;
    let mut out: Vec<MergeRequest> = list.into_iter().map(GlMergeRequest::into_model).collect();
    // One thread per merge request of a local branch: the calls wait on the network.
    std::thread::scope(|s| {
        for m in out.iter_mut().filter(|m| is_local(m, local)) {
            let project = &project;
            s.spawn(move || {
                let detail = api
                    .get(
                        RemoteKind::GitLab,
                        &remote.host,
                        &format!("{project}/merge_requests/{}", m.number),
                    )
                    .and_then(|b| json::<GlMergeRequest>(&b));
                match detail {
                    Ok(d) => *m = d.into_model(),
                    Err(e) => log::debug!("{} {}: {e}", remote.path, m.reference()),
                }
            });
        }
    });
    Ok(out)
}

fn github(
    api: &dyn Api,
    remote: &Remote,
    local: &[String],
) -> Result<Vec<MergeRequest>, ForgeError> {
    let repo = format!("repos/{}", remote.path);
    let body = api.get(
        RemoteKind::GitHub,
        &remote.host,
        &format!("{repo}/pulls?state=open&per_page=100"),
    )?;
    let list: Vec<GhPull> = json(&body)?;
    let shas: Vec<String> = list.iter().map(|p| p.head.sha.clone()).collect();
    let mut out: Vec<MergeRequest> = list.into_iter().map(GhPull::into_model).collect();
    std::thread::scope(|s| {
        for (m, sha) in out
            .iter_mut()
            .zip(&shas)
            .filter(|(m, _)| is_local(m, local))
        {
            let repo = &repo;
            s.spawn(move || {
                let detail = api
                    .get(
                        RemoteKind::GitHub,
                        &remote.host,
                        &format!("{repo}/pulls/{}", m.number),
                    )
                    .and_then(|b| json::<GhPullDetail>(&b));
                match detail {
                    Ok(d) => m.merge_status = d.status(m.draft),
                    Err(e) => log::debug!("{} {}: {e}", remote.path, m.reference()),
                }
                let checks = api
                    .get(
                        RemoteKind::GitHub,
                        &remote.host,
                        &format!("{repo}/commits/{sha}/check-runs?per_page=100"),
                    )
                    .and_then(|b| json::<GhChecks>(&b));
                match checks {
                    Ok(c) => m.pipeline = c.status(),
                    Err(e) => log::debug!("{} {}: {e}", remote.path, m.reference()),
                }
            });
        }
    });
    Ok(out)
}

/// A GitLab project path as one URL segment: "acme/shop" gives "acme%2Fshop".
fn encode(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 8);
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn unix(time: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(time).map_or(0, |t| t.timestamp())
}

#[derive(Deserialize)]
struct GlMergeRequest {
    iid: u64,
    title: String,
    description: Option<String>,
    web_url: String,
    source_branch: String,
    #[serde(default)]
    target_branch: String,
    project_id: u64,
    source_project_id: u64,
    #[serde(default)]
    draft: bool,
    author: Option<GlUser>,
    detailed_merge_status: Option<String>,
    #[serde(default)]
    has_conflicts: bool,
    #[serde(default)]
    updated_at: String,
    /// Only in a single merge request's answer.
    head_pipeline: Option<GlPipeline>,
}

#[derive(Deserialize)]
struct GlUser {
    username: String,
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct GlPipeline {
    status: String,
}

impl GlMergeRequest {
    fn into_model(self) -> MergeRequest {
        let merge_status = if self.has_conflicts {
            MergeStatus::Conflicts
        } else {
            gitlab_status(self.detailed_merge_status.as_deref().unwrap_or_default())
        };
        MergeRequest {
            forge: RemoteKind::GitLab,
            number: self.iid,
            title: self.title,
            description: self.description.unwrap_or_default(),
            url: self.web_url,
            source_branch: self.source_branch,
            target_branch: self.target_branch,
            from_fork: self.source_project_id != self.project_id,
            draft: self.draft,
            author: self
                .author
                .map(|a| {
                    if a.name.is_empty() {
                        a.username
                    } else {
                        a.name
                    }
                })
                .unwrap_or_default(),
            merge_status,
            pipeline: self.head_pipeline.and_then(|p| gitlab_pipeline(&p.status)),
            updated_at: unix(&self.updated_at),
        }
    }
}

fn gitlab_status(s: &str) -> MergeStatus {
    match s {
        "mergeable" => MergeStatus::Ready,
        "conflict" => MergeStatus::Conflicts,
        "need_rebase" => MergeStatus::NeedsRebase,
        "not_approved" | "approvals_syncing" => MergeStatus::NeedsApproval,
        "requested_changes" => MergeStatus::ChangesRequested,
        "discussions_not_resolved" => MergeStatus::OpenThreads,
        "ci_must_pass" | "ci_still_running" => MergeStatus::WaitingForPipeline,
        "draft_status" => MergeStatus::Draft,
        "checking" | "unchecked" | "preparing" => MergeStatus::Checking,
        "" => MergeStatus::Unknown,
        _ => MergeStatus::Blocked,
    }
}

fn gitlab_pipeline(s: &str) -> Option<PipelineStatus> {
    Some(match s {
        "success" => PipelineStatus::Passed,
        "failed" => PipelineStatus::Failed,
        "running" => PipelineStatus::Running,
        "created" | "waiting_for_resource" | "preparing" | "pending" | "scheduled" => {
            PipelineStatus::Pending
        }
        "canceled" | "canceling" => PipelineStatus::Canceled,
        "skipped" => PipelineStatus::Skipped,
        "manual" => PipelineStatus::Manual,
        _ => return None,
    })
}

#[derive(Deserialize)]
struct GhPull {
    number: u64,
    title: String,
    body: Option<String>,
    html_url: String,
    #[serde(default)]
    draft: bool,
    user: Option<GhUser>,
    #[serde(default)]
    updated_at: String,
    head: GhRef,
    base: GhRef,
}

#[derive(Deserialize)]
struct GhUser {
    login: String,
}

#[derive(Deserialize)]
struct GhRef {
    #[serde(rename = "ref")]
    name: String,
    #[serde(default)]
    sha: String,
    repo: Option<GhRepo>,
}

#[derive(Deserialize)]
struct GhRepo {
    full_name: String,
}

impl GhPull {
    fn into_model(self) -> MergeRequest {
        let repo = |r: &GhRef| r.repo.as_ref().map(|r| r.full_name.to_lowercase());
        let from_fork = repo(&self.head).is_none() || repo(&self.head) != repo(&self.base);
        MergeRequest {
            forge: RemoteKind::GitHub,
            number: self.number,
            title: self.title,
            description: self.body.unwrap_or_default(),
            url: self.html_url,
            source_branch: self.head.name,
            target_branch: self.base.name,
            from_fork,
            draft: self.draft,
            author: self.user.map(|u| u.login).unwrap_or_default(),
            merge_status: if self.draft {
                MergeStatus::Draft
            } else {
                MergeStatus::Unknown
            },
            pipeline: None,
            updated_at: unix(&self.updated_at),
        }
    }
}

#[derive(Deserialize)]
struct GhPullDetail {
    mergeable_state: Option<String>,
}

impl GhPullDetail {
    fn status(&self, draft: bool) -> MergeStatus {
        match self.mergeable_state.as_deref() {
            Some("clean" | "has_hooks" | "unstable") => MergeStatus::Ready,
            Some("dirty") => MergeStatus::Conflicts,
            Some("behind") => MergeStatus::NeedsRebase,
            Some("blocked") => MergeStatus::Blocked,
            Some("draft") => MergeStatus::Draft,
            _ if draft => MergeStatus::Draft,
            _ => MergeStatus::Checking,
        }
    }
}

#[derive(Deserialize)]
struct GhChecks {
    check_runs: Vec<GhCheckRun>,
}

#[derive(Deserialize)]
struct GhCheckRun {
    status: String,
    conclusion: Option<String>,
}

impl GhChecks {
    /// One status for all the checks, the worst first.
    fn status(&self) -> Option<PipelineStatus> {
        let runs = &self.check_runs;
        if runs.is_empty() {
            return None;
        }
        let concluded = |names: &[&str]| {
            runs.iter()
                .any(|r| r.conclusion.as_deref().is_some_and(|c| names.contains(&c)))
        };
        Some(
            if concluded(&["failure", "timed_out", "action_required", "startup_failure"]) {
                PipelineStatus::Failed
            } else if runs.iter().any(|r| r.status == "in_progress") {
                PipelineStatus::Running
            } else if runs.iter().any(|r| r.status != "completed") {
                PipelineStatus::Pending
            } else if concluded(&["cancelled", "stale"]) {
                PipelineStatus::Canceled
            } else if runs
                .iter()
                .all(|r| r.conclusion.as_deref() == Some("skipped"))
            {
                PipelineStatus::Skipped
            } else {
                PipelineStatus::Passed
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::*;

    /// Answers from a map of endpoints, and keeps the endpoints asked for.
    struct Canned {
        answers: HashMap<String, String>,
        asked: Mutex<Vec<String>>,
    }

    impl Canned {
        fn new(answers: &[(&str, &str)]) -> Canned {
            Canned {
                answers: answers
                    .iter()
                    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                    .collect(),
                asked: Mutex::new(Vec::new()),
            }
        }
    }

    impl Api for Canned {
        fn available(&self, _: RemoteKind, _: &str) -> bool {
            true
        }

        fn get(&self, _: RemoteKind, _: &str, endpoint: &str) -> Result<Vec<u8>, ForgeError> {
            self.asked.lock().unwrap().push(endpoint.to_owned());
            self.answers
                .get(endpoint)
                .map(|a| a.as_bytes().to_vec())
                .ok_or_else(|| ForgeError::Failed("404".into()))
        }
    }

    fn remote(kind: RemoteKind, host: &str, path: &str) -> Remote {
        Remote {
            host: host.into(),
            path: path.into(),
            kind,
            web_url: format!("https://{host}/{path}"),
        }
    }

    const GITLAB_LIST: &str = r#"[
      {"id": 9001, "iid": 812, "project_id": 7, "source_project_id": 7,
       "title": "Pay with a saved card", "description": "Adds **saved cards**.\n\n- [x] tests",
       "state": "opened", "web_url": "https://gitlab.example.com/acme/web/shop/-/merge_requests/812",
       "source_branch": "feat/saved-cards", "target_branch": "main", "draft": false,
       "author": {"id": 1, "username": "ann", "name": "Ann Author"},
       "detailed_merge_status": "not_approved", "has_conflicts": false,
       "updated_at": "2026-12-01T10:00:00.000Z", "labels": ["checkout"]},
      {"id": 9002, "iid": 815, "project_id": 7, "source_project_id": 7,
       "title": "Draft: new search", "description": null,
       "web_url": "https://gitlab.example.com/acme/web/shop/-/merge_requests/815",
       "source_branch": "feat/search", "target_branch": "main", "draft": true,
       "author": {"username": "bea", "name": ""},
       "detailed_merge_status": "draft_status", "has_conflicts": true,
       "updated_at": "2026-12-03T09:30:00Z"},
      {"id": 9003, "iid": 820, "project_id": 7, "source_project_id": 99,
       "title": "From a fork", "description": "",
       "web_url": "https://gitlab.example.com/acme/web/shop/-/merge_requests/820",
       "source_branch": "feat/saved-cards", "target_branch": "main",
       "author": {"username": "carl", "name": "Carl Coder"},
       "detailed_merge_status": "mergeable", "updated_at": "2026-11-20T08:00:00Z"}
    ]"#;

    const GITLAB_DETAIL: &str = r#"{"id": 9001, "iid": 812, "project_id": 7, "source_project_id": 7,
       "title": "Pay with a saved card", "description": "Adds **saved cards**.",
       "web_url": "https://gitlab.example.com/acme/web/shop/-/merge_requests/812",
       "source_branch": "feat/saved-cards", "target_branch": "main", "draft": false,
       "author": {"username": "ann", "name": "Ann Author"},
       "detailed_merge_status": "ci_still_running", "has_conflicts": false,
       "updated_at": "2026-12-01T10:00:00.000Z",
       "head_pipeline": {"id": 55, "status": "running", "ref": "feat/saved-cards"}}"#;

    #[test]
    fn gitlab_list_and_details_of_local_branches() {
        let api = Canned::new(&[
            (
                "projects/acme%2Fweb%2Fshop/merge_requests?state=opened&per_page=100",
                GITLAB_LIST,
            ),
            (
                "projects/acme%2Fweb%2Fshop/merge_requests/812",
                GITLAB_DETAIL,
            ),
        ]);
        let r = remote(RemoteKind::GitLab, "gitlab.example.com", "acme/web/shop");
        let list = merge_requests(&api, &r, &["main".into(), "feat/saved-cards".into()]).unwrap();
        // Only the local, same-project merge request gets a detail call.
        assert_eq!(api.asked.lock().unwrap().len(), 2);
        let numbers: Vec<u64> = list.iter().map(|m| m.number).collect();
        assert_eq!(numbers, [815, 812, 820]);
        let saved = &list[1];
        assert_eq!(saved.reference(), "!812");
        assert_eq!(saved.author, "Ann Author");
        assert_eq!(saved.pipeline, Some(PipelineStatus::Running));
        assert_eq!(saved.merge_status, MergeStatus::WaitingForPipeline);
        assert_eq!(saved.updated_at, 1_796_119_200);
        assert!(saved.is_for("feat/saved-cards"));
        let draft = &list[0];
        assert!(draft.draft);
        assert_eq!(draft.author, "bea");
        assert_eq!(draft.description, "");
        assert_eq!(draft.merge_status, MergeStatus::Conflicts);
        assert_eq!(draft.pipeline, None);
        let fork = &list[2];
        assert!(fork.from_fork);
        assert!(!fork.is_for("feat/saved-cards"));
    }

    #[test]
    fn gitlab_failed_detail_keeps_the_list_entry() {
        let api = Canned::new(&[(
            "projects/acme%2Fweb%2Fshop/merge_requests?state=opened&per_page=100",
            GITLAB_LIST,
        )]);
        let r = remote(RemoteKind::GitLab, "gitlab.example.com", "acme/web/shop");
        let list = merge_requests(&api, &r, &["feat/saved-cards".into()]).unwrap();
        let saved = list.iter().find(|m| m.number == 812).unwrap();
        assert_eq!(saved.merge_status, MergeStatus::NeedsApproval);
        assert_eq!(saved.pipeline, None);
    }

    const GITHUB_LIST: &str = r#"[
      {"number": 45, "title": "Handle VAT rounding", "body": "Fixes the **rounding**.",
       "html_url": "https://github.com/acme/billing-api/pull/45", "draft": false,
       "user": {"login": "dana"}, "updated_at": "2026-12-02T12:00:00Z",
       "head": {"ref": "fix/vat", "sha": "abc123", "repo": {"full_name": "acme/billing-api"}},
       "base": {"ref": "main", "sha": "def456", "repo": {"full_name": "acme/billing-api"}}},
      {"number": 46, "title": "Typo", "body": null,
       "html_url": "https://github.com/acme/billing-api/pull/46", "draft": true,
       "user": {"login": "eve"}, "updated_at": "2026-12-01T12:00:00Z",
       "head": {"ref": "fix/vat", "sha": "999", "repo": {"full_name": "eve/billing-api"}},
       "base": {"ref": "main", "sha": "def456", "repo": {"full_name": "acme/billing-api"}}}
    ]"#;

    #[test]
    fn github_list_detail_and_checks() {
        let api = Canned::new(&[
            (
                "repos/acme/billing-api/pulls?state=open&per_page=100",
                GITHUB_LIST,
            ),
            (
                "repos/acme/billing-api/pulls/45",
                r#"{"number": 45, "mergeable_state": "dirty"}"#,
            ),
            (
                "repos/acme/billing-api/commits/abc123/check-runs?per_page=100",
                r#"{"total_count": 2, "check_runs": [
                    {"status": "completed", "conclusion": "success"},
                    {"status": "completed", "conclusion": "failure"}]}"#,
            ),
        ]);
        let r = remote(RemoteKind::GitHub, "github.com", "acme/billing-api");
        let list = merge_requests(&api, &r, &["fix/vat".into()]).unwrap();
        assert_eq!(api.asked.lock().unwrap().len(), 3);
        let pr = &list[0];
        assert_eq!(pr.reference(), "#45");
        assert_eq!(pr.author, "dana");
        assert_eq!(pr.merge_status, MergeStatus::Conflicts);
        assert_eq!(pr.pipeline, Some(PipelineStatus::Failed));
        let fork = &list[1];
        assert!(fork.from_fork);
        assert_eq!(fork.merge_status, MergeStatus::Draft);
        assert_eq!(fork.pipeline, None);
    }

    #[test]
    fn github_checks_summary() {
        let checks = |runs: &str| {
            json::<GhChecks>(format!(r#"{{"check_runs": [{runs}]}}"#).as_bytes())
                .unwrap()
                .status()
        };
        assert_eq!(checks(""), None);
        let ok = r#"{"status": "completed", "conclusion": "success"}"#;
        let skipped = r#"{"status": "completed", "conclusion": "skipped"}"#;
        let running = r#"{"status": "in_progress", "conclusion": null}"#;
        let queued = r#"{"status": "queued", "conclusion": null}"#;
        assert_eq!(checks(ok), Some(PipelineStatus::Passed));
        assert_eq!(
            checks(&format!("{ok},{skipped}")),
            Some(PipelineStatus::Passed)
        );
        assert_eq!(checks(skipped), Some(PipelineStatus::Skipped));
        assert_eq!(
            checks(&format!("{ok},{running}")),
            Some(PipelineStatus::Running)
        );
        assert_eq!(checks(queued), Some(PipelineStatus::Pending));
    }

    #[test]
    fn skips_a_notice_before_the_json() {
        let body = b"DEPRECATION WARNING: use OTHER_VAR instead.\n[{\"check_runs\": []}]";
        assert_eq!(json_start(body), b"[{\"check_runs\": []}]");
        assert_eq!(json_start(b"  {}"), b"  {}");
        assert_eq!(json_start(b"no json"), b"no json");
    }

    #[test]
    fn errors_and_unsupported() {
        let api = Canned::new(&[(
            "projects/acme%2Fshop/merge_requests?state=opened&per_page=100",
            "<html>",
        )]);
        let r = remote(RemoteKind::GitLab, "gitlab.example.com", "acme/shop");
        assert!(matches!(
            merge_requests(&api, &r, &[]),
            Err(ForgeError::Parse(_))
        ));
        let r = remote(RemoteKind::GitLab, "gitlab.example.com", "acme/other");
        assert!(matches!(
            merge_requests(&api, &r, &[]),
            Err(ForgeError::Failed(_))
        ));
        let r = remote(RemoteKind::Other, "git.example.org", "acme/shop");
        assert_eq!(merge_requests(&api, &r, &[]), Err(ForgeError::Unsupported));
    }

    #[test]
    fn encodes_paths_and_reads_fixtures() {
        assert_eq!(
            encode("acme/web/shop-frontend"),
            "acme%2Fweb%2Fshop-frontend"
        );
        assert_eq!(encode("a b"), "a%20b");
        let dir = tempfile::tempdir().unwrap();
        let file = dir
            .path()
            .join("gitlab.example.com/projects/acme/shop/merge_requests.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "[]").unwrap();
        let fixture = Fixture::new(dir.path().to_path_buf());
        assert!(fixture.available(RemoteKind::GitLab, "gitlab.example.com"));
        assert!(!fixture.available(RemoteKind::GitLab, "gitlab.other.test"));
        let r = remote(RemoteKind::GitLab, "gitlab.example.com", "acme/shop");
        assert_eq!(merge_requests(&fixture, &r, &[]).unwrap(), []);
        assert!(
            fixture
                .get(
                    RemoteKind::GitLab,
                    "gitlab.example.com",
                    "projects/..%2F..%2Fetc"
                )
                .is_err()
        );
    }
}
