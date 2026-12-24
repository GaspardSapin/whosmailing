//! Spec 03 invariant I7: TLS validation is always on. A real TLS server on `127.0.0.1` presents bad
//! certificates to the code that production uses (`Endpoints::tls()`), and every one is refused with the right
//! `TlsKind`. The test CA is accepted only as an extra trust anchor of `Endpoints::fake`.
//!
//! Keys and certificates are generated at run time by `rcgen`; nothing secret is stored in the repository.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, IsCa, KeyPair, KeyUsagePurpose,
    date_time_ymd,
};
use rustls::ServerConfig;
use rustls::crypto::aws_lc_rs;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{TlsAcceptor, TlsConnector};
use url::Url;
use whosmailing_net::{Endpoint, Endpoints, NetError, TlsKind, server_name};

/// What the test server sends once the handshake succeeded.
const GREETING: &[u8] = b"hello";
/// The host every test connects to (an IP literal, so the name check is an IP SAN check).
const HOST: &str = "127.0.0.1";

/// Gives every certificate its own subject: rcgen's default subject is identical for all of them, and a verifier
/// that finds an issuer by name would then report a bad signature instead of an unknown issuer.
fn unique_common_name(role: &str) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!(
        "whosmailing test {role} {}",
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// A test CA: its certificate (to trust) and its signing state (to issue leaves).
struct TestCa {
    issuer: CertifiedIssuer<'static, KeyPair>,
}

impl TestCa {
    fn new() -> TestCa {
        let mut params = CertificateParams::new(Vec::<String>::new()).expect("CA parameters");
        params
            .distinguished_name
            .push(DnType::CommonName, unique_common_name("ca"));
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let key = KeyPair::generate().expect("CA key");
        TestCa {
            issuer: CertifiedIssuer::self_signed(params, key).expect("CA certificate"),
        }
    }

    fn der(&self) -> CertificateDer<'static> {
        self.issuer.der().clone()
    }

    /// A leaf for `names` signed by this CA, valid unless `years` (first and last year of validity) is given.
    fn leaf(&self, names: &[&str], years: Option<(i32, i32)>) -> Leaf {
        let mut params =
            CertificateParams::new(names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>())
                .expect("leaf parameters");
        params
            .distinguished_name
            .push(DnType::CommonName, unique_common_name("leaf"));
        if let Some((first, last)) = years {
            params.not_before = date_time_ymd(first, 1, 1);
            params.not_after = date_time_ymd(last, 1, 1);
        }
        let key = KeyPair::generate().expect("leaf key");
        let cert = params
            .signed_by(&key, &*self.issuer)
            .expect("leaf certificate");
        Leaf {
            chain: vec![cert.der().clone()],
            key: PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())),
        }
    }
}

struct Leaf {
    chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
}

/// A self-signed leaf (its own and only issuer).
fn self_signed_leaf(names: &[&str]) -> Leaf {
    let params = CertificateParams::new(names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>())
        .expect("self-signed parameters");
    let mut params = params;
    params
        .distinguished_name
        .push(DnType::CommonName, unique_common_name("self-signed"));
    let key = KeyPair::generate().expect("key");
    let cert = params.self_signed(&key).expect("self-signed certificate");
    Leaf {
        chain: vec![cert.der().clone()],
        key: PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())),
    }
}

/// Starts a TLS server presenting `leaf`; it greets and closes every client that completes the handshake.
async fn serve_tls(leaf: Leaf) -> SocketAddr {
    let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .expect("protocol versions")
        .with_no_client_auth()
        .with_single_cert(leaf.chain, leaf.key)
        .expect("server certificate");
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind((HOST, 0)).await.expect("bind");
    let addr = listener.local_addr().expect("local address");
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                if let Ok(mut tls) = acceptor.accept(socket).await {
                    let _ = tls.write_all(GREETING).await;
                    let _ = tls.shutdown().await;
                }
            });
        }
    });
    addr
}

/// Starts a server that speaks plain text instead of TLS.
async fn serve_plaintext() -> SocketAddr {
    let listener = TcpListener::bind((HOST, 0)).await.expect("bind");
    let addr = listener.local_addr().expect("local address");
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let _ = socket.write_all(b"* OK plaintext IMAP greeting\r\n").await;
                let _ = socket.shutdown().await;
            });
        }
    });
    addr
}

/// Endpoints of a fake server that trusts `root` as an extra anchor.
fn endpoints_trusting(root: CertificateDer<'static>, addr: SocketAddr) -> Endpoints {
    Endpoints::fake(
        Endpoint {
            host: HOST.to_owned(),
            port: addr.port(),
        },
        Url::parse(&format!("https://{addr}")).expect("base URL"),
        root,
    )
}

/// Connects with the TLS configuration of `endpoints` and reads the greeting.
async fn connect(endpoints: &Endpoints, addr: SocketAddr, host: &str) -> Result<Vec<u8>, NetError> {
    let tcp = TcpStream::connect(addr)
        .await
        .map_err(|e| NetError::from_io(&e))?;
    let connector = TlsConnector::from(endpoints.tls());
    let mut tls = connector
        .connect(server_name(host)?, tcp)
        .await
        .map_err(|e| NetError::from_io(&e))?;
    let mut greeting = Vec::new();
    tls.read_to_end(&mut greeting)
        .await
        .map_err(|e| NetError::from_io(&e))?;
    Ok(greeting)
}

