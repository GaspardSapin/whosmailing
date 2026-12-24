//! Unit-test support: a scripted IMAP peer on an in-memory pipe, so that the session logic (greeting, SASL,
//! `LIST`, `EXAMINE`, hostile answers, timeouts) is tested without a socket and without the fake Gmail.
//! The black-box tests against the real fake server are in `tests/`.

use std::sync::Arc;
use std::sync::Mutex;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio::task::JoinHandle;
use whosmailing_net::Secret;

use crate::connect::{Transport, handshake};
use crate::error::ImapError;
use crate::options::{ConnectOptions, ImapCredentials, Limits, Timeouts, Xoauth2};
use crate::session::ReadOnlySession;

/// What the scripted peer does with one received line.
pub(crate) enum Reply {
    /// Writes these bytes.
    Send(Vec<u8>),
    /// Writes these bytes, then closes the connection.
    SendAndClose(Vec<u8>),
    /// Says nothing.
    Silent,
}

/// The lines the peer received, in order.
pub(crate) type Log = Arc<Mutex<Vec<String>>>;

/// The access token every scripted peer accepts.
pub(crate) const TOKEN: &str = "scripted-access-token";
/// The user every scripted peer accepts.
pub(crate) const USER: &str = "me@gmail.com";

/// Credentials the peer accepts.
pub(crate) fn creds() -> Xoauth2 {
    Xoauth2 {
        user: USER.to_owned(),
        access_token: Secret::new(TOKEN),
    }
}

/// Short time budgets for tests that wait for a silent peer.
pub(crate) fn fast_options() -> ConnectOptions {
    let short = std::time::Duration::from_millis(300);
    ConnectOptions {
        timeouts: Timeouts {
            connect: short,
            tls: short,
            greeting: short,
            command: short,
        },
        limits: Limits::default(),
    }
}

/// Starts a peer that sends `greeting` and then answers every line with `handler(tag_or_line, rest)`.
///
/// Returns the client end of the pipe, the received-lines log and the task handle.
pub(crate) fn spawn_peer<H>(
    greeting: &'static [u8],
    mut handler: H,
) -> (DuplexStream, Log, JoinHandle<()>)
where
    H: FnMut(&str, &str) -> Reply + Send + 'static,
{
    let (client, server) = tokio::io::duplex(1 << 20);
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&log);
    let task = tokio::spawn(async move {
        let (read, mut write) = tokio::io::split(server);
        if !greeting.is_empty() && write.write_all(greeting).await.is_err() {
            return;
        }
        let mut lines = BufReader::new(read);
        let mut line = String::new();
        loop {
            line.clear();
            match lines.read_line(&mut line).await {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            let text = line.trim_end_matches(['\r', '\n']).to_owned();
            if let Ok(mut log) = seen.lock() {
                log.push(text.clone());
            }
            let (head, rest) = text.split_once(' ').unwrap_or((text.as_str(), ""));
            match handler(head, rest) {
                Reply::Send(bytes) => {
                    if write.write_all(&bytes).await.is_err() {
                        return;
                    }
                }
                Reply::SendAndClose(bytes) => {
                    let _ = write.write_all(&bytes).await;
                    let _ = write.shutdown().await;
                    return;
                }
                Reply::Silent => {}
            }
        }
    });
    (client, log, task)
}

/// The CAPABILITY line of Gmail before authentication.
pub(crate) const CAPS_BEFORE: &str = "IMAP4rev1 UNSELECT IDLE NAMESPACE QUOTA ID XLIST CHILDREN X-GM-EXT-1 UIDPLUS COMPRESS=DEFLATE ENABLE MOVE CONDSTORE ESEARCH UTF8=ACCEPT LIST-EXTENDED LIST-STATUS LITERAL- SPECIAL-USE AUTH=XOAUTH2 AUTH=OAUTHBEARER";
/// The CAPABILITY line after authentication (no `AUTH=`).
pub(crate) const CAPS_AFTER: &str = "IMAP4rev1 UNSELECT IDLE NAMESPACE QUOTA ID XLIST CHILDREN X-GM-EXT-1 UIDPLUS COMPRESS=DEFLATE ENABLE MOVE CONDSTORE ESEARCH UTF8=ACCEPT LIST-EXTENDED LIST-STATUS LITERAL- SPECIAL-USE";

