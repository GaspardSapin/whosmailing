//! The one rustls `ClientConfig` builder. Reachable from outside only through `Endpoints::tls()`.
//!
//! Provider `aws-lc-rs` passed explicitly (never a process default), roots from `webpki-roots` only (no OS
//! store), TLS 1.2 and 1.3, no client authentication. Certificate chain, server name and expiry are always
//! verified: there is no "accept invalid certificates" path (spec 03, I7).

use std::sync::Arc;

use rustls::crypto::aws_lc_rs;
use rustls::pki_types::CertificateDer;
use rustls::{ClientConfig, RootCertStore};

/// Builds the client configuration, optionally with one extra trust anchor (the fake server's CA, tests only).
///
/// Errors: `rustls::Error` when the provider does not support the default protocol versions (it does not
/// happen with the built-in provider). An extra root that cannot be parsed is not added, so the connection to
/// the fake server then fails with an unknown-issuer error (fail closed, never more trust).
pub(crate) fn build(
    extra_root: Option<CertificateDer<'static>>,
) -> Result<Arc<ClientConfig>, rustls::Error> {
    let mut roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    if let Some(cert) = extra_root {
        let _ = roots.add(cert);
    }
    let config = ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_with_the_builtin_provider() {
        assert!(build(None).is_ok());
    }
}
