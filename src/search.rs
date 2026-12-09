//! What the palette searches, and how: every project, worktree, merge request,
//! recent commit and action, matched with `nucleo-matcher` off the UI thread.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use gitublo_core::Project;
use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

use crate::data::{MergeRequests, Prefs};
use crate::style::tilde;

/// Results each group shows before its "N more" row.
pub const CAP: usize = 5;
/// Results a group shows once expanded.
pub const EXPANDED: usize = 50;
/// Commits indexed per project, unless `GITUBLO_PALETTE_COMMITS` says otherwise.
const COMMITS_PER_PROJECT: usize = 200;
/// Between the parts of a result's detail, as shown.
const SEP: &str = " · ";
/// `SEP` in the text the matcher reads: ASCII and as long, so the marks keep
/// their places and nucleo stays on its fast ASCII path: 3 times faster on 12,000 commits.
const ASCII_SEP: &str = " | ";

/// The groups, in the order they show when their best results tie.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    Projects,
    Branches,
    MergeRequests,
    Commits,
    Actions,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Group::Projects => "Projects",
            Group::Branches => "Branches and worktrees",
            Group::MergeRequests => "Merge requests",
            Group::Commits => "Commits",
            Group::Actions => "Actions",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Refresh,
    ChangeFolders,
    /// The project list: true for every project, false for the changed ones.
    ShowAll(bool),
    Shortcuts,
    SplitOrUnified,
    /// 0 lines, 1 words, 2 characters.
    Highlight(usize),
    MergeRequestPanel,
    CheckForUpdates,
}

/// What a result opens.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Project(String),
    Worktree {
        project: String,
        path: PathBuf,
    },
    MergeRequest {
        project: String,
        branch: String,
        number: u64,
        url: String,
    },
    Commit {
        project: String,
        sha: String,
    },
    Action(Action),
}

/// A result before any query: what it shows and what it opens.
#[derive(Clone, Debug)]
pub struct Entry {
    pub group: Group,
    pub title: String,
    pub detail: String,
    /// A key to show at the right, for actions.
    pub keys: Option<&'static str>,
    pub target: Target,
    /// Breaks ties between equal scores: higher first (recent activity).
    pub rank: i64,
}

/// A commit of the index, kept small: 146 projects hold about 29,000.
pub struct IndexedCommit {
    /// "feat(api): subject", as `git log --oneline` shows it.
    pub line: Box<str>,
    pub sha: Box<str>,
    /// Shared between the commits of one author.
    pub author: Arc<str>,
    pub time: i64,
}

/// The recent commits of each project, by project id.
pub type CommitIndex = Arc<Mutex<HashMap<String, Arc<[IndexedCommit]>>>>;

pub enum IndexJob {
    Load(String, PathBuf),
    Drop(String),
}

/// Everything but the commits, taken from the UI's data when the palette opens.
pub struct Corpus {
    pub entries: Vec<Entry>,
    /// Project names by id, for the commits.
    pub names: HashMap<String, String>,
    pub commits: CommitIndex,
    /// Project ids opened lately, newest first: they lead before any query.
    pub recent: Vec<String>,
}

/// A result with the characters the query matched, as char indices.
#[derive(Clone, Debug)]
pub struct Hit {
    pub group: Group,
    pub title: String,
    pub detail: String,
    pub title_marks: Vec<u32>,
    pub detail_marks: Vec<u32>,
    pub keys: Option<&'static str>,
    pub target: Target,
}

#[derive(Clone, Debug, Default)]
pub struct Results {
    /// Each group with its best hits and how many matched in all, best group first.
    pub groups: Vec<(Group, Vec<Hit>, usize)>,
}

