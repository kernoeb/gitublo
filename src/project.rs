//! One project: its worktrees, changed files, history and the diff.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gitublo_core::{
    ChangeSummary, ChangedFile, Commit, FileStatus, MergeRequest, Project, RemoteKind, Worktree,
};
use nsh_base::{DiffInline, DiffLayout, DiffView, DiffViewApi, DiffViewClasses, diff_view};
use nsh_core::element::desktop::title_bar as window_title_bar;
use nsh_core::prelude::*;

use crate::Ctx;
use crate::data::{self, BIG, Big, Changes, Diff};
use crate::icons;
use crate::merge_requests::{mr_line, of_branch, open_in_browser, panel, site};
use crate::style::{
    ACCENT, AMBER, BG, CHROME, DIM, FG, FG2, GREEN, MONO, MUTED, RED, ago_long, c, ca, changed,
    day_label, format_size, hairline, plural, tilde, white_a,
};
use crate::widgets::{
    avatars, commit_line, label, mono, outline_button, pill_switch, section, tile,
};

#[derive(Clone)]
enum Load<T> {
    Loading,
    Ready(T),
    Failed(String),
}

// Every write is news: a reload may bring equal data, and comparing whole diffs costs more than a redraw.
impl<T> PartialEq for Load<T> {
    fn eq(&self, _: &Self) -> bool {
        false
    }
}

/// What the diff panel shows. Files are named by path and commits by sha, so
/// a reload that reorders the lists keeps showing the same one.
#[derive(Clone, PartialEq, Debug)]
enum Shown {
    /// The worktree's changes; the file selected, if any, is scrolled to.
    Working(Option<String>),
    /// A changed file too big for the `DiffView`, as plain lines.
    BigFile(String),
    Commit(String),
}

/// What makes the open worktree's data stale: a reload of the project
/// that changed it gives a new key.
#[derive(Clone, PartialEq)]
struct WorktreeKey {
    path: PathBuf,
    branch: Option<String>,
    changes: ChangeSummary,
    head: Option<String>,
    /// Watcher reloads of the project: an edit that keeps the line counts, or
    /// a new HEAD in a linked worktree, changes nothing else here.
    reload: u64,
}

pub fn project_screen(ctx: &Ctx, id: &str) -> View {
    let projects = ctx.projects;
    let project = {
        let id = id.to_owned();
        computed(move || projects.with(|ps| ps.iter().find(|p| p.id == id).cloned()))
    };
    let reloads = {
        let (id, reloads) = (id.to_owned(), ctx.reloads);
        computed(move || reloads.with(|r| r.get(&id).copied().unwrap_or(0)))
    };
    // By path: a reload can add, drop or reorder linked worktrees.
    let worktree = signal(None::<PathBuf>);
    let state = mr_state(ctx, id, worktree);
    let MrState {
        mrs, tab, chosen, ..
    } = state;
    let key = computed(move || {
        let p = project.get()?;
        let w = worktree
            .with(|sel| {
                sel.as_ref()
                    .and_then(|s| p.worktrees.iter().find(|w| &w.path == s))
            })
            .or(p.worktrees.first())?;
        let head = if w.is_main {
            p.last_commit.as_ref().map(|c| c.sha.clone())
        } else {
            None
        };
        Some(WorktreeKey {
            path: w.path.clone(),
            branch: w.branch.clone(),
            changes: w.changes.clone(),
            head,
            reload: reloads.get(),
        })
    });
    let changes = signal(Load::<Rc<Changes>>::Loading);
    let commits = signal(Load::<Rc<Vec<Commit>>>::Loading);
    let shown = signal(Shown::Working(None));
    let path_changed = computed(move || key.with(|k| k.as_ref().map(|k| k.path.clone())));
    // A new worktree resets the selection; a reload of the same one keeps it.
    let first = Cell::new(true);
    effect(move || {
        path_changed.get();
        untracked(|| shown.set(Shown::Working(None)));
        // The first run keeps the merge request a card asked for.
        if !first.replace(false) {
            untracked(|| chosen.set(None));
        }
    });
    load_worktree(key, changes, commits);
    let rows = Rc::new(RefCell::new(HashMap::new()));
    let history_list = element_ref();
    bind_keys(
        ctx,
        Keys {
            project,
            worktree,
            key,
            commits,
            shown,
            state,
            rows: rows.clone(),
            history_list,
        },
    );
    let exists = computed(move || project.with(Option::is_some));
    let body = dynamic(move || {
        exists.get().then(|| {
            view()
                .flex_1()
                .flex_row()
                .min_h(px(0.0))
                .child(aside(project, worktree, key, changes, shown, (mrs, tab)))
                .child(history(key, commits, shown, (rows.clone(), history_list)))
                .child(diff_panel(key, changes, commits, shown, state))
        })
    });
    view()
        .flex_1()
        .child(dynamic({
            let ctx = ctx.clone();
            move || match project.get() {
                Some(p) => title_bar(&ctx, &p),
                None => title_bar_gone(&ctx),
            }
        }))
        .child(body)
}

