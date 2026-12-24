//! A minimal HTTPS server for the answers the fake Gmail never gives (a rotated refresh token, a 5xx, a body
//! that never ends). The CA and the leaf are generated at run time by `rcgen`; the client side is the
//! production code with `Endpoints::fake`, so certificate validation is the real one.

#![allow(dead_code)]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, IsCa, KeyPair, KeyUsagePurpose,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio_rustls::rustls::{ServerConfig, crypto::aws_lc_rs};
use url::Url;
use whosmailing_net::{CertificateDer, Endpoint, Endpoints};

/// One request as the stub saw it.
#[derive(Clone, Debug)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub body: String,
}

/// What the stub answers.
pub enum Answer {
    /// A complete response: status, content type, body.
    Reply(u16, &'static str, String),
    /// A redirect: status and `Location`.
    Redirect(u16, String),
    /// The head of a response announcing `announced` bytes, then `sent` bytes dripped one per `pause`.
    Drip {
        announced: usize,
        sent: usize,
        pause: Duration,
    },
}

impl Answer {
    pub fn json(status: u16, body: impl Into<String>) -> Answer {
        Answer::Reply(status, "application/json", body.into())
    }
}

pub struct Stub {
    pub endpoints: Endpoints,
    pub addr: SocketAddr,
    seen: Arc<Mutex<Vec<Seen>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Stub {
    /// The requests received so far.
    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().expect("lock").clone()
    }

    pub fn count(&self, path_suffix: &str) -> usize {
        self.seen()
            .iter()
            .filter(|s| s.path.ends_with(path_suffix))
            .count()
    }
}

impl Drop for Stub {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Starts the stub. `responder` receives each request and returns the answer.
pub async fn start(responder: impl Fn(&Seen) -> Answer + Send + Sync + 'static) -> Stub {
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).expect("CA parameters");
    ca_params
        .distinguished_name
        .push(DnType::CommonName, "whosmailing stub CA");
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params.key_usages = vec![KeyUsagePurpose::KeyCertSign];
    let ca =
        CertifiedIssuer::self_signed(ca_params, KeyPair::generate().expect("CA key")).expect("CA");

    let mut leaf_params =
        CertificateParams::new(vec!["127.0.0.1".to_owned()]).expect("leaf parameters");
    leaf_params
        .distinguished_name
        .push(DnType::CommonName, "whosmailing stub leaf");
    let leaf_key = KeyPair::generate().expect("leaf key");
    let leaf = leaf_params.signed_by(&leaf_key, &*ca).expect("leaf");

    let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_no_client_auth()
        .with_single_cert(
            vec![leaf.der().clone()],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der())),
        )
        .expect("server certificate");
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
    let addr = listener.local_addr().expect("address");

    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let responder = Arc::new(responder);
    let log = Arc::clone(&seen);
    let task = tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let (acceptor, responder, log) =
                (acceptor.clone(), Arc::clone(&responder), Arc::clone(&log));
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(socket).await else {
                    return;
                };
                let Some(request) = read_request(&mut tls).await else {
                    return;
                };
                log.lock().expect("lock").push(request.clone());
                match responder(&request) {
                    Answer::Reply(status, content_type, body) => {
                        let head = format!(
                            "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = tls.write_all(head.as_bytes()).await;
                        let _ = tls.write_all(body.as_bytes()).await;
                    }
                    Answer::Redirect(status, location) => {
                        let head = format!(
                            "HTTP/1.1 {status} X
Location: {location}
Content-Length: 0
Connection: close

"
                        );
                        let _ = tls.write_all(head.as_bytes()).await;
                    }
                    Answer::Drip {
                        announced,
                        sent,
                        pause,
                    } => {
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {announced}\r\nConnection: close\r\n\r\n"
                        );
                        let _ = tls.write_all(head.as_bytes()).await;
                        for _ in 0..sent {
                            if tls.write_all(b" ").await.is_err() || tls.flush().await.is_err() {
                                return;
                            }
                            tokio::time::sleep(pause).await;
                        }
                    }
                }
                let _ = tls.shutdown().await;
            });
        }
    });

    let endpoints = Endpoints::fake(
        Endpoint {
            host: "127.0.0.1".to_owned(),
            port: addr.port(),
        },
        Url::parse(&format!("https://{addr}")).expect("base URL"),
        CertificateDer::from(ca.der().to_vec()),
    );
    Stub {
        endpoints,
        addr,
        seen,
        task,
    }
}

/// Reads one request: the head, then `Content-Length` bytes of body.
async fn read_request<S: AsyncReadExt + Unpin>(stream: &mut S) -> Option<Seen> {
    let mut data = Vec::new();
    let mut chunk = [0_u8; 2048];
    let head_end = loop {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        data.extend_from_slice(chunk.get(..n)?);
        if let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        if data.len() > 64 * 1024 {
            return None;
        }
    };
    let head = String::from_utf8_lossy(data.get(..head_end)?).into_owned();
    let length = head
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .map(|v| v.trim().parse::<usize>().ok())
        })
        .flatten()
        .unwrap_or(0);
    while data.len() < head_end + length {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(chunk.get(..n)?);
    }
    let mut first = head.lines().next()?.split(' ');
    Some(Seen {
        method: first.next()?.to_owned(),
        path: first.next()?.to_owned(),
        body: String::from_utf8_lossy(data.get(head_end..)?).into_owned(),
    })
}
