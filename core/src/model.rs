//! The data the UI shows. The UI depends only on these types.

use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Project {
    /// Stable id: the canonical path of the main worktree.
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    /// Folder it was found under, for example "`Projects`".
    pub root: String,
    pub branch: String,
    pub changes: ChangeSummary,
    pub worktrees: Vec<Worktree>,
    /// Against the upstream of the current branch. None when there is no upstream.
    pub sync: Option<Sync>,
    pub last_commit: Option<Commit>,
    /// Commits per day, oldest first, 14 entries.
    pub activity: Vec<u32>,
    pub stashes: u32,
    pub latest_tag: Option<String>,
    pub commits_since_tag: u32,
    /// "gitlab.example.com/acme/shop" style, from the origin remote.
    pub remote: Option<Remote>,
    /// The default branch's short name, "main": origin's HEAD, else main or master.
    #[serde(default)]
    pub default_branch: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ChangeSummary {
    pub files: u32,
    pub added: u32,
    pub deleted: u32,
    pub untracked: u32,
    /// Modification time of the oldest changed file, Unix seconds.
    pub oldest_change: Option<i64>,
    /// Modification time of the newest changed file, Unix seconds.
    #[serde(default)]
    pub newest_change: Option<i64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Sync {
    pub ahead: u32,
    pub behind: u32,
}

/// The commits of a branch that its upstream does not have yet: not pushed,
/// as far as the last fetch knows.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Unpushed {
    /// The upstream's short name, "origin/main".
    pub upstream: String,
    /// Their shas, newest first.
    pub shas: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Worktree {
    pub path: PathBuf,
    /// None when the HEAD is detached.
    pub branch: Option<String>,
    pub is_main: bool,
    pub changes: ChangeSummary,
    pub sync: Option<Sync>,
    /// The branch is already merged into the default branch: by a merge commit, or as
    /// a squash commit with the same patch. A new branch with no commit of its own is not merged.
    pub merged: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Commit {
    pub sha: String,
    pub short_sha: String,
    /// Conventional commit type ("fix", "feat"…). None when the subject has none.
    pub kind: Option<String>,
    pub scope: Option<String>,
    /// The subject without the "type(scope): " prefix.
    pub subject: String,
    /// Author first, then Co-Authored-By names.
    pub authors: Vec<String>,
    /// The email of each of `authors`, in the same order; empty when unknown.
    #[serde(default)]
    pub emails: Vec<String>,
    /// Unix seconds.
    pub time: i64,
    /// The message after the subject line, trailers included.
    #[serde(default)]
    pub body: String,
    /// It has two parents or more: a merge, which the history shows quietly.
    #[serde(default)]
    pub is_merge: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Remote {
    pub host: String,
    /// "group/subgroup/name".
    pub path: String,
    pub kind: RemoteKind,
    pub web_url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum RemoteKind {
    GitLab,
    GitHub,
    Other,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ChangedFile {
    pub path: String,
    pub status: FileStatus,
    pub added: u32,
    pub deleted: u32,
    pub size_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FileStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
}

/// An open merge request (GitLab) or pull request (GitHub).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MergeRequest {
    pub forge: RemoteKind,
    /// GitLab's `iid` or GitHub's number: what `!812` or `#45` shows.
    pub number: u64,
    pub title: String,
    /// Markdown.
    pub description: String,
    pub url: String,
    pub source_branch: String,
    pub target_branch: String,
    /// The source branch is in another repository, a fork: a local branch
    /// of the same name is not this one.
    pub from_fork: bool,
    pub draft: bool,
    pub author: String,
    pub merge_status: MergeStatus,
    /// Read only for the merge requests of local branches. None when there is
    /// no pipeline, or it was not read.
    pub pipeline: Option<PipelineStatus>,
    /// The id of that pipeline on GitLab. None on GitHub, which has checks.
    #[serde(default)]
    pub pipeline_id: Option<u64>,
    #[serde(default)]
    pub pipeline_url: Option<String>,
    /// The commit at the tip of the source branch, when the server gave it.
    #[serde(default)]
    pub sha: Option<String>,
    /// Unix seconds.
    pub updated_at: i64,
}

impl MergeRequest {
    /// "!812" on GitLab, "#45" on GitHub.
    #[must_use]
    pub fn reference(&self) -> String {
        match self.forge {
            RemoteKind::GitLab => format!("!{}", self.number),
            _ => format!("#{}", self.number),
        }
    }

    /// Whether it is the merge request of the local branch `branch`.
    #[must_use]
    pub fn is_for(&self, branch: &str) -> bool {
        !self.from_fork && self.source_branch == branch
    }
}

/// Whether a merge request can be merged, and if not, why.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MergeStatus {
    Ready,
    Conflicts,
    NeedsRebase,
    NeedsApproval,
    ChangesRequested,
    OpenThreads,
    WaitingForPipeline,
    Draft,
    Checking,
    Blocked,
    /// Not read: GitHub gives it only for one pull request at a time.
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PipelineStatus {
    Passed,
    Failed,
    Running,
    Pending,
    Canceled,
    Skipped,
    Manual,
}

/// Who can see a repository on its server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Visibility {
    Private,
    Internal,
    Public,
}

/// One job of a pipeline (GitLab), or one check run (GitHub).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Job {
    pub id: u64,
    pub name: String,
    /// GitLab's stage. Check runs have none and all go in "checks".
    pub stage: String,
    /// None for a job that waits: created, pending, manual, scheduled.
    pub status: Option<PipelineStatus>,
    /// Seconds, once it has started.
    pub duration: Option<u64>,
    pub url: String,
}

/// A pipeline with its jobs, read when the merge request panel opens.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Pipeline {
    /// GitLab's pipeline id. None for GitHub checks.
    pub id: Option<u64>,
    pub status: Option<PipelineStatus>,
    pub url: String,
    /// Seconds it ran, or has run so far.
    pub duration: Option<u64>,
    /// Stage names in the order they run.
    pub stages: Vec<String>,
    pub jobs: Vec<Job>,
}

/// Where a branch left the default branch, and how far it went since.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchBase {
    /// The default branch's short name: "main".
    pub name: String,
    /// The merge base of the branch and the default branch.
    pub base: String,
    pub tip: String,
    /// Commits on the branch since the merge base.
    pub commits: u32,
}