/// The project's merge requests, and what the diff column shows of them. A
/// card of "Needs attention" asks for one merge request and its worktree.
fn mr_state(ctx: &Ctx, id: &str, worktree: Signal<Option<PathBuf>>) -> MrState {
    let mrs = {
        let (id, mrs) = (id.to_owned(), ctx.mrs);
        computed(move || Rc::new(mrs.with(|m| m.get(&id).cloned().unwrap_or_default())))
    };
    // 0: the changes, 1: the merge requests.
    let tab = signal(0usize);
    let chosen = signal(None::<u64>);
    if let Some(focus) = ctx.focus.take() {
        let path = ctx.project(id).and_then(|p| {
            p.worktrees
                .iter()
                .find(|w| w.branch.as_deref() == Some(focus.branch.as_str()))
                .map(|w| w.path.clone())
        });
        worktree.set(path);
        tab.set(1);
        chosen.set(Some(focus.number));
    }
    let kind = ctx
        .project(id)
        .and_then(|p| p.remote.map(|r| r.kind))
        .unwrap_or(RemoteKind::GitLab);
    MrState {
        mrs,
        tab,
        chosen,
        kind,
        inline: signal(2usize),
        layout: signal(1usize),
    }
}

/// Loads the changes and the history of the worktree on show, again when it changes.
fn load_worktree(
    key: Memo<Option<WorktreeKey>>,
    changes: Signal<Load<Rc<Changes>>>,
    commits: Signal<Load<Rc<Vec<Commit>>>>,
) {
    // Loads can end in any order: only the one started last may land.
    let generation = Rc::new(Cell::new(0u64));
    effect(move || {
        let Some(k) = key.get() else { return };
        let current = generation.get() + 1;
        generation.set(current);
        let (path, branch) = (k.path.clone(), k.branch.clone());
        // Only the first load blanks the panels: a refresh swaps the data in place.
        let latest = generation.clone();
        spawn(async move {
            let loaded = blocking(move || data::load_changes(&path)).await;
            if latest.get() != current {
                return;
            }
            changes.set(match loaded {
                Ok(Ok(c)) => Load::Ready(Rc::new(c)),
                Ok(Err(e)) => Load::Failed(e),
                Err(e) => Load::Failed(e.to_string()),
            });
        });
        let path = k.path.clone();
        let latest = generation.clone();
        spawn(async move {
            let loaded = blocking(move || data::load_commits(&path, branch.as_deref())).await;
            if latest.get() != current {
                return;
            }
            commits.set(match loaded {
                Ok(Ok(c)) => Load::Ready(Rc::new(c)),
                Ok(Err(e)) => Load::Failed(e),
                Err(e) => Load::Failed(e.to_string()),
            });
        });
    });
}

fn back_button(ctx: &Ctx) -> View {
    let open = ctx.open;
    view()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .h(px(26.0))
        .px(px(6.0))
        .rounded(px(6.0))
        .cursor(Cursor::Pointer)
        .window_drag(false)
        .hover(|s| s.bg(white_a(0.06)))
        .on_press(move || open.set(None))
        .child(icons::back(14.0, c(MUTED)))
        .child(label("All projects", 13.0, MUTED))
}

fn bar_row() -> View {
    view()
        .h(px(44.0))
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .pl(move || window_title_bar().left + px(12.0))
        .pr(move || window_title_bar().right + px(16.0))
        .bg(c(CHROME))
        .border_b_1()
        .border_color(hairline())
        .window_drag(true)
}

fn title_bar_gone(ctx: &Ctx) -> View {
    bar_row()
        .child(back_button(ctx))
        .child(label("This repository is no longer there", 13.0, DIM))
}

