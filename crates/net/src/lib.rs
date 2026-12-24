//! `whosmailing-net`: the network foundation of step 3 (spec `docs/specs/03-auth-imap.md` section 4).
//!
//! It holds the three things `auth`, `imap` and `fake-imap` must share without depending on each other:
//! [`Secret`] (a token that never prints and zeroizes on drop), [`Endpoints`] (the only network destinations of
//! the application) and the single rustls `ClientConfig`, reachable only through [`Endpoints::tls`].
//!
//! Besides those, it classifies connect and handshake failures into fixed [`NetError`] / [`TlsKind`] values
//! (`NetError::from_error` takes any error chain, including the `reqwest` and `tokio-rustls` ones) so that no
//! text of the peer ever reaches an error message.

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

mod endpoints;
mod error;
mod secret;
mod tls;

pub use endpoints::{Endpoint, Endpoints, GMAIL_SCOPE, LOOPBACK_ADDR, loopback_host, loopback_url};
pub use error::{NetError, TlsKind, server_name};
pub use secret::Secret;

/// Re-export of the rustls types that appear in this crate's signatures, so that callers name the same version.
pub use rustls::ClientConfig;

/// The DER certificate type taken by `Endpoints::fake` (test-only API, hence behind the same feature).
#[cfg(feature = "fake-endpoints")]
pub use rustls::pki_types::CertificateDer;

/// Whether this build of `whosmailing-net` was compiled with the test-only feature `fake-endpoints`.
///
/// The CLI refuses its hidden `--fake-gmail` flag unless this is `true`; a release build of the CLI or of the
/// desktop shell never has it (`make check-net`).
pub const FAKE_ENDPOINTS_COMPILED: bool = cfg!(feature = "fake-endpoints");
