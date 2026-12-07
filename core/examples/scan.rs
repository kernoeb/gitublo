//! Discovers the repositories under the given folders and loads them all, read-only.
//! cargo run -p gitublo-core --release --example scan <folder>…

#![allow(clippy::print_stdout, reason = "a command-line report")]

use std::path::PathBuf;
use std::time::Instant;

fn main() -> Result<(), &'static str> {
    let roots: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if roots.is_empty() {
        return Err("give one or more folders to scan");
    }

    let start = Instant::now();
    let paths = gitublo_core::discover(&roots, 3);
    let discovered = start.elapsed();

    // A pool as big as the CPU count: one thread per project would start
    // hundreds of git processes at once and slow every one of them.
    let jobs: usize = std::env::var("JOBS")
        .ok()
        .and_then(|j| j.parse().ok())
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(4, std::num::NonZero::get));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut loaded: Vec<_> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..jobs)
            .map(|_| {
                s.spawn(|| {
                    let mut done = Vec::new();
                    while let Some(p) =
                        paths.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                    {
                        let t = Instant::now();
                        done.push((p.clone(), gitublo_core::load_project(p), t.elapsed()));
                    }
                    done
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    });
    loaded.sort_by(|a, b| a.0.cmp(&b.0));
    let total = start.elapsed();

    for (_, r, took) in &loaded {
        match r {
            Ok(p) => println!(
                "{:>6.0} ms  {:<28} {:<24} files {:>3} +{:<5} -{:<5} untracked {:>3} wt {} sync {:<8} stash {} tag {} (+{}) act {}",
                took.as_secs_f64() * 1000.0,
                p.name,
                p.branch,
                p.changes.files,
                p.changes.added,
                p.changes.deleted,
                p.changes.untracked,
                p.worktrees.len(),
                p.sync
                    .map_or("-".into(), |s| format!("+{}/-{}", s.ahead, s.behind)),
                p.stashes,
                p.latest_tag.as_deref().unwrap_or("-"),
                p.commits_since_tag,
                p.activity.iter().sum::<u32>(),
            ),
            Err(e) => println!("{:>6.0} ms  error: {e}", took.as_secs_f64() * 1000.0),
        }
    }
    let mut slow: Vec<_> = loaded.iter().map(|(p, _, t)| (*t, p)).collect();
    slow.sort_by_key(|s| std::cmp::Reverse(s.0));
    println!("\nslowest:");
    for (t, p) in slow.iter().take(5) {
        println!("  {:>6.0} ms  {}", t.as_secs_f64() * 1000.0, p.display());
    }
    // The app reloads projects after watcher events: the same process, warm caches.
    let again = Instant::now();
    let ok = gitublo_core::scan(&roots, 3)
        .iter()
        .filter(|r| r.is_ok())
        .count();
    println!(
        "second pass in the same process: {ok} projects in {:.0} ms",
        again.elapsed().as_secs_f64() * 1000.0
    );
    println!(
        "\n{} projects, {jobs} jobs, discover {:.0} ms, total {:.0} ms",
        paths.len(),
        discovered.as_secs_f64() * 1000.0,
        total.as_secs_f64() * 1000.0
    );
    Ok(())
}
