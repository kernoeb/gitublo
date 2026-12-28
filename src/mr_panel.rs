//! The merge request panel: a solid panel over the project from the right
//! edge, with the pipeline and the description.

use std::time::Duration;

use gitublo_core::{Job, MergeRequest, Pipeline, PipelineStatus, Project};
use nsh_core::prelude::*;

use crate::Ctx;
use crate::icons;
use crate::issue;
use crate::merge_requests::{description, open_in_browser, site, status_text};
use crate::project::BranchRow;
use crate::style::{
    ACCENT, DIM, FAINT, FG, FG2, FG3, GREEN, LINK, MUTED, PANEL, RED, ago_long, c, hairline,
    plural, white_a,
};
use crate::widgets::{Badge, badge, key_cap, label, mono, tip};

const WIDTH: f32 = 560.0;
/// How often a running pipeline is read again while the panel shows it.
const REFRESH: Duration = Duration::from_secs(10);

pub fn panel(
    ctx: &Ctx,
    open: Signal<bool>,
    current: Memo<Option<BranchRow>>,
    project: Memo<Option<Project>>,
) -> AnyElement {
    let mr = computed(move || current.get().and_then(|r| r.mr));
    // The panel closes when the selected branch has no merge request.
    effect(move || {
        if mr.with(Option::is_none) && untracked(|| open.get()) {
            untracked(|| open.set(false));
        }
    });
    ask_pipeline(ctx, open, mr, project);
    let ctx = ctx.clone();
    dynamic(move || {
        if !open.get() {
            return None;
        }
        let m = mr.get()?;
        let p = project.get()?;
        Some(body(&ctx, &p, &m, open, current))
    })
}

/// Reads the pipeline when the panel opens, then again while it runs.
fn ask_pipeline(
    ctx: &Ctx,
    open: Signal<bool>,
    mr: Memo<Option<MergeRequest>>,
    project: Memo<Option<Project>>,
) {
    let ask = {
        let ctx = ctx.clone();
        move || {
            let (Some(m), Some(p)) = (mr.get_untracked(), project.get_untracked()) else {
                return;
            };
            if let Some(remote) = p.remote {
                ctx.ask_pipeline(&p.id, remote, m);
            }
        }
    };
    let first = ask.clone();
    effect(move || {
        let number = mr.with(|m| m.as_ref().map(|m| m.number));
        if open.get() && number.is_some() {
            untracked(&first);
        }
    });
    let pipelines = ctx.pipelines;
    set_interval(REFRESH, move || {
        if !open.get_untracked() {
            return;
        }
        let key = project.with_untracked(|p| p.as_ref().map(|p| p.id.clone()));
        let number = mr.with_untracked(|m| m.as_ref().map(|m| m.number));
        let (Some(id), Some(number)) = (key, number) else {
            return;
        };
        let running = pipelines.with_untracked(|m| {
            matches!(m.get(&(id, number)), Some(Ok(Some(p))) if matches!(p.status, Some(PipelineStatus::Running | PipelineStatus::Pending)))
        });
        if running {
            ask();
        }
    });
}

fn body(
    ctx: &Ctx,
    p: &Project,
    m: &MergeRequest,
    open: Signal<bool>,
    current: Memo<Option<BranchRow>>,
) -> View {
    let header = header(ctx, p, m, open, current);
    let (tick, updated) = (ctx.tick, m.updated_at);
    let who = view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(5.0))
        .child(label(m.author.clone(), 12.0, MUTED))
        .child(label("wants to merge", 12.0, MUTED))
        .child(mono(m.source_branch.clone(), 12.0, FG2))
        .child(label("into", 12.0, MUTED))
        .child(mono(m.target_branch.clone(), 12.0, FG2))
        .child(
            text(move || {
                tick.get();
                format!("· updated {}", ago_long(updated))
            })
            .text_size(px(12.0))
            .text_color(c(MUTED)),
        );
    let pipelines = ctx.pipelines;
    let key = (p.id.clone(), m.number);
    let known = m.pipeline;
    let all_jobs = signal(false);
    let pipeline = dynamic(move || {
        let found = pipelines.with(|all| all.get(&key).cloned());
        pipeline_box(known, found, all_jobs)
    });
    view()
        .absolute()
        .top(px(44.0))
        .right(px(0.0))
        .bottom(px(0.0))
        .w(px(WIDTH))
        .bg(c(PANEL))
        .border_l_1()
        .border_color(white_a(0.10))
        .test_id("mr-panel")
        .child(header)
        .child(
            scroll().flex_1().min_h(px(0.0)).child(
                view()
                    .py(px(18.0))
                    .px(px(20.0))
                    .gap(px(12.0))
                    .child(
                        label(m.title.clone(), 18.0, FG)
                            .font_weight(FontWeight(650))
                            .selectable(true),
                    )
                    .child(who)
                    .child(pipeline)
                    .child(view().h(px(1.0)).bg(hairline()))
                    .child(description(m)),
            ),
        )
}

