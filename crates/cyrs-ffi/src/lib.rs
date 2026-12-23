//! The C interface (spec 0004 §5): a session that answers JSON requests.
//!
//! ```c
//! CypherSession *session = cypher_session_new();
//! const char *request = "{\"op\": \"check\", \"text\": \"RETURN x\"}";
//! char *response = cypher_request(session, request, strlen(request));
//! // {"proto_version": 2, "op": "check", "diagnostics": [ … ]}
//! cypher_string_free(response);
//! cypher_session_free(session);
//! ```
//!
//! The requests and responses are those of `cyrs-agent`. Errors come in the
//! response too, as `{"op": "error", "message": …}`; that includes a bug that
//! makes this library panic, which never unwinds into C.
//!
//! A session may move between threads but serves one at a time.

use std::ffi::{CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};

use cyrs_agent::Session;

/// A conversation. It keeps its schema until that is changed.
#[derive(Debug, Default)]
pub struct CypherSession(Session);

/// The version of the protocol, which every response repeats.
#[unsafe(no_mangle)]
pub extern "C" fn cypher_proto_version() -> u32 {
    cyrs_agent::PROTO_VERSION
}

/// Starts a session. Free it with `cypher_session_free`.
#[unsafe(no_mangle)]
pub extern "C" fn cypher_session_new() -> *mut CypherSession {
    Box::into_raw(Box::default())
}

/// Ends a session. NULL is allowed.
///
/// # Safety
/// `session` is NULL or from `cypher_session_new`, and not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cypher_session_free(session: *mut CypherSession) {
    if !session.is_null() {
        // SAFETY: the caller gives back what `Box::into_raw` returned.
        drop(unsafe { Box::from_raw(session) });
    }
}

/// Answers a request of `length` bytes of JSON; it needs no NUL at the end.
/// The response is never NULL. Free it with `cypher_string_free`.
///
/// # Safety
/// `session` is NULL or from `cypher_session_new`, and no other thread uses it
/// now. `request` is NULL or points to `length` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cypher_request(
    session: *mut CypherSession,
    request: *const c_char,
    length: usize,
) -> *mut c_char {
    // SAFETY: the caller guarantees both, and that nobody else uses the
    // session.
    let (session, request) = unsafe {
        let request =
            (!request.is_null()).then(|| std::slice::from_raw_parts(request.cast::<u8>(), length));
        (session.as_mut(), request)
    };
    respond(|| {
        let session = session.ok_or("the session is NULL")?;
        let request = request.ok_or("the request is NULL")?;
        let request = std::str::from_utf8(request).map_err(|_| "the request is not UTF-8")?;
        Ok(session.0.respond(request))
    })
    .into_raw()
}

/// Frees a response. NULL is allowed.
///
/// # Safety
/// `string` is NULL or from `cypher_request`, and not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cypher_string_free(string: *mut c_char) {
    if !string.is_null() {
        // SAFETY: the caller gives back what `CString::into_raw` returned.
        drop(unsafe { CString::from_raw(string) });
    }
}

fn respond(answer: impl FnOnce() -> Result<String, &'static str>) -> CString {
    let answer = catch_unwind(AssertUnwindSafe(answer)).unwrap_or(Err("internal error"));
    let response = answer.unwrap_or_else(|message| {
        let version = cyrs_agent::PROTO_VERSION;
        format!(r#"{{"proto_version":{version},"op":"error","message":"{message}"}}"#)
    });
    // JSON escapes control characters, so there is no NUL in it.
    CString::new(response).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::ffi::CStr;
    use std::ptr;

    use super::*;

    fn request(session: *mut CypherSession, request: &[u8]) -> String {
        // SAFETY: the session is NULL or live, and the slice gives its length.
        unsafe {
            let response = cypher_request(session, request.as_ptr().cast(), request.len());
            let text = CStr::from_ptr(response).to_str().unwrap().to_owned();
            cypher_string_free(response);
            text
        }
    }

    #[test]
    fn a_session() {
        let session = cypher_session_new();
        let response = request(session, br#"{"op":"check","text":"RETURN x"}"#);
        assert!(
            response.starts_with(r#"{"proto_version":2,"op":"check""#),
            "{response}"
        );
        assert!(response.contains("E1001"), "{response}");
        let response = request(session, br#"{"op":"format","text":"return '\u0000'"}"#);
        assert!(response.contains(r"RETURN '\u0000'"), "{response}");
        // SAFETY: it is not used again.
        unsafe { cypher_session_free(session) };
    }

    #[test]
    fn mistakes_are_answered() {
        assert!(request(ptr::null_mut(), b"{}").contains("the session is NULL"));
        let session = cypher_session_new();
        assert!(request(session, b"\xff").contains("not UTF-8"));
        assert!(request(session, b"{}").contains(r#""op":"error""#));
        // SAFETY: NULL is allowed everywhere, and the session is live.
        unsafe {
            let response = cypher_request(session, ptr::null(), 3);
            assert!(
                CStr::from_ptr(response)
                    .to_str()
                    .unwrap()
                    .contains("the request is NULL")
            );
            cypher_string_free(response);
            cypher_string_free(ptr::null_mut());
            cypher_session_free(session);
            cypher_session_free(ptr::null_mut());
        }
    }

    #[test]
    fn a_panic_is_answered() {
        let response = respond(|| panic!("on purpose"));
        assert!(response.to_str().unwrap().contains("internal error"));
    }
}