fn title_bar(ctx: &Ctx, p: &Project) -> View {
    let mut facts = Vec::new();
    if let Some(tag) = &p.latest_tag {
        facts.push(format!(
            "{} since {tag}",
            plural(p.commits_since_tag as usize, "commit", "commits")
        ));
    }
    facts.push(plural(p.worktrees.len(), "worktree", "worktrees"));
    if p.stashes > 0 {
        facts.push(plural(p.stashes as usize, "stash", "stashes"));
    }
    let remote = p.remote.clone().map(|r| {
        let url = r.web_url.clone();
        outline_button(format!("Open in {}", site(r.kind)), move || {
            open_in_browser(url.clone());
        })
    });
    let star = {
        let ctx = ctx.clone();
        let id = p.id.clone();
        let fav_id = id.clone();
        let prefs = ctx.prefs;
        view()
            .size(px(24.0))
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor(Cursor::Pointer)
            .window_drag(false)
            .hover(|s| s.bg(white_a(0.06)))
            .on_press(move || ctx.edit_prefs(|pr| pr.toggle_favourite(&id)))
            .child(dynamic(move || {
                let on = prefs.with(|pr| pr.is_favourite(&fav_id));
                icons::star(14.0, if on { c(AMBER) } else { white_a(0.22) })
            }))
    };
    let menu_ctx = ctx.clone();
    let menu_id = p.id.clone();
    bar_row()
        .on_context_menu(move |_: &ContextMenuEvent| {
            crate::dashboard::project_menu(&menu_ctx, &menu_id);
        })
        .child(back_button(ctx))
        .child(tile(&p.name, 24.0))
        .child(label(p.name.clone(), 15.0, FG).font_weight(FontWeight(650)))
        .child(star)
        .child(
            mono(tilde(&p.path), 12.0, DIM)
                .truncate()
                .flex_shrink(1.0)
                .min_w(px(0.0)),
        )
        .child(view().flex_1())
        .child(label(facts.join(" · "), 12.0, MUTED).flex_none())
        .child(remote)
}

fn status_letter(s: FileStatus) -> (&'static str, u32) {
    match s {
        FileStatus::Modified => ("M", AMBER),
        FileStatus::Added => ("A", GREEN),
        FileStatus::Deleted => ("D", RED),
        FileStatus::Renamed => ("R", ACCENT),
        FileStatus::Untracked => ("U", DIM),
    }
}

fn aside(
    project: Memo<Option<Project>>,
    worktree: Signal<Option<PathBuf>>,
    key: Memo<Option<WorktreeKey>>,
    changes: Signal<Load<Rc<Changes>>>,
    shown: Signal<Shown>,
    (mrs, tab): (Memo<Rc<Vec<MergeRequest>>>, Signal<usize>),
) -> View {
    let worktrees = dynamic(move || {
        let p = project.get()?;
        let list = mrs.get();
        let count = p.worktrees.len();
        let rows: Vec<View> = p
            .worktrees
            .iter()
            .map(|w| {
                let mr = w.branch.as_deref().and_then(|b| of_branch(&list, b));
                worktree_card(w, worktree, key, mr, tab)
            })
            .collect();
        Some(
            view()
                .child(
                    section(format!("Worktrees · {count}"))
                        .pt(px(14.0))
                        .px(px(16.0))
                        .pb(px(6.0)),
                )
                .child(rows),
        )
    });
    let files = dynamic(move || {
        let list = match changes.get() {
            Load::Loading => {
                return view()
                    .child(
                        section("Changed files")
                            .pt(px(18.0))
                            .px(px(16.0))
                            .pb(px(6.0)),
                    )
                    .child(label("Loading", 12.0, DIM).px(px(18.0)).py(px(6.0)));
            }
            Load::Failed(e) => {
                return view()
                    .child(
                        section("Changed files")
                            .pt(px(18.0))
                            .px(px(16.0))
                            .pb(px(6.0)),
                    )
                    .child(label(e, 12.0, RED).px(px(18.0)).py(px(6.0)));
            }
            Load::Ready(c) => c,
        };
        let count = list.files.len();
        let empty = list
            .files
            .is_empty()
            .then(|| label("No changes", 12.0, DIM).px(px(18.0)).py(px(6.0)));
        let rows = file_list(list.clone(), shown);
        view()
            .flex_1()
            .min_h(px(0.0))
            .child(
                section(format!("Changed files · {count}"))
                    .pt(px(18.0))
                    .px(px(16.0))
                    .pb(px(6.0)),
            )
            .child(empty)
            .child(rows)
    });
    view()
        .w(px(240.0))
        .flex_none()
        .bg(c(CHROME))
        .border_r_1()
        .border_color(hairline())
        .overflow_hidden()
        .child(worktrees)
        .child(view().flex_1().min_h(px(0.0)).child(files))
}

