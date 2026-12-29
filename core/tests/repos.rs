//! Tests on fixture repositories built in a temp folder.

#![allow(
    clippy::unwrap_used,
    reason = "a fixture that cannot be built must stop the test"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use gitublo_core::*;

/// Runs git for fixture setup, away from the user's own config (hooks, signing).
fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Ann Author")
        .env("GIT_AUTHOR_EMAIL", "ann@example.org")
        .env("GIT_COMMITTER_NAME", "Ann Author")
        .env("GIT_COMMITTER_EMAIL", "ann@example.org")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn init(dir: &Path) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q", "-b", "main"]);
    fs::canonicalize(dir).unwrap()
}

fn commit(dir: &Path, file: &str, content: &str, msg: &str) {
    let p = dir.join(file);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, content).unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", msg]);
}

#[test]
fn commits_parse_conventional_and_co_authors() {
    let t = tempfile::tempdir().unwrap();
    let repo = init(&t.path().join("r"));
    commit(&repo, "a.txt", "a\n", "chore: init");
    commit(
        &repo,
        "b.txt",
        "b\n",
        "feat(ui)!: add the panel\n\nLonger body.\n\nCo-Authored-By: Claude Opus <noreply@anthropic.com>\nCo-authored-by: Bea Two <bea@x.org>",
    );
    let list = commits(&repo, None, 10).unwrap();
    assert_eq!(list.len(), 2);
    let c = &list[0];
    assert_eq!(c.kind.as_deref(), Some("feat"));
    assert_eq!(c.scope.as_deref(), Some("ui"));
    assert_eq!(c.subject, "add the panel");
    assert_eq!(c.authors, vec!["Ann Author", "Claude Opus", "Bea Two"]);
    assert_eq!(
        c.emails,
        vec!["ann@example.org", "noreply@anthropic.com", "bea@x.org"]
    );
    assert!(c.body.starts_with("Longer body."));
    assert!(c.body.ends_with("Bea Two <bea@x.org>"));
    assert_eq!(c.short_sha.len(), 7);
    assert!(c.time > 0);
    assert_eq!(commits(&repo, Some("main"), 1).unwrap().len(), 1);
}

#[test]
fn ahead_and_behind_upstream() {
    let t = tempfile::tempdir().unwrap();
    let origin = t.path().join("origin.git");
    git(
        t.path(),
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            origin.to_str().unwrap(),
        ],
    );
    let a = init(&t.path().join("a"));
    commit(&a, "f.txt", "1\n", "chore: one");
    git(&a, &["remote", "add", "origin", origin.to_str().unwrap()]);
    git(&a, &["push", "-q", "-u", "origin", "main"]);

    git(t.path(), &["clone", "-q", origin.to_str().unwrap(), "b"]);
    let b = t.path().join("b");
    commit(&b, "g.txt", "2\n", "fix: from b");
    git(&b, &["push", "-q"]);

    commit(&a, "h.txt", "3\n", "feat: local 1");
    commit(&a, "i.txt", "4\n", "feat: local 2");
    git(&a, &["fetch", "-q"]);

    let p = load_project(&a).unwrap();
    assert_eq!(
        p.sync,
        Some(Sync {
            ahead: 2,
            behind: 1
        })
    );
    assert_eq!(p.branch, "main");
    // A local path remote has no web page.
    assert_eq!(p.remote, None);

    let local = commits(&a, None, 2).unwrap();
    let not_pushed = unpushed(&a, None, 50).unwrap();
    assert_eq!(not_pushed.upstream, "origin/main");
    assert_eq!(
        not_pushed.shas,
        vec![local[0].sha.clone(), local[1].sha.clone()]
    );
    assert_eq!(unpushed(&a, Some("refs/heads/main"), 50), Some(not_pushed));
    // A branch with no upstream has nothing to compare with.
    git(&a, &["branch", "solo"]);
    assert_eq!(unpushed(&a, Some("refs/heads/solo"), 50), None);
    git(&a, &["pull", "-q", "--no-rebase", "--no-edit"]);
    git(&a, &["push", "-q"]);
    assert_eq!(unpushed(&a, None, 50).unwrap().shas, Vec::<String>::new());
}

