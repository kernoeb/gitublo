//! Read-only Git data for Gitublo. Nothing here writes to a repository.
//!
//! Git commands run with `--no-optional-locks` and `GIT_OPTIONAL_LOCKS=0`, so even
//! `git status` never refreshes the index or takes a lock.

mod bigfile;
mod commits;
mod diff;
mod discover;
mod error;
mod forge;
mod git;
mod gitx;
pub mod model;
mod project;
mod remote;
mod status;
mod watch;

pub use bigfile::{BigFile, MAX_LINE_BYTES};
pub use commits::{Conventional, co_authors, commits, parse_conventional};
pub use diff::{commit_diff, working_diff};
pub use discover::discover;
pub use error::Error;
pub use forge::{Api, Cli, Fixture, ForgeError, merge_requests};
pub use model::*;
pub use project::{ACTIVITY_DAYS, load_project, load_project_with, local_day, scan};
pub use remote::{Hosts, parse_remote, parse_remote_with};
pub use status::changed_files;
pub use watch::{DEBOUNCE, Watcher};
