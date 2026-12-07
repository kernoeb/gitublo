//! How merge requests show: their pipeline dot, their status, and the panel
//! of the project screen with the description.

use std::rc::Rc;

use gitublo_core::{MergeRequest, MergeStatus, PipelineStatus, Project, RemoteKind};
use nsh_base::text_view;
use nsh_base::text_view::{MarkdownOptions, TextViewLinkPressEvent};
use nsh_core::prelude::*;

use crate::style::{
    ACCENT, AMBER, DIM, FG, FG2, GREEN, MUTED, RED, ago_long, c, ca, hairline, white_a,
};
use crate::widgets::{dot, key_button, label, mono, section};

/// Green passed, red failed, blue running, grey for the rest and for none.
pub fn pipeline_color(p: Option<PipelineStatus>) -> u32 {
    match p {
        Some(PipelineStatus::Passed) => GREEN,
        Some(PipelineStatus::Failed) => RED,
        Some(PipelineStatus::Running | PipelineStatus::Pending) => ACCENT,
        _ => 0x5c_5d_66,
    }
}

fn pipeline_text(p: Option<PipelineStatus>) -> &'static str {
    match p {
        Some(PipelineStatus::Passed) => "Pipeline passed",
        Some(PipelineStatus::Failed) => "Pipeline failed",
        Some(PipelineStatus::Running) => "Pipeline running",
        Some(PipelineStatus::Pending) => "Pipeline pending",
        Some(PipelineStatus::Canceled) => "Pipeline canceled",
        Some(PipelineStatus::Skipped) => "Pipeline skipped",
        Some(PipelineStatus::Manual) => "Pipeline waits for a manual job",
        None => "No pipeline",
    }
}

/// What stops the merge, or that nothing does. None when it is not known.
fn status_text(s: MergeStatus) -> Option<(&'static str, u32)> {
    Some(match s {
        MergeStatus::Ready => ("Ready to merge", GREEN),
        MergeStatus::Conflicts => ("Conflicts", RED),
        MergeStatus::NeedsRebase => ("Needs a rebase", AMBER),
        MergeStatus::NeedsApproval => ("Needs approval", AMBER),
        MergeStatus::ChangesRequested => ("Changes requested", AMBER),
        MergeStatus::OpenThreads => ("Unresolved threads", AMBER),
        MergeStatus::WaitingForPipeline => ("Waits for the pipeline", MUTED),
        MergeStatus::Checking => ("Checking", MUTED),
        MergeStatus::Blocked => ("Blocked", AMBER),
        MergeStatus::Draft | MergeStatus::Unknown => return None,
    })
}

pub fn site(kind: RemoteKind) -> &'static str {
    match kind {
        RemoteKind::GitLab => "GitLab",
        RemoteKind::GitHub => "GitHub",
        RemoteKind::Other => "browser",
    }
}

pub fn of_branch<'a>(list: &'a [MergeRequest], branch: &str) -> Option<&'a MergeRequest> {
    list.iter().find(|m| m.is_for(branch))
}

/// The merge requests of the project's local branches, any worktree.
pub fn local<'a>(
    p: &'a Project,
    list: &'a [MergeRequest],
) -> impl Iterator<Item = &'a MergeRequest> {
    list.iter().filter(|m| {
        p.worktrees
            .iter()
            .any(|w| w.branch.as_deref().is_some_and(|b| m.is_for(b)))
    })
}

/// "!812 Title" on one line, after a pipeline dot; the title is cut first.
/// `read`: the pipeline was asked for. A grey dot would then say "none".
pub fn mr_line(m: &MergeRequest, size: f32, read: bool) -> View {
    let color = if read {
        c(pipeline_color(m.pipeline))
    } else {
        white_a(0.0)
    };
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .min_w(px(0.0))
        .child(dot(7.0, color).flex_none())
        .child(mono(m.reference(), size - 1.0, FG2).flex_none())
        .child(
            label(m.title.clone(), size, MUTED)
                .truncate()
                .flex_1()
                .min_w(px(0.0)),
        )
}

pub fn open_in_browser(url: String) {
    spawn(async move {
        if !open_url(url.clone()).await {
            log::warn!("could not open {url}");
        }
    });
}

