//! Open merge requests (GitLab) and pull requests (GitHub), read from their
//! REST APIs. Every request is a GET.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Component, PathBuf};

use serde::Deserialize;

use crate::{
    BranchPipeline, CommitPipelines, CommitStatus, Job, MergeRequest, MergeStatus, Pipeline,
    PipelineStatus, Remote, RemoteKind, Visibility,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForgeError {
    /// No API for this kind of remote.
    Unsupported,
    Timeout,
    /// The request failed: no such project, no network, no token…
    Failed(String),
    /// The answer is not the JSON expected.
    Parse(String),
}

impl std::fmt::Display for ForgeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ForgeError::Unsupported => f.write_str("no API for this remote"),
            ForgeError::Timeout => f.write_str("the server took too long"),
            ForgeError::Failed(e) => write!(f, "the request failed: {e}"),
            ForgeError::Parse(e) => write!(f, "unexpected answer: {e}"),
        }
    }
}

impl std::error::Error for ForgeError {}

/// Where the JSON comes from: the APIs, or files for tests and screenshots.
pub trait Api: Sync {
    /// Whether requests to `host` can work: there is a token for it.
    fn available(&self, kind: RemoteKind, host: &str) -> bool;

    /// The body of a GET on `endpoint`, an API path with its query.
    ///
    /// # Errors
    ///
    /// When the request fails, times out, or there is no API for `kind`.
    fn get(&self, kind: RemoteKind, host: &str, endpoint: &str) -> Result<Vec<u8>, ForgeError>;

    /// The body of a GET on `url`, a full HTTPS address: a profile picture.
    /// No token goes with it.
    ///
    /// # Errors
    ///
    /// When the request fails, or the URL is not HTTPS.
    fn fetch(&self, url: &str) -> Result<Vec<u8>, ForgeError> {
        let _ = url;
        Err(ForgeError::Unsupported)
    }

    /// Requests made so far, to measure a refresh.
    fn calls(&self) -> usize {
        0
    }
}

