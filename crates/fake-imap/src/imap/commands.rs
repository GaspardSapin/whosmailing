//! The handlers of the fake's IMAP verbs (step 3 set: spec 03 section 11.2).
//!
//! Implemented: `CAPABILITY NOOP LOGOUT ID NAMESPACE AUTHENTICATE LOGIN LIST STATUS EXAMINE ENABLE`, and
//! `UID FETCH` (step 4, in `fetch.rs`; the sync's `CHANGEDSINCE` form in `changes.rs`) and `UID SEARCH` (step 5, in
//! `search.rs`). Every other verb that parses is answered `NO [CANNOT] not implemented` once authenticated, so the client
//! sees a refusal while the log has the attempt; a verb the fake does not know at all is a `BAD`.

use std::io;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use tokio::io::{AsyncRead, AsyncWrite};

use super::parser::Token;
use super::response::{self, STATUS_ITEMS};
use super::{Command, Connection, Flow, State};
use crate::config::{FakeMailbox, TrashMoveMode};
use crate::faults::PlainVerdict;
use crate::log::{AuthOutcome, AuthRecord, CommandClass};
use crate::mailstore::{list_pattern_matches, wire_name};
use crate::state::lock;

/// The error challenge Gmail sends after a bad XOAUTH2 response (decoded form).
const XOAUTH2_ERROR_JSON: &str =
    "{\"status\":\"400\",\"schemes\":\"Bearer\",\"scope\":\"https://mail.google.com/\"}";
/// Most bytes of a SASL response line.
const MAX_SASL_LINE: usize = 8192;

/// Decodes a PLAIN response: `(authorization identity, user, password)` of `authzid NUL user NUL password`.
/// `None` when it is not base64, not UTF-8, or does not hold exactly two NULs.
fn decode_plain(response: &str) -> Option<(String, String, String)> {
    let bytes = STANDARD.decode(response).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    let mut parts = text.split('\0');
    let authz = parts.next()?;
    let user = parts.next()?;
    let password = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    Some((authz.to_owned(), user.to_owned(), password.to_owned()))
}

/// Whether two byte strings are equal, comparing all bytes of equal-length inputs without an early exit.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

impl<S: AsyncRead + AsyncWrite + Unpin> Connection<S> {
    /// Answers one command.
    pub(super) async fn dispatch(&mut self, command: Command) -> io::Result<Flow> {
        let tag = command.tag.as_str();
        match command.verb.as_str() {
            "CAPABILITY" => {
                let (condstore, plain) = {
                    let behavior = lock(&self.shared.behavior);
                    (
                        !behavior.no_condstore(),
                        self.shared.app_passwords && !behavior.plain_not_announced(),
                    )
                };
                let words = response::capability_words_with(
                    self.is_authenticated(),
                    condstore,
                    self.move_capability(),
                    plain,
                );
                if !self.is_authenticated() {
                    self.plain_announced = words.split(' ').any(|w| w == "AUTH=PLAIN");
                }
                let reply =
                    format!("* CAPABILITY {words}\r\n{tag} OK CAPABILITY completed (Success)\r\n");
                self.reply(reply.into_bytes()).await
            }
            "NOOP" => self.noop(tag).await,
            "ID" => {
                let reply = format!(
                    "* ID (\"name\" \"Gimap\" \"vendor\" \"Fake Gmail\")\r\n{tag} OK Success\r\n"
                );
                self.reply(reply.into_bytes()).await
            }
            "LOGOUT" => {
                let reply = format!("* BYE LOGOUT Requested\r\n{tag} OK 73 good day (Success)\r\n");
                self.send(reply.as_bytes()).await?;
                Ok(Flow::Close)
            }
            "LOGIN" => {
                let reply = if self.is_authenticated() {
                    format!("{tag} BAD Already authenticated\r\n")
                } else {
                    format!("{tag} NO [ALERT] Application-specific password required\r\n")
                };
                self.reply(reply.into_bytes()).await
            }
            "AUTHENTICATE" => self.authenticate(&command).await,
            verb => {
                let class = crate::log::classify(verb, &command.args);
                if class == CommandClass::Unknown {
                    return self
                        .reply(format!("{tag} BAD Could not parse command\r\n").into_bytes())
                        .await;
                }
                let Some(account) = self.account_index() else {
                    let reply = format!("{tag} BAD Command received in Invalid state.\r\n");
                    return self.reply(reply.into_bytes()).await;
                };
                match verb {
                    "LIST" => self.list(&command, account).await,
                    "STATUS" => self.status(&command, account).await,
                    "EXAMINE" => self.examine(&command, account).await,
                    "SELECT" if self.shared.trash_move.is_on() => {
                        self.select(&command, account).await
                    }
                    "UID MOVE" if self.shared.trash_move.is_on() => {
                        self.uid_move(&command, account).await
                    }
                    "ENABLE" => self.enable(&command).await,
                    "UID FETCH" => self.uid_fetch(&command, account).await,
                    "UID SEARCH" | "SEARCH" => self.uid_search(&command, account).await,
                    "NAMESPACE" => {
                        let reply =
                            format!("* NAMESPACE ((\"\" \"/\")) NIL NIL\r\n{tag} OK Success\r\n");
                        self.reply(reply.into_bytes()).await
                    }
                    _ => {
                        let reply = format!("{tag} NO [CANNOT] not implemented\r\n");
                        self.reply(reply.into_bytes()).await
                    }
                }
            }
        }
    }

