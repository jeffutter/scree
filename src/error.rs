use belay_core::{Categorize, Category};

/// Every failure Scree reports. `Categorize` maps each variant to a belay
/// category, which fixes the error code and the exit status. A variant's own
/// text must not repeat its source: belay appends the cause chain.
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
    #[error("database error")]
    Db(#[from] rusqlite::Error),
    #[error("I/O error")]
    Io(#[from] std::io::Error),
    /// Finding, opening, upgrading or writing the database (belay-sqlite).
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
    /// The database or its directory cannot be found or used.
    #[error("{0}")]
    Storage(String),
    #[error("{0}")]
    Other(String),
    /// A long text argument could not be read from the command line, a file
    /// or stdin. `field` names the argument; belay's text types give the cause.
    #[error("{field}")]
    Text {
        field: &'static str,
        source: belay_cli::TextError,
    },
}

/// Names the argument a [`belay_cli::TextError`] came from.
pub trait TextField<T> {
    fn field(self, field: &'static str) -> Result<T>;
}

impl<T> TextField<T> for std::result::Result<T, belay_cli::TextError> {
    fn field(self, field: &'static str) -> Result<T> {
        self.map_err(|source| Error::Text { field, source })
    }
}

impl Error {
    /// The message with its cause chain ("I/O error: disk full"), for places
    /// that do not render through belay's `ErrorBody` (the TUI status line,
    /// the web log). `Display` alone omits the cause of `Db` and `Io`.
    pub fn detail(&self) -> String {
        belay_core::ErrorBody::new(self).message
    }
}

pub type Result<T> = std::result::Result<T, Error>;

impl Categorize for Error {
    fn category(&self) -> Category {
        match self {
            Error::Other(_) => Category::Failure,
            // Bytes that are not UTF-8 have always been the caller's bad input
            // (a usage error); belay would call them invalid.
            Error::Text {
                source: belay_cli::TextError::NotUtf8,
                ..
            } => Category::Usage,
            Error::Text { source, .. } => source.category(),
            Error::Usage(_) => Category::Usage,
            Error::NotFound(_) => Category::NotFound,
            Error::Refused(_) => Category::Refused,
            Error::Invalid(_) => Category::Invalid,
            Error::Conflict(_) => Category::Conflict,
            Error::Db(e) => match e.sqlite_error_code() {
                Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => {
                    Category::Busy
                }
                _ => Category::Storage,
            },
            Error::Database(e) => e.category(),
            Error::Git(e) => e.category(),
            Error::Discovery(e) => e.category(),
            Error::Skill(e) => e.category(),
            Error::Io(_) | Error::Storage(_) => Category::Storage,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use belay_core::ErrorBody;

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
            (Error::Db(rusqlite::Error::InvalidQuery), Category::Storage),
            (Error::Db(busy), Category::Busy),
            (Error::Io(std::io::Error::other("x")), Category::Storage),
            (Error::Storage("x".into()), Category::Storage),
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
    fn body_carries_the_cause_once() {
        let b = ErrorBody::new(&Error::Io(std::io::Error::other("disk full")));
        assert_eq!(b.code, "storage");
        assert_eq!(b.message, "I/O error: disk full");
    }

    #[test]
    fn detail_carries_the_cause() {
        assert_eq!(
            Error::Io(std::io::Error::other("disk full")).detail(),
            "I/O error: disk full"
        );
        let db = Error::Db(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
            Some("malformed".into()),
        ));
        assert!(
            db.detail().starts_with("database error: "),
            "{}",
            db.detail()
        );
        assert!(db.detail().contains("malformed"), "{}", db.detail());
    }
}
