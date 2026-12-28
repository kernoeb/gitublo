//! The pipeline of the selected commit: a line under its facts, which unfolds
//! in place into the merge request panel's view of the jobs.

use std::collections::HashMap;
use std::time::Duration;

use gitublo_core::{CommitStatus, Pipeline, PipelineStatus, Project, RemoteKind};
use nsh_core::prelude::*;

use crate::Ctx;
use crate::icons;
use crate::merge_requests::{open_in_browser, site};
use crate::mr_panel::{duration_text, jobs_view, state_words};
use crate::style::{DIM, FAINT, LINK, c, plural, white_a};
use crate::widgets::{Badge, badge, label};

/// The pipelines read so far, by project id and commit sha.
pub(crate) type Read = HashMap<(String, String), Result<Option<Pipeline>, String>>;

/// The arrow keys go through many commits: only one that stays is read.
const SETTLE: Duration = Duration::from_millis(250);
/// How often a running pipeline is read again while its commit is selected.
const REFRESH: Duration = Duration::from_secs(10);
/// A long list of jobs scrolls on its own, so the files keep their place.
const JOBS_MAX_H: f32 = 300.0;

pub(crate) fn read_one<'a>(read: &'a Read, id: &str, sha: &str) -> Option<&'a Pipeline> {
    read.get(&(id.to_owned(), sha.to_owned()))?
        .as_ref()
        .ok()?
        .as_ref()
}

fn live(status: Option<PipelineStatus>) -> bool {
    matches!(
        status,
        Some(PipelineStatus::Running | PipelineStatus::Pending)
    )
}

/// Whether what was read is missing, may have changed, or lacks its jobs. A
/// pipeline started again on the same commit has another id.
fn stale(read: Option<&Pipeline>, listed: Option<CommitStatus>, jobs: bool) -> bool {
    read.is_none_or(|p| {
        live(p.status)
            || listed
                .is_some_and(|l| Some(l.status) != p.status || (l.id.is_some() && l.id != p.id))
            || (jobs && !p.jobs_read)
    })
}

/// Reads the pipeline of the selected commit, then again while it runs. The
/// jobs are read only once the line is unfolded.
pub(crate) fn keep_read(
    ctx: &Ctx,
    project: Memo<Option<Project>>,
    commit: Memo<Option<String>>,
    listed: Memo<Option<CommitStatus>>,
    unfolded: Signal<Option<String>>,
) {
    let read = ctx.commit_pipelines;
    let ask = {
        let ctx = ctx.clone();
        move || {
            let (Some(sha), Some(p)) = (commit.get_untracked(), project.get_untracked()) else {
                return;
            };
            let Some(remote) = p.remote.filter(|r| r.kind != RemoteKind::Other) else {
                return;
            };
            let jobs = unfolded.with_untracked(|u| u.as_ref() == Some(&sha));
            let known = listed.get_untracked();
            if read.with_untracked(|r| stale(read_one(r, &p.id, &sha), known, jobs)) {
                ctx.ask_commit_pipeline(&p.id, remote, sha, known.and_then(|k| k.id), jobs);
            }
        }
    };
    let off = ctx.forge_off;
    let first = ask.clone();
    effect(move || {
        let sha = commit.get();
        listed.with(|_| ());
        if sha.is_none() {
            return;
        }
        if unfolded.get() == sha {
            untracked(&first);
            return;
        }
        let first = first.clone();
        set_timeout(SETTLE, move || {
            if commit.get_untracked() == sha {
                first();
            }
        });
    });
    set_interval(REFRESH, move || {
        let (Some(sha), Some(p)) = (commit.get_untracked(), project.get_untracked()) else {
            return;
        };
        // One failed read must not stop the next ones: the list still says it runs.
        let status = read
            .with_untracked(|r| read_one(r, &p.id, &sha).map(|p| p.status))
            .unwrap_or_else(|| listed.get_untracked().map(|k| k.status));
        // Without a token, asking again only searches the keychain again.
        let no_token = p
            .remote
            .is_some_and(|r| off.with_untracked(|o| o.contains(&r.host)));
        if live(status) && !no_token {
            ask();
        }
    });
}

