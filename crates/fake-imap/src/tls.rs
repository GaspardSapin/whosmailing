//! The test CA and the server certificate, generated at every start (no key is ever committed or exported).

use std::io;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose, SanType,
};
use rustls::ServerConfig;
use rustls::crypto::aws_lc_rs;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio_rustls::TlsAcceptor;

/// The ALPN protocol of the HTTPS listener.
const HTTP_ALPN: &[u8] = b"http/1.1";
/// Common name of the test CA.
const CA_COMMON_NAME: &str = "WhosMailing fake Gmail test CA";
/// Common name of the server certificate.
const LEAF_COMMON_NAME: &str = "WhosMailing fake Gmail";
/// DNS name in the SAN list next to `127.0.0.1`.
const LEAF_DNS_NAME: &str = "localhost";

/// What `start` needs from TLS: one acceptor per listener and the public CA certificate.
pub(crate) struct TlsMaterial {
    /// Acceptor of the IMAP listener (no ALPN).
    pub imap: TlsAcceptor,
    /// Acceptor of the OAuth HTTPS listener (ALPN `http/1.1`).
    pub https: TlsAcceptor,
    /// The CA certificate, PEM (public data).
    pub ca_pem: String,
}

fn tls_error(what: &str, err: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("{what}: {err}"))
}

/// Creates a fresh CA and a server certificate (SAN `127.0.0.1` and `localhost`) signed by it.
///
/// Errors: `io::Error` when key generation, signing or the rustls configuration fails.
pub(crate) fn generate() -> io::Result<TlsMaterial> {
    let mut ca_params = CertificateParams::default();
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    ca_params
        .distinguished_name
        .push(DnType::CommonName, CA_COMMON_NAME);
    let ca_key = KeyPair::generate().map_err(|e| tls_error("CA key", e))?;
    let ca = CertifiedIssuer::self_signed(ca_params, ca_key).map_err(|e| tls_error("CA", e))?;

    let mut leaf_params =
        CertificateParams::new(vec![LEAF_DNS_NAME.to_owned()]).map_err(|e| tls_error("SAN", e))?;
    leaf_params
        .subject_alt_names
        .push(SanType::IpAddress(IpAddr::V4(Ipv4Addr::LOCALHOST)));
    leaf_params
        .distinguished_name
        .push(DnType::CommonName, LEAF_COMMON_NAME);
    leaf_params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    leaf_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let leaf_key = KeyPair::generate().map_err(|e| tls_error("server key", e))?;
    let leaf = leaf_params
        .signed_by(&leaf_key, &ca)
        .map_err(|e| tls_error("server certificate", e))?;

    let chain = vec![leaf.der().clone()];
    let imap = acceptor(&chain, &leaf_key, Vec::new())?;
    let https = acceptor(&chain, &leaf_key, vec![HTTP_ALPN.to_vec()])?;
    Ok(TlsMaterial {
        imap,
        https,
        // rcgen writes CRLF; the repository and the JSON file are LF.
        ca_pem: ca.pem().replace("\r\n", "\n"),
    })
}

fn acceptor(
    chain: &[CertificateDer<'static>],
    key: &KeyPair,
    alpn: Vec<Vec<u8>>,
) -> io::Result<TlsAcceptor> {
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
    let mut config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|e| tls_error("protocol versions", e))?
        .with_no_client_auth()
        .with_single_cert(chain.to_vec(), key_der)
        .map_err(|e| tls_error("server config", e))?;
    config.alpn_protocols = alpn;
    Ok(TlsAcceptor::from(Arc::new(config)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_a_ca_pem_without_key_material() {
        let material = generate().map(|m| m.ca_pem).unwrap_or_default();
        assert!(material.starts_with("-----BEGIN CERTIFICATE-----"));
        assert!(!material.contains("PRIVATE KEY"));
        assert!(!material.contains('\r'));
    }

    #[test]
    fn two_runs_never_share_a_ca() {
        let a = generate().map(|m| m.ca_pem).unwrap_or_default();
        let b = generate().map(|m| m.ca_pem).unwrap_or_default();
        assert!(!a.is_empty());
        assert_ne!(a, b);
    }
}