fn tls_kind(result: Result<Vec<u8>, NetError>) -> TlsKind {
    match result {
        Err(NetError::Tls(kind)) => kind,
        Err(other) => panic!("expected a TLS failure, got {other}"),
        Ok(_) => panic!("the connection must be refused"),
    }
}

#[tokio::test]
async fn the_test_ca_is_accepted_through_fake_endpoints() {
    let ca = TestCa::new();
    let addr = serve_tls(ca.leaf(&[HOST, "localhost"], None)).await;
    let endpoints = endpoints_trusting(ca.der(), addr);
    let greeting = connect(&endpoints, addr, HOST).await;
    assert_eq!(greeting.expect("a valid chain is accepted"), GREETING);
}

#[tokio::test]
async fn a_server_whose_ca_is_not_trusted_is_refused() {
    // The server's CA is neither in webpki-roots nor given to the client: only an unrelated one is.
    let server_ca = TestCa::new();
    let unrelated_ca = TestCa::new();
    let addr = serve_tls(server_ca.leaf(&[HOST], None)).await;
    let endpoints = endpoints_trusting(unrelated_ca.der(), addr);
    let result = connect(&endpoints, addr, HOST).await;
    assert_eq!(tls_kind(result), TlsKind::UnknownIssuer);
}

#[tokio::test]
async fn an_unparsable_extra_root_adds_no_trust() {
    let ca = TestCa::new();
    let addr = serve_tls(ca.leaf(&[HOST], None)).await;
    let garbage = CertificateDer::from(vec![0x30, 0x03, 0x01, 0x02, 0x03]);
    let endpoints = endpoints_trusting(garbage, addr);
    assert_eq!(
        tls_kind(connect(&endpoints, addr, HOST).await),
        TlsKind::UnknownIssuer
    );
}

#[tokio::test]
async fn a_certificate_for_another_name_is_refused() {
    let ca = TestCa::new();
    let addr = serve_tls(ca.leaf(&["other.example"], None)).await;
    let endpoints = endpoints_trusting(ca.der(), addr);
    assert_eq!(
        tls_kind(connect(&endpoints, addr, HOST).await),
        TlsKind::BadName
    );
}

#[tokio::test]
async fn the_name_checked_is_the_one_the_caller_gives() {
    // The certificate is valid for 127.0.0.1 and localhost only: asking for another name must fail even
    // though the TCP peer is the same.
    let ca = TestCa::new();
    let addr = serve_tls(ca.leaf(&[HOST, "localhost"], None)).await;
    let endpoints = endpoints_trusting(ca.der(), addr);
    assert!(connect(&endpoints, addr, "localhost").await.is_ok());
    assert_eq!(
        tls_kind(connect(&endpoints, addr, "imap.example").await),
        TlsKind::BadName
    );
}

#[tokio::test]
async fn an_expired_certificate_is_refused() {
    let ca = TestCa::new();
    let addr = serve_tls(ca.leaf(&[HOST], Some((2000, 2001)))).await;
    let endpoints = endpoints_trusting(ca.der(), addr);
    assert_eq!(
        tls_kind(connect(&endpoints, addr, HOST).await),
        TlsKind::Expired
    );
}

#[tokio::test]
async fn a_not_yet_valid_certificate_is_refused() {
    let ca = TestCa::new();
    let addr = serve_tls(ca.leaf(&[HOST], Some((3000, 3001)))).await;
    let endpoints = endpoints_trusting(ca.der(), addr);
    assert_eq!(
        tls_kind(connect(&endpoints, addr, HOST).await),
        TlsKind::Expired
    );
}

#[tokio::test]
async fn a_self_signed_certificate_is_refused() {
    let unrelated_ca = TestCa::new();
    let addr = serve_tls(self_signed_leaf(&[HOST])).await;
    let endpoints = endpoints_trusting(unrelated_ca.der(), addr);
    assert_eq!(
        tls_kind(connect(&endpoints, addr, HOST).await),
        TlsKind::UnknownIssuer
    );
}

#[tokio::test]
async fn a_plaintext_server_is_never_accepted() {
    let ca = TestCa::new();
    let addr = serve_plaintext().await;
    let endpoints = endpoints_trusting(ca.der(), addr);
    let result = connect(&endpoints, addr, HOST).await;
    assert_eq!(tls_kind(result), TlsKind::Protocol);
}

#[tokio::test]
async fn a_refused_connection_is_a_connect_error_not_a_tls_one() {
    let ca = TestCa::new();
    // Bind then drop: the port is closed.
    let listener = TcpListener::bind((HOST, 0)).await.expect("bind");
    let addr = listener.local_addr().expect("address");
    drop(listener);
    let endpoints = endpoints_trusting(ca.der(), addr);
    assert!(matches!(
        connect(&endpoints, addr, HOST).await,
        Err(NetError::Connect)
    ));
}