#[test]
fn worktrees_and_merged_branches() {
    let t = tempfile::tempdir().unwrap();
    let repo = init(&t.path().join("r"));
    commit(&repo, "base.txt", "base\n", "chore: base");

    // Merged with a merge commit.
    git(&repo, &["checkout", "-q", "-b", "feat/merged"]);
    commit(&repo, "m.txt", "m\n", "feat: merged work");
    git(&repo, &["checkout", "-q", "main"]);
    git(
        &repo,
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "Merge feat/merged",
            "feat/merged",
        ],
    );

    // Squash merged, as GitLab does.
    git(&repo, &["checkout", "-q", "-b", "feat/squashed"]);
    commit(&repo, "s1.txt", "s1\n", "feat: part 1");
    commit(&repo, "s2.txt", "s2\n", "feat: part 2");
    git(&repo, &["checkout", "-q", "main"]);
    git(&repo, &["merge", "-q", "--squash", "feat/squashed"]);
    git(&repo, &["commit", "-q", "-m", "feat: squashed"]);

    // Not merged.
    git(&repo, &["checkout", "-q", "-b", "feat/open"]);
    commit(&repo, "o.txt", "o\n", "feat: open work");
    git(&repo, &["checkout", "-q", "main"]);

    // A new branch with no commit of its own.
    git(&repo, &["branch", "feat/fresh"]);

    let wt = t.path().join("wt");
    for b in ["feat/merged", "feat/squashed", "feat/open", "feat/fresh"] {
        let dir = wt.join(b.replace('/', "-"));
        git(&repo, &["worktree", "add", "-q", dir.to_str().unwrap(), b]);
    }
    fs::write(wt.join("feat-open/o.txt"), "o\nmore\n").unwrap();

    let p = load_project(&repo).unwrap();
    assert_eq!(p.worktrees.len(), 5);
    let by = |b: &str| {
        p.worktrees
            .iter()
            .find(|w| w.branch.as_deref() == Some(b))
            .unwrap()
    };
    assert!(by("main").is_main);
    assert!(!by("main").merged);
    assert!(by("feat/merged").merged);
    assert!(by("feat/squashed").merged);
    assert!(!by("feat/open").merged);
    assert!(!by("feat/fresh").merged);
    assert_eq!(by("feat/open").changes.files, 1);
    assert_eq!(by("feat/open").changes.added, 1);
    assert_eq!(p.changes, ChangeSummary::default());

    // Linked worktrees are not projects of their own.
    let found = discover(&[t.path().to_path_buf()], 3);
    assert_eq!(found, vec![repo.clone()]);
}

#[test]
fn working_diff_holds_untracked_files() {
    let t = tempfile::tempdir().unwrap();
    let repo = init(&t.path().join("r"));
    commit(&repo, "a.txt", "one\ntwo\n", "chore: init");
    fs::write(repo.join("a.txt"), "one\nTWO\n").unwrap();
    fs::write(repo.join("new file.txt"), "hello\nworld").unwrap();
    fs::write(repo.join("blob.bin"), [0u8, 1, 2, 3]).unwrap();
    fs::write(repo.join(".gitignore"), "ignored.log\n").unwrap();
    fs::write(repo.join("ignored.log"), "noise\n").unwrap();

    let patch = working_diff(&repo).unwrap();
    assert!(patch.contains("diff --git a/a.txt b/a.txt"), "{patch}");
    assert!(patch.contains("-two\n+TWO\n"));
    assert!(patch.contains(
        "diff --git a/new file.txt b/new file.txt\nnew file mode 100644\n--- /dev/null\n+++ b/new file.txt\n@@ -0,0 +1,2 @@\n+hello\n+world\n\\ No newline at end of file\n"
    ));
    assert!(patch.contains("Binary files /dev/null and b/blob.bin differ"));
    assert!(!patch.contains("b/ignored.log"));

    let files = changed_files(&repo).unwrap();
    let get = |p: &str| files.iter().find(|f| f.path == p).unwrap();
    assert_eq!(get("a.txt").status, FileStatus::Modified);
    assert_eq!((get("a.txt").added, get("a.txt").deleted), (1, 1));
    assert_eq!(get("new file.txt").status, FileStatus::Untracked);
    assert_eq!(get("new file.txt").added, 2);
    assert_eq!(get("new file.txt").size_bytes, 11);

    let p = load_project(&repo).unwrap();
    assert_eq!(p.changes.files, 1);
    assert_eq!(p.changes.untracked, 3);
    assert!(p.changes.oldest_change.is_some());

    let sha = commits(&repo, None, 1).unwrap()[0].sha.clone();
    assert!(commit_diff(&repo, &sha).unwrap().contains("+two"));
}