/// One worktree: its branch, folder, changes and sync. Pressing it selects it.
fn worktree_card(
    w: &Worktree,
    worktree: Signal<Option<PathBuf>>,
    key: Memo<Option<WorktreeKey>>,
    mr: Option<&MergeRequest>,
    tab: Signal<usize>,
) -> View {
    let mr = mr.map(|m| {
        let path = w.path.clone();
        mr_line(m, 12.0, true).pt(px(2.0)).on_press(move || {
            worktree.set(Some(path.clone()));
            tab.set(1);
        })
    });
    let path = w.path.clone();
    let shown_path = w.path.clone();
    let (state, color) = if w.merged {
        ("Merged".to_owned(), AMBER)
    } else if changed(&w.changes) > 0 {
        (format!("{} changed", changed(&w.changes)), AMBER)
    } else {
        ("Clean".to_owned(), DIM)
    };
    let sync = match w.sync {
        Some(s) => format!("↑{} ↓{}", s.ahead, s.behind),
        None => "No upstream".to_owned(),
    };
    view()
        .mx(px(8.0))
        .p(px(10.0))
        .gap(px(4.0))
        .rounded(px(8.0))
        .cursor(Cursor::Pointer)
        .bg(move || {
            if key.with(|k| k.as_ref().is_some_and(|k| k.path == shown_path)) {
                ca(ACCENT, 0.16)
            } else {
                white_a(0.0)
            }
        })
        .hover(|s| s.bg(white_a(0.04)))
        .on_press(move || worktree.set(Some(path.clone())))
        .child(
            mono(
                w.branch.clone().unwrap_or_else(|| "Detached HEAD".into()),
                12.0,
                FG,
            )
            .font_weight(FontWeight::SEMIBOLD)
            .truncate(),
        )
        .child(mono(tilde(&w.path), 11.0, DIM).truncate())
        .child(
            view()
                .flex_row()
                .gap(px(10.0))
                .child(label(state, 12.0, color))
                .child(label(sync, 12.0, FG2)),
        )
        .child(mr)
}

fn file_list(changes: Rc<Changes>, shown: Signal<Shown>) -> VirtualList {
    let count = changes.files.len();
    virtual_list(count, move |at| {
        let i = at.index();
        let Some(f) = changes.files.get(i) else {
            return view();
        };
        let (letter, color) = status_letter(f.status);
        let counts = match (f.added, f.deleted) {
            (0, 0) => String::new(),
            (0, d) => format!("−{d}"),
            (a, 0) => format!("+{a}"),
            (a, d) => format!("+{a} −{d}"),
        };
        let big = f.size_bytes > BIG;
        let path = f.path.clone();
        let selected = {
            let path = path.clone();
            move || {
                shown.with(
                    |s| matches!(s, Shown::Working(Some(x)) | Shown::BigFile(x) if *x == path),
                )
            }
        };
        view()
            .mx(px(8.0))
            .py(px(6.0))
            .px(px(10.0))
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .rounded(px(6.0))
            .cursor(Cursor::Pointer)
            .bg(move || {
                if selected() {
                    white_a(0.06)
                } else {
                    white_a(0.0)
                }
            })
            .hover(|s| s.bg(white_a(0.04)))
            .on_press(move || {
                shown.set(if big {
                    Shown::BigFile(path.clone())
                } else {
                    Shown::Working(Some(path.clone()))
                });
            })
            .child(
                label(letter, 11.0, color)
                    .font_weight(FontWeight::BOLD)
                    .w(px(14.0)),
            )
            .child(label(f.path.clone(), 12.0, FG).truncate().flex_1())
            .child(label(
                if big {
                    format_size(f.size_bytes)
                } else {
                    counts
                },
                11.0,
                DIM,
            ))
    })
    .estimated_item_size(px(28.0))
    .flex_1()
}

/// A history row: a commit, with its day heading when it starts a day.
struct Row {
    day: Option<String>,
    commit: usize,
}

fn history(
    key: Memo<Option<WorktreeKey>>,
    commits: Signal<Load<Rc<Vec<Commit>>>>,
    shown: Signal<Shown>,
    (refs, list_ref): (CommitRows, ElementRef),
) -> View {
    let list =
        dynamic(move || {
            let commits = match commits.get() {
                Load::Loading => {
                    return Some(
                        view()
                            .p(px(14.0))
                            .child(label("Loading history", 12.0, DIM)),
                    );
                }
                Load::Failed(e) => return Some(view().p(px(14.0)).child(label(e, 12.0, RED))),
                Load::Ready(c) => c,
            };
            if commits.is_empty() {
                return Some(view().p(px(14.0)).child(label("No commits yet", 12.0, DIM)));
            }
            let mut rows = Vec::new();
            let mut last_day = String::new();
            for (i, cm) in commits.iter().enumerate() {
                let day = day_label(cm.time);
                let starts = day != last_day;
                last_day.clone_from(&day);
                rows.push(Row {
                    day: starts.then_some(day),
                    commit: i,
                });
            }
            let rows = Rc::new(rows);
            let count = rows.len();
            let refs = refs.clone();
            Some(
                view().flex_1().min_h(px(0.0)).child(
                    virtual_list(count, move |at| {
                        let rows = rows.clone();
                        let commits = commits.clone();
                        let refs = refs.clone();
                        dynamic(move || {
                            let row = rows.get(at.index())?;
                            let cm = &commits[row.commit];
                            // Lets the arrow keys scroll to a row on screen.
                            let handle = element_ref();
                            refs.borrow_mut().insert(cm.sha.clone(), handle);
                            let (refs, sha) = (refs.clone(), cm.sha.clone());
                            cleanup(move || {
                                let mut refs = refs.borrow_mut();
                                if refs.get(&sha) == Some(&handle) {
                                    refs.remove(&sha);
                                }
                            });
                            Some(
                                view()
                                    .child(row.day.clone().map(|day| {
                                        section(day).px(px(14.0)).pt(px(10.0)).pb(px(4.0))
                                    }))
                                    .element_ref(&handle)
                                    .child(commit_row(cm, shown)),
                            )
                        })
                    })
                    .estimated_item_size(px(62.0))
                    .element_ref(&list_ref)
                    .flex_1(),
                ),
            )
        });
    let branch = move || {
        key.with(|k| {
            k.as_ref()
                .map(|k| k.branch.clone().unwrap_or_else(|| "Detached HEAD".into()))
        })
        .unwrap_or_default()
    };
    view()
        .w(px(380.0))
        .flex_none()
        .border_r_1()
        .border_color(hairline())
        .overflow_hidden()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .h(px(41.0))
                .flex_none()
                .px(px(14.0))
                .border_b_1()
                .border_color(hairline())
                .child(label("History", 13.0, FG).font_weight(FontWeight::SEMIBOLD))
                .child(
                    text(branch)
                        .font_family(MONO)
                        .text_size(px(12.0))
                        .text_color(c(DIM))
                        .truncate(),
                ),
        )
        .child(view().flex_1().min_h(px(0.0)).child(list))
}

