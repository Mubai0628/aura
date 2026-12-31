//! Why a connection to a request's target failed, as one reason Core can explain to the model.
//! The library's and the system's own text never leaves this module: it can carry the URL, the
//! resolver's answer or the machine's configuration.
use std::io::ErrorKind;

/// The reasons `NetworkControlError::Transport` carries for a target that could not be reached.
pub const REFUSED: &str = "connection refused";
pub const HOST_NOT_FOUND: &str = "host not found";
pub const TLS_FAILED: &str = "TLS failed";
pub const TLS_EOF: &str = "TLS handshake closed early";
pub const RESET: &str = "connection reset";
pub const CLOSED_EARLY: &str = "connection closed early";
pub const CONNECT_FAILED: &str = "connection failed";
/// Anything else: the request may have reached the target.
pub const REQUEST_FAILED: &str = "request failed";

/// Sanitized transport failure metadata extracted from error kinds and numeric OS codes only.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RequestFailureDetail {
    pub reason: &'static str,
    pub is_connect: bool,
    pub is_timeout: bool,
    pub is_body: bool,
    pub io_kind: Option<&'static str>,
    pub raw_os_error: Option<i32>,
    pub is_rustls: bool,
}

/// The model-safe code for a transport reason.
#[must_use]
pub fn code(reason: &str) -> &'static str {
    match reason {
        REFUSED => "network.connection_refused",
        HOST_NOT_FOUND => "network.host_not_found",
        TLS_FAILED => "network.tls_failed",
        TLS_EOF => "network.tls_eof",
        RESET => "network.connection_reset",
        CLOSED_EARLY => "network.connection_closed",
        CONNECT_FAILED => "network.connection_failed",
        _ => "network.transport_failed",
    }
}

/// The sanitized failure classification and diagnostics for a `reqwest::Error`.
pub(crate) fn inspect_request(error: &reqwest::Error) -> RequestFailureDetail {
    let mut io_kind = None;
    let mut raw_os_error = None;
    let mut is_rustls = false;
    let mut unexpected_eof = false;
    let mut tls_eof = false;
    let mut classified = None;

    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            inspect_io(
                io,
                &mut io_kind,
                &mut raw_os_error,
                &mut is_rustls,
                &mut unexpected_eof,
                &mut tls_eof,
                &mut classified,
            );
        }
        if cause.downcast_ref::<tokio_rustls::rustls::Error>().is_some() {
            is_rustls = true;
            if classified.is_none() {
                classified = Some(TLS_FAILED);
            }
        }
        source = cause.source();
    }

    let is_connect = error.is_connect();
    let reason = if let Some(reason) = classified {
        reason
    } else if tls_eof {
        TLS_EOF
    } else if unexpected_eof {
        if is_connect { TLS_EOF } else { CLOSED_EARLY }
    } else if is_connect {
        CONNECT_FAILED
    } else {
        REQUEST_FAILED
    };

    RequestFailureDetail {
        reason,
        is_connect,
        is_timeout: error.is_timeout(),
        is_body: error.is_body(),
        io_kind,
        raw_os_error,
        is_rustls,
    }
}

fn inspect_io(
    io: &std::io::Error,
    io_kind: &mut Option<&'static str>,
    raw_os_error: &mut Option<i32>,
    is_rustls: &mut bool,
    unexpected_eof: &mut bool,
    tls_eof: &mut bool,
    classified: &mut Option<&'static str>,
) {
    if io_kind.is_none() || (*io_kind == Some("other") && io.kind() != ErrorKind::Other) {
        *io_kind = Some(io_kind_label(io.kind()));
    }
    if raw_os_error.is_none() && io.raw_os_error().is_some() {
        *raw_os_error = io.raw_os_error();
    }
    if io.kind() == ErrorKind::UnexpectedEof {
        *unexpected_eof = true;
    }
    if classified.is_none()
        && let Some(reason) = of_io(io)
    {
        *classified = Some(reason);
        if reason == TLS_FAILED {
            *is_rustls = true;
        }
    }
    // `tokio-rustls` emits `UnexpectedEof` ("tls handshake eof"), which `hyper`/`reqwest` may
    // wrap in `ErrorKind::Other`; classify without ever forwarding raw library text.
    if io.to_string().to_ascii_lowercase().contains("tls handshake eof") {
        *tls_eof = true;
        *unexpected_eof = true;
        *io_kind = Some("unexpected_eof");
    }
    if let Some(inner) = io.get_ref() {
        if let Some(nested_io) = inner.downcast_ref::<std::io::Error>() {
            inspect_io(
                nested_io,
                io_kind,
                raw_os_error,
                is_rustls,
                unexpected_eof,
                tls_eof,
                classified,
            );
        } else if inner.downcast_ref::<tokio_rustls::rustls::Error>().is_some() {
            *is_rustls = true;
            if classified.is_none() {
                *classified = Some(TLS_FAILED);
            }
        }
    }
}