/// The merge request the panel shows: the one picked in its list, else the
/// worktree's own. Never another branch's unasked.
pub fn shown_mr<'a>(
    list: &'a [MergeRequest],
    chosen: Option<u64>,
    branch: Option<&str>,
) -> Option<&'a MergeRequest> {
    chosen
        .and_then(|n| list.iter().find(|m| m.number == n))
        .or_else(|| branch.and_then(|b| of_branch(list, b)))
}

/// The merge request on show, and the list of every open one at its side.
pub fn panel(
    list: &Rc<Vec<MergeRequest>>,
    chosen: Signal<Option<u64>>,
    branch: Option<&str>,
    kind: RemoteKind,
) -> View {
    let branch = branch.map(str::to_owned);
    let shown = {
        let (list, branch) = (list.clone(), branch.clone());
        computed(move || shown_mr(&list, chosen.get(), branch.as_deref()).map(|m| m.number))
    };
    let detail = {
        let (list, branch) = (list.clone(), branch.clone());
        dynamic(move || match shown.get() {
            Some(number) => list
                .iter()
                .find(|m| m.number == number)
                .map_or_else(view, detail),
            None => none_for(branch.as_deref(), kind),
        })
    };
    view()
        .flex_1()
        .flex_row()
        .min_h(px(0.0))
        .child(
            scroll().flex_1().min_w(px(0.0)).child(
                view()
                    .px(px(28.0))
                    .py(px(22.0))
                    .max_w(px(760.0))
                    .child(detail),
            ),
        )
        .child(side_list(list, shown, chosen, branch.as_deref()))
}

fn detail(m: &MergeRequest) -> View {
    let mut badges = vec![mono(m.reference(), 13.0, MUTED).into_element()];
    if m.draft {
        badges.push(badge("Draft", MUTED).into_element());
    }
    if let Some((s, color)) = status_text(m.merge_status) {
        badges.push(badge(s, color).into_element());
    }
    let pipeline = m.pipeline;
    let url = m.url.clone();
    let description = if m.description.trim().is_empty() {
        label("No description", 13.0, DIM).into_element()
    } else {
        let base = origin(&m.url).to_owned();
        // Formulas read "$5 and $6" wrongly, and images would load from the
        // server without the user's login, so they show their text.
        let options = MarkdownOptions {
            math: false,
            images: false,
            ..MarkdownOptions::default()
        };
        text_view()
            .markdown(m.description.clone())
            .options(options)
            .selectable(true)
            .text_size(px(13.5))
            .text_color(c(FG2))
            .on_link_press(move |e: &TextViewLinkPressEvent| {
                if let Some(url) = absolute(&e.url, &base) {
                    open_in_browser(url);
                }
            })
            .into_element()
    };
    view()
        .gap(px(10.0))
        .child(view().flex_row().items_center().gap(px(8.0)).child(badges))
        .child(label(m.title.clone(), 18.0, FG).font_weight(FontWeight(650)))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .flex_wrap()
                .child(label(m.author.clone(), 12.0, FG2).font_weight(FontWeight::SEMIBOLD))
                .child(label("wants to merge", 12.0, MUTED))
                .child(mono(m.source_branch.clone(), 12.0, FG2))
                .child(label("into", 12.0, MUTED))
                .child(mono(m.target_branch.clone(), 12.0, FG2))
                .child(label(
                    format!("· updated {}", ago_long(m.updated_at)),
                    12.0,
                    MUTED,
                )),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .pt(px(2.0))
                .child(dot(8.0, c(pipeline_color(pipeline))))
                .child(label(pipeline_text(pipeline), 12.0, FG2))
                .child(view().flex_1())
                .child(key_button(
                    format!("Open in {}", site(m.forge)),
                    "mod+o",
                    move || {
                        open_in_browser(url.clone());
                    },
                )),
        )
        .child(view().h(px(1.0)).bg(hairline()).my(px(6.0)))
        .child(description)
}

/// The calm left side when the worktree's branch has no merge request.
fn none_for(branch: Option<&str>, kind: RemoteKind) -> View {
    let what = if kind == RemoteKind::GitHub {
        "pull request"
    } else {
        "merge request"
    };
    let title = match branch {
        Some(b) => format!("No {what} for {b}"),
        None => format!("No {what} for this worktree"),
    };
    view()
        .gap(px(6.0))
        .pt(px(8.0))
        .child(label(title, 15.0, FG).font_weight(FontWeight::SEMIBOLD))
        .child(label("Pick one on the right to read it.", 13.0, MUTED))
}