/// Reads JSON files in place of the APIs: `<dir>/<host>/<endpoint>.json`,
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
        let (path, query) = endpoint.split_once('?').unwrap_or((endpoint, ""));
        let path = path.replace("%2F", "/");
        // An answer that depends on the query, such as a search by email,
        // has the query in its file name.
        let with_query = format!("{path}@{}.json", query.replace('/', "%2F"));
        let names = [with_query, format!("{path}.json")];
        let mut last = ForgeError::Failed(format!("no fixture for {endpoint}"));
        for name in names
            .iter()
            .filter(|_| !query.is_empty())
            .chain(names.last())
        {
            match self.read(host, name) {
                Ok(body) => return Ok(body),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn fetch(&self, url: &str) -> Result<Vec<u8>, ForgeError> {
        let rest = url
            .strip_prefix("https://")
            .ok_or_else(|| ForgeError::Failed("not HTTPS".into()))?;
        let rest = rest.split('#').next().unwrap_or_default();
        let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        // A picture found by email has the query in its file name.
        if !query.is_empty()
            && let Ok(body) = self.read(host, &format!("{path}@{}", query.replace('/', "%2F")))
        {
            return Ok(body);
        }
        self.read(host, path)
    }
}

impl Fixture {
    fn read(&self, host: &str, relative: &str) -> Result<Vec<u8>, ForgeError> {
        let relative = PathBuf::from(relative);
        if relative.as_os_str().is_empty()
            || relative
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(ForgeError::Failed(format!(
                "bad endpoint {}",
                relative.display()
            )));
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

/// The body from its first line that opens JSON. A CLI prints a notice
/// before it, as glab does for a deprecated variable, so fixtures saved
/// from one may have it.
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
                match github_check_runs(api, remote, sha) {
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
    sha: Option<String>,
}

#[derive(Deserialize)]
struct GlUser {
    username: String,
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct GlPipeline {
    #[serde(default)]
    id: Option<u64>,
    status: String,
    #[serde(default)]
    web_url: Option<String>,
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
            pipeline: self
                .head_pipeline
                .as_ref()
                .and_then(|p| gitlab_pipeline(&p.status)),
            pipeline_id: self.head_pipeline.as_ref().and_then(|p| p.id),
            pipeline_url: self.head_pipeline.and_then(|p| p.web_url),
            sha: self.sha,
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
            pipeline_id: None,
            pipeline_url: None,
            sha: (!self.head.sha.is_empty()).then_some(self.head.sha),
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
    #[serde(default)]
    id: u64,
    #[serde(default)]
    name: String,
    status: String,
    conclusion: Option<String>,
    #[serde(default)]
    started_at: Option<String>,
    #[serde(default)]
    completed_at: Option<String>,
    #[serde(default)]
    html_url: String,
}

impl GhChecks {
    /// The check runs as a pipeline of one stage. None when there are none.
    fn pipeline(&self, url: &str) -> Option<Pipeline> {
        let status = self.status();
        status?;
        let started = self
            .check_runs
            .iter()
            .filter_map(|r| r.started_at.as_deref().map(unix))
            .filter(|t| *t > 0)
            .min();
        let ended = if self.check_runs.iter().all(|r| r.status == "completed") {
            self.check_runs
                .iter()
                .filter_map(|r| r.completed_at.as_deref().map(unix))
                .max()
        } else {
            Some(now())
        };
        let duration = match (started, ended) {
            (Some(s), Some(e)) if e >= s => u64::try_from(e - s).ok(),
            _ => None,
        };
        let jobs = self
            .check_runs
            .iter()
            .map(|r| {
                let run_time = match (r.started_at.as_deref(), r.completed_at.as_deref()) {
                    (Some(s), Some(e)) => u64::try_from(unix(e) - unix(s)).ok(),
                    _ => None,
                };
                Job {
                    id: r.id,
                    name: r.name.clone(),
                    stage: "checks".to_owned(),
                    status: run_status(r),
                    duration: run_time,
                    url: r.html_url.clone(),
                }
            })
            .collect();
        Some(Pipeline {
            id: None,
            status,
            url: url.to_owned(),
            duration,
            stages: vec!["checks".to_owned()],
            jobs,
            jobs_read: true,
        })
    }
}

fn run_status(r: &GhCheckRun) -> Option<PipelineStatus> {
    match (r.status.as_str(), r.conclusion.as_deref()) {
        ("in_progress", _) => Some(PipelineStatus::Running),
        ("completed", Some("success" | "neutral")) => Some(PipelineStatus::Passed),
        ("completed", Some("failure" | "timed_out" | "action_required" | "startup_failure")) => {
            Some(PipelineStatus::Failed)
        }
        ("completed", Some("cancelled" | "stale")) => Some(PipelineStatus::Canceled),
        ("completed", Some("skipped")) => Some(PipelineStatus::Skipped),
        _ => None,
    }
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

/// Who can see the project on its server.
///
/// # Errors
///
/// When the project cannot be read.
pub fn visibility(api: &dyn Api, remote: &Remote) -> Result<Visibility, ForgeError> {
    #[derive(Deserialize)]
    struct Repo {
        visibility: Option<String>,
        #[serde(default)]
        private: bool,
    }
    let endpoint = match remote.kind {
        RemoteKind::GitLab => format!("projects/{}", encode(&remote.path)),
        RemoteKind::GitHub => format!("repos/{}", remote.path),
        RemoteKind::Other => return Err(ForgeError::Unsupported),
    };
    let repo: Repo = json(&api.get(remote.kind, &remote.host, &endpoint)?)?;
    Ok(match repo.visibility.as_deref() {
        Some("public") => Visibility::Public,
        Some("internal") => Visibility::Internal,
        Some("private") => Visibility::Private,
        _ if repo.private => Visibility::Private,
        _ => Visibility::Public,
    })
}

/// At most this many pages of jobs: 1,000 jobs.
const JOB_PAGES: u32 = 10;

/// The pipeline of a merge request with its jobs: GitLab's head pipeline,
/// or the check runs of the head commit on GitHub. None when it has none.
///
/// # Errors
///
/// When the pipeline or its jobs cannot be read.
pub fn pipeline(
    api: &dyn Api,
    remote: &Remote,
    mr: &MergeRequest,
) -> Result<Option<Pipeline>, ForgeError> {
    match remote.kind {
        RemoteKind::GitLab => {
            let Some(id) = mr.pipeline_id else {
                return Ok(None);
            };
            gitlab_pipeline_detail(api, remote, id, true).map(Some)
        }
        RemoteKind::GitHub => {
            let Some(sha) = &mr.sha else { return Ok(None) };
            github_checks(api, remote, sha, &format!("{}/checks", mr.url))
        }
        RemoteKind::Other => Err(ForgeError::Unsupported),
    }
}

/// The pipeline of a commit. `id` is GitLab's, when the list of pipelines
/// gave it: without it, one more call finds it. On GitLab the jobs are left
/// out unless `jobs`, as they take a call of their own.
///
/// # Errors
///
/// When the pipeline or its jobs cannot be read, or the server does not have
/// the commit.
pub fn commit_pipeline(
    api: &dyn Api,
    remote: &Remote,
    sha: &str,
    id: Option<u64>,
    jobs: bool,
) -> Result<Option<Pipeline>, ForgeError> {
    match remote.kind {
        RemoteKind::GitLab => {
            let id = if id.is_some() {
                id
            } else {
                let endpoint = format!(
                    "projects/{}/pipelines?sha={sha}&per_page=1",
                    encode(&remote.path)
                );
                let list: Vec<GlListed> =
                    json(&api.get(RemoteKind::GitLab, &remote.host, &endpoint)?)?;
                // A fixture answers with the project's whole list.
                list.iter().find(|p| p.sha == sha).map(|p| p.id)
            };
            id.map(|id| gitlab_pipeline_detail(api, remote, id, jobs))
                .transpose()
        }
        RemoteKind::GitHub => {
            let url = format!("{}/commit/{sha}/checks", remote.web_url);
            github_checks(api, remote, sha, &url)
        }
        RemoteKind::Other => Err(ForgeError::Unsupported),
    }
}

/// The recent pipelines of a project in one call: its last 100 pipelines on
/// GitLab, its last 50 GitHub Actions runs on GitHub (12 KB each). Checks of
/// other tools are not in that list: `commit_pipeline` reads them.
///
/// # Errors
///
/// When the list cannot be read.
pub fn commit_pipelines(api: &dyn Api, remote: &Remote) -> Result<CommitPipelines, ForgeError> {
    match remote.kind {
        RemoteKind::GitLab => {
            let endpoint = format!("projects/{}/pipelines?per_page=100", encode(&remote.path));
            let list: Vec<GlListed> =
                json(&api.get(RemoteKind::GitLab, &remote.host, &endpoint)?)?;
            Ok(gitlab_listed(list))
        }
        RemoteKind::GitHub => {
            let endpoint = format!(
                "repos/{}/actions/runs?per_page={GH_RUNS}&exclude_pull_requests=true",
                remote.path
            );
            let list: GhRuns = json(&api.get(RemoteKind::GitHub, &remote.host, &endpoint)?)?;
            Ok(github_listed(list.workflow_runs))
        }
        RemoteKind::Other => Err(ForgeError::Unsupported),
    }
}

/// GitHub Actions runs read per project.
const GH_RUNS: usize = 50;

/// A pipeline in GitLab's list, newest first.
#[derive(Deserialize)]
struct GlListed {
    id: u64,
    sha: String,
    #[serde(rename = "ref")]
    branch: Option<String>,
    status: String,
}

fn gitlab_listed(list: Vec<GlListed>) -> CommitPipelines {
    let mut out = CommitPipelines::default();
    for p in list {
        let Some(status) = gitlab_pipeline(&p.status) else {
            continue;
        };
        let own = CommitStatus {
            status,
            id: Some(p.id),
        };
        if let Some(branch) = p.branch {
            out.branches
                .entry(branch)
                .or_insert_with(|| BranchPipeline {
                    sha: p.sha.clone(),
                    own: Some(own),
                });
        }
        out.commits.entry(p.sha).or_insert(own);
    }
    out
}

#[derive(Deserialize)]
struct GhRuns {
    workflow_runs: Vec<GhRun>,
}

/// A run of a GitHub Actions workflow, newest first in the list.
#[derive(Deserialize)]
struct GhRun {
    workflow_id: u64,
    head_sha: String,
    head_branch: Option<String>,
    #[serde(default)]
    event: String,
    status: String,
    conclusion: Option<String>,
}

fn github_listed(list: Vec<GhRun>) -> CommitPipelines {
    let mut out = CommitPipelines::default();
    let mut seen = HashSet::new();
    let mut checks: HashMap<String, Vec<GhCheckRun>> = HashMap::new();
    // A full list may stop in the middle of its oldest commit: the runs it
    // leaves out may have failed.
    let cut = list
        .last()
        .filter(|_| list.len() >= GH_RUNS)
        .map(|r| r.head_sha.clone());
    for r in list {
        // A pull request from a fork's `main` also says `main`.
        if !r.event.starts_with("pull_request")
            && let Some(branch) = &r.head_branch
        {
            out.branches
                .entry(branch.clone())
                .or_insert_with(|| BranchPipeline {
                    sha: r.head_sha.clone(),
                    own: None,
                });
        }
        // A workflow started again on the same commit: only its last run counts.
        if seen.insert((r.workflow_id, r.head_sha.clone(), r.head_branch, r.event)) {
            checks.entry(r.head_sha).or_default().push(GhCheckRun {
                id: 0,
                name: String::new(),
                status: r.status,
                conclusion: r.conclusion,
                started_at: None,
                completed_at: None,
                html_url: String::new(),
            });
        }
    }
    if let Some(cut) = cut
        && checks.len() > 1
    {
        checks.remove(&cut);
    }
    for (sha, check_runs) in checks {
        if let Some(status) = (GhChecks { check_runs }).status() {
            out.commits.insert(sha, CommitStatus { status, id: None });
        }
    }
    out
}

fn github_checks(
    api: &dyn Api,
    remote: &Remote,
    sha: &str,
    url: &str,
) -> Result<Option<Pipeline>, ForgeError> {
    Ok(github_check_runs(api, remote, sha)?.pipeline(url))
}

/// Every check run of a commit: one past the first 100 may have failed.
fn github_check_runs(api: &dyn Api, remote: &Remote, sha: &str) -> Result<GhChecks, ForgeError> {
    let first = format!(
        "repos/{}/commits/{sha}/check-runs?per_page=100",
        remote.path
    );
    let mut all: GhChecks = json(&api.get(RemoteKind::GitHub, &remote.host, &first)?)?;
    let mut full = all.check_runs.len() == 100;
    for page in 2..=JOB_PAGES {
        if !full {
            break;
        }
        let endpoint = format!("{first}&page={page}");
        let more: GhChecks = json(&api.get(RemoteKind::GitHub, &remote.host, &endpoint)?)?;
        full = more.check_runs.len() == 100;
        all.check_runs.extend(more.check_runs);
    }
    Ok(all)
}

/// A GitLab pipeline, with its jobs when `with_jobs`.
fn gitlab_pipeline_detail(
    api: &dyn Api,
    remote: &Remote,
    id: u64,
    with_jobs: bool,
) -> Result<Pipeline, ForgeError> {
    #[derive(Deserialize)]
    struct GlPipelineDetail {
        status: String,
        #[serde(default)]
        web_url: String,
        duration: Option<f64>,
        started_at: Option<String>,
    }
    #[derive(Deserialize)]
    struct GlJob {
        id: u64,
        name: String,
        #[serde(default)]
        stage: String,
        status: String,
        duration: Option<f64>,
        #[serde(default)]
        web_url: String,
    }
    let project = format!("projects/{}/pipelines/{id}", encode(&remote.path));
    let detail: GlPipelineDetail = json(&api.get(RemoteKind::GitLab, &remote.host, &project)?)?;
    let mut jobs: Vec<GlJob> = Vec::new();
    for page in 1..=if with_jobs { JOB_PAGES } else { 0 } {
        let endpoint = format!("{project}/jobs?per_page=100&page={page}");
        let list: Vec<GlJob> = json(&api.get(RemoteKind::GitLab, &remote.host, &endpoint)?)?;
        let full = list.len() == 100;
        jobs.extend(list);
        if !full {
            break;
        }
    }
    jobs.sort_by_key(|j| j.id);
    // Jobs are made stage by stage, so the first job of a stage tells its place.
    let mut stages: Vec<String> = Vec::new();
    for j in &jobs {
        if !stages.contains(&j.stage) {
            stages.push(j.stage.clone());
        }
    }
    let duration = detail.duration.map(seconds).or_else(|| {
        let started = unix(detail.started_at.as_deref()?);
        (started > 0).then(|| u64::try_from(now() - started).unwrap_or(0))
    });
    Ok(Pipeline {
        id: Some(id),
        status: gitlab_pipeline(&detail.status),
        url: detail.web_url,
        duration,
        stages,
        jobs: jobs
            .into_iter()
            .map(|j| Job {
                id: j.id,
                status: job_status(&j.status),
                name: j.name,
                stage: j.stage,
                duration: j.duration.map(seconds),
                url: j.web_url,
            })
            .collect(),
        jobs_read: with_jobs,
    })
}

/// A job that waits (created, pending, manual, scheduled) has no status.
fn job_status(s: &str) -> Option<PipelineStatus> {
    match gitlab_pipeline(s) {
        Some(PipelineStatus::Pending | PipelineStatus::Manual) | None => None,
        other => other,
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn seconds(s: f64) -> u64 {
    s.max(0.0).round() as u64
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// The profile picture of the user with this email on a GitLab server, at
/// `size` pixels. None when the user has no picture of their own.
///
/// # Errors
///
/// When the server cannot be asked.
pub fn gitlab_avatar(
    api: &dyn Api,
    host: &str,
    email: &str,
    size: u32,
) -> Result<Option<String>, ForgeError> {
    #[derive(Deserialize)]
    struct Avatar {
        avatar_url: Option<String>,
    }
    let endpoint = format!("avatar?email={}&size={size}", query_value(email));
    let found: Avatar = json(&api.get(RemoteKind::GitLab, host, &endpoint)?)?;
    Ok(found.avatar_url.map(|u| no_identicon(&u)))
}

/// A Gravatar address answers 404 for no picture, rather than a drawn pattern.
fn no_identicon(url: &str) -> String {
    if url.contains("gravatar.com/") {
        url.replace("d=identicon", "d=404")
    } else {
        url.to_owned()
    }
}

/// The profile pictures of the authors of the last commits up to `sha`, by
/// lowercase email, at `size` pixels: one request for up to 100 commits.
///
/// # Errors
///
/// When the commits cannot be read.
pub fn github_avatars(
    api: &dyn Api,
    remote: &Remote,
    sha: &str,
    size: u32,
) -> Result<Vec<(String, String)>, ForgeError> {
    #[derive(Deserialize)]
    struct Item {
        commit: Inner,
        author: Option<User>,
    }
    #[derive(Deserialize)]
    struct Inner {
        author: Option<Person>,
    }
    #[derive(Deserialize)]
    struct Person {
        email: Option<String>,
    }
    #[derive(Deserialize)]
    struct User {
        avatar_url: Option<String>,
    }
    let endpoint = format!(
        "repos/{}/commits?sha={}&per_page=100",
        remote.path,
        query_value(sha)
    );
    let list: Vec<Item> = json(&api.get(RemoteKind::GitHub, &remote.host, &endpoint)?)?;
    let mut out: Vec<(String, String)> = Vec::new();
    for item in list {
        let email = item.commit.author.and_then(|a| a.email);
        let url = item.author.and_then(|u| u.avatar_url);
        if let (Some(email), Some(url)) = (email, url) {
            let email = email.to_lowercase();
            if !out.iter().any(|(e, _)| *e == email) {
                let sep = if url.contains('?') { '&' } else { '?' };
                out.push((email, format!("{url}{sep}s={size}")));
            }
        }
    }
    Ok(out)
}

/// A value for a URL query: letters, digits and `-._~` stay, the rest is escaped.
pub(crate) fn query_value(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for b in v.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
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

    #[test]
    fn visibility_of_gitlab_and_github() {
        let api = Canned::new(&[
            (
                "projects/acme%2Fshop",
                r#"{"id": 7, "visibility": "internal"}"#,
            ),
            ("repos/acme/site", r#"{"private": true}"#),
            (
                "repos/acme/docs",
                r#"{"private": false, "visibility": "public"}"#,
            ),
        ]);
        let gl = remote(RemoteKind::GitLab, "gitlab.example.com", "acme/shop");
        assert_eq!(visibility(&api, &gl), Ok(Visibility::Internal));
        let site = remote(RemoteKind::GitHub, "github.com", "acme/site");
        assert_eq!(visibility(&api, &site), Ok(Visibility::Private));
        let docs = remote(RemoteKind::GitHub, "github.com", "acme/docs");
        assert_eq!(visibility(&api, &docs), Ok(Visibility::Public));
    }

    #[test]
    fn gitlab_pipeline_with_stages_in_order() {
        let jobs = r#"[
          {"id": 31, "name": "deploy", "stage": "deploy", "status": "manual", "duration": null, "web_url": "https://g/j/31"},
          {"id": 12, "name": "test-win", "stage": "test", "status": "failed", "duration": 241.6, "web_url": "https://g/j/12"},
          {"id": 11, "name": "unit", "stage": "test", "status": "running", "duration": null, "web_url": "https://g/j/11"},
          {"id": 3, "name": "compile", "stage": "build", "status": "success", "duration": 60.2, "web_url": "https://g/j/3"}
        ]"#;
        let api = Canned::new(&[
            (
                "projects/acme%2Fshop/pipelines/48213",
                r#"{"id": 48213, "status": "running", "web_url": "https://g/p/48213", "duration": null, "started_at": null}"#,
            ),
            (
                "projects/acme%2Fshop/pipelines/48213/jobs?per_page=100&page=1",
                jobs,
            ),
        ]);
        let r = remote(RemoteKind::GitLab, "gitlab.example.com", "acme/shop");
        let mut m = gitlab_detail_model();
        m.pipeline_id = Some(48213);
        let p = pipeline(&api, &r, &m).unwrap().unwrap();
        assert_eq!(p.id, Some(48213));
        assert_eq!(p.status, Some(PipelineStatus::Running));
        assert_eq!(p.stages, ["build", "test", "deploy"]);
        assert_eq!(p.jobs.len(), 4);
        let failed = p.jobs.iter().find(|j| j.name == "test-win").unwrap();
        assert_eq!(failed.status, Some(PipelineStatus::Failed));
        assert_eq!(failed.duration, Some(242));
        let manual = p.jobs.iter().find(|j| j.name == "deploy").unwrap();
        assert_eq!(manual.status, None);
        m.pipeline_id = None;
        assert_eq!(pipeline(&api, &r, &m).unwrap(), None);
    }

    fn gitlab_detail_model() -> MergeRequest {
        json::<GlMergeRequest>(GITLAB_DETAIL.as_bytes())
            .unwrap()
            .into_model()
    }

    #[test]
    fn merge_request_keeps_its_pipeline_id_and_sha() {
        let m = gitlab_detail_model();
        assert_eq!(m.pipeline_id, Some(55));
        let list: Vec<GhPull> = json(GITHUB_LIST.as_bytes()).unwrap();
        let pr = list.into_iter().next().unwrap().into_model();
        assert_eq!(pr.sha.as_deref(), Some("abc123"));
    }

    #[test]
    fn github_checks_as_one_stage() {
        let api = Canned::new(&[(
            "repos/acme/billing-api/commits/abc123/check-runs?per_page=100",
            r#"{"check_runs": [
                {"id": 1, "name": "lint", "status": "completed", "conclusion": "success",
                 "started_at": "2026-12-01T10:00:00Z", "completed_at": "2026-12-01T10:01:00Z", "html_url": "https://github.com/c/1"},
                {"id": 2, "name": "test", "status": "completed", "conclusion": "failure",
                 "started_at": "2026-12-01T10:00:00Z", "completed_at": "2026-12-01T10:04:00Z", "html_url": "https://github.com/c/2"}]}"#,
        )]);
        let r = remote(RemoteKind::GitHub, "github.com", "acme/billing-api");
        let list: Vec<GhPull> = json(GITHUB_LIST.as_bytes()).unwrap();
        let pr = list.into_iter().next().unwrap().into_model();
        let p = pipeline(&api, &r, &pr).unwrap().unwrap();
        assert_eq!(p.status, Some(PipelineStatus::Failed));
        assert_eq!(p.duration, Some(240));
        assert_eq!(p.stages, ["checks"]);
        assert_eq!(p.jobs[1].status, Some(PipelineStatus::Failed));
        assert_eq!(p.url, "https://github.com/acme/billing-api/pull/45/checks");
    }

    #[test]
    fn gitlab_pipelines_by_commit_and_branch() {
        let api = Canned::new(&[
            (
                "projects/acme%2Fshop/pipelines?per_page=100",
                r#"[{"id": 9, "sha": "bbb", "ref": "refs/merge-requests/4/head", "status": "running"},
                    {"id": 8, "sha": "aaa", "ref": "main", "status": "success"},
                    {"id": 7, "sha": "aaa", "ref": "main", "status": "failed"},
                    {"id": 6, "sha": "000", "ref": "main", "status": "failed"}]"#,
            ),
            (
                "projects/acme%2Fshop/pipelines?sha=old&per_page=1",
                r#"[{"id": 3, "sha": "old", "ref": "main", "status": "success"}]"#,
            ),
            ("projects/acme%2Fshop/pipelines?sha=none&per_page=1", "[]"),
            (
                "projects/acme%2Fshop/pipelines?sha=other&per_page=1",
                r#"[{"id": 9, "sha": "bbb", "ref": "main", "status": "running"}]"#,
            ),
            (
                "projects/acme%2Fshop/pipelines/3",
                r#"{"status": "success", "web_url": "https://g/p/3", "duration": 540, "started_at": null}"#,
            ),
        ]);
        let r = remote(RemoteKind::GitLab, "gitlab.example.com", "acme/shop");
        let found = commit_pipelines(&api, &r).unwrap();
        // The newest pipeline of a commit wins.
        assert_eq!(
            found.commits.get("aaa"),
            Some(&CommitStatus {
                status: PipelineStatus::Passed,
                id: Some(8)
            })
        );
        assert_eq!(found.of_branch("main"), Some(PipelineStatus::Passed));
        assert_eq!(found.commits["bbb"].status, PipelineStatus::Running);
        assert_eq!(found.of_branch("feat/x"), None);

        // Not in the list: found by its sha, and its jobs are not read.
        let old = commit_pipeline(&api, &r, "old", None, false)
            .unwrap()
            .unwrap();
        assert_eq!((old.id, old.duration), (Some(3), Some(540)));
        assert_eq!((old.jobs.len(), old.jobs_read), (0, false));
        assert_eq!(commit_pipeline(&api, &r, "none", None, false), Ok(None));
        // The pipeline of another commit is not this one's.
        assert_eq!(commit_pipeline(&api, &r, "other", None, false), Ok(None));
    }

    #[test]
    fn a_branch_keeps_its_own_pipeline() {
        let listed = |id, branch: &str, status: &str| GlListed {
            id,
            sha: "aaa".to_owned(),
            branch: Some(branch.to_owned()),
            status: status.to_owned(),
        };
        // A tag on the last commit of main has a newer pipeline, which failed.
        let mut found = gitlab_listed(vec![
            listed(9, "v1.0.0", "failed"),
            listed(8, "main", "running"),
        ]);
        assert_eq!(found.commits["aaa"].status, PipelineStatus::Failed);
        assert_eq!(found.of_branch("main"), Some(PipelineStatus::Running));
        assert_eq!(found.of_branch("v1.0.0"), Some(PipelineStatus::Failed));
        // The same pipeline read since, with the commit.
        let status = PipelineStatus::Passed;
        let read = CommitStatus {
            status,
            id: Some(8),
        };
        found.commits.insert("aaa".to_owned(), read);
        assert_eq!(found.of_branch("main"), Some(status));
    }

    #[test]
    fn github_checks_past_the_first_page_count() {
        let page = |n: usize, conclusion: &str| {
            let run = format!(r#"{{"status": "completed", "conclusion": "{conclusion}"}}"#);
            format!(r#"{{"check_runs": [{}]}}"#, vec![run; n].join(","))
        };
        let (first, second) = (page(100, "success"), page(1, "failure"));
        let endpoint = "repos/acme/site/commits/aaa/check-runs?per_page=100";
        let next = format!("{endpoint}&page=2");
        let api = Canned::new(&[(endpoint, first.as_str()), (next.as_str(), second.as_str())]);
        let r = remote(RemoteKind::GitHub, "github.com", "acme/site");
        let p = commit_pipeline(&api, &r, "aaa", None, true)
            .unwrap()
            .unwrap();
        assert_eq!(p.status, Some(PipelineStatus::Failed));
        assert_eq!(p.jobs.len(), 101);
    }

    #[test]
    fn a_commit_cut_by_the_end_of_the_runs_has_no_status() {
        let run = |sha: &str, workflow_id| GhRun {
            workflow_id,
            head_sha: sha.to_owned(),
            head_branch: Some("main".to_owned()),
            event: "push".to_owned(),
            status: "completed".to_owned(),
            conclusion: Some("success".to_owned()),
        };
        let mut list = vec![run("new", 1), run("cut", 1)];
        assert_eq!(
            github_listed(vec![run("new", 1), run("cut", 1)])
                .commits
                .len(),
            2
        );
        for n in 2..=48 {
            list.insert(0, run("new", n));
        }
        list.push(run("cut", 2));
        assert_eq!(list.len(), GH_RUNS);
        let found = github_listed(list);
        assert!(found.commits.contains_key("new"));
        assert!(!found.commits.contains_key("cut"));
    }

    #[test]
    fn github_runs_by_commit_and_branch() {
        let api = Canned::new(&[(
            "repos/acme/site/actions/runs?per_page=50&exclude_pull_requests=true",
            r#"{"workflow_runs": [
                {"workflow_id": 1, "head_sha": "fork", "head_branch": "main", "event": "pull_request", "status": "completed", "conclusion": "failure"},
                {"workflow_id": 1, "head_sha": "aaa", "head_branch": "main", "event": "push", "status": "completed", "conclusion": "success"},
                {"workflow_id": 1, "head_sha": "aaa", "head_branch": "main", "event": "push", "status": "completed", "conclusion": "failure"},
                {"workflow_id": 2, "head_sha": "aaa", "head_branch": "main", "event": "push", "status": "in_progress", "conclusion": null}]}"#,
        )]);
        let r = remote(RemoteKind::GitHub, "github.com", "acme/site");
        let found = commit_pipelines(&api, &r).unwrap();
        // The first workflow passed on its last run, the other still runs.
        assert_eq!(found.of_branch("main"), Some(PipelineStatus::Running));
        assert_eq!(found.commits["fork"].status, PipelineStatus::Failed);
    }

    #[test]
    fn avatars_from_gitlab_and_github() {
        let api = Canned::new(&[
            (
                "avatar?email=ann%40example.org&size=36",
                r#"{"avatar_url": "https://secure.gravatar.com/avatar/abc?s=36&d=identicon"}"#,
            ),
            (
                "repos/acme/billing-api/commits?sha=abc123&per_page=100",
                r#"[{"sha": "abc123", "commit": {"author": {"email": "Dana@Example.org"}},
                     "author": {"avatar_url": "https://avatars.githubusercontent.com/u/9?v=4"}},
                    {"sha": "def", "commit": {"author": {"email": "dana@example.org"}}, "author": null}]"#,
            ),
        ]);
        assert_eq!(
            gitlab_avatar(&api, "gitlab.example.com", "ann@example.org", 36).unwrap(),
            Some("https://secure.gravatar.com/avatar/abc?s=36&d=404".to_owned())
        );
        let r = remote(RemoteKind::GitHub, "github.com", "acme/billing-api");
        assert_eq!(
            github_avatars(&api, &r, "abc123", 36).unwrap(),
            [(
                "dana@example.org".to_owned(),
                "https://avatars.githubusercontent.com/u/9?v=4&s=36".to_owned()
            )]
        );
    }

    #[test]
    fn fixture_answers_by_query_and_fetches_files() {
        let dir = tempfile::tempdir().unwrap();
        let host = dir.path().join("gitlab.example.com");
        std::fs::create_dir_all(host.join("uploads")).unwrap();
        std::fs::write(
            host.join("avatar@email=ann%40example.org&size=36.json"),
            "{}",
        )
        .unwrap();
        std::fs::write(host.join("avatar.json"), "[]").unwrap();
        std::fs::write(host.join("uploads/ann.png"), "png").unwrap();
        let f = Fixture::new(dir.path().to_path_buf());
        let get = |e: &str| f.get(RemoteKind::GitLab, "gitlab.example.com", e).unwrap();
        assert_eq!(get("avatar?email=ann%40example.org&size=36"), b"{}");
        assert_eq!(get("avatar?email=bea%40example.org&size=36"), b"[]");
        assert_eq!(
            f.fetch("https://gitlab.example.com/uploads/ann.png?width=36")
                .unwrap(),
            b"png"
        );
        assert!(
            f.fetch("http://gitlab.example.com/uploads/ann.png")
                .is_err()
        );
        assert!(f.fetch("https://gitlab.example.com/../x").is_err());
    }
}
