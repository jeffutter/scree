use belay_core::{Categorize, Category};

/// Every failure Scree reports. `Categorize` maps each variant to a belay
/// category, which fixes the error code and the exit status. A variant's own
/// text must not repeat its source: belay appends the cause chain. When you
/// wrap another error, keep it as the source with [`Error::caused`], never
/// interpolated into the text.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The command line or a request is malformed.
    #[error("{0}")]
    Usage(String),
    #[error("{0}")]
    NotFound(String),
    /// A rule forbids the action given the current state (blocked, open
    /// criteria, human-only, cycle, cross-Project).
    #[error("{0}")]
    Refused(String),
    /// The content of an input is rejected whatever the state: a path that is
    /// not UTF-8, a directory that is not a root checkout.
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Conflict(String),
    #[error("I/O error")]
    Io(#[from] std::io::Error),
    /// Finding, opening, upgrading or writing the database (belay-sqlite).
    /// A bare `rusqlite::Error` converts into this, so busy and locked
    /// databases get belay's `Busy` category.
    #[error(transparent)]
    Database(#[from] belay_sqlite::Error),
    /// Git could not be run to find the scope (belay-git).
    #[error(transparent)]
    Git(#[from] belay_git::Error),
    /// The web server's discovery socket or lock (belay-discovery).
    #[error(transparent)]
    Discovery(#[from] belay_discovery::Error),
    /// The skill file could not be generated or checked (belay-skill).
    #[error(transparent)]
    Skill(#[from] belay_skill::Error),
    /// `scree docs` was asked for a topic that does not exist.
    #[error(transparent)]
    Docs(#[from] belay_cli::ContractError),
    /// The work belay-cli does around a command, such as setting up signals.
    #[error(transparent)]
    Cli(#[from] belay_cli::CliError),
    /// The database or its directory cannot be found or used.
    #[error("{0}")]
    Storage(String),
    #[error("{0}")]
    Other(String),
    /// Wraps another error with context text and an explicit category, keeping
    /// the cause in the source chain instead of interpolating it.
    #[error("{message}")]
    Caused {
        message: String,
        category: Category,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    /// A long text argument could not be read from the command line, a file
    /// or stdin (belay-cli); the text names the argument.
    #[error(transparent)]
    Text(#[from] belay_cli::TextError),
}

impl Error {
    /// Wrap `source` with a context message and an explicit category, keeping
    /// the cause in the source chain so belay renders "message: cause".
    pub fn caused<E: std::error::Error + Send + Sync + 'static>(
        category: Category,
        message: impl Into<String>,
        source: E,
    ) -> Self {
        Error::Caused {
            message: message.into(),
            category,
            source: Box::new(source),
        }
    }

    /// The message with its cause chain ("I/O error: disk full"), for places
    /// that do not render through belay's `ErrorBody` (the TUI status line,
    /// the web log). `Display` alone omits the cause of `Db` and `Io`.
    pub fn detail(&self) -> String {
        belay_core::ErrorBody::new(self).message
    }
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Database(e.into())
    }
}

impl Categorize for Error {
    fn category(&self) -> Category {
        match self {
            Error::Other(_) => Category::Failure,
            Error::Caused { category, .. } => *category,
            Error::Text(e) => e.category(),
            Error::Usage(_) => Category::Usage,
            Error::NotFound(_) => Category::NotFound,
            Error::Refused(_) => Category::Refused,
            Error::Invalid(_) => Category::Invalid,
            Error::Conflict(_) => Category::Conflict,
            Error::Database(e) => e.category(),
            Error::Git(e) => e.category(),
            Error::Discovery(e) => e.category(),
            Error::Skill(e) => e.category(),
            Error::Cli(e) => e.category(),
            Error::Docs(e) => e.category(),
            Error::Io(_) | Error::Storage(_) => Category::Storage,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories() {
        let busy = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
            None,
        );
        let table = [
            (Error::Other("x".into()), Category::Failure),
            (Error::Usage("x".into()), Category::Usage),
            (Error::NotFound("x".into()), Category::NotFound),
            (Error::Refused("x".into()), Category::Refused),
            (Error::Invalid("x".into()), Category::Invalid),
            (Error::Conflict("x".into()), Category::Conflict),
            (
                Error::from(rusqlite::Error::InvalidQuery),
                Category::Storage,
            ),
            (Error::from(busy), Category::Busy),
            (Error::Io(std::io::Error::other("x")), Category::Storage),
            (Error::Storage("x".into()), Category::Storage),
            (
                Error::caused(Category::Failure, "ctx", std::io::Error::other("x")),
                Category::Failure,
            ),
            (
                Error::caused(Category::Storage, "ctx", std::io::Error::other("x")),
                Category::Storage,
            ),
            (
                Error::caused(Category::Usage, "ctx", std::io::Error::other("x")),
                Category::Usage,
            ),
            (
                Error::Database(belay_sqlite::Error::SchemaTooNew {
                    found: 9,
                    supported: 1,
                }),
                Category::Storage,
            ),
        ];
        for (e, c) in table {
            assert_eq!(e.category(), c, "{e}");
        }
    }

    #[test]
    fn detail_carries_the_cause() {
        assert_eq!(
            Error::Io(std::io::Error::other("disk full")).detail(),
            "I/O error: disk full"
        );
        let db = Error::from(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
            Some("malformed".into()),
        ));
        assert!(
            db.detail().starts_with("database error: "),
            "{}",
            db.detail()
        );
        assert!(db.detail().contains("malformed"), "{}", db.detail());
        let caused = Error::caused(
            Category::Failure,
            "context msg",
            std::io::Error::other("root cause"),
        );
        assert_eq!(caused.detail(), "context msg: root cause");
    }
}
