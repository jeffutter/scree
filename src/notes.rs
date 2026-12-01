//! What the criteria, check, dependency and comment commands do, apart from
//! the command line: typed input in, typed output out. Nothing here parses
//! arguments, prints, exits or reads the environment; text (criterion text,
//! evidence, comment body) arrives already resolved as a `String`, and the
//! caller owns standard input. The edits themselves, including the refusal of
//! a dependency cycle or a self edge, live in `ticket`.

use rusqlite::Connection;

use crate::error::Result;
use crate::identity::Identity;
use crate::model::TicketDetail;
use crate::ticket;

/// `id` becomes blocked by `blocker`. Refused for a self edge, another
/// Project or a cycle.
pub fn dep_add(
    conn: &mut Connection,
    who: &Identity,
    id: &str,
    blocker: &str,
) -> Result<TicketDetail> {
    ticket::dep_add(conn, id, blocker, who)
}

pub fn dep_rm(
    conn: &mut Connection,
    who: &Identity,
    id: &str,
    blocker: &str,
) -> Result<TicketDetail> {
    ticket::dep_rm(conn, id, blocker, who)
}

pub fn criteria_add(
    conn: &mut Connection,
    who: &Identity,
    id: &str,
    text: &str,
) -> Result<TicketDetail> {
    ticket::criteria_add(conn, id, text, who)
}

/// `target` is `<ticket>#<n>`.
pub fn criteria_rm(conn: &mut Connection, who: &Identity, target: &str) -> Result<TicketDetail> {
    ticket::criteria_rm(conn, target, who)
}

pub fn check(
    conn: &mut Connection,
    who: &Identity,
    target: &str,
    evidence: Option<&str>,
) -> Result<TicketDetail> {
    ticket::check(conn, target, evidence, who)
}

pub fn uncheck(conn: &mut Connection, who: &Identity, target: &str) -> Result<TicketDetail> {
    ticket::uncheck(conn, target, who)
}

pub fn comment_add(
    conn: &mut Connection,
    who: &Identity,
    id: &str,
    body: &str,
) -> Result<TicketDetail> {
    ticket::comment_add(conn, id, body, who)
}

pub fn comment_rm(
    conn: &mut Connection,
    who: &Identity,
    id: &str,
    comment_id: i64,
) -> Result<TicketDetail> {
    ticket::comment_rm(conn, id, comment_id, who)
}

pub fn comment_edit(
    conn: &mut Connection,
    who: &Identity,
    id: &str,
    comment_id: i64,
    body: &str,
) -> Result<TicketDetail> {
    ticket::comment_edit(conn, id, comment_id, body, who, None)
}
