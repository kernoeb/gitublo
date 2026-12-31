//! One project: its branches and history, the files of what is selected, the
//! diff of one file, and the merge request panel over them.

use std::cell::Cell;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gitublo_core::{
    BranchBase, ChangeSummary, ChangedFile, Commit, CommitPipelines, CommitStatus, FileStatus,
    MergeRequest, PipelineStatus, Project, Unpushed, Visibility, Worktree,
};
use nsh_base::{
    DiffInline, DiffLayout, DiffView, DiffViewApi, DiffViewClasses, DiffViewEvent, diff_view,
};
use nsh_core::element::desktop::title_bar as window_title_bar;
use nsh_core::prelude::*;

use crate::commit_pipeline;
use crate::data::{self, BIG, Big, Diff, Files};
use crate::icons;
use crate::issue::{self, Issue};
use crate::merge_requests::open_in_browser;
use crate::nav::Move;
use crate::sidebar::{file_manager, show_folder};
use crate::style::{
    ACCENT, AMBER, BG, DIM, FAINT, FG, FG2, FG3, GREEN, GREY, LINK, MONO, MUTED, RED, ago_short, c,
    ca, changed, date_time, day_label, format_size, hairline, plural, selection, short_type,
    tag_color, tilde, white_a,
};
use crate::widgets::SelectableRow;
use crate::widgets::{Badge, badge, faces, filter_field, key_cap, label, mono, section, tile, tip};
use crate::{Ctx, Focus, Pane};

type Tags = std::collections::HashMap<String, Vec<String>>;

/// What the history marks on its commits.
#[derive(Default, PartialEq)]
struct Marks {
    /// The commits of the row's branch that its upstream does not have.
    unpushed: Option<Unpushed>,
    /// The tag names of the tagged commits, by sha.
    tags: Tags,
}

const MIDDLE_W: f32 = 330.0;
const FILES_W: f32 = 280.0;
/// The branch list shows about five rows, then scrolls.
const BRANCHES_MAX_H: f32 = 220.0;

#[derive(Clone)]
pub(crate) enum Load<T> {
    Loading,
    Ready(T),
    Failed(String),
}

// A reload that brings the same data must change nothing on screen: equal
// values notify no one, so nothing is drawn again.
impl<T: PartialEq> PartialEq for Load<T> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Load::Loading, Load::Loading) => true,
            (Load::Ready(a), Load::Ready(b)) => a == b,
            (Load::Failed(a), Load::Failed(b)) => a == b,
            _ => false,
        }
    }
}

/// A row of the branch list: a worktree, or a branch with a merge request
/// and no worktree of its own.
#[derive(Clone, PartialEq, Eq, Debug, Hash)]
pub enum RowKey {
    Worktree(PathBuf),
    Branch(String),
}

/// What the middle column has selected, and the files column shows.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Item {
    Uncommitted,
    Whole,
    Commit(String),
    /// Every commit from the first picked to the last, both included. `shas`
    /// has them as they were picked: a merge can later list others in between.
    Commits {
        anchor: String,
        head: String,
        shas: Rc<Vec<String>>,
    },
}

/// The item the user picked, or the default the screen settled on, and the
/// row it belongs to: a reload of the row keeps it.
#[derive(Clone, PartialEq, Debug)]
struct Pick {
    row: RowKey,
    item: Item,
}

/// The file on screen: a reload keeps it, wherever new files land in the list.
#[derive(Clone, PartialEq, Debug)]
struct FilePick {
    path: String,
    /// Picked by the user: it stays when the filter hides it.
    by_hand: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct BranchRow {
    pub key: RowKey,
    /// None when the HEAD is detached.
    pub branch: Option<String>,
    /// The folder and commit of a detached HEAD, "pr-18 · 3206b0d".
    pub detached: Option<String>,
    pub mr: Option<MergeRequest>,
    pub changed: u32,
    /// Commits its upstream has and it lacks, as far as the last fetch knows.
    pub behind: u32,
    pub merged: bool,
    /// Where git runs, and what the folder button opens.
    pub folder: PathBuf,
    pub is_worktree: bool,
}

impl BranchRow {
    fn title(&self) -> String {
        match (&self.mr, &self.branch) {
            (Some(m), _) => m.title.clone(),
            (None, Some(b)) => b.clone(),
            (None, None) => "Detached HEAD".to_owned(),
        }
    }

    fn badge(&self) -> Option<Badge> {
        if self.merged {
            return Some(Badge::Merged);
        }
        self.mr.as_ref().map(|m| Badge::Pipeline(m.pipeline))
    }