/// A commit in the history: its subject, authors, age and short sha.
fn commit_row(cm: &Commit, shown: Signal<Shown>) -> View {
    let sha = cm.sha.clone();
    let shown_sha = cm.sha.clone();
    view()
        .gap(px(5.0))
        .py(px(9.0))
        .px(px(14.0))
        .border_b_1()
        .border_color(white_a(0.05))
        .cursor(Cursor::Pointer)
        .bg(move || {
            if shown.with(|s| matches!(s, Shown::Commit(x) if *x == shown_sha)) {
                ca(ACCENT, 0.14)
            } else {
                white_a(0.0)
            }
        })
        .hover(|s| s.bg(white_a(0.04)))
        .on_press(move || {
            let next = if shown.with_untracked(|s| matches!(s, Shown::Commit(x) if *x == sha)) {
                Shown::Working(None)
            } else {
                Shown::Commit(sha.clone())
            };
            shown.set(next);
        })
        .child(commit_line(
            cm.kind.as_deref(),
            cm.scope.as_deref(),
            &cm.subject,
        ))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(avatars(&cm.authors))
                .child(
                    label(
                        format!("{} · {}", cm.authors.join(", "), ago_long(cm.time)),
                        12.0,
                        MUTED,
                    )
                    .truncate()
                    .flex_1(),
                )
                .child(mono(cm.short_sha.clone(), 11.0, MUTED)),
        )
}

/// The project's merge requests and which one the diff column shows.
#[derive(Clone, Copy)]
struct MrState {
    mrs: Memo<Rc<Vec<MergeRequest>>>,
    tab: Signal<usize>,
    chosen: Signal<Option<u64>>,
    kind: RemoteKind,
    /// The diff's switches: 0 lines, 1 words, 2 characters; 0 split, 1 unified.
    inline: Signal<usize>,
    layout: Signal<usize>,
}

/// The diff, and over it, when its tab is chosen, the merge request panel: the
/// diff stays below with its scroll, and both keep the column's full width.
fn diff_panel(
    key: Memo<Option<WorktreeKey>>,
    changes: Signal<Load<Rc<Changes>>>,
    commits: Signal<Load<Rc<Vec<Commit>>>>,
    shown: Signal<Shown>,
    mr: MrState,
) -> View {
    let MrState {
        mrs,
        tab,
        chosen,
        kind,
        inline,
        layout,
    } = mr;
    let has_mrs = computed(move || mrs.with(|l| !l.is_empty()));
    let mr_tab = computed(move || tab.get() == 1 && has_mrs.get());
    let branch = computed(move || key.with(|k| k.as_ref().and_then(|k| k.branch.clone())));
    let dref = component_ref::<DiffView>();
    let extra = chosen_diff(key, shown);
    // Scrolls to the chosen file once the DiffView shows the worktree's patch.
    effect(move || {
        let Shown::Working(Some(path)) = shown.get() else {
            return;
        };
        set_timeout(Duration::from_millis(30), move || {
            if let Some(api) = dref.api::<DiffViewApi>() {
                api.scroll_to_file(path.clone());
            }
        });
    });
    let header = dynamic(move || (!mr_tab.get()).then(|| diff_header(changes, commits, shown)));
    let body = diff_body(key, changes, extra, shown, dref, (inline, layout));
    let tabs: &'static [&'static str] = if kind == RemoteKind::GitHub {
        &["Changes", "Pull request"]
    } else {
        &["Changes", "Merge request"]
    };
    let overlay = dynamic(move || {
        mr_tab.get().then(|| {
            view()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .right(px(0.0))
                .bottom(px(0.0))
                .bg(c(BG))
                .child(panel(&mrs.get(), chosen, branch.get().as_deref()))
        })
    });
    view()
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .h(px(41.0))
                .flex_none()
                .px(px(16.0))
                .border_b_1()
                .border_color(hairline())
                .child(dynamic(move || has_mrs.get().then(|| pill_switch(tabs, tab, 22.0, 12.0))))
                .child(header)
                .child(dynamic(move || {
                    if mr_tab.get() {
                        return None;
                    }
                    // The switches only change the DiffView, not plain lines.
                    let plain = match shown.get() {
                        Shown::BigFile(_) => true,
                        Shown::Commit(_) => matches!(extra.get(), Load::Ready(Diff::Big(_))),
                        Shown::Working(_) => matches!(changes.get(), Load::Ready(c) if matches!(c.diff, Diff::Big(_))),
                    };
                    (!plain).then(|| {
                        view()
                            .flex_row()
                            .flex_none()
                            .gap(px(10.0))
                            .child(pill_switch(&["Lines", "Words", "Characters"], inline, 22.0, 12.0))
                            .child(pill_switch(&["Split", "Unified"], layout, 22.0, 12.0))
                    })
                })),
        )
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .relative()
                .child(body)
                .child(overlay),
        )
}