/// The pre-authentication capability line of a server that offers PLAIN (and, like Gmail, XOAUTH2).
pub(crate) const CAPS_BEFORE_PLAIN: &str = "IMAP4rev1 UNSELECT IDLE NAMESPACE QUOTA ID XLIST CHILDREN X-GM-EXT-1 UIDPLUS COMPRESS=DEFLATE ENABLE MOVE CONDSTORE ESEARCH UTF8=ACCEPT LIST-EXTENDED LIST-STATUS LITERAL- SPECIAL-USE SASL-IR AUTH=XOAUTH2 AUTH=PLAIN";
/// The app password every scripted PLAIN peer accepts (16 letters, a test constant, never a real one).
pub(crate) const APP_PASSWORD: &str = "abcdefghijklmnop";

/// App-password credentials the PLAIN peer accepts.
pub(crate) fn plain_creds() -> ImapCredentials {
    ImapCredentials::AppPassword {
        user: USER.to_owned(),
        password: Secret::new(APP_PASSWORD),
    }
}

/// How a PLAIN peer answers the authentication.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlainMode {
    /// `OK` when the response is `\0USER\0APP_PASSWORD`, else the refusal.
    Normal,
    /// Always the refusal, whatever the response.
    Refuse,
    /// The refusal that carries Gmail's `[ALERT]` text.
    RefuseWithAlert,
    /// A second `+` after the response, then the refusal.
    TwoChallenges,
    /// A first challenge of this many bytes of base64 (over every bound), nothing else.
    HugeChallenge(usize),
}

/// A Gmail-like handler that also speaks `AUTHENTICATE PLAIN`; the other commands are `gmail`'s.
pub(crate) fn plain_gmail(
    behavior: Behavior,
    mode: PlainMode,
) -> impl FnMut(&str, &str) -> Reply + Send + 'static {
    let mut inner = gmail(behavior);
    let mut expecting_sasl = false;
    let mut challenged = false;
    let mut auth_tag = String::new();
    let refusal = move |tag: &str| {
        let text = if mode == PlainMode::RefuseWithAlert {
            "NO [ALERT] Application-specific password required: https://support.google.com/accounts/answer/185833 (Failure)"
        } else {
            "NO [AUTHENTICATIONFAILED] Invalid credentials (Failure)"
        };
        Reply::Send(format!("{tag} {text}\r\n").into_bytes())
    };
    move |head, rest| {
        if expecting_sasl {
            if mode == PlainMode::TwoChallenges && !challenged {
                challenged = true;
                return Reply::Send(b"+ \r\n".to_vec());
            }
            expecting_sasl = false;
            if challenged {
                return refusal(&auth_tag);
            }
            let line = if rest.is_empty() {
                head.to_owned()
            } else {
                format!("{head} {rest}")
            };
            let got = STANDARD.decode(line.as_bytes()).unwrap_or_default();
            let want = format!("\0{USER}\0{APP_PASSWORD}");
            return if mode == PlainMode::Normal && got == want.as_bytes() {
                Reply::Send(format!("{auth_tag} OK Success\r\n").into_bytes())
            } else {
                refusal(&auth_tag)
            };
        }
        let (command, args) = rest.split_once(' ').unwrap_or((rest, ""));
        if command.eq_ignore_ascii_case("AUTHENTICATE") && args.eq_ignore_ascii_case("PLAIN") {
            expecting_sasl = true;
            auth_tag = head.to_owned();
            return match mode {
                PlainMode::HugeChallenge(n) => {
                    Reply::Send(format!("+ {}\r\n", "A".repeat(n)).into_bytes())
                }
                _ => Reply::Send(b"+ \r\n".to_vec()),
            };
        }
        inner(head, rest)
    }
}

