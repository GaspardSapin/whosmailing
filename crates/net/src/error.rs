//! Classification of connect and handshake failures. No text from the peer is ever kept.

use std::error::Error;
use std::io;

use rustls::pki_types::ServerName;
use rustls::{CertificateError, Error as RustlsError};

/// How many links of an error chain are inspected (a bound against pathological or cyclic chains).
const MAX_CHAIN_DEPTH: usize = 16;

/// Display text of the resolver failure that `hyper-util` wraps around a failed DNS lookup. Only used to tell
/// DNS from other connect failures; when the text changes the failure is reported as a plain connect error.
const DNS_ERROR_TEXT: &str = "dns error";

/// Why a TLS handshake or a certificate check failed (a fixed classification, never peer text).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TlsKind {
    /// The certificate chain does not end in a trusted root (a self-signed certificate, or a signature that
    /// does not verify against the anchor it names).
    UnknownIssuer,
    /// The certificate does not match the requested server name.
    BadName,
    /// The certificate is expired or not yet valid.
    Expired,
    /// A TLS protocol violation or a version or cipher mismatch.
    Protocol,
    /// Any other TLS failure.
    Other,
}

impl TlsKind {
    /// Classifies a rustls error.
    ///
    /// Input: the error. Output: its fixed class. Never fails; an unknown variant is [`TlsKind::Other`].
    pub fn from_rustls(err: &RustlsError) -> TlsKind {
        match err {
            RustlsError::InvalidCertificate(cert) => match cert {
                // A signature that does not verify against the trust anchor whose name matches the issuer is
                // what a verifier reports when an untrusted CA reuses a trusted subject name (every test CA
                // of `rcgen` shares one): the chain still does not end in a trusted root.
                CertificateError::UnknownIssuer | CertificateError::BadSignature => {
                    TlsKind::UnknownIssuer
                }
                CertificateError::NotValidForName
                | CertificateError::NotValidForNameContext { .. } => TlsKind::BadName,
                CertificateError::Expired
                | CertificateError::ExpiredContext { .. }
                | CertificateError::NotValidYet
                | CertificateError::NotValidYetContext { .. } => TlsKind::Expired,
                _ => TlsKind::Other,
            },
            RustlsError::InappropriateMessage { .. }
            | RustlsError::InappropriateHandshakeMessage { .. }
            | RustlsError::InvalidMessage(_)
            | RustlsError::PeerIncompatible(_)
            | RustlsError::PeerMisbehaved(_)
            | RustlsError::AlertReceived(_)
            | RustlsError::NoCertificatesPresented => TlsKind::Protocol,
            _ => TlsKind::Other,
        }
    }
}

/// A network failure, without any text coming from the peer.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum NetError {
    /// The host name could not be resolved.
    #[error("DNS resolution failed")]
    Dns,
    /// The TCP connection failed.
    #[error("connection failed")]
    Connect,
    /// An operation exceeded its time budget.
    #[error("network operation timed out")]
    Timeout,
    /// The TLS handshake or certificate validation failed.
    #[error("TLS failure: {0:?}")]
    Tls(TlsKind),
    /// The peer closed the connection.
    #[error("connection closed by the peer")]
    Closed,
    /// The host is neither a DNS name nor an IP literal.
    #[error("invalid server name")]
    InvalidName,
}