    /// "1 behind · 2 changed". A merged branch is there to be removed, not updated.
    fn counts(&self) -> Option<String> {
        let behind = (self.behind > 0 && !self.merged).then(|| format!("{} behind", self.behind));
        let changed = (self.changed > 0).then(|| format!("{} changed", self.changed));
        let parts: Vec<String> = behind.into_iter().chain(changed).collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    /// Whether the filter keeps it: every word in its title, branch, number,
    /// or the folder and commit of a detached HEAD.
    fn matches(&self, query: &str) -> bool {
        let fields = [
            self.title().to_lowercase(),
            self.branch.clone().unwrap_or_default().to_lowercase(),
            self.mr
                .as_ref()
                .map(MergeRequest::reference)
                .unwrap_or_default(),
            self.detached.clone().unwrap_or_default().to_lowercase(),
        ];
        query
            .to_lowercase()
            .split_whitespace()
            .all(|w| fields.iter().any(|f| f.contains(w)))
    }
}

/// Where a detached HEAD is: its folder and short commit. None on a branch.
fn detached_place(w: &Worktree, repo: &Path) -> Option<String> {
    if w.branch.is_some() {
        return None;
    }
    // In `_wt/pr-18/shop`, a worktree of `shop`, the parent folder is the name that differs.
    let folder = if !w.is_main && w.path.file_name() == repo.file_name() {
        w.path.parent().and_then(Path::file_name)
    } else {
        w.path.file_name()
    };
    let folder = folder.map(|f| f.to_string_lossy().into_owned());
    let sha = w.head.as_ref().map(|h| h.chars().take(7).collect());
    let parts: Vec<String> = folder.into_iter().chain(sha).collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The branch list: worktrees first, then branches with an open merge
/// request, newest first, then the default branch.
pub(crate) fn branch_rows(p: &Project, mrs: &[MergeRequest]) -> Vec<BranchRow> {
    let mr_of = |b: &str| mrs.iter().find(|m| m.is_for(b)).cloned();
    let mut rows: Vec<BranchRow> = p
        .worktrees
        .iter()
        .map(|w| BranchRow {
            key: RowKey::Worktree(w.path.clone()),
            branch: w.branch.clone(),
            detached: detached_place(w, &p.path),
            mr: w.branch.as_deref().and_then(mr_of),
            changed: changed(&w.changes),
            behind: w.sync.map_or(0, |s| s.behind),
            merged: w.merged,
            folder: w.path.clone(),
            is_worktree: true,
        })
        .collect();
    let has = |rows: &[BranchRow], b: &str| rows.iter().any(|r| r.branch.as_deref() == Some(b));
    let mut others: Vec<&MergeRequest> = mrs.iter().filter(|m| !m.from_fork).collect();
    others.sort_by_key(|m| std::cmp::Reverse(m.updated_at));
    for m in others {
        if !has(&rows, &m.source_branch) {
            rows.push(BranchRow {
                key: RowKey::Branch(m.source_branch.clone()),
                branch: Some(m.source_branch.clone()),
                detached: None,
                mr: Some(m.clone()),
                changed: 0,
                behind: 0,
                merged: false,
                folder: p.path.clone(),
                is_worktree: false,
            });
        }
    }
    if let Some(main) = &p.default_branch
        && !has(&rows, main)
    {
        rows.push(BranchRow {
            key: RowKey::Branch(main.clone()),
            branch: Some(main.clone()),
            detached: None,
            mr: None,
            changed: 0,
            behind: 0,
            merged: false,
            folder: p.path.clone(),
            is_worktree: false,
        });
    }
    rows
}

/// What makes the selected row's data stale: a reload that changed it.
#[derive(Clone, PartialEq)]
struct LoadKey {
    row: RowKey,
    folder: PathBuf,
    branch: Option<String>,
    is_worktree: bool,
    changes: ChangeSummary,
    head: Option<String>,
    /// Watcher reloads: an edit that keeps the line counts changes nothing else.
    reload: u64,
}

/// The screen's state, shared by its parts.
#[derive(Clone, Copy)]
pub(crate) struct Screen {
    project: Memo<Option<Project>>,
    /// The server of the project: what avatars need, without the redraws of
    /// every change to the project.
    host: Memo<Option<String>>,
    /// The project's recent pipelines and those of its merge requests, for its
    /// history and its branches.
    pipelines: Memo<Rc<CommitPipelines>>,
    /// The commit whose pipeline is unfolded, by sha.
    unfolded: Signal<Option<String>>,
    rows: Memo<Rc<Vec<BranchRow>>>,
    row: Signal<Option<RowKey>>,
    current: Memo<Option<BranchRow>>,
    key: Memo<Option<LoadKey>>,
    commits: Signal<Load<Rc<Vec<Commit>>>>,
    marks: Signal<Rc<Marks>>,
    changes: Signal<Load<Rc<Files>>>,
    base: Signal<Load<Option<BranchBase>>>,
    /// The row the history, changes and base above were loaded for.
    loaded: Signal<Option<RowKey>>,
    item: Signal<Option<Pick>>,
    shown: Memo<Option<Item>>,
    item_files: Signal<Load<Rc<Files>>>,
    file: Signal<Option<FilePick>>,
    pub panel: Signal<bool>,
    pub menu: Signal<bool>,
    branch_q: Signal<String>,
    commit_q: Signal<String>,
    file_q: Signal<String>,
    fields: [ElementRef; 3],
    /// The pane the arrow keys move in, the app's.
    pane: Signal<Pane>,
    history_list: ElementRef,
    files_list: ElementRef,
    /// The branch rows on screen, to keep the selected one in view.
    branch_refs: Stored<std::collections::HashMap<RowKey, ElementRef>>,
    diff: ComponentRef<DiffView>,
    /// The height of the diff on screen, for Page Up and Page Down.
    diff_height: Signal<f32>,
    /// A commit to scroll the history to once it has loaded.
    reveal: Signal<Option<String>>,
}

/// What the palette changes on the open project screen.
#[derive(Clone, Copy)]
pub(crate) struct Controls {
    screen: Screen,
}

impl Controls {
    /// Shows a worktree, a merge request or a commit of this project.
    pub fn show(&self, focus: Focus) {
        let s = self.screen;
        match focus {
            Focus::Worktree(path) => pick_row(s, RowKey::Worktree(path)),
            Focus::MergeRequest { branch, .. } => {
                let key = s.rows.with_untracked(|rows| {
                    rows.iter()
                        .find(|r| r.branch.as_deref() == Some(branch.as_str()))
                        .map(|r| r.key.clone())
                });
                if let Some(key) = key {
                    pick_row(s, key);
                }
                s.panel.set(true);
            }
            Focus::Commit(sha) => {
                let first = s
                    .rows
                    .with_untracked(|rows| rows.first().map(|r| r.key.clone()));
                let Some(row) = first else { return };
                pick_row(s, row.clone());
                s.commit_q.set(String::new());
                s.item.set(Some(Pick {
                    row,
                    item: Item::Commit(sha.clone()),
                }));
                s.reveal.set(Some(sha));
            }
        }
    }

    pub fn toggle_mr_panel(&self) {
        toggle_panel(self.screen);
    }

    /// Moves the selection of a pane of this screen, or scrolls the diff.
    pub fn move_in(&self, pane: Pane, mv: Move) {
        if pane == Pane::Diff {
            scroll_diff(self.screen, mv);
        } else {
            move_in_list(self.screen, pane, mv);
        }
    }

    /// Adds commits to those selected, or takes some off, in the history.
    pub fn extend_in(&self, pane: Pane, mv: Move) {
        if pane == Pane::History {
            extend_in_history(self.screen, mv);
        }
    }

    /// Scrolls the diff to the next or previous change.
    pub fn jump_to_change(&self, next: bool) {
        let Some(api) = self.screen.diff.api::<DiffViewApi>() else {
            return;
        };
        if next {
            api.next_hunk();
        } else {
            api.previous_hunk();
        }
    }

    /// Closes the diff options, the merge request or the commit's pipeline;
    /// false when none shows.
    pub fn close_overlay(&self) -> bool {
        let s = self.screen;
        if s.menu.get_untracked() {
            s.menu.set(false);
        } else if s.panel.get_untracked() {
            s.panel.set(false);
        } else if pipeline_unfolded(s) {
            s.unfolded.set(None);
        } else if s.pane.get_untracked() == Pane::History
            && let Some(Item::Commits { head, .. }) = s.shown.get_untracked()
        {
            pick_item(s, Item::Commit(head));
        } else {
            return false;
        }
        true
    }
}

/// Selects a branch row: its own history and changes show.
fn pick_row(s: Screen, key: RowKey) {
    if s.row.with_untracked(|r| r.as_ref() == Some(&key)) {
        return;
    }
    batch(|| {
        s.row.set(Some(key));
        s.item.set(None);
        s.file.set(None);
    });
}

fn pick_file(s: Screen, path: String) {
    s.file.set(Some(FilePick {
        path,
        by_hand: true,
    }));
}

fn pick_item(s: Screen, item: Item) {
    batch(|| {
        set_item(s, item);
        s.file.set(None);
        s.pane.set(Pane::History);
    });
}

/// Selects every commit from the one picked first to `sha`.
fn extend_to(s: Screen, sha: String) {
    let item = match s.shown.get_untracked() {
        Some(Item::Commit(anchor) | Item::Commits { anchor, .. }) if anchor != sha => {
            s.commits.with_untracked(|c| match c {
                Load::Ready(all) => several(all, anchor, &sha),
                _ => None,
            })
        }
        _ => None,
    }
    .unwrap_or(Item::Commit(sha));
    if s.shown.with_untracked(|i| i.as_ref() == Some(&item)) {
        s.pane.set(Pane::History);
    } else {
        pick_item(s, item);
    }
}

/// The commits from `anchor` to `head` in the history. None when one of them
/// is not in its loaded part.
fn several(all: &[Commit], anchor: String, head: &str) -> Option<Item> {
    let at = |sha: &str| all.iter().position(|c| c.sha == sha);
    let (a, b) = (at(&anchor)?, at(head)?);
    let shas = all[a.min(b)..=a.max(b)].iter().map(|c| c.sha.clone());
    Some(Item::Commits {
        shas: Rc::new(shas.collect()),
        anchor,
        head: head.to_owned(),
    })
}

/// The selected commits, newest first. None unless several are.
fn picked_commits(s: Screen) -> Option<Vec<Commit>> {
    let Some(Item::Commits { shas, .. }) = s.shown.get() else {
        return None;
    };
    s.commits.with(|c| match c {
        Load::Ready(all) => Some(
            all.iter()
                .filter(|c| shas.contains(&c.sha))
                .cloned()
                .collect(),
        ),
        _ => None,
    })
}

fn is_picked(s: Screen, sha: &str) -> bool {
    s.shown.with(|i| match i {
        Some(Item::Commit(on)) => on == sha,
        Some(Item::Commits { shas, .. }) => shas.iter().any(|on| on == sha),
        _ => false,
    })
}

/// Picks an item of the row on screen.
fn set_item(s: Screen, item: Item) {
    let Some(row) = s
        .current
        .with_untracked(|c| c.as_ref().map(|c| c.key.clone()))
    else {
        return;
    };
    s.item.set(Some(Pick { row, item }));
}

fn toggle_panel(s: Screen) {
    let has = s
        .current
        .with_untracked(|r| r.as_ref().is_some_and(|r| r.mr.is_some()));
    s.panel.update(|p| *p = has && !*p);
}

pub fn project_screen(ctx: &Ctx, id: &str) -> View {
    let s = screen_state(ctx, id);
    // The project's folder was not there at the last load.
    let missing = signal(false);
    load_row(ctx, s, missing, std::time::Instant::now());
    {
        let (reloads, id) = (ctx.reloads, id.to_owned());
        look_again(ctx.progress, missing, move || {
            reloads.update(|r| *r.entry(id.clone()).or_default() += 1);
        });
    }
    keep_place(s);
    load_item(s);
    reveal_commit(s);
    // A commit not pushed yet has no pipeline to ask for.
    let commit = computed(move || match s.shown.get() {
        Some(Item::Commit(sha)) if !is_unpushed(s, &sha) => Some(sha),
        _ => None,
    });
    let listed = computed(move || commit.get().and_then(|sha| listed_pipeline(s, &sha)));
    commit_pipeline::keep_read(ctx, s.project, commit, listed, s.unfolded);
    bind_keys(ctx, s);
    *ctx.screen.borrow_mut() = Some(Controls { screen: s });
    {
        let screen = ctx.screen.clone();
        let panel = s.panel;
        cleanup(move || {
            let mut screen = screen.borrow_mut();
            if screen.is_some_and(|c| c.screen.panel == panel) {
                *screen = None;
            }
        });
    }
    if let Some(focus) = ctx.focus.take() {
        Controls { screen: s }.show(focus);
    }
    let exists = computed(move || s.project.with(Option::is_some) && !missing.get());
    let ctx2 = ctx.clone();
    // A project's id is its path.
    let path = PathBuf::from(id);
    view()
        .flex_1()
        .min_w(px(0.0))
        .relative()
        .child(dynamic(move || {
            if !exists.get() {
                return gone(&path);
            }
            let ctx = ctx2.clone();
            view()
                .flex_1()
                .child(title_bar(&ctx, s))
                .child(
                    view()
                        .flex_1()
                        .flex_row()
                        .min_h(px(0.0))
                        // Opaque under Glass too: code and lists stay sharp.
                        .bg(c(BG))
                        .child(middle(&ctx, s))
                        .child(files_column(&ctx, s))
                        .child(diff_column(&ctx, s)),
                )
                .child(crate::mr_panel::panel(&ctx, s.panel, s.current, s.project))
                .child(crate::diff_menu::menu(&ctx, s.menu))
        }))
}

fn screen_state(ctx: &Ctx, id: &str) -> Screen {
    let projects = ctx.projects;
    let project = {
        let id = id.to_owned();
        computed(move || projects.with(|ps| ps.iter().find(|p| p.id == id).cloned()))
    };
    let mrs = {
        let (id, mrs) = (id.to_owned(), ctx.mrs);
        computed(move || Rc::new(mrs.with(|m| m.get(&id).cloned().unwrap_or_default())))
    };
    let pipelines = {
        let (id, recent) = (id.to_owned(), ctx.recent_pipelines);
        computed(move || {
            let known = recent.with(|r| r.get(&id).cloned().unwrap_or_default());
            Rc::new(mrs.with(|m| with_heads(known, m)))
        })
    };
    let rows = computed(move || {
        let p = project.get();
        Rc::new(
            p.map(|p| mrs.with(|m| branch_rows(&p, m)))
                .unwrap_or_default(),
        )
    });
    let row = signal(None::<RowKey>);
    let current = computed(move || {
        rows.with(|rs| {
            row.with(|k| k.as_ref().and_then(|k| rs.iter().find(|r| &r.key == k)))
                .or(rs.first())
                .cloned()
        })
    });
    let reloads = {
        let (id, reloads) = (id.to_owned(), ctx.reloads);
        computed(move || reloads.with(|r| r.get(&id).copied().unwrap_or(0)))
    };
    let key = computed(move || {
        let r = current.get()?;
        let p = project.get()?;
        let w = p
            .worktrees
            .iter()
            .find(|w| RowKey::Worktree(w.path.clone()) == r.key);
        Some(LoadKey {
            row: r.key.clone(),
            folder: r.folder.clone(),
            branch: r.branch.clone(),
            is_worktree: r.is_worktree,
            changes: w.map(|w| w.changes.clone()).unwrap_or_default(),
            head: w
                .filter(|w| w.is_main)
                .and_then(|_| p.last_commit.as_ref().map(|c| c.sha.clone())),
            reload: reloads.get(),
        })
    });
    let commits = signal(Load::<Rc<Vec<Commit>>>::Loading);
    let changes = signal(Load::<Rc<Files>>::Loading);
    let base = signal(Load::<Option<BranchBase>>::Loading);
    let loaded = signal(None::<RowKey>);
    let item = signal(None::<Pick>);
    let shown = shown_item(item, key, loaded, changes, base, commits);
    let pane = ctx.pane;
    let host = computed(move || {
        project.with(|p| {
            p.as_ref()
                .and_then(|p| p.remote.as_ref().map(|r| r.host.clone()))
        })
    });
    Screen {
        project,
        host,
        pipelines,
        unfolded: signal(None),
        rows,
        row,
        current,
        key,
        commits,
        marks: signal(Rc::default()),
        changes,
        base,
        loaded,
        item,
        shown,
        item_files: signal(Load::Loading),
        file: signal(None),
        panel: signal(false),
        menu: signal(false),
        branch_q: signal(String::new()),
        commit_q: signal(String::new()),
        file_q: signal(String::new()),
        fields: [element_ref(), element_ref(), element_ref()],
        pane,
        history_list: element_ref(),
        files_list: element_ref(),
        branch_refs: stored(std::collections::HashMap::new()),
        diff: component_ref::<DiffView>(),
        diff_height: signal(0.0),
        reveal: signal(None),
    }
}

/// The item shown: the one picked on this row while it is still there, else
/// the row's default.
fn shown_item(
    item: Signal<Option<Pick>>,
    key: Memo<Option<LoadKey>>,
    loaded: Signal<Option<RowKey>>,
    changes: Signal<Load<Rc<Files>>>,
    base: Signal<Load<Option<BranchBase>>>,
    commits: Signal<Load<Rc<Vec<Commit>>>>,
) -> Memo<Option<Item>> {
    computed(move || {
        let (row, worktree) = key.with(|k| k.as_ref().map(|k| (k.row.clone(), k.is_worktree)))?;
        let picked = item.with(|p| p.as_ref().filter(|p| p.row == row).map(|p| p.item.clone()));
        // Data of the row shown before this one says nothing about this one.
        if loaded.with(|l| l.as_ref() != Some(&row)) {
            return picked;
        }
        let changes = changes.with(|c| match c {
            Load::Ready(f) => Load::Ready(f.files.len()),
            Load::Loading => Load::Loading,
            Load::Failed(e) => Load::Failed(e.clone()),
        });
        let base = base.with(|b| match b {
            Load::Ready(b) => Load::Ready(b.as_ref().map_or(0, |b| b.commits)),
            Load::Loading => Load::Loading,
            Load::Failed(e) => Load::Failed(e.clone()),
        });
        commits.with(|c| {
            let shas = match c {
                Load::Ready(list) => Load::Ready(list.iter().map(|c| c.sha.as_str()).collect()),
                Load::Loading => Load::Loading,
                Load::Failed(e) => Load::Failed(e.clone()),
            };
            choose_item(picked.as_ref(), worktree, &changes, &base, &shas)
        })
    })
}

/// The item a row shows, from what it has loaded: the file count of its
/// changes, its commits since the default branch and its history.
fn choose_item(
    picked: Option<&Item>,
    worktree: bool,
    changes: &Load<usize>,
    base: &Load<u32>,
    commits: &Load<Vec<&str>>,
) -> Option<Item> {
    if let Some(item) = picked
        && still_there(item, worktree, base, commits)
    {
        return Some(item.clone());
    }
    // Some of several commits left the loaded history: an end still there stays.
    if let (Some(Item::Commits { anchor, head, .. }), Load::Ready(list)) = (picked, commits)
        && let Some(sha) = [head, anchor]
            .into_iter()
            .find(|sha| list.contains(&sha.as_str()))
    {
        return Some(Item::Commit(sha.clone()));
    }
    if worktree {
        match changes {
            Load::Ready(n) if *n > 0 => return Some(Item::Uncommitted),
            Load::Loading => return None,
            _ => {}
        }
    }
    match base {
        Load::Ready(n) if *n > 0 => return Some(Item::Whole),
        Load::Loading => return None,
        _ => {}
    }
    match commits {
        Load::Ready(list) => list.first().map(|sha| Item::Commit((*sha).to_owned())),
        _ => worktree.then_some(Item::Uncommitted),
    }
}

/// Whether a picked item is still on its row. A commit beyond the loaded part
/// of a long history may still be there: only a whole history can say no.
fn still_there(item: &Item, worktree: bool, base: &Load<u32>, commits: &Load<Vec<&str>>) -> bool {
    match item {
        Item::Uncommitted => worktree,
        Item::Whole => !matches!(base, Load::Ready(0)),
        Item::Commit(sha) => match commits {
            Load::Ready(list) if list.len() < data::COMMIT_LIMIT => list.contains(&sha.as_str()),
            _ => true,
        },
        // The files column tells whose they are and when: it needs them all.
        Item::Commits { shas, .. } => match commits {
            Load::Ready(list) => shas.iter().all(|s| list.contains(&s.as_str())),
            _ => true,
        },
    }
}

/// Keeps the user's place on a reload. The row on screen is remembered as soon
/// as it shows, and so is the item it settles on: changes that appear later,
/// or a new commit, do not take the selection away.
fn keep_place(s: Screen) {
    effect(move || {
        if s.row.with(Option::is_none)
            && let Some(key) = s.current.with(|c| c.as_ref().map(|c| c.key.clone()))
        {
            untracked(|| s.row.set(Some(key)));
        }
    });
    keep_item(s.shown, s.loaded, s.key, s.item);
    let shown = computed(move || shown_file(s).map(|f| f.path));
    keep_file(shown, s.loaded, s.key, s.file);
}

/// Records the item shown as the row's pick once the row's data is in.
fn keep_item(
    shown: Memo<Option<Item>>,
    loaded: Signal<Option<RowKey>>,
    key: Memo<Option<LoadKey>>,
    item: Signal<Option<Pick>>,
) {
    effect(move || {
        let Some(shown) = shown.get() else { return };
        let Some(row) = loaded.get() else { return };
        if key.with(|k| k.as_ref().map(|k| &k.row) != Some(&row)) {
            return;
        }
        let pick = Pick { row, item: shown };
        if item.with(|p| p.as_ref() != Some(&pick)) {
            untracked(|| item.set(Some(pick)));
        }
    });
}

/// Records the file shown once the row's data is in, so that a file that
/// starts to change above it in the list does not take its place.
fn keep_file(
    shown: Memo<Option<String>>,
    loaded: Signal<Option<RowKey>>,
    key: Memo<Option<LoadKey>>,
    file: Signal<Option<FilePick>>,
) {
    effect(move || {
        let Some(path) = shown.get() else { return };
        let Some(row) = loaded.get() else { return };
        if key.with(|k| k.as_ref().map(|k| &k.row) != Some(&row)) {
            return;
        }
        if file.with(|f| f.as_ref().map(|f| &f.path) != Some(&path)) {
            let by_hand = false;
            untracked(|| file.set(Some(FilePick { path, by_hand })));
        }
    });
}

/// Loads the history, the uncommitted changes and the branch's base of the
/// selected row, again when the watcher reloads it.
fn load_row(ctx: &Ctx, s: Screen, missing: Signal<bool>, opened: std::time::Instant) {
    // Loads can end in any order: only the one started last may land.
    let generation = Rc::new(Cell::new(0u64));
    let last_row = Rc::new(std::cell::RefCell::new(None::<RowKey>));
    let timed = Rc::new(Cell::new(false));
    let ctx = ctx.clone();
    effect(move || {
        let Some(k) = s.key.get() else { return };
        let current = generation.get() + 1;
        generation.set(current);
        // Only a new row blanks the columns: a reload swaps the data in place.
        if last_row.borrow().as_ref() != Some(&k.row) {
            *last_row.borrow_mut() = Some(k.row.clone());
            untracked(|| {
                batch(|| {
                    s.loaded.set(None);
                    s.commits.set(Load::Loading);
                    s.marks.set(Rc::default());
                    s.changes.set(Load::Loading);
                    s.base.set(Load::Loading);
                });
            });
        }
        let (folder, branch, worktree) = (k.folder.clone(), k.branch.clone(), k.is_worktree);
        let row = k.row.clone();
        let latest = generation.clone();
        let Some(p) = s.project.get_untracked() else {
            return;
        };
        let (id, home, remote) = (p.id, p.path, p.remote);
        let ctx = ctx.clone();
        let timed = timed.clone();
        spawn(async move {
            let (gone, moved) = lost_folders(home, folder.clone()).await;
            if latest.get() != current {
                return;
            }
            missing.set(gone);
            if gone || moved {
                // Git would only fail: the loader takes it off the list instead.
                ctx.reload_project(&id);
                return;
            }
            let loaded = blocking(move || {
                let rev = match (&branch, worktree) {
                    (Some(b), true) => Some(format!("refs/heads/{b}")),
                    (Some(b), false) => data::branch_ref(&folder, b),
                    (None, _) => None,
                };
                if !worktree && rev.is_none() {
                    return (Err(MISSING.to_owned()), None, Tags::default(), None, None);
                }
                let commits = data::load_commits(&folder, rev.as_deref());
                let unpushed = data::load_unpushed(&folder, rev.as_deref());
                let tags = commits
                    .as_ref()
                    .map(|list| data::load_tags(&folder, list))
                    .unwrap_or_default();
                let base = data::load_base(&folder, rev.as_deref().unwrap_or("HEAD"));
                let changes = worktree.then(|| data::load_changes(&folder));
                (commits, unpushed, tags, base, changes)
            })
            .await;
            if latest.get() != current {
                return;
            }
            let Ok((commits, unpushed, tags, base, changes)) = loaded else {
                return;
            };
            if let (Ok(list), Some(remote)) = (&commits, &remote) {
                let mut emails: Vec<String> = Vec::new();
                for c in list {
                    for e in &c.emails {
                        if !emails.contains(e) {
                            emails.push(e.clone());
                        }
                    }
                }
                ctx.ask_pictures(remote, &emails, list.first().map(|c| c.sha.clone()));
            }
            batch(|| {
                s.commits.set(match commits {
                    Ok(c) => Load::Ready(Rc::new(c)),
                    Err(e) => Load::Failed(e),
                });
                s.marks.set(Rc::new(Marks { unpushed, tags }));
                s.base.set(Load::Ready(base));
                s.changes.set(match changes {
                    Some(Ok(c)) => Load::Ready(Rc::new(c)),
                    Some(Err(e)) => Load::Failed(e),
                    None => Load::Failed(String::new()),
                });
                s.loaded.set(Some(row));
            });
            if !timed.replace(true) {
                log::info!(
                    "project on screen {} ms after it opened",
                    opened.elapsed().as_millis()
                );
            }
        });
    });
}

/// Whether the project's folder is gone, and whether the row's own folder is.
async fn lost_folders(project: PathBuf, row: PathBuf) -> (bool, bool) {
    blocking(move || (data::is_gone(&project), !row.exists()))
        .await
        .unwrap_or_default()
}

/// Loads a missing project again when a scan ends: its folder may be back, and
/// a project equal to the one on the list reloads nothing by itself.
fn look_again(progress: Signal<crate::Progress>, missing: Signal<bool>, load: impl Fn() + 'static) {
    effect(move || {
        if progress.with(|p| p.done) && missing.get_untracked() {
            untracked(&load);
        }
    });
}

const MISSING: &str = "This branch is not on this machine yet";

/// Loads the files and patch of the whole branch or of a commit when chosen.
fn load_item(s: Screen) {
    let generation = Rc::new(Cell::new(0u64));
    let last = Rc::new(std::cell::RefCell::new(None::<(PathBuf, Target)>));
    effect(move || {
        let item = s.shown.get();
        let folder = s.key.with(|k| k.as_ref().map(|k| k.folder.clone()));
        let current = generation.get() + 1;
        generation.set(current);
        let Some(folder) = folder else { return };
        let target = match item {
            Some(Item::Commit(sha)) => Target::Commit(sha),
            Some(Item::Whole) => match s.base.get() {
                Load::Ready(Some(b)) => Target::Branch(b),
                _ => return,
            },
            Some(Item::Commits { shas, .. }) => Target::Commits(shas.to_vec()),
            _ => return,
        };
        // Only another commit or branch blanks the files: a reload of the same
        // one keeps them on screen until the new ones come.
        let again = (folder.clone(), target.clone());
        if last.borrow().as_ref() != Some(&again) {
            // A branch that got a commit is still the item on screen: its file
            // stays. Another item's file may be the one of the item before.
            let same_branch = matches!(
                (&*last.borrow(), &again),
                (Some((was, Target::Branch(_))), (now, Target::Branch(_))) if was == now
            );
            untracked(|| {
                batch(|| {
                    s.item_files.set(Load::Loading);
                    if !same_branch {
                        s.file.set(None);
                    }
                });
            });
            *last.borrow_mut() = Some(again);
        }
        let latest = generation.clone();
        spawn(async move {
            let loaded = blocking(move || match target {
                Target::Commit(sha) => data::load_commit(&folder, &sha),
                Target::Branch(base) => data::load_range(&folder, &base),
                Target::Commits(shas) => data::load_together(&folder, &shas),
            })
            .await;
            if latest.get() != current {
                return;
            }
            s.item_files.set(match loaded {
                Ok(Ok(f)) => Load::Ready(Rc::new(f)),
                Ok(Err(e)) => Load::Failed(e),
                Err(e) => Load::Failed(e.to_string()),
            });
        });
    });
}

/// What the files column reads from git.
#[derive(Clone, PartialEq)]
enum Target {
    Commit(String),
    Branch(BranchBase),
    Commits(Vec<String>),
}

/// The files of what is selected.
fn files_of(s: Screen) -> Load<Rc<Files>> {
    match s.shown.get() {
        Some(Item::Uncommitted) => s.changes.get(),
        Some(_) => s.item_files.get(),
        None => Load::Loading,
    }
}

/// Scrolls the history to the commit `reveal` names once the list has it.
fn reveal_commit(s: Screen) {
    effect(move || {
        let Some(sha) = s.reveal.get() else { return };
        let Load::Ready(found) = s.commits.get() else {
            return;
        };
        let Some(at) = found.iter().position(|c| c.sha == sha) else {
            return;
        };
        untracked(|| s.reveal.set(None));
        let list = s.history_list;
        // After the list has drawn its rows.
        set_timeout(Duration::from_millis(30), move || {
            list.scroll_to_index(
                u32::try_from(at).unwrap_or(u32::MAX),
                percentage(0.5),
                Points(0.0),
                false,
            );
        });
    });
}

fn gone(path: &Path) -> View {
    view().flex_1().child(bar_row()).child(
        view()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .p(px(24.0))
            .bg(c(BG))
            .test_id("project-gone")
            .child(icons::finder(24.0, c(MUTED)))
            .child(
                label("This repository is no longer there", 13.0, FG2)
                    .font_weight(FontWeight::MEDIUM),
            )
            .child(mono(tilde(path), 12.0, DIM)),
    )
}

fn bar_row() -> View {
    view()
        .h(px(44.0))
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .pl(px(16.0))
        .pr(move || window_title_bar().right + px(12.0))
        .border_b_1()
        .border_color(hairline())
        .window_drag(true)
}

/// A borderless button of the title bar, with its key cap.
fn bar_button(icon: Option<Svg>, text: impl Into<SharedString>, keys: &str) -> View {
    view()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(7.0))
        .h(px(28.0))
        .px(px(8.0))
        .rounded(px(7.0))
        .cursor(Cursor::Pointer)
        .window_drag(false)
        .hover(|s| s.bg(white_a(0.06)))
        .child(icon)
        .child(label(text, 12.0, FG2))
        .child(key_cap(keys))
}

/// "running", "passed": the word after a merge request's title.
fn pipeline_word(p: Option<PipelineStatus>) -> Option<(&'static str, u32)> {
    Some(match p? {
        PipelineStatus::Passed => ("passed", GREEN),
        PipelineStatus::Failed => ("failed", RED),
        PipelineStatus::Running => ("running", LINK),
        PipelineStatus::Pending => ("waiting", DIM),
        PipelineStatus::Manual => ("manual", DIM),
        PipelineStatus::Canceled => ("canceled", DIM),
        PipelineStatus::Skipped => ("skipped", DIM),
    })
}

/// The issue of the selected row, from its branch and merge request.
fn issue_of(ctx: &Ctx, s: Screen) -> Option<Issue> {
    let r = s.current.get()?;
    let remote = s
        .project
        .with(|p| p.as_ref().and_then(|p| p.remote.clone()));
    let pattern = ctx.prefs.with(|p| p.issue_url.clone());
    issue::find(
        r.branch.as_deref(),
        r.mr.as_ref(),
        remote.as_ref(),
        pattern.as_deref(),
    )
}

fn title_bar(ctx: &Ctx, s: Screen) -> View {
    let head = {
        let ctx = ctx.clone();
        dynamic(move || {
            let p = s.project.get()?;
            Some(project_head(&ctx, &p))
        })
    };
    let finder = view()
        .tooltip(tip("Show this worktree in the file manager"))
        .on_press(move || {
            if let Some(r) = s.current.get_untracked() {
                show_folder(r.folder);
            }
        })
        .child(bar_button(
            Some(icons::finder(14.0, c(FG2))),
            file_manager(),
            "shift+mod+f",
        ));
    let issue = {
        let ctx = ctx.clone();
        dynamic(move || {
            let found = issue_of(&ctx, s)?;
            let url = found.url.clone();
            Some(
                bar_button(
                    Some(icons::ticket(13.0, c(FG2))),
                    found.label.clone(),
                    "mod+i",
                )
                .tooltip(tip(format!("Open issue {}", found.label)))
                .on_press(move || open_in_browser(url.clone())),
            )
        })
    };
    let mr = dynamic(move || {
        let m = s.current.get()?.mr?;
        let word = pipeline_word(m.pipeline);
        let panel = s.panel;
        Some(
            view()
                .flex_row()
                .flex_shrink(1.0)
                .min_w(px(0.0))
                .items_center()
                .gap(px(7.0))
                .h(px(28.0))
                .px(px(8.0))
                .rounded(px(7.0))
                .cursor(Cursor::Pointer)
                .window_drag(false)
                .selected_bg(
                    move || (panel.get()).then(|| ca(ACCENT, 0.16)),
                    white_a(0.06),
                )
                .label(format!("Show merge request {}", m.reference()))
                .test_id("mr-button")
                .on_press(move || toggle_panel(s))
                .child(badge(Badge::Pipeline(m.pipeline)))
                .child(label(m.reference(), 12.0, FG).flex_none())
                .child(
                    label(m.title.clone(), 12.0, DIM)
                        .truncate()
                        .min_w(px(0.0))
                        .flex_shrink(1.0),
                )
                .child(word.map(|(w, color)| label(w, 12.0, color).flex_none()))
                .child(key_cap("shift+mod+m")),
        )
    });
    bar_row()
        .child(head)
        .child(view().flex_1().min_w(px(8.0)))
        .child(finder)
        .child(issue)
        .child(mr)
}

/// Tile, name, visibility, star and path. The name is never cut.
fn project_head(ctx: &Ctx, p: &Project) -> View {
    let id = p.id.clone();
    let visibility = {
        let (vis, id) = (ctx.visibility, id.clone());
        let has_remote = p.remote.is_some();
        dynamic(move || {
            if !has_remote {
                return None;
            }
            let v = vis.with(|m| m.get(&id).copied())?;
            let (icon, word, hint) = match v {
                Visibility::Private => (
                    icons::lock(12.0, c(MUTED)),
                    "Private",
                    "Only members can see this repository",
                ),
                Visibility::Internal => (
                    icons::building(12.0, c(MUTED)),
                    "Internal",
                    "Everyone signed in to the server can see this repository",
                ),
                Visibility::Public => (
                    icons::globe(12.0, c(MUTED)),
                    "Public",
                    "Anyone can see this repository",
                ),
            };
            Some(
                view()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .gap(px(5.0))
                    .tooltip(tip(hint))
                    .child(icon)
                    .child(label(word, 12.0, MUTED)),
            )
        })
    };
    let star = {
        let ctx = ctx.clone();
        let (prefs, fav) = (ctx.prefs, id.clone());
        let id = id.clone();
        view()
            .size(px(20.0))
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(5.0))
            .cursor(Cursor::Pointer)
            .window_drag(false)
            .hover(|s| s.bg(white_a(0.06)))
            .on_press(move || ctx.edit_prefs(|pr| pr.toggle_favourite(&id)))
            .child(dynamic(move || {
                let on = prefs.with(|pr| pr.is_favourite(&fav));
                icons::star(12.0, if on { c(AMBER) } else { white_a(0.22) }).label(if on {
                    "Favourite"
                } else {
                    "Add to favourites"
                })
            }))
    };
    let menu = (ctx.clone(), id);
    view()
        .flex_row()
        .flex_shrink(1.0)
        .min_w(px(0.0))
        .items_center()
        .gap(px(12.0))
        .on_context_menu(move |_: &ContextMenuEvent| crate::sidebar::project_menu(&menu.0, &menu.1))
        .child(tile(&p.name, 24.0))
        .child(
            label(p.name.clone(), 15.0, FG)
                .font_weight(FontWeight(650))
                .flex_none(),
        )
        .child(visibility)
        .child(star)
        .child(
            mono(tilde(&p.path), 12.0, DIM)
                .truncate()
                .flex_shrink(1.0)
                .min_w(px(0.0)),
        )
}

/// Branches, the two special rows, then the history.
fn middle(ctx: &Ctx, s: Screen) -> View {
    let count = computed(move || s.rows.with(|r| r.len()));
    let filter = view()
        .h(px(40.0))
        .flex_none()
        .flex_row()
        .items_center()
        .px(px(14.0))
        .mb(px(6.0))
        .border_b_1()
        .border_color(hairline())
        .child(filter_field(
            s.branch_q,
            s.fields[0],
            move || {
                format!(
                    "Filter {} and merge requests",
                    plural(count.get(), "branch", "branches")
                )
            },
            "mod+1",
            "branch-filter",
        ));
    view()
        .w(px(MIDDLE_W))
        .flex_none()
        .border_r_1()
        .border_color(hairline())
        .overflow_hidden()
        .child(
            view()
                .pb(px(6.0))
                .border_b_1()
                .border_color(hairline())
                .child(filter)
                .child(branch_list(ctx, s)),
        )
        .child(special_rows(s))
        .child(history_header(s))
        .child(history(ctx, s))
}

fn branch_list(ctx: &Ctx, s: Screen) -> View {
    let off = ctx.forge_off;
    let list = dynamic(move || {
        let q = s.branch_q.get();
        // The selected row's title is semibold: the list is drawn again.
        s.current.with(|_| ());
        let pipelines = s.pipelines.get();
        let rows: Vec<BranchRow> = s
            .rows
            .with(|r| r.iter().filter(|r| r.matches(&q)).cloned().collect());
        s.branch_refs.with(std::collections::HashMap::clear);
        if rows.is_empty() {
            return view().child(
                label("No branch matches", 12.0, FAINT)
                    .px(px(14.0))
                    .py(px(6.0)),
            );
        }
        view().child(
            rows.iter()
                .map(|r| {
                    let own = r.branch.as_deref().and_then(|b| pipelines.of_branch(b));
                    branch_row(s, r, own)
                })
                .collect::<Vec<_>>(),
        )
    });
    // A server with no token: one calm line says why no merge request shows.
    let note = dynamic(move || {
        let host = s.host.get()?;
        off.with(|o| o.contains(&host)).then(|| {
            label(
                format!("No token for {host}, so no merge requests"),
                11.0,
                FAINT,
            )
            .px(px(14.0))
            .pt(px(4.0))
        })
    });
    view()
        .child(scroll().max_h(px(BRANCHES_MAX_H)).child(list))
        .child(note)
}

/// The state of the branch's merge request, else of its own latest pipeline.
fn branch_badge(r: &BranchRow, own: Option<PipelineStatus>) -> View {
    let shown = r.badge().unwrap_or(Badge::Pipeline(own));
    view().flex_none().child(badge(shown))
}

fn branch_row(s: Screen, r: &BranchRow, own: Option<PipelineStatus>) -> View {
    let key = r.key.clone();
    let selected = {
        let key = key.clone();
        move || s.current.with(|c| c.as_ref().is_some_and(|c| c.key == key))
    };
    let hovered = signal(false);
    // A branch with no worktree here (only on the server) matters less: grey, like merged.
    let title_color = if r.merged || !r.is_worktree { DIM } else { FG3 };
    let on = selected.clone();
    let on2 = selected.clone();
    let folder = r.folder.clone();
    let number = r.mr.as_ref().map(MergeRequest::reference);
    let second = r.mr.as_ref().map(|_| {
        let branch = r.branch.clone().unwrap_or_default();
        if r.merged {
            format!("{branch} · merged")
        } else {
            branch
        }
    });
    let second = second
        .or_else(|| r.merged.then(|| "merged".to_owned()))
        .or_else(|| r.detached.clone());
    let counts = r.counts();
    let handle = element_ref();
    s.branch_refs.with(|m| m.insert(key.clone(), handle));
    let test_id = format!("branch-{}", r.branch.as_deref().unwrap_or("detached"));
    let badge_view = branch_badge(r, own);
    let line2 = second.map(|text| {
        view()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .min_w(px(0.0))
            .child(mono(text, 11.0, GREY).truncate().flex_1().min_w(px(0.0)))
            .child(counts.clone().map(|t| label(t, 11.0, GREY).flex_none()))
    });
    // A row with one line keeps its count on that line.
    let single_count = line2.is_none().then_some(counts).flatten();
    view()
        .element_ref(&handle)
        .flex_row()
        .items_start()
        .gap(px(9.0))
        .py(px(7.0))
        .px(px(8.0))
        .mx(px(6.0))
        .rounded(px(6.0))
        .cursor(Cursor::Pointer)
        .selected_bg(
            move || on().then(|| selection(s.pane.get() == Pane::Branches)),
            white_a(0.035),
        )
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .on_press(move || {
            pick_row(s, key.clone());
            s.pane.set(Pane::Branches);
        })
        .test_id(&test_id)
        .child(badge_view.mt(px(1.0)))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap(px(2.0))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .min_w(px(0.0))
                        .child(
                            text(r.title())
                                .text_size(px(12.0))
                                .text_color(c(title_color))
                                .font_weight(if untracked(&on2) {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .truncate()
                                .flex_1()
                                .min_w(px(0.0)),
                        )
                        .child(dynamic(move || {
                            hovered.get().then(|| {
                                let folder = folder.clone();
                                view()
                                    .flex_none()
                                    .tooltip(tip(format!("Show in {}", file_manager())))
                                    .on_press(move || show_folder(folder.clone()))
                                    .child(icons::finder(12.0, c(DIM)))
                            })
                        }))
                        .child(number.map(|n| mono(n, 11.0, DIM).flex_none()))
                        .child(single_count.map(|t| label(t, 11.0, GREY).flex_none())),
                )
                .child(line2),
        )
}

/// "Uncommitted changes" and "Whole branch vs main", in their own group.
fn special_rows(s: Screen) -> View {
    let uncommitted = dynamic(move || {
        if !s.key.with(|k| k.as_ref().is_some_and(|k| k.is_worktree)) {
            return None;
        }
        let count = match s.changes.get() {
            Load::Ready(c) if c.files.is_empty() => "none".to_owned(),
            Load::Ready(c) => plural(c.files.len(), "file", "files"),
            _ => String::new(),
        };
        Some(special_row(
            s,
            Item::Uncommitted,
            icons::pencil(12.0, c(DIM)).into_element(),
            label("Uncommitted changes", 12.0, FG)
                .font_weight(FontWeight::MEDIUM)
                .into_element(),
            count,
        ))
    });
    let whole = dynamic(move || {
        let Load::Ready(Some(b)) = s.base.get() else {
            return None;
        };
        if b.commits == 0 {
            return None;
        }
        Some(special_row(
            s,
            Item::Whole,
            icons::worktree(12.0, c(DIM)).into_element(),
            view()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(label("Whole branch vs", 12.0, FG).font_weight(FontWeight::MEDIUM))
                .child(mono(b.name.clone(), 12.0, FG).font_weight(FontWeight::MEDIUM))
                .into_element(),
            plural(b.commits as usize, "commit", "commits"),
        ))
    });
    // A branch that is not on this machine has neither row: no empty strip.
    let any = computed(move || {
        s.key.with(|k| k.as_ref().is_some_and(|k| k.is_worktree))
            || matches!(s.base.get(), Load::Ready(Some(b)) if b.commits > 0)
    });
    view()
        .py(move || px(if any.get() { 4.0 } else { 0.0 }))
        .border_b_1()
        .border_color(move || if any.get() { hairline() } else { white_a(0.0) })
        .child(uncommitted)
        .child(whole)
}

fn special_row(s: Screen, item: Item, icon: AnyElement, name: AnyElement, count: String) -> View {
    let on = item.clone();
    let id = if item == Item::Whole {
        "item-whole"
    } else {
        "item-uncommitted"
    };
    view()
        .h(px(32.0))
        .flex_row()
        .items_center()
        .gap(px(9.0))
        .px(px(14.0))
        .cursor(Cursor::Pointer)
        .selected_bg(
            move || {
                (s.shown.with(|i| i.as_ref() == Some(&on)))
                    .then(|| selection(s.pane.get() == Pane::History))
            },
            white_a(0.035),
        )
        .on_press(move || pick_item(s, item.clone()))
        .test_id(id)
        .child(icon)
        .child(view().flex_1().min_w(px(0.0)).child(name))
        .child(label(count, 12.0, GREY))
}

fn history_header(s: Screen) -> View {
    view()
        .h(px(32.0))
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(14.0))
        .border_b_1()
        .border_color(white_a(0.05))
        .child(section("History"))
        .child(filter_field(
            s.commit_q,
            s.fields[1],
            || "Filter commits".to_owned(),
            "mod+2",
            "commit-filter",
        ))
}