#[test]
fn project_fields_and_no_writes() {
    let t = tempfile::tempdir().unwrap();
    let repo = init(&t.path().join("Proj"));
    commit(&repo, "a.txt", "1\n", "chore: one");
    git(&repo, &["tag", "v1.0.0-rc-1"]);
    commit(&repo, "a.txt", "2\n", "fix: two");
    commit(&repo, "a.txt", "3\n", "feat(x): three");
    fs::write(repo.join("a.txt"), "stash me\n").unwrap();
    git(&repo, &["stash", "-q"]);
    git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "git@gitlab.example.com:acme/backend/shop.git",
        ],
    );
    // Touch a tracked file without changing it: a status that refreshes the index would rewrite it.
    fs::write(repo.join("a.txt"), "3\n").unwrap();

    let before = snapshot(&repo.join(".git"));
    let p = load_project(&repo).unwrap();
    let _ = working_diff(&repo).unwrap();
    let _ = changed_files(&repo).unwrap();
    assert_eq!(
        before,
        snapshot(&repo.join(".git")),
        "the repository was written to"
    );

    // The folder is Proj, the repository on the server is shop.
    assert_eq!(p.name, "shop");
    assert_eq!(p.latest_tag.as_deref(), Some("v1.0.0-rc-1"));
    assert_eq!(p.commits_since_tag, 2);
    assert_eq!(p.stashes, 1);
    assert_eq!(p.activity.len(), ACTIVITY_DAYS);
    assert_eq!(p.activity[ACTIVITY_DAYS - 1], 3, "{:?}", p.activity);
    let r = p.remote.unwrap();
    assert_eq!(
        (r.host.as_str(), r.kind),
        ("gitlab.example.com", RemoteKind::GitLab)
    );
    assert_eq!(r.web_url, "https://gitlab.example.com/acme/backend/shop");
    assert_eq!(p.last_commit.unwrap().kind.as_deref(), Some("feat"));
    assert_eq!(p.sync, None);
}