/// "· #48213 · 9 min".
fn facts(id: Option<u64>, p: Option<&Pipeline>) -> String {
    let mut out = Vec::new();
    if let Some(id) = p.and_then(|p| p.id).or(id) {
        out.push(format!("#{id}"));
    }
    if let Some(p) = p
        && let Some(d) = p.duration
    {
        out.push(duration_text(d));
    }
    out.iter()
        .map(|f| format!("· {f}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The line, and the jobs under it when unfolded. Nothing for a commit with
/// no pipeline.
pub(crate) fn line(
    ctx: &Ctx,
    project: Memo<Option<Project>>,
    sha: &str,
    listed: Memo<Option<CommitStatus>>,
    unfolded: Signal<Option<String>>,
) -> AnyElement {
    let read = ctx.commit_pipelines;
    // Untracked: a change to the project must not draw the whole commit again.
    let (id, kind) = project.with_untracked(|p| {
        p.as_ref().map_or((String::new(), RemoteKind::Other), |p| {
            let kind = p.remote.as_ref().map_or(RemoteKind::Other, |r| r.kind);
            (p.id.clone(), kind)
        })
    });
    let key = (id, sha.to_owned());
    let all_jobs = signal(false);
    dynamic(move || {
        let known = listed.get();
        let found = read.with(|r| r.get(&key).cloned());
        let failed = matches!(found, Some(Err(_)));
        let p = found.and_then(Result::ok).flatten();
        let status = p
            .as_ref()
            .and_then(|p| p.status)
            .or(known.map(|k| k.status))?;
        let open = unfolded.with(|u| u.as_ref() == Some(&key.1));
        let shown = Badge::Pipeline(Some(status));
        let sha = key.1.clone();
        let head = view()
            .flex_row()
            .items_center()
            .gap(px(7.0))
            .cursor(Cursor::Pointer)
            .test_id("commit-pipeline")
            .on_press(move || unfolded.set((!open).then(|| sha.clone())))
            .child(badge(shown))
            .child(
                label(state_words(Some(status)), 12.0, shown.parts().1)
                    .font_weight(FontWeight::MEDIUM)
                    .flex_none(),
            )
            .child(
                label(facts(known.and_then(|k| k.id), p.as_ref()), 12.0, DIM)
                    .truncate()
                    .flex_1()
                    .min_w(px(0.0)),
            )
            .child(if open {
                icons::chevron(13.0, c(DIM))
            } else {
                icons::chevron_right(13.0, c(DIM))
            });
        if !open {
            return Some(head);
        }
        let jobs = match &p {
            Some(p) if !p.jobs.is_empty() => scroll()
                .max_h(px(JOBS_MAX_H))
                .child(jobs_view(p, all_jobs, false))
                .into_element(),
            Some(p) if p.jobs_read => label(plural(0, "job", "jobs"), 12.0, FAINT).into_element(),
            _ if failed => label("Jobs could not be read", 12.0, FAINT).into_element(),
            _ => label("Reading the jobs…", 12.0, FAINT).into_element(),
        };
        let link = p.filter(|p| !p.url.is_empty()).map(|p| {
            view().flex_row().justify_end().child(
                label(format!("Open in {}", site(kind)), 12.0, LINK)
                    .cursor(Cursor::Pointer)
                    .on_press(move || open_in_browser(p.url.clone())),
            )
        });
        Some(
            view()
                .gap(px(10.0))
                .py(px(10.0))
                .px(px(12.0))
                .border_1()
                .border_color(white_a(0.10))
                .rounded(px(8.0))
                .test_id("commit-pipeline-open")
                .child(head)
                .child(jobs)
                .child(link),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pipeline(status: PipelineStatus) -> Pipeline {
        Pipeline {
            id: Some(48213),
            status: Some(status),
            url: String::new(),
            duration: Some(540),
            stages: Vec::new(),
            jobs: Vec::new(),
            jobs_read: false,
        }
    }

    fn listed(status: PipelineStatus, id: u64) -> CommitStatus {
        CommitStatus {
            status,
            id: Some(id),
        }
    }

    #[test]
    fn a_finished_pipeline_is_read_once() {
        let passed = pipeline(PipelineStatus::Passed);
        assert!(stale(None, None, false));
        assert!(!stale(Some(&passed), None, false));
        let same = listed(PipelineStatus::Passed, 48213);
        assert!(!stale(Some(&passed), Some(same), false));
        // Started again, even with the same result, or unfolded for the first time.
        let again = listed(PipelineStatus::Running, 48213);
        assert!(stale(Some(&passed), Some(again), false));
        let newer = listed(PipelineStatus::Passed, 48300);
        assert!(stale(Some(&passed), Some(newer), false));
        assert!(stale(Some(&passed), None, true));
        // Its jobs were read, and it has none.
        let mut whole = pipeline(PipelineStatus::Passed);
        whole.jobs_read = true;
        assert!(!stale(Some(&whole), None, true));
        let running = pipeline(PipelineStatus::Running);
        let still = listed(PipelineStatus::Running, 48213);
        assert!(stale(Some(&running), Some(still), false));
    }

    #[test]
    fn the_facts_of_the_line() {
        let failed = pipeline(PipelineStatus::Failed);
        assert_eq!(facts(None, Some(&failed)), "· #48213 · 9 min");
        assert_eq!(facts(Some(7), None), "· #7");
        assert_eq!(facts(None, None), "");
    }
}
