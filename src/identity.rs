//! Who is calling: role, author and session, resolved once per run.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Agent,
    Human,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Agent => "agent",
            Role::Human => "human",
        }
    }
}

/// The process facts identity and output decisions depend on, injected so
/// tests need no real environment or terminal. belay builds the real one.
pub use belay_core::Env;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub role: Role,
    pub author: String,
    pub session: Option<String>,
}

impl From<&belay_core::Caller> for Identity {
    /// belay resolves the caller once (flag, variable, marker, terminal); this
    /// is that answer in scree's own types.
    fn from(c: &belay_core::Caller) -> Self {
        Identity {
            role: match c.role {
                belay_core::Role::Agent => Role::Agent,
                belay_core::Role::Human => Role::Human,
            },
            author: c.author.clone(),
            session: c.session.clone(),
        }
    }
}