/// The diff itself: the `DiffView`, plain lines, or a message.
fn diff_body(
    key: Memo<Option<WorktreeKey>>,
    changes: Signal<Load<Rc<Changes>>>,
    extra: Signal<Load<Diff>>,
    shown: Signal<Shown>,
    dref: ComponentRef<DiffView>,
    (inline, layout): (Signal<usize>, Signal<usize>),
) -> AnyElement {
    // Always `Ready`: `Load` makes every new value count as a change.
    let content = computed(move || {
        Load::Ready(match shown.get() {
            Shown::Working(_) => match changes.get() {
                Load::Loading => Err(("Loading changes".to_owned(), DIM)),
                Load::Failed(e) => Err((e, RED)),
                Load::Ready(c) if c.files.is_empty() => {
                    Err(("No changes in this worktree".to_owned(), DIM))
                }
                Load::Ready(c) => Ok(c.diff.clone()),
            },
            _ => match extra.get() {
                Load::Loading => Err(("Loading diff".to_owned(), DIM)),
                Load::Failed(e) => Err((e, RED)),
                Load::Ready(d) => Ok(d),
            },
        })
    });
    // The patch on screen. A reload of the same diff only changes this text,
    // so the DiffView stays and keeps its scroll position.
    let patch = signal(None::<SharedString>);
    let others = Rc::new(Cell::new(0u64));
    let body_key = computed(move || {
        let worktree = key.with(|k| k.as_ref().map(|k| k.path.clone()));
        content.with(|d| {
            if let Load::Ready(Ok(Diff::Patch(text))) = d {
                let text = SharedString::from(text.clone());
                untracked(|| patch.set(Some(text)));
                let commit = shown.with(|s| match s {
                    Shown::Commit(sha) => Some(sha.clone()),
                    _ => None,
                });
                Body::Patch(worktree, commit)
            } else {
                // Anything else is drawn again each time.
                others.set(others.get() + 1);
                Body::Other(others.get())
            }
        })
    });
    dynamic(move || {
        let diff = match body_key.get() {
            Body::Patch(..) => None,
            Body::Other(_) => match untracked(|| content.get()) {
                Load::Ready(d) => Some(d),
                Load::Loading | Load::Failed(_) => None,
            },
        };
        match diff {
            Some(Err((e, color))) => message(&e, color),
            Some(Ok(Diff::Failed(e))) => message(&e, RED),
            Some(Ok(Diff::Binary(size))) => {
                message(&format!("Binary file · {}", format_size(size)), DIM)
            }
            Some(Ok(Diff::Big(big))) => big_view(big),
            Some(Ok(Diff::Patch(_))) | None => view().flex_1().min_h(px(0.0)).child(
                diff_view()
                    .component_ref(&dref)
                    .patch(move || patch.get())
                    .inline(move || match inline.get() {
                        0 => DiffInline::None,
                        1 => DiffInline::Word,
                        _ => DiffInline::Char,
                    })
                    .layout(move || {
                        if layout.get() == 0 {
                            DiffLayout::Split
                        } else {
                            DiffLayout::Unified
                        }
                    })
                    .font_size(Points(12.0))
                    .classes(diff_classes())
                    .flex_1(),
            ),
        }
    })
}

/// What the diff panel's body is: a patch of one worktree or commit, which a
/// reload updates in place, or something drawn again on each change.
#[derive(Clone, PartialEq)]
enum Body {
    Patch(Option<PathBuf>, Option<String>),
    Other(u64),
}

