//! A 200 MB file must open and index without allocating its size.
//! Its own test binary, so the counting allocator sees no other test.

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{BufWriter, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use gitublo_core::BigFile;

struct Counting;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes straight to the system allocator with the same
// layout; the counters do not touch the memory.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        // SAFETY: the caller's contract for `alloc` is passed on unchanged.
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            let now = CURRENT.fetch_add(l.size(), Ordering::Relaxed) + l.size();
            PEAK.fetch_max(now, Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: `p` came from `alloc` above with this layout, as the caller promises.
        unsafe { System.dealloc(p, l) };
        CURRENT.fetch_sub(l.size(), Ordering::Relaxed);
    }
}

#[global_allocator]
static A: Counting = Counting;

#[test]
#[allow(
    clippy::print_stderr,
    reason = "shows the timing and peak to whoever runs the test"
)]
fn big_file_stays_out_of_the_heap() {
    const SIZE: usize = 200 * 1024 * 1024;
    let line: &[u8] =
        b"2026-12-07T10:00:00Z INFO gitublo some log line with a bit of text in it .....\n";
    let f = tempfile::NamedTempFile::new().unwrap();
    {
        let mut w = BufWriter::new(f.as_file());
        let mut written = 0;
        let mut i = 0u64;
        while written < SIZE {
            let prefix = format!("{i:010} ");
            w.write_all(prefix.as_bytes()).unwrap();
            w.write_all(line).unwrap();
            written += prefix.len() + line.len();
            i += 1;
        }
        w.flush().unwrap();
    }
    let expected_lines = {
        let line_len = 11 + line.len();
        SIZE.div_ceil(line_len)
    };

    let base = CURRENT.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let start = Instant::now();
    let b = BigFile::open(f.path()).unwrap();
    let count = b.line_count();
    let took = start.elapsed();
    let middle = b.lines(count / 2..count / 2 + 3);
    let peak = PEAK.load(Ordering::Relaxed) - base;

    eprintln!(
        "200 MB: {count} lines indexed in {took:?}, peak heap {} KB",
        peak / 1024
    );
    assert_eq!(count, expected_lines);
    assert_eq!(
        middle[0],
        format!(
            "{:010} 2026-12-07T10:00:00Z INFO gitublo some log line with a bit of text in it .....",
            count / 2
        )
    );
    assert!(peak < 8 * 1024 * 1024, "peak heap {peak} bytes");
    assert!(took.as_secs() < 5, "indexing took {took:?}");
}