/// Starts the thread that reads the recent commits of the projects it is told of.
pub fn start_index() -> (Sender<IndexJob>, CommitIndex) {
    let limit = std::env::var("GITUBLO_PALETTE_COMMITS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(COMMITS_PER_PROJECT);
    let index = CommitIndex::default();
    let (tx, rx) = channel();
    let shared = index.clone();
    let started = std::thread::Builder::new()
        .name("gitublo-commit-index".into())
        .spawn(move || run_index(&rx, &shared, limit));
    if let Err(e) = started {
        log::warn!("commit index not started: {e}");
    }
    (tx, index)
}

fn run_index(rx: &Receiver<IndexJob>, index: &CommitIndex, limit: usize) {
    let mut authors: HashMap<String, Arc<str>> = HashMap::new();
    while let Ok(first) = rx.recv() {
        let started = Instant::now();
        // A burst, such as the scan's, is read once per project.
        let mut jobs: Vec<IndexJob> = vec![first];
        jobs.extend(rx.try_iter());
        let mut wanted: HashMap<String, Option<PathBuf>> = HashMap::new();
        for job in jobs {
            match job {
                IndexJob::Load(id, path) => wanted.insert(id, Some(path)),
                IndexJob::Drop(id) => wanted.insert(id, None),
            };
        }
        let count = wanted.len();
        for (id, path) in wanted {
            let Some(path) = path else {
                lock(index).remove(&id);
                continue;
            };
            let list = if limit == 0 {
                Vec::new()
            } else {
                read_commits(&path, limit, &mut authors)
            };
            lock(index).insert(id, list.into());
        }
        if timing() {
            let (projects, commits, bytes) = index_size(index);
            log::info!(
                "commit index: {count} projects read in {} ms; {projects} projects, {commits} commits, about {} KB",
                started.elapsed().as_millis(),
                bytes / 1024
            );
        }
    }
}

fn read_commits(
    path: &Path,
    limit: usize,
    authors: &mut HashMap<String, Arc<str>>,
) -> Vec<IndexedCommit> {
    let Ok(list) = gitublo_core::commits(path, None, limit) else {
        return Vec::new();
    };
    list.into_iter()
        .map(|c| {
            let line = match (&c.kind, &c.scope) {
                (Some(k), Some(s)) => format!("{k}({s}): {}", c.subject),
                (Some(k), None) => format!("{k}: {}", c.subject),
                _ => c.subject,
            };
            let name = c.authors.into_iter().next().unwrap_or_default();
            let author = authors
                .entry(name)
                .or_insert_with_key(|n| Arc::from(n.as_str()))
                .clone();
            IndexedCommit {
                line: line.into(),
                sha: c.sha.into(),
                author,
                time: c.time,
            }
        })
        .collect()
}

/// Projects, commits and the bytes they hold, authors counted once each.
fn index_size(index: &CommitIndex) -> (usize, usize, usize) {
    let map = lock(index);
    let mut bytes = 0;
    let mut commits = 0;
    let mut authors = std::collections::HashSet::new();
    for (id, list) in map.iter() {
        bytes += id.len() + size_of::<Arc<[IndexedCommit]>>() + 48;
        for c in list.iter() {
            commits += 1;
            bytes += size_of::<IndexedCommit>() + c.line.len() + c.sha.len();
            if authors.insert(Arc::as_ptr(&c.author)) {
                bytes += c.author.len() + 16;
            }
        }
    }
    (map.len(), commits, bytes)
}

fn lock(index: &CommitIndex) -> std::sync::MutexGuard<'_, HashMap<String, Arc<[IndexedCommit]>>> {
    index.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `GITUBLO_TIMING=1` logs the time of each search and the size of the index.
pub fn timing() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("GITUBLO_TIMING").is_some_and(|v| v != "0"))
}