/// Whether every word of `query` is in the commit's subject, scope, type,
/// authors or sha, ignoring case.
fn commit_matches(cm: &Commit, query: &str) -> bool {
    let fields = [
        cm.subject.to_lowercase(),
        cm.scope.as_deref().unwrap_or_default().to_lowercase(),
        cm.kind.as_deref().unwrap_or_default().to_lowercase(),
        cm.authors.join(" ").to_lowercase(),
        cm.sha.to_lowercase(),
    ];
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| fields.iter().any(|f| f.contains(word)))
}

fn visible_commits(all: &[Commit], query: &str) -> Vec<usize> {
    all.iter()
        .enumerate()
        .filter(|(_, cm)| commit_matches(cm, query))
        .map(|(i, _)| i)
        .collect()
}

/// The width of the age column: that of the widest age shown, so a list of
/// "1d" leaves no gap sized for "13h".
fn age_width(all: &[Commit], rows: &[HistoryRow]) -> f32 {
    rows.iter()
        .map(|r| {
            text_metrics("12px system-ui", &ago_short(all[r.commit].time))
                .width
                .0
        })
        .fold(0.0_f32, f32::max)
        .ceil()
}

/// The widths of the history's right-hand columns, the same on every row.
#[derive(Clone, Copy)]
struct Widths {
    faces: f32,
    /// Grows when "now" becomes "12m".
    age: Memo<f32>,
    /// Moves when the ages are to be read again.
    tick: Signal<u64>,
    /// Whether a commit has a pipeline: the badges then have a column, so the
    /// tags before it still end at the same place.
    badges: Memo<bool>,
}

