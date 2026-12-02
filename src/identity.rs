//! Test support: a `belay_core::Caller` without resolving one from a process.

use belay_core::{Caller, Role, RoleReason};

/// A caller with the given role, author and session, for tests that call the
/// library directly. Production code takes the `Caller` belay resolved.
#[must_use]
pub fn caller(role: Role, author: &str, session: Option<&str>) -> Caller {
    Caller {
        role,
        role_label: role.label(&crate::TOOL),
        role_reason: RoleReason::Flag,
        author: author.to_owned(),
        session: session.map(str::to_owned),
        session_explicit: session.is_some(),
    }
}