/// The palette's results apart from commits, from the data on screen.
/// `project_open`: the diff and merge request actions only act on a project.
pub fn entries(
    ps: &[Project],
    prefs: &Prefs,
    mrs: &MergeRequests,
    project_open: bool,
) -> Vec<Entry> {
    let mut out = Vec::new();
    let last = |p: &Project| p.last_commit.as_ref().map_or(0, |c| c.time);
    for p in ps {
        out.push(Entry {
            group: Group::Projects,
            title: p.name.clone(),
            detail: format!("{}{SEP}{}", tilde(&p.path), prefs.category(p)),
            keys: None,
            target: Target::Project(p.id.clone()),
            rank: last(p),
        });
        for w in &p.worktrees {
            let Some(branch) = &w.branch else { continue };
            let detail = if w.is_main {
                p.name.clone()
            } else {
                format!("{}{SEP}{}", p.name, tilde(&w.path))
            };
            out.push(Entry {
                group: Group::Branches,
                title: branch.clone(),
                detail,
                keys: None,
                target: Target::Worktree {
                    project: p.id.clone(),
                    path: w.path.clone(),
                },
                rank: last(p),
            });
        }
        for m in mrs.get(&p.id).into_iter().flatten() {
            out.push(Entry {
                group: Group::MergeRequests,
                title: format!("{} {}", m.reference(), m.title),
                detail: format!("{}{SEP}{}{SEP}{}", p.name, m.author, m.source_branch),
                keys: None,
                target: Target::MergeRequest {
                    project: p.id.clone(),
                    branch: m.source_branch.clone(),
                    number: m.number,
                    url: m.url.clone(),
                },
                rank: m.updated_at,
            });
        }
    }
    out.extend(actions(project_open));
    out
}

fn actions(project_open: bool) -> Vec<Entry> {
    let mut list: Vec<(&str, Option<&'static str>, Action)> = vec![
        ("Refresh now", Some("mod+r"), Action::Refresh),
        ("Folders and repositories…", None, Action::ChangeFolders),
    ];
    list.push((
        "Show the projects with changes",
        Some("alt+mod+1"),
        Action::ShowAll(false),
    ));
    list.push((
        "Show all projects",
        Some("alt+mod+2"),
        Action::ShowAll(true),
    ));
    list.push(("Keyboard shortcuts", Some("mod+/"), Action::Shortcuts));
    list.push(("Check for updates…", None, Action::CheckForUpdates));
    if project_open {
        list.extend([
            (
                "Unified or side by side diff",
                Some("shift+mod+d"),
                Action::SplitOrUnified,
            ),
            ("Highlight changed lines", None, Action::Highlight(0)),
            ("Highlight changed words", None, Action::Highlight(1)),
            ("Highlight changed characters", None, Action::Highlight(2)),
            (
                "Merge request panel",
                Some("shift+mod+m"),
                Action::MergeRequestPanel,
            ),
        ]);
    }
    let count = i64::try_from(list.len()).unwrap_or(0);
    list.into_iter()
        .zip(0..)
        .map(|((title, keys, action), i)| Entry {
            group: Group::Actions,
            title: title.to_owned(),
            detail: String::new(),
            keys,
            target: Target::Action(action),
            rank: count - i,
        })
        .collect()
}