impl NetError {
    /// Classifies an error chain (an `io::Error` from a socket or from `tokio-rustls`, or a wrapper such as a
    /// `reqwest` error) into a fixed [`NetError`]. The text of the chain is never kept.
    ///
    /// The chain is walked (bounded) looking for a `rustls::Error`, also inside the payload of an `io::Error`
    /// (whose own `source()` skips it). Without one, the first `io::Error` decides by its kind: timeout,
    /// closed or reset connection, anything else a connect failure. A link whose text is the resolver's
    /// `dns error` gives [`NetError::Dns`].
    ///
    /// Input: any error. Output: the classification. Never fails.
    pub fn from_error(err: &(dyn Error + 'static)) -> NetError {
        let mut io_kind: Option<io::ErrorKind> = None;
        let mut dns = false;
        if let Some(found) = scan(err, &mut io_kind, &mut dns, 0) {
            return found;
        }
        if dns {
            return NetError::Dns;
        }
        match io_kind {
            Some(io::ErrorKind::TimedOut) => NetError::Timeout,
            Some(
                io::ErrorKind::UnexpectedEof
                | io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::BrokenPipe,
            ) => NetError::Closed,
            _ => NetError::Connect,
        }
    }

    /// Classifies an `io::Error`. Same rules as [`NetError::from_error`].
    pub fn from_io(err: &io::Error) -> NetError {
        NetError::from_error(err)
    }
}

/// Walks one error and its sources; returns a TLS classification as soon as one is found.
fn scan(
    err: &(dyn Error + 'static),
    io_kind: &mut Option<io::ErrorKind>,
    dns: &mut bool,
    depth: usize,
) -> Option<NetError> {
    let mut current: Option<&(dyn Error + 'static)> = Some(err);
    let mut level = depth;
    while let Some(link) = current {
        if level > MAX_CHAIN_DEPTH {
            return None;
        }
        if let Some(tls) = link.downcast_ref::<RustlsError>() {
            return Some(NetError::Tls(TlsKind::from_rustls(tls)));
        }
        if let Some(io_err) = link.downcast_ref::<io::Error>() {
            if io_kind.is_none() {
                *io_kind = Some(io_err.kind());
            }
            // `io::Error::source` skips the payload it wraps: look inside it explicitly.
            if let Some(inner) = io_err.get_ref()
                && let Some(found) = scan(inner, io_kind, dns, level + 1)
            {
                return Some(found);
            }
        }
        if link.to_string() == DNS_ERROR_TEXT {
            *dns = true;
        }
        current = link.source();
        level += 1;
    }
    None
}

/// Turns a host string into the rustls `ServerName` used for certificate name checking.
///
/// Input: a DNS name or an IP literal. Output: the owned server name. Errors: [`NetError::InvalidName`] when the
/// text is neither (empty, with a space, too long...).
pub fn server_name(host: &str) -> Result<ServerName<'static>, NetError> {
    ServerName::try_from(host.to_owned()).map_err(|_| NetError::InvalidName)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::{AlertDescription, PeerIncompatible};

    #[test]
    fn server_name_accepts_dns_names_and_ip_literals() {
        assert!(server_name("imap.gmail.com").is_ok());
        assert!(server_name("127.0.0.1").is_ok());
    }

    #[test]
    fn server_name_rejects_garbage() {
        assert!(matches!(server_name(""), Err(NetError::InvalidName)));
        assert!(matches!(server_name("a b"), Err(NetError::InvalidName)));
        assert!(matches!(
            server_name(&"a".repeat(300)),
            Err(NetError::InvalidName)
        ));
    }

    #[test]
    fn rustls_errors_are_classified() {
        let cert = |c| RustlsError::InvalidCertificate(c);
        assert_eq!(
            TlsKind::from_rustls(&cert(CertificateError::UnknownIssuer)),
            TlsKind::UnknownIssuer
        );
        assert_eq!(
            TlsKind::from_rustls(&cert(CertificateError::NotValidForName)),
            TlsKind::BadName
        );
        assert_eq!(
            TlsKind::from_rustls(&cert(CertificateError::Expired)),
            TlsKind::Expired
        );
        assert_eq!(
            TlsKind::from_rustls(&cert(CertificateError::NotValidYet)),
            TlsKind::Expired
        );
        assert_eq!(
            TlsKind::from_rustls(&cert(CertificateError::BadSignature)),
            TlsKind::UnknownIssuer
        );
        assert_eq!(
            TlsKind::from_rustls(&cert(CertificateError::Revoked)),
            TlsKind::Other
        );
        assert_eq!(
            TlsKind::from_rustls(&RustlsError::AlertReceived(
                AlertDescription::HandshakeFailure
            )),
            TlsKind::Protocol
        );
        assert_eq!(
            TlsKind::from_rustls(&RustlsError::PeerIncompatible(
                PeerIncompatible::Tls12NotOffered
            )),
            TlsKind::Protocol
        );
        assert_eq!(
            TlsKind::from_rustls(&RustlsError::HandshakeNotComplete),
            TlsKind::Other
        );
    }

    #[test]
    fn a_rustls_error_inside_an_io_error_is_found() {
        let inner = RustlsError::InvalidCertificate(CertificateError::NotValidForName);
        let wrapped = io::Error::new(io::ErrorKind::InvalidData, inner);
        assert!(matches!(
            NetError::from_io(&wrapped),
            NetError::Tls(TlsKind::BadName)
        ));
    }

    #[test]
    fn io_kinds_map_to_net_errors() {
        let of = |kind| NetError::from_io(&io::Error::from(kind));
        assert!(matches!(of(io::ErrorKind::TimedOut), NetError::Timeout));
        assert!(matches!(of(io::ErrorKind::UnexpectedEof), NetError::Closed));
        assert!(matches!(
            of(io::ErrorKind::ConnectionReset),
            NetError::Closed
        ));
        assert!(matches!(
            of(io::ErrorKind::ConnectionRefused),
            NetError::Connect
        ));
        assert!(matches!(
            of(io::ErrorKind::PermissionDenied),
            NetError::Connect
        ));
    }

    #[test]
    fn dns_text_is_recognized_and_peer_text_is_not_kept() {
        let dns = io::Error::other(DNS_ERROR_TEXT);
        assert!(matches!(NetError::from_io(&dns), NetError::Dns));
        let hostile = io::Error::other("SENTINEL_PEER_TEXT");
        let shown = NetError::from_io(&hostile).to_string();
        assert!(!shown.contains("SENTINEL_PEER_TEXT"));
    }
}
