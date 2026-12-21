use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum UndoError {
    /// The path is outside every allowed root, contains `..`, is relative,
    /// or resolves (through a link or junction) to somewhere outside.
    #[error("path refused: {path}: {reason}")]
    PathRefused { path: PathBuf, reason: String },
    /// The file is larger than the snapshot limit.
    #[error("{path} is {size} bytes; files over {limit} bytes are not snapshotted")]
    TooLarge {
        path: PathBuf,
        size: u64,
        limit: u64,
    },
    /// The run was first recorded for a different employee.
    #[error("run {run_id} belongs to employee {recorded}, not {given}")]
    EmployeeMismatch {
        run_id: String,
        recorded: String,
        given: String,
    },
    /// No snapshot exists for this run (and path).
    #[error("no snapshot for {0}")]
    NotFound(String),
    /// The run wrote more files, or wrote a file again, after the person
    /// looked at the list they are restoring. Nothing was restored.
    #[error("the run changed its files after they were shown; nothing was restored")]
    FilesChanged,
    /// Restores are a human decision.
    #[error("restoring files requires a signed-in person, not {0}")]
    NotHuman(&'static str),
    /// A stored blob is missing or does not match its hash.
    #[error("snapshot store corrupt: {0}")]
    Corrupt(String),
    #[error("{context}: {source}")]
    Io {
        context: String,
        #[source]
        source: std::io::Error,
    },
    #[error("database error: {0}")]
    Db(#[from] sqlx::Error),
    #[error("storage error: {0}")]
    Storage(#[from] aai_storage::StorageError),
}

impl UndoError {
    pub(crate) fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        UndoError::Io {
            context: context.into(),
            source,
        }
    }

    pub(crate) fn refused(path: &std::path::Path, reason: impl Into<String>) -> Self {
        UndoError::PathRefused {
            path: path.to_path_buf(),
            reason: reason.into(),
        }
    }
}

pub type UndoResult<T> = Result<T, UndoError>;
