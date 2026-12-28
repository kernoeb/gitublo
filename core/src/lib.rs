//! Read-only Git data for Gitublo. Nothing here writes to a repository.
//!
//! Git commands run with `--no-optional-locks` and `GIT_OPTIONAL_LOCKS=0`, so even
//! `git status` never refreshes the index or takes a lock.

mod avatar;
mod bigfile;
mod commits;
mod diff;
mod discover;
mod error;
mod forge;
mod git;
mod gitx;
mod http;
pub mod model;
mod picture;
mod project;
mod recent;
mod remote;
mod status;
mod token;
mod watch;

pub use avatar::{
    Avatars, Known, Lookups, Source, find_picture, is_assistant, resample, source_url, sources,
    sources_for,
};
pub use bigfile::{BigFile, MAX_LINE_BYTES};
pub use commits::{
    Conventional, co_author_entries, co_authors, commits, parse_conventional, tags, unpushed,
};
pub use diff::{
    branch_base, branch_ref, commit_diff, commit_files, commits_ends, range_diff, range_files,
    split_patch, working_diff,
};
pub use discover::{discover, repository_of};
pub use error::Error;
pub use forge::{
    Api, Fixture, ForgeError, commit_pipeline, commit_pipelines, github_avatars, gitlab_avatar,
    merge_requests, pipeline, visibility,
};
pub use http::{Downloads, Http, api_url, is_loopback_http};
pub use model::*;
pub use picture::{
    ImagePair, MAX_IMAGE_BYTES, Picture, Version, Versions, decode_picture, image_pair, is_image,
    is_markdown, new_version,
};
pub use project::{
    ACTIVITY_DAYS, display_name, folder_name, load_project, load_project_with, local_day,
    local_hour_minute, scan,
};
pub use recent::last_change;
pub use remote::{Hosts, parse_remote, parse_remote_with};
pub use status::changed_files;
pub use token::{KEYCHAIN_SERVICE, Secrets, System, Token, TokenSource, Tokens};
pub use watch::{DEBOUNCE, Watcher};