/// The faces column fits the row with the most authors, up to 3, so the tag
/// before it always ends at the same place.
fn faces_width(all: &[Commit], rows: &[HistoryRow]) -> f32 {
    let most = rows
        .iter()
        .map(|r| all[r.commit].authors.len())
        .max()
        .unwrap_or(1);
    let more = match most {
        0 | 1 => 0.0,
        2 => 1.0,
        _ => 2.0,
    };
    FACE + more * (FACE - FACE / 3.0)
}

/// The size of the faces in a history row.
const FACE: f32 = 16.0;

/// A history row: a commit, with its day heading when it starts a day.
struct HistoryRow {
    day: Option<String>,
    commit: usize,
}

fn history(ctx: &Ctx, s: Screen) -> View {
    let (pictures, tick) = (ctx.pictures, ctx.tick);
    // Changes at midnight only: the day headings are made anew then.
    let today = computed(move || {
        tick.get();
        gitublo_core::local_day(crate::style::now())
    });
    let list = dynamic(move || {
        today.get();
        let all = match s.commits.get() {
            Load::Loading => return view(),
            Load::Failed(e) => return calm(&e, if e == MISSING { DIM } else { RED }),
            Load::Ready(c) => c,
        };
        if all.is_empty() {
            return calm("No commits yet", DIM);
        }
        let picked = s.commit_q.with(|q| visible_commits(&all, q));
        if picked.is_empty() {
            return calm("No commit matches", DIM);
        }
        let mut rows = Vec::new();
        let mut last_day = String::new();
        for i in picked {
            let day = day_label(all[i].time);
            let starts = day != last_day;
            last_day.clone_from(&day);
            rows.push(HistoryRow {
                day: starts.then_some(day),
                commit: i,
            });
        }
        let faces = faces_width(&all, &rows);
        let rows = Rc::new(rows);
        let age = {
            let (all, rows) = (all.clone(), rows.clone());
            computed(move || {
                tick.get();
                age_width(&all, &rows)
            })
        };
        let badges = {
            let (all, rows) = (all.clone(), rows.clone());
            computed(move || {
                rows.iter()
                    .any(|r| listed_pipeline(s, &all[r.commit].sha).is_some())
            })
        };
        let widths = Widths {
            faces,
            age,
            tick,
            badges,
        };
        let host = s.host.get();
        let host = Rc::new(host);
        view().flex_1().min_h(px(0.0)).child(
            list(rows.len(), move |at| {
                let (rows, all, host) = (rows.clone(), all.clone(), host.clone());
                dynamic(move || {
                    let row = rows.get(at.index())?;
                    let cm = &all[row.commit];
                    let tags = s.marks.with(|m| m.tags.get(&cm.sha).cloned());
                    Some(
                        view()
                            .child(row.day.clone().map(|day| {
                                label(day, 11.0, FAINT)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .px(px(14.0))
                                    .pt(px(6.0))
                                    .pb(px(2.0))
                            }))
                            .child(commit_row(
                                s,
                                pictures,
                                host.as_deref(),
                                cm,
                                ahead_of(s, cm),
                                tags.as_deref(),
                                widths,
                            )),
                    )
                })
            })
            .estimated_item_size(px(28.0))
            .element_ref(&s.history_list)
            .flex_1(),
        )
    });
    view().flex_1().min_h(px(0.0)).child(list)
}

/// Adds the pipeline of each merge request to its last commit: the project's
/// list does not have those of merged results, or of other tools than Actions.
fn with_heads(mut known: CommitPipelines, mrs: &[MergeRequest]) -> CommitPipelines {
    for m in mrs {
        if let (Some(sha), Some(status)) = (&m.sha, m.pipeline) {
            let id = m.pipeline_id;
            known
                .commits
                .entry(sha.clone())
                .or_insert(CommitStatus { status, id });
        }
    }
    known
}

fn listed_pipeline(s: Screen, sha: &str) -> Option<CommitStatus> {
    s.pipelines.with(|p| p.commits.get(sha).copied())
}

fn is_unpushed(s: Screen, sha: &str) -> bool {
    s.marks.with(|m| {
        m.unpushed
            .as_ref()
            .is_some_and(|u| u.shas.iter().any(|x| x == sha))
    })
}

fn project_id(s: Screen) -> Option<String> {
    s.project
        .with_untracked(|p| p.as_ref().map(|p| p.id.clone()))
}

/// Whether the commit on screen shows its pipeline unfolded.
fn pipeline_unfolded(s: Screen) -> bool {
    s.unfolded.with_untracked(|u| {
        u.as_ref().is_some_and(|u| {
            s.shown
                .with_untracked(|i| matches!(i, Some(Item::Commit(sha)) if sha == u))
        })
    })
}

