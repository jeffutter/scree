//! The control socket: how the CLI finds the running `scree web` (ADR 0005).
//!
//! The protocol, the lock and the socket belong to `belay-discovery`: the
//! server listens on `<db>.sock`, holds `<db>.sock.lock` for its lifetime, and
//! answers `status` with a [`ServerStatus`] (`version`, `pid` and the fields of
//! [`Status`], flattened). This module is scree's side of it: what the status
//! says (where the listener is) and how failures map to scree's errors.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;

use belay_discovery::{Bound, Claim, ServerStatus};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// What `scree web status` reports, beside the server's `version` and `pid`:
/// where a running server can be reached.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub port: u16,
    /// Base URL of the web UI, as a browser on this machine can open it.
    pub url: String,
}

impl belay_discovery::StatusText for Status {
    fn text(&self) -> String {
        self.url.clone()
    }
}

impl Status {
    /// The status of a server bound to `addr` (the real address, after a
    /// port-0 bind). A wildcard address cannot be browsed to, so it is
    /// reported as the loopback address of the same family.
    pub(crate) fn of(addr: SocketAddr) -> Status {
        let mut reach = addr;
        if addr.ip().is_unspecified() {
            reach.set_ip(match addr {
                SocketAddr::V4(_) => Ipv4Addr::LOCALHOST.into(),
                SocketAddr::V6(_) => Ipv6Addr::LOCALHOST.into(),
            });
        }
        Status {
            port: addr.port(),
            url: format!("http://{reach}"),
        }
    }
}

/// Take the right to serve the database at `db`, or fail naming the server
/// that already holds it (exit 1). Other failures are storage errors.
pub(crate) fn acquire(db: &Path) -> Result<Claim> {
    Claim::acquire(db).map_err(|e| match e {
        belay_discovery::Error::AlreadyServing { db, holder } => {
            // Failure: reads the db path and holder url from AlreadyServing's
            // fields (belay's own text omits the url); nothing repeats a source.
            let at = holder
                .and_then(|h| h.app.get("url").and_then(|u| u.as_str().map(str::to_owned)))
                .map(|url| format!(" at {url}"))
                .unwrap_or_default();
            Error::Other(format!(
                "a scree web server{at} is already serving {}",
                db.display()
            ))
        }
        other => other.into(),
    })
}

/// Bind the socket and start answering `status` with `status` on the runtime
/// that is running. The returned [`Bound`] must be kept until the server's own
/// listeners have stopped; dropping it removes the socket.
pub(crate) fn serve(claim: Claim, status: Status) -> Result<Bound> {
    let bound = claim.bind()?;
    let answerer = bound.answerer(&ServerStatus::current(env!("CARGO_PKG_VERSION"), status))?;
    tokio::spawn(answerer.run());
    Ok(bound)
}

/// Ask the server for the database at `db` where it is. `None` means no server
/// is running; a server that cannot be asked or answers badly is an error.
/// Touches neither the database nor the lock.
pub fn query(db: &Path) -> Result<Option<ServerStatus<Status>>> {
    Ok(belay_discovery::query(db)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use belay_core::Categorize;

    fn status() -> Status {
        Status::of("127.0.0.1:1".parse().unwrap())
    }

    #[test]
    fn status_names_an_address_a_local_browser_can_open() {
        for (bound, url) in [
            ("127.0.0.1:80", "http://127.0.0.1:80"),
            ("0.0.0.0:80", "http://127.0.0.1:80"),
            ("[::]:80", "http://[::1]:80"),
            ("[::1]:80", "http://[::1]:80"),
            ("192.0.2.1:80", "http://192.0.2.1:80"),
        ] {
            let s = Status::of(bound.parse().unwrap());
            assert_eq!((s.port, s.url.as_str()), (80, url), "{bound}");
        }
    }

    #[test]
    fn the_wire_shape_is_version_pid_port_url() {
        let json = serde_json::to_string(&ServerStatus::current("1.2.3", status())).unwrap();
        assert_eq!(
            json,
            format!(
                "{{\"version\":\"1.2.3\",\"pid\":{},\"port\":1,\"url\":\"http://127.0.0.1:1\"}}",
                std::process::id()
            )
        );
    }

    /// The one test that binds and answers through scree's own `serve`: it
    /// proves the `Status` fields round-trip inside belay's `ServerStatus`.
    #[tokio::test]
    async fn a_server_started_by_serve_answers_our_status() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("s.db");
        let _bound = serve(acquire(&db).unwrap(), status()).unwrap();
        let reply = tokio::task::spawn_blocking(move || query(&db))
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(reply.app, status());
        assert_eq!(reply.pid, Some(std::process::id()));
        assert_eq!(reply.version.as_deref(), Some(env!("CARGO_PKG_VERSION")));
    }

    #[tokio::test]
    async fn a_second_claim_is_refused_until_the_first_drops() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("s.db");
        let first = serve(acquire(&db).unwrap(), status()).unwrap();
        let Err(e) = tokio::task::spawn_blocking({
            let db = db.clone();
            move || acquire(&db)
        })
        .await
        .unwrap() else {
            panic!("second claim succeeded");
        };
        assert_eq!(e.category().exit(), 1);
        assert!(
            e.to_string()
                .contains("at http://127.0.0.1:1 is already serving"),
            "{e}"
        );
        drop(first);
        acquire(&db).unwrap();
    }
}