/// A match before its marks are read: where it is, its score and its tie-break.
#[derive(Clone, Copy)]
struct Found {
    at: Source,
    score: u32,
    rank: i64,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Source {
    Entry(usize),
    /// Project, then commit, in the snapshot of the index.
    Commit(usize, usize),
}

/// The haystack of a result: its title and detail on one line.
fn haystack(title: &str, detail: &str, buf: &mut String) -> usize {
    buf.clear();
    buf.push_str(title);
    if !detail.is_empty() {
        buf.push_str(ASCII_SEP);
        buf.extend(detail.chars().map(|c| if c == '·' { '|' } else { c }));
    }
    title.chars().count()
}

fn commit_detail(c: &IndexedCommit, project: &str) -> String {
    let mut s = String::new();
    let short: String = c.sha.chars().take(7).collect();
    let _ = write!(s, "{short}{SEP}{project}{SEP}{}", c.author);
    s
}

/// Searches `corpus` for `query`. A leading `>` keeps only the actions.
/// `expanded` shows more results of one group.
pub fn search(corpus: &Corpus, query: &str, expanded: Option<Group>) -> Results {
    let (only_actions, query) = match query.trim_start().strip_prefix('>') {
        Some(rest) => (true, rest.trim()),
        None => (false, query.trim()),
    };
    let keep = |g: Group| !only_actions || g == Group::Actions;
    if query.is_empty() {
        return first_results(corpus, only_actions, expanded);
    }
    let snapshot: Snapshot = if only_actions {
        Vec::new()
    } else {
        let map = lock(&corpus.commits);
        let mut list: Snapshot = map
            .iter()
            .filter_map(|(id, l)| Some((id.clone(), corpus.names.get(id)?.clone(), l.clone())))
            .collect();
        list.sort_by(|a, b| a.1.cmp(&b.1));
        list
    };
    let mut matcher = Matcher::new(Config::DEFAULT);
    let mut found = scan(corpus, &snapshot, query, keep, &mut matcher, 1);
    // Typo tolerance: with almost no result, try the query with one character
    // left out, which forgives a wrong, extra or swapped letter.
    let chars: Vec<char> = query.chars().collect();
    if found.len() < 3 && (4..=24).contains(&chars.len()) {
        let mut seen: std::collections::HashSet<Source> = found.iter().map(|f| f.at).collect();
        for skip in 0..chars.len() {
            if chars[skip] == ' ' {
                continue;
            }
            let variant: String = chars
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != skip)
                .map(|(_, c)| c)
                .collect();
            // Not the commits: thousands of them, once per letter, cost 30 ms each.
            let few = |g: Group| keep(g) && g != Group::Commits;
            for f in scan(corpus, &snapshot, &variant, few, &mut matcher, 2) {
                if seen.insert(f.at) {
                    found.push(f);
                }
            }
        }
    }
    group(corpus, &snapshot, found, expanded, query, &mut matcher)
}

/// The commits of each project at the time of a search: id, name, commits.
type Snapshot = Vec<(String, String, Arc<[IndexedCommit]>)>;

fn pattern(query: &str) -> Pattern {
    Pattern::new(
        query,
        CaseMatching::Smart,
        Normalization::Smart,
        AtomKind::Fuzzy,
    )
}

/// Scores every entry and indexed commit; `penalty` divides the scores of a looser query.
fn scan(
    corpus: &Corpus,
    commits: &Snapshot,
    query: &str,
    keep: impl Fn(Group) -> bool,
    matcher: &mut Matcher,
    penalty: u32,
) -> Vec<Found> {
    let pattern = &pattern(query);
    // Measured: a word found with a typo scores over 20 points a letter, and
    // letters scattered over a long line 9 to 16.
    let letters = query.chars().filter(|c| !c.is_whitespace()).count();
    let least = u32::try_from(letters)
        .unwrap_or(u32::MAX)
        .saturating_mul(18);
    let mut found = Vec::new();
    let mut buf = String::new();
    let mut wide = Vec::new();
    for (i, e) in corpus.entries.iter().enumerate() {
        if !keep(e.group) {
            continue;
        }
        haystack(&e.title, &e.detail, &mut buf);
        if let Some(score) = pattern
            .score(Utf32Str::new(&buf, &mut wide), matcher)
            .filter(|s| *s >= least)
        {
            // Typed letters found side by side in a name beat the same letters
            // spread over words ("ublo" is gitublo, not "use blob").
            let score = score.saturating_add(whole_bonus(&e.title, query, letters));
            found.push(Found {
                at: Source::Entry(i),
                score: score / penalty,
                rank: e.rank,
            });
        }
    }
    if keep(Group::Commits) {
        for (p, (_, name, list)) in commits.iter().enumerate() {
            for (i, c) in list.iter().enumerate() {
                buf.clear();
                buf.push_str(&c.line);
                buf.push_str(ASCII_SEP);
                buf.extend(c.sha.chars().take(7));
                buf.push_str(ASCII_SEP);
                buf.push_str(name);
                buf.push_str(ASCII_SEP);
                buf.push_str(&c.author);
                if let Some(score) = pattern
                    .score(Utf32Str::new(&buf, &mut wide), matcher)
                    .filter(|s| *s >= least)
                {
                    found.push(Found {
                        at: Source::Commit(p, i),
                        score: score / penalty,
                        rank: c.time,
                    });
                }
            }
        }
    }
    found
}