/// "!812 · status · issue · Open in GitLab · ✕".
fn header(
    ctx: &Ctx,
    p: &Project,
    m: &MergeRequest,
    open: Signal<bool>,
    current: Memo<Option<BranchRow>>,
) -> View {
    let url = m.url.clone();
    let pattern = ctx.prefs.with_untracked(|pr| pr.issue_url.clone());
    let branch = current.with_untracked(|r| r.as_ref().and_then(|r| r.branch.clone()));
    let found = issue::find(
        branch.as_deref(),
        Some(m),
        p.remote.as_ref(),
        pattern.as_deref(),
    );
    let status = if m.draft {
        Some(("Draft", MUTED))
    } else {
        status_text(m.merge_status)
    };
    view()
        .h(px(40.0))
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(16.0))
        .border_b_1()
        .border_color(hairline())
        .child(mono(m.reference(), 13.0, FG2))
        .child(status.map(|(s, color)| label(s, 11.0, color)))
        .child(found.map(|i| {
            let url = i.url.clone();
            view()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .cursor(Cursor::Pointer)
                .tooltip(tip(format!("Open issue {}", i.label)))
                .on_press(move || open_in_browser(url.clone()))
                .child(icons::ticket(13.0, c(LINK)))
                .child(label(i.label, 12.0, LINK))
        }))
        .child(view().flex_1())
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .h(px(26.0))
                .px(px(8.0))
                .rounded(px(6.0))
                .cursor(Cursor::Pointer)
                .hover(|s| s.bg(white_a(0.06)))
                .on_press(move || open_in_browser(url.clone()))
                .child(label(format!("Open in {}", site(m.forge)), 12.0, FG2))
                .child(key_cap("mod+o")),
        )
        .child(
            view()
                .size(px(26.0))
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .cursor(Cursor::Pointer)
                .hover(|s| s.bg(white_a(0.06)))
                .label("Close")
                .tooltip(tip("Close (Esc)"))
                .test_id("mr-close")
                .on_press(move || open.set(false))
                .child(icons::close(14.0, c(DIM))),
        )
}

/// The worst state among jobs, for a stage's segment.
fn worst(jobs: &[&Job]) -> Option<PipelineStatus> {
    let has = |s: PipelineStatus| jobs.iter().any(|j| j.status == Some(s));
    if has(PipelineStatus::Failed) {
        Some(PipelineStatus::Failed)
    } else if has(PipelineStatus::Running) {
        Some(PipelineStatus::Running)
    } else if jobs.iter().any(|j| j.status.is_none()) {
        None
    } else if has(PipelineStatus::Passed) {
        Some(PipelineStatus::Passed)
    } else {
        jobs.first().and_then(|j| j.status)
    }
}

/// Counts of passed, failed, running and waiting jobs.
pub(crate) fn tally(jobs: &[Job]) -> (usize, usize, usize, usize) {
    let n = |s: PipelineStatus| jobs.iter().filter(|j| j.status == Some(s)).count();
    let waiting = jobs.iter().filter(|j| j.status.is_none()).count();
    (
        n(PipelineStatus::Passed),
        n(PipelineStatus::Failed),
        n(PipelineStatus::Running),
        waiting,
    )
}

pub(crate) fn duration_text(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs} s"),
        60..3600 => format!("{} min", secs / 60),
        _ => format!("{} h {} min", secs / 3600, secs % 3600 / 60),
    }
}

