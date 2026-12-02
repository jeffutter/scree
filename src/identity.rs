//! Who is calling: role, author and session, resolved once per run.

/// The process facts identity and output decisions depend on, injected so
/// tests need no real environment or terminal. belay builds the real one.
pub use belay_core::Env;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub role: belay_core::Role,
    pub author: String,
    pub session: Option<String>,
}

impl From<&belay_core::Caller> for Identity {
    /// belay resolves the caller once (flag, variable, marker, terminal); this
    /// is that answer in scree's own types.
    fn from(c: &belay_core::Caller) -> Self {
        Identity {
            role: c.role,
            author: c.author.clone(),
            session: c.session.clone(),
        }
    }
}

impl Identity {
    /// The role as stored in the database and shown in output.
    pub fn role_label(&self) -> &'static str {
        self.role.label(&crate::TOOL)
    }
}