/// The upstream a commit is not pushed to yet, "origin/main".
fn ahead_of(s: Screen, cm: &Commit) -> Option<String> {
    s.marks.with(|m| {
        m.unpushed
            .as_ref()
            .filter(|u| u.shas.contains(&cm.sha))
            .map(|u| u.upstream.clone())
    })
}

fn calm(s: &str, color: u32) -> View {
    view().p(px(14.0)).child(label(s.to_owned(), 12.0, color))
}

fn commit_row(
    s: Screen,
    pictures: crate::widgets::Pictures,
    host: Option<&str>,
    cm: &Commit,
    ahead: Option<String>,
    tags: Option<&[String]>,
    widths: Widths,
) -> View {
    let sha = cm.sha.clone();
    let on = cm.sha.clone();
    let kind = cm.kind.clone().unwrap_or_default();
    let merge = cm.is_merge;
    let time = cm.time;
    let authors = &cm.authors[..cm.authors.len().min(3)];
    let hovered = signal(false);
    let picked = {
        let on = on.clone();
        move || is_picked(s, &on)
    };
    view()
        .h(px(26.0))
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(14.0))
        .border_b_1()
        .border_color(white_a(0.04))
        .cursor(Cursor::Pointer)
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .selected_bg(
            move || is_picked(s, &on).then(|| selection(s.pane.get() == Pane::History)),
            white_a(0.035),
        )
        .test_id("commit-row")
        .on_press(move |e: &PressEvent| {
            if e.modifiers.shift {
                extend_to(s, sha.clone());
            } else {
                pick_item(s, Item::Commit(sha.clone()));
            }
        })
        // Merges are grey and quiet, so the eye skips them. A commit with no
        // type has no label, so its subject starts where the others' types do.
        .child(if merge {
            Some(label("merge", 11.0, DIM).flex_none())
        } else {
            (!kind.is_empty()).then(|| {
                label(short_type(&kind), 11.0, tag_color(&kind))
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_none()
            })
        })
        .child(
            label(cm.subject.clone(), 12.0, if merge { DIM } else { FG })
                .font_weight(if merge {
                    FontWeight::NORMAL
                } else {
                    FontWeight::MEDIUM
                })
                .truncate()
                .flex_1()
                .min_w(px(0.0)),
        )
        // Right-aligned against the faces, so every tag ends at the same place.
        .child(tags.map(|names| {
            tag_mark(&short_tags(names), 160.0)
                .flex_none()
                .tooltip(tip(names.join(", ")))
                .test_id("commit-tag")
        }))
        .child(commit_badge(s, cm.sha.clone(), widths.badges))
        // Faces only: names are long on forges, and the tooltip has them.
        .child(
            view()
                .w(px(widths.faces))
                .flex_none()
                .flex_row()
                .justify_end()
                .tooltip(tip(cm.authors.join(", ")))
                // Quiet until the row is hovered or picked: a column of photos is loud.
                .opacity(move || {
                    if hovered.get() || picked() {
                        1.0_f32
                    } else {
                        0.5
                    }
                })
                .child(faces(pictures, host, authors, &cm.emails, FACE)),
        )
        .child(
            text(move || {
                widths.tick.get();
                ago_short(time)
            })
            .text_size(px(12.0))
            .text_color(c(FAINT))
            .w(move || px(widths.age.get()))
            .flex_none()
            .text_right(),
        )
        // In the row's right margin, after the age, so no column moves for it.
        .child(ahead.map(|upstream| {
            icons::arrow_up(10.0, c(DIM))
                .absolute()
                .right(px(2.0))
                .top(px(8.0))
                .tooltip(tip(format!("Not pushed to {upstream}")))
                .test_id("not-pushed")
        }))
}

/// The state of the commit's pipeline. A commit with none leaves its place empty.
fn commit_badge(s: Screen, sha: String, column: Memo<bool>) -> AnyElement {
    dynamic(move || {
        let found = listed_pipeline(s, &sha);
        column.get().then(|| {
            view().w(px(14.0)).flex_none().child(
                found.map(|p| badge(Badge::Pipeline(Some(p.status))).test_id("commit-badge")),
            )
        })
    })
}

/// All the tags when they are short together, else the first and a count.
fn short_tags(names: &[String]) -> String {
    let all = names.join(", ");
    match names {
        [first, rest @ ..] if !rest.is_empty() && all.chars().count() > 24 => {
            format!("{first} +{}", rest.len())
        }
        _ => all,
    }
}

/// A tag icon and the tag's name, in quiet grey.
fn tag_mark(text: &str, max_w: f32) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(3.0))
        .child(icons::tag(10.0, c(FAINT)).flex_none())
        .child(
            label(text.to_owned(), 11.0, DIM)
                .truncate()
                .max_w(px(max_w)),
        )
}

/// The middle of a long folder is cut: "packages/…/api/".
fn short_dir(dir: &str) -> String {
    let parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    if dir.chars().count() > 22 && parts.len() > 2 {
        format!("{}/…/{}/", parts[0], parts[parts.len() - 1])
    } else {
        dir.to_owned()
    }
}

fn status_letter(s: FileStatus) -> (&'static str, u32) {
    match s {
        FileStatus::Modified => ("M", AMBER),
        FileStatus::Added | FileStatus::Untracked => ("A", GREEN),
        FileStatus::Deleted => ("D", RED),
        FileStatus::Renamed => ("R", ACCENT),
    }
}

fn files_column(ctx: &Ctx, s: Screen) -> View {
    let head = {
        let ctx = ctx.clone();
        dynamic(move || match s.shown.get() {
            Some(Item::Commit(sha)) => commit_detail(&ctx, s, &sha),
            Some(Item::Commits { .. }) => commits_detail(&ctx, s),
            Some(item) => {
                let title = match item {
                    Item::Whole => {
                        let name = match s.base.get() {
                            Load::Ready(Some(b)) => b.name,
                            _ => String::new(),
                        };
                        format!("Whole branch vs {name}")
                    }
                    _ => "Uncommitted changes".to_owned(),
                };
                let count = match files_of(s) {
                    Load::Ready(f) => plural(f.files.len(), "file", "files"),
                    _ => String::new(),
                };
                view()
                    .h(px(40.0))
                    .flex_none()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(14.0))
                    .border_b_1()
                    .border_color(hairline())
                    .child(label(title, 12.0, FG).font_weight(FontWeight::SEMIBOLD))
                    .child(label(count, 11.0, DIM))
            }
            None => view()
                .h(px(40.0))
                .flex_none()
                .border_b_1()
                .border_color(hairline()),
        })
    };
    let filter = view()
        .h(px(32.0))
        .flex_none()
        .flex_row()
        .items_center()
        .px(px(14.0))
        .border_b_1()
        .border_color(white_a(0.05))
        .child(filter_field(
            s.file_q,
            s.fields[2],
            || "Filter files".to_owned(),
            "mod+3",
            "file-filter",
        ));
    view()
        .w(px(FILES_W))
        .flex_none()
        .border_r_1()
        .border_color(hairline())
        .overflow_hidden()
        .child(head)
        .child(filter)
        .child(file_list(s))
}

/// "3 files · +42 −7" for what is selected.
fn totals(s: Screen) -> String {
    match files_of(s) {
        Load::Ready(f) => {
            let (added, deleted) = f.files.iter().fold((0u32, 0u32), |(a, d), file| {
                (a.saturating_add(file.added), d.saturating_add(file.deleted))
            });
            let mut t = plural(f.files.len(), "file", "files");
            if added > 0 || deleted > 0 {
                t.push_str(" ·");
            }
            if added > 0 {
                let _ = write!(t, " +{added}");
            }
            if deleted > 0 {
                let _ = write!(t, " −{deleted}");
            }
            t
        }
        _ => String::new(),
    }
}

/// The head of the files column for several commits: how many, whose, and when.
fn commits_detail(ctx: &Ctx, s: Screen) -> View {
    let Some(list) = picked_commits(s) else {
        return view().h(px(40.0)).border_b_1().border_color(hairline());
    };
    let hidden = s
        .commit_q
        .with(|q| list.len() - visible_commits(&list, q).len());
    let mut names: Vec<String> = Vec::new();
    let mut emails: Vec<String> = Vec::new();
    for cm in &list {
        for (i, name) in cm.authors.iter().enumerate() {
            if !names.contains(name) {
                names.push(name.clone());
                emails.push(cm.emails.get(i).cloned().unwrap_or_default());
            }
        }
    }
    let (newest, oldest) = (
        list.iter().map(|c| c.time).max().unwrap_or_default(),
        list.iter().map(|c| c.time).min().unwrap_or_default(),
    );
    let host = s.host.get();
    view()
        .flex_none()
        .pt(px(14.0))
        .px(px(14.0))
        .pb(px(12.0))
        .gap(px(8.0))
        .border_b_1()
        .border_color(hairline())
        .test_id("commits-detail")
        .child(
            label(plural(list.len(), "commit", "commits"), 14.0, FG)
                .font_weight(FontWeight(650))
                .line_height(px(19.0)),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(faces(ctx.pictures, host.as_deref(), &names, &emails, 18.0))
                .child(
                    label(names.join(", "), 12.0, MUTED)
                        .truncate()
                        .min_w(px(0.0))
                        .flex_shrink(1.0),
                ),
        )
        .child(label(
            format!("{} – {}", date_time(oldest), date_time(newest)),
            11.0,
            FAINT,
        ))
        .child(label(totals(s), 11.0, DIM))
        .child((hidden > 0).then(|| label(format!("{hidden} hidden by the filter"), 11.0, FAINT)))
}

/// The commit in full: type and scope, subject, message, authors, date.
fn commit_detail(ctx: &Ctx, s: Screen, sha: &str) -> View {
    let Load::Ready(list) = s.commits.get() else {
        return view().h(px(40.0)).border_b_1().border_color(hairline());
    };
    let Some(cm) = list.iter().find(|c| c.sha == sha) else {
        return view().h(px(40.0)).border_b_1().border_color(hairline());
    };
    let host = s.host.get();
    let body = reflow(&cm.body);
    let totals = totals(s);
    let kind = cm.kind.clone();
    let tags = s.marks.with(|m| m.tags.get(&cm.sha).cloned());
    view()
        .flex_none()
        .pt(px(14.0))
        .px(px(14.0))
        .pb(px(12.0))
        .gap(px(8.0))
        .border_b_1()
        .border_color(hairline())
        .child((kind.is_some() || cm.scope.is_some()).then(|| {
            let k = kind.clone().unwrap_or_default();
            view()
                .flex_row()
                .items_center()
                .gap(px(7.0))
                .child(label(k.clone(), 11.0, tag_color(&k)).font_weight(FontWeight::SEMIBOLD))
                .child(cm.scope.clone().map(|sc| label(sc, 12.0, DIM)))
        }))
        .child(
            label(
                capitalise(&cm.subject),
                14.0,
                if cm.is_merge { DIM } else { FG },
            )
            .font_weight(if cm.is_merge {
                FontWeight::NORMAL
            } else {
                FontWeight(650)
            })
            .line_height(px(19.0)),
        )
        // A long message scrolls on its own, so the file list keeps its place.
        .child((!body.is_empty()).then(|| {
            scroll().max_h(px(170.0)).child(
                text(body)
                    .text_size(px(12.0))
                    .line_height(px(18.6))
                    .text_color(c(FG2))
                    .selectable(true),
            )
        }))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(faces(
                    ctx.pictures,
                    host.as_deref(),
                    &cm.authors,
                    &cm.emails,
                    18.0,
                ))
                .child(
                    label(cm.authors.join(", "), 12.0, MUTED)
                        .truncate()
                        .min_w(px(0.0))
                        .flex_shrink(1.0),
                ),
        )
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(10.0))
                .child(label(date_time(cm.time), 11.0, FAINT))
                .child(mono(cm.short_sha.clone(), 11.0, FAINT).selectable(true))
                .child(label(totals, 11.0, DIM)),
        )
        .child(tags.map(|names| detail_tags(&names)))
        .child(commit_pipeline::line(
            ctx,
            s.project,
            &cm.sha,
            {
                let sha = cm.sha.clone();
                computed(move || listed_pipeline(s, &sha))
            },
            s.unfolded,
        ))
}

/// Every tag of the commit, on a line of its own under the date.
fn detail_tags(names: &[String]) -> View {
    let all = names.join(", ");
    tag_mark(&all, 230.0)
        .tooltip(tip(all))
        .test_id("detail-tags")
}

/// The message as paragraphs: lines git wrapped are joined again, list
/// items keep their own line, and co-author trailers go (the authors show them).
fn reflow(body: &str) -> String {
    let mut out = String::new();
    for line in body.lines() {
        let line = line.trim_end();
        if line
            .trim_start()
            .to_lowercase()
            .starts_with("co-authored-by:")
        {
            continue;
        }
        let item = line.trim_start().starts_with(['-', '*', '>'])
            || line
                .trim_start()
                .split_once(". ")
                .is_some_and(|(n, _)| n.parse::<u32>().is_ok());
        if line.is_empty() {
            out.push_str("\n\n");
        } else if out.is_empty() || out.ends_with('\n') {
            out.push_str(line);
        } else if item {
            out.push('\n');
            out.push_str(line);
        } else {
            out.push(' ');
            out.push_str(line.trim_start());
        }
    }
    while out.contains("\n\n\n") {
        out = out.replace("\n\n\n", "\n\n");
    }
    out.trim().to_owned()
}