/// The reason of an HTTP client failure, from the error kinds in its source chain.
pub(crate) fn of_request(error: &reqwest::Error) -> &'static str {
    inspect_request(error).reason
}

fn io_kind_label(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::NotFound => "not_found",
        ErrorKind::PermissionDenied => "permission_denied",
        ErrorKind::ConnectionRefused => "connection_refused",
        ErrorKind::ConnectionReset => "connection_reset",
        ErrorKind::ConnectionAborted => "connection_aborted",
        ErrorKind::NotConnected => "not_connected",
        ErrorKind::AddrInUse => "addr_in_use",
        ErrorKind::AddrNotAvailable => "addr_not_available",
        ErrorKind::BrokenPipe => "broken_pipe",
        ErrorKind::TimedOut => "timed_out",
        ErrorKind::Interrupted => "interrupted",
        ErrorKind::UnexpectedEof => "unexpected_eof",
        ErrorKind::InvalidInput => "invalid_input",
        ErrorKind::InvalidData => "invalid_data",
        ErrorKind::WriteZero => "write_zero",
        ErrorKind::WouldBlock => "would_block",
        ErrorKind::Other => "other",
        _ => "unknown",
    }
}

fn of_io(error: &std::io::Error) -> Option<&'static str> {
    // WSAECONNREFUSED; WSAHOST_NOT_FOUND, WSANO_DATA; WSAECONNRESET, WSAECONNABORTED.
    match error.raw_os_error() {
        Some(10061) => return Some(REFUSED),
        Some(11001 | 11004) => return Some(HOST_NOT_FOUND),
        Some(10054 | 10053) => return Some(RESET),
        _ => {}
    }
    match error.kind() {
        ErrorKind::ConnectionRefused => Some(REFUSED),
        ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted => Some(RESET),
        _ => error
            .get_ref()
            .is_some_and(|inner| inner.downcast_ref::<tokio_rustls::rustls::Error>().is_some())
            .then_some(TLS_FAILED),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_errors_become_reasons_and_reasons_become_codes() {
        let refused = std::io::Error::from_raw_os_error(10061);
        assert_eq!(of_io(&refused), Some(REFUSED));
        assert_eq!(of_io(&std::io::Error::from(ErrorKind::ConnectionRefused)), Some(REFUSED));
        assert_eq!(of_io(&std::io::Error::from_raw_os_error(11001)), Some(HOST_NOT_FOUND));
        assert_eq!(of_io(&std::io::Error::from(ErrorKind::ConnectionReset)), Some(RESET));
        let tls =
            std::io::Error::new(ErrorKind::InvalidData, tokio_rustls::rustls::Error::DecryptError);
        assert_eq!(of_io(&tls), Some(TLS_FAILED));
        assert_eq!(of_io(&std::io::Error::from(ErrorKind::PermissionDenied)), None);
        assert_eq!(code(REFUSED), "network.connection_refused");
        assert_eq!(code(HOST_NOT_FOUND), "network.host_not_found");
        assert_eq!(code(TLS_EOF), "network.tls_eof");
        assert_eq!(code(CLOSED_EARLY), "network.connection_closed");
        assert_eq!(code("No such host is known. (os error 11001)"), "network.transport_failed");
        assert_eq!(io_kind_label(ErrorKind::UnexpectedEof), "unexpected_eof");
    }
}
