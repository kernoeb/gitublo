use std::fmt;
use std::path::PathBuf;

/// Everything that can go wrong while reading a repository.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// The folder is not a Git repository.
    NotARepo(PathBuf),
    /// A `git` command failed. `message` is its standard error.
    Git {
        path: PathBuf,
        command: String,
        message: String,
    },
    Io {
        path: PathBuf,
        message: String,
    },
    Watch(String),
}

impl Error {
    pub(crate) fn io(path: impl Into<PathBuf>, e: &std::io::Error) -> Error {
        Error::Io {
            path: path.into(),
            message: e.to_string(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotARepo(p) => write!(f, "{} is not a Git repository", p.display()),
            Error::Git {
                path,
                command,
                message,
            } => {
                write!(f, "git {command} failed in {}: {message}", path.display())
            }
            Error::Io { path, message } => write!(f, "{}: {message}", path.display()),
            Error::Watch(m) => write!(f, "watcher: {m}"),
        }
    }
}

impl std::error::Error for Error {}