fn capitalise(s: &str) -> String {
    let mut chars = s.chars();
    chars
        .next()
        .map(|f| f.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// The files the filter keeps, by index.
fn visible_files(files: &[ChangedFile], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    files
        .iter()
        .enumerate()
        .filter(|(_, f)| q.is_empty() || f.path.to_lowercase().contains(&q))
        .map(|(i, _)| i)
        .collect()
}

/// The file the diff shows.
fn shown_file(s: Screen) -> Option<ChangedFile> {
    let Load::Ready(files) = files_of(s) else {
        return None;
    };
    let at = s
        .file
        .with(|f| s.file_q.with(|q| choose_file(&files.files, f.as_ref(), q)));
    at.map(|i| files.files[i].clone())
}

/// The file to show, by index: the one on screen while it is still there, else
/// the first the filter keeps.
fn choose_file(files: &[ChangedFile], file: Option<&FilePick>, query: &str) -> Option<usize> {
    let kept = visible_files(files, query);
    file.and_then(|f| {
        let at = files.iter().position(|c| c.path == f.path)?;
        (f.by_hand || kept.contains(&at)).then_some(at)
    })
    .or_else(|| kept.first().copied())
}

fn file_list(s: Screen) -> View {
    let list = dynamic(move || {
        let files = match files_of(s) {
            Load::Loading => return view(),
            Load::Failed(e) if e.is_empty() => return view(),
            Load::Failed(e) => return calm(&e, if e == data::NOT_IN_A_ROW { DIM } else { RED }),
            Load::Ready(f) => f,
        };
        if files.files.is_empty() {
            let text = match s.shown.get() {
                Some(Item::Uncommitted) => "No uncommitted changes".to_owned(),
                Some(Item::Whole) => "No changes on this branch".to_owned(),
                Some(Item::Commits { .. }) => "These commits change nothing in the end".to_owned(),
                _ => "This commit changes no files".to_owned(),
            };
            return calm(&text, DIM);
        }
        let picked = s.file_q.with(|q| visible_files(&files.files, q));
        if picked.is_empty() {
            return calm("No file matches", DIM);
        }
        let picked = Rc::new(picked);
        let count = picked.len();
        view().flex_1().min_h(px(0.0)).child(
            list(count, move |at| {
                let (files, picked) = (files.clone(), picked.clone());
                dynamic(move || {
                    let f = files.files.get(*picked.get(at.index())?)?;
                    Some(file_row(s, f))
                })
            })
            .estimated_item_size(px(30.0))
            .element_ref(&s.files_list)
            .flex_1(),
        )
    });
    view().flex_1().min_h(px(0.0)).child(list)
}

fn file_row(s: Screen, f: &ChangedFile) -> View {
    let (letter, color) = status_letter(f.status);
    let (dir, name) = match f.path.rfind('/') {
        Some(i) => (short_dir(&f.path[..=i]), f.path[i + 1..].to_owned()),
        None => (String::new(), f.path.clone()),
    };
    let path = f.path.clone();
    let on = f.path.clone();
    let big = s.shown.with_untracked(|i| *i == Some(Item::Uncommitted)) && f.size_bytes > BIG;
    view()
        .h(px(30.0))
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(12.0))
        .border_b_1()
        .border_color(white_a(0.04))
        .cursor(Cursor::Pointer)
        .selected_bg(
            move || {
                (shown_file(s).is_some_and(|f| f.path == on))
                    .then(|| selection(s.pane.get() == Pane::Files))
            },
            white_a(0.035),
        )
        .tooltip(tip(f.path.clone()))
        .on_press(move || {
            pick_file(s, path.clone());
            s.pane.set(Pane::Files);
        })
        .child(
            label(letter, 11.0, color)
                .font_weight(FontWeight::BOLD)
                .w(px(14.0))
                .flex_none()
                .text_center(),
        )
        .child(
            // The folder gives way first, then the file name, never the counts.
            view()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .flex_row()
                .child(
                    label(dir, 12.0, DIM)
                        .truncate()
                        .min_w(px(0.0))
                        .flex_shrink(1000.0),
                )
                .child(
                    label(name, 12.0, FG)
                        .font_weight(FontWeight::MEDIUM)
                        .truncate()
                        .min_w(px(0.0))
                        .flex_shrink(1.0),
                ),
        )
        .child(counts(f, big))
}

/// "+12 −9", only the counts that exist; a big file says its size.
fn counts(f: &ChangedFile, big: bool) -> View {
    let row = view().flex_row().flex_none().gap(px(5.0));
    if big {
        return row.child(label(format_size(f.size_bytes), 11.0, DIM));
    }
    row.child((f.added > 0).then(|| label(format!("+{}", f.added), 11.0, GREEN)))
        .child((f.deleted > 0).then(|| label(format!("−{}", f.deleted), 11.0, RED)))
}

/// The diff of the shown file: from the patch, or read whole when big.
fn file_diff(s: Screen) -> Signal<Load<Diff>> {
    let diff = signal(Load::<Diff>::Loading);
    let generation = Rc::new(Cell::new(0u64));
    let last_image = Rc::new(std::cell::RefCell::new(None::<(Option<Item>, String)>));
    // Only another file reads the diff again, not the record of the one shown.
    let shown = computed(move || shown_file(s));
    effect(move || {
        let current = generation.get() + 1;
        generation.set(current);
        let files = files_of(s);
        let Load::Ready(files) = files else {
            if let Load::Failed(e) = files {
                untracked(|| diff.set(Load::Failed(e)));
            } else {
                untracked(|| diff.set(Load::Loading));
            }
            return;
        };
        let Some(f) = shown.get() else {
            untracked(|| diff.set(Load::Failed(String::new())));
            return;
        };
        let uncommitted = s.shown.get() == Some(Item::Uncommitted);
        if gitublo_core::is_image(&f.path) {
            // Another image blanks the view; a reload of the same one keeps it.
            let shown = (s.shown.get(), f.path.clone());
            if last_image.borrow().as_ref() != Some(&shown) {
                untracked(|| diff.set(Load::Loading));
                *last_image.borrow_mut() = Some(shown);
            }
            load_image(s, diff, &files, &f, current, generation.clone());
            return;
        }
        *last_image.borrow_mut() = None;
        if !(uncommitted && f.size_bytes > BIG) {
            untracked(|| diff.set(Load::Ready(files.diff_of(&f.path))));
            return;
        }
        let Some(folder) = s.key.with(|k| k.as_ref().map(|k| k.folder.clone())) else {
            return;
        };
        let latest = generation.clone();
        spawn(async move {
            let loaded = blocking(move || data::big_file(&folder.join(&f.path), "File")).await;
            if latest.get() == current {
                diff.set(match loaded {
                    Ok(d) => Load::Ready(d),
                    Err(e) => Load::Failed(e.to_string()),
                });
            }
        });
    });
    diff
}

/// Reads and decodes both versions of the image `f` off the UI thread.
fn load_image(
    s: Screen,
    diff: Signal<Load<Diff>>,
    files: &Files,
    f: &ChangedFile,
    current: u64,
    latest: Rc<Cell<u64>>,
) {
    let Some(from) = versions_from(s) else {
        return;
    };
    let Some(folder) = s.key.with(|k| k.as_ref().map(|k| k.folder.clone())) else {
        return;
    };
    let new_path = f.path.clone();
    let old_path = match files.diff_of(&f.path) {
        Diff::Patch(text) if f.status == FileStatus::Renamed => renamed_from(&text),
        _ => None,
    }
    .unwrap_or_else(|| new_path.clone());
    spawn(async move {
        let loaded =
            blocking(move || data::load_images(&folder, &from, &old_path, &new_path)).await;
        if latest.get() != current {
            return;
        }
        diff.set(match loaded {
            Ok(Ok(d)) => Load::Ready(Diff::Image(Arc::new(data::ImageDiff::new(d)))),
            Ok(Err(e)) => Load::Failed(e),
            Err(e) => Load::Failed(e.to_string()),
        });
    });
}

/// Where the two versions of the shown item's files come from.
fn versions_from(s: Screen) -> Option<data::ImageFrom> {
    Some(match s.shown.get()? {
        Item::Uncommitted => data::ImageFrom::Working,
        Item::Commit(sha) => data::ImageFrom::Commit(sha),
        Item::Whole => match s.base.get() {
            Load::Ready(Some(b)) => data::ImageFrom::Range(b),
            _ => return None,
        },
        Item::Commits { .. } => match files_of(s) {
            Load::Ready(f) => {
                let (from, to) = f.ends.clone()?;
                data::ImageFrom::Between(from, to)
            }
            _ => return None,
        },
    })
}

/// The new version of the shown Markdown file, read only while `on`.
fn markdown_text(s: Screen, on: Memo<bool>) -> Signal<Load<Arc<str>>> {
    let out = signal(Load::<Arc<str>>::Loading);
    let generation = Rc::new(Cell::new(0u64));
    let last = Rc::new(std::cell::RefCell::new(None::<(Option<Item>, String)>));
    effect(move || {
        let current = generation.get() + 1;
        generation.set(current);
        if !on.get() {
            *last.borrow_mut() = None;
            return;
        }
        // A reload of the files reads the text again.
        let _ = files_of(s);
        let (Some(f), Some(from)) = (shown_file(s), versions_from(s)) else {
            return;
        };
        let Some(folder) = s.key.with(|k| k.as_ref().map(|k| k.folder.clone())) else {
            return;
        };
        // Another file blanks the view; a reload of the same one keeps it.
        let shown = (s.shown.get(), f.path.clone());
        if last.borrow().as_ref() != Some(&shown) {
            untracked(|| out.set(Load::Loading));
            *last.borrow_mut() = Some(shown);
        }
        let latest = generation.clone();
        spawn(async move {
            let loaded = blocking(move || data::load_markdown(&folder, &from, &f.path)).await;
            if latest.get() == current {
                out.set(match loaded {
                    Ok(Ok(text)) => Load::Ready(Arc::from(text)),
                    Ok(Err(e)) => Load::Failed(e),
                    Err(e) => Load::Failed(e.to_string()),
                });
            }
        });
    });
    out
}

/// The old path in a file's patch, when it was renamed.
fn renamed_from(patch: &str) -> Option<String> {
    patch
        .lines()
        .find_map(|l| l.strip_prefix("rename from "))
        .map(str::to_owned)
}

/// What the diff column's body is: a patch, which a reload updates in place,
/// or something drawn again on each change.
#[derive(Clone, PartialEq)]
enum Body {
    Patch(Option<RowKey>, Option<Item>, Option<String>),
    Other(u64),
}

/// The shown file's folder, name and counts.
fn file_title(s: Screen) -> AnyElement {
    dynamic(move || {
        let f = shown_file(s)?;
        // The folder is cut before the file name.
        let (dir, name) = match f.path.rfind('/') {
            Some(i) => (short_dir(&f.path[..=i]), f.path[i + 1..].to_owned()),
            None => (String::new(), f.path.clone()),
        };
        Some(
            // One row with no box around the path: a box would shrink below the
            // name, and the counts would then sit on top of it.
            view()
                .flex_row()
                .items_center()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .tooltip(tip(f.path.clone()))
                .child(
                    mono(dir, 12.0, FG)
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .min_w(px(0.0))
                        .flex_shrink(1.0),
                )
                .child(
                    mono(name, 12.0, FG)
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .min_w(px(0.0))
                        .flex_shrink(0.001),
                )
                .child(
                    view()
                        .flex_row()
                        .flex_none()
                        .gap(px(10.0))
                        .ml(px(10.0))
                        .child(
                            (f.added > 0)
                                .then(|| label(format!("+{}", f.added), 12.0, GREEN).flex_none()),
                        )
                        .child(
                            (f.deleted > 0)
                                .then(|| label(format!("−{}", f.deleted), 12.0, RED).flex_none()),
                        ),
                ),
        )
    })
    .into_element()
}

fn diff_column(ctx: &Ctx, s: Screen) -> View {
    let diff = file_diff(s);
    let prefs = ctx.prefs;
    let both =
        computed(move || diff.with(|d| matches!(d, Load::Ready(Diff::Image(i)) if i.both())));
    let image = computed(move || diff.with(|d| matches!(d, Load::Ready(Diff::Image(_)))));
    let image_modes = {
        let ctx = ctx.clone();
        dynamic(move || both.get().then(|| crate::image_diff::mode_switch(&ctx)))
    };
    let (preview, markdown_modes) = markdown_switch(ctx, s);
    let menu = s.menu;
    let options = move || {
        view()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .h(px(26.0))
            .px(px(8.0))
            .rounded(px(6.0))
            .cursor(Cursor::Pointer)
            .hover(|st| st.bg(white_a(0.06)))
            .label("Diff options")
            .test_id("diff-options")
            .on_press(move || menu.update(|m| *m = !*m))
            .child(icons::sliders(15.0, c(DIM)))
            .child(
                text(move || prefs.with(|p| p.diff.summary()))
                    .text_size(px(12.0))
                    .text_color(c(DIM)),
            )
            .child(crate::widgets::small_key("mod+d"))
    };
    view()
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
        .on_mouse_up(move |_: &MouseEvent| s.pane.set(Pane::Diff))
        .child(
            view()
                .h(px(40.0))
                .flex_none()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .px(px(14.0))
                .border_b_1()
                .border_color(hairline())
                .child(view().flex_1().min_w(px(0.0)).child(file_title(s)))
                .child(image_modes)
                .child(markdown_modes)
                // Lines, words and whitespace mean nothing for a picture or a
                // rendered file.
                .child(dynamic(move || {
                    (!image.get() && !preview.get()).then(options)
                })),
        )
        .child(body(ctx, s, diff, preview))
}

/// Whether the shown file is rendered, and "Diff | Preview" for a Markdown file.
fn markdown_switch(ctx: &Ctx, s: Screen) -> (Memo<bool>, AnyElement) {
    let prefs = ctx.prefs;
    // A deleted file has no new version to render.
    let markdown = computed(move || {
        shown_file(s)
            .is_some_and(|f| gitublo_core::is_markdown(&f.path) && f.status != FileStatus::Deleted)
    });
    let preview = computed(move || markdown.get() && prefs.with(|p| p.diff.markdown_preview));
    let ctx = ctx.clone();
    let modes = dynamic(move || markdown.get().then(|| crate::markdown::mode_switch(&ctx)));
    (preview, modes.into_element())
}

/// The diff, or the Markdown file rendered.
fn body(ctx: &Ctx, s: Screen, diff: Signal<Load<Diff>>, preview: Memo<bool>) -> View {
    let ctx = ctx.clone();
    let text = markdown_text(s, preview);
    // New text of the same file swaps in place, so the preview keeps its
    // scroll position when the file is saved.
    let state = computed(move || {
        text.with(|t| match t {
            Load::Loading => Load::Loading,
            Load::Ready(_) => Load::Ready(()),
            Load::Failed(e) => Load::Failed(e.clone()),
        })
    });
    view().flex_1().min_h(px(0.0)).child(dynamic(move || {
        if !preview.get() {
            return diff_body(&ctx, s, diff);
        }
        dynamic(move || match state.get() {
            Load::Loading => view().flex_1().into_element(),
            Load::Failed(e) => message(&e, DIM).into_element(),
            Load::Ready(()) => crate::markdown::preview(move || {
                text.with(|t| match t {
                    Load::Ready(t) => Some(SharedString::from(t.clone())),
                    _ => None,
                })
            }),
        })
        .into_element()
    }))
}

/// What to say for a file patch with no lines to show, or `None` when it has some.
fn no_lines(patch: &str) -> Option<String> {
    if patch.lines().any(|l| l.starts_with("@@")) {
        return None;
    }
    let has = |prefix: &str| patch.lines().any(|l| l.starts_with(prefix));
    let after = |prefix: &str| {
        patch
            .lines()
            .find_map(|l| l.strip_prefix(prefix))
            .map(|v| v.trim().to_owned())
    };
    let text = if has("Binary files ") || has("GIT binary patch") {
        "Binary file: no text to compare".to_owned()
    } else if has("rename from ") || has("copy from ") {
        "Renamed, content unchanged".to_owned()
    } else if let (Some(old), Some(new)) = (after("old mode "), after("new mode ")) {
        let short = |m: &str| m.get(m.len().saturating_sub(3)..).unwrap_or(m).to_owned();
        format!(
            "Only the file mode changed ({} → {})",
            short(&old),
            short(&new)
        )
    } else if has("new file mode") || has("deleted file mode") {
        "Empty file".to_owned()
    } else if patch.trim().is_empty() {
        return None;
    } else {
        "No changes to show".to_owned()
    };
    Some(text)
}

fn diff_body(ctx: &Ctx, s: Screen, diff: Signal<Load<Diff>>) -> AnyElement {
    let prefs = ctx.prefs;
    let ctx = ctx.clone();
    // The patch on screen. A reload of the same file only changes this text,
    // so the DiffView stays and keeps its scroll position.
    let patch = signal(None::<SharedString>);
    let others = Rc::new(Cell::new(0u64));
    let body_key = computed(move || {
        // A patch with nothing to draw (a binary or empty file) shows a line instead.
        let ready = diff.with(|d| match d {
            Load::Ready(Diff::Patch(text)) if no_lines(text).is_none() => {
                Some(SharedString::from(text.clone()))
            }
            _ => None,
        });
        if let Some(text) = ready {
            untracked(|| patch.set(Some(text)));
            let row = s.key.with(|k| k.as_ref().map(|k| k.row.clone()));
            let file = untracked(|| shown_file(s).map(|f| f.path));
            Body::Patch(row, s.shown.get(), file)
        } else {
            others.set(others.get() + 1);
            Body::Other(others.get())
        }
    });
    dynamic(move || {
        let shown = match body_key.get() {
            Body::Patch(..) => None,
            Body::Other(_) => Some(untracked(|| diff.get())),
        };
        match shown {
            // The files column says it already.
            Some(Load::Failed(e)) if e == data::NOT_IN_A_ROW => view().flex_1(),
            Some(Load::Failed(e)) if !e.is_empty() => message(&e, RED),
            Some(Load::Loading | Load::Failed(_)) => view().flex_1(),
            Some(Load::Ready(Diff::Failed(e))) => message(&e, RED),
            Some(Load::Ready(Diff::Binary(size))) => {
                message(&format!("Binary file · {}", format_size(size)), DIM)
            }
            Some(Load::Ready(Diff::Big(big))) => big_view(big),
            Some(Load::Ready(Diff::Image(d))) => crate::image_diff::image_view(&ctx, d),
            Some(Load::Ready(Diff::Patch(text))) if no_lines(&text).is_some() => {
                message(&no_lines(&text).unwrap_or_default(), DIM)
            }
            Some(Load::Ready(Diff::Patch(_))) | None => view().flex_1().min_h(px(0.0)).child(
                diff_view()
                    .patch(move || patch.get())
                    .inline(move || match prefs.with(|p| p.diff.highlight) {
                        0 => DiffInline::None,
                        1 => DiffInline::Word,
                        _ => DiffInline::Char,
                    })
                    .layout(move || {
                        if prefs.with(|p| p.diff.side_by_side) {
                            DiffLayout::Split
                        } else {
                            DiffLayout::Unified
                        }
                    })
                    .ignore_whitespace(move || prefs.with(|p| p.diff.hide_whitespace))
                    .soft_wrap(move || prefs.with(|p| p.diff.wrap))
                    .expand_all(move || prefs.with(|p| p.diff.whole_file))
                    .font_size(Points(12.0))
                    .line_height(Points(18.0))
                    .classes(diff_classes())
                    .component_ref(&s.diff)
                    .on_scroll(move |e: &DiffViewEvent| {
                        if let DiffViewEvent::Scroll(offset, content, size) = e {
                            s.diff_height.set(size.height.0);
                            stop_at_end(s, offset.y.0, content.height.0 - size.height.0);
                        }
                    })
                    .flex_1(),
            ),
        }
    })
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
    let list = list(count, move |at| {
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

/// Hunk headers: a faint accent wash, muted text.
fn diff_classes() -> DiffViewClasses {
    let mut classes = DiffViewClasses::default();
    classes.separator = Some("bg-primary/7 text-muted-foreground".into());
    classes.file_header = Some("bg-secondary".into());
    classes
}

/// What the arrow keys walk in the history: the special rows, then the commits.
fn history_items(s: Screen) -> Vec<Item> {
    let mut out = Vec::new();
    if s.key
        .with_untracked(|k| k.as_ref().is_some_and(|k| k.is_worktree))
    {
        out.push(Item::Uncommitted);
    }
    if matches!(s.base.get_untracked(), Load::Ready(Some(b)) if b.commits > 0) {
        out.push(Item::Whole);
    }
    if let Load::Ready(all) = s.commits.get_untracked() {
        let q = s.commit_q.get_untracked();
        out.extend(
            visible_commits(&all, &q)
                .into_iter()
                .map(|i| Item::Commit(all[i].sha.clone())),
        );
    }
    out
}

/// Scrolls a list's row `at` to the middle, once it has drawn.
fn scroll_list_to(list: ElementRef, at: usize) {
    list.scroll_to_index(
        u32::try_from(at).unwrap_or(u32::MAX),
        percentage(0.5),
        Points(0.0),
        false,
    );
}

/// Keeps the selected branch row in view, once the list has drawn it.
fn reveal_branch(s: Screen, key: RowKey) {
    set_timeout(Duration::from_millis(30), move || {
        let Some(row) = s.branch_refs.try_with(|m| m.get(&key).copied()).flatten() else {
            return;
        };
        let mut options = RevealOptions::default();
        options.vertical = ScrollAlignment::Nearest;
        options.animated = false;
        row.reveal(options);
    });
}

fn show_in_history(s: Screen, sha: &str) {
    if let Load::Ready(all) = s.commits.get_untracked() {
        let q = s.commit_q.get_untracked();
        let pos = visible_commits(&all, &q)
            .iter()
            .position(|&i| all[i].sha == sha);
        if let Some(pos) = pos {
            scroll_list_to(s.history_list, pos);
        }
    }
}

/// Moves the end of the selected commits, the first one picked stays.
fn extend_in_history(s: Screen, mv: Move) {
    let (Some(Item::Commit(head) | Item::Commits { head, .. }), Load::Ready(all)) =
        (s.shown.get_untracked(), s.commits.get_untracked())
    else {
        move_in_list(s, Pane::History, mv);
        return;
    };
    let q = s.commit_q.get_untracked();
    let rows = visible_commits(&all, &q);
    let at = rows.iter().position(|&i| all[i].sha == head);
    if let Some(next) = mv.apply(at, rows.len()) {
        let sha = all[rows[next]].sha.clone();
        show_in_history(s, &sha);
        extend_to(s, sha);
    }
}

fn move_in_list(s: Screen, pane: Pane, mv: Move) {
    match pane {
        Pane::Branches => {
            let q = s.branch_q.get_untracked();
            let keys: Vec<RowKey> = s.rows.with_untracked(|r| {
                r.iter()
                    .filter(|r| r.matches(&q))
                    .map(|r| r.key.clone())
                    .collect()
            });
            let at = s.current.with_untracked(|c| {
                c.as_ref()
                    .and_then(|c| keys.iter().position(|k| *k == c.key))
            });
            if let Some(next) = mv.apply(at, keys.len()) {
                pick_row(s, keys[next].clone());
                reveal_branch(s, keys[next].clone());
            }
        }
        Pane::Files => {
            let Load::Ready(files) = untracked(|| files_of(s)) else {
                return;
            };
            let picked = s.file_q.with_untracked(|q| visible_files(&files.files, q));
            let current = untracked(|| shown_file(s)).map(|f| f.path);
            let at = picked
                .iter()
                .position(|&i| Some(&files.files[i].path) == current.as_ref());
            if let Some(next) = mv.apply(at, picked.len()) {
                pick_file(s, files.files[picked[next]].path.clone());
                scroll_list_to(s.files_list, next);
            }
        }
        Pane::History => {
            let items = history_items(s);
            // From several commits, the move starts at the last one picked.
            let shown = match s.shown.get_untracked() {
                Some(Item::Commits { head, .. }) => Some(Item::Commit(head)),
                shown => shown,
            };
            let at = items.iter().position(|i| Some(i) == shown.as_ref());
            let Some(next) = mv.apply(at, items.len()) else {
                return;
            };
            let item = items[next].clone();
            if let Item::Commit(sha) = &item {
                show_in_history(s, sha);
            }
            batch(|| {
                set_item(s, item);
                s.file.set(None);
            });
        }
        Pane::Projects | Pane::Diff => {}
    }
}

/// Lines an arrow key scrolls the diff by.
const DIFF_STEP: f32 = 3.0 * 18.0;

fn scroll_diff(s: Screen, mv: Move) {
    let Some(api) = s.diff.api::<DiffViewApi>() else {
        return;
    };
    let y = api.scroll_offset().y.0;
    let page = (s.diff_height.get_untracked() - 2.0 * 18.0).max(DIFF_STEP);
    let to = match mv {
        Move::Up => y - DIFF_STEP,
        Move::Down => y + DIFF_STEP,
        Move::PageUp => y - page,
        Move::PageDown => y + page,
        Move::First => 0.0,
        // The view stops at its end.
        Move::Last => f32::MAX / 2.0,
    };
    api.set_scroll_offset(point(Points(0.0), Points(to.max(0.0))));
}

/// Takes the diff back to its `end` when a reload left it past there, at `y`.
/// NSH does not stop a glide when the text gets shorter under it: the diff
/// would go on over blank space until the glide runs out.
fn stop_at_end(s: Screen, y: f32, end: f32) {
    let end = end.max(0.0);
    if y > end + 1.0
        && let Some(api) = s.diff.api::<DiffViewApi>()
    {
        api.set_scroll_offset(point(Points(0.0), Points(end)));
    }
}

/// The project screen's keys.
fn bind_keys(ctx: &Ctx, s: Screen) {
    let always = KeyOptions {
        when: nsh_core::keymap::When::Always,
        ..KeyOptions::default()
    };
    let filters = [
        ("mod+1", Pane::Branches),
        ("mod+2", Pane::History),
        ("mod+3", Pane::Files),
    ];
    for (i, (keys, pane)) in filters.into_iter().enumerate() {
        on_key_with(keys, always, move |_| {
            s.pane.set(pane);
            s.fields[i].focus();
            s.fields[i].select_all();
        });
    }
    on_key("shift+mod+m", move |_| toggle_panel(s));
    on_key("shift+mod+f", move |_| {
        if let Some(r) = s.current.get_untracked() {
            show_folder(r.folder);
        }
    });
    {
        let ctx = ctx.clone();
        on_key("mod+i", move |_| {
            if let Some(found) = untracked(|| issue_of(&ctx, s)) {
                open_in_browser(found.url);
            }
        });
    }
    on_key("mod+d", move |_| s.menu.update(|m| *m = !*m));
    {
        let ctx = ctx.clone();
        on_key("shift+mod+d", move |_| {
            ctx.edit_prefs(|p| p.diff.side_by_side = !p.diff.side_by_side);
        });
    }
    let read = ctx.commit_pipelines;
    on_key("mod+o", move |_| {
        // An unfolded pipeline is what the user looks at: open that one.
        if pipeline_unfolded(s)
            && !s.panel.get_untracked()
            && let Some(sha) = s.unfolded.get_untracked()
            && let Some(id) = project_id(s)
            && let Some(url) = read
                .with_untracked(|r| commit_pipeline::read_one(r, &id, &sha).map(|p| p.url.clone()))
        {
            open_in_browser(url);
            return;
        }
        let mr = s.current.get_untracked().and_then(|r| r.mr.map(|m| m.url));
        let project = s
            .project
            .get_untracked()
            .and_then(|p| p.remote.map(|r| r.web_url));
        if let Some(url) = mr.or(project) {
            open_in_browser(url);
        }
    });
}

#[cfg(test)]
mod tests {

    #[test]
    fn patches_with_nothing_to_draw_say_why() {
        let bin = "diff --git a/.DS_Store b/.DS_Store\nnew file mode 100644\nBinary files /dev/null and b/.DS_Store differ\n";
        assert_eq!(
            no_lines(bin).as_deref(),
            Some("Binary file: no text to compare")
        );
        let empty = "diff --git a/x b/x\nnew file mode 100644\nindex 0000000..e69de29\n";
        assert_eq!(no_lines(empty).as_deref(), Some("Empty file"));
        let mode = "diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\n";
        assert_eq!(
            no_lines(mode).as_deref(),
            Some("Only the file mode changed (644 → 755)")
        );
        let moved = "diff --git a/a b/b\nsimilarity index 100%\nrename from a\nrename to b\n";
        assert_eq!(
            no_lines(moved).as_deref(),
            Some("Renamed, content unchanged")
        );
        let text = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-x\n+y\n";
        assert_eq!(no_lines(text), None);
    }

    use super::*;

    #[test]
    fn long_folders_are_cut_in_the_middle() {
        assert_eq!(short_dir("src/search/"), "src/search/");
        assert_eq!(
            short_dir("packages/storefront/src/features/api/"),
            "packages/…/api/"
        );
        assert_eq!(
            short_dir("a-very-long-folder-name/x/"),
            "a-very-long-folder-name/x/"
        );
    }

    #[test]
    fn detached_worktrees_show_their_folder_and_commit() {
        let at = |path: &str, branch: Option<&str>, is_main| Worktree {
            path: path.into(),
            branch: branch.map(str::to_owned),
            head: Some("3206b0d5b8e3e732785b912bf0ab490708ee9968".into()),
            is_main,
            changes: ChangeSummary::default(),
            sync: None,
            merged: false,
        };
        let place = |w: &Worktree| detached_place(w, Path::new("/code/shop"));
        let nested = at("/code/_wt/pr-18/shop", None, false);
        assert_eq!(place(&nested).as_deref(), Some("pr-18 · 3206b0d"));
        let beside = at("/code/shop-fix", None, false);
        assert_eq!(place(&beside).as_deref(), Some("shop-fix · 3206b0d"));
        let main = at("/code/shop", None, true);
        assert_eq!(place(&main).as_deref(), Some("shop · 3206b0d"));
        assert_eq!(place(&at("/code/shop-fix", Some("fix"), false)), None);

        let row = BranchRow {
            key: RowKey::Worktree(nested.path.clone()),
            branch: None,
            detached: place(&nested),
            mr: None,
            changed: 0,
            behind: 0,
            merged: false,
            folder: nested.path.clone(),
            is_worktree: true,
        };
        assert!(row.matches("PR-18"));
        assert!(row.matches("detached 3206b0d"));
        assert!(!row.matches("pr-19"));
    }

    #[test]
    fn branch_rows_count_commits_behind_and_changed_files() {
        let row = |behind, changed, merged| BranchRow {
            key: RowKey::Branch("main".into()),
            branch: Some("main".into()),
            detached: None,
            mr: None,
            changed,
            behind,
            merged,
            folder: "/code/shop".into(),
            is_worktree: true,
        };
        assert_eq!(row(0, 0, false).counts(), None);
        assert_eq!(row(1, 0, false).counts().as_deref(), Some("1 behind"));
        let both = row(1, 2, false).counts();
        assert_eq!(both.as_deref(), Some("1 behind · 2 changed"));
        assert_eq!(row(3, 2, true).counts().as_deref(), Some("2 changed"));
    }

    #[test]
    fn capitals() {
        assert_eq!(capitalise("suggest products"), "Suggest products");
        assert_eq!(capitalise(""), "");
    }

    fn commit(sha: &str) -> Item {
        Item::Commit(sha.to_owned())
    }

    #[test]
    fn a_picked_commit_stays_when_changes_appear() {
        let history = Load::Ready(vec!["b2", "a1"]);
        let picked = commit("a1");
        let chosen = choose_item(
            Some(&picked),
            true,
            &Load::Ready(3),
            &Load::Ready(2),
            &history,
        );
        assert_eq!(chosen, Some(picked));
    }

    #[test]
    fn whole_branch_and_uncommitted_stay_picked() {
        let history = Load::Ready(vec!["b2", "a1"]);
        let whole = choose_item(
            Some(&Item::Whole),
            true,
            &Load::Ready(3),
            &Load::Ready(2),
            &history,
        );
        assert_eq!(whole, Some(Item::Whole));
        // No changes left: the row says so rather than moving away.
        let none = choose_item(
            Some(&Item::Uncommitted),
            true,
            &Load::Ready(0),
            &Load::Ready(2),
            &history,
        );
        assert_eq!(none, Some(Item::Uncommitted));
    }

    #[test]
    fn with_nothing_picked_the_row_default_shows() {
        let history = Load::Ready(vec!["b2", "a1"]);
        let dirty = choose_item(None, true, &Load::Ready(1), &Load::Ready(2), &history);
        assert_eq!(dirty, Some(Item::Uncommitted));
        let ahead = choose_item(None, true, &Load::Ready(0), &Load::Ready(2), &history);
        assert_eq!(ahead, Some(Item::Whole));
        let clean = choose_item(None, true, &Load::Ready(0), &Load::Ready(0), &history);
        assert_eq!(clean, Some(commit("b2")));
        let loading = choose_item(None, true, &Load::Loading, &Load::Loading, &Load::Loading);
        assert_eq!(loading, None);
    }

    #[test]
    fn a_gone_item_falls_back_to_the_row_default() {
        // After a rebase the picked commit is not in the history any more.
        let history = Load::Ready(vec!["c3", "b2"]);
        let gone = choose_item(
            Some(&commit("a1")),
            true,
            &Load::Ready(0),
            &Load::Ready(0),
            &history,
        );
        assert_eq!(gone, Some(commit("c3")));
        // The branch was merged: nothing left to compare.
        let merged = choose_item(
            Some(&Item::Whole),
            true,
            &Load::Ready(0),
            &Load::Ready(0),
            &history,
        );
        assert_eq!(merged, Some(commit("c3")));
        // A branch with no worktree has no uncommitted changes.
        let branch = choose_item(
            Some(&Item::Uncommitted),
            false,
            &Load::Failed(String::new()),
            &Load::Ready(1),
            &history,
        );
        assert_eq!(branch, Some(Item::Whole));
    }

    #[test]
    fn a_commit_past_the_loaded_history_stays() {
        let shas: Vec<String> = (0..data::COMMIT_LIMIT)
            .map(|i| format!("{i:040}"))
            .collect();
        let history = Load::Ready(shas.iter().map(String::as_str).collect());
        let old = commit("an-older-commit");
        let chosen = choose_item(Some(&old), false, &Load::Loading, &Load::Ready(0), &history);
        assert_eq!(chosen, Some(old));
        // While the history loads, the pick stays.
        let picked = commit("a1");
        let loading = choose_item(
            Some(&picked),
            true,
            &Load::Loading,
            &Load::Loading,
            &Load::Loading,
        );
        assert_eq!(loading, Some(picked));
    }

    // A new commit pushes the oldest one out of a history cut at the limit.
    #[test]
    fn several_commits_fall_back_to_the_end_still_loaded() {
        let shas: Vec<String> = (0..data::COMMIT_LIMIT)
            .map(|i| format!("{i:040}"))
            .collect();
        let history = Load::Ready(shas.iter().map(String::as_str).collect());
        let several = |anchor: &str, head: &str| Item::Commits {
            anchor: anchor.to_owned(),
            head: head.to_owned(),
            shas: Rc::new(vec![head.to_owned(), anchor.to_owned()]),
        };
        let choose =
            |item: &Item| choose_item(Some(item), true, &Load::Ready(3), &Load::Ready(2), &history);
        let whole = several(&shas[4], &shas[1]);
        assert_eq!(choose(&whole), Some(whole));
        assert_eq!(choose(&several("gone", &shas[1])), Some(commit(&shas[1])));
        assert_eq!(choose(&several(&shas[1], "gone")), Some(commit(&shas[1])));
        assert_eq!(choose(&several("gone", "too")), Some(Item::Uncommitted));
    }

    fn files(n: usize) -> Load<Rc<Files>> {
        let list = (0..n)
            .map(|i| ChangedFile {
                path: format!("f{i}"),
                status: FileStatus::Modified,
                added: 1,
                deleted: 0,
                size_bytes: 1,
            })
            .collect();
        Load::Ready(Rc::new(Files::new(list, Ok(String::new()), "Changes")))
    }

    fn history(shas: &[&str]) -> Load<Rc<Vec<Commit>>> {
        let list = shas
            .iter()
            .map(|sha| Commit {
                sha: (*sha).to_owned(),
                short_sha: (*sha).to_owned(),
                kind: None,
                scope: None,
                subject: String::new(),
                authors: Vec::new(),
                emails: Vec::new(),
                time: 0,
                body: String::new(),
                is_merge: false,
            })
            .collect();
        Load::Ready(Rc::new(list))
    }

    // The history is sorted by date: a merge lists its commits among the others.
    #[test]
    fn a_merge_does_not_add_to_several_commits() {
        let Load::Ready(all) = history(&["c3", "c2", "c1"]) else {
            unreachable!()
        };
        let picked = several(&all, "c2".to_owned(), "c3").unwrap();
        let merged = Load::Ready(vec!["m4", "c3", "side", "c2", "c1"]);
        let chosen = choose_item(
            Some(&picked),
            true,
            &Load::Ready(0),
            &Load::Ready(0),
            &merged,
        );
        let Some(Item::Commits { shas, .. }) = chosen else {
            panic!("{chosen:?}")
        };
        assert_eq!(*shas, ["c3", "c2"]);
        assert_eq!(several(&all, "gone".to_owned(), "c3"), None);
    }

    // The screen's signals as the watcher drives them: the row's data lands,
    // then a reload brings uncommitted changes into the same worktree.
    #[test]
    fn a_reload_with_new_changes_keeps_the_item_shown() {
        let runtime = nsh_core::element::Runtime::default();
        let _entered = runtime.enter();
        let row = RowKey::Worktree(PathBuf::from("/w/feature"));
        let key = {
            let row = row.clone();
            computed(move || {
                Some(LoadKey {
                    row: row.clone(),
                    folder: PathBuf::from("/w/feature"),
                    branch: Some("feature".to_owned()),
                    is_worktree: true,
                    changes: ChangeSummary::default(),
                    head: None,
                    reload: 0,
                })
            })
        };
        let loaded = signal(None::<RowKey>);
        let changes = signal(Load::<Rc<Files>>::Loading);
        let base = signal(Load::<Option<BranchBase>>::Loading);
        let commits = signal(Load::<Rc<Vec<Commit>>>::Loading);
        let item = signal(None::<Pick>);
        let shown = shown_item(item, key, loaded, changes, base, commits);
        keep_item(shown, loaded, key, item);
        assert_eq!(shown.get_untracked(), None);

        batch(|| {
            changes.set(files(0));
            base.set(Load::Ready(None));
            commits.set(history(&["b2", "a1"]));
            loaded.set(Some(row.clone()));
        });
        assert_eq!(shown.get_untracked(), Some(commit("b2")));

        changes.set(files(2));
        assert_eq!(shown.get_untracked(), Some(commit("b2")));

        // A rebase that drops the commit falls back to the row's default,
        // which then stays too.
        commits.set(history(&["c3"]));
        assert_eq!(shown.get_untracked(), Some(Item::Uncommitted));
        changes.set(files(3));
        assert_eq!(shown.get_untracked(), Some(Item::Uncommitted));
    }

    #[test]
    fn a_reload_with_new_changes_keeps_the_file_shown() {
        let runtime = nsh_core::element::Runtime::default();
        let _entered = runtime.enter();
        let row = RowKey::Worktree(PathBuf::from("/w/feature"));
        let key = {
            let row = row.clone();
            computed(move || {
                Some(LoadKey {
                    row: row.clone(),
                    folder: PathBuf::from("/w/feature"),
                    branch: Some("feature".to_owned()),
                    is_worktree: true,
                    changes: ChangeSummary::default(),
                    head: None,
                    reload: 0,
                })
            })
        };
        let changed = |paths: &[&str]| -> Vec<ChangedFile> {
            paths
                .iter()
                .map(|p| ChangedFile {
                    path: (*p).to_owned(),
                    status: FileStatus::Modified,
                    added: 1,
                    deleted: 0,
                    size_bytes: 1,
                })
                .collect()
        };
        let loaded = signal(None::<RowKey>);
        let list = signal(changed(&["old-row.ts"]));
        let query = signal(String::new());
        let file = signal(None::<FilePick>);
        let shown = computed(move || {
            list.with(|l| {
                let at = file.with(|f| query.with(|q| choose_file(l, f.as_ref(), q)));
                at.map(|i| l[i].path.clone())
            })
        });
        keep_file(shown, loaded, key, file);
        let on_screen = || shown.get_untracked().unwrap();
        // The files of the row before this one are not recorded.
        assert_eq!(file.get_untracked(), None);

        batch(|| {
            list.set(changed(&["session.ts"]));
            loaded.set(Some(row.clone()));
        });
        list.set(changed(&["helpers.ts", "session.ts"]));
        assert_eq!(on_screen(), "session.ts");

        // The filter shows its first match, unless the user picked the file.
        query.set("help".to_owned());
        assert_eq!(on_screen(), "helpers.ts");
        query.set(String::new());
        file.set(Some(FilePick {
            path: "session.ts".to_owned(),
            by_hand: true,
        }));
        query.set("help".to_owned());
        assert_eq!(on_screen(), "session.ts");
        query.set(String::new());

        // A picked file that goes does not take the screen when it comes back.
        list.set(changed(&["helpers.ts"]));
        assert_eq!(on_screen(), "helpers.ts");
        list.set(changed(&["a.ts", "helpers.ts", "session.ts"]));
        assert_eq!(on_screen(), "helpers.ts");
    }

    #[test]
    fn a_missing_project_loads_again_when_a_scan_ends() {
        let runtime = nsh_core::element::Runtime::default();
        let _entered = runtime.enter();
        let scan = |done| crate::Progress { loaded: true, done };
        let (progress, missing) = (signal(scan(false)), signal(false));
        let loads = Rc::new(Cell::new(0));
        let count = loads.clone();
        look_again(progress, missing, move || count.set(count.get() + 1));

        progress.set(scan(true));
        assert_eq!(loads.get(), 0);

        missing.set(true);
        progress.set(scan(false));
        assert_eq!(loads.get(), 0);
        progress.set(scan(true));
        assert_eq!(loads.get(), 1);
    }

    #[test]
    fn messages_are_joined_into_paragraphs() {
        let body = "Show up to eight products. The list asks\nthe API once.\n\n- one\n- two\n\nRefs SHOP-142\n\nCo-Authored-By: Bea <b@x>";
        assert_eq!(
            reflow(body),
            "Show up to eight products. The list asks the API once.\n\n- one\n- two\n\nRefs SHOP-142"
        );
    }
}