    /// Sends an answer and tells the connection loop whether to go on.
    pub(super) async fn reply(&mut self, bytes: Vec<u8>) -> io::Result<Flow> {
        if self.send(&bytes).await? {
            Ok(Flow::Continue)
        } else {
            Ok(Flow::Close)
        }
    }

    fn is_authenticated(&self) -> bool {
        !matches!(self.state, State::NotAuthenticated)
    }

    pub(super) fn account_index(&self) -> Option<usize> {
        match self.state {
            State::NotAuthenticated => None,
            State::Authenticated { account }
            | State::Examined { account, .. }
            | State::Selected { account, .. } => Some(account),
        }
    }

    /// The index of the mailbox the connection has examined or selected.
    pub(super) fn open_mailbox(&self) -> Option<usize> {
        match self.state {
            State::Examined { mailbox, .. } | State::Selected { mailbox, .. } => Some(mailbox),
            State::NotAuthenticated | State::Authenticated { .. } => None,
        }
    }

    /// Whether the capability list holds `MOVE` (everything but `TrashMoveMode::OnWithoutMove`).
    fn move_capability(&self) -> bool {
        self.shared.trash_move != TrashMoveMode::OnWithoutMove
    }

    /// Puts the counters of the account's Trash (when the write mode serves it) in a mailbox record.
    pub(super) fn apply_trash_counters(
        &self,
        account: usize,
        index: usize,
        mailbox: &mut FakeMailbox,
    ) {
        let Some(acct) = self.shared.accounts.get(account) else {
            return;
        };
        let store = lock(&acct.trash);
        if store.mailbox == Some(index) {
            store.apply_counters(mailbox);
        }
    }

    /// `AUTHENTICATE XOAUTH2 [initial response]` with or without the initial response.
    async fn authenticate(&mut self, command: &Command) -> io::Result<Flow> {
        let tag = command.tag.as_str();
        if self.is_authenticated() {
            return self
                .reply(format!("{tag} BAD Already authenticated\r\n").into_bytes())
                .await;
        }
        let mechanism = command
            .args
            .first()
            .and_then(Token::text)
            .unwrap_or_default();
        if mechanism.eq_ignore_ascii_case("PLAIN") && self.shared.app_passwords {
            return self.authenticate_plain(command).await;
        }
        if !mechanism.eq_ignore_ascii_case("XOAUTH2") {
            let reply = format!("{tag} NO [CANNOT] Unsupported authentication mechanism\r\n");
            return self.reply(reply.into_bytes()).await;
        }
        let initial: Option<String> = command.args.get(1).and_then(Token::text).map(str::to_owned);
        let response = match initial {
            Some(text) if text == "=" => String::new(),
            Some(text) => text,
            None => {
                self.write_raw(b"+ \r\n").await?;
                match self.reader.read_line(MAX_SASL_LINE).await? {
                    super::lines::Line::Data(line) => {
                        let text = String::from_utf8_lossy(&line).into_owned();
                        if text == "*" {
                            let reply = format!("{tag} BAD Authentication cancelled\r\n");
                            return self.reply(reply.into_bytes()).await;
                        }
                        text
                    }
                    super::lines::Line::TooLong => {
                        let reply = format!("{tag} BAD Line too long\r\n");
                        return self.reply(reply.into_bytes()).await;
                    }
                    super::lines::Line::Eof => return Ok(Flow::Close),
                }
            }
        };
        let forced_failure = lock(&self.shared.behavior).take_auth_failure();
        let account = if forced_failure {
            None
        } else {
            self.check_xoauth2(&response)
        };
        if let Some((index, email)) = account {
            self.state = State::Authenticated { account: index };
            let condstore = !lock(&self.shared.behavior).no_condstore();
            let words = response::capability_words(true, condstore, self.move_capability());
            let reply =
                format!("{tag} OK [CAPABILITY {words}] {email} authenticated (Success)\r\n");
            return self.reply(reply.into_bytes()).await;
        }
        // Gmail-style failure: a challenge carrying the JSON error, the client's empty line, then NO.
        let challenge = format!("+ {}\r\n", STANDARD.encode(XOAUTH2_ERROR_JSON));
        self.send(challenge.as_bytes()).await?;
        match self.reader.read_line(MAX_SASL_LINE).await? {
            super::lines::Line::Eof => return Ok(Flow::Close),
            super::lines::Line::Data(_) | super::lines::Line::TooLong => {}
        }
        let reply = format!("{tag} NO [AUTHENTICATIONFAILED] Invalid credentials (Failure)\r\n");
        self.reply(reply.into_bytes()).await
    }

