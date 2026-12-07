//! The data the UI shows. The UI depends only on these types.

use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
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
}

#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ChangeSummary {
    pub files: u32,
    pub added: u32,
    pub deleted: u32,
    pub untracked: u32,
    /// Modification time of the oldest changed file, Unix seconds.
    pub oldest_change: Option<i64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Sync {
    pub ahead: u32,
    pub behind: u32,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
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

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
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
    /// Unix seconds.
    pub time: i64,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Remote {
    pub host: String,
    /// "group/subgroup/name".
    pub path: String,
    pub kind: RemoteKind,
    pub web_url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum RemoteKind {
    GitLab,
    GitHub,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ChangedFile {
    pub path: String,
    pub status: FileStatus,
    pub added: u32,
    pub deleted: u32,
    pub size_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum FileStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
}
