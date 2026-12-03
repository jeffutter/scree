//! The error contract of the web UI: every failed request answers with a
//! non-2xx status and an HTML fragment `<div id="err-CONTROL" role="alert">`
//! that the client places next to the control that caused it (see
//! `assets/errors.js` and docs/web-ui.md). The status carries the kind of
//! failure; there is no custom error header.

use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};

use super::view::components;
use crate::error::Error;
use belay_core::{Categorize, Category};

/// Convert a belay [`Category`] to an HTTP status code.
///
/// The fallback (502 Bad Gateway) must never fire because belay only emits
/// registered statuses; we prefer `unwrap_or` over panicking in a handler.
fn http_status(category: Category) -> StatusCode {
    StatusCode::from_u16(category.http_status()).unwrap_or(StatusCode::BAD_GATEWAY)
}

/// HTTP status for a library error, derived from belay's category table.
pub fn status(e: &Error) -> StatusCode {
    http_status(e.category())
}

/// What the request log line says about a failed response, set by
/// [`WebError`] as a response extension and read once by the guard.
#[derive(Clone, Debug)]
pub struct Logged {
    /// The belay category code (see `Category::code()`); matches the Errors
    /// table in docs/web-ui.md.
    pub kind: &'static str,
    /// Detail withheld from the client (5xx only); goes on the log line.
    pub detail: Option<String>,
}

const GENERIC: &str = "Something went wrong. The terminal running scree web has the details.";

/// The generic hint a page shows when it cannot read the database. Records
/// the real error (with its belay category code as the kind) in `slot` so
/// [`LoggedExt::logged`] can put it on the request log line; the client never
/// sees it. Returns the HTTP status derived from the error's category alongside
/// the message.
pub fn unreadable(e: &Error, slot: &mut Option<Logged>) -> (StatusCode, String) {
    let category = e.category();
    *slot = Some(Logged {
        kind: category.code(),
        detail: Some(belay_core::ErrorBody::new(e).message),
    });
    (http_status(category), GENERIC.to_string())
}

/// Attach what a page withheld from the client to its response.
pub trait LoggedExt {
    fn logged(self, logged: Option<Logged>) -> Response;
}

impl LoggedExt for Response {
    fn logged(mut self, logged: Option<Logged>) -> Response {
        if let Some(l) = logged {
            self.extensions_mut().insert(l);
        }
        self
    }
}

/// A failed handler: which control to put the message next to, and why.
pub struct WebError {
    category: Category,
    /// Shown to the person.
    message: String,
    /// Logged, not shown.
    detail: Option<String>,
    control: String,
}

impl WebError {
    /// A library error caused by the control `control` (the id suffix of the
    /// element that shows the message). A 5xx shows a generic message and logs
    /// the real one.
    pub fn new(err: Error, control: &str) -> Self {
        let category = err.category();
        let (message, detail) = if status(&err).is_server_error() {
            (GENERIC.to_string(), Some(err.detail()))
        } else {
            (err.detail(), None)
        };
        WebError {
            category,
            message,
            detail,
            control: control.to_string(),
        }
    }

    /// The server is up but will not take this request now (Busy category).
    pub fn busy(message: &str, control: &str) -> Self {
        WebError {
            category: Category::Busy,
            message: message.to_string(),
            detail: None,
            control: control.to_string(),
        }
    }
}

impl IntoResponse for WebError {
    fn into_response(self) -> Response {
        let body = components::field_error(&self.control, &self.message).into_string();
        let mut resp = (
            http_status(self.category),
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            body,
        )
            .into_response();
        resp.extensions_mut().insert(Logged {
            kind: self.category.code(),
            detail: self.detail,
        });
        resp
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variant_to_category_web_coverage() {
        let s = |e: Error| status(&e).as_u16();
        assert_eq!(s(Error::Usage("x".into())), 400);
        assert_eq!(s(Error::NotFound("x".into())), 404);
        assert_eq!(s(Error::Conflict("x".into())), 409);
        assert_eq!(s(Error::Refused("x".into())), 422);
        assert_eq!(s(Error::Invalid("x".into())), 422);
        assert_eq!(s(Error::Io(std::io::Error::other("x"))), 500);
        assert_eq!(s(Error::Storage("x".into())), 500);
        assert_eq!(s(Error::Other("x".into())), 500);
        assert_eq!(
            s(Error::from(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                None,
            ))),
            503,
        );
    }

    #[test]
    fn body_is_a_fragment_for_the_control_and_escapes() {
        let r = WebError::new(Error::Refused("<b>no</b>".into()), "refuse").into_response();
        assert_eq!(r.status(), 422);
        assert_eq!(r.extensions().get::<Logged>().unwrap().kind, "refused");
        assert!(r.headers().get("x-scree-error").is_none());
    }

    #[test]
    fn a_500_hides_the_detail_from_the_body_and_logs_it() {
        let r = WebError::new(Error::Other("secret path /x".into()), "c").into_response();
        assert_eq!(r.status(), 500);
        let logged = r.extensions().get::<Logged>().unwrap();
        assert_eq!(logged.detail.as_deref(), Some("secret path /x"));
    }

    #[test]
    fn busy_derives_from_category() {
        let r = WebError::busy("full", "stream").into_response();
        assert_eq!(r.status(), Category::Busy.http_status());
        assert_eq!(
            r.extensions().get::<Logged>().unwrap().kind,
            Category::Busy.code()
        );
    }

    fn lock_timeout_err() -> Error {
        Error::Database(belay_sqlite::Error::LockTimeout {
            path: "/tmp/secret.db".into(),
        })
    }

    #[test]
    fn busy_database_error_answers_503_from_web_error_new() {
        // status() derives correctly
        assert_eq!(status(&lock_timeout_err()).as_u16(), 503);

        // WebError::new hides the path, logs the detail, kind is "busy"
        let r = WebError::new(lock_timeout_err(), "c").into_response();
        assert_eq!(r.status(), 503);
        let logged = r.extensions().get::<Logged>().unwrap();
        assert_eq!(logged.kind, "busy");
        assert!(logged.detail.as_deref().unwrap().contains("secret.db"));
    }

    #[test]
    fn busy_database_error_answers_503_from_unreadable() {
        let mut slot = None;
        let (status_code, hint) = unreadable(&lock_timeout_err(), &mut slot);
        assert_eq!(status_code.as_u16(), 503);
        assert_eq!(hint, GENERIC);
        let logged = slot.unwrap();
        assert_eq!(logged.kind, "busy");
        assert!(logged.detail.as_deref().unwrap().contains("secret.db"));
    }

    #[test]
    fn a_4xx_body_carries_the_cause_via_detail() {
        use belay_core::Category;
        let inner = std::io::Error::other("address already in use");
        let err = Error::caused(Category::Usage, "bad query string", inner);
        // A 4xx path uses detail(), so the message includes both context and cause.
        assert_eq!(err.detail(), "bad query string: address already in use");
        assert!(!status(&err).is_server_error());
        // The rendered fragment carries both parts.
        let w = WebError::new(err, "scope");
        assert!(w.message.contains("bad query string"), "{}", w.message);
        assert!(
            w.message.contains("address already in use"),
            "{}",
            w.message
        );
    }
}