    /// `AUTHENTICATE PLAIN` (spec 09 D9): the response comes after a `+` (or, tolerated and logged, on the command
    /// line), decodes as `authzid NUL user NUL password`, and the password is compared in constant time with the
    /// account's. Success is the same `OK [CAPABILITY ...]` as XOAUTH2; a failure is a tagged `NO` with no
    /// challenge (`Fault::PlainRefuseNext` gives Gmail's `[ALERT]` text, a wrong password or a revocation
    /// `[AUTHENTICATIONFAILED]`). The password is never logged.
    async fn authenticate_plain(&mut self, command: &Command) -> io::Result<Flow> {
        let tag = command.tag.as_str();
        let initial: Option<String> = command.args.get(1).and_then(Token::text).map(str::to_owned);
        let mut record = AuthRecord {
            conn: self.id,
            user: String::new(),
            announced: self.plain_announced,
            initial_response: initial.is_some(),
            response_lines: 0,
            outcome: AuthOutcome::Closed,
        };
        let response = match initial {
            Some(text) if text == "=" => String::new(),
            Some(text) => text,
            None => {
                self.write_raw(b"+ \r\n").await?;
                match self
                    .reader
                    .read_line(MAX_SASL_LINE)
                    .await
                    .unwrap_or(super::lines::Line::Eof)
                {
                    super::lines::Line::Data(line) => {
                        let text = String::from_utf8_lossy(&line).into_owned();
                        if text == "*" {
                            record.outcome = AuthOutcome::Cancelled;
                            lock(&self.shared.commands).add_auth(record);
                            let reply = format!("{tag} BAD Authentication cancelled\r\n");
                            return self.reply(reply.into_bytes()).await;
                        }
                        text
                    }
                    super::lines::Line::TooLong => {
                        record.outcome = AuthOutcome::TooLong;
                        lock(&self.shared.commands).add_auth(record);
                        let reply = format!("{tag} BAD Line too long\r\n");
                        return self.reply(reply.into_bytes()).await;
                    }
                    super::lines::Line::Eof => {
                        lock(&self.shared.commands).add_auth(record);
                        return Ok(Flow::Close);
                    }
                }
            }
        };
        record.response_lines = 1;
        let decoded = decode_plain(&response);
        if let Some((_, user, _)) = &decoded {
            record.user.clone_from(user);
        }
        let two_challenges = lock(&self.shared.behavior).plain_two_challenges();
        if two_challenges {
            self.write_raw(b"+ \r\n").await?;
            match self
                .reader
                .read_line(MAX_SASL_LINE)
                .await
                .unwrap_or(super::lines::Line::Eof)
            {
                super::lines::Line::Eof => {
                    lock(&self.shared.commands).add_auth(record);
                    return Ok(Flow::Close);
                }
                super::lines::Line::Data(_) => record.response_lines = 2,
                super::lines::Line::TooLong => record.outcome = AuthOutcome::TooLong,
            }
            if record.outcome != AuthOutcome::TooLong {
                record.outcome = AuthOutcome::Refused;
            }
            lock(&self.shared.commands).add_auth(record);
            let reply =
                format!("{tag} NO [AUTHENTICATIONFAILED] Invalid credentials (Failure)\r\n");
            return self.reply(reply.into_bytes()).await;
        }
        let verdict = lock(&self.shared.behavior).plain_verdict();
        let account = match verdict {
            PlainVerdict::Check => decoded
                .and_then(|(authz, user, password)| self.check_plain(&authz, &user, &password)),
            PlainVerdict::RefuseAlert | PlainVerdict::Revoked => None,
        };
        if let Some((index, email)) = account {
            lock(&self.shared.behavior).plain_succeeded();
            record.outcome = AuthOutcome::Accepted;
            lock(&self.shared.commands).add_auth(record);
            self.state = State::Authenticated { account: index };
            let condstore = !lock(&self.shared.behavior).no_condstore();
            let words = response::capability_words(true, condstore, self.move_capability());
            let reply =
                format!("{tag} OK [CAPABILITY {words}] {email} authenticated (Success)\r\n");
            return self.reply(reply.into_bytes()).await;
        }
        record.outcome = AuthOutcome::Refused;
        lock(&self.shared.commands).add_auth(record);
        let reply = if verdict == PlainVerdict::RefuseAlert {
            format!("{tag} NO [ALERT] Application-specific password required\r\n")
        } else {
            format!("{tag} NO [AUTHENTICATIONFAILED] Invalid credentials (Failure)\r\n")
        };
        self.reply(reply.into_bytes()).await
    }

