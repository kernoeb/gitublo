//! Runs read-only `git` commands.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::Error;

fn command(dir: &Path) -> Command {
    let mut c = Command::new("git");
    // No optional locks: `status` and `diff` must not rewrite the index.
    // No fsmonitor: it would start a daemon that writes a socket into `.git`.
    c.arg("--no-optional-locks")
        .arg("-C")
        .arg(dir)
        .args(["-c", "core.fsmonitor=false"])
        .args(["-c", "core.quotePath=false"])
        .args(["-c", "color.ui=false"])
        .args(["-c", "gc.auto=0"])
        .args(["-c", "maintenance.auto=false"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE");
    c
}

/// Runs git and returns stdout. A non-zero exit is an error.
pub(crate) fn run(dir: &Path, args: &[&str]) -> Result<Vec<u8>, Error> {
    run_stdin(dir, args, None)
}

pub(crate) fn run_stdin(dir: &Path, args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>, Error> {
    let mut c = command(dir);
    c.args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let err = |message: String| Error::Git {
        path: dir.to_path_buf(),
        command: args.join(" "),
        message,
    };
    let mut child = c.spawn().map_err(|e| err(e.to_string()))?;
    if let Some(data) = input {
        let Some(mut stdin) = child.stdin.take() else {
            return Err(err("no stdin pipe".to_string()));
        };
        let data = data.to_vec();
        // Write from another thread so a full stdout pipe cannot deadlock us.
        let writer = std::thread::spawn(move || stdin.write_all(&data));
        let out = child.wait_with_output().map_err(|e| err(e.to_string()))?;
        let _ = writer.join();
        return check(out, err);
    }
    let out = child.wait_with_output().map_err(|e| err(e.to_string()))?;
    check(out, err)
}

fn check(out: std::process::Output, err: impl Fn(String) -> Error) -> Result<Vec<u8>, Error> {
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(err(String::from_utf8_lossy(&out.stderr).trim().to_string()))
    }
}

/// Like `run`, but returns None on failure. For commands that fail in normal cases,
/// such as `describe` in a repository without tags.
pub(crate) fn try_run(dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
    run(dir, args).ok()
}

pub(crate) fn text(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}