/// A bonus when the query appears whole in `title`, larger at its start.
/// Spaces, hyphens and other separators are left out of both, so
/// "squads cli" finds `squads-cli`.
fn whole_bonus(title: &str, query: &str, letters: usize) -> u32 {
    let bare = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let query = bare(query);
    if query.is_empty() {
        return 0;
    }
    let per_letter = match bare(title).find(&query) {
        Some(0) => 24,
        Some(_) => 16,
        None => return 0,
    };
    u32::try_from(letters)
        .unwrap_or(u32::MAX)
        .saturating_mul(per_letter)
}

/// Sorts the matches into groups, keeps the best of each, and reads their marks.
fn group(
    corpus: &Corpus,
    commits: &Snapshot,
    found: Vec<Found>,
    expanded: Option<Group>,
    query: &str,
    matcher: &mut Matcher,
) -> Results {
    // Letters scattered over a long line match almost anything: keep only
    // the results that score close to the best one.
    let best = found.iter().map(|f| f.score).max().unwrap_or(0);
    let floor = best * 2 / 5;
    let mut by_group: HashMap<Group, Vec<Found>> = HashMap::new();
    for f in found.into_iter().filter(|f| f.score >= floor) {
        let g = match f.at {
            Source::Entry(i) => corpus.entries[i].group,
            Source::Commit(..) => Group::Commits,
        };
        by_group.entry(g).or_default().push(f);
    }
    let mut groups: Vec<(Group, Vec<Found>)> = by_group.into_iter().collect();
    for (_, list) in &mut groups {
        list.sort_by(|a, b| b.score.cmp(&a.score).then(b.rank.cmp(&a.rank)));
    }
    groups.sort_by(|a, b| {
        let best = |l: &[Found]| l.first().map_or(0, |f| f.score);
        best(&b.1).cmp(&best(&a.1)).then(a.0.cmp(&b.0))
    });
    let mut buf = String::new();
    let mut wide = Vec::new();
    let mut marks = Vec::new();
    let variants = marks_patterns(query);
    Results {
        groups: groups
            .into_iter()
            .map(|(g, list)| {
                let total = list.len();
                let cap = if expanded == Some(g) { EXPANDED } else { CAP };
                let hits = list
                    .into_iter()
                    .take(cap)
                    .map(|f| {
                        let mut hit = hit_of(corpus, commits, f.at);
                        let title_len = haystack(&hit.title, &hit.detail, &mut buf);
                        for p in &variants {
                            marks.clear();
                            if p.indices(Utf32Str::new(&buf, &mut wide), matcher, &mut marks)
                                .is_some()
                            {
                                break;
                            }
                        }
                        split_marks(&mut hit, &marks, title_len);
                        hit
                    })
                    .collect();
                (g, hits, total)
            })
            .collect(),
    }
}

/// The query, then its one-letter-less forms: the first that matches a
/// result gives its marks.
fn marks_patterns(query: &str) -> Vec<Pattern> {
    let chars: Vec<char> = query.chars().collect();
    let mut out = vec![pattern(query)];
    if (4..=24).contains(&chars.len()) {
        for skip in 0..chars.len() {
            let variant: String = chars
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != skip)
                .map(|(_, c)| c)
                .collect();
            out.push(pattern(&variant));
        }
    }
    out
}

fn split_marks(hit: &mut Hit, marks: &[u32], title_len: usize) {
    let title_len = u32::try_from(title_len).unwrap_or(u32::MAX);
    let detail_start = title_len.saturating_add(3);
    let mut sorted = marks.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    for m in sorted {
        if m < title_len {
            hit.title_marks.push(m);
        } else if m >= detail_start {
            hit.detail_marks.push(m - detail_start);
        }
    }
}