    /// The account a PLAIN response names, when its app password matches (constant-time comparison) and the
    /// authorization identity is empty or the user itself. Output: the account index and address.
    fn check_plain(&self, authz: &str, user: &str, password: &str) -> Option<(usize, String)> {
        if !authz.is_empty() && !authz.eq_ignore_ascii_case(user) {
            return None;
        }
        let index = self
            .shared
            .accounts
            .iter()
            .position(|a| a.email.eq_ignore_ascii_case(user))?;
        let account = self.shared.accounts.get(index)?;
        if !constant_time_eq(password.as_bytes(), account.app_password.as_bytes()) {
            return None;
        }
        Some((index, account.email.clone()))
    }

    /// Validates a base64 XOAUTH2 response: `user=<email>\x01auth=Bearer <token>\x01\x01`, a token the fake
    /// issued for that user and that has not expired. Output: the account index and address.
    fn check_xoauth2(&self, response: &str) -> Option<(usize, String)> {
        let decoded = STANDARD.decode(response).ok()?;
        let text = String::from_utf8(decoded).ok()?;
        let body = text.strip_suffix("\u{1}\u{1}")?;
        let mut parts = body.split('\u{1}');
        let user = parts.next()?.strip_prefix("user=")?;
        let token = parts.next()?.strip_prefix("auth=Bearer ")?;
        if parts.next().is_some() {
            return None;
        }
        let index = self
            .shared
            .accounts
            .iter()
            .position(|a| a.email.eq_ignore_ascii_case(user))?;
        let valid = lock(&self.shared.tokens).access_is_valid(token, user);
        if !valid {
            return None;
        }
        let email = self.shared.accounts.get(index)?.email.clone();
        Some((index, email))
    }

    /// `ENABLE <capabilities>`: only `CONDSTORE` changes anything, and not under `Fault::NoCondstore`.
    async fn enable(&mut self, command: &Command) -> io::Result<Flow> {
        let tag = command.tag.as_str();
        let no_condstore = lock(&self.shared.behavior).no_condstore();
        let mut enabled = Vec::new();
        for arg in command.args.iter().filter(|_| !no_condstore) {
            if arg
                .text()
                .is_some_and(|t| t.eq_ignore_ascii_case("CONDSTORE"))
            {
                self.condstore = true;
                enabled.push("CONDSTORE");
            }
        }
        let mut reply = String::new();
        if !enabled.is_empty() {
            reply.push_str(&format!("* ENABLED {}\r\n", enabled.join(" ")));
        }
        reply.push_str(&format!("{tag} OK Success\r\n"));
        self.reply(reply.into_bytes()).await
    }

    /// `LIST [(selection)] reference pattern [RETURN (...)]`.
    async fn list(&mut self, command: &Command, account: usize) -> io::Result<Flow> {
        let tag = command.tag.as_str();
        let mut words = command
            .args
            .iter()
            .skip_while(|t| matches!(t, Token::List(_)))
            .map_while(Token::text);
        let (Some(reference), Some(pattern)) = (words.next(), words.next()) else {
            let reply = format!("{tag} BAD Could not parse command\r\n");
            return self.reply(reply.into_bytes()).await;
        };
        let mut out = Vec::new();
        if pattern.is_empty() {
            // `LIST "" ""` asks for the hierarchy delimiter.
            out.extend_from_slice(b"* LIST (\\Noselect) \"/\" \"\"\r\n");
        } else {
            let full = format!("{reference}{pattern}");
            if let Some(acct) = self.shared.accounts.get(account) {
                for mailbox in &acct.mailboxes {
                    if list_pattern_matches(&full, &wire_name(mailbox)) {
                        response::list_line(mailbox, &mut out);
                    }
                }
            }
        }
        out.extend_from_slice(format!("{tag} OK LIST completed (Success)\r\n").as_bytes());
        self.reply(out).await
    }