pub(crate) fn state_words(s: Option<PipelineStatus>) -> &'static str {
    match s {
        Some(PipelineStatus::Passed) => "Pipeline passed",
        Some(PipelineStatus::Failed) => "Pipeline failed",
        Some(PipelineStatus::Running) => "Pipeline running",
        Some(PipelineStatus::Pending) => "Pipeline waiting",
        Some(PipelineStatus::Manual) => "Pipeline waits for a manual job",
        Some(PipelineStatus::Canceled) => "Pipeline canceled",
        Some(PipelineStatus::Skipped) => "Pipeline skipped",
        None => "No pipeline",
    }
}

fn pipeline_box(
    known: Option<PipelineStatus>,
    found: Option<Result<Option<Pipeline>, String>>,
    all_jobs: Signal<bool>,
) -> View {
    let frame = view()
        .gap(px(10.0))
        .p(px(12.0))
        .border_1()
        .border_color(white_a(0.08))
        .rounded(px(8.0));
    let p = match found {
        Some(Ok(Some(p))) => p,
        Some(Ok(None)) => {
            return frame.child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(badge(Badge::Pipeline(None)))
                    .child(label("No pipeline", 12.0, MUTED)),
            );
        }
        // Until the jobs arrive, the state the list already knows.
        other => {
            let note = match other {
                Some(Err(_)) => "Jobs could not be read",
                _ => "Reading the jobs…",
            };
            return frame.child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(badge(Badge::Pipeline(known)))
                    .child(label(state_words(known), 12.0, FG2).font_weight(FontWeight::SEMIBOLD))
                    .child(view().flex_1())
                    .child(label(note, 12.0, FAINT)),
            );
        }
    };
    let url = p.url.clone();
    let mut facts = Vec::new();
    if let Some(id) = p.id {
        facts.push(format!("#{id}"));
    }
    if let Some(d) = p.duration {
        facts.push(duration_text(d));
    }
    let head = view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .child(badge(Badge::Pipeline(p.status)))
        .child(label(state_words(p.status), 12.0, FG2).font_weight(FontWeight::SEMIBOLD))
        .child(label(facts.join(" · "), 12.0, DIM))
        .child(view().flex_1())
        .child(
            label("Open", 12.0, LINK)
                .cursor(Cursor::Pointer)
                .on_press(move || open_in_browser(url.clone())),
        );
    frame.child(head).child(jobs_view(&p, all_jobs, true))
}

/// The stages as a bar, the job counts, the jobs that failed or run, and all
/// the jobs on request. `expanded` outlives a refresh, which draws this again.
/// `total` adds the number of jobs to the counts, where there is room for it.
pub(crate) fn jobs_view(p: &Pipeline, expanded: Signal<bool>, total: bool) -> View {
    let (passed, failed, running, waiting) = tally(&p.jobs);
    let bar = stage_bar(p);
    let count = |n: usize, color: u32, word: &'static str| {
        (n > 0).then(|| {
            view()
                .flex_row()
                .gap(px(4.0))
                .child(label(n.to_string(), 12.0, color))
                .child(label(word, 12.0, MUTED))
        })
    };
    let counts = view()
        .flex_row()
        .flex_wrap()
        .gap(px(14.0))
        .child(count(passed, GREEN, "passed"))
        .child(count(failed, RED, "failed"))
        .child(count(running, ACCENT, "running"))
        .child(count(waiting, MUTED, "waiting"))
        .child(view().flex_1())
        .child(total.then(|| label(plural(p.jobs.len(), "job", "jobs"), 12.0, MUTED)));
    // Failed jobs first, then the running ones.
    let mut notable: Vec<&Job> = p
        .jobs
        .iter()
        .filter(|j| {
            matches!(
                j.status,
                Some(PipelineStatus::Failed | PipelineStatus::Running)
            )
        })
        .collect();
    notable.sort_by_key(|j| j.status != Some(PipelineStatus::Failed));
    let notable: Vec<View> = notable.into_iter().map(job_row).collect();
    let all = all_jobs(p.jobs.clone(), p.stages.clone(), expanded);
    view()
        .gap(px(10.0))
        .child(bar)
        .child(counts)
        .child((!notable.is_empty()).then(|| view().gap(px(4.0)).child(notable)))
        .child(all)
}