fn hit_of(corpus: &Corpus, commits: &Snapshot, at: Source) -> Hit {
    match at {
        Source::Entry(i) => {
            let e = &corpus.entries[i];
            Hit {
                group: e.group,
                title: e.title.clone(),
                detail: e.detail.clone(),
                title_marks: Vec::new(),
                detail_marks: Vec::new(),
                keys: e.keys,
                target: e.target.clone(),
            }
        }
        Source::Commit(p, i) => {
            let (project, name, list) = &commits[p];
            let c = &list[i];
            Hit {
                group: Group::Commits,
                title: c.line.to_string(),
                detail: commit_detail(c, name),
                title_marks: Vec::new(),
                detail_marks: Vec::new(),
                keys: None,
                target: Target::Commit {
                    project: project.clone(),
                    sha: c.sha.to_string(),
                },
            }
        }
    }
}

/// Before any query: the most active projects, then the actions.
fn first_results(corpus: &Corpus, only_actions: bool, expanded: Option<Group>) -> Results {
    let mut groups = Vec::new();
    let wanted: &[Group] = if only_actions {
        &[Group::Actions]
    } else {
        &[Group::Projects, Group::Actions]
    };
    for &g in wanted {
        let mut list: Vec<&Entry> = corpus.entries.iter().filter(|e| e.group == g).collect();
        let opened = |e: &Entry| match &e.target {
            Target::Project(id) => corpus.recent.iter().position(|r| r == id),
            _ => None,
        };
        list.sort_by_key(|e| (opened(e).unwrap_or(usize::MAX), std::cmp::Reverse(e.rank)));
        let total = list.len();
        let cap = if expanded == Some(g) || only_actions {
            EXPANDED
        } else {
            CAP
        };
        let hits = list
            .into_iter()
            .take(cap)
            .map(|e| Hit {
                group: e.group,
                title: e.title.clone(),
                detail: e.detail.clone(),
                title_marks: Vec::new(),
                detail_marks: Vec::new(),
                keys: e.keys,
                target: e.target.clone(),
            })
            .collect();
        if total > 0 {
            groups.push((g, hits, total));
        }
    }
    Results { groups }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(group: Group, title: &str, detail: &str, rank: i64) -> Entry {
        Entry {
            group,
            title: title.into(),
            detail: detail.into(),
            keys: None,
            target: Target::Project(title.into()),
            rank,
        }
    }

    fn corpus() -> Corpus {
        let commits = CommitIndex::default();
        let list: Vec<IndexedCommit> = (0..12)
            .map(|i| IndexedCommit {
                line: format!("fix(api): handle timeout {i}").into(),
                sha: format!("{i:040x}").into(),
                author: Arc::from("Ada"),
                time: i,
            })
            .collect();
        lock(&commits).insert("id-shop".into(), list.into());
        let mut entries = vec![
            entry(Group::Projects, "order-service", "~/code/order-service", 5),
            entry(Group::Projects, "gitublo", "~/code/gitublo", 9),
            entry(Group::Projects, "shop-site", "~/work/clones/old-shop", 3),
            entry(Group::Branches, "feat/palette", "gitublo", 9),
        ];
        entries.extend(actions(false));
        Corpus {
            entries,
            names: HashMap::from([("id-shop".into(), "shop".into())]),
            commits,
            recent: Vec::new(),
        }
    }

    fn titles(r: &Results, g: Group) -> Vec<String> {
        r.groups
            .iter()
            .find(|(x, _, _)| *x == g)
            .map(|(_, hits, _)| hits.iter().map(|h| h.title.clone()).collect())
            .unwrap_or_default()
    }

    #[test]
    fn projects_opened_lately_lead_before_any_query() {
        let mut c = corpus();
        assert_eq!(
            titles(&search(&c, "", None), Group::Projects),
            ["gitublo", "order-service", "shop-site"]
        );
        c.recent = vec!["shop-site".into(), "order-service".into()];
        assert_eq!(
            titles(&search(&c, "", None), Group::Projects),
            ["shop-site", "order-service", "gitublo"]
        );
    }

    #[test]
    fn fuzzy_match_marks_the_letters() {
        let r = search(&corpus(), "gtblo", None);
        assert_eq!(titles(&r, Group::Projects), vec!["gitublo"]);
        let hit = &r.groups[0].1[0];
        assert_eq!(hit.title_marks, vec![0, 2, 4, 5, 6]);
    }

    #[test]
    fn a_space_in_the_query_matches_a_hyphen_in_the_name() {
        let mut c = corpus();
        c.entries
            .push(entry(Group::Projects, "squads-cli", "~/code/squads-cli", 1));
        c.names.insert("id-sq".into(), "squads-cli".into());
        lock(&c.commits).insert(
            "id-sq".into(),
            vec![IndexedCommit {
                line: "fix(chats): show a message the client sent twice".into(),
                sha: format!("{:040x}", 7).into(),
                author: Arc::from("Ada"),
                time: 7,
            }]
            .into(),
        );
        let r = search(&c, "squads cli", None);
        assert_eq!(r.groups[0].0, Group::Projects);
        assert_eq!(r.groups[0].1[0].title, "squads-cli");
    }

    #[test]
    fn a_name_holding_the_query_beats_letters_spread_over_words() {
        let mut c = corpus();
        // A commit of the gitublo project: its text holds the project's name too.
        c.names.insert("id-blob".into(), "gitublo".into());
        lock(&c.commits).insert(
            "id-blob".into(),
            vec![IndexedCommit {
                line: "fix: use blob URL for downloads".into(),
                sha: format!("{:040x}", 99).into(),
                author: Arc::from("Ada"),
                time: 99,
            }]
            .into(),
        );
        let r = search(&c, "ublo", None);
        assert_eq!(r.groups[0].0, Group::Projects);
        assert_eq!(r.groups[0].1[0].title, "gitublo");
    }

    #[test]
    fn a_typo_still_finds_the_project() {
        // A swapped and a wrong letter.
        assert_eq!(
            titles(&search(&corpus(), "gitbulo", None), Group::Projects),
            vec!["gitublo"]
        );
        assert_eq!(
            titles(&search(&corpus(), "ordxr", None), Group::Projects),
            vec!["order-service"]
        );
    }

    #[test]
    fn a_project_is_found_by_its_repository_and_its_folder() {
        for query in ["shop-site", "old-shop"] {
            assert_eq!(
                titles(&search(&corpus(), query, None), Group::Projects),
                vec!["shop-site"],
                "{query}"
            );
        }
    }

    #[test]
    fn scattered_letters_find_nothing() {
        let r = search(&corpus(), "fzul", None);
        assert!(r.groups.is_empty(), "{:?}", r.groups);
    }

    #[test]
    fn commits_are_capped_with_a_count() {
        let r = search(&corpus(), "timeout", None);
        let (_, hits, total) = r
            .groups
            .iter()
            .find(|(g, _, _)| *g == Group::Commits)
            .cloned()
            .unwrap();
        assert_eq!((hits.len(), total), (CAP, 12));
        // Newest first among equal scores.
        assert_eq!(hits[0].title, "fix(api): handle timeout 11");
        assert!(matches!(&hits[0].target, Target::Commit { project, .. } if project == "id-shop"));
        let r = search(&corpus(), "timeout", Some(Group::Commits));
        assert_eq!(titles(&r, Group::Commits).len(), 12);
    }

    #[test]
    fn a_leading_angle_bracket_keeps_only_actions() {
        let r = search(&corpus(), ">refresh", None);
        assert_eq!(r.groups.len(), 1);
        assert_eq!(titles(&r, Group::Actions), vec!["Refresh now"]);
        let all = search(&corpus(), ">", None);
        assert_eq!(all.groups[0].0, Group::Actions);
    }

    #[test]
    fn no_query_shows_the_most_active_projects() {
        let r = search(&corpus(), "  ", None);
        assert_eq!(
            titles(&r, Group::Projects),
            vec!["gitublo", "order-service", "shop-site"]
        );
        assert!(r.groups.iter().all(|(g, _, _)| *g != Group::Commits));
    }
}
