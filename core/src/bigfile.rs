use std::fs::File;
use std::io::Read;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::Error;

/// One checkpoint every this many lines keeps the index small: 1 GB of 10-byte lines
/// needs about 12 MB instead of 800 MB.
const STRIDE: usize = 64;

/// Lines longer than this are cut, so one huge line cannot freeze the UI.
pub const MAX_LINE_BYTES: usize = 64 * 1024;

/// Bytes read at a time while indexing or looking for a line end.
const CHUNK: usize = 256 * 1024;

/// A large file read in pieces: only the lines you ask for are read.
///
/// The line index is built on the first call to `line_count` or `lines`, in one pass.
/// It reads with positioned reads, not a memory map: another program may truncate
/// a working-tree file at any time, and a map would then crash the process.
/// A file that shrinks gives fewer lines, never a crash.
/// `BigFile` is `Send` and `Sync`: build the index on a worker thread if the file is big.
pub struct BigFile {
    path: PathBuf,
    file: File,
    len: u64,
    /// The first bytes, for `is_binary`.
    head: Vec<u8>,
    index: OnceLock<Index>,
}

struct Index {
    /// Byte offset of line 0, STRIDE, 2 * STRIDE…
    checkpoints: Vec<u64>,
    count: usize,
}

impl BigFile {
    /// Opens the file at `path`. The handle stays open, so the file can be
    /// removed afterwards on Unix and still be read.
    ///
    /// # Errors
    ///
    /// When the file cannot be opened or read.
    pub fn open(path: &Path) -> Result<BigFile, Error> {
        let file = File::open(path).map_err(|e| Error::io(path, &e))?;
        let len = file.metadata().map_err(|e| Error::io(path, &e))?.len();
        let mut head = Vec::with_capacity(8000);
        (&file)
            .take(8000)
            .read_to_end(&mut head)
            .map_err(|e| Error::io(path, &e))?;
        Ok(BigFile {
            path: path.to_path_buf(),
            file,
            len,
            head,
            index: OnceLock::new(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Size in bytes when opened.
    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Git's rule: a NUL byte in the first 8000 bytes means binary.
    pub fn is_binary(&self) -> bool {
        crate::status::is_binary(&self.head)
    }

    /// Reads at `offset` into `buf`. Fewer bytes, or none, past the end of the file.
    fn read_at(&self, buf: &mut [u8], offset: u64) -> usize {
        let mut done = 0;
        while done < buf.len() {
            match read_at(&self.file, &mut buf[done..], offset + done as u64) {
                Ok(0) => break,
                Ok(n) => done += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        done
    }

    fn index(&self) -> &Index {
        self.index.get_or_init(|| {
            let mut checkpoints = vec![0];
            let mut count = 0;
            let mut buf = vec![0; CHUNK];
            let mut offset = 0u64;
            let mut last = b'\n';
            loop {
                let n = self.read_at(&mut buf, offset);
                if n == 0 {
                    break;
                }
                for nl in memchr::memchr_iter(b'\n', &buf[..n]) {
                    count += 1;
                    if count % STRIDE == 0 {
                        checkpoints.push(offset + nl as u64 + 1);
                    }
                }
                last = buf[n - 1];
                offset += n as u64;
            }
            if offset > 0 && last != b'\n' {
                count += 1;
            }
            Index { checkpoints, count }
        })
    }

    /// Number of lines. A final newline does not start a new line.
    pub fn line_count(&self) -> usize {
        self.index().count
    }

    /// Lines in `range` (0-based, end excluded), clamped to the file.
    /// Invalid UTF-8 is replaced, line ends are removed, long lines are cut at `MAX_LINE_BYTES`.
    /// When the file got shorter since it was indexed, the lines past its new end are left out.
    pub fn lines(&self, range: Range<usize>) -> Vec<String> {
        let idx = self.index();
        let end = range.end.min(idx.count);
        if range.start >= end {
            return Vec::new();
        }
        let mut pos = idx.checkpoints[range.start / STRIDE];
        for _ in 0..range.start % STRIDE {
            match self.find_newline(pos) {
                Some(nl) => pos = nl + 1,
                None => return Vec::new(),
            }
        }
        let mut out = Vec::with_capacity(end - range.start);
        let mut buf = vec![0; MAX_LINE_BYTES + 1];
        for _ in range.start..end {
            let n = self.read_at(&mut buf, pos);
            if n == 0 {
                break;
            }
            let (mut line, next) = match memchr::memchr(b'\n', &buf[..n]) {
                Some(i) => (&buf[..i], Some(pos + i as u64 + 1)),
                // A line longer than the buffer: keep its start, then find its end.
                None if n > MAX_LINE_BYTES => (
                    &buf[..MAX_LINE_BYTES],
                    self.find_newline(pos).map(|nl| nl + 1),
                ),
                None => (&buf[..n], None),
            };
            if let Some(l) = line.strip_suffix(b"\r") {
                line = l;
            }
            out.push(String::from_utf8_lossy(&line[..line.len().min(MAX_LINE_BYTES)]).into_owned());
            match next {
                Some(p) => pos = p,
                None => break,
            }
        }
        out
    }

    /// The offset of the first newline at or after `from`.
    fn find_newline(&self, mut from: u64) -> Option<u64> {
        let mut buf = vec![0; CHUNK.min(MAX_LINE_BYTES)];
        loop {
            let n = self.read_at(&mut buf, from);
            if n == 0 {
                return None;
            }
            if let Some(i) = memchr::memchr(b'\n', &buf[..n]) {
                return Some(from + i as u64);
            }
            from += n as u64;
        }
    }
}

#[cfg(unix)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> std::io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buf, offset)
}

#[cfg(windows)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> std::io::Result<usize> {
    // `seek_read` moves the file cursor, but nothing here reads from the cursor.
    std::os::windows::fs::FileExt::seek_read(file, buf, offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;
    use std::io::Write;

    fn file(content: &[u8]) -> (tempfile::NamedTempFile, BigFile) {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(content).unwrap();
        let b = BigFile::open(f.path()).unwrap();
        (f, b)
    }

    #[test]
    fn counts_and_ranges() {
        let (_f, b) = file(b"");
        assert_eq!(b.line_count(), 0);
        assert_eq!(b.lines(0..5), [] as [String; 0]);

        let (_f, b) = file(b"a\nb\r\nc");
        assert_eq!(b.line_count(), 3);
        assert_eq!(b.lines(0..10), vec!["a", "b", "c"]);

        let text = (0..1000).fold(String::new(), |mut s, i| {
            let _ = writeln!(s, "line {i}");
            s
        });
        let (_f, b) = file(text.as_bytes());
        assert_eq!(b.line_count(), 1000);
        assert_eq!(b.lines(130..133), vec!["line 130", "line 131", "line 132"]);
        assert_eq!(b.lines(999..2000), vec!["line 999"]);
        assert_eq!(b.lines(63..65), vec!["line 63", "line 64"]);
    }

    #[test]
    fn long_lines_are_cut() {
        let mut text = vec![b'x'; MAX_LINE_BYTES * 3];
        text.extend_from_slice(b"\nnext\n");
        let (_f, b) = file(&text);
        assert_eq!(b.line_count(), 2);
        let got = b.lines(0..2);
        assert_eq!(got[0].len(), MAX_LINE_BYTES);
        assert_eq!(got[1], "next");
    }

    #[test]
    fn truncated_after_indexing() {
        let text = (0..1000).fold(String::new(), |mut s, i| {
            let _ = writeln!(s, "line {i}");
            s
        });
        let (f, b) = file(text.as_bytes());
        assert_eq!(b.line_count(), 1000);
        // Another program cuts the file to its first 100 lines.
        let keep = text.lines().take(100).map(|l| l.len() + 1).sum::<usize>();
        f.as_file().set_len(keep as u64).unwrap();
        assert_eq!(b.lines(98..102), vec!["line 98", "line 99"]);
        assert_eq!(b.lines(500..510), [] as [String; 0]);
        assert_eq!(b.lines(990..1000), [] as [String; 0]);
        f.as_file().set_len(0).unwrap();
        assert_eq!(b.lines(0..3), [] as [String; 0]);
    }

    #[test]
    fn lossy_utf8() {
        let (_f, b) = file(b"ok\n\xff\xfe bad\n");
        assert_eq!(b.lines(1..2), vec!["\u{fffd}\u{fffd} bad"]);
    }
}
