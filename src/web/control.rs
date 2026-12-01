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

/// The reply of `scree web status`: [`Status`] with the server's version and pid.
#[derive(Clone, Debug, Serialize)]
#[serde(transparent)]
pub struct Reply(pub ServerStatus<Status>);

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
pub fn query(db: &Path) -> Result<Option<Reply>> {
    Ok(belay_discovery::query(db)?.map(Reply))
}

#[cfg(test)]
mod tests {
    use super::*;
    use belay_core::Categorize;
    use std::io::{Read, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;

    fn status() -> Status {
        Status::of("127.0.0.1:1".parse().unwrap())
    }

    fn socket_path(db: &Path) -> PathBuf {
        let mut s = db.as_os_str().to_owned();
        s.push(".sock");
        s.into()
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

    #[tokio::test]
    async fn no_socket_and_a_stale_socket_mean_no_server() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("s.db");
        assert!(query(&db).unwrap().is_none());
        drop(UnixListener::bind(socket_path(&db)).unwrap());
        assert!(socket_path(&db).exists());
        assert!(query(&db).unwrap().is_none());
        // A new server replaces it, and removes its own on the way out.
        let bound = serve(acquire(&db).unwrap(), status()).unwrap();
        let reply = tokio::task::spawn_blocking({
            let db = db.clone();
            move || query(&db)
        })
        .await
        .unwrap()
        .unwrap()
        .unwrap();
        let reply = reply.0;
        assert_eq!(reply.app, status());
        assert_eq!(reply.pid, Some(std::process::id()));
        assert_eq!(reply.version.as_deref(), Some(env!("CARGO_PKG_VERSION")));
        let mode = std::fs::metadata(socket_path(&db))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        drop(bound);
        assert!(!socket_path(&db).exists());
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

    #[test]
    fn a_regular_file_at_the_socket_path_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("s.db");
        std::fs::write(socket_path(&db), "keep").unwrap();
        let claim = acquire(&db).unwrap();
        let Err(e) = claim.bind() else {
            panic!("bound over a regular file");
        };
        assert_eq!(e.category().exit(), 8);
        assert_eq!(std::fs::read_to_string(socket_path(&db)).unwrap(), "keep");
        // A client takes it for no server (connect to a regular file is refused).
        assert!(query(&db).unwrap().is_none());
    }

    #[test]
    fn a_path_too_long_for_a_socket_is_a_storage_error_for_the_server() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("x".repeat(200)).join("s.db");
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        let claim = acquire(&db).unwrap();
        let Err(e) = claim.bind() else {
            panic!("bound a path longer than sun_path");
        };
        assert_eq!(e.category().exit(), 8);
        // Asking about such a database finds no server.
        assert!(query(&db).unwrap().is_none());
    }

    #[tokio::test]
    async fn an_unknown_request_is_answered_with_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("s.db");
        let _bound = serve(acquire(&db).unwrap(), status()).unwrap();
        let path = socket_path(&db);
        let r = tokio::task::spawn_blocking(move || {
            let mut s = UnixStream::connect(path).unwrap();
            s.write_all(b"nonsense\n").unwrap();
            let mut r = String::new();
            s.read_to_string(&mut r).unwrap();
            r
        })
        .await
        .unwrap();
        assert_eq!(r, "{\"error\":\"unknown request\"}\n");
    }
}