    /// `STATUS <mailbox> (<items>)`.
    async fn status(&mut self, command: &Command, account: usize) -> io::Result<Flow> {
        let tag = command.tag.as_str();
        let (Some(name), Some(Token::List(items))) = (
            command.args.first().and_then(Token::text),
            command.args.get(1),
        ) else {
            let reply = format!("{tag} BAD Could not parse command\r\n");
            return self.reply(reply.into_bytes()).await;
        };
        let no_condstore = lock(&self.shared.behavior).no_condstore();
        let mut wanted = Vec::new();
        for item in items {
            let upper = item.text().map(str::to_ascii_uppercase).unwrap_or_default();
            if !STATUS_ITEMS.contains(&upper.as_str()) {
                let reply = format!("{tag} BAD Unknown STATUS item\r\n");
                return self.reply(reply.into_bytes()).await;
            }
            if !(no_condstore && upper == "HIGHESTMODSEQ") {
                wanted.push(upper);
            }
        }
        let Some((index, found)) = self.find_mailbox(account, name) else {
            let reply = format!("{tag} NO [NONEXISTENT] Unknown Mailbox (Failure)\r\n");
            return self.reply(reply.into_bytes()).await;
        };
        let mut mailbox = found.clone();
        if let Some(scan) = mailbox.scan.clone() {
            scan.apply_counters(&mut mailbox);
        }
        self.apply_trash_counters(account, index, &mut mailbox);
        let mut out = Vec::new();
        response::status_line(&mailbox, &wanted, &mut out);
        out.extend_from_slice(format!("{tag} OK STATUS completed (Success)\r\n").as_bytes());
        self.reply(out).await
    }

    /// `EXAMINE <mailbox> [(CONDSTORE)]`: counters and `OK [READ-ONLY]`. Never selects for writing.
    async fn examine(&mut self, command: &Command, account: usize) -> io::Result<Flow> {
        let tag = command.tag.as_str();
        let Some(name) = command.args.first().and_then(Token::text) else {
            let reply = format!("{tag} BAD Could not parse command\r\n");
            return self.reply(reply.into_bytes()).await;
        };
        let no_condstore = lock(&self.shared.behavior).no_condstore();
        if let Some(Token::List(params)) = command.args.get(1) {
            let wants = params.iter().any(|p| {
                p.text()
                    .is_some_and(|t| t.eq_ignore_ascii_case("CONDSTORE"))
            });
            self.condstore = self.condstore || (wants && !no_condstore);
        }
        // A failed EXAMINE leaves no mailbox selected.
        self.state = State::Authenticated { account };
        let with_modseq = self.condstore && self.shared.examine_reports_modseq && !no_condstore;
        let Some((index, found)) = self.find_mailbox(account, name) else {
            let reply = format!("{tag} NO [NONEXISTENT] Unknown Mailbox (Failure)\r\n");
            return self.reply(reply.into_bytes()).await;
        };
        let mut mailbox = found.clone();
        self.state = State::Examined {
            account,
            mailbox: index,
        };
        self.open_view(account, index);
        if let Some(scan) = mailbox.scan.clone() {
            // What the mutations moved, then what the faults lie about or change (never the messages served).
            scan.apply_counters(&mut mailbox);
            let overrides = lock(&self.shared.behavior).examine_overrides();
            if let Some(exists) = overrides.exists {
                mailbox.messages = exists;
            }
            if let Some(validity) = overrides.uid_validity {
                mailbox.uid_validity = validity;
            }
        }
        self.apply_trash_counters(account, index, &mut mailbox);
        let mut out = Vec::new();
        response::examine_lines(&mailbox, with_modseq, &mut out);
        if no_condstore {
            out.extend_from_slice(response::NOMODSEQ_LINE.as_bytes());
        }
        out.extend_from_slice(format!("{tag} OK [READ-ONLY] Examined. (Success)\r\n").as_bytes());
        self.reply(out).await
    }

    /// The selectable mailbox whose wire name is `name` (`INBOX` in any case), with its index.
    pub(super) fn find_mailbox(&self, account: usize, name: &str) -> Option<(usize, &FakeMailbox)> {
        let acct = self.shared.accounts.get(account)?;
        acct.mailboxes.iter().enumerate().find(|(_, m)| {
            let wire = wire_name(m);
            let same = wire == name || (wire == "INBOX" && name.eq_ignore_ascii_case("INBOX"));
            same && !m.attributes.iter().any(|a| {
                a.eq_ignore_ascii_case("\\Noselect") || a.eq_ignore_ascii_case("\\NonExistent")
            })
        })
    }
}