/// The diff of a commit or of a big file, loaded when chosen.
fn chosen_diff(key: Memo<Option<WorktreeKey>>, shown: Signal<Shown>) -> Signal<Load<Diff>> {
    let extra = signal(Load::<Diff>::Loading);
    // A slow diff must not replace the one chosen after it.
    let generation = Rc::new(Cell::new(0u64));
    effect(move || {
        let s = shown.get();
        let current = generation.get() + 1;
        generation.set(current);
        let Some(k) = untracked(|| key.get()) else {
            return;
        };
        let target = match s {
            Shown::Working(_) => return,
            Shown::Commit(sha) => Err(sha),
            Shown::BigFile(file) => Ok(k.path.join(file)),
        };
        extra.set(Load::Loading);
        let path = k.path.clone();
        let latest = generation.clone();
        spawn(async move {
            let loaded = blocking(move || match target {
                Err(sha) => data::load_commit_diff(&path, &sha),
                Ok(file) => data::big_file(&file, "File"),
            })
            .await;
            if latest.get() != current {
                return;
            }
            extra.set(match loaded {
                Ok(d) => Load::Ready(d),
                Err(e) => Load::Failed(e.to_string()),
            });
        });
    });
    extra
}

/// The diff's title: the commit, the file, or the count of changed files.
fn diff_header(
    changes: Signal<Load<Rc<Changes>>>,
    commits: Signal<Load<Rc<Vec<Commit>>>>,
    shown: Signal<Shown>,
) -> AnyElement {
    dynamic(move || {
        let row = view()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .flex_1()
            .min_w(px(0.0));
        match shown.get() {
            Shown::Commit(sha) => {
                let Load::Ready(list) = commits.get() else {
                    return row;
                };
                let Some(cm) = list.iter().find(|c| c.sha == sha).cloned() else {
                    return row;
                };
                row.child(mono(cm.short_sha.clone(), 12.0, MUTED).flex_none())
                    .child(
                        label(cm.subject.clone(), 12.0, FG)
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .min_w(px(0.0))
                            .flex_shrink(1.0),
                    )
                    .child(
                        outline_button("Show changes", move || {
                            shown.set(Shown::Working(None));
                        })
                        .flex_none(),
                    )
            }
            Shown::Working(Some(path)) | Shown::BigFile(path) => {
                let Load::Ready(c) = changes.get() else {
                    return row;
                };
                let Some(f) = c.files.iter().find(|f| f.path == path).cloned() else {
                    return row;
                };
                file_header(row, &f)
            }
            Shown::Working(None) => {
                let Load::Ready(c) = changes.get() else {
                    return row;
                };
                let (a, d) = c.files.iter().fold((0u32, 0u32), |(a, d), f| {
                    (a.saturating_add(f.added), d.saturating_add(f.deleted))
                });
                row.child(
                    label(
                        plural(c.files.len(), "changed file", "changed files"),
                        12.0,
                        FG,
                    )
                    .font_weight(FontWeight::SEMIBOLD)
                    .min_w(px(0.0))
                    .truncate(),
                )
                .child((a > 0).then(|| label(format!("+{a}"), 12.0, GREEN).flex_none()))
                .child((d > 0).then(|| label(format!("−{d}"), 12.0, RED).flex_none()))
            }
        }
    })
}

fn file_header(row: View, f: &ChangedFile) -> View {
    row.child(
        mono(f.path.clone(), 12.0, FG)
            .font_weight(FontWeight::SEMIBOLD)
            .truncate()
            .min_w(px(0.0))
            .flex_shrink(1.0),
    )
    .child((f.added > 0).then(|| label(format!("+{}", f.added), 12.0, GREEN).flex_none()))
    .child((f.deleted > 0).then(|| label(format!("−{}", f.deleted), 12.0, RED).flex_none()))
}

fn message(s: &str, color: u32) -> View {
    view()
        .flex_1()
        .items_center()
        .justify_center()
        .p(px(24.0))
        .child(label(s.to_owned(), 13.0, color))
}