/// A French Gmail `LIST` answer.
pub(crate) const FRENCH_LIST: &[&str] = &[
    "* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\n",
    "* LIST (\\HasChildren \\Noselect) \"/\" \"[Gmail]\"\r\n",
    "* LIST (\\All \\HasNoChildren) \"/\" \"[Gmail]/Tous les messages\"\r\n",
    "* LIST (\\HasNoChildren \\Sent) \"/\" \"[Gmail]/Messages envoy&AOk-s\"\r\n",
    "* LIST (\\HasNoChildren \\Trash) \"/\" \"[Gmail]/Corbeille\"\r\n",
    "* LIST (\\HasNoChildren \\Junk) \"/\" \"[Gmail]/Spam\"\r\n",
    "* LIST (\\HasNoChildren \\Drafts) \"/\" \"[Gmail]/Brouillons\"\r\n",
    "* LIST (\\HasNoChildren \\Important) \"/\" \"[Gmail]/Important\"\r\n",
    "* LIST (\\HasNoChildren \\Flagged) \"/\" \"[Gmail]/Suivis\"\r\n",
    "* LIST (\\HasNoChildren) \"/\" \"Work/Projects\"\r\n",
];

/// The behavior knobs of [`gmail`].
#[derive(Clone)]
pub(crate) struct Behavior {
    /// The `LIST` data lines.
    pub list: Vec<String>,
    /// What to send for `EXAMINE` (untagged part, before the tagged OK).
    pub examine: String,
    /// Whether the tagged `EXAMINE` answer says `[READ-ONLY]`.
    pub read_only: bool,
    /// The `STATUS` HIGHESTMODSEQ answer.
    pub status_modseq: Option<u64>,
    /// The token the peer accepts.
    pub token: &'static str,
    /// The capability line before authentication.
    pub caps_before: &'static str,
}

impl Default for Behavior {
    fn default() -> Behavior {
        Behavior {
            list: FRENCH_LIST.iter().map(|s| (*s).to_owned()).collect(),
            examine: "* FLAGS (\\Answered \\Flagged \\Draft \\Deleted \\Seen)\r\n* OK [PERMANENTFLAGS ()] ok\r\n* 12 EXISTS\r\n* 0 RECENT\r\n* OK [UIDVALIDITY 7] ok\r\n* OK [UIDNEXT 13] ok\r\n* OK [HIGHESTMODSEQ 900] ok\r\n".to_owned(),
            read_only: true,
            status_modseq: None,
            token: TOKEN,
            caps_before: CAPS_BEFORE,
        }
    }
}