fn badge(s: &'static str, color: u32) -> View {
    view()
        .flex_none()
        .px(px(7.0))
        .py(px(1.0))
        .rounded(px(5.0))
        .bg(ca(color, 0.14))
        .child(label(s, 11.0, color).font_weight(FontWeight::SEMIBOLD))
}

/// Every open merge request of the project, those of local branches first.
fn side_list(
    list: &[MergeRequest],
    shown: Memo<Option<u64>>,
    chosen: Signal<Option<u64>>,
    branch: Option<&str>,
) -> View {
    let mut sorted: Vec<&MergeRequest> = list.iter().collect();
    // The worktree's own first, then the others, newest first as they came.
    sorted.sort_by_key(|m| !branch.is_some_and(|b| m.is_for(b)));
    let rows: Vec<View> = sorted
        .into_iter()
        .map(|m| {
            let number = m.number;
            view()
                .mx(px(8.0))
                .py(px(7.0))
                .px(px(10.0))
                .gap(px(3.0))
                .rounded(px(7.0))
                .cursor(Cursor::Pointer)
                .bg(move || {
                    if shown.get() == Some(number) {
                        ca(ACCENT, 0.16)
                    } else {
                        white_a(0.0)
                    }
                })
                .hover(|s| s.bg(white_a(0.04)))
                .on_press(move || chosen.set(Some(number)))
                .child(mr_line(m, 12.0, m.pipeline.is_some()))
                .child(
                    mono(m.source_branch.clone(), 11.0, DIM)
                        .truncate()
                        .pl(px(13.0)),
                )
        })
        .collect();
    let title = match list.first().map(|m| m.forge) {
        Some(RemoteKind::GitHub) => "Open pull requests",
        _ => "Open merge requests",
    };
    let count = list.len();
    view()
        .w(px(280.0))
        .flex_none()
        .border_l_1()
        .border_color(hairline())
        .child(
            section(format!("{title} · {count}"))
                .pt(px(14.0))
                .px(px(18.0))
                .pb(px(6.0)),
        )
        .child(scroll().flex_1().child(view().pb(px(10.0)).child(rows)))
}

/// The scheme and host of a web URL, without its path.
fn origin(url: &str) -> &str {
    let after_scheme = url.find("://").map_or(0, |i| i + 3);
    url[after_scheme..]
        .find('/')
        .map_or(url, |i| &url[..after_scheme + i])
}

/// The URL a link of a description opens: a path is on the merge request's
/// server; only web links open.
fn absolute(url: &str, origin: &str) -> Option<String> {
    if url.starts_with("https://") || url.starts_with("http://") {
        Some(url.to_owned())
    } else if url.starts_with('/') && !url.starts_with("//") {
        Some(format!("{origin}{url}"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_open_on_the_server() {
        let o = origin("https://gitlab.example.com/acme/shop/-/merge_requests/3");
        assert_eq!(o, "https://gitlab.example.com");
        assert_eq!(
            absolute("/uploads/a.png", o).as_deref(),
            Some("https://gitlab.example.com/uploads/a.png")
        );
        assert_eq!(
            absolute("https://x.test/a", o).as_deref(),
            Some("https://x.test/a")
        );
        assert_eq!(absolute("#heading", o), None);
        assert_eq!(absolute("javascript:alert(1)", o), None);
        assert_eq!(absolute("//evil.test", o), None);
    }

    fn mr(number: u64, branch: &str) -> MergeRequest {
        MergeRequest {
            forge: RemoteKind::GitLab,
            number,
            title: String::new(),
            description: String::new(),
            url: String::new(),
            source_branch: branch.to_owned(),
            target_branch: "main".to_owned(),
            from_fork: false,
            draft: false,
            author: String::new(),
            merge_status: MergeStatus::Unknown,
            pipeline: None,
            updated_at: 0,
        }
    }

    #[test]
    fn shows_no_other_branch_s_merge_request_unasked() {
        let list = [mr(512, "feat/a"), mr(498, "fix/b")];
        let number = |chosen, branch| shown_mr(&list, chosen, branch).map(|m| m.number);
        assert_eq!(number(None, Some("main")), None);
        assert_eq!(number(None, None), None);
        assert_eq!(number(None, Some("fix/b")), Some(498));
        assert_eq!(number(Some(512), Some("fix/b")), Some(512));
        assert_eq!(number(Some(1), Some("main")), None);
    }
}