/// A text too big for the `DiffView`: numbered plain lines, read from the map
/// as they scroll into view.
fn big_view(big: Arc<Big>) -> View {
    let count = big.lines;
    let digits = u8::try_from(count.max(1).to_string().len()).map_or(20.0, f32::from);
    let note = format!(
        "{} · {} · {} · too big to compare, shown as plain text",
        big.what,
        format_size(big.size),
        plural(count, "line", "lines")
    );
    let list = virtual_list(count, move |at| {
        let big = big.clone();
        view()
            .h(px(18.0))
            .flex_row()
            .items_center()
            .gap(px(12.0))
            .px(px(12.0))
            .child(
                text(move || (at.index() + 1).to_string())
                    .font_family(MONO)
                    .text_size(px(11.0))
                    .text_color(c(DIM))
                    .w(px(digits * 7.0 + 4.0))
                    .flex_none(),
            )
            .child(
                text(move || {
                    let i = at.index();
                    big.file.lines(i..i + 1).pop().unwrap_or_default()
                })
                .font_family(MONO)
                .text_size(px(12.0))
                .text_color(c(FG2))
                .truncate()
                .flex_1(),
            )
    })
    .estimated_item_size(px(18.0))
    .flex_1();
    view()
        .flex_1()
        .min_h(px(0.0))
        .child(
            view()
                .px(px(16.0))
                .py(px(8.0))
                .bg(ca(AMBER, 0.08))
                .border_b_1()
                .border_color(hairline())
                .child(label(note, 12.0, AMBER)),
        )
        .child(list)
}

/// The mockup's hunk headers: a faint accent wash, muted text.
fn diff_classes() -> DiffViewClasses {
    let mut classes = DiffViewClasses::default();
    classes.separator = Some("bg-primary/10 text-muted-foreground".into());
    classes.file_header = Some("bg-secondary".into());
    classes
}

/// The history rows on screen, by commit sha.
type CommitRows = Rc<RefCell<HashMap<String, ElementRef>>>;

struct Keys {
    project: Memo<Option<Project>>,
    worktree: Signal<Option<PathBuf>>,
    key: Memo<Option<WorktreeKey>>,
    commits: Signal<Load<Rc<Vec<Commit>>>>,
    shown: Signal<Shown>,
    state: MrState,
    rows: CommitRows,
    history_list: ElementRef,
}

/// The project screen's keys. The arrows and Escape wait while a text field
/// has the keyboard; a focused diff keeps its own arrow keys.
fn bind_keys(ctx: &Ctx, k: Keys) {
    let not_editing = KeyOptions {
        when: nsh_core::keymap::When::NotEditing,
        ..KeyOptions::default()
    };
    let open = ctx.open;
    on_key_with("escape", not_editing, move |_| open.set(None));
    let Keys {
        project,
        worktree,
        key,
        commits,
        shown,
        state,
        rows,
        history_list,
    } = k;
    let step = Rc::new(move |down: bool| {
        let Load::Ready(list) = commits.get_untracked() else {
            return;
        };
        if list.is_empty() {
            return;
        }
        let at = shown.with_untracked(|s| match s {
            Shown::Commit(sha) => list.iter().position(|c| c.sha == *sha),
            _ => None,
        });
        let next = match at {
            Some(i) if down => (i + 1).min(list.len() - 1),
            Some(i) => i.saturating_sub(1),
            None => 0,
        };
        let sha = list[next].sha.clone();
        shown.set(Shown::Commit(sha.clone()));
        let row = rows.borrow().get(&sha).copied();
        match row {
            Some(row) => {
                let mut options = RevealOptions::default();
                options.vertical = ScrollAlignment::Nearest;
                options.animated = false;
                row.reveal(options);
            }
            None => history_list.scroll_to_index(
                u32::try_from(next).unwrap_or(u32::MAX),
                percentage(0.5),
                Points(0.0),
                false,
            ),
        }
    });
    let repeat = KeyOptions {
        repeat: true,
        ..not_editing
    };
    let up = step.clone();
    on_key_with("down", repeat, move |_| step(true));
    on_key_with("up", repeat, move |_| up(false));
    let MrState {
        mrs,
        tab,
        inline,
        layout,
        ..
    } = state;
    on_key("shift+mod+d", move |_| layout.update(|l| *l = 1 - *l));
    on_key("mod+l", move |_| inline.update(|i| *i = (*i + 1) % 3));
    on_key("shift+mod+l", move |_| inline.update(|i| *i = (*i + 2) % 3));
    on_key("shift+mod+m", move |_| {
        if mrs.with_untracked(|l| !l.is_empty()) {
            tab.update(|t| *t = 1 - *t);
        }
    });
    on_key("shift+mod+w", move |_| {
        let Some(p) = project.get_untracked() else {
            return;
        };
        let current = key.with_untracked(|k| k.as_ref().map(|k| k.path.clone()));
        let at = p
            .worktrees
            .iter()
            .position(|w| Some(&w.path) == current.as_ref());
        let next = at.map_or(0, |i| (i + 1) % p.worktrees.len().max(1));
        if let Some(w) = p.worktrees.get(next) {
            worktree.set(Some(w.path.clone()));
        }
    });
    let ctx = ctx.clone();
    on_key("mod+o", move |_| {
        let Some(p) = project.get_untracked() else {
            return;
        };
        let branch = key.with_untracked(|k| k.as_ref().and_then(|k| k.branch.clone()));
        crate::keys::open_online(&ctx, &p, branch.as_deref());
    });
}