/// A Gmail-like handler. `state` tracks the SASL exchange.
pub(crate) fn gmail(behavior: Behavior) -> impl FnMut(&str, &str) -> Reply + Send + 'static {
    let mut expecting_sasl = false;
    let mut failed_once = false;
    let mut auth_tag = String::new();
    move |head, rest| {
        if expecting_sasl {
            expecting_sasl = false;
            // `head` holds the whole SASL line (it has no space).
            let line = if rest.is_empty() {
                head.to_owned()
            } else {
                format!("{head} {rest}")
            };
            let want = format!("user={USER}\x01auth=Bearer {}\x01\x01", behavior.token);
            let got = STANDARD.decode(line.as_bytes()).unwrap_or_default();
            return if got == want.as_bytes() {
                Reply::Send(format!("{auth_tag} OK Success\r\n").into_bytes())
            } else {
                failed_once = true;
                let challenge = STANDARD.encode(
                    br#"{"status":"400","schemes":"Bearer","scope":"https://mail.google.com/"}"#,
                );
                Reply::Send(format!("+ {challenge}\r\n").into_bytes())
            };
        }
        if failed_once {
            // The empty line that answers the error challenge.
            failed_once = false;
            return Reply::Send(
                format!("{auth_tag} NO [AUTHENTICATIONFAILED] Invalid credentials (Failure)\r\n")
                    .into_bytes(),
            );
        }
        let (command, args) = rest.split_once(' ').unwrap_or((rest, ""));
        let tag = head;
        match command.to_ascii_uppercase().as_str() {
            "CAPABILITY" => {
                let caps = if tag == "PRE1" {
                    behavior.caps_before
                } else {
                    CAPS_AFTER
                };
                Reply::Send(
                    format!("* CAPABILITY {caps}\r\n{tag} OK Thats all she wrote\r\n").into_bytes(),
                )
            }
            "AUTHENTICATE" => {
                expecting_sasl = true;
                auth_tag = tag.to_owned();
                Reply::Send(b"+ \r\n".to_vec())
            }
            "ENABLE" => {
                Reply::Send(format!("* ENABLED CONDSTORE\r\n{tag} OK Success\r\n").into_bytes())
            }
            "LIST" => {
                let mut out = behavior.list.concat();
                out.push_str(&format!("{tag} OK Success\r\n"));
                Reply::Send(out.into_bytes())
            }
            "EXAMINE" => {
                let marker = if behavior.read_only {
                    "[READ-ONLY] "
                } else {
                    ""
                };
                Reply::Send(
                    format!(
                        "{}{tag} OK {marker}{args} selected. (Success)\r\n",
                        behavior.examine
                    )
                    .into_bytes(),
                )
            }
            "STATUS" => {
                let name = args.split(' ').next().unwrap_or("\"\"");
                let body = behavior.status_modseq.map_or(String::new(), |m| {
                    format!("* STATUS {name} (HIGHESTMODSEQ {m})\r\n")
                });
                Reply::Send(format!("{body}{tag} OK STATUS completed\r\n").into_bytes())
            }
            "LOGOUT" => Reply::SendAndClose(
                format!("* BYE Logging out\r\n{tag} OK Success\r\n").into_bytes(),
            ),
            _ => Reply::Send(format!("{tag} BAD unknown\r\n").into_bytes()),
        }
    }
}

/// The standard greeting of Gmail.
pub(crate) const GREETING: &[u8] = b"* OK Gimap ready for requests from 192.0.2.1 x\r\n";

/// Connects a [`ReadOnlySession`] to a scripted peer.
pub(crate) async fn connect_to<H>(
    greeting: &'static [u8],
    handler: H,
    opts: ConnectOptions,
) -> (Result<ReadOnlySession, ImapError>, Log, JoinHandle<()>)
where
    H: FnMut(&str, &str) -> Reply + Send + 'static,
{
    let (client, log, task) = spawn_peer(greeting, handler);
    let result = handshake(
        Transport::Duplex(client),
        &ImapCredentials::Xoauth2(creds()),
        &opts,
        crate::wire::Policy::ReadOnly,
    )
    .await;
    (result, log, task)
}

/// Connects to a scripted peer with the given credentials and policy.
pub(crate) async fn connect_with<H>(
    greeting: &'static [u8],
    handler: H,
    creds: &ImapCredentials,
    policy: crate::wire::Policy,
    opts: ConnectOptions,
) -> (Result<ReadOnlySession, ImapError>, Log, JoinHandle<()>)
where
    H: FnMut(&str, &str) -> Reply + Send + 'static,
{
    let (client, log, task) = spawn_peer(greeting, handler);
    let result = handshake(Transport::Duplex(client), creds, &opts, policy).await;
    (result, log, task)
}

/// The received lines, as a vector.
pub(crate) fn lines(log: &Log) -> Vec<String> {
    log.lock().map(|l| l.clone()).unwrap_or_default()
}