/// "Show all N jobs by stage", then the jobs under their stage's name.
fn all_jobs(jobs: Vec<Job>, stages: Vec<String>, expanded: Signal<bool>) -> AnyElement {
    let total = jobs.len();
    dynamic(move || {
        if !expanded.get() {
            return label(format!("Show all {total} jobs by stage"), 12.0, DIM)
                .cursor(Cursor::Pointer)
                .test_id("show-all-jobs")
                .on_press(move || expanded.set(true))
                .into_element();
        }
        view()
            .gap(px(8.0))
            .child(
                label("Hide the jobs", 12.0, DIM)
                    .cursor(Cursor::Pointer)
                    .on_press(move || expanded.set(false)),
            )
            .child(
                stages
                    .iter()
                    .map(|stage| {
                        view()
                            .gap(px(4.0))
                            .child(
                                label(stage.clone(), 11.0, FAINT).font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                jobs.iter()
                                    .filter(|j| &j.stage == stage)
                                    .map(job_row)
                                    .collect::<Vec<_>>(),
                            )
                    })
                    .collect::<Vec<_>>(),
            )
            .into_element()
    })
}

/// One segment per stage, coloured by its worst job.
fn stage_bar(p: &Pipeline) -> View {
    view()
        .flex_row()
        .gap(px(3.0))
        .label(plural(p.stages.len(), "stage", "stages"))
        .child(
            p.stages
                .iter()
                .map(|stage| {
                    let jobs: Vec<&Job> = p.jobs.iter().filter(|j| &j.stage == stage).collect();
                    let w = worst(&jobs);
                    let (color, alpha) = match w {
                        Some(PipelineStatus::Passed) => (GREEN, 1.0),
                        Some(PipelineStatus::Failed) => (RED, 1.0),
                        Some(PipelineStatus::Running) => (ACCENT, 1.0),
                        _ => (FAINT, 0.45),
                    };
                    view()
                        .flex_1()
                        .h(px(6.0))
                        .rounded(px(2.0))
                        .bg(rgb(color).opacity(alpha))
                        .tooltip(tip(format!(
                            "{stage}: {}",
                            plural(jobs.len(), "job", "jobs")
                        )))
                })
                .collect::<Vec<_>>(),
        )
}

fn job_row(j: &Job) -> View {
    let url = j.url.clone();
    let failed = j.status == Some(PipelineStatus::Failed);
    let mut detail = j.stage.clone();
    if let Some(d) = j.duration.filter(|_| failed) {
        detail.push_str(" · ");
        detail.push_str(&duration_text(d));
    }
    view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .min_h(px(20.0))
        .child(badge(Badge::Pipeline(j.status)))
        .child(
            text(j.name.clone())
                .text_size(px(12.0))
                .text_color(c(if failed { FG } else { FG3 }))
                .font_weight(if failed {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .truncate()
                .min_w(px(0.0))
                .flex_shrink(1.0),
        )
        .child(
            label(detail, 12.0, DIM)
                .truncate()
                .min_w(px(0.0))
                .flex_shrink(1.0),
        )
        .child(view().flex_1())
        .child((failed && !url.is_empty()).then(|| {
            label("Log", 12.0, LINK)
                .flex_none()
                .cursor(Cursor::Pointer)
                .on_press(move || open_in_browser(url.clone()))
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(stage: &str, status: Option<PipelineStatus>) -> Job {
        Job {
            id: 1,
            name: stage.to_owned(),
            stage: stage.to_owned(),
            status,
            duration: None,
            url: String::new(),
        }
    }

    #[test]
    fn a_stage_takes_the_colour_of_its_worst_job() {
        let ok = job("build", Some(PipelineStatus::Passed));
        let bad = job("build", Some(PipelineStatus::Failed));
        let run = job("build", Some(PipelineStatus::Running));
        let wait = job("build", None);
        assert_eq!(worst(&[&ok, &bad, &run]), Some(PipelineStatus::Failed));
        assert_eq!(worst(&[&ok, &run, &wait]), Some(PipelineStatus::Running));
        assert_eq!(worst(&[&ok, &wait]), None);
        assert_eq!(worst(&[&ok]), Some(PipelineStatus::Passed));
        assert_eq!(tally(&[ok, bad, run, wait.clone(), wait]), (1, 1, 1, 2));
    }

    #[test]
    fn durations_read_short() {
        assert_eq!(duration_text(42), "42 s");
        assert_eq!(duration_text(720), "12 min");
        assert_eq!(duration_text(3720), "1 h 2 min");
    }
}