/// Every file under `.git` with its size and modification time.
fn snapshot(dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let m = e.metadata().unwrap();
            if m.is_dir() {
                stack.push(e.path());
            } else {
                out.push((e.path(), m.len(), m.modified().unwrap()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn empty_repo_loads() {
    let t = tempfile::tempdir().unwrap();
    let repo = init(&t.path().join("empty"));
    fs::write(repo.join("x.txt"), "x\n").unwrap();
    let p = load_project(&repo).unwrap();
    assert_eq!(p.branch, "main");
    assert_eq!(p.last_commit, None);
    assert_eq!(p.changes.untracked, 1);
    assert!(working_diff(&repo).unwrap().contains("+x"));
    assert_eq!(commits(&repo, None, 10).unwrap(), vec![]);
    assert_eq!(commits(&repo, Some("main"), 10).unwrap(), vec![]);
    assert!(commits(&repo, Some("no-such-branch"), 10).is_err());
}

#[test]
fn discover_skips_hidden_and_dependencies() {
    let t = tempfile::tempdir().unwrap();
    let a = init(&t.path().join("group/a"));
    init(&t.path().join("node_modules/dep"));
    init(&t.path().join(".hidden/h"));
    init(&t.path().join("x/y/z/too-deep"));
    init(&a.join("nested"));
    let found = discover(&[t.path().to_path_buf()], 3);
    assert_eq!(found, vec![a]);
}

#[test]
fn watcher_fires_on_file_change() {
    let t = tempfile::tempdir().unwrap();
    let repo = init(&t.path().join("w"));
    commit(&repo, "a.txt", "a\n", "chore: init");
    let p = load_project(&repo).unwrap();

    let (mut w, rx) = Watcher::channel(Duration::from_millis(200)).unwrap();
    w.set_projects(std::slice::from_ref(&p)).unwrap();
    // FSEvents needs a moment before the stream delivers events.
    std::thread::sleep(Duration::from_millis(300));
    while rx.try_recv().is_ok() {}

    fs::write(repo.join("a.txt"), "changed\n").unwrap();
    let id = rx.recv_timeout(Duration::from_secs(5)).expect("no event");
    assert_eq!(id, p.id);
    // One burst gives one event.
    assert!(rx.recv_timeout(Duration::from_millis(500)).is_err());

    // Ignored folders stay quiet.
    fs::create_dir_all(repo.join("node_modules/x")).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    while rx.try_recv().is_ok() {}
    fs::write(repo.join("node_modules/x/i.js"), "1").unwrap();
    assert!(rx.recv_timeout(Duration::from_millis(800)).is_err());
}

#[test]
fn watcher_with_many_repos_reports_the_right_one() {
    // More repositories than FSEvents roots: macOS falls back to watching parent folders.
    let t = tempfile::tempdir().unwrap();
    let mut projects = Vec::new();
    for i in 0..20 {
        let repo = init(&t.path().join(format!("group{}/r{i}", i % 3)));
        commit(&repo, "a.txt", "a\n", "chore: init");
        projects.push(load_project(&repo).unwrap());
    }
    let (mut w, rx) = Watcher::channel(Duration::from_millis(150)).unwrap();
    w.set_projects(&projects).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    while rx.try_recv().is_ok() {}

    fs::write(projects[13].path.join("b.txt"), "new\n").unwrap();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).expect("no event"),
        projects[13].id
    );
    // A file next to the repositories belongs to none of them.
    fs::write(t.path().join("group0/loose.txt"), "x").unwrap();
    assert!(rx.recv_timeout(Duration::from_millis(600)).is_err());
}

// inotify says nothing when a parent of the watched folder moves.
#[cfg(target_os = "macos")]
#[test]
fn watcher_reports_the_repos_of_a_moved_parent_folder() {
    // One repository is watched itself, 20 through their parent folders.
    for count in [1, 20] {
        let t = tempfile::tempdir().unwrap();
        let mut projects = Vec::new();
        for i in 0..count {
            let repo = init(&t.path().join(format!("top/group{}/r{i}", i % 3)));
            commit(&repo, "a.txt", "a\n", "chore: init");
            projects.push(load_project(&repo).unwrap());
        }
        let (mut w, rx) = Watcher::channel(Duration::from_millis(150)).unwrap();
        w.set_projects(&projects).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        while rx.try_recv().is_ok() {}

        fs::rename(t.path().join("top/group0"), t.path().join("top/moved")).unwrap();
        let mut told = Vec::new();
        while let Ok(id) = rx.recv_timeout(Duration::from_secs(2)) {
            told.push(id);
        }
        told.sort();
        let mut gone: Vec<String> = projects.iter().step_by(3).map(|p| p.id.clone()).collect();
        gone.sort();
        assert_eq!(told, gone, "{count} repositories");
    }
}

#[test]
fn commit_files_and_the_whole_branch() {
    let t = tempfile::tempdir().unwrap();
    let repo = init(&t.path().join("shop"));
    commit(&repo, "src/cart.ts", "a\nb\n", "feat(cart): add the cart");
    commit(&repo, "old.ts", "one\ntwo\nthree\n", "chore: helper");
    git(&repo, &["checkout", "-q", "-b", "feat/search"]);
    commit(
        &repo,
        "src/search.ts",
        "x\n",
        "feat(search): suggest products",
    );
    fs::write(repo.join("src/cart.ts"), "a\nc\nd\n").unwrap();
    git(&repo, &["mv", "old.ts", "new.ts"]);
    git(&repo, &["commit", "-q", "-am", "fix(cart): new totals"]);
    let head = git(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
    assert!(commits(&repo, None, 5).unwrap().iter().all(|c| !c.is_merge));

    let files = commit_files(&repo, &head).unwrap();
    let got: Vec<(&str, FileStatus, u32, u32)> = files
        .iter()
        .map(|f| (f.path.as_str(), f.status, f.added, f.deleted))
        .collect();
    assert_eq!(
        got,
        [
            ("new.ts", FileStatus::Renamed, 0, 0),
            ("src/cart.ts", FileStatus::Modified, 2, 1)
        ]
    );
    // The first commit of a repository has no parent.
    let first = git(&repo, &["rev-list", "--max-parents=0", "HEAD"]);
    let root = commit_files(&repo, first.trim()).unwrap();
    assert_eq!(root[0].status, FileStatus::Added);

    let base = branch_base(&repo, "refs/heads/feat/search")
        .unwrap()
        .unwrap();
    assert_eq!(base.name, "main");
    assert_eq!(base.commits, 2);
    let files = range_files(&repo, &base.base, &base.tip).unwrap();
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["new.ts", "src/cart.ts", "src/search.ts"]);
    let patch = range_diff(&repo, &base.base, &base.tip).unwrap();
    let parts: Vec<String> = split_patch(&patch).into_iter().map(|(p, _)| p).collect();
    assert_eq!(parts, ["new.ts", "src/cart.ts", "src/search.ts"]);
    assert_eq!(
        branch_ref(&repo, "feat/search").as_deref(),
        Some("refs/heads/feat/search")
    );
    assert_eq!(branch_ref(&repo, "feat/none"), None);
    // A merge commit is marked, and only it.
    git(&repo, &["checkout", "-q", "main"]);
    git(
        &repo,
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "Merge branch 'feat/search'",
            "feat/search",
        ],
    );
    let list = commits(&repo, None, 3).unwrap();
    assert!(list[0].is_merge);
    assert!(!list[1].is_merge);
    git(&repo, &["checkout", "-q", "feat/search"]);
    // On the default branch there is no "whole branch".
    assert_eq!(branch_base(&repo, "refs/heads/main").unwrap(), None);
}

#[test]
fn ends_of_several_commits() {
    let t = tempfile::tempdir().unwrap();
    let repo = init(&t.path().join("r"));
    let made = |file: &str, content: &str| {
        commit(&repo, file, content, file);
        git(&repo, &["rev-parse", "HEAD"]).trim().to_owned()
    };
    let ends = |shas: &[&String]| {
        let shas: Vec<String> = shas.iter().map(|s| (*s).clone()).collect();
        commits_ends(&repo, &shas).unwrap()
    };
    let pair = |a: &String, b: &String| Some((a.clone(), b.clone()));
    let one = made("a.txt", "1\n");
    let two = made("a.txt", "2\n");
    let three = made("b.txt", "3\n");
    // Neighbours, in any order. A gap has no pair of ends.
    assert_eq!(ends(&[&three, &two]), pair(&one, &three));
    assert_eq!(ends(&[&two, &three]), pair(&one, &three));
    assert_eq!(ends(&[&one, &three]), None);
    // From the first commit: everything is new.
    let (from, to) = ends(&[&one, &two, &three]).unwrap();
    let files = range_files(&repo, &from, &to).unwrap();
    assert_eq!(
        files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
        ["a.txt", "b.txt"]
    );
    let old = new_version(
        &repo,
        Versions::Range {
            from: &from,
            to: &to,
        },
        "a.txt",
    )
    .unwrap();
    assert_eq!(old, Version::Bytes(b"2\n".to_vec()));
    let range = Versions::Range {
        from: &from,
        to: &to,
    };
    let pictures = image_pair(&repo, range, "a.txt", "a.txt").unwrap();
    assert_eq!(pictures.old, Version::Missing);

    // A branch from `two`, merged after `three`.
    git(&repo, &["checkout", "-q", "-b", "side", &two]);
    let side = made("side.txt", "s\n");
    assert_eq!(ends(&[&side, &three]), None, "two branches, not merged");
    git(&repo, &["checkout", "-q", "main"]);
    git(&repo, &["merge", "-q", "--no-ff", "-m", "merge", "side"]);
    let merge = git(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
    // The merge and its branch: compared with main before the merge.
    assert_eq!(ends(&[&merge, &side]), pair(&three, &merge));
    assert_eq!(ends(&[&merge, &side, &three]), pair(&two, &merge));
    // Without the branch's own commit, the merge still counts for its changes.
    assert_eq!(ends(&[&merge, &three]), pair(&two, &merge));
    // A merge and the commit made on it, without the branch: as for a merge
    // alone, all that the merge brought to main counts.
    let four = made("c.txt", "4\n");
    assert_eq!(ends(&[&four, &merge]), pair(&three, &four));
}

fn png(w: u32, h: u32, shade: u8) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(w, h, image::Rgba([shade, 0, 0, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn commit_bytes(dir: &Path, file: &str, bytes: &[u8], msg: &str) {
    fs::write(dir.join(file), bytes).unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", msg]);
}

#[test]
fn old_and_new_versions_of_images() {
    let t = tempfile::tempdir().unwrap();
    let repo = init(&t.path().join("r"));
    let (one, two, three) = (png(4, 2, 10), png(6, 3, 20), png(2, 2, 30));
    commit_bytes(&repo, "logo.png", &one, "feat: logo");
    let first = git(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
    commit_bytes(&repo, "logo.png", &two, "feat: new logo");
    let changed = git(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
    commit_bytes(&repo, "icon.png", &three, "feat: icon");
    let added = git(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
    fs::remove_file(repo.join("icon.png")).unwrap();
    git(&repo, &["commit", "-q", "-am", "chore: no icon"]);
    let deleted = git(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
    let bytes = |v: Version| match v {
        Version::Bytes(b) => Some(b),
        _ => None,
    };

    let p = image_pair(&repo, Versions::Commit(&changed), "logo.png", "logo.png").unwrap();
    assert_eq!(bytes(p.old).as_deref(), Some(one.as_slice()));
    assert_eq!(bytes(p.new).as_deref(), Some(two.as_slice()));
    // The first commit has no parent: its files are added.
    let p = image_pair(&repo, Versions::Commit(&first), "logo.png", "logo.png").unwrap();
    assert_eq!(p.old, Version::Missing);
    let p = image_pair(&repo, Versions::Commit(&added), "icon.png", "icon.png").unwrap();
    assert_eq!(
        (p.old, bytes(p.new)),
        (Version::Missing, Some(three.clone()))
    );
    let p = image_pair(&repo, Versions::Commit(&deleted), "icon.png", "icon.png").unwrap();
    assert_eq!(
        (bytes(p.old), p.new),
        (Some(three.clone()), Version::Missing)
    );
    let range = Versions::Range {
        from: &first,
        to: &deleted,
    };
    let p = image_pair(&repo, range, "logo.png", "logo.png").unwrap();
    assert_eq!(bytes(p.old).as_deref(), Some(one.as_slice()));
    assert_eq!(bytes(p.new).as_deref(), Some(two.as_slice()));

    // Uncommitted: HEAD against the disk. Reading never writes under .git.
    let four = png(8, 8, 40);
    fs::write(repo.join("logo.png"), &four).unwrap();
    fs::write(repo.join("new.png"), &one).unwrap();
    let before = snapshot(&repo.join(".git"));
    let p = image_pair(&repo, Versions::Working, "logo.png", "logo.png").unwrap();
    assert_eq!(bytes(p.old).as_deref(), Some(two.as_slice()));
    assert_eq!(bytes(p.new).as_deref(), Some(four.as_slice()));
    let p = image_pair(&repo, Versions::Working, "new.png", "new.png").unwrap();
    assert_eq!((p.old, bytes(p.new)), (Version::Missing, Some(one.clone())));
    fs::remove_file(repo.join("logo.png")).unwrap();
    let p = image_pair(&repo, Versions::Working, "logo.png", "logo.png").unwrap();
    assert_eq!((bytes(p.old), p.new), (Some(two.clone()), Version::Missing));
    assert_eq!(snapshot(&repo.join(".git")), before);

    let pic = decode_picture(&two, 4096).unwrap();
    assert_eq!((pic.width, pic.height), (6, 3));
    assert_eq!(&pic.pixels[..4], &[20, 0, 0, 255]);
}

#[test]
fn tags_by_commit() {
    let t = tempfile::tempdir().unwrap();
    let repo = init(&t.path().join("r"));
    commit(&repo, "a.txt", "a\n", "chore: init");
    git(&repo, &["tag", "v1.0.0"]);
    let first = git(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
    commit(&repo, "b.txt", "b\n", "feat: b");
    git(&repo, &["tag", "-a", "v1.1.0", "-m", "Release 1.1.0"]);
    git(&repo, &["tag", "stable"]);
    let second = git(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
    commit(&repo, "c.txt", "c\n", "fix: c");
    git(&repo, &["switch", "-q", "-c", "side", "HEAD~1"]);
    commit(&repo, "d.txt", "d\n", "feat: d");
    git(&repo, &["tag", "v9.9.9"]);
    let side = git(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
    let before = snapshot(&repo.join(".git"));

    let list = commits(&repo, Some("main"), 50).unwrap();
    let found = tags(&repo, &list);
    assert_eq!(found.get(&first), Some(&vec!["v1.0.0".to_owned()]));
    assert_eq!(
        found.get(&second),
        Some(&vec!["stable".to_owned(), "v1.1.0".to_owned()])
    );
    assert_eq!(found.len(), 2);
    assert!(!found.contains_key(&side));
    assert_eq!(snapshot(&repo.join(".git")), before);
}

#[test]
fn new_version_of_a_text_file() {
    let t = tempfile::tempdir().unwrap();
    let repo = init(&t.path().join("r"));
    commit_bytes(&repo, "README.md", b"# One\n", "docs: one");
    let first = git(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
    commit_bytes(&repo, "README.md", b"# Two\n", "docs: two");
    let second = git(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
    let bytes = |v: Version| match v {
        Version::Bytes(b) => b,
        other => panic!("no bytes: {other:?}"),
    };

    let v = new_version(&repo, Versions::Commit(&first), "README.md").unwrap();
    assert_eq!(bytes(v), b"# One\n");
    let range = Versions::Range {
        from: &first,
        to: &second,
    };
    assert_eq!(
        bytes(new_version(&repo, range, "README.md").unwrap()),
        b"# Two\n"
    );
    fs::write(repo.join("README.md"), b"# Three\n").unwrap();
    let before = snapshot(&repo.join(".git"));
    let v = new_version(&repo, Versions::Working, "README.md").unwrap();
    assert_eq!(bytes(v), b"# Three\n");
    assert_eq!(
        new_version(&repo, Versions::Working, "gone.md").unwrap(),
        Version::Missing
    );
    assert_eq!(snapshot(&repo.join(".git")), before);
}
